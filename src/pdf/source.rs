//! The file a document is read from, as PDFium asks for it.

use super::*;

#[repr(C)]
pub(super) struct FileAccess {
    pub(super) len: u32, // (C `unsigned long`: 32 bits on Windows)
    pub(super) get_block: unsafe extern "C" fn(*mut c_void, u32, *mut u8, u32) -> i32,
    pub(super) param: *mut c_void,
}

pub(super) struct Reader {
    pub(super) file: File,
    pub(super) len: u32,
    pub(super) blocks: RefCell<blocks::Blocks>,
}

pub(super) unsafe extern "C" fn get_block(param: *mut c_void, pos: u32, buf: *mut u8, size: u32) -> i32 {
    if size == 0 { return 1; }
    if param.is_null() || buf.is_null() { return 0; }
    let reader = unsafe { &*(param as *const Reader) };
    let out = unsafe { std::slice::from_raw_parts_mut(buf, size as usize) };
    reader.blocks.borrow_mut().read(u64::from(reader.len), u64::from(pos), out, |at, out| read_at(&reader.file, at, out)) as i32
}

fn read_at(file: &File, pos: u64, out: &mut [u8]) -> bool {
    let mut done = 0usize;
    while done < out.len() {
        match file.seek_read(&mut out[done..], pos + done as u64) {
            Ok(0) => return false,
            Ok(n) => done += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    true
}

/// PDFium keeps the input pointers until FPDF_CloseDocument. Own them from
/// before the load attempt, including paths that return an error immediately.
pub(super) enum Input {
    File { reader: *mut Reader, access: *mut FileAccess },
    Snapshot { _bytes: Vec<u8> },
}

impl Drop for Input {
    fn drop(&mut self) {
        if let Self::File { reader, access } = self {
            unsafe {
                drop(Box::from_raw(*access));
                drop(Box::from_raw(*reader));
            }
        }
    }
}

/// A file opened to be read as a PDF. Opening it needs no PDFium, and can take a while on a
/// network drive.
pub struct Source {
    pub(super) file: File,
    pub(super) len: u32,
    pub(super) stamp: Option<crate::forms::FileStamp>,
}

impl Source {
    pub fn open(path: &Path) -> Result<Self, OpenError> {
        let failed = |e: std::io::Error| OpenError::File(e.to_string());
        let file = File::open(path).map_err(failed)?;
        let len = u32::try_from(file.metadata().map_err(failed)?.len()).map_err(|_| OpenError::TooLarge)?;
        let stamp = crate::forms::file_stamp(&file);
        Ok(Self { file, len, stamp })
    }
}
