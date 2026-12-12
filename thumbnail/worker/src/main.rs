#![windows_subsystem = "windows"]
//! One document per process. The supervisor assigns an OS memory/process limit
//! before resuming this executable and closes the job on its wall-clock deadline.
mod pdf;
#[path = "../../src/protocol.rs"]
#[allow(dead_code)]
mod protocol;
#[path = "../../../src/photo/wic.rs"]
#[allow(dead_code)]
mod wic;
use std::{process::ExitCode, ptr};
use windows::{
    Win32::{
        Foundation::{CloseHandle, E_FAIL, E_INVALIDARG, E_OUTOFMEMORY, HANDLE},
        System::{
            Com::{
                COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize, IStream,
                Marshal::CoUnmarshalInterface, STATFLAG_DEFAULT, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
            },
            Memory::{
                FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW,
                UnmapViewOfFile,
            },
        },
        UI::Shell::SHCreateMemStream,
    },
    core::{Error, PCWSTR, Result},
};

#[derive(Clone, Copy)]
struct Region {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}
impl Region {
    fn fits(self, (w, h): (u32, u32)) -> bool {
        self.width > 0
            && self.height > 0
            && self.x.checked_add(self.width).is_some_and(|r| r <= w)
            && self.y.checked_add(self.height).is_some_and(|b| b <= h)
    }
}
struct Pixels {
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}
struct View(HANDLE, MEMORY_MAPPED_VIEW_ADDRESS);
impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.1);
            let _ = CloseHandle(self.0);
        }
    }
}
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

fn remote_stream(name: &str) -> bool {
    // A Shell stream can be unnamed (e.g. an in-memory virtual item). No
    // document path is ever opened. Where a name is supplied, reject UNC,
    // mapped network drives and URL sources before reading document bytes.
    let path = name.strip_prefix(r"\\?\").unwrap_or(name);
    if path.starts_with(r"\\")
        || path.starts_with("//")
        || path.get(..4).is_some_and(|p| p.eq_ignore_ascii_case(r"UNC\"))
        || path.contains("://")
    {
        return true;
    }
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let root = [u16::from(bytes[0]), u16::from(b':'), u16::from(b'\\'), 0];
        const DRIVE_REMOTE: u32 = 4;
        return unsafe { windows::Win32::Storage::FileSystem::GetDriveTypeW(PCWSTR(root.as_ptr())) }
            == DRIVE_REMOTE;
    }
    false
}

/// Fills `out` from `pos`. A Shell stream may return fewer bytes than asked.
fn read_at(stream: &IStream, pos: u64, out: &mut [u8]) -> Result<()> {
    unsafe { stream.Seek(pos as i64, STREAM_SEEK_SET, None)? };
    let mut total = 0;
    while total < out.len() {
        let count = (out.len() - total).min(64 * 1024) as u32;
        let mut n = 0;
        unsafe { stream.Read(out[total..].as_mut_ptr().cast(), count, Some(&mut n)) }.ok()?;
        if n == 0 || n > count {
            return Err(E_FAIL.into());
        }
        total += n as usize;
    }
    Ok(())
}

/// The length of a local, non-empty stream.
fn input_len(stream: &IStream) -> Result<u64> {
    let mut stat = STATSTG::default();
    unsafe {
        if stream.Stat(&mut stat, STATFLAG_DEFAULT).is_err() {
            stream.Stat(&mut stat, STATFLAG_NONAME)?;
        }
        if !stat.pwcsName.is_null() {
            let remote = remote_stream(&String::from_utf16_lossy(stat.pwcsName.as_wide()));
            CoTaskMemFree(Some(stat.pwcsName.0.cast()));
            if remote {
                return Err(E_INVALIDARG.into());
            }
        }
    }
    if stat.cbSize == 0 {
        return Err(E_INVALIDARG.into());
    }
    Ok(stat.cbSize)
}

/// A PDF is read page by page from the stream and may be large. A photo is
/// decoded from memory, so it must fit within `MAX_INPUT`.
fn render(stream: &IStream, len: u64, edge: u32) -> Result<(Pixels, u32)> {
    let mut head = [0u8; 1024];
    let head = &mut head[..len.min(1024) as usize];
    read_at(stream, 0, head)?;
    if head.windows(5).any(|t| t == b"%PDF-") {
        return pdf::first_page(stream, len, edge).map(|p| (p, 1));
    }
    if len > protocol::MAX_INPUT {
        return Err(E_INVALIDARG.into());
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len as usize).map_err(|_| Error::from(E_OUTOFMEMORY))?;
    bytes.resize(len as usize, 0);
    read_at(stream, 0, &mut bytes)?;
    let codec = wic::Codec::new()?;
    let frame = codec.open_bytes(&bytes)?;
    let (w, h) = frame.size();
    if u64::from(w) * u64::from(h) > 120_000_000 {
        return Err(E_INVALIDARG.into());
    }
    let mut p = codec.decode(&frame, None, Some((edge, edge)), 0)?;
    let mut mode = 1;
    for pixel in p.bytes.chunks_exact_mut(4) {
        let a = u16::from(pixel[3]);
        if a != 255 {
            mode = 2;
            for value in &mut pixel[..3] {
                *value = ((u16::from(*value) * a + 127) / 255) as u8;
            }
        }
    }
    Ok((p, mode))
}

fn run() -> Result<()> {
    use windows::Win32::System::{
        Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode},
        LibraryLoader::{
            LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
        },
    };
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32)?;
    }
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some("--render") {
        return Err(E_INVALIDARG.into());
    }
    let nonce = args
        .next()
        .filter(|n| n.len() == 32 && n.bytes().all(|v| v.is_ascii_hexdigit()))
        .ok_or(E_INVALIDARG)?;
    let edge = args.next().and_then(|a| a.parse::<u32>().ok()).ok_or(E_INVALIDARG)?;
    let size = protocol::map_len(edge).ok_or(E_INVALIDARG)?;
    if args.next().is_some() {
        return Err(E_INVALIDARG.into());
    }
    let mut name: Vec<_> = format!("Local\\SkyleafThumb-{nonce}").encode_utf16().collect();
    name.push(0);
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
    let _apartment = Apartment;
    let access = FILE_MAP_READ | FILE_MAP_WRITE;
    let mapping = unsafe { OpenFileMappingW(access.0, false, PCWSTR(name.as_ptr())) }?;
    let address = unsafe { MapViewOfFile(mapping, access, 0, 0, size) };
    if address.Value.is_null() {
        unsafe {
            let _ = CloseHandle(mapping);
        }
        return Err(E_FAIL.into());
    }
    let _view = View(mapping, address);
    let ptr = address.Value.cast::<u8>();
    let packet_len = unsafe { ptr.cast::<u32>().read_volatile() } as usize;
    if !(1..=protocol::PACKET).contains(&packet_len) {
        return Err(E_FAIL.into());
    }
    let packet = unsafe { std::slice::from_raw_parts(ptr.add(16), packet_len) };
    let packed = unsafe { SHCreateMemStream(Some(packet)) }.ok_or(E_OUTOFMEMORY)?;
    let source: IStream = unsafe { CoUnmarshalInterface(&packed) }?;
    let len = input_len(&source)?;
    let (pixels, mode) = render(&source, len, edge)?;
    drop(source);
    if pixels.width == 0
        || pixels.height == 0
        || pixels.width > edge
        || pixels.height > edge
        || pixels.bytes.len() != pixels.width as usize * pixels.height as usize * 4
    {
        return Err(E_FAIL.into());
    }
    unsafe {
        ptr::copy_nonoverlapping(pixels.bytes.as_ptr(), ptr.add(protocol::PIXELS), pixels.bytes.len());
        let header = ptr.cast::<u32>();
        header.add(1).write_volatile(pixels.width);
        header.add(2).write_volatile(pixels.height);
        header.add(3).write_volatile(mode);
    }
    Ok(())
}
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_named_network_sources_without_opening_them() {
        for name in [
            r"\\server\share\file.pdf",
            r"\\?\UNC\server\share\f.pdf",
            "https://example.invalid/f",
            "//server/share",
        ] {
            assert!(remote_stream(name));
        }
        assert!(!remote_stream("an in-memory item"));
    }
    #[test]
    fn request_limit_matches_the_mapped_pixel_area() {
        assert!(protocol::map_len(0).is_none());
        assert_eq!(protocol::map_len(2048), Some(protocol::PIXELS + 2048 * 2048 * 4));
        assert!(protocol::map_len(2049).is_none());
    }
}
