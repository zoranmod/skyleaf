//! The child has one PDFium document and exits after its one request. Every PDF
//! symbol comes from the module in the sibling DLL's install directory.
//!
//! PDFium reads the document through the Shell's stream on demand, so the size
//! of a PDF does not decide the memory or time a thumbnail needs: the first
//! page usually takes the cross-reference table and a few hundred kilobytes.
use super::{Pixels, read_at};
use std::{
    ffi::{c_char, c_int, c_ulong, c_void},
    os::windows::ffi::OsStrExt,
    ptr,
};
use windows::{
    Win32::{
        Foundation::{E_FAIL, E_INVALIDARG, E_OUTOFMEMORY},
        System::{
            Com::IStream,
            LibraryLoader::{
                GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
            },
        },
    },
    core::{Error, PCWSTR, Result, s},
};
type Handle = *mut c_void;

/// `FPDF_FILEACCESS` keeps the length in an `unsigned long`, 32 bits on Windows.
pub const MAX_LEN: u64 = c_ulong::MAX as u64;
/// PDFium's parser asks for small pieces (often 512 bytes). Each one would be a
/// call into the Shell's process, so reads go through a few 64 KiB blocks.
const BLOCK: u64 = 64 * 1024;
const BLOCKS: usize = 32;

#[repr(C)]
struct FileAccess {
    len: c_ulong,
    get_block: unsafe extern "C" fn(*mut c_void, c_ulong, *mut u8, c_ulong) -> c_int,
    param: *mut c_void,
}

struct Source<'a> {
    stream: &'a IStream,
    len: u64,
    /// Most recently used last.
    blocks: Vec<(u64, Vec<u8>)>,
}
impl Source<'_> {
    fn read(&mut self, pos: u64, out: &mut [u8]) -> Result<()> {
        let end = pos
            .checked_add(out.len() as u64)
            .filter(|&end| end <= self.len)
            .ok_or(E_INVALIDARG)?;
        // Image and font streams arrive in one large request: read those straight.
        if out.len() as u64 >= 4 * BLOCK {
            return read_at(self.stream, pos, out);
        }
        let mut at = pos;
        while at < end {
            let index = at / BLOCK;
            let block = self.block(index)?;
            let offset = (at - index * BLOCK) as usize;
            let n = (block.len() - offset).min((end - at) as usize);
            if n == 0 {
                return Err(E_FAIL.into());
            }
            let from = (at - pos) as usize;
            out[from..from + n].copy_from_slice(&block[offset..offset + n]);
            at += n as u64;
        }
        Ok(())
    }
    fn block(&mut self, index: u64) -> Result<&[u8]> {
        if let Some(i) = self.blocks.iter().position(|(k, _)| *k == index) {
            let hit = self.blocks.remove(i);
            self.blocks.push(hit);
        } else {
            let start = index * BLOCK;
            let len = (self.len - start).min(BLOCK) as usize;
            let mut data = Vec::new();
            data.try_reserve_exact(len).map_err(|_| Error::from(E_OUTOFMEMORY))?;
            data.resize(len, 0);
            read_at(self.stream, start, &mut data)?;
            if self.blocks.len() == BLOCKS {
                self.blocks.remove(0);
            }
            self.blocks.push((index, data));
        }
        Ok(&self.blocks.last().ok_or(E_FAIL)?.1)
    }
}
unsafe extern "C" fn get_block(param: *mut c_void, pos: c_ulong, buf: *mut u8, size: c_ulong) -> c_int {
    if param.is_null() || (buf.is_null() && size != 0) {
        return 0;
    }
    if size == 0 {
        return 1;
    }
    let source = unsafe { &mut *param.cast::<Source>() };
    let out = unsafe { std::slice::from_raw_parts_mut(buf, size as usize) };
    source.read(u64::from(pos), out).is_ok() as c_int
}

pub fn first_page(stream: &IStream, len: u64, edge: u32) -> Result<Pixels> {
    if len == 0 || len > MAX_LEN {
        return Err(E_INVALIDARG.into());
    }
    let path = std::env::current_exe()?.with_file_name("pdfium.dll");
    let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let dll = LoadLibraryExW(
            PCWSTR(wide.as_ptr()),
            None,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )?;
        macro_rules! sym {
            ($name:literal, $ty:ty) => {
                std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(
                    GetProcAddress(dll, s!($name)).ok_or(E_FAIL)?,
                )
            };
        }
        let init = sym!("FPDF_InitLibrary", unsafe extern "system" fn());
        let open = sym!(
            "FPDF_LoadCustomDocument",
            unsafe extern "system" fn(*mut FileAccess, *const c_char) -> Handle
        );
        let load = sym!("FPDF_LoadPage", unsafe extern "system" fn(Handle, i32) -> Handle);
        let width = sym!("FPDF_GetPageWidthF", unsafe extern "system" fn(Handle) -> f32);
        let height = sym!("FPDF_GetPageHeightF", unsafe extern "system" fn(Handle) -> f32);
        let create = sym!(
            "FPDFBitmap_CreateEx",
            unsafe extern "system" fn(i32, i32, i32, Handle, i32) -> Handle
        );
        let draw = sym!(
            "FPDF_RenderPageBitmap",
            unsafe extern "system" fn(Handle, Handle, i32, i32, i32, i32, i32, i32)
        );
        let destroy = sym!("FPDFBitmap_Destroy", unsafe extern "system" fn(Handle));
        let close_page = sym!("FPDF_ClosePage", unsafe extern "system" fn(Handle));
        let close_doc = sym!("FPDF_CloseDocument", unsafe extern "system" fn(Handle));
        let shutdown = sym!("FPDF_DestroyLibrary", unsafe extern "system" fn());
        init();
        struct Guard(Handle, unsafe extern "system" fn(Handle));
        impl Drop for Guard {
            fn drop(&mut self) {
                unsafe { (self.1)(self.0) }
            }
        }
        struct Library(unsafe extern "system" fn());
        impl Drop for Library {
            fn drop(&mut self) {
                unsafe { (self.0)() }
            }
        }
        let _library = Library(shutdown);
        // PDFium keeps both pointers until the document closes; they are
        // declared first so they are dropped after it.
        let mut source = Source {
            stream,
            len,
            blocks: Vec::new(),
        };
        let mut access = FileAccess {
            len: len as c_ulong,
            get_block,
            param: (&mut source as *mut Source).cast(),
        };
        // Without a password PDFium opens what any viewer opens without asking:
        // plain documents and owner-protected ones (printing or copying
        // restricted). A document that needs a password to open fails here.
        let doc = open(&mut access, ptr::null());
        if doc.is_null() {
            return Err(E_FAIL.into());
        }
        let _doc = Guard(doc, close_doc);
        let page = load(doc, 0);
        if page.is_null() {
            return Err(E_FAIL.into());
        }
        let _page = Guard(page, close_page);
        let (w, h) = (width(page), height(page));
        if !w.is_finite() || !h.is_finite() || w <= 0. || h <= 0. || w.max(h) > 1_000_000. {
            return Err(E_INVALIDARG.into());
        }
        let k = edge as f64 / f64::from(w.max(h));
        let (w, h) = (
            ((w as f64 * k).round() as u32).clamp(1, edge),
            ((h as f64 * k).round() as u32).clamp(1, edge),
        );
        let len = (w * h * 4) as usize;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len).map_err(|_| Error::from(E_OUTOFMEMORY))?;
        bytes.resize(len, 255);
        let bitmap = create(w as i32, h as i32, 4, bytes.as_mut_ptr().cast(), (w * 4) as i32);
        if bitmap.is_null() {
            return Err(E_FAIL.into());
        }
        let _bitmap = Guard(bitmap, destroy);
        draw(bitmap, page, 0, 0, w as i32, h as i32, 0, 1);
        Ok(Pixels {
            width: w,
            height: h,
            bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Shell::SHCreateMemStream;
    #[test]
    fn blocks_return_the_same_bytes_as_the_stream() {
        // Not a multiple of the block size, so the last block is short.
        let data: Vec<u8> = (0..BLOCK as usize * 40 + 777).map(|i| (i * 31 % 251) as u8).collect();
        let stream = unsafe { SHCreateMemStream(Some(&data)) }.unwrap();
        let mut source = Source {
            stream: &stream,
            len: data.len() as u64,
            blocks: Vec::new(),
        };
        let mut seed = 7u64;
        for _ in 0..2000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let pos = (seed >> 33) % data.len() as u64;
            let max = [512, 3 * BLOCK, 5 * BLOCK][(seed % 3) as usize];
            let len = ((seed >> 7) % max).min(data.len() as u64 - pos) as usize;
            let mut out = vec![0; len];
            source.read(pos, &mut out).unwrap();
            assert_eq!(out, data[pos as usize..pos as usize + len]);
            assert!(source.blocks.len() <= BLOCKS);
        }
        let mut past = [0u8; 2];
        assert!(source.read(data.len() as u64 - 1, &mut past).is_err());
    }
}
