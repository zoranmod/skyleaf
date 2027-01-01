//! Windows file dialogs (blocking, run on their own thread).

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use crate::forms::{FileStamp, SaveTarget};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
use windows::Win32::UI::Shell::{
    FDEOR_DEFAULT, FDESVR_DEFAULT, FDE_OVERWRITE_RESPONSE, FDE_SHAREVIOLATION_RESPONSE,
    IFileDialog, IFileDialogEvents, IFileDialogEvents_Impl, IShellItem,
};
use windows::core::{Ref, Result, implement, w};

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
    open(owner, false, None)
}

pub fn open_text(owner: isize) -> Option<PathBuf> {
    open(owner, true, None)
}

pub fn drafts(owner: isize, folder: &std::path::Path) -> Option<PathBuf> {
    open(owner, true, Some(folder))
}

fn open(owner: isize, text: bool, folder: Option<&std::path::Path>) -> Option<PathBuf> {
    let _com = ComScope::new();
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let text_filter = COMDLG_FILTERSPEC { pszName: w!("Text files"), pszSpec: w!("*.txt;*.md;*.log") };
        let filters = [
            COMDLG_FILTERSPEC { pszName: w!("PDFs, photos and text"), pszSpec: w!("*.txt;*.md;*.log;*.pdf;*.jpg;*.jpeg;*.jpe;*.jfif;*.png;*.gif;*.bmp;*.dib;*.tif;*.tiff;*.webp;*.ico;*.heic;*.heif;*.avif") },
            COMDLG_FILTERSPEC { pszName: w!("PDF documents"), pszSpec: w!("*.pdf") },
            COMDLG_FILTERSPEC { pszName: w!("Photos"), pszSpec: w!("*.jpg;*.jpeg;*.jpe;*.jfif;*.png;*.gif;*.bmp;*.dib;*.tif;*.tiff;*.webp;*.ico;*.heic;*.heif;*.avif") },
            text_filter,
            COMDLG_FILTERSPEC { pszName: w!("All files"), pszSpec: w!("*.*") },
        ];
        dialog.SetFileTypes(if text { std::slice::from_ref(&text_filter) } else { &filters }).ok()?;
        dialog.SetFileTypeIndex(1).ok()?;
        dialog.SetDefaultExtension(if text { w!("txt") } else { w!("pdf") }).ok()?;
        let opts = dialog.GetOptions().ok()?;
        dialog.SetOptions(opts | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM).ok()?;
        if let Some(folder) = folder {
            use windows::Win32::UI::Shell::SHCreateItemFromParsingName;
            let path = windows::core::HSTRING::from(folder.as_os_str());
            dialog.SetFolder(&SHCreateItemFromParsingName::<_,_,IShellItem>(&path,None).ok()?).ok()?;
        }
        dialog.SetTitle(if folder.is_some() { w!("Open a draft") } else if text { w!("Open a text file") } else { w!("Open a file") }).ok()?;
        dialog.Show(Some(HWND(owner as *mut _))).ok()?;
        shell_path(&dialog.GetResult().ok()?)
    }
}

fn shell_path(item: &IShellItem) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    unsafe {
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = PathBuf::from(std::ffi::OsString::from_wide(name.as_wide()));
        CoTaskMemFree(Some(name.0 as *const _));
        Some(path)
    }
}

// This STA owns both the dialog and its events. Observe the target *before*
// Windows asks about replacing it. Keep the native overwrite confirmation.
type Overwrite = Rc<Cell<Option<(PathBuf, FileStamp)>>>;

#[implement(IFileDialogEvents, Agile = false)]
struct SaveEvents(Overwrite);

impl IFileDialogEvents_Impl for SaveEvents_Impl {
    fn OnOverwrite(&self, _: Ref<IFileDialog>, item: Ref<IShellItem>) -> Result<FDE_OVERWRITE_RESPONSE> {
        let target = item.as_ref().and_then(shell_path).and_then(|p| crate::forms::stamp(&p).map(|id| (p, id)));
        self.0.set(target);
        Ok(FDEOR_DEFAULT)
    }

    fn OnFileOk(&self, _: Ref<IFileDialog>) -> Result<()> { Ok(()) }
    fn OnFolderChanging(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn OnFolderChange(&self, _: Ref<IFileDialog>) -> Result<()> { Ok(()) }
    fn OnSelectionChange(&self, _: Ref<IFileDialog>) -> Result<()> { Ok(()) }
    fn OnTypeChange(&self, _: Ref<IFileDialog>) -> Result<()> { Ok(()) }
    fn OnShareViolation(&self, _: Ref<IFileDialog>, _: Ref<IShellItem>) -> Result<FDE_SHAREVIOLATION_RESPONSE> {
        Ok(FDESVR_DEFAULT)
    }
}

fn selection(path: PathBuf, overwrite: &Overwrite) -> SaveTarget {
    // After declining a replacement one can type a different, unused name.
    let expected = overwrite.take().filter(|(p, _)| crate::forms::same_path(p, &path)).map(|(_, stamp)| stamp);
    SaveTarget::Chosen { path, expected }
}

/// Windows' Save dialog for a PDF: starting in `folder` with `name`; the path chosen (blocks: call
/// it on a thread of its own).
pub fn save_pdf(owner: isize, folder: &std::path::Path, name: &str) -> Option<SaveTarget> {
    save_file(owner, folder, name, SaveKind::Pdf)
}

/// Export never changes the source. The title makes the conversion explicit,
/// particularly for animated, multi-page and high bit depth sources.
pub fn export_png(owner: isize, folder: &std::path::Path, name: &str) -> Option<SaveTarget> {
    save_file(owner, folder, name, SaveKind::Png)
}

pub fn save_text(owner: isize, folder: &std::path::Path, name: &str) -> Option<SaveTarget> {
    save_file(owner, folder, name, SaveKind::Text)
}

enum SaveKind { Pdf, Png, Text }

fn save_file(owner: isize, folder: &std::path::Path, name: &str, kind: SaveKind) -> Option<SaveTarget> {
    use windows::Win32::UI::Shell::{FOS_OVERWRITEPROMPT, FileSaveDialog, IFileSaveDialog, SHCreateItemFromParsingName};
    use windows::core::HSTRING;
    let _com = ComScope::new();
    unsafe {
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let (label, pattern, extension, title) = match kind {
            SaveKind::Png => (w!("PNG image"), w!("*.png"), w!("png"), w!("Export displayed frame as PNG (8-bit, no metadata)")),
            SaveKind::Pdf => (w!("PDF documents"), w!("*.pdf"), w!("pdf"), w!("Save a copy of the PDF")),
            SaveKind::Text => (w!("Text files"), w!("*.txt;*.md;*.log"), w!("txt"), w!("Save note as")),
        };
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: label, pszSpec: pattern }]).ok()?;
        dialog.SetDefaultExtension(extension).ok()?;
        let opts = dialog.GetOptions().ok()?;
        dialog.SetOptions(opts | FOS_OVERWRITEPROMPT | FOS_FORCEFILESYSTEM).ok()?;
        dialog.SetTitle(title).ok()?;
        if !folder.as_os_str().is_empty() && let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(folder.as_os_str()), None) {
            let _ = dialog.SetFolder(&item);
        }
        dialog.SetFileName(&HSTRING::from(name)).ok()?;
        let overwrite = Overwrite::default();
        let events: IFileDialogEvents = SaveEvents(overwrite.clone()).into();
        let cookie = dialog.Advise(&events).ok()?;
        let result = dialog.Show(Some(HWND(owner as *mut _)));
        let _ = dialog.Unadvise(cookie);
        result.ok()?;
        let path = shell_path(&dialog.GetResult().ok()?)?;
        Some(selection(path, &overwrite))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Shell::SHCreateItemFromParsingName;
    use windows::core::HSTRING;

    #[test]
    fn overwrite_event_captures_a_shell_item_before_the_dialog_returns() {
        let _com = ComScope::new();
        let path = std::env::temp_dir().join(format!("skyleaf-dialog-{}.pdf", std::process::id()));
        std::fs::write(&path, b"first").unwrap();
        let before = crate::forms::stamp(&path).unwrap();
        let item: IShellItem = unsafe { SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None) }.unwrap();
        let marker = Overwrite::default();
        let events: IFileDialogEvents = SaveEvents(marker.clone()).into();
        assert_eq!(unsafe { events.OnOverwrite(None, &item) }.unwrap(), FDEOR_DEFAULT);
        std::fs::write(&path, b"changed while confirming").unwrap();
        assert_ne!(crate::forms::stamp(&path), Some(before));
        let upper = path.with_file_name(path.file_name().unwrap().to_ascii_uppercase());
        assert!(matches!(selection(upper, &marker), SaveTarget::Chosen { expected: Some(id), .. } if id == before));
        unsafe { events.OnOverwrite(None, &item) }.unwrap();
        assert!(matches!(selection(path.with_extension("other.pdf"), &marker), SaveTarget::Chosen { expected: None, .. }));
        std::fs::remove_file(path).unwrap();
    }
}
