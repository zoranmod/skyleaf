//! Windows file dialogs (blocking, run on their own thread).

use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
use windows::core::w;

/// COM on this thread for as long as it lives (paired with CoUninitialize when it worked).
pub struct ComScope(bool);

impl ComScope {
    pub fn new() -> ComScope {
        ComScope(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for ComScope {
    fn drop(&mut self) {
        if self.0 {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

pub fn open_file(owner: isize) -> Option<PathBuf> {
    let _com = ComScope::new();
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let filters = [
            COMDLG_FILTERSPEC { pszName: w!("PDFs and photos"), pszSpec: w!("*.pdf;*.jpg;*.jpeg;*.jpe;*.jfif;*.png;*.gif;*.bmp;*.dib;*.tif;*.tiff;*.webp;*.ico;*.heic;*.heif;*.avif") },
            COMDLG_FILTERSPEC { pszName: w!("PDF documents"), pszSpec: w!("*.pdf") },
            COMDLG_FILTERSPEC { pszName: w!("Photos"), pszSpec: w!("*.jpg;*.jpeg;*.jpe;*.jfif;*.png;*.gif;*.bmp;*.dib;*.tif;*.tiff;*.webp;*.ico;*.heic;*.heif;*.avif") },
            COMDLG_FILTERSPEC { pszName: w!("All files"), pszSpec: w!("*.*") },
        ];
        dialog.SetFileTypes(&filters).ok()?;
        dialog.SetFileTypeIndex(1).ok()?;
        dialog.SetDefaultExtension(w!("pdf")).ok()?;
        let opts = dialog.GetOptions().ok()?;
        dialog.SetOptions(opts | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM).ok()?;
        dialog.SetTitle(w!("Open a file")).ok()?;
        dialog.Show(Some(HWND(owner as *mut _))).ok()?;
        let item = dialog.GetResult().ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = PathBuf::from(<std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(name.as_wide()));
        CoTaskMemFree(Some(name.0 as *const _));
        Some(path)
    }
}

/// Windows' Save dialog for a PDF: starting in `folder` with `name`; the path chosen (blocks: call
/// it on a thread of its own).
pub fn save_pdf(owner: isize, folder: &std::path::Path, name: &str) -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{FOS_OVERWRITEPROMPT, FileSaveDialog, IFileSaveDialog, IShellItem, SHCreateItemFromParsingName};
    use windows::core::HSTRING;
    let _com = ComScope::new();
    unsafe {
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let filters = [COMDLG_FILTERSPEC { pszName: w!("PDF documents"), pszSpec: w!("*.pdf") }];
        dialog.SetFileTypes(&filters).ok()?;
        dialog.SetDefaultExtension(w!("pdf")).ok()?;
        let opts = dialog.GetOptions().ok()?;
        dialog.SetOptions(opts | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM).ok()?;
        dialog.SetTitle(w!("Save a copy of the PDF")).ok()?;
        if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(folder.as_os_str()), None) {
            let _ = dialog.SetFolder(&item);
        }
        dialog.SetFileName(&HSTRING::from(name)).ok()?;
        dialog.Show(Some(HWND(owner as *mut _))).ok()?;
        let item = dialog.GetResult().ok()?;
        let path = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let out = PathBuf::from(<std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(path.as_wide()));
        CoTaskMemFree(Some(path.0 as *const _));
        Some(out)
    }
}
