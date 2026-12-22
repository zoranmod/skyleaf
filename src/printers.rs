//! Printers for Skyleaf's own print dialog: the installed ones, each one's settings as its driver
//! keeps them (a DEVMODE, with the driver's private part after the public one), the paper it
//! prints on, and a device context to print with. Everything here may block (a network printer
//! can take a moment to answer): call it on a thread of its own.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    CreateDCW, CreateICW, DeleteDC, GetDeviceCaps, ResetDCW, DEVMODEW, DMCOLOR_COLOR, DMCOLOR_MONOCHROME, DMORIENT_LANDSCAPE,
    DMORIENT_PORTRAIT, DM_COLOR, DM_COPIES, DM_ORIENTATION, HDC,
    DM_DUPLEX, DM_IN_BUFFER, DM_IN_PROMPT, DM_OUT_BUFFER, HORZRES, LOGPIXELSX, LOGPIXELSY, PHYSICALHEIGHT, PHYSICALOFFSETX,
    PHYSICALOFFSETY, PHYSICALWIDTH, VERTRES,
};
use windows::Win32::Graphics::Printing::{
    ClosePrinter, DocumentPropertiesW, EnumPrintersW, GetDefaultPrinterW, OpenPrinterW, PRINTER_ENUM_CONNECTIONS,
    PRINTER_ENUM_LOCAL, PRINTER_HANDLE, PRINTER_INFO_4W,
};
use windows::Win32::Storage::Xps::{DeviceCapabilitiesW, DC_COLORDEVICE};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

/// An installed printer.
#[derive(Clone, Debug, PartialEq)]
pub struct Printer {
    pub name: String,
    pub default: bool,
}

/// The installed printers (local and connected), the default one first.
pub fn list() -> Vec<Printer> {
    let default = default_name();
    let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    let mut names = vec![];
    unsafe {
        let (mut need, mut count) = (0u32, 0u32);
        let _ = EnumPrintersW(flags, PCWSTR::null(), 4, None, &mut need, &mut count);
        if need > 0 && need <= 64 * 1024 * 1024 {
            // (u64s: the records hold pointers, so the buffer is aligned for them)
            let mut buf = vec![0u64; (need as usize).div_ceil(8)];
            let bytes = std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u8, buf.len() * 8);
            if EnumPrintersW(flags, PCWSTR::null(), 4, Some(bytes), &mut need, &mut count).is_ok()
                && count as usize <= buf.len() * 8 / size_of::<PRINTER_INFO_4W>()
            {
                let infos = std::slice::from_raw_parts(buf.as_ptr() as *const PRINTER_INFO_4W, count as usize);
                for info in infos {
                    let base = buf.as_ptr() as usize;
                    if let Some(offset) = (info.pPrinterName.0 as usize)
                        .checked_sub(base)
                        .filter(|n| n % 2 == 0 && *n < buf.len() * 8)
                    {
                        let tail = std::slice::from_raw_parts(info.pPrinterName.0, (buf.len() * 8 - offset) / 2);
                        if let Some(end) = tail.iter().position(|&unit| unit == 0) {
                            names.push(String::from_utf16_lossy(&tail[..end]));
                        }
                    }
                }
            }
        }
    }
    names.retain(|n| !n.is_empty());
    names.sort_by_key(|n| (Some(n) != default.as_ref(), n.to_lowercase()));
    names.dedup();
    names
        .into_iter()
        .map(|name| Printer {
            default: Some(&name) == default.as_ref(),
            name,
        })
        .collect()
}

fn default_name() -> Option<String> {
    unsafe {
        let mut len = 0u32;
        let _ = GetDefaultPrinterW(None, &mut len);
        if len == 0 || len > 4096 {
            return None;
        }
        let mut buf = vec![0u16; len as usize];
        if !GetDefaultPrinterW(Some(PWSTR(buf.as_mut_ptr())), &mut len).as_bool() {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(OsString::from_wide(&buf[..end]).to_string_lossy().into_owned())
    }
}

/// A printer's settings as its driver keeps them: the DEVMODE (u64s, so it is aligned) and how
/// many bytes of it are used.
#[derive(Clone, Debug)]
pub struct Setup {
    pub name: String,
    mode: Vec<u64>,
    bytes: usize,
}

/// Room for a DEVMODE of `bytes` (u64s, so it is aligned; never less than the public part, so a
/// reference to it is always in bounds).
fn alloc(bytes: usize) -> Vec<u64> {
    vec![0u64; bytes.max(size_of::<DEVMODEW>()).div_ceil(8)]
}

struct Handle(PRINTER_HANDLE);

impl Handle {
    fn open(name: &HSTRING) -> Option<Handle> {
        let mut h = PRINTER_HANDLE::default();
        unsafe { OpenPrinterW(name, &mut h, None) }.ok()?;
        Some(Handle(h))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = ClosePrinter(self.0);
        }
    }
}

impl Setup {
    /// The printer's current settings (as it would print without being asked).
    pub fn load(name: &str) -> Option<Setup> {
        let wname = HSTRING::from(name);
        let h = Handle::open(&wname)?;
        unsafe {
            let size = DocumentPropertiesW(None, h.0, &wname, None, None, 0);
            if size <= 0 || size > 1 << 20 {
                return None;
            }
            let mut mode = alloc(size as usize);
            let r = DocumentPropertiesW(None, h.0, &wname, Some(mode.as_mut_ptr() as *mut DEVMODEW), None, DM_OUT_BUFFER.0);
            (r == 1).then(|| Setup { name: name.to_string(), mode, bytes: size as usize }).filter(Setup::valid)
        }
    }

    /// Opens the driver's own properties dialog (paper, quality, two-sided…) on these settings;
    /// the changed settings, or None if it was cancelled. Blocks until it closes.
    pub fn edit(&self, owner: isize, color:bool) -> Option<Setup> {
        let wname = HSTRING::from(self.name.as_str());
        let h = Handle::open(&wname)?;
        // (the driver may want more room now than when these settings were read: asked again)
        let size = unsafe { DocumentPropertiesW(None, h.0, &wname, None, None, 0) };
        if size <= 0 || size > 1 << 20 {
            return None;
        }
        let mut out = Setup { name: self.name.clone(), mode: alloc(size as usize), bytes: size as usize };
        let selected=self.with(color);
        let r = unsafe {
            DocumentPropertiesW(
                Some(HWND(owner as *mut _)),
                h.0,
                &wname,
                Some(out.mode.as_mut_ptr() as *mut DEVMODEW),
                Some(selected.mode()),
                (DM_IN_BUFFER | DM_OUT_BUFFER | DM_IN_PROMPT).0,
            )
        };
        (r == 1 && out.valid()).then_some(out) // (IDOK)
    }

    /// These settings with one copy (Skyleaf repeats the pages itself, which every driver
    /// understands) and colour or black and white.
    fn with(&self, color: bool) -> Setup {
        let mut s = self.clone();
        if s.public_size() >= 104 {
            let dm = unsafe { &mut *(s.mode.as_mut_ptr() as *mut DEVMODEW) };
            dm.Anonymous1.Anonymous1.dmCopies = 1;
            dm.dmColor = if color { DMCOLOR_COLOR } else { DMCOLOR_MONOCHROME };
            dm.dmFields |= DM_COPIES | DM_COLOR;
        }
        s
    }

    /// These settings on a portrait or a landscape sheet.
    fn oriented(&self, landscape: bool) -> Setup {
        let mut s = self.clone();
        if s.public_size() >= 104 {
            let dm = unsafe { &mut *(s.mode.as_mut_ptr() as *mut DEVMODEW) };
            dm.Anonymous1.Anonymous1.dmOrientation = if landscape { DMORIENT_LANDSCAPE } else { DMORIENT_PORTRAIT } as i16;
            dm.dmFields |= DM_ORIENTATION;
        }
        s
    }

    /// Turns a printer's device context made from these settings to a portrait or landscape
    /// sheet (between pages); whether the driver took it.
    pub fn reset_dc(&self, dc: isize, color: bool, landscape: bool) -> bool {
        let s = self.with(color).oriented(landscape);
        unsafe { !ResetDCW(HDC(dc as *mut _), s.mode()).is_invalid() }
    }

    /// The paper's name as the driver calls it ("A4"), and whether it prints on both sides.
    pub fn form(&self) -> (String, bool) {
        if self.public_size() < 168 {
            return (String::new(), false);
        }
        let dm = unsafe { &*(self.mode.as_ptr() as *const DEVMODEW) };
        let end = dm.dmFormName.iter().position(|&c| c == 0).unwrap_or(dm.dmFormName.len());
        let form = String::from_utf16_lossy(&dm.dmFormName[..end]).trim().to_string();
        (form, self.two_sided())
    }

    /// Whether it prints on both sides of the paper.
    pub fn two_sided(&self) -> bool {
        let dm = unsafe { &*(self.mode.as_ptr() as *const DEVMODEW) };
        self.public_size() >= 104 && dm.dmFields.0 & DM_DUPLEX.0 != 0 && dm.dmDuplex.0 > 1
    }

    /// How much of the public DEVMODE the driver filled in (bytes): fields past it belong to the
    /// driver's private data and are never written.
    fn public_size(&self) -> usize {
        let dm = unsafe { &*(self.mode.as_ptr() as *const DEVMODEW) };
        (dm.dmSize as usize).min(self.bytes)
    }

    fn valid(&self) -> bool {
        let dm = unsafe { &*self.mode() };
        usize::from(dm.dmSize) >= 72 && usize::from(dm.dmSize) + usize::from(dm.dmDriverExtra) <= self.bytes
    }

    pub fn preferred_color(&self) -> bool {
        let mode = unsafe { &*self.mode() };
        self.public_size() < 104 || mode.dmFields.0 & DM_COLOR.0 == 0 || mode.dmColor != DMCOLOR_MONOCHROME
    }

    fn mode(&self) -> *const DEVMODEW {
        self.mode.as_ptr() as *const DEVMODEW
    }

    /// Whether the printer prints colour.
    pub fn color_device(&self) -> bool {
        let wname = HSTRING::from(self.name.as_str());
        unsafe { DeviceCapabilitiesW(&wname, PCWSTR::null(), DC_COLORDEVICE, None, Some(self.mode())) == 1 }
    }

    /// The sheet these settings print on.
    pub fn paper(&self) -> Option<Paper> {
        let wname = HSTRING::from(self.name.as_str());
        unsafe {
            let ic = CreateICW(w!("WINSPOOL"), &wname, PCWSTR::null(), Some(self.mode()));
            if ic.is_invalid() {
                return None;
            }
            let p = Paper::from_dc(ic);
            let _ = DeleteDC(ic);
            p
        }
    }

    /// A device context to print on with these settings (deleted by the print job).
    pub fn dc(&self, color: bool) -> Option<isize> {
        let s = self.with(color);
        let wname = HSTRING::from(self.name.as_str());
        let dc = unsafe { CreateDCW(w!("WINSPOOL"), &wname, PCWSTR::null(), Some(s.mode())) };
        (!dc.is_invalid()).then_some(dc.0 as isize)
    }
}

/// A sheet of paper in the printer's pixels: the whole sheet, the part it can print on (x, y, w,
/// h from the sheet's corner) and its resolution.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paper {
    pub size: (i32, i32),
    pub printable: (i32, i32, i32, i32),
    pub dpi: (i32, i32),
}

impl Paper {
    /// Wider than tall.
    pub fn landscape(&self) -> bool {
        i64::from(self.size.0) * i64::from(self.dpi.1) > i64::from(self.size.1) * i64::from(self.dpi.0)
    }

    /// The same sheet turned a quarter (as the driver lays it out in the other orientation: the
    /// top margin becomes the left one).
    pub fn turned(self) -> Paper {
        let (x, y, w, h) = self.printable;
        Paper {
            size: (self.size.1, self.size.0),
            printable: (y, (self.size.0 - x - w).max(0), h, w),
            dpi: (self.dpi.1, self.dpi.0),
        }
    }

    /// This sheet in the orientation asked for.
    pub fn oriented(self, landscape: bool) -> Paper {
        if self.landscape() == landscape { self } else { self.turned() }
    }

    pub fn from_dc(dc: windows::Win32::Graphics::Gdi::HDC) -> Option<Self> {
        let cap = |i| unsafe { GetDeviceCaps(Some(dc), i) };
        let p = Self {
            size: (cap(PHYSICALWIDTH), cap(PHYSICALHEIGHT)),
            printable: (cap(PHYSICALOFFSETX), cap(PHYSICALOFFSETY), cap(HORZRES), cap(VERTRES)),
            dpi: (cap(LOGPIXELSX), cap(LOGPIXELSY)),
        };
        let (x, y, w, h) = p.printable;
        (x >= 0
            && y >= 0
            && w > 0
            && h > 0
            && i64::from(x) + i64::from(w) <= i64::from(p.size.0) + 1
            && i64::from(y) + i64::from(h) <= i64::from(p.size.1) + 1
            && p.dpi.0 > 0
            && p.dpi.1 > 0)
            .then_some(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore] // (talks to the printers installed here)
    fn printers_here() {
        for p in list() {
            let s = Setup::load(&p.name);
            println!("{p:?} color={:?} paper={:?}", s.as_ref().map(|s| s.color_device()), s.as_ref().and_then(|s| s.paper()));
            // a device context with these settings can be made (nothing is sent: no document is started)
            let dc = s.as_ref().and_then(|s| s.dc(false));
            println!("  form={:?} dc={}", s.as_ref().map(|s| s.form()), dc.is_some());
            if let Some(dc) = dc {
                unsafe { let _ = DeleteDC(windows::Win32::Graphics::Gdi::HDC(dc as *mut _)); }
            }
        }
    }
}
