//! A scoped Windows bitmap shared by floating panels and the clean zoom cover.
//! No screen DC or GDI allocation is retained after the owning image goes away.

use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GdiFlush, HBITMAP, HDC, SelectObject,
};

/// A 32-bit top-down bitmap Windows can draw with, and its pixels.
pub(crate) struct Dib {
    pub(crate) dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u32,
    pub(crate) size: (i32, i32),
}

impl Dib {
    pub(crate) fn handle(&self) -> HBITMAP { self.bitmap }
    pub(crate) fn new(w: i32, h: i32) -> Option<Self> {
        // Surfaces are optional. Bound allocations and signed index arithmetic.
        if w <= 0 || h <= 0 || i64::from(w) * i64::from(h) > 64 * 1024 * 1024 {
            return None;
        }
        unsafe {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            if bits.is_null() {
                let _ = DeleteObject(bitmap.into());
                return None;
            }
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() || SelectObject(dc, bitmap.into()).is_invalid() {
                if !dc.is_invalid() { let _ = DeleteDC(dc); }
                let _ = DeleteObject(bitmap.into());
                return None;
            }
            Some(Self { dc, bitmap, bits: bits.cast(), size: (w, h) })
        }
    }

    /// Flush queued GDI draws before reading from this bitmap on the CPU.
    pub(crate) fn bytes(&mut self) -> Option<&[u8]> {
        if !unsafe { GdiFlush() }.as_bool() {
            return None;
        }
        let len = (self.size.0 * self.size.1) as usize * 4;
        // The DIB is top-down, 32 bpp, with no row padding. The returned
        // borrow rules out another write or teardown while the slice is live.
        Some(unsafe { std::slice::from_raw_parts(self.bits.cast(), len) })
    }

    /// The pixels to read, once nothing draws into them any more.
    pub(crate) fn view(&self) -> &[u32] {
        unsafe { std::slice::from_raw_parts(self.bits, (self.size.0 * self.size.1) as usize) }
    }

    pub(crate) fn pixels(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.size.0 * self.size.1) as usize) }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Gdi::{PatBlt, WHITENESS};

    #[test]
    fn bounded_top_down_surface_is_shared_with_gdi() {
        for (w, h) in [(0, 1), (-1, 8), (8, 0), (1, i32::MIN), (i32::MAX, i32::MAX)] {
            assert!(Dib::new(w, h).is_none());
        }
        let mut surface = Dib::new(3, 2).unwrap();
        surface.pixels().fill(0);
        assert!(unsafe { PatBlt(surface.dc, 0, 1, 3, 1, WHITENESS) }.as_bool());
        let bytes = surface.bytes().unwrap();
        assert_eq!(bytes.len(), 24);
        assert_eq!(bytes[..12], [0; 12]);
        assert_eq!(bytes[12..15], [255; 3]);
    }
}
