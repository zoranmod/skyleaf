//! Feed Windows' JPEG and PNG decoders from a bounded read-ahead window.
//! Small, distant PNG header probes must not displace the pixel stream.
//! WIC still handles all scaling, colour conversion and EXIF orientation.
use std::{
    ffi::c_void,
    fs::File,
    io::Seek,
    os::windows::fs::FileExt,
    path::Path,
    sync::Mutex,
};
use windows::{
    Win32::Foundation::{
        E_NOTIMPL, E_POINTER, S_FALSE, S_OK, STG_E_ACCESSDENIED, STG_E_INVALIDFUNCTION, STG_E_READFAULT,
    },
    Win32::System::Com::{
        ISequentialStream_Impl, IStream, IStream_Impl, LOCKTYPE, STATFLAG, STATSTG, STGC,
        STGTY_STREAM, STREAM_SEEK, STREAM_SEEK_CUR, STREAM_SEEK_END, STREAM_SEEK_SET,
    },
    core::{HRESULT, Ref, Result, implement},
};

use super::wic::{Codec, Frame};

pub(super) fn is_jpeg(path: &Path) -> bool {
    path.extension().is_some_and(|e| ["jpg", "jpeg", "jfif", "jpe"].iter().any(|ext| e.eq_ignore_ascii_case(ext)))
}

pub(super) fn is_png(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"))
}

pub(super) fn open(codec: &Codec, path: &Path) -> Result<Frame> {
    open_file(codec, path, File::open(path)?)
}

pub(super) fn open_file(codec: &Codec, path: &Path, file: File) -> Result<Frame> {
    open_noting(codec, path, file).map(|(frame, _)| frame)
}

/// The flag is true only when WIC accepted the buffered path.
pub(super) fn open_noting(codec: &Codec, path: &Path, mut file: File) -> Result<(Frame, bool)> {
    let (jpeg, png) = (is_jpeg(path), is_png(path));
    if (jpeg || png) && let Ok(info) = file.metadata()
        && info.is_file() && info.len() >= 2 * 1024 * 1024
        && let Ok(copy) = file.try_clone()
    {
        // Both handles refer to the same file. The frame keeps one for
        // identity checks, while the stream owns the other for reads.
        let stream = buffered(copy, info.len(), png);
        let opened = if jpeg { codec.jpeg(&stream) } else { codec.png_stream(&stream, &mut file) };
        if let Ok(frame) = opened {
            return Ok((frame.with_file(file), true));
        }
        // Misnamed images and codecs that need another stream interface
        // still get normal format detection on this same open file.
        drop(stream);
        file.rewind()?;
    }
    codec.open_file(path, file).map(|frame| (frame, false))
}

const READ_AHEAD: usize = 256 * 1024;
const PROBE: usize = 64;

fn buffered(file: File, len: u64, png: bool) -> IStream {
    let cursor = Cursor { pos: 0, start: 0, valid: 0, bytes: vec![0; READ_AHEAD] };
    Reader { file, cursor: Mutex::new(cursor), len, png }.into()
}

struct Cursor {
    pos: u64,
    start: u64,
    valid: usize,
    bytes: Vec<u8>,
}

impl Cursor {
    fn chunk<'a>(&'a mut self, file: &File, count: usize, scratch: &'a mut [u8]) -> std::io::Result<&'a [u8]> {
        if let Some(n) = self.pos.checked_sub(self.start).filter(|n| *n < self.valid as u64) {
            return Ok(&self.bytes[n as usize..self.valid]);
        }
        // WIC seeks back to IDAT headers as it decodes. Fetch an isolated
        // header directly, leaving the next quarter MiB of pixels in place.
        if count <= scratch.len() {
            let n = file.seek_read(&mut scratch[..count], self.pos)?;
            return Ok(&scratch[..n]);
        }
        self.valid = 0;
        self.start = self.pos;
        self.valid = file.seek_read(&mut self.bytes, self.start)?;
        Ok(&self.bytes[..self.valid])
    }
}

/// Read-only IStream subset retained by WIC for the lifetime of the decoder.
#[implement(IStream, Agile = false)]
struct Reader {
    file: File,
    cursor: Mutex<Cursor>,
    len: u64,
    png: bool,
}

impl ISequentialStream_Impl for Reader_Impl {
    fn Read(&self, dst: *mut c_void, count: u32, read: *mut u32) -> HRESULT {
        if !read.is_null() { unsafe { *read = 0 }; }
        if count == 0 { return S_OK; }
        if dst.is_null() { return E_POINTER; }
        let Ok(mut cursor) = self.cursor.lock() else { return STG_E_READFAULT };
        let limit = self.len.saturating_sub(cursor.pos).min(u64::from(count)) as usize;
        let mut scratch = [0; PROBE];
        let scratch = if self.png { &mut scratch[..] } else { &mut [] };
        let mut done = 0;
        while done < limit {
            let Ok(src) = cursor.chunk(&self.file, limit - done, scratch) else { return STG_E_READFAULT };
            if src.is_empty() { return S_FALSE; }
            let n = src.len().min(limit - done);
            // ISequentialStream supplies count writable (possibly uninitialized)
            // bytes, disjoint from the private read-ahead buffer.
            unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), dst.cast::<u8>().add(done), n) };
            cursor.pos += n as u64;
            done += n;
            if !read.is_null() { unsafe { *read = done as u32 }; }
        }
        if done == count as usize { S_OK } else { S_FALSE }
    }

    fn Write(&self, _: *const c_void, _: u32, written: *mut u32) -> HRESULT {
        if !written.is_null() { unsafe { *written = 0 }; }
        STG_E_ACCESSDENIED
    }
}

impl IStream_Impl for Reader_Impl {
    fn Seek(&self, offset: i64, origin: STREAM_SEEK, out: *mut u64) -> Result<()> {
        let mut cursor = self.cursor.lock().map_err(|_| STG_E_READFAULT)?;
        let pos = cursor.pos;
        let base = match origin {
            STREAM_SEEK_SET => 0,
            STREAM_SEEK_CUR => pos,
            STREAM_SEEK_END => self.len,
            _ => return Err(STG_E_INVALIDFUNCTION.into()),
        };
        let target = base.checked_add_signed(offset).filter(|p| *p <= i64::MAX as u64).ok_or(STG_E_INVALIDFUNCTION)?;
        cursor.pos = target;
        if !out.is_null() { unsafe { *out = target }; }
        Ok(())
    }

    fn Stat(&self, out: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        if out.is_null() { return Err(E_POINTER.into()); }
        unsafe { *out = STATSTG { r#type: STGTY_STREAM.0 as u32, cbSize: self.len, ..Default::default() } };
        Ok(())
    }

    fn SetSize(&self, _: u64) -> Result<()> { Err(STG_E_ACCESSDENIED.into()) }
    fn CopyTo(&self, _: Ref<IStream>, _: u64, _: *mut u64, _: *mut u64) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn Commit(&self, _: &STGC) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn Revert(&self) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn Clone(&self) -> Result<IStream> { Err(E_NOTIMPL.into()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::STATFLAG_NONAME;

    #[test]
    fn buffered_reads_honour_seeks_short_reads_and_eof() {
        let path = std::env::temp_dir().join(format!("skyleaf-stream-{}.bin", std::process::id()));
        let data: Vec<u8> = (0..550_003).map(|i| (i % 251) as u8).collect();
        std::fs::write(&path, &data).unwrap();
        let stream = buffered(File::open(&path).unwrap(), data.len() as u64, true);
        let mut dst = vec![0u8; 530_001];
        let mut read = 0;
        let mut pos = 0;
        let mut stat = STATSTG::default();
        unsafe {
            stream.Stat(&mut stat, STATFLAG_NONAME).unwrap();
            assert_eq!((stat.r#type, stat.cbSize), (STGTY_STREAM.0 as u32, data.len() as u64));
            assert_eq!(stream.Read(dst.as_mut_ptr().cast(), dst.len() as u32, Some(&mut read)), S_OK);
            assert_eq!(read as usize, dst.len());
            assert_eq!(dst, &data[..dst.len()]);
            stream.Seek(-64, STREAM_SEEK_CUR, Some(&mut pos)).unwrap();
            assert_eq!(pos, 529_937);
            assert_eq!(stream.Read(dst.as_mut_ptr().cast(), 16, None), S_OK);
            assert_eq!(&dst[..16], &data[529_937..529_953]);
            // An in-place append cannot change the stream size reported by Stat.
            std::io::Write::write_all(&mut File::options().append(true).open(&path).unwrap(), b"new tail").unwrap();
            stream.Seek(1, STREAM_SEEK_END, None).unwrap();
            assert_eq!(stream.Read(dst.as_mut_ptr().cast(), 2, Some(&mut read)), S_FALSE);
            assert_eq!(read, 0);
            stream.Seek(-5, STREAM_SEEK_END, None).unwrap();
            assert_eq!(stream.Read(dst.as_mut_ptr().cast(), 7, Some(&mut read)), S_FALSE);
            assert_eq!(read, 5);
            assert_eq!(&dst[..5], &data[data.len() - 5..]);
            assert_eq!(stream.Read(dst.as_mut_ptr().cast(), 1, Some(&mut read)), S_FALSE);
            assert_eq!(read, 0);
            stream.Seek(8, STREAM_SEEK_SET, None).unwrap();
            assert!(stream.Seek(-9, STREAM_SEEK_CUR, None).is_err());
            assert!(stream.Seek(i64::MAX, STREAM_SEEK_CUR, None).is_err());
            assert_eq!(stream.Read(dst.as_mut_ptr().cast(), 100, None), S_OK);
            assert_eq!(&dst[..100], &data[8..108]);
            assert!(stream.Write(dst.as_ptr().cast(), 1, None).is_err());
        }
        drop(stream);
        std::fs::remove_file(path).unwrap();
    }
}
