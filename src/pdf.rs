//! PDFium, loaded at run time from the pdfium.dll next to the exe, and the one thread that uses it
//! (PDFium is not thread-safe). The window asks for tiles; this thread renders the newest wishes
//! first, opens documents and prints, and sends the results back over a channel.

use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, c_void};
use std::fs::File;
use std::os::windows::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use gpui::RenderImage;
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};
use windows::core::{HSTRING, PCSTR};

use crate::forms::{FormInfo, MemWriter, SaveError, Writer};
use crate::trace;

type FDoc = *mut c_void;
type FPage = *mut c_void;
type FBitmap = *mut c_void;
type FText = *mut c_void;
type FLink = *mut c_void;
type FDest = *mut c_void;
type FAction = *mut c_void;
type FWebLinks = *mut c_void;
type FBookmark = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct RectF {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

#[repr(C)]
struct FileAccess {
    len: u32, // (C `unsigned long`: 32 bits on Windows)
    get_block: unsafe extern "C" fn(*mut c_void, u32, *mut u8, u32) -> i32,
    param: *mut c_void,
}

#[repr(C)]
#[derive(Default)]
struct SizeF {
    w: f32,
    h: f32,
}

const FPDF_ANNOT: i32 = 0x01;
const FPDF_PRINTING: i32 = 0x800;
const FPDF_GRAYSCALE: i32 = 0x08;
const BITMAP_BGRA: i32 = 4;

/// The PDFium functions Skyleaf uses.
pub struct Api {
    module: HMODULE,
    destroy: unsafe extern "system" fn(),
    load_custom: unsafe extern "system" fn(*mut FileAccess, *const c_char) -> FDoc,
    last_error: unsafe extern "system" fn() -> u32,
    permissions: unsafe extern "system" fn(FDoc) -> u32,
    page_count: unsafe extern "system" fn(FDoc) -> i32,
    page_size: unsafe extern "system" fn(FDoc, i32, *mut SizeF) -> i32,
    load_page: unsafe extern "system" fn(FDoc, i32) -> FPage,
    close_page: unsafe extern "system" fn(FPage),
    close_doc: unsafe extern "system" fn(FDoc),
    bitmap_create: unsafe extern "system" fn(i32, i32, i32, *mut c_void, i32) -> FBitmap,
    bitmap_fill: unsafe extern "system" fn(FBitmap, i32, i32, i32, i32, u32) -> i32,
    bitmap_destroy: unsafe extern "system" fn(FBitmap),
    render_bitmap: unsafe extern "system" fn(FBitmap, FPage, i32, i32, i32, i32, i32, i32),
    render_dc: unsafe extern "system" fn(*mut c_void, FPage, i32, i32, i32, i32, i32, i32) -> i32,
    meta_text: unsafe extern "system" fn(FDoc, *const c_char, *mut c_void, u32) -> u32,
    text_load: unsafe extern "system" fn(FPage) -> FText,
    text_close: unsafe extern "system" fn(FText),
    text_count: unsafe extern "system" fn(FText) -> i32,
    text_unicode: unsafe extern "system" fn(FText, i32) -> u32,
    text_count_rects: unsafe extern "system" fn(FText, i32, i32) -> i32,
    text_rect: unsafe extern "system" fn(FText, i32, *mut f64, *mut f64, *mut f64, *mut f64) -> i32,
    page_to_device: unsafe extern "system" fn(FPage, i32, i32, i32, i32, i32, f64, f64, *mut i32, *mut i32) -> i32,
    text_loose_box: unsafe extern "system" fn(FText, i32, *mut RectF) -> i32,
    link_enumerate: unsafe extern "system" fn(FPage, *mut i32, *mut FLink) -> i32,
    link_rect: unsafe extern "system" fn(FLink, *mut RectF) -> i32,
    link_dest: unsafe extern "system" fn(FDoc, FLink) -> FDest,
    link_action: unsafe extern "system" fn(FLink) -> FAction,
    action_type: unsafe extern "system" fn(FAction) -> u32,
    action_dest: unsafe extern "system" fn(FDoc, FAction) -> FDest,
    action_uri: unsafe extern "system" fn(FDoc, FAction, *mut c_void, u32) -> u32,
    dest_page: unsafe extern "system" fn(FDoc, FDest) -> i32,
    dest_location: unsafe extern "system" fn(FDest, *mut i32, *mut i32, *mut i32, *mut f32, *mut f32, *mut f32) -> i32,
    web_load: unsafe extern "system" fn(FText) -> FWebLinks,
    web_count: unsafe extern "system" fn(FWebLinks) -> i32,
    web_url: unsafe extern "system" fn(FWebLinks, i32, *mut u16, i32) -> i32,
    web_count_rects: unsafe extern "system" fn(FWebLinks, i32) -> i32,
    web_rect: unsafe extern "system" fn(FWebLinks, i32, i32, *mut f64, *mut f64, *mut f64, *mut f64) -> i32,
    web_close: unsafe extern "system" fn(FWebLinks),
    bm_first: unsafe extern "system" fn(FDoc, FBookmark) -> FBookmark,
    bm_next: unsafe extern "system" fn(FDoc, FBookmark) -> FBookmark,
    bm_title: unsafe extern "system" fn(FBookmark, *mut c_void, u32) -> u32,
    bm_dest: unsafe extern "system" fn(FDoc, FBookmark) -> FDest,
    bm_action: unsafe extern "system" fn(FBookmark) -> FAction,
    // forms
    form_type: unsafe extern "system" fn(FDoc) -> i32,
    form_init: unsafe extern "system" fn(FDoc, *mut FormInfo) -> FForm,
    form_exit: unsafe extern "system" fn(FForm),
    form_after_load: unsafe extern "system" fn(FPage, FForm),
    form_before_close: unsafe extern "system" fn(FPage, FForm),
    ffl_draw: unsafe extern "system" fn(FForm, FBitmap, FPage, i32, i32, i32, i32, i32, i32),
    form_hl_color: unsafe extern "system" fn(FForm, i32, u32),
    form_hl_alpha: unsafe extern "system" fn(FForm, u8),
    form_mouse_move: unsafe extern "system" fn(FForm, FPage, i32, f64, f64) -> i32,
    form_mouse_down: unsafe extern "system" fn(FForm, FPage, i32, f64, f64) -> i32,
    form_mouse_up: unsafe extern "system" fn(FForm, FPage, i32, f64, f64) -> i32,
    form_key_down: unsafe extern "system" fn(FForm, FPage, i32, i32) -> i32,
    form_key_up: unsafe extern "system" fn(FForm, FPage, i32, i32) -> i32,
    form_char: unsafe extern "system" fn(FForm, FPage, i32, i32) -> i32,
    form_kill_focus: unsafe extern "system" fn(FForm) -> i32,
    form_focused: unsafe extern "system" fn(FForm, *mut i32, *mut FAnnot) -> i32,
    form_selected_text: unsafe extern "system" fn(FForm, FPage, *mut c_void, u32) -> u32,
    form_focused_text: unsafe extern "system" fn(FForm, FPage, *mut c_void, u32) -> u32,
    form_replace: unsafe extern "system" fn(FForm, FPage, *const u16),
    form_select_all: unsafe extern "system" fn(FForm, FPage) -> i32,
    form_undo: unsafe extern "system" fn(FForm, FPage) -> i32,
    form_redo: unsafe extern "system" fn(FForm, FPage) -> i32,
    annot_field_type: unsafe extern "system" fn(FForm, FAnnot) -> i32,
    annot_field_flags: unsafe extern "system" fn(FForm, FAnnot) -> i32,
    annot_count: unsafe extern "system" fn(FPage) -> i32,
    annot_get: unsafe extern "system" fn(FPage, i32) -> FAnnot,
    annot_close: unsafe extern "system" fn(FAnnot),
    annot_subtype: unsafe extern "system" fn(FAnnot) -> i32,
    annot_rect: unsafe extern "system" fn(FAnnot, *mut RectF) -> i32,
    device_to_page: unsafe extern "system" fn(FPage, i32, i32, i32, i32, i32, i32, i32, *mut f64, *mut f64) -> i32,
    save_copy: unsafe extern "system" fn(FDoc, *mut c_void, u32) -> i32,
    load_mem: unsafe extern "system" fn(*const c_void, usize, *const c_char) -> FDoc,
    flatten: unsafe extern "system" fn(FPage, i32) -> i32,
}

type FForm = *mut c_void;
type FAnnot = *mut c_void;

impl Api {
    /// Loads `pdfium.dll` from `dir` (a full path: never whatever DLL of that name Windows finds).
    pub fn load(dir: &Path) -> Result<Api, String> {
        let path = dir.join("pdfium.dll");
        if !path.is_absolute() {
            return Err("Skyleaf couldn't find its own folder to load pdfium.dll from".into());
        }
        let module = unsafe { LoadLibraryExW(&HSTRING::from(path.as_os_str()), None, LOAD_WITH_ALTERED_SEARCH_PATH) }
            .map_err(|e| format!("pdfium.dll could not be loaded from {} ({e})", dir.display()))?;
        macro_rules! sym {
            ($name:literal) => {{
                let f = unsafe { GetProcAddress(module, PCSTR(concat!($name, "\0").as_ptr())) };
                match f {
                    Some(f) => unsafe { std::mem::transmute(f) },
                    None => {
                        unsafe { let _ = FreeLibrary(module); }
                        return Err(format!("pdfium.dll has no {}", $name));
                    }
                }
            }};
        }
        let init: unsafe extern "system" fn() = sym!("FPDF_InitLibrary");
        let api = Api {
            module,
            destroy: sym!("FPDF_DestroyLibrary"),
            load_custom: sym!("FPDF_LoadCustomDocument"),
            last_error: sym!("FPDF_GetLastError"),
            page_count: sym!("FPDF_GetPageCount"),
            page_size: sym!("FPDF_GetPageSizeByIndexF"),
            load_page: sym!("FPDF_LoadPage"),
            close_page: sym!("FPDF_ClosePage"),
            close_doc: sym!("FPDF_CloseDocument"),
            bitmap_create: sym!("FPDFBitmap_CreateEx"),
            bitmap_fill: sym!("FPDFBitmap_FillRect"),
            bitmap_destroy: sym!("FPDFBitmap_Destroy"),
            render_bitmap: sym!("FPDF_RenderPageBitmap"),
            render_dc: sym!("FPDF_RenderPage"),
            meta_text: sym!("FPDF_GetMetaText"),
            permissions: sym!("FPDF_GetDocPermissions"),
            text_load: sym!("FPDFText_LoadPage"),
            text_close: sym!("FPDFText_ClosePage"),
            text_count: sym!("FPDFText_CountChars"),
            text_unicode: sym!("FPDFText_GetUnicode"),
            text_count_rects: sym!("FPDFText_CountRects"),
            text_rect: sym!("FPDFText_GetRect"),
            page_to_device: sym!("FPDF_PageToDevice"),
            text_loose_box: sym!("FPDFText_GetLooseCharBox"),
            form_type: sym!("FPDF_GetFormType"),
            form_init: sym!("FPDFDOC_InitFormFillEnvironment"),
            form_exit: sym!("FPDFDOC_ExitFormFillEnvironment"),
            form_after_load: sym!("FORM_OnAfterLoadPage"),
            form_before_close: sym!("FORM_OnBeforeClosePage"),
            ffl_draw: sym!("FPDF_FFLDraw"),
            form_hl_color: sym!("FPDF_SetFormFieldHighlightColor"),
            form_hl_alpha: sym!("FPDF_SetFormFieldHighlightAlpha"),
            form_mouse_move: sym!("FORM_OnMouseMove"),
            form_mouse_down: sym!("FORM_OnLButtonDown"),
            form_mouse_up: sym!("FORM_OnLButtonUp"),
            form_key_down: sym!("FORM_OnKeyDown"),
            form_key_up: sym!("FORM_OnKeyUp"),
            form_char: sym!("FORM_OnChar"),
            form_kill_focus: sym!("FORM_ForceToKillFocus"),
            form_focused: sym!("FORM_GetFocusedAnnot"),
            form_selected_text: sym!("FORM_GetSelectedText"),
            form_focused_text: sym!("FORM_GetFocusedText"),
            form_replace: sym!("FORM_ReplaceSelection"),
            form_select_all: sym!("FORM_SelectAllText"),
            form_undo: sym!("FORM_Undo"),
            form_redo: sym!("FORM_Redo"),
            annot_field_type: sym!("FPDFAnnot_GetFormFieldType"),
            annot_field_flags: sym!("FPDFAnnot_GetFormFieldFlags"),
            annot_count: sym!("FPDFPage_GetAnnotCount"),
            annot_get: sym!("FPDFPage_GetAnnot"),
            annot_close: sym!("FPDFPage_CloseAnnot"),
            annot_subtype: sym!("FPDFAnnot_GetSubtype"),
            annot_rect: sym!("FPDFAnnot_GetRect"),
            device_to_page: sym!("FPDF_DeviceToPage"),
            save_copy: sym!("FPDF_SaveAsCopy"),
            load_mem: sym!("FPDF_LoadMemDocument64"),
            flatten: sym!("FPDFPage_Flatten"),
            link_enumerate: sym!("FPDFLink_Enumerate"),
            link_rect: sym!("FPDFLink_GetAnnotRect"),
            link_dest: sym!("FPDFLink_GetDest"),
            link_action: sym!("FPDFLink_GetAction"),
            action_type: sym!("FPDFAction_GetType"),
            action_dest: sym!("FPDFAction_GetDest"),
            action_uri: sym!("FPDFAction_GetURIPath"),
            dest_page: sym!("FPDFDest_GetDestPageIndex"),
            dest_location: sym!("FPDFDest_GetLocationInPage"),
            web_load: sym!("FPDFLink_LoadWebLinks"),
            web_count: sym!("FPDFLink_CountWebLinks"),
            web_url: sym!("FPDFLink_GetURL"),
            web_count_rects: sym!("FPDFLink_CountRects"),
            web_rect: sym!("FPDFLink_GetRect"),
            web_close: sym!("FPDFLink_CloseWebLinks"),
            bm_first: sym!("FPDFBookmark_GetFirstChild"),
            bm_next: sym!("FPDFBookmark_GetNextSibling"),
            bm_title: sym!("FPDFBookmark_GetTitle"),
            bm_dest: sym!("FPDFBookmark_GetDest"),
            bm_action: sym!("FPDFBookmark_GetAction"),
        };
        unsafe { init() };
        Ok(api)
    }
}

impl Drop for Api {
    fn drop(&mut self) {
        unsafe {
            (self.destroy)();
            let _ = FreeLibrary(self.module);
        }
    }
}

/// Why a file did not open, in words for the person.
#[derive(Clone, Debug, PartialEq)]
pub enum OpenError {
    Engine(String),
    File(String),
    NotPdf,
    Password,
    Security,
    TooLarge,
}

impl OpenError {
    pub fn title(&self) -> &'static str {
        match self {
            OpenError::Password => "This PDF is protected with a password",
            OpenError::Engine(_) => "Skyleaf can't read PDFs right now",
            _ => "This file can't be opened",
        }
    }

    pub fn detail(&self) -> String {
        match self {
            OpenError::Engine(e) => format!("Its PDF engine is missing or damaged: {e}. Reinstalling Skyleaf should fix this."),
            OpenError::File(e) => format!("Windows couldn't read it: {e}"),
            OpenError::NotPdf => "It isn't a PDF, or the PDF is damaged.".into(),
            OpenError::Password => "It needs its password. Open it again to enter it.".into(),
            OpenError::Security => "It uses a kind of protection Skyleaf doesn't support.".into(),
            OpenError::TooLarge => "It is larger than 4 GB.".into(),
        }
    }
}

struct Reader {
    file: File,
}

unsafe extern "C" fn get_block(param: *mut c_void, pos: u32, buf: *mut u8, size: u32) -> i32 {
    if size == 0 { return 1; }
    if param.is_null() || buf.is_null() { return 0; }
    let reader = unsafe { &*(param as *const Reader) };
    let out = unsafe { std::slice::from_raw_parts_mut(buf, size as usize) };
    let mut done = 0usize;
    while done < out.len() {
        match reader.file.seek_read(&mut out[done..], pos as u64 + done as u64) {
            Ok(0) => return 0,
            Ok(n) => done += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return 0,
        }
    }
    1
}

/// An open document. PDFium reads the file lazily through `get_block`: opening a 500 MB PDF reads
/// only its cross-reference table and the pages that are shown.
pub struct Document {
    raw: FDoc,
    // (raw from Box::into_raw: PDFium holds pointers to both until the document is closed)
    reader: *mut Reader,
    access: *mut FileAccess,
    pub pages: Vec<(f32, f32)>,
    open_pages: HashMap<i32, FPage>,
    recent_pages: VecDeque<i32>,
    /// Each page's text as search compares it (see search.rs), read the first time it's searched.
    texts: Vec<Option<Box<[char]>>>,
    pub can_print: bool,
    can_fill: bool,
    pub can_copy: bool,
    /// The form engine (null without an AcroForm), and its callbacks' table (alive as long).
    form: FForm,
    /// (a raw pointer, from Box::into_raw: PDFium writes to it from its callbacks, so no Rust
    /// reference to it is held across a PDFium call)
    form_info: Option<*mut FormInfo>,
    /// The page with the field that has the keyboard (kept loaded: closing it would end the edit).
    focus_page: Option<i32>,
    /// 0 no form, 1 a form Skyleaf can fill, 2 an XFA form it can't.
    pub forms: u8,
    /// The file (and its size and time when opened or last saved: a save checks nobody else
    /// changed it meanwhile), and the password it opened with (a copy to print is opened with it).
    path: PathBuf,
    stamp: Option<crate::forms::FileStamp>,
    password: Option<std::ffi::CString>,
    /// A document with a form prints from a copy of itself in memory, its fields flattened into
    /// the pages as a printer gets them (fields marked not to print stay off paper). `mem` holds
    /// that copy's bytes; `flattened`, its pages done.
    print_copy: Option<Box<Document>>,
    copy_stale: bool,
    mem: Option<Vec<u8>>,
    flattened: std::collections::HashSet<u32>,
}

const OPEN_PAGES: usize = 12;
/// Characters read from one page at most (a page with more is cut there).
const MAX_CHARS: i32 = 200_000;
/// Longest web address or title taken from a file (bytes).
const MAX_TEXT_BYTES: u64 = 16 * 1024;

impl Document {
    pub fn open(api: &Api, path: &Path, password: Option<&str>) -> Result<Document, OpenError> {
        let file = File::open(path).map_err(|e| OpenError::File(e.to_string()))?;
        let len = file.metadata().map_err(|e| OpenError::File(e.to_string()))?.len();
        if len > u32::MAX as u64 {
            return Err(OpenError::TooLarge);
        }
        let stamp = crate::forms::file_stamp(&file);
        let reader = Box::into_raw(Box::new(Reader { file }));
        let access = Box::into_raw(Box::new(FileAccess { len: len as u32, get_block, param: reader as *mut c_void }));
        let pw = password.and_then(|p| std::ffi::CString::new(p).ok());
        let raw = unsafe { (api.load_custom)(access, pw.as_ref().map_or(std::ptr::null(), |p| p.as_ptr())) };
        if raw.is_null() {
            unsafe {
                drop(Box::from_raw(access));
                drop(Box::from_raw(reader));
            }
            return Err(match unsafe { (api.last_error)() } {
                2 => OpenError::File("the file could not be read".into()),
                4 => OpenError::Password,
                5 => OpenError::Security,
                _ => OpenError::NotPdf,
            });
        }
        let mut doc = Document::from_raw(api, raw, reader, access, None);
        doc.path = path.to_path_buf();
        doc.stamp = stamp;
        doc.password = pw;
        match unsafe { (api.form_type)(raw) } {
            1 | 3 => {
                let mut info = FormInfo::new();
                let form = unsafe { (api.form_init)(raw, &mut *info) };
                if !form.is_null() {
                    // (#4a90ff, written as Windows colours are: 0x00BBGGRR)
                    unsafe { (api.form_hl_color)(form, 0, 0x00FF904A) };
                    doc.form = form;
                    doc.form_info = Some(Box::into_raw(info));
                    doc.forms = 1;
                }
            }
            2 => doc.forms = 2,
            _ => {}
        }
        if doc.pages.is_empty() {
            doc.close(api);
            return Err(OpenError::NotPdf);
        }
        Ok(doc)
    }

    /// A loaded document around PDFium's handle (no form engine yet).
    fn from_raw(api: &Api, raw: FDoc, reader: *mut Reader, access: *mut FileAccess, mem: Option<Vec<u8>>) -> Document {
        let count = unsafe { (api.page_count)(raw) }.max(0);
        let mut pages = Vec::with_capacity(count as usize);
        for i in 0..count {
            let mut s = SizeF::default();
            let ok = unsafe { (api.page_size)(raw, i, &mut s) } != 0;
            pages.push(if ok && s.w > 0.0 && s.h > 0.0 { (s.w.min(14400.0), s.h.min(14400.0)) } else { (612.0, 792.0) });
        }
        let texts = vec![None; pages.len()];
        let permissions = unsafe { (api.permissions)(raw) };
        Document {
            raw,
            reader,
            access,
            pages,
            open_pages: HashMap::new(),
            recent_pages: VecDeque::new(),
            texts,
            can_print: permissions & (1 << 2) != 0,
            can_copy: permissions & (1 << 4) != 0,
            can_fill: permissions & ((1 << 5) | (1 << 8)) != 0,
            form: std::ptr::null_mut(),
            form_info: None,
            focus_page: None,
            forms: 0,
            path: PathBuf::new(),
            stamp: None,
            password: None,
            print_copy: None,
            copy_stale: false,
            mem,
            flattened: Default::default(),
        }
    }

    /// The document to print (and preview) from: itself, or for a document with a form a copy
    /// with the fields as filled in, made again after any change.
    pub fn printable(&mut self, api: &Api) -> Option<&mut Document> {
        if self.form.is_null() {
            return Some(self);
        }
        if self.print_copy.is_none() || self.copy_stale {
            if let Some(old) = self.print_copy.take() {
                old.close(api);
            }
            self.copy_stale = false;
            unsafe { (api.form_kill_focus)(self.form) };
            self.focus_page = None;
            let mut w = MemWriter::new();
            let ok = unsafe { (api.save_copy)(self.raw, &mut w as *mut MemWriter as *mut c_void, 1) } != 0;
            if ok && !w.failed && !w.out.is_empty() {
                let data = w.out;
                let pw = self.password.as_ref().map_or(std::ptr::null(), |p| p.as_ptr());
                let raw = unsafe { (api.load_mem)(data.as_ptr() as *const c_void, data.len(), pw) };
                if !raw.is_null() {
                    self.print_copy = Some(Box::new(Document::from_raw(api, raw, std::ptr::null_mut(), std::ptr::null_mut(), Some(data))));
                }
            }
        }
        self.print_copy.as_deref_mut()
    }

    /// Done printing: the copy goes.
    pub fn drop_print_copy(&mut self, api: &Api) {
        if let Some(c) = self.print_copy.take() {
            c.close(api);
        }
    }

    /// In a copy to print from: page `index` with its fields flattened into it, as printed.
    fn flatten_for_print(&mut self, api: &Api, index: u32) -> bool {
        if self.mem.is_none() || self.flattened.contains(&index) {
            return true;
        }
        if let Some(p) = self.open_pages.remove(&(index as i32)) {
            self.recent_pages.retain(|&i| i != index as i32);
            unsafe { (api.close_page)(p) };
        }
        unsafe {
            let p = (api.load_page)(self.raw, index as i32);
            if p.is_null() { return false; }
            let result = (api.flatten)(p, 1); // FLAT_PRINT
            (api.close_page)(p);
            if result == 0 { return false; }
        }
        self.flattened.insert(index);
        true
    }

    pub fn title(&self, api: &Api) -> Option<String> {
        let tag = c"Title".as_ptr();
        let need = unsafe { (api.meta_text)(self.raw, tag, std::ptr::null_mut(), 0) };
        if need <= 2 || need as u64 > MAX_TEXT_BYTES {
            return None;
        }
        let mut buf = vec![0u16; need as usize / 2];
        unsafe { (api.meta_text)(self.raw, tag, buf.as_mut_ptr() as *mut c_void, need) };
        while buf.last() == Some(&0) {
            buf.pop();
        }
        let s = String::from_utf16_lossy(&buf).trim().to_string();
        (!s.is_empty()).then_some(s)
    }

    fn page(&mut self, api: &Api, index: i32) -> Option<FPage> {
        if let Some(&p) = self.open_pages.get(&index) {
            self.recent_pages.retain(|&i| i != index);
            self.recent_pages.push_back(index);
            return Some(p);
        }
        let p = unsafe { (api.load_page)(self.raw, index) };
        if p.is_null() {
            return None;
        }
        if self.recent_pages.len() >= OPEN_PAGES {
            // the oldest page, but never the one being typed in
            let focus = self.focus_page;
            if let Some(pos) = self.recent_pages.iter().position(|&i| Some(i) != focus) {
                let old = self.recent_pages.remove(pos).unwrap_or(-1);
                if let Some(op) = self.open_pages.remove(&old) {
                    self.forget_page(api, old, op);
                    unsafe { (api.close_page)(op) };
                }
            }
        }
        if let Some(info) = self.form_info {
            unsafe {
                (api.form_after_load)(p, self.form);
                (*info).state.pages.insert(index, p);
            }
        }
        self.open_pages.insert(index, p);
        self.recent_pages.push_back(index);
        Some(p)
    }

    /// Tells the form engine a page is about to close.
    fn forget_page(&mut self, api: &Api, index: i32, p: FPage) {
        if let Some(info) = self.form_info {
            if unsafe { (*info).state.pages.remove(&index).is_some() } {
                unsafe { (api.form_before_close)(p, self.form) };
            }
        }
    }

    /// One tile of a page drawn `page_w` Ãƒâ€” `page_h` device pixels: the rectangle x, y, w, h of it,
    /// as BGRA on white (GPUI's image format, so nothing is converted).
    pub fn render_tile(&mut self, api: &Api, req: &TileReq) -> Option<Vec<u8>> {
        let page = self.page(api, req.key.page as i32)?;
        let (w, h) = (req.w, req.h);
        let mut buf = vec![0u8; (w * h * 4) as usize];
        unsafe {
            let bmp = (api.bitmap_create)(w, h, BITMAP_BGRA, buf.as_mut_ptr() as *mut c_void, w * 4);
            if bmp.is_null() {
                return None;
            }
            (api.bitmap_fill)(bmp, 0, 0, w, h, 0xFFFF_FFFF);
            let rotate = (req.key.look & 3) as i32;
            let (pw, ph) = (req.key.page_w as i32, req.key.page_h as i32);
            (api.render_bitmap)(bmp, page, -req.x, -req.y, pw, ph, rotate, FPDF_ANNOT);
            // the form's fields (their values as typed, the caret, the tint), drawn by its engine
            if !self.form.is_null() {
                (api.form_hl_alpha)(self.form, if req.key.look & LOOK_NIGHT != 0 { 56 } else { 32 });
                (api.ffl_draw)(self.form, bmp, page, -req.x, -req.y, pw, ph, rotate, FPDF_ANNOT);
            }
            (api.bitmap_destroy)(bmp);
        }
        if req.key.look & LOOK_NIGHT != 0 {
            night(&mut buf, (req.key.look & LOOK_NIGHT) >> 2);
        }
        Some(buf)
    }

    /// A whole page drawn `w` × `h` pixels, turned `rotate` quarters clockwise (1: a landscape page
    /// on portrait paper), in grey if asked (the print preview).
    pub fn render_page(&mut self, api: &Api, index: u32, w: i32, h: i32, rotate: i32, gray: bool) -> Option<Vec<u8>> {
        if !self.flatten_for_print(api, index) { return None; }
        let page = self.page(api, index as i32)?;
        let mut buf = vec![0u8; (w * h * 4) as usize];
        unsafe {
            let bmp = (api.bitmap_create)(w, h, BITMAP_BGRA, buf.as_mut_ptr() as *mut c_void, w * 4);
            if bmp.is_null() {
                return None;
            }
            (api.bitmap_fill)(bmp, 0, 0, w, h, 0xFFFF_FFFF);
            let flags = FPDF_ANNOT | FPDF_PRINTING | if gray { FPDF_GRAYSCALE } else { 0 };
            (api.render_bitmap)(bmp, page, 0, 0, w, h, rotate, flags);
            // the form's fields as filled in (only the engine draws them), without the tint
            if !self.form.is_null() {
                (api.form_hl_alpha)(self.form, 0);
                (api.ffl_draw)(self.form, bmp, page, 0, 0, w, h, rotate, flags);
            }
            (api.bitmap_destroy)(bmp);
        }
        Some(buf)
    }

    /// Runs `f` with page `index` loaded: the cached one if it is open, else loaded just for this
    /// (so reading every page's text doesn't push the pages on screen out of the cache).
    fn with_page<R>(&mut self, api: &Api, index: u32, f: impl FnOnce(FPage) -> R) -> Option<R> {
        if let Some(&p) = self.open_pages.get(&(index as i32)) {
            return Some(f(p));
        }
        let p = unsafe { (api.load_page)(self.raw, index as i32) };
        if p.is_null() {
            return None;
        }
        let r = f(p);
        unsafe { (api.close_page)(p) };
        Some(r)
    }

    /// Page `index`'s text as search compares it, one char per PDFium character.
    pub fn text(&mut self, api: &Api, index: u32) -> &[char] {
        if self.texts[index as usize].is_none() {
            let folded = self
                .with_page(api, index, |p| unsafe {
                    let tp = (api.text_load)(p);
                    if tp.is_null() {
                        return Box::default();
                    }
                    let n = (api.text_count)(tp).clamp(0, MAX_CHARS);
                    let units: Vec<u32> = (0..n).map(|i| (api.text_unicode)(tp, i)).collect();
                    let t = crate::search::fold_text(crate::select::decode_units(&units));
                    (api.text_close)(tp);
                    t
                })
                .unwrap_or_default();
            self.texts[index as usize] = Some(folded);
        }
        self.texts[index as usize].as_deref().unwrap()
    }

    /// Where each hit (first char, char count) lies on page `index`: rectangles as fractions of
    /// the page as shown (0..1 from its top left), one or more per hit (a hit across lines).
    pub fn hit_rects(&mut self, api: &Api, index: u32, hits: &[(u32, u32)]) -> Vec<Vec<[f32; 4]>> {
        let (w, h) = self.pages[index as usize];
        let (sx, sy) = (((w * 16.0) as i32).max(1), ((h * 16.0) as i32).max(1));
        self.with_page(api, index, |p| unsafe {
            let tp = (api.text_load)(p);
            if tp.is_null() {
                return vec![vec![]; hits.len()];
            }
            let to = |x: f64, y: f64| {
                let (mut dx, mut dy) = (0, 0);
                (api.page_to_device)(p, 0, 0, sx, sy, 0, x, y, &mut dx, &mut dy);
                (dx as f32 / sx as f32, dy as f32 / sy as f32)
            };
            let out = hits
                .iter()
                .map(|&(start, len)| {
                    let n = (api.text_count_rects)(tp, start as i32, len as i32).max(0);
                    (0..n)
                        .filter_map(|i| {
                            let (mut l, mut t, mut r, mut b) = (0.0, 0.0, 0.0, 0.0);
                            if (api.text_rect)(tp, i, &mut l, &mut t, &mut r, &mut b) == 0 {
                                return None;
                            }
                            let (x0, y0) = to(l, t);
                            let (x1, y1) = to(r, b);
                            Some([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)])
                        })
                        .collect()
                })
                .collect();
            (api.text_close)(tp);
            out
        })
        .unwrap_or_else(|| vec![vec![]; hits.len()])
    }

    /// Page `index`'s text layer: every character with its box, and the page's links (link
    /// annotations, and web addresses written in the text), all as fractions of the page as shown.
    pub fn layer(&mut self, api: &Api, index: u32) -> crate::select::Layer {
        use crate::select::{Layer, Link, Target};
        let (w, h) = self.pages[index as usize];
        let (sx, sy) = (((w * 16.0) as i32).max(1), ((h * 16.0) as i32).max(1));
        let raw = self.raw;
        let form = self.form;
        // (lent out for the closure below, put back after)
        let sizes = std::mem::take(&mut self.pages);
        let layer = self.with_page(api, index, |p| unsafe {
            let to = |x: f64, y: f64| {
                let (mut dx, mut dy) = (0, 0);
                (api.page_to_device)(p, 0, 0, sx, sy, 0, x, y, &mut dx, &mut dy);
                (dx as f32 / sx as f32, dy as f32 / sy as f32)
            };
            let rect = |l: f64, t: f64, r: f64, b: f64| {
                let (x0, y0) = to(l, t);
                let (x1, y1) = to(r, b);
                [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)]
            };
            let mut layer = Layer::default();
            // where a destination points: its page and how far down
            let mut geo = DestGeo::default();
            let mut dest_target = |dest: FDest| -> Option<Target> { dest_target(api, raw, &sizes, dest, &mut geo) };
            // link annotations
            let mut pos = 0i32;
            let mut link: FLink = std::ptr::null_mut();
            while (api.link_enumerate)(p, &mut pos, &mut link) != 0 && !link.is_null() {
                let mut r = RectF::default();
                if (api.link_rect)(link, &mut r) == 0 {
                    continue;
                }
                let mut target = dest_target((api.link_dest)(raw, link));
                if target.is_none() {
                    let action = (api.link_action)(link);
                    if !action.is_null() {
                        target = match (api.action_type)(action) {
                            1 => dest_target((api.action_dest)(raw, action)),
                            3 => {
                                let n = (api.action_uri)(raw, action, std::ptr::null_mut(), 0);
                                let n = if n as u64 > MAX_TEXT_BYTES { 0 } else { n };
                                let mut buf = vec![0u8; n as usize];
                                if n > 0 {
                                    (api.action_uri)(raw, action, buf.as_mut_ptr() as *mut c_void, n);
                                }
                                while buf.last() == Some(&0) {
                                    buf.pop();
                                }
                                let uri = String::from_utf8_lossy(&buf).trim().to_string();
                                (!uri.is_empty()).then_some(Target::Uri(uri))
                            }
                            _ => None,
                        };
                    }
                }
                if let Some(target) = target {
                    let rr = rect(r.left as f64, r.top as f64, r.right as f64, r.bottom as f64);
                    layer.links.push(Link { rects: vec![rr], target });
                }
            }
            // the form's fields: where they are, what kind, whether they can be changed
            if !form.is_null() {
                for i in 0..(api.annot_count)(p).clamp(0, 10_000) {
                    let a = (api.annot_get)(p, i);
                    if a.is_null() {
                        continue;
                    }
                    let mut r = RectF::default();
                    if (api.annot_subtype)(a) == 20 && (api.annot_rect)(a, &mut r) != 0 {
                        let kind = (api.annot_field_type)(form, a).clamp(0, 255) as u8;
                        let read_only = (api.annot_field_flags)(form, a) & 1 != 0;
                        if kind > 0 && kind < 8 {
                            let rr = rect(r.left as f64, r.top as f64, r.right as f64, r.bottom as f64);
                            layer.fields.push(crate::select::Field { rect: rr, kind, read_only });
                        }
                    }
                    (api.annot_close)(a);
                }
            }
            let tp = (api.text_load)(p);
            if tp.is_null() {
                return layer;
            }
            let n = (api.text_count)(tp).clamp(0, MAX_CHARS);
            layer.chars.reserve(n as usize);
            layer.boxes.reserve(n as usize);
            let units: Vec<u32> = (0..n).map(|i| (api.text_unicode)(tp, i)).collect();
            layer.chars = crate::select::decode_units(&units);
            for i in 0..n {
                let mut r = RectF::default();
                let ok = (api.text_loose_box)(tp, i, &mut r) != 0 && r.right > r.left && r.top != r.bottom;
                layer.boxes.push(if ok { rect(r.left as f64, r.top as f64, r.right as f64, r.bottom as f64) } else { [0.0; 4] });
            }
            // web addresses written in the text
            let web = (api.web_load)(tp);
            if !web.is_null() {
                for k in 0..(api.web_count)(web) {
                    let len = (api.web_url)(web, k, std::ptr::null_mut(), 0);
                    if len <= 1 || len as u64 > MAX_TEXT_BYTES / 2 {
                        continue;
                    }
                    let mut buf = vec![0u16; len as usize];
                    (api.web_url)(web, k, buf.as_mut_ptr(), len);
                    while buf.last() == Some(&0) {
                        buf.pop();
                    }
                    let url = String::from_utf16_lossy(&buf);
                    let rects: Vec<[f32; 4]> = (0..(api.web_count_rects)(web, k))
                        .filter_map(|j| {
                            let (mut l, mut t, mut r, mut b) = (0.0, 0.0, 0.0, 0.0);
                            ((api.web_rect)(web, k, j, &mut l, &mut t, &mut r, &mut b) != 0).then(|| rect(l, t, r, b))
                        })
                        .collect();
                    if !rects.is_empty() {
                        layer.links.push(Link { rects, target: Target::Uri(url) });
                    }
                }
                (api.web_close)(web);
            }
            (api.text_close)(tp);
            layer
        })
        .unwrap_or_default();
        self.pages = sizes;
        layer
    }

    /// The document's outline (its bookmarks, "Contents"), flattened in reading order with each
    /// entry's depth. Bounded (depth 8, 5000 entries, each bookmark once) against odd files.
    pub fn outline(&self, api: &Api) -> Vec<OutlineItem> {
        let mut out = vec![];
        let mut seen = std::collections::HashSet::new();
        // (bookmark, depth): a stack of next siblings to visit, deepest first
        let mut stack = vec![(unsafe { (api.bm_first)(self.raw, std::ptr::null_mut()) }, 0u8)];
        let mut geo = DestGeo::default();
        let mut visited = 0;
        while let Some((bm, depth)) = stack.pop() {
            if bm.is_null() || !seen.insert(bm as usize) || out.len() >= 5000 {
                continue;
            }
            // (bookmarks without titles count too: a file can't keep the thread busy with them)
            visited += 1;
            if visited > 20_000 {
                break;
            }
            unsafe {
                stack.push(((api.bm_next)(self.raw, bm), depth));
                if depth < 8 {
                    stack.push(((api.bm_first)(self.raw, bm), depth + 1));
                }
                let n = (api.bm_title)(bm, std::ptr::null_mut(), 0);
                let n = if n as u64 > MAX_TEXT_BYTES { 0 } else { n };
                let mut buf = vec![0u16; n as usize / 2];
                if n >= 2 {
                    (api.bm_title)(bm, buf.as_mut_ptr() as *mut c_void, n);
                }
                while buf.last() == Some(&0) {
                    buf.pop();
                }
                let title = String::from_utf16_lossy(&buf).split_whitespace().collect::<Vec<_>>().join(" ");
                let mut dest = (api.bm_dest)(self.raw, bm);
                if dest.is_null() {
                    let action = (api.bm_action)(bm);
                    if !action.is_null() && (api.action_type)(action) == 1 {
                        dest = (api.action_dest)(self.raw, action);
                    }
                }
                let target = dest_target(api, self.raw, &self.pages, dest, &mut geo);
                if !title.is_empty() {
                    out.push(OutlineItem { title, depth, target });
                }
            }
        }
        out
    }

    /// The text between two carets, as it goes to the clipboard (pages joined by line breaks).
    #[cfg(test)]
    pub fn text_between(&mut self, api: &Api, from: crate::select::Caret, to: crate::select::Caret) -> String {
        let last = (self.pages.len() as u32).saturating_sub(1);
        let parts: Vec<String> = (from.page.min(last)..=to.page.min(last)).map(|page| self.copy_part(api, page, from, to)).collect();
        parts.join("\r\n")
    }

    /// Page `page`'s share of the text between two carets.
    pub fn copy_part(&mut self, api: &Api, page: u32, from: crate::select::Caret, to: crate::select::Caret) -> String {
        self.with_page(api, page, |p| unsafe {
            let tp = (api.text_load)(p);
            if tp.is_null() {
                return String::new();
            }
            let n = (api.text_count)(tp).clamp(0, MAX_CHARS) as u32;
            let a = if page == from.page { from.pos.min(n) } else { 0 };
            let b = if page == to.page { to.pos.min(n) } else { n };
            let units: Vec<u32> = (a..b.max(a)).map(|i| (api.text_unicode)(tp, i as i32)).collect();
            let t = crate::select::clean(crate::select::decode_units(&units));
            (api.text_close)(tp);
            t
        })
        .unwrap_or_default()
    }

    /// A page point as fractions (0..1 from the top left, the page as stored) in PDF coordinates.
    fn page_coords(&self, api: &Api, p: FPage, index: u32, fx: f32, fy: f32) -> (f64, f64) {
        let (w, h) = self.pages.get(index as usize).copied().unwrap_or((612.0, 792.0));
        let (sx, sy) = (((w * 16.0) as i32).max(1), ((h * 16.0) as i32).max(1));
        let (mut x, mut y) = (0.0, 0.0);
        unsafe { (api.device_to_page)(p, 0, 0, sx, sy, 0, (fx * sx as f32) as i32, (fy * sy as f32) as i32, &mut x, &mut y) };
        (x, y)
    }

    /// PDF coordinates on page `index` as a rectangle of fractions of the page as stored.
    fn page_rect(&self, api: &Api, p: FPage, index: u32, r: [f64; 4]) -> [f32; 4] {
        let (w, h) = self.pages.get(index as usize).copied().unwrap_or((612.0, 792.0));
        let (sx, sy) = (((w * 16.0) as i32).max(1), ((h * 16.0) as i32).max(1));
        let to = |x: f64, y: f64| {
            let (mut dx, mut dy) = (0, 0);
            unsafe { (api.page_to_device)(p, 0, 0, sx, sy, 0, x, y, &mut dx, &mut dy) };
            (dx as f32 / sx as f32, dy as f32 / sy as f32)
        };
        let (a, b) = (to(r[0], r[1]), to(r[2], r[3]));
        [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
    }

    /// The field that has the keyboard: its page, kind and where it is.
    fn focused_field(&mut self, api: &Api) -> Option<(u32, u8, [f32; 4])> {
        if self.form.is_null() {
            return None;
        }
        let (mut page, mut annot) = (-1, std::ptr::null_mut());
        if unsafe { (api.form_focused)(self.form, &mut page, &mut annot) } == 0 || annot.is_null() || page < 0 {
            return None;
        }
        let kind = unsafe { (api.annot_field_type)(self.form, annot) }.clamp(0, 255) as u8;
        let mut r = RectF::default();
        let ok = unsafe { (api.annot_rect)(annot, &mut r) } != 0;
        unsafe { (api.annot_close)(annot) };
        let p = self.page(api, page)?;
        let rect = if ok { self.page_rect(api, p, page as u32, [r.left as f64, r.top as f64, r.right as f64, r.bottom as f64]) } else { [0.0; 4] };
        Some((page as u32, kind, rect))
    }

    /// One event for the form; what came of it.
    pub fn form_event(&mut self, api: &Api, ev: FormEvent) -> FormOut {
        let mut out = FormOut::default();
        if self.form.is_null() {
            return out;
        }
        let form = self.form;
        let focused_page = |d: &mut Document| -> Option<FPage> {
            let (mut page, mut annot) = (-1, std::ptr::null_mut());
            if unsafe { (api.form_focused)(form, &mut page, &mut annot) } == 0 || page < 0 {
                return None;
            }
            if !annot.is_null() {
                unsafe { (api.annot_close)(annot) };
            }
            d.page(api, page)
        };
        // what the text field being typed in holds before the edit (to tell a real change from a
        // key that changed nothing, such as Backspace in an empty field)
        let text_now = |d: &mut Document| -> Option<String> {
            let (mut page, mut annot) = (-1, std::ptr::null_mut());
            if unsafe { (api.form_focused)(form, &mut page, &mut annot) } == 0 || page < 0 || annot.is_null() {
                return None;
            }
            let kind = unsafe { (api.annot_field_type)(form, annot) };
            unsafe { (api.annot_close)(annot) };
            if !(4..=6).contains(&kind) {
                return None;
            }
            let p = d.page(api, page)?;
            let n = unsafe { (api.form_focused_text)(form, p, std::ptr::null_mut(), 0) };
            if n < 2 || n > 4 << 20 {
                return Some(String::new());
            }
            let mut buf = vec![0u16; n as usize / 2];
            unsafe { (api.form_focused_text)(form, p, buf.as_mut_ptr() as *mut c_void, n) };
            while buf.last() == Some(&0) {
                buf.pop();
            }
            Some(String::from_utf16_lossy(&buf))
        };
        let mut report_focus = false;
        self.copy_stale = true;
        let ev_kind = match &ev {
            FormEvent::Text(_) | FormEvent::Paste(_) | FormEvent::Cut | FormEvent::Undo | FormEvent::Redo => EvKind::Edit,
            // (Backspace, Delete, Enter and Space change text; arrows and Tab only move)
            FormEvent::Key { vk, .. } if matches!(vk, 0x08 | 0x2E | 0x0D | 0x20) => EvKind::Edit,
            FormEvent::Key { vk, .. } if (0x21..=0x28).contains(vk) => EvKind::Nav,
            FormEvent::Mouse { kind: MouseKind::Up, .. } => EvKind::Click,
            _ => EvKind::Other,
        };
        let before = if matches!(ev_kind, EvKind::Edit | EvKind::Click | EvKind::Nav) { text_now(self) } else { None };
        match ev {
            FormEvent::Mouse { page, fx, fy, kind, mods } => {
                let Some(p) = self.page(api, page as i32) else { return out };
                let (x, y) = self.page_coords(api, p, page, fx, fy);
                // (as a real mouse: over the field first, the button held while pressed and dragged)
                use crate::forms::MOD_LBUTTON;
                unsafe {
                    match kind {
                        MouseKind::Move => (api.form_mouse_move)(form, p, mods, x, y),
                        MouseKind::Drag => (api.form_mouse_move)(form, p, mods | MOD_LBUTTON, x, y),
                        MouseKind::Down => {
                            (api.form_mouse_move)(form, p, mods, x, y);
                            (api.form_mouse_down)(form, p, mods | MOD_LBUTTON, x, y)
                        }
                        MouseKind::Up => (api.form_mouse_up)(form, p, mods, x, y),
                    }
                };
                report_focus = kind != MouseKind::Move;
            }
            FormEvent::Key { vk, ch, mods } => {
                if let Some(p) = focused_page(self) {
                    unsafe {
                        (api.form_key_down)(form, p, vk, mods);
                        if let Some(c) = ch {
                            (api.form_char)(form, p, c as i32, mods);
                        }
                        (api.form_key_up)(form, p, vk, mods);
                    }
                }
                report_focus = true;
            }
            FormEvent::Text(text) => {
                if let Some(p) = focused_page(self) {
                    if text.chars().any(|c| c as u32 > 0xFFFF) {
                        // (one character a key at a time would arrive as two halves)
                        let wide: Vec<u16> = text.chars().filter(|c| !c.is_control()).collect::<String>().encode_utf16().chain(Some(0)).collect();
                        unsafe { (api.form_replace)(form, p, wide.as_ptr()) };
                    } else {
                        for u in text.encode_utf16().filter(|&u| u >= 0x20) {
                            unsafe { (api.form_char)(form, p, u as i32, 0) };
                        }
                    }
                }
            }
            FormEvent::Copy | FormEvent::Cut => {
                if let Some(p) = focused_page(self) {
                    let n = unsafe { (api.form_selected_text)(form, p, std::ptr::null_mut(), 0) };
                    if n > 2 && n < 4 << 20 {
                        let mut buf = vec![0u16; n as usize / 2];
                        unsafe { (api.form_selected_text)(form, p, buf.as_mut_ptr() as *mut c_void, n) };
                        while buf.last() == Some(&0) {
                            buf.pop();
                        }
                        out.copied = Some(String::from_utf16_lossy(&buf));
                    }
                    if matches!(ev, FormEvent::Cut) && out.copied.is_some() {
                        let empty = [0u16];
                        unsafe { (api.form_replace)(form, p, empty.as_ptr()) };
                    }
                }
            }
            FormEvent::Paste(text) => {
                if let Some(p) = focused_page(self) {
                    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
                    unsafe { (api.form_replace)(form, p, wide.as_ptr()) };
                }
            }
            FormEvent::SelectAll => {
                if let Some(p) = focused_page(self) {
                    unsafe { (api.form_select_all)(form, p) };
                }
            }
            FormEvent::Undo | FormEvent::Redo => {
                if let Some(p) = focused_page(self) {
                    unsafe {
                        if matches!(ev, FormEvent::Undo) { (api.form_undo)(form, p) } else { (api.form_redo)(form, p) }
                    };
                }
            }
            FormEvent::KillFocus => {
                unsafe { (api.form_kill_focus)(form) };
                report_focus = true;
            }
        }
        if report_focus {
            let f = self.focused_field(api);
            self.focus_page = f.map(|f| f.0 as i32);
            out.focus = Some(f);
        }
        self.form_collect(api, &mut out);
        let edit = match &ev_kind {
            // a text field: changed only if its text did
            EvKind::Edit => before.is_none() || before != text_now(self),
            // a click that switched a check box or a radio button
            EvKind::Click if matches!(out.focus, Some(Some((_, 2 | 3, _)))) => true,
            // a combo or list box: changed only when its choice did (opening one isn't a change)
            EvKind::Click | EvKind::Nav => {
                matches!(out.focus, Some(Some((_, 4 | 5, _)))) && before.is_some() && before != text_now(self)
            }
            EvKind::Other => false,
        };
        if edit && !out.dirty.is_empty() {
            out.changed = true;
        }
        out
    }

    /// What the engine asked to redraw, as fractions of pages; whether a value changed.
    fn form_collect(&mut self, api: &Api, out: &mut FormOut) {
        let Some(info) = self.form_info else { return };
        let (invalid, changed, by_handle) = unsafe {
            let s = &mut (*info).state;
            let by_handle: HashMap<usize, i32> = s.pages.iter().map(|(&i, &p)| (p as usize, i)).collect();
            (std::mem::take(&mut s.invalid), std::mem::take(&mut s.changed), by_handle)
        };
        out.changed |= changed;
        for (p, r) in invalid {
            if let Some(&i) = by_handle.get(&(p as usize)) {
                let rect = self.page_rect(api, p, i as u32, r);
                // (a little margin: the caret and borders reach just outside)
                let pad = 0.004;
                let r = [rect[0] - pad, rect[1] - pad, rect[2] + pad, rect[3] + pad];
                match out.dirty.iter_mut().find(|(q, _)| *q == i as u32) {
                    Some((_, u)) => *u = [u[0].min(r[0]), u[1].min(r[1]), u[2].max(r[2]), u[3].max(r[3])],
                    None => out.dirty.push((i as u32, r)),
                }
            }
        }
    }

    /// Runs the form's due timers (the caret's blink); when the next one is due.
    pub fn form_timers(&mut self, api: &Api, out: &mut FormOut) -> Option<Instant> {
        let next = unsafe { FormInfo::run_timers(self.form_info?) };
        self.form_collect(api, out);
        next
    }

    pub fn next_form_timer(&self) -> Option<Instant> {
        unsafe { FormInfo::next_timer(self.form_info?) }
    }

    /// The document as it is now (the form as filled), written to `path`: into a temporary file
    /// beside it, synced, then put in its place.
    pub fn save(&mut self, api: &Api, path: &Path) -> Result<(), SaveError> {
        if !self.form.is_null() {
            unsafe { (api.form_kill_focus)(self.form) };
            self.focus_page = None;
        }
        crate::forms::check_writable(path)?;
        let same = |a: &Path, b: &Path| a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase();
        // (the document still reads its file as it was when opened: if another app has changed or
        // replaced it since, writing it back would undo that)
        let overwriting_source = same(path, &self.path);
        let expected = crate::forms::destination_stamp(path)?;
        if overwriting_source && (self.stamp.is_none() || expected != self.stamp) {
            return Err(SaveError::Changed);
        }
        let (mut w, tmp) = Writer::create(path)?;
        let ok = unsafe { (api.save_copy)(self.raw, &mut w as *mut Writer as *mut c_void, 1) } != 0 && !w.failed && w.written > 0;
        let done = if ok { w.finish() } else { Err(SaveError::Other("PDFium couldn't write the document".into())) };
        if let Err(e) = done {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        crate::forms::replace(&tmp, path, expected)?;
        self.path = path.to_path_buf();
        self.stamp = crate::forms::stamp(path);
        Ok(())
    }


    /// Draws a page into a printer's device context (vector output at the printer's resolution).
    pub fn render_to_dc(&mut self, api: &Api, index: u32, dc: *mut c_void, x: i32, y: i32, w: i32, h: i32, rotate: i32, gray: bool) -> bool {
        if !self.flatten_for_print(api, index) { return false; }
        let Some(page) = self.page(api, index as i32) else { return false };
        let flags = FPDF_ANNOT | FPDF_PRINTING | if gray { FPDF_GRAYSCALE } else { 0 };
        unsafe { (api.render_dc)(dc, page, x, y, w, h, rotate, flags) != 0 }
    }

    pub fn close(mut self, api: &Api) {
        if let Some(c) = self.print_copy.take() {
            c.close(api);
        }
        let pages: Vec<(i32, FPage)> = self.open_pages.drain().collect();
        for (i, p) in pages {
            self.forget_page(api, i, p);
            unsafe { (api.close_page)(p) };
        }
        if !self.form.is_null() {
            unsafe { (api.form_exit)(self.form) };
        }
        // (the callbacks' table outlives the engine)
        if let Some(info) = self.form_info.take() {
            drop(unsafe { Box::from_raw(info) });
        }
        unsafe {
            (api.close_doc)(self.raw);
            // (a copy in memory has no file reader)
            if !self.access.is_null() {
                drop(Box::from_raw(self.access));
            }
            if !self.reader.is_null() {
                drop(Box::from_raw(self.reader));
            }
        }
        drop(self.mem.take());
    }
}

/// Where a destination points: its page and how far down it (0..1), if the file says.
fn dest_target(api: &Api, raw: FDoc, sizes: &[(f32, f32)], dest: FDest, geo: &mut DestGeo) -> Option<crate::select::Target> {
    if dest.is_null() {
        return None;
    }
    let page = unsafe { (api.dest_page)(raw, dest) };
    if page < 0 || page as usize >= sizes.len() {
        return None;
    }
    let (mut hx, mut hy, mut hz) = (0, 0, 0);
    let (mut x, mut y, mut z) = (0.0f32, 0.0f32, 0.0f32);
    let ok = unsafe { (api.dest_location)(dest, &mut hx, &mut hy, &mut hz, &mut x, &mut y, &mut z) } != 0;
    let h = sizes[page as usize].1.max(1.0);
    let y = (ok && hy != 0).then(|| geo.y_frac(api, raw, page, y, h));
    Some(crate::select::Target::Page { page: page as u32, y })
}

/// How far down a page (0..1, the page as shown) a height in its PDF coordinates is: through the
/// page's own crop box and turn, so the page is loaded for it (once per page, a few hundred at
/// most; past that the plain proportion).
#[derive(Default)]
struct DestGeo {
    pages: HashMap<i32, Option<(f32, f32)>>,
}

impl DestGeo {
    fn y_frac(&mut self, api: &Api, raw: FDoc, page: i32, y: f32, h: f32) -> f32 {
        let plain = 1.0 - (y / h).clamp(0.0, 1.0);
        if self.pages.len() >= 300 && !self.pages.contains_key(&page) {
            return plain;
        }
        let m = *self.pages.entry(page).or_insert_with(|| unsafe {
            let p = (api.load_page)(raw, page);
            if p.is_null() {
                return None;
            }
            let (sx, sy) = (10_000, 10_000);
            let at = |py: f64| {
                let (mut dx, mut dy) = (0, 0);
                (api.page_to_device)(p, 0, 0, sx, sy, 0, 0.0, py, &mut dx, &mut dy);
                dy as f32 / sy as f32
            };
            let (a, b) = (at(0.0), at(1000.0));
            (api.close_page)(p);
            Some((a, (b - a) / 1000.0))
        });
        match m {
            Some((a, k)) => (a + k * y).clamp(0.0, 1.0),
            None => plain,
        }
    }
}

/// One entry of the outline ("Contents").
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineItem {
    pub title: String,
    pub depth: u8,
    pub target: Option<crate::select::Target>,
}

/// A tile: which document, page and drawing size, and which cell of that page's grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub doc: u64,
    pub page: u32,
    pub page_w: u32,
    pub page_h: u32,
    pub tx: i32,
    pub ty: i32,
    /// How the page is drawn: quarter turns clockwise (bits 0-1) and night pages (bits 2-3: 0
    /// off, else the theme's paper and ink, see NIGHT).
    pub look: u8,
}

/// Night pages, the look's bits 2-3.
pub const LOOK_NIGHT: u8 = 0b1100;

/// Night paper and ink (r, g, b) for the Light, Dark and OLED themes (look night 1, 2, 3).
pub const NIGHT: [([u8; 3], [u8; 3]); 3] = [
    ([0x24, 0x27, 0x2e], [0xe6, 0xe8, 0xec]),
    ([0x1a, 0x1c, 0x21], [0xd9, 0xdc, 0xe2]),
    ([0x00, 0x00, 0x00], [0xd0, 0xd0, 0xd0]),
];

/// Night pages: the lightness turned over (white paper dark, black ink light) with hues kept
/// (d = 255 − (max + min), each channel + d), then put between the night paper and ink. In
/// place, BGRA; `variant` 1-3 as NIGHT.
pub fn night(buf: &mut [u8], variant: u8) {
    let (paper, ink) = NIGHT[(variant.clamp(1, 3) - 1) as usize];
    // per channel, BGRA order
    let lo = [paper[2] as i32, paper[1] as i32, paper[0] as i32];
    let span = [ink[2] as i32 - lo[0], ink[1] as i32 - lo[1], ink[0] as i32 - lo[2]];
    for px in buf.chunks_exact_mut(4) {
        let (b, g, r) = (px[0] as i32, px[1] as i32, px[2] as i32);
        let d = 255 - r.max(g).max(b) - r.min(g).min(b);
        for (i, c) in px[..3].iter_mut().enumerate() {
            let v = (*c as i32 + d).clamp(0, 255);
            *c = (lo[i] + span[i] * v / 255) as u8;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileReq {
    pub key: TileKey,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub struct DocInfo {
    pub path: PathBuf,
    pub pages: Vec<(f32, f32)>,
    pub title: Option<String>,
    /// 0 no form, 1 a form that can be filled in here, 2 an XFA form (can't); and whether the
    /// file allows filling it.
    pub forms: u8,
    pub can_fill: bool,
    /// The widest page and all pages' heights added up (points); turned a quarter, the tallest
    /// page and all widths.
    pub widest: f32,
    pub tall: f32,
    pub tallest: f32,
    pub wide_sum: f32,
    /// What the file allows (its author can forbid printing or copying text).
    pub can_print: bool,
    pub can_copy: bool,
}

pub enum Msg {
    Opened { doc: u64, info: DocInfo },
    OpenFailed { doc: u64, path: PathBuf, error: OpenError },
    Tile { key: TileKey, image: Arc<RenderImage>, bytes: usize },
    Printed { result: Result<usize, String> },
    /// Matches of search `id` on one page.
    Found { id: u64, page: u32, hits: Vec<(u32, u32)> },
    /// How many pages search `id` has gone through (of `total`).
    Searched { id: u64, done: usize, total: usize },
    /// Where the hits of search `id` lie on `page` (see Document::hit_rects).
    HitRects { id: u64, page: u32, rects: Vec<Vec<[f32; 4]>> },
    /// A page's text layer (characters, their boxes, links).
    Layer { doc: u64, page: u32, layer: Arc<crate::select::Layer> },
    /// Text for the clipboard.
    Copied { doc: u64, text: String },
    /// A page drawn small (for the side panel), `w` × `h` device pixels, as `look` says.
    Thumb { doc: u64, page: u32, w: i32, h: i32, look: u8, image: Arc<RenderImage> },
    /// The document's outline.
    Outline { doc: u64, items: Arc<Vec<OutlineItem>> },
    /// A page as it will print (see Worker::preview).
    Preview { req: PreviewReq, image: Arc<RenderImage> },
    /// Parts of pages the form engine changed: to be drawn again.
    FormDirty { doc: u64, rects: Vec<(u32, [f32; 4])>, edit: bool },
    /// A field's value changed: the document differs from its file.
    FormChanged { doc: u64 },
    /// The field that has the keyboard: page, kind, where; None when none has.
    FormFocus { doc: u64, focus: Option<(u32, u8, [f32; 4])> },
    /// Text copied from a field.
    FormCopied { text: String },
    /// A tile that couldn't be drawn (its page didn't load).
    TileFailed { key: TileKey },
    /// A print preview that couldn't be drawn.
    PreviewFailed { req: PreviewReq },
    /// One form edit has been handled (the window counts what it sent).
    FormDone { doc: u64 },
    /// A save finished.
    Saved { doc: u64, path: PathBuf, result: Result<(), SaveError> },
}

enum EvKind {
    Edit,
    Click,
    Nav,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseKind {
    Move,
    /// Moved with the button held (selecting text in a field).
    Drag,
    Down,
    Up,
}

enum FormOp {
    Event(FormEvent),
    Save(PathBuf),
}

/// Something for the form engine.
#[derive(Clone, Debug)]
pub enum FormEvent {
    /// The pointer at a point of a page (fractions of the page as stored).
    Mouse { page: u32, fx: f32, fy: f32, kind: MouseKind, mods: i32 },
    /// A key that isn't text (Windows' virtual key), with the character it also types, if any.
    Key { vk: i32, ch: Option<u16>, mods: i32 },
    Text(String),
    Copy,
    Cut,
    Paste(String),
    SelectAll,
    Undo,
    Redo,
    KillFocus,
}

/// What came of form events: rectangles to redraw (page, fractions of the page as stored),
/// whether a value changed, the field that has the keyboard now (if asked), text copied.
#[derive(Default, Debug)]
pub struct FormOut {
    pub dirty: Vec<(u32, [f32; 4])>,
    pub changed: bool,
    pub focus: Option<Option<(u32, u8, [f32; 4])>>,
    pub copied: Option<String>,
}

/// A print preview: page `page` of `doc` drawn `w` × `h`, turned `rotate` quarters, grey or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PreviewReq {
    pub doc: u64,
    pub page: u32,
    pub w: i32,
    pub h: i32,
    pub rotate: i32,
    pub gray: bool,
}

/// A search over the open document: the folded query, and the pages in the order to go through
/// (from the one on screen, round to the one before it).
pub struct SearchJob {
    pub id: u64,
    pub doc: u64,
    pub query: Vec<char>,
    pub order: Vec<u32>,
    pub next: usize,
}

pub struct RectsJob {
    pub id: u64,
    pub doc: u64,
    pub page: u32,
    pub hits: Vec<(u32, u32)>,
}

/// A print job: printed one page per step between the other work of the PDF thread. Dropping it
/// (finished, stopped, or replaced) ends the print and deletes the printer's device context.
pub struct PrintJob {
    pub doc: u64,
    pub dc: isize,
    pub pages: Vec<u32>,
    pub name: String,
    pub next: usize,
    pub printed: usize,
    pub started: bool,
    pub finished: bool,
    /// Black and white (drawn in grey).
    pub gray: bool,
    /// The printer's settings the device context was made from: each page then goes on a
    /// sheet turned its own way (a landscape page on a landscape sheet). None: as the printer is.
    pub setup: Option<crate::printers::Setup>,
    /// The orientation chosen for every page (None: each page its own way).
    pub orient: Option<bool>,
}

impl Drop for PrintJob {
    fn drop(&mut self) {
        crate::print::release(self);
    }
}

/// Text being gathered for the clipboard, a page at a time.
pub struct CopyJob {
    doc: u64,
    from: crate::select::Caret,
    to: crate::select::Caret,
    next: u32,
    parts: Vec<String>,
}

#[derive(Default)]
struct State {
    batch_print: VecDeque<Box<dyn FnOnce(Option<&Api>) + Send>>,
    /// Files to open, in the order asked (one per tab).
    open: VecDeque<(u64, PathBuf, Option<String>)>,
    layers: Vec<(u64, u32)>,
    copy: Option<CopyJob>,
    wanted: Vec<TileReq>,
    print: Option<PrintJob>,
    search: Option<SearchJob>,
    search_id: u64,
    rects: Vec<RectsJob>,
    /// Tiles the window dropped: rendered again when asked, even if just rendered.
    forget: Vec<TileKey>,
    /// Small pages wished for by the side panel (doc, page, w, h), most important first.
    thumbs: Vec<(u64, u32, i32, i32, u8)>,
    outline: Vec<u64>,
    close: Vec<u64>,
    preview: Option<PreviewReq>,
    /// Form edits and saves, in the order asked (a save includes every edit before it).
    forms: VecDeque<(u64, FormOp)>,
    quit: bool,
}

/// The window's side of the PDF thread.
pub struct Worker {
    shared: Arc<(Mutex<State>, Condvar)>,
    pub rx: flume::Receiver<Msg>,
}

impl Worker {
    /// PDF launches load PDFium during window creation. A photo launch waits for its first PDF.
    pub fn start(dll_dir: PathBuf, photo_start: bool) -> Worker {
        let shared = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let (tx, rx) = flume::unbounded();
        let s = shared.clone();
        std::thread::Builder::new()
            .name("pdf".into())
            .spawn(move || {
                if photo_start {
                    let (lock, signal) = &*s;
                    let pending = signal.wait_while(lock.lock().unwrap(), |s| s.open.is_empty() && s.batch_print.is_empty() && !s.quit).unwrap();
                    if pending.quit { return }
                }
                run(dll_dir, s, tx)
            })
            .expect("pdf thread");
        Worker { shared, rx }
    }

    fn with(&self, f: impl FnOnce(&mut State)) {
        let (m, c) = &*self.shared;
        f(&mut m.lock().unwrap());
        c.notify_one();
    }

    pub fn open(&self, doc: u64, path: PathBuf, password: Option<String>) {
        self.with(|s| s.open.push_back((doc, path, password)));
    }

    /// PDFium stays on its single owning thread. Photo-only print work does not wake it.
    pub fn print_work<T: Send + 'static>(
        &self,
        pdf: bool,
        f: impl FnOnce(Option<&Api>) -> Result<T, String> + Send + 'static,
    ) -> flume::Receiver<Result<T, String>> {
        let (tx, rx) = flume::bounded(1);
        let task: Box<dyn FnOnce(Option<&Api>) + Send> = Box::new(move |api| {
            if !tx.is_disconnected() {
                let _ = tx.send(f(api));
            }
        });
        if pdf {
            self.with(|s| s.batch_print.push_back(task));
        } else {
            std::thread::spawn(move || task(None));
        }
        rx
    }

    /// Closes document `doc` (its tab closed, or another file opened in it).
    pub fn close(&self, doc: u64) {
        self.with(|s| {
            // (an open still waiting is dropped; one under way is closed right after it)
            s.open.retain(|(id, _, _)| *id != doc);
            s.close.push(doc);
            s.wanted.retain(|r| r.key.doc != doc);
            s.layers.retain(|(d, _)| *d != doc);
            s.thumbs.retain(|t| t.0 != doc);
            s.outline.retain(|d| *d != doc);
            // (a save asked for before the tab closed is still written; edits are dropped)
            s.forms.retain(|(d, op)| *d != doc || matches!(op, FormOp::Save(_)));
            s.rects.retain(|r| r.doc != doc);
            if s.copy.as_ref().is_some_and(|c| c.doc == doc) {
                s.copy = None;
            }
            if s.search.as_ref().is_some_and(|j| j.doc == doc) {
                s.search = None;
            }
        });
    }

    /// Asks for a page's text layer.
    pub fn layer(&self, doc: u64, page: u32) {
        self.with(|s| {
            if !s.layers.contains(&(doc, page)) {
                s.layers.push((doc, page))
            }
        });
    }

    /// Asks for the text between two carets (for the clipboard).
    pub fn copy(&self, doc: u64, from: crate::select::Caret, to: crate::select::Caret) {
        let (from, to) = if (to.page, to.pos) < (from.page, from.pos) { (to, from) } else { (from, to) };
        self.with(|s| s.copy = Some(CopyJob { doc, from, to, next: from.page, parts: vec![] }));
    }

    /// The tiles the window wants now, most important first (replaces the earlier wishes).
    pub fn want(&self, tiles: Vec<TileReq>) {
        self.with(|s| s.wanted = tiles);
    }

    /// The small pages the side panel wants now (replaces the earlier wishes).
    pub fn thumbs(&self, list: Vec<(u64, u32, i32, i32, u8)>) {
        self.with(|s| s.thumbs = list);
    }

    /// Asks for the document's outline.
    pub fn outline(&self, doc: u64) {
        self.with(|s| {
            if !s.outline.contains(&doc) {
                s.outline.push(doc)
            }
        });
    }

    /// Tells the thread the window dropped these tiles (so they are rendered again if asked).
    pub fn forget(&self, keys: Vec<TileKey>) {
        if !keys.is_empty() {
            self.with(|s| s.forget.extend(keys));
        }
    }

    /// Hands an event to document `doc`'s form engine.
    pub fn form(&self, doc: u64, ev: FormEvent) {
        self.with(|s| s.forms.push_back((doc, FormOp::Event(ev))));
    }

    /// Writes document `doc` (as filled in) to `path`.
    pub fn save(&self, doc: u64, path: PathBuf) {
        self.with(|s| s.forms.push_back((doc, FormOp::Save(path))));
    }

    /// Draws a page for the print dialog (replaces a preview not drawn yet).
    pub fn preview(&self, req: PreviewReq) {
        self.with(|s| s.preview = Some(req));
    }

    pub fn print(&self, job: PrintJob) {
        self.with(|s| s.print = Some(job));
    }

    /// Starts search `job` (replacing any other); `None` just stops searching.
    pub fn search(&self, id: u64, job: Option<SearchJob>) {
        self.with(|s| {
            // (the other pane's search keeps its own requests)
            let old = s.search_id;
            s.rects.retain(|r| r.id != old);
            s.search_id = id;
            s.search = job;
        });
    }

    /// Asks where the hits on a page lie.
    pub fn rects(&self, job: RectsJob) {
        self.with(|s| {
            if !s.rects.iter().any(|r| r.id == job.id && r.page == job.page) {
                s.rects.push(job)
            }
        });
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.with(|s| s.quit = true);
    }
}

enum Task {
    BatchPrint(Box<dyn FnOnce(Option<&Api>) + Send>),
    Close(u64),
    Open(u64, PathBuf, Option<String>),
    Thumb(u64, u32, i32, i32, u8),
    Outline(u64),
    Layer(u64, u32),
    Copy(CopyJob),
    Preview(PreviewReq),
    Form(u64, FormEvent),
    Save(u64, PathBuf),
    Timers,
    Tile(TileReq),
    Rects(RectsJob),
    Search(SearchJob),
    Print(PrintJob),
}

/// Sends what form events came to, and lets the redrawn pages' tiles be drawn again.
fn send_form(tx: &flume::Sender<Msg>, doc: u64, out: FormOut, recent: &mut VecDeque<(TileKey, Instant)>) {
    if !out.dirty.is_empty() {
        recent.retain(|(k, _)| !(k.doc == doc && out.dirty.iter().any(|(p, _)| *p == k.page)));
        let _ = tx.send(Msg::FormDirty { doc, rects: out.dirty, edit: out.changed });
    }
    if out.changed {
        let _ = tx.send(Msg::FormChanged { doc });
    }
    if let Some(focus) = out.focus {
        let _ = tx.send(Msg::FormFocus { doc, focus });
    }
    if let Some(text) = out.copied {
        let _ = tx.send(Msg::FormCopied { text });
    }
}

fn run(dll_dir: PathBuf, shared: Arc<(Mutex<State>, Condvar)>, tx: flume::Sender<Msg>) {
    let api = Api::load(&dll_dir);
    trace::mark("pdfium loaded");
    // every open document (one per tab), by id
    let mut docs: HashMap<u64, Document> = HashMap::new();
    // tiles finished a moment ago: the window may ask again before it has seen them
    let mut recent: VecDeque<(TileKey, Instant)> = VecDeque::new();
    // after a slice of copying, a tile waiting goes first
    let mut copy_yield = false;
    loop {
        let task = {
            let (m, c) = &*shared;
            let mut s = m.lock().unwrap();
            loop {
                // (each time it wakes: a tile dropped and wished for again must not look done)
                for k in std::mem::take(&mut s.forget) {
                    recent.retain(|(r, _)| *r != k);
                }
                if s.quit {
                    if let Ok(api) = &api {
                        for (_, d) in docs.drain() {
                            d.close(api);
                        }
                    }
                    return;
                }
                // edits and saves first, in order (a document closing keeps its last save)
                if let Some((d, op)) = s.forms.pop_front() {
                    break match op {
                        FormOp::Event(ev) => Task::Form(d, ev),
                        FormOp::Save(p) => Task::Save(d, p),
                    };
                }
                if let Some(id) = s.close.pop() {
                    break Task::Close(id);
                }
                if let Some((id, p, pw)) = s.open.pop_front() {
                    break Task::Open(id, p, pw);
                }
                // the forms' timers (a field's caret blinking)
                let next_timer = docs.values().filter_map(|d| d.next_form_timer()).min();
                if next_timer.is_some_and(|t| t <= Instant::now()) {
                    break Task::Timers;
                }
                if !(copy_yield && !s.wanted.is_empty()) {
                    if let Some(job) = s.copy.take() {
                        copy_yield = true;
                        break Task::Copy(job);
                    }
                }
                copy_yield = false;
                if let Some(req) = s.preview.take() {
                    break Task::Preview(req);
                }
                if !s.wanted.is_empty() {
                    break Task::Tile(s.wanted.remove(0));
                }
                if !s.rects.is_empty() {
                    break Task::Rects(s.rects.remove(0));
                }
                if !s.layers.is_empty() {
                    let (d, p) = s.layers.remove(0);
                    break Task::Layer(d, p);
                }
                if !s.outline.is_empty() {
                    break Task::Outline(s.outline.remove(0));
                }
                if !s.thumbs.is_empty() {
                    let (d, p, w, h, look) = s.thumbs.remove(0);
                    break Task::Thumb(d, p, w, h, look);
                }
                if let Some(job) = s.print.take() {
                    break Task::Print(job);
                }
                if let Some(task) = s.batch_print.pop_front() { break Task::BatchPrint(task) }
                if let Some(job) = s.search.take() {
                    break Task::Search(job);
                }
                s = match next_timer {
                    Some(t) => c.wait_timeout(s, t.saturating_duration_since(Instant::now())).unwrap().0,
                    None => c.wait(s).unwrap(),
                };
            }
        };
        match task {
            Task::BatchPrint(task) => task(api.as_ref().ok()),
            Task::Close(id) => {
                if let (Ok(api), Some(d)) = (&api, docs.remove(&id)) {
                    d.close(api);
                }
                recent.retain(|(k, _)| k.doc != id);
            }
            Task::Open(id, path, password) => {
                let api = match &api {
                    Ok(a) => a,
                    Err(e) => {
                        let _ = tx.send(Msg::OpenFailed { doc: id, path, error: OpenError::Engine(e.clone()) });
                        continue;
                    }
                };

                match Document::open(api, &path, password.as_deref()) {
                    Ok(d) => {
                        trace::mark("document parsed");
                        let info = DocInfo {
                            path,
                            pages: d.pages.clone(),
                            widest: d.pages.iter().map(|p| p.0).fold(1.0, f32::max),
                            tall: d.pages.iter().map(|p| p.1).sum(),
                            tallest: d.pages.iter().map(|p| p.1).fold(1.0, f32::max),
                            wide_sum: d.pages.iter().map(|p| p.0).sum(),
                            title: d.title(api),
                            can_print: d.can_print,
                            can_copy: d.can_copy,
                            forms: d.forms,
                            // (bit 6: annotations and forms; bit 9: filling in alone)
                            can_fill: d.can_fill,
                        };
                        docs.insert(id, d);
                        let _ = tx.send(Msg::Opened { doc: id, info });
                    }
                    Err(error) => {
                        let _ = tx.send(Msg::OpenFailed { doc: id, path, error });
                    }
                }
            }
            Task::Tile(req) => {
                let (Ok(api), Some(d)) = (&api, docs.get_mut(&req.key.doc)) else { continue };
                let now = Instant::now();
                while recent.front().is_some_and(|(_, t)| now - *t > Duration::from_secs(2)) {
                    recent.pop_front();
                }
                if recent.iter().any(|(k, _)| *k == req.key) {
                    continue;
                }
                if let Some(bytes) = d.render_tile(api, &req) {
                    let n = bytes.len();
                    let img = image::RgbaImage::from_raw(req.w as u32, req.h as u32, bytes).expect("tile size");
                    let image = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(img)]));
                    recent.push_back((req.key, now));
                    let _ = tx.send(Msg::Tile { key: req.key, image, bytes: n });
                } else {
                    let _ = tx.send(Msg::TileFailed { key: req.key });
                }
            }
            Task::Thumb(d_id, page, w, h, look) => {
                let (Ok(api), Some(d)) = (&api, docs.get_mut(&d_id)) else { continue };
                if page as usize >= d.pages.len() || w <= 0 || h <= 0 || w > 2048 || h > 2048 {
                    continue;
                }
                let key = TileKey { doc: d_id, page, page_w: w as u32, page_h: h as u32, tx: 0, ty: 0, look };
                if let Some(bytes) = d.render_tile(api, &TileReq { key, x: 0, y: 0, w, h }) {
                    let img = image::RgbaImage::from_raw(w as u32, h as u32, bytes).expect("thumb size");
                    let image = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(img)]));
                    let _ = tx.send(Msg::Thumb { doc: d_id, page, w, h, look, image });
                }
            }
            Task::Form(d_id, ev) => {
                let (Ok(api), Some(d)) = (&api, docs.get_mut(&d_id)) else { continue };
                let out = d.form_event(api, ev);
                send_form(&tx, d_id, out, &mut recent);
                let _ = tx.send(Msg::FormDone { doc: d_id });
            }
            Task::Timers => {
                let Ok(api) = &api else { continue };
                for (&d_id, d) in docs.iter_mut() {
                    let mut out = FormOut::default();
                    d.form_timers(api, &mut out);
                    send_form(&tx, d_id, out, &mut recent);
                }
            }
            Task::Save(d_id, path) => {
                let (Ok(api), Some(d)) = (&api, docs.get_mut(&d_id)) else { continue };
                let result = d.save(api, &path);
                // (committing the field being typed in may have redrawn it)
                let mut out = FormOut::default();
                d.form_collect(api, &mut out);
                out.focus = Some(None);
                send_form(&tx, d_id, out, &mut recent);
                let _ = tx.send(Msg::Saved { doc: d_id, path, result });
            }
            Task::Preview(req) => {
                let (Ok(api), Some(d)) = (&api, docs.get_mut(&req.doc)) else { continue };
                if req.page as usize >= d.pages.len() || req.w <= 0 || req.h <= 0 || req.w > 4096 || req.h > 4096 {
                    continue;
                }
                if let Some(bytes) = d.printable(api).and_then(|doc| doc.render_page(api, req.page, req.w, req.h, req.rotate, req.gray)) {
                    let img = image::RgbaImage::from_raw(req.w as u32, req.h as u32, bytes).expect("preview size");
                    let image = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(img)]));
                    let _ = tx.send(Msg::Preview { req, image });
                } else {
                    let _ = tx.send(Msg::PreviewFailed { req });
                }
            }
            Task::Outline(d_id) => {
                let (Ok(api), Some(d)) = (&api, docs.get(&d_id)) else { continue };
                let items = Arc::new(d.outline(api));
                let _ = tx.send(Msg::Outline { doc: d_id, items });
            }
            Task::Layer(d_id, page) => {
                let (Ok(api), Some(d)) = (&api, docs.get_mut(&d_id)) else { continue };
                if page as usize >= d.pages.len() {
                    continue;
                }
                let layer = Arc::new(d.layer(api, page));
                let _ = tx.send(Msg::Layer { doc: d_id, page, layer });
            }
            Task::Copy(mut job) => {
                let (Ok(api), Some(d)) = (&api, docs.get_mut(&job.doc)) else { continue };
                if !d.can_copy {
                    continue;
                }
                // pages for ~10 ms, then back in the queue behind the tiles
                let last = job.to.page.min((d.pages.len() as u32).saturating_sub(1));
                let started = Instant::now();
                while job.next <= last && started.elapsed() < Duration::from_millis(10) {
                    job.parts.push(d.copy_part(api, job.next, job.from, job.to));
                    job.next += 1;
                }
                if job.next > last {
                    let _ = tx.send(Msg::Copied { doc: job.doc, text: job.parts.join("\r\n") });
                } else {
                    let (m, _) = &*shared;
                    let mut s = m.lock().unwrap();
                    if s.copy.is_none() {
                        s.copy = Some(job);
                    }
                }
            }
            Task::Rects(job) => {
                let (Ok(api), Some(d)) = (&api, docs.get_mut(&job.doc)) else { continue };
                if job.page as usize >= d.pages.len() {
                    continue;
                }
                let rects = d.hit_rects(api, job.page, &job.hits);
                let _ = tx.send(Msg::HitRects { id: job.id, page: job.page, rects });
            }
            Task::Search(mut job) => {
                let (Ok(api), Some(d)) = (&api, docs.get_mut(&job.doc)) else { continue };
                // a slice of pages at a time (~10 ms), so tiles and new wishes never wait long
                let started = Instant::now();
                while job.next < job.order.len() && started.elapsed() < Duration::from_millis(10) {
                    let page = job.order[job.next];
                    job.next += 1;
                    if page as usize >= d.pages.len() {
                        continue;
                    }
                    let hits = crate::search::find_all(d.text(api, page), &job.query);
                    if !hits.is_empty() {
                        let _ = tx.send(Msg::Found { id: job.id, page, hits });
                    }
                }
                let _ = tx.send(Msg::Searched { id: job.id, done: job.next, total: job.order.len() });
                if job.next < job.order.len() {
                    let (m, _) = &*shared;
                    let mut s = m.lock().unwrap();
                    if s.search_id == job.id && s.search.is_none() {
                        s.search = Some(job);
                    }
                }
            }
            Task::Print(mut job) => {
                let result = match (&api, docs.get_mut(&job.doc)) {
                    (Ok(_), Some(d)) if !d.can_print => Some(Err("This PDF doesn't allow printing.".into())),
                    (Ok(api), Some(d)) => crate::print::step(api, d, &mut job),
                    _ => Some(Err("The document was closed.".into())),
                };
                match result {
                    Some(result) => {
                        drop(job);
                        let _ = tx.send(Msg::Printed { result });
                    }
                    // more pages: back in the queue, after whatever the screen needs now
                    None => {
                        let (m, _) = &*shared;
                        let mut s = m.lock().unwrap();
                        if s.print.is_none() {
                            s.print = Some(job);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// PDFium is not thread-safe and tests run in parallel: one test at a time uses it.
    pub(crate) static PDFIUM: Mutex<()> = Mutex::new(());

    /// The test PDFs (tools/make_test_pdf.py into target/testpdf), made if `path` is missing.
    pub(crate) fn fixtures(path: &Path) {
        if path.exists() {
            return;
        }
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let status = std::process::Command::new("python")
            .args(["tools/make_test_pdf.py", "target/testpdf"])
            .current_dir(&root)
            .status();
        assert!(path.exists(), "{} is missing and `python tools/make_test_pdf.py target/testpdf` didn't make it ({status:?})", path.display());
    }

    /// A one-page PDF (200 Ãƒâ€” 100 pt) with a black square at (20, 20)Ã¢â‚¬â€œ(70, 70) in PDF coordinates.
    pub(crate) fn tiny_pdf() -> Vec<u8> {
        let content = "0 0 0 rg 20 20 50 50 re f";
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >>".to_string(),
            format!("<< /Length {} >>\nstream\n{}\nendstream", content.len(), content),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = vec![];
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n{}\nendobj\n", i + 1, o).as_bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
        for o in offsets {
            out.extend(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
        out
    }

    /// A one-page PDF (200 Ãƒâ€” 100 pt) with "Hello Skyleaf, hello" set in Helvetica 12 at (20, 50).
    fn text_pdf() -> Vec<u8> {
        let content = "BT /F1 12 Tf 20 50 Td (Hello Skyleaf, hello) Tj ET";
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
            format!("<< /Length {} >>\nstream\n{}\nendstream", content.len(), content),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = vec![];
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n{}\nendobj\n", i + 1, o).as_bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
        for o in offsets {
            out.extend(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
        out
    }

    #[test]
    fn finds_text_and_where_it_is() {
        let _one = PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&dll_dir()).expect("pdfium");
        let path = std::env::temp_dir().join(format!("skyleaf-text-test-{}.pdf", std::process::id()));
        std::fs::write(&path, text_pdf()).unwrap();
        let mut doc = Document::open(&api, &path, None).expect("open");
        let hits = crate::search::find_all(doc.text(&api, 0), &crate::search::fold_query("HELLO"));
        assert_eq!(hits.len(), 2);
        let rects = doc.hit_rects(&api, 0, &hits);
        let r = rects[0][0];
        // the first "Hello" starts 20 pt from the left of a 200 pt page, its baseline 50 pt up
        assert!((r[0] - 0.10).abs() < 0.02, "{r:?}");
        assert!(r[1] > 0.30 && r[3] < 0.55 && r[3] > r[1], "{r:?}");
        assert!(rects[1][0][0] > r[2], "the second hello is further right");
        doc.close(&api);
        let _ = std::fs::remove_file(&path);
    }

    fn dll_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium")
    }

    #[test]
    fn opens_and_renders_a_tile() {
        let _one = PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&dll_dir()).expect("pdfium");
        let dir = std::env::temp_dir().join(format!("skyleaf-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tiny.pdf");
        std::fs::write(&path, tiny_pdf()).unwrap();

        let mut doc = Document::open(&api, &path, None).expect("open");
        assert_eq!(doc.pages, vec![(200.0, 100.0)]);
        // the page at 2 px per point is 400 Ãƒâ€” 200; take the tile 0..200 Ãƒâ€” 0..200 (the left half)
        let key = TileKey { doc: 1, page: 0, page_w: 400, page_h: 200, tx: 0, ty: 0, look: 0 };
        let px = doc.render_tile(&api, &TileReq { key, x: 0, y: 0, w: 200, h: 200 }).expect("render");
        let at = |x: usize, y: usize| &px[(y * 200 + x) * 4..(y * 200 + x) * 4 + 4];
        // the square spans x 40..140 and (from the top) y 60..160 at this size
        assert_eq!(at(90, 110), &[0, 0, 0, 255]);
        assert_eq!(at(10, 10), &[255, 255, 255, 255]);
        assert_eq!(at(150, 110), &[255, 255, 255, 255]);
        // an offset tile sees the same page moved: x 100..300 holds the square's right part
        let px2 = doc.render_tile(&api, &TileReq { key, x: 100, y: 0, w: 200, h: 200 }).unwrap();
        assert_eq!(&px2[(110 * 200 + 20) * 4..(110 * 200 + 20) * 4 + 4], &[0, 0, 0, 255]);
        assert_eq!(&px2[(110 * 200 + 60) * 4..(110 * 200 + 60) * 4 + 4], &[255, 255, 255, 255]);
        doc.close(&api);

        std::fs::write(&path, b"not a pdf at all").unwrap();
        assert_eq!(Document::open(&api, &path, None).err(), Some(OpenError::NotPdf));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod bench {
    use super::*;

    /// `SKYLEAF_BENCH_PDF=file.pdf cargo test --release index_speed -- --ignored --nocapture`:
    /// how long reading every page's text for search takes, and a search over all of it.
    #[test]
    #[ignore]
    fn index_speed() {
        let Some(path) = std::env::var_os("SKYLEAF_BENCH_PDF") else { return };
        let _one = tests::PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium")).unwrap();
        let mut doc = Document::open(&api, std::path::Path::new(&path), None).unwrap();
        let n = doc.pages.len() as u32;
        let t = Instant::now();
        let chars: usize = (0..n).map(|p| doc.text(&api, p).len()).sum();
        let index = t.elapsed();
        let q = crate::search::fold_query("skyleaf page");
        let t = Instant::now();
        let hits: usize = (0..n).map(|p| crate::search::find_all(doc.text(&api, p), &q).len()).sum();
        let search = t.elapsed();
        println!("{n} pages, {chars} chars: text read in {index:?}; a search over all of it in {search:?} ({hits} hits)");
        doc.close(&api);
    }
}

#[cfg(test)]
mod password_tests {
    use super::*;

    /// tools/make_test_pdf.py writes target/testpdf/locked.pdf (password "skyleaf").
    #[test]
    fn opens_only_with_the_password() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/testpdf/locked.pdf");
        if !path.exists() {
            return; // (the test PDFs haven't been made on this machine)
        }
        let _one = tests::PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium")).unwrap();
        assert_eq!(Document::open(&api, &path, None).err(), Some(OpenError::Password));
        assert_eq!(Document::open(&api, &path, Some("wrong")).err(), Some(OpenError::Password));
        let mut doc = Document::open(&api, &path, Some("skyleaf")).expect("opens with the password");
        let layer = doc.layer(&api, 0);
        let text: String = layer.chars.iter().collect();
        assert!(text.contains("Unlocked: Skyleaf"), "{text:?}");
        // every visible character has a box on the page
        assert!(layer.boxes.iter().zip(&layer.chars).filter(|(_, c)| !c.is_whitespace()).all(|(b, _)| b[2] > b[0] && b[0] >= 0.0 && b[2] <= 1.0));
        doc.close(&api);
    }
}


#[cfg(test)]
mod link_tests {
    use super::*;
    use crate::select::Target;

    /// tools/make_test_pdf.py writes target/testpdf/links.pdf: on page 1 a link to page 3 and a
    /// web address written in the text.
    #[test]
    fn finds_links_and_where_they_go() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/testpdf/links.pdf");
        crate::pdf::tests::fixtures(&path);
        let _one = tests::PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium")).unwrap();
        let mut doc = Document::open(&api, &path, None).unwrap();
        let layer = doc.layer(&api, 0);
        println!("{:#?}", layer.links);
        let to_page = layer.links.iter().find(|l| matches!(l.target, Target::Page { .. })).expect("page link");
        assert!(matches!(to_page.target, Target::Page { page: 2, .. }), "{:?}", to_page.target);
        // the link box is around "Chapter three ... page 3": x 70..300 pt, y 108..128 pt from the top
        let r = to_page.rects[0];
        assert!((r[0] - 70.0 / 595.0).abs() < 0.01 && (r[1] - 108.0 / 842.0).abs() < 0.01, "{r:?}");
        let web = layer.links.iter().find(|l| matches!(&l.target, Target::Uri(u) if u.contains("example.com"))).expect("web link");
        assert!(web.rects[0][1] > r[3], "the web address is below the contents line");
        doc.close(&api);
    }
}

#[cfg(test)]
mod outline_tests {
    use super::*;
    use crate::select::Target;

    /// links.pdf has an outline: Contents (page 1), Chapter three (page 3) › Section 3.1 (half way).
    #[test]
    fn reads_the_outline() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/testpdf/links.pdf");
        crate::pdf::tests::fixtures(&path);
        let _one = tests::PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium")).unwrap();
        let mut doc = Document::open(&api, &path, None).unwrap();
        let o = doc.outline(&api);
        let titles: Vec<(&str, u8)> = o.iter().map(|i| (i.title.as_str(), i.depth)).collect();
        assert_eq!(titles, vec![("Contents", 0), ("Chapter three", 0), ("Section 3.1", 1)]);
        assert!(matches!(o[1].target, Some(Target::Page { page: 2, y: Some(y) }) if y.abs() < 0.001), "{:?}", o[1].target);
        assert!(matches!(o[2].target, Some(Target::Page { page: 2, y: Some(y) }) if (y - 0.5).abs() < 0.01));
        // a thumbnail is a whole page drawn small
        let key = TileKey { doc: 1, page: 0, page_w: 60, page_h: 85, tx: 0, ty: 0, look: 0 };
        let px = doc.render_tile(&api, &TileReq { key, x: 0, y: 0, w: 60, h: 85 }).unwrap();
        assert_eq!(px.len(), 60 * 85 * 4);
        let _ = &mut doc;
        doc.close(&api);
    }
}

#[cfg(test)]
mod form_tests {
    use super::*;

    /// form.pdf (tools/make_test_pdf.py): Name (text) at 140..420 × 118..138 pt from the top,
    /// Note (multi-line), "I agree" (check box), City (combo box).
    #[test]
    fn fills_in_and_saves_a_form() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/testpdf/form.pdf");
        crate::pdf::tests::fixtures(&path);
        let _one = tests::PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium")).unwrap();
        let mut doc = Document::open(&api, &path, None).unwrap();
        assert_eq!(doc.forms, 1);
        let layer = doc.layer(&api, 0);
        let kinds: Vec<u8> = layer.fields.iter().map(|f| f.kind).collect();
        use crate::forms::{FIELD_CHECKBOX, FIELD_COMBO, FIELD_TEXT};
        assert_eq!(kinds, vec![FIELD_TEXT, FIELD_TEXT, FIELD_CHECKBOX, FIELD_COMBO, FIELD_TEXT]);
        let name = layer.fields[0].rect;
        assert!((name[0] - 140.0 / 595.0).abs() < 0.01 && (name[1] - 118.0 / 842.0).abs() < 0.01, "{name:?}");

        // a click in Name gives it the keyboard
        let (cx, cy) = ((name[0] + name[2]) / 2.0, (name[1] + name[3]) / 2.0);
        for kind in [MouseKind::Down, MouseKind::Up] {
            let out = doc.form_event(&api, FormEvent::Mouse { page: 0, fx: cx, fy: cy, kind, mods: 0 });
            if kind == MouseKind::Up {
                let focus = out.focus.expect("focus asked").expect("a field has focus");
                assert_eq!((focus.0, focus.1), (0, crate::forms::FIELD_TEXT));
            }
        }
        let out = doc.form_event(&api, FormEvent::Text("Zoran Š".into()));
        assert!(out.changed, "typing changes the document");
        assert!(!out.dirty.is_empty(), "and redraws the field");
        // Backspace in an empty field changes nothing (Note is empty)
        let note = layer.fields[1].rect;
        let (nx, ny) = ((note[0] + note[2]) / 2.0, (note[1] + note[3]) / 2.0);
        doc.form_event(&api, FormEvent::Mouse { page: 0, fx: nx, fy: ny, kind: MouseKind::Down, mods: 0 });
        doc.form_event(&api, FormEvent::Mouse { page: 0, fx: nx, fy: ny, kind: MouseKind::Up, mods: 0 });
        let out = doc.form_event(&api, FormEvent::Key { vk: 0x08, ch: Some(8), mods: 0 });
        assert!(!out.changed, "Backspace in an empty field is no change");
        // an emoji goes in whole
        let out = doc.form_event(&api, FormEvent::Text("a😀b".into()));
        assert!(out.changed);
        doc.form_event(&api, FormEvent::SelectAll);
        assert_eq!(doc.form_event(&api, FormEvent::Copy).copied.as_deref(), Some("a😀b"));
        // back to Name
        doc.form_event(&api, FormEvent::Mouse { page: 0, fx: cx, fy: cy, kind: MouseKind::Down, mods: 0 });
        doc.form_event(&api, FormEvent::Mouse { page: 0, fx: cx, fy: cy, kind: MouseKind::Up, mods: 0 });
        doc.form_event(&api, FormEvent::Key { vk: 0x23, ch: None, mods: 0 });
        // Backspace, then select all and copy
        doc.form_event(&api, FormEvent::Key { vk: 0x08, ch: Some(8), mods: 0 });
        doc.form_event(&api, FormEvent::SelectAll);
        let copied = doc.form_event(&api, FormEvent::Copy).copied;
        assert_eq!(copied.as_deref(), Some("Zoran "));
        // the check box
        let agree = layer.fields[2].rect;
        let (ax, ay) = ((agree[0] + agree[2]) / 2.0, (agree[1] + agree[3]) / 2.0);
        doc.form_event(&api, FormEvent::Mouse { page: 0, fx: ax, fy: ay, kind: MouseKind::Down, mods: 0 });
        let up = doc.form_event(&api, FormEvent::Mouse { page: 0, fx: ax, fy: ay, kind: MouseKind::Up, mods: 0 });
        assert!(up.changed, "checking it changes the document");
        // drawn with its fields
        let key = TileKey { doc: 1, page: 0, page_w: 595, page_h: 842, tx: 0, ty: 0, look: 0 };
        assert!(doc.render_tile(&api, &TileReq { key, x: 0, y: 0, w: 595, h: 842 }).is_some());

        // printed (and previewed) from a copy with the fields flattened in: what was typed shows,
        // a field marked not to print doesn't
        let dark_in = |px: &[u8], r: [f32; 4]| {
            let (x0, y0, x1, y1) = ((r[0] * 595.0) as usize, (r[1] * 842.0) as usize, (r[2] * 595.0) as usize, (r[3] * 842.0) as usize);
            (y0 + 3..y1 - 3).flat_map(|y| (x0 + 3..x1 - 3).map(move |x| (x, y))).filter(|&(x, y)| px[(y * 595 + x) * 4] < 100).count()
        };
        let screen = layer.fields[4].rect;
        let px = doc.printable(&api).unwrap().render_page(&api, 0, 595, 842, 0, false).unwrap();
        assert!(dark_in(&px, name) > 20, "the typed name prints ({} dark pixels)", dark_in(&px, name));
        assert_eq!(dark_in(&px, screen), 0, "a field marked not to print stays off paper");
        doc.drop_print_copy(&api);

        // saved, the values are in the file
        let out_path = std::env::temp_dir().join(format!("skyleaf-form-{}.pdf", std::process::id()));
        doc.save(&api, &out_path).unwrap();
        doc.close(&api);
        let saved = std::fs::read(&out_path).unwrap();
        assert!(saved.len() > std::fs::metadata(&path).unwrap().len() as usize);
        let mut again = Document::open(&api, &out_path, None).unwrap();
        assert_eq!(again.forms, 1);
        let _ = again.layer(&api, 0);
        again.close(&api);
        let text = String::from_utf8_lossy(&saved);
        assert!(text.contains("Zoran") || text.contains("005A006F"), "the typed name is saved");
        assert!(text.contains("/V /Yes") || text.contains("/V/Yes"), "the check box is saved checked");
        let _ = std::fs::remove_file(&out_path);

        // saving over a file another app changed since it was opened is refused
        let path2 = std::env::temp_dir().join(format!("skyleaf-form2-{}.pdf", std::process::id()));
        std::fs::copy(&path, &path2).unwrap();
        let mut doc = Document::open(&api, &path2, None).unwrap();
        doc.form_event(&api, FormEvent::Text("x".into()));
        std::thread::sleep(std::time::Duration::from_millis(20));
        let mut other = std::fs::read(&path2).unwrap();
        other.extend_from_slice(b"
% changed elsewhere
");
        std::fs::write(&path2, &other).unwrap();
        assert_eq!(doc.save(&api, &path2), Err(SaveError::Changed));
        assert_eq!(std::fs::read(&path2).unwrap(), other, "the other app's file is untouched");
        doc.close(&api);
        let _ = std::fs::remove_file(&path2);
    }
}
