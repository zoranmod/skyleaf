//! The child has one PDFium document and exits after its one request. Every PDF
//! symbol comes from the module in the sibling DLL's install directory.
use super::Pixels;
use std::{
    ffi::{c_char, c_void},
    os::windows::ffi::OsStrExt,
    ptr,
};
use windows::{
    Win32::{
        Foundation::{E_FAIL, E_INVALIDARG, E_OUTOFMEMORY},
        System::LibraryLoader::{
            GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
        },
    },
    core::{Error, PCWSTR, Result, s},
};
type Handle = *mut c_void;
pub fn first_page(bytes: &[u8], edge: u32) -> Result<Pixels> {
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
            "FPDF_LoadMemDocument64",
            unsafe extern "system" fn(*const c_void, usize, *const c_char) -> Handle
        );
        let security = sym!(
            "FPDF_GetSecurityHandlerRevision",
            unsafe extern "system" fn(Handle) -> i32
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
        let doc = open(bytes.as_ptr().cast(), bytes.len(), ptr::null());
        if doc.is_null() {
            return Err(E_FAIL.into());
        }
        let _doc = Guard(doc, close_doc);
        // Some owner-protected documents open with an empty user password.
        // Explorer must still display their default icon.
        if security(doc) != -1 {
            return Err(E_FAIL.into());
        }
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
