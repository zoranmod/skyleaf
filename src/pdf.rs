//! PDFium, loaded at run time from the pdfium.dll next to the exe, and what Skyleaf does with a
//! document through it. Each window has a thread of its own for this (see `worker`); PDFium is
//! not thread-safe, so they take turns.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::fs::File;
use std::cell::RefCell;
use std::os::windows::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use gpui::RenderImage;

mod api;
mod blocks;
mod lettering;
pub mod notes;
pub use api::Api;

use crate::forms::{FIELD_CHECKBOX, FIELD_COMBO, FIELD_LIST, FIELD_RADIO, FIELD_TEXT, FormInfo, MemWriter, SaveError, SaveTarget, Writer};
use crate::search::{HitRects, PageHits};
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

type FForm = *mut c_void;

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
    len: u32,
    blocks: RefCell<blocks::Blocks>,
}

unsafe extern "C" fn get_block(param: *mut c_void, pos: u32, buf: *mut u8, size: u32) -> i32 {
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
enum Input {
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

/// Page dimensions never change when filling forms. The window, PDF worker,
/// selection code and print snapshot can all share this allocation.
pub type PageSizes = Arc<Vec<(f32, f32)>>;

/// An open document. PDFium reads the file lazily through `get_block`: opening a 500 MB PDF reads
/// only its cross-reference table and the pages that are shown.
pub struct Document<'api> {
    // The engine and its DLL must outlive the last page and form callback.
    api: &'api Api,
    raw: FDoc,
    input: Input,
    pub pages: PageSizes,
    open_pages: HashMap<i32, FPage>,
    recent_pages: VecDeque<i32>,
    /// Each page's text as search compares it (see search.rs), read the first time it's searched.
    texts: HashMap<u32, crate::search::PageText>,
    text_bytes: usize,
    scratch: crate::search::PageText,
    pub can_print: bool,
    can_fill: bool,
    can_annotate: bool,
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
    pub(crate) stamp: Option<crate::forms::FileStamp>,
    password: Option<std::ffi::CString>,
    /// A document with a form prints from a copy of itself in memory, its fields flattened into
    /// the pages as a printer gets them (fields marked not to print stay off paper).
    print_copy: Option<Box<Document<'api>>>,
    copy_stale: bool,
    /// A print job is under way from `print_copy`: edits made meanwhile wait for the next job
    /// (every page and copy of one job comes from the same filled-in form).
    print_frozen: bool,
    flattened: HashSet<u32>,
    geo: DestGeo,
}

/// A file opened to be read as a PDF. Opening it needs no PDFium, and can take a while on a
/// network drive.
pub struct Source {
    file: File,
    len: u32,
    stamp: Option<crate::forms::FileStamp>,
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

const OPEN_PAGES: usize = 12;
/// Characters read from one page at most (a page with more is cut there).
const MAX_CHARS: i32 = 200_000;
/// Beyond this much indexed text, search one page at a time without evicting
/// the entire index on the next forward scan.
const TEXT_BUDGET: usize = 32 << 20;
/// Longest web address or title taken from a file (bytes).
const MAX_TEXT_BYTES: u64 = 16 * 1024;

/// PDFium draws into this owned, opaque white BGRA buffer. Both the stride
/// and the byte count must fit before handing it to native code.
fn white_bitmap(w: i32, h: i32) -> Option<Vec<u8>> {
    if w <= 0 || h <= 0 { return None; }
    let bytes = w.checked_mul(4)?.checked_mul(h)? as usize;
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(bytes).ok()?;
    pixels.resize(bytes, 255);
    Some(pixels)
}

impl<'api> Document<'api> {
    pub fn open(api: &'api Api, path: &Path, password: Option<&str>) -> Result<Self, OpenError> {
        Self::load(api, path, Source::open(path)?, password)
    }

    /// `path`, already opened as `source`.
    pub fn load(api: &'api Api, path: &Path, source: Source, password: Option<&str>) -> Result<Self, OpenError> {
        let Source { file, len, stamp } = source;
        let reader = Box::into_raw(Box::new(Reader { file, len, blocks: RefCell::default() }));
        let access = Box::into_raw(Box::new(FileAccess { len, get_block, param: reader as *mut c_void }));
        let input = Input::File { reader, access };
        let pw = password.and_then(|p| std::ffi::CString::new(p).ok());
        let raw = unsafe { (api.load_custom)(access, pw.as_ref().map_or(std::ptr::null(), |p| p.as_ptr())) };
        if raw.is_null() {
            let error = unsafe { (api.last_error)() };
            return Err(match error {
                2 => OpenError::File("the file could not be read".into()),
                4 => OpenError::Password,
                5 => OpenError::Security,
                _ => OpenError::NotPdf,
            });
        }
        let mut doc = Self::from_raw(api, raw, input, Arc::default());
        let count = unsafe { (api.page_count)(raw) };
        if count <= 0 { return Err(OpenError::NotPdf); }
        let pages = Arc::make_mut(&mut doc.pages);
        pages.try_reserve_exact(count as usize)
            .map_err(|_| OpenError::File("Not enough memory for the page list.".into()))?;
        for i in 0..count {
            let mut s = SizeF::default();
            let ok = unsafe { (api.page_size)(raw, i, &mut s) } != 0;
            pages.push(if ok && s.w > 0.0 && s.h > 0.0 { (s.w.min(14400.0), s.h.min(14400.0)) } else { (612.0, 792.0) });
        }
        doc.path = path.to_path_buf();
        doc.stamp = stamp;
        doc.password = pw;
        // Signature fields live in an AcroForm. Skip the extra traversal for
        // ordinary PDFs and keep the worker-side check at mutation time.
        let form_type = unsafe { (api.form_type)(raw) };
        if form_type != 0 {
            doc.can_annotate &= unsafe { (api.signature_count)(raw) } == 0;
        }
        match form_type {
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
        Ok(doc)
    }

    /// A loaded document around PDFium's handle (no form engine yet).
    fn from_raw(api: &'api Api, raw: FDoc, input: Input, pages: PageSizes) -> Self {
        let permissions = unsafe { (api.permissions)(raw) };
        Self {
            api,
            raw,
            input,
            pages,
            open_pages: HashMap::new(),
            recent_pages: VecDeque::new(),
            texts: HashMap::new(),
            text_bytes: 0,
            scratch: Default::default(),
            can_annotate: permissions & (1 << 5) != 0,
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
            print_frozen: false,
            flattened: Default::default(),
            geo: DestGeo::default(),
        }
    }

    /// The document to print (and preview) from: itself, or for a document with a form a copy
    /// with the fields as filled in, made again after any change.
    pub fn printable(&mut self) -> Option<&mut Self> {
        let api = self.api;
        if self.form.is_null() {
            return Some(self);
        }
        if self.print_copy.is_none() || (self.copy_stale && !self.print_frozen) {
            self.print_copy = None;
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
                    let copy = Self::from_raw(api, raw, Input::Snapshot { _bytes: data }, self.pages.clone());
                    if unsafe { (api.page_count)(raw) } == self.pages.len() as i32 {
                        self.print_copy = Some(Box::new(copy));
                    }
                }
            }
        }
        self.print_copy.as_deref_mut()
    }

    /// Done printing: the copy goes.
    pub fn drop_print_copy(&mut self) {
        self.print_frozen = false;
        self.print_copy = None;
    }

    /// A print job starts: its copy is made now (with the form as filled in) and kept as it is
    /// until the job ends, whatever is typed meanwhile.
    pub fn freeze_print_copy(&mut self) -> bool {
        self.print_frozen = false;
        self.print_frozen = self.printable().is_some();
        self.print_frozen
    }

    /// The print dialog closed without printing: its copy goes (not one a job is printing from).
    pub fn release_preview_copy(&mut self) {
        if !self.print_frozen {
            self.drop_print_copy();
        }
    }

    /// In a copy to print from: page `index` with its fields flattened into it, as printed.
    fn flatten_for_print(&mut self, index: u32) -> bool {
        let api = self.api;
        if !matches!(self.input, Input::Snapshot { .. }) || self.flattened.contains(&index) {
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

    pub fn title(&self) -> Option<String> {
        let api = self.api;
        let tag = c"Title".as_ptr();
        let need = unsafe { (api.meta_text)(self.raw, tag, std::ptr::null_mut(), 0) };
        if need <= 2 || need as u64 > MAX_TEXT_BYTES {
            return None;
        }
        let mut buf = vec![0u16; (need as usize).div_ceil(2)];
        unsafe { (api.meta_text)(self.raw, tag, buf.as_mut_ptr() as *mut c_void, need) };
        while buf.last() == Some(&0) {
            buf.pop();
        }
        let s = String::from_utf16_lossy(&buf).trim().to_string();
        (!s.is_empty()).then_some(s)
    }

    fn page(&mut self, index: i32) -> Option<FPage> {
        let api = self.api;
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
                    self.forget_page(old, op);
                    unsafe { (api.close_page)(op) };
                }
            }
        }
        if let Some(info) = self.form_info {
            unsafe {
                (*info).state.pages.insert(index, p);
                (api.form_after_load)(p, self.form);
            }
        }
        self.open_pages.insert(index, p);
        self.recent_pages.push_back(index);
        Some(p)
    }

    /// Tells the form engine a page is about to close.
    fn forget_page(&mut self, index: i32, p: FPage) {
        let api = self.api;
        if let Some(info) = self.form_info {
            if unsafe { (*info).state.pages.get(&index) == Some(&p) } {
                unsafe {
                    (api.form_before_close)(p, self.form);
                    (*info).state.pages.remove(&index);
                    // A later page may be allocated at this same address.
                    (*info).state.invalid.retain(|(handle, _)| *handle != p);
                }
            }
        }
    }

    /// One tile of a page drawn `page_w` × `page_h` device pixels: the rectangle x, y, w, h of it,
    /// as BGRA on white (GPUI's image format, so nothing is converted).
    pub fn render_tile(&mut self, req: &TileReq) -> Option<Vec<u8>> {
        let api = self.api;
        let page = self.page(req.key.page as i32)?;
        let (w, h) = (req.w, req.h);
        let mut buf = white_bitmap(w, h)?;
        unsafe {
            let bmp = (api.bitmap_create)(w, h, BITMAP_BGRA, buf.as_mut_ptr() as *mut c_void, w * 4);
            if bmp.is_null() {
                return None;
            }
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
    pub fn render_page(&mut self, index: u32, w: i32, h: i32, rotate: i32, gray: bool) -> Option<Vec<u8>> {
        let api = self.api;
        if !self.flatten_for_print(index) { return None; }
        let page = self.page(index as i32)?;
        let mut buf = white_bitmap(w, h)?;
        unsafe {
            let bmp = (api.bitmap_create)(w, h, BITMAP_BGRA, buf.as_mut_ptr() as *mut c_void, w * 4);
            if bmp.is_null() {
                return None;
            }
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
    fn with_page<R>(&mut self, index: u32, f: impl FnOnce(FPage) -> R) -> Option<R> {
        let api = self.api;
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
    pub fn text(&mut self, index: u32) -> &crate::search::PageText {
        let api = self.api;
        if !self.texts.contains_key(&index) {
            let folded = self
                .with_page(index, |p| unsafe {
                    let tp = (api.text_load)(p);
                    if tp.is_null() {
                        return crate::search::PageText::default();
                    }
                    let n = (api.text_count)(tp).clamp(0, MAX_CHARS);
                    let chars = crate::select::decode_units(n as usize, |i| (api.text_unicode)(tp, i as i32));
                    let t = crate::search::fold_text(chars);
                    (api.text_close)(tp);
                    t
                })
                .unwrap_or_default();
            let bytes = folded.bytes() + size_of::<(u32, crate::search::PageText)>();
            if self.text_bytes + bytes > TEXT_BUDGET {
                self.scratch = folded;
                return &self.scratch;
            }
            self.text_bytes += bytes;
            self.texts.insert(index, folded);
        }
        &self.texts[&index]
    }

    /// Where each hit (first char, char count) lies on page `index`: rectangles as fractions of
    /// the page as shown (0..1 from its top left), one or more per hit (a hit across lines).
    pub fn hit_rects(&mut self, index: u32, hits: &[(u32, u32)]) -> HitRects {
        let api = self.api;
        let Some(&(w, h)) = self.pages.get(index as usize) else { return Default::default() };
        let (sx, sy) = (((w * 16.0) as i32).max(1), ((h * 16.0) as i32).max(1));
        self.with_page(index, |p| unsafe {
            let tp = (api.text_load)(p);
            if tp.is_null() {
                return HitRects::default();
            }
            let to = |x: f64, y: f64| {
                let (mut dx, mut dy) = (0, 0);
                (api.page_to_device)(p, 0, 0, sx, sy, 0, x, y, &mut dx, &mut dy);
                (dx as f32 / sx as f32, dy as f32 / sy as f32)
            };
            let mut out = HitRects::with_capacity(hits.len());
            for &(start, len) in hits {
                let n = (api.text_count_rects)(tp, start as i32, len as i32).max(0);
                out.push((0..n).filter_map(|i| {
                    let (mut l, mut t, mut r, mut b) = (0.0, 0.0, 0.0, 0.0);
                    if (api.text_rect)(tp, i, &mut l, &mut t, &mut r, &mut b) == 0 {
                        return None;
                    }
                    let (x0, y0) = to(l, t);
                    let (x1, y1) = to(r, b);
                    Some([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)])
                }));
            }
            (api.text_close)(tp);
            out
        })
        .unwrap_or_default()
    }

    /// Page `index`'s text layer: every character with its box, and the page's links (link
    /// annotations, and web addresses written in the text), all as fractions of the page as shown.
    pub fn layer(&mut self, index: u32) -> crate::select::Layer {
        let api = self.api;
        use crate::select::{Layer, Link, Target};
        let Some(&(w, h)) = self.pages.get(index as usize) else { return Default::default() };
        let (sx, sy) = (((w * 16.0) as i32).max(1), ((h * 16.0) as i32).max(1));
        let raw = self.raw;
        let form = self.form;
        let notes_allowed = self.can_annotate && self.forms != 2;
        let sizes = self.pages.clone();
        // (where links point stays known: a page of contents often shares its targets)
        let mut geo = std::mem::take(&mut self.geo);
        let layer = self.with_page(index, |p| unsafe {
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
            // One pass for widgets and editable FreeText. No page content or annotation
            // strings are fetched for unrelated subtypes.
            if !form.is_null() || notes_allowed {
                for i in 0..(api.annot_count)(p).clamp(0, 10_000) {
                    let a = (api.annot_get)(p, i);
                    if a.is_null() { continue; }
                    let mut r = RectF::default();
                    let kind = (api.annot_subtype)(a);
                    let widget = kind == 20 && !form.is_null();
                    let note = kind == 3 && notes_allowed && layer.notes.len() < notes::MAX_NOTES;
                    if (widget || note) && (api.annot_rect)(a, &mut r) != 0 {
                        let rr = rect(r.left as f64, r.top as f64, r.right as f64, r.bottom as f64);
                        if widget {
                            let kind = (api.annot_field_type)(form, a).clamp(0, 255) as u8;
                            let read_only = (api.annot_field_flags)(form, a) & 1 != 0;
                            if kind > 0 && kind < 8 {
                                layer.fields.push(crate::select::Field { rect: rr, kind, read_only });
                            }
                        } else if let Some(n) = notes::read(api, a, i, rr) {
                            layer.notes.push(n);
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
            layer.boxes.reserve(n as usize);
            layer.chars = crate::select::decode_units(n as usize, |i| (api.text_unicode)(tp, i as i32)).collect();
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
        });
        self.geo = geo;
        layer.unwrap_or_default()
    }

    /// The document's outline (its bookmarks, "Contents"), flattened in reading order with each
    /// entry's depth. Bounded (depth 8, 5000 entries, each bookmark once) against odd files.
    /// Where on its page an entry points is only estimated: see `outline_step`.
    pub fn outline(&self, doc: u64) -> OutlineJob {
        let api = self.api;
        let mut out = vec![];
        let mut heights = vec![];
        let mut seen = HashSet::new();
        // (bookmark, depth): a stack of next siblings to visit, deepest first
        let mut stack = vec![(unsafe { (api.bm_first)(self.raw, std::ptr::null_mut()) }, 0u8)];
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
                let mut buf = vec![0u16; (n as usize).div_ceil(2)];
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
                if !title.is_empty() {
                    let place = dest_place(api, self.raw, &self.pages, dest);
                    if let Some((page, Some(y))) = place {
                        heights.push((out.len(), page, y));
                    }
                    let target = place.map(|(page, y)| crate::select::Target::Page { page, y: y.map(|y| plain_frac(y, self.height(page))) });
                    out.push(OutlineItem { title, depth, target });
                }
            }
        }
        OutlineJob { doc, items: out, heights, next: 0 }
    }

    /// Works out more of the exact places of an outline (each new page is loaded for it), for
    /// about 10 ms. True when all are known.
    pub fn outline_step(&mut self, job: &mut OutlineJob) -> bool {
        let started = Instant::now();
        while let Some(&(item, page, y)) = job.heights.get(job.next) {
            if started.elapsed() >= Duration::from_millis(10) { return false; }
            let y = self.geo.y_frac(self.api, self.raw, page, y, self.pages[page as usize].1.max(1.0));
            job.items[item].target = Some(crate::select::Target::Page { page, y: Some(y) });
            job.next += 1;
        }
        true
    }

    fn height(&self, page: u32) -> f32 {
        self.pages.get(page as usize).map_or(1.0, |p| p.1.max(1.0))
    }

    /// The text between two carets, as it goes to the clipboard (pages joined by line breaks).
    #[cfg(test)]
    pub fn text_between(&mut self, from: crate::select::Caret, to: crate::select::Caret) -> String {
        let last = (self.pages.len() as u32).saturating_sub(1);
        let mut job = CopyJob::new(0, from, to);
        while job.next <= to.page.min(last) {
            job.append(&self.copy_part(job.next, from, to)).unwrap();
        }
        String::from_utf16(&job.finish()).unwrap()
    }

    /// Page `page`'s share of the text between two carets.
    pub fn copy_part(&mut self, page: u32, from: crate::select::Caret, to: crate::select::Caret) -> String {
        let api = self.api;
        self.with_page(page, |p| unsafe {
            let tp = (api.text_load)(p);
            if tp.is_null() {
                return String::new();
            }
            let n = (api.text_count)(tp).clamp(0, MAX_CHARS) as u32;
            let a = if page == from.page { from.pos.min(n) } else { 0 };
            let b = if page == to.page { to.pos.min(n) } else { n };
            let chars = crate::select::decode_units(b.saturating_sub(a) as usize, |i| (api.text_unicode)(tp, a as i32 + i as i32));
            let t = crate::select::clean(chars);
            (api.text_close)(tp);
            t
        })
        .unwrap_or_default()
    }

    /// A page point as fractions (0..1 from the top left, the page as stored) in PDF coordinates.
    fn page_coords(&self, p: FPage, index: u32, fx: f32, fy: f32) -> (f64, f64) {
        let api = self.api;
        let (w, h) = self.pages.get(index as usize).copied().unwrap_or((612.0, 792.0));
        let (sx, sy) = (((w * 16.0) as i32).max(1), ((h * 16.0) as i32).max(1));
        let (mut x, mut y) = (0.0, 0.0);
        unsafe { (api.device_to_page)(p, 0, 0, sx, sy, 0, (fx * sx as f32) as i32, (fy * sy as f32) as i32, &mut x, &mut y) };
        (x, y)
    }

    /// PDF coordinates on page `index` as a rectangle of fractions of the page as stored.
    fn page_rect(&self, p: FPage, index: u32, r: [f64; 4]) -> [f32; 4] {
        let api = self.api;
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
    fn focused_field(&mut self) -> Option<(u32, u8, [f32; 4])> {
        let api = self.api;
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
        let p = self.page(page)?;
        let rect = if ok { self.page_rect(p, page as u32, [r.left as f64, r.top as f64, r.right as f64, r.bottom as f64]) } else { [0.0; 4] };
        Some((page as u32, kind, rect))
    }

    /// One event for the form; what came of it.
    pub fn form_event(&mut self, ev: FormEvent) -> FormOut {
        self.apply_form_event(ev, crate::clipboard::wide)
    }

    fn apply_form_event(&mut self, ev: FormEvent, copy: impl FnOnce(isize, &[u16]) -> bool) -> FormOut {
        let api = self.api;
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
            d.page(page)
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
            if !(FIELD_COMBO as i32..=FIELD_TEXT as i32).contains(&kind) {
                return None;
            }
            let p = d.page(page)?;
            let n = unsafe { (api.form_focused_text)(form, p, std::ptr::null_mut(), 0) };
            if n < 2 || n > 4 << 20 {
                return Some(String::new());
            }
            let mut buf = vec![0u16; (n as usize).div_ceil(2)];
            unsafe { (api.form_focused_text)(form, p, buf.as_mut_ptr() as *mut c_void, n) };
            while buf.last() == Some(&0) {
                buf.pop();
            }
            Some(String::from_utf16_lossy(&buf))
        };
        let mut report_focus = false;
        self.copy_stale = true;
        let ev_kind = match &ev {
            FormEvent::Text(_) | FormEvent::Paste(_) | FormEvent::Cut { .. } | FormEvent::Undo | FormEvent::Redo => EvKind::Edit,
            // (Backspace, Delete, Enter and Space change text; arrows and Tab only move)
            FormEvent::Key { vk, .. } if matches!(vk, 0x08 | 0x2E | 0x0D | 0x20) => EvKind::Edit,
            FormEvent::Key { vk, .. } if (0x21..=0x28).contains(vk) => EvKind::Nav,
            FormEvent::Mouse { kind: MouseKind::Up, .. } => EvKind::Click,
            _ => EvKind::Other,
        };
        let before = if matches!(ev_kind, EvKind::Edit | EvKind::Click | EvKind::Nav) { text_now(self) } else { None };
        match ev {
            FormEvent::Mouse { page, fx, fy, kind, mods } => {
                let Some(p) = self.page(page as i32) else { return out };
                let (x, y) = self.page_coords(p, page, fx, fy);
                // (as a real mouse: over the field first, the button held while pressed and dragged)
                use crate::forms::MOD_LBUTTON;
                unsafe {
                    match kind {
                        MouseKind::Drag => (api.form_mouse_move)(form, p, mods | MOD_LBUTTON, x, y),
                        MouseKind::Down => {
                            (api.form_mouse_move)(form, p, mods, x, y);
                            (api.form_mouse_down)(form, p, mods | MOD_LBUTTON, x, y)
                        }
                        MouseKind::Up => (api.form_mouse_up)(form, p, mods, x, y),
                    }
                };
                report_focus = true;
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
            FormEvent::Copy | FormEvent::Cut { .. } => {
                if let Some(p) = focused_page(self) {
                    let n = unsafe { (api.form_selected_text)(form, p, std::ptr::null_mut(), 0) };
                    if n > 2 && n < 4 << 20 && n.is_multiple_of(2) {
                        let mut buf = vec![0u16; n as usize / 2];
                        let read = unsafe { (api.form_selected_text)(form, p, buf.as_mut_ptr().cast(), n) };
                        if read != n || buf.pop() != Some(0) || buf.contains(&0) {
                            out.copy_failed = true;
                        } else if let FormEvent::Cut { owner } = ev {
                            // Keep this indivisible on the PDF thread. A later key
                            // or click cannot change which selection is removed.
                            if copy(owner, &buf) {
                                unsafe { (api.form_replace)(form, p, [0u16].as_ptr()) };
                            } else {
                                out.copy_failed = true;
                            }
                        } else {
                            out.copied = Some(String::from_utf16_lossy(&buf));
                        }
                    } else if n > 2 {
                        out.copy_failed = true;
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
            let f = self.focused_field();
            self.focus_page = f.map(|f| f.0 as i32);
            out.focus = Some(f);
        }
        self.form_collect(&mut out);
        let edit = match &ev_kind {
            // a text field: changed only if its text did
            EvKind::Edit => before.is_none() || before != text_now(self),
            // a click that switched a check box or a radio button
            EvKind::Click if matches!(out.focus, Some(Some((_, FIELD_CHECKBOX | FIELD_RADIO, _)))) => true,
            // a combo or list box: changed only when its choice did (opening one isn't a change)
            EvKind::Click | EvKind::Nav => {
                matches!(out.focus, Some(Some((_, FIELD_COMBO | FIELD_LIST, _)))) && before.is_some() && before != text_now(self)
            }
            EvKind::Other => false,
        };
        if edit && !out.dirty.is_empty() {
            out.changed = true;
        }
        out
    }

    /// What the engine asked to redraw, as fractions of pages; whether a value changed.
    fn form_collect(&mut self, out: &mut FormOut) {
        let Some(info) = self.form_info else { return };
        let invalid = unsafe {
            let s = &mut (*info).state;
            out.changed |= std::mem::take(&mut s.changed);
            std::mem::take(&mut s.invalid)
        };
        for (p, r) in invalid {
            // Only the small set of open pages can be invalidated. No reverse
            // lookup table is needed for each keystroke or blink of the caret.
            if let Some((&i, _)) = self.open_pages.iter().find(|(_, handle)| **handle == p) {
                let rect = self.page_rect(p, i as u32, r);
                let pad = 0.004;
                out.dirty.push((i as u32, [rect[0] - pad, rect[1] - pad, rect[2] + pad, rect[3] + pad]));
            }
        }
    }

    /// Runs the form's due timers (the caret's blink); when the next one is due.
    pub fn form_timers(&mut self, out: &mut FormOut) -> Option<Instant> {
        let next = unsafe { FormInfo::run_timers(self.form_info?) };
        self.form_collect(out);
        next
    }

    pub fn next_form_timer(&self) -> Option<Instant> {
        unsafe { FormInfo::next_timer(self.form_info?) }
    }

    #[cfg(test)]
    pub fn save(&mut self, target: &SaveTarget) -> Result<(), SaveError> {
        let written = self.write_copy(target)?;
        self.commit(written)
    }

    /// The document as it is now (the form as filled), written into a temporary file beside its
    /// destination. `commit` puts it there.
    pub fn write_copy(&mut self, target: &SaveTarget) -> Result<WrittenCopy, SaveError> {
        let path = target.path(&self.path);
        let api = self.api;
        if !self.form.is_null() {
            unsafe { (api.form_kill_focus)(self.form) };
            self.focus_page = None;
        }
        crate::forms::check_writable(path)?;
        // (the document still reads its file as it was when opened: if another app has changed or
        // replaced it since, writing it back would undo that)
        let overwriting_source = crate::forms::same_path(path, &self.path);
        let expected = crate::forms::destination_stamp(path)?;
        // Check what the user confirmed before serializing. replace() checks
        // again after PDFium finishes, just before committing the temporary file.
        if let SaveTarget::Chosen { expected: confirmed, .. } = target
            && expected != *confirmed {
            return Err(SaveError::Changed);
        }
        if overwriting_source && (self.stamp.is_none() || expected != self.stamp) {
            return Err(SaveError::Changed);
        }
        let (mut w, tmp) = Writer::create(path)?;
        let ok = unsafe { (api.save_copy)(self.raw, &mut w as *mut Writer as *mut c_void, 1) } != 0 && !w.failed && w.written > 0;
        if !ok {
            drop(w);
            let _ = std::fs::remove_file(&tmp);
            return Err(SaveError::Other("PDFium couldn't write the document".into()));
        }
        Ok(WrittenCopy { writer: w, tmp, path: path.to_path_buf(), expected })
    }

    /// Syncs a written copy to the disk and puts it in its place. PDFium has no part in this:
    /// other windows may use it meanwhile.
    pub fn commit(&mut self, copy: WrittenCopy) -> Result<(), SaveError> {
        let WrittenCopy { writer, tmp, path, expected } = copy;
        if let Err(e) = writer.finish() {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        self.stamp = Some(crate::forms::replace(&tmp, &path, expected)?);
        self.path = path;
        Ok(())
    }

    /// Draws a page into a printer's device context (vector output at the printer's resolution).
    pub fn render_to_dc(&mut self, index: u32, dc: *mut c_void, x: i32, y: i32, w: i32, h: i32, rotate: i32, gray: bool) -> bool {
        let api = self.api;
        if !self.flatten_for_print(index) { return false; }
        let Some(page) = self.page(index as i32) else { return false };
        let flags = FPDF_ANNOT | FPDF_PRINTING | if gray { FPDF_GRAYSCALE } else { 0 };
        unsafe { (api.render_dc)(dc, page, x, y, w, h, rotate, flags) != 0 }
    }
}

impl Drop for Document<'_> {
    fn drop(&mut self) {
        let api = self.api;
        self.print_copy = None;
        for (i, p) in std::mem::take(&mut self.open_pages) {
            self.forget_page(i, p);
            unsafe { (api.close_page)(p) };
        }
        if !self.form.is_null() {
            unsafe { (api.form_exit)(self.form) };
        }
        // (the callbacks' table outlives the engine)
        if let Some(info) = self.form_info.take() {
            drop(unsafe { Box::from_raw(info) });
        }
        // Rust drops input after the final call into PDFium.
        unsafe { (api.close_doc)(self.raw) };
    }
}

/// An outline on its way: a slice of it at a time.
pub struct OutlineJob {
    doc: u64,
    items: Vec<OutlineItem>,
    /// The entries whose height on the page the file gives: which, its page and the height.
    heights: Vec<(usize, u32, f32)>,
    next: usize,
}

/// Where a destination points: its page and how far down it (0..1), if the file says.
fn dest_target(api: &Api, raw: FDoc, sizes: &[(f32, f32)], dest: FDest, geo: &mut DestGeo) -> Option<crate::select::Target> {
    let (page, y) = dest_place(api, raw, sizes, dest)?;
    let y = y.map(|y| geo.y_frac(api, raw, page, y, sizes[page as usize].1.max(1.0)));
    Some(crate::select::Target::Page { page, y })
}

/// Its page and the height there, in PDF coordinates.
fn dest_place(api: &Api, raw: FDoc, sizes: &[(f32, f32)], dest: FDest) -> Option<(u32, Option<f32>)> {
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
    Some((page as u32, (ok && hy != 0).then_some(y)))
}

/// A height in PDF coordinates as a share of a plain page, from the top.
fn plain_frac(y: f32, h: f32) -> f32 {
    1.0 - (y / h).clamp(0.0, 1.0)
}

/// How far down a page (0..1, the page as shown) a height in its PDF coordinates is: through the
/// page's own crop box and turn, so the page is loaded for it (once per page, a few hundred at
/// most; past that the plain proportion).
#[derive(Default)]
struct DestGeo {
    pages: HashMap<u32, Option<(f32, f32)>>,
}

impl DestGeo {
    fn y_frac(&mut self, api: &Api, raw: FDoc, page: u32, y: f32, h: f32) -> f32 {
        let plain = plain_frac(y, h);
        if self.pages.len() >= 300 && !self.pages.contains_key(&page) {
            return plain;
        }
        let m = *self.pages.entry(page).or_insert_with(|| unsafe {
            let p = (api.load_page)(raw, page as i32);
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

/// A document written beside its destination, not yet in its place.
pub struct WrittenCopy {
    writer: Writer,
    tmp: PathBuf,
    path: PathBuf,
    expected: Option<crate::forms::FileStamp>,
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
    pub pages: PageSizes,
    pub title: Option<String>,
    /// 0 no form, 1 a form that can be filled in here, 2 an XFA form (can't); and whether the
    /// file allows filling it.
    pub forms: u8,
    pub can_fill: bool,
    pub can_annotate: bool,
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
    Found { id: u64, page: u32, hits: PageHits },
    /// How many pages search `id` has gone through (of `total`).
    Searched { id: u64, done: usize, total: usize },
    /// Where the hits of search `id` lie on `page` (see Document::hit_rects).
    HitRects { id: u64, page: u32, rects: HitRects },
    /// A page's text layer (characters, their boxes, links).
    Layer { doc: u64, page: u32, layer: Arc<crate::select::Layer> },
    /// Text for the clipboard.
    Copied { doc: u64, text: Vec<u16> },
    CopyFailed { doc: u64 },
    /// A page drawn small (for the side panel), `w` × `h` device pixels, as `look` says.
    Thumb { doc: u64, page: u32, w: i32, h: i32, look: u8, image: Arc<RenderImage> },
    ThumbFailed { doc: u64, page: u32, w: i32, h: i32, look: u8 },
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
    /// A rejected annotation leaves its draft and the saved state intact.
    NoteDone { doc: u64, page: u32, result: Result<(), &'static str> },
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
    /// Moved with the button held (selecting text in a field).
    Drag,
    Down,
    Up,
}

enum FormOp {
    Event(FormEvent),
    Note(notes::Change),
    Save(SaveTarget),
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
    Cut { owner: isize },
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
    copy_failed: bool,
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
    pub query: crate::search::Query,
    pub order: Vec<u32>,
    pub next: usize,
}

pub struct RectsJob {
    pub id: u64,
    pub doc: u64,
    pub page: u32,
    pub hits: PageHits,
}

/// A print job: printed one page per step between the other work of the PDF thread. Dropping it
/// (finished, stopped, or replaced) ends the print and deletes the printer's device context.
pub struct PrintJob {
    pub doc: u64,
    pub dc: isize,
    /// The sides to print; None is an empty one (a copy then starts on a sheet of its own).
    pub pages: Vec<Option<u32>>,
    pub name: String,
    pub next: usize,
    pub printed: usize,
    /// The printer took the document (`print::start`).
    pub started: bool,
    /// The form's fields are as they were when printing began.
    pub frozen: bool,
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
    text: Vec<u16>,
    has_text: bool,
}

impl CopyJob {
    fn new(doc: u64, from: crate::select::Caret, to: crate::select::Caret) -> Self {
        Self { doc, from, to, next: from.page, text: Vec::new(), has_text: false }
    }

    // Encode on the PDF thread, one page at a time. The final UI handoff
    // needs one contiguous copy into CF_UNICODETEXT, even for Select All.
    fn append(&mut self, page: &str) -> Result<(), std::collections::TryReserveError> {
        self.text.try_reserve(page.len().saturating_add(2))?;
        if self.next != self.from.page {
            self.text.extend([13, 10]);
        }
        self.has_text |= !page.trim_start().is_empty();
        self.text.extend(page.encode_utf16());
        self.next += 1;
        Ok(())
    }

    fn finish(self) -> Vec<u16> {
        if self.has_text { self.text } else { Vec::new() }
    }
}

#[derive(Default)]
struct State {
    batch_print: VecDeque<Box<dyn FnOnce(Option<&Api>) + Send>>,
    /// Files to open, in the order asked (one per tab).
    open: VecDeque<(u64, PathBuf, Option<String>)>,
    /// Those whose file is still coming down from the cloud.
    fetching: HashSet<u64>,
    layers: VecDeque<(u64, u32)>,
    copy: Option<CopyJob>,
    wanted: VecDeque<TileReq>,
    print: Option<PrintJob>,
    searches: VecDeque<SearchJob>,
    /// Latest query per document. A slice already running must not resurrect
    /// itself when the user replaces that query or closes its tab.
    search_ids: HashMap<u64, u64>,
    rects: VecDeque<RectsJob>,
    /// Tiles the window dropped: rendered again when asked, even if just rendered.
    forget: Vec<TileKey>,
    /// Small pages wished for by the side panel (doc, page, w, h), most important first.
    thumbs: VecDeque<(u64, u32, i32, i32, u8)>,
    outline: VecDeque<Outline>,
    close: Vec<u64>,
    /// Documents whose print dialog closed: their print copy goes.
    release: Vec<u64>,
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

    /// The print dialog of `doc` closed without printing: the copy it previewed from goes.
    pub fn release_preview(&self, doc: u64) {
        self.with(|s| {
            s.preview = s.preview.take().filter(|p| p.doc != doc);
            if !s.release.contains(&doc) {
                s.release.push(doc);
            }
        });
    }

    /// Closes document `doc` (its tab closed, or another file opened in it).
    pub fn close(&self, doc: u64) {
        self.with(|s| {
            // (an open still waiting is dropped; one under way is closed right after it)
            s.open.retain(|(id, _, _)| *id != doc);
            s.fetching.remove(&doc);
            s.close.push(doc);
            s.wanted.retain(|r| r.key.doc != doc);
            s.layers.retain(|(d, _)| *d != doc);
            s.thumbs.retain(|t| t.0 != doc);
            s.outline.retain(|o| o.doc() != doc);
            // Never discard the keystrokes a pending save is supposed to include.
            if !s.forms.iter().any(|(d, op)| *d == doc && matches!(op, FormOp::Save(_))) {
                s.forms.retain(|(d, _)| *d != doc);
            }
            s.rects.retain(|r| r.doc != doc);
            if s.copy.as_ref().is_some_and(|c| c.doc == doc) {
                s.copy = None;
            }
            s.searches.retain(|j| j.doc != doc);
            s.search_ids.remove(&doc);
            if s.preview.is_some_and(|r| r.doc == doc) { s.preview = None; }
        });
    }

    /// Long scrollbar jumps should not leave old pages queued ahead of the destination.
    pub fn retain_page_work(&self, doc: u64, nearby: std::ops::Range<usize>, current_hit: Option<u32>) {
        self.with(|s| {
            s.layers.retain(|&(d, p)| d != doc || nearby.contains(&(p as usize)));
            s.rects.retain(|r| r.doc != doc || Some(r.page) == current_hit || nearby.contains(&(r.page as usize)));
        });
    }

    /// Asks for a page's text layer.
    pub fn layer(&self, doc: u64, page: u32) {
        self.with(|s| {
            if !s.layers.contains(&(doc, page)) {
                s.layers.push_back((doc, page))
            }
        });
    }

    /// Asks for the text between two carets (for the clipboard).
    pub fn copy(&self, doc: u64, from: crate::select::Caret, to: crate::select::Caret) {
        let (from, to) = if (to.page, to.pos) < (from.page, from.pos) { (to, from) } else { (from, to) };
        self.with(|s| s.copy = Some(CopyJob::new(doc, from, to)));
    }

    /// Replace the wish list and retire evicted tiles under a single lock.
    /// The worker clears its duplicate filter before taking a newly wanted tile.
    pub fn tiles(&self, tiles: Option<Vec<TileReq>>, forgotten: Vec<TileKey>) {
        if tiles.is_none() && forgotten.is_empty() { return; }
        self.with(|s| {
            if let Some(tiles) = tiles { s.wanted = tiles.into(); }
            s.forget.extend(forgotten);
        });
    }

    /// The small pages the side panel wants now (replaces the earlier wishes).
    pub fn thumbs(&self, list: Vec<(u64, u32, i32, i32, u8)>) {
        self.with(|s| s.thumbs = list.into());
    }

    /// Asks for the document's outline.
    pub fn outline(&self, doc: u64) {
        self.with(|s| {
            if !s.outline.iter().any(|o| o.doc() == doc) {
                s.outline.push_back(Outline::Start(doc))
            }
        });
    }

    /// Hands an event to document `doc`'s form engine.
    pub fn form(&self, doc: u64, ev: FormEvent) {
        self.with(|s| s.forms.push_back((doc, FormOp::Event(ev))));
    }

    /// Changes a text note of document `doc`.
    pub fn note(&self, doc: u64, change: notes::Change) {
        self.with(|s| s.forms.push_back((doc, FormOp::Note(change))));
    }

    /// Writes document `doc` (as filled in) to `target`.
    pub fn save(&self, doc: u64, target: SaveTarget) {
        self.with(|s| s.forms.push_back((doc, FormOp::Save(target))));
    }

    /// Draws a page for the print dialog (replaces a preview not drawn yet).
    pub fn preview(&self, req: PreviewReq) {
        self.with(|s| s.preview = Some(req));
    }

    pub fn print(&self, job: PrintJob) {
        self.with(|s| s.print = Some(job));
    }

    /// Replace just this tab's query. The two panes can search concurrently.
    pub fn search(&self, doc: u64, job: Option<SearchJob>) {
        self.with(|s| {
            s.rects.retain(|r| r.doc != doc);
            s.searches.retain(|j| j.doc != doc);
            s.search_ids.remove(&doc);
            if let Some(job) = job {
                debug_assert_eq!(doc, job.doc);
                s.search_ids.insert(doc, job.id);
                s.searches.push_front(job);
            }
        });
    }

    /// Asks where the hits on a page lie.
    pub fn rects(&self, job: RectsJob) {
        self.with(|s| {
            if !s.rects.iter().any(|r| r.id == job.id && r.page == job.page) {
                s.rects.push_back(job)
            }
        });
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.with(|s| s.quit = true);
    }
}

/// An outline asked for, or partly worked out.
enum Outline {
    Start(u64),
    Going(OutlineJob),
}

impl Outline {
    fn doc(&self) -> u64 {
        match self { Self::Start(doc) => *doc, Self::Going(job) => job.doc }
    }
}

enum Task {
    Quit,
    BatchPrint(Box<dyn FnOnce(Option<&Api>) + Send>),
    Close(u64),
    Release(u64),
    Open(u64, PathBuf, Option<String>),
    Thumb(u64, u32, i32, i32, u8),
    Outline(Outline),
    Layer(u64, u32),
    Copy(CopyJob),
    Preview(PreviewReq),
    Form(u64, FormEvent),
    Note(u64, notes::Change),
    Save(u64, SaveTarget),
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
    if out.copy_failed {
        let _ = tx.send(Msg::CopyFailed { doc });
    }
    if let Some(text) = out.copied {
        let _ = tx.send(Msg::FormCopied { text });
    }
}

/// PDFium may be in use by one thread at a time in the whole process, and every window has a PDF
/// thread of its own. They take turns, a task each, in the order they came: a window drawing
/// many tiles must not keep another one waiting (a plain mutex would let it).
#[derive(Default)]
struct Turns {
    /// (the next ticket to hand out, the ticket whose turn it is)
    state: Mutex<(u64, u64)>,
    moved: Condvar,
}

static ENGINE: std::sync::LazyLock<Turns> = std::sync::LazyLock::new(Turns::default);

struct Turn<'a>(&'a Turns);

impl Turns {
    fn take(&self) -> Turn<'_> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let ticket = s.0;
        s.0 += 1;
        while s.1 != ticket {
            s = self.moved.wait(s).unwrap_or_else(|e| e.into_inner());
        }
        Turn(self)
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner()).1 += 1;
        self.0.moved.notify_all();
    }
}

/// Whether a file is still in the cloud (iCloud, OneDrive): it comes down as it is read.
fn in_cloud(path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN};
    let cloud = FILE_ATTRIBUTE_OFFLINE.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0 | FILE_ATTRIBUTE_RECALL_ON_OPEN.0;
    std::fs::metadata(path).is_ok_and(|m| m.file_attributes() & cloud != 0)
}

/// Brings a file down from the cloud on a thread of its own, then opens it: neither this
/// window's other tabs nor the other windows wait for it.
fn fetch_then_open(shared: &Arc<(Mutex<State>, Condvar)>, id: u64, path: PathBuf, password: Option<String>) {
    let shared = shared.clone();
    shared.0.lock().unwrap().fetching.insert(id);
    std::thread::spawn(move || {
        if let Ok(file) = File::open(&path) {
            let _ = std::io::copy(&mut std::io::BufReader::with_capacity(1 << 20, file), &mut std::io::sink());
        }
        // (its tab may have closed meanwhile)
        let mut s = shared.0.lock().unwrap();
        if s.fetching.contains(&id) {
            s.open.push_back((id, path, password));
            drop(s);
            shared.1.notify_one();
        }
    });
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
                if s.quit { break Task::Quit; }
                // edits and saves first, in order (a document closing keeps its last save)
                if let Some((d, op)) = s.forms.pop_front() {
                    break match op {
                        FormOp::Event(ev) => Task::Form(d, ev),
                        FormOp::Note(change) => Task::Note(d, change),
                        FormOp::Save(p) => Task::Save(d, p),
                    };
                }
                if let Some(id) = s.close.pop() {
                    break Task::Close(id);
                }
                if let Some(id) = s.release.pop() {
                    break Task::Release(id);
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
                if let Some(tile) = s.wanted.pop_front() { break Task::Tile(tile); }
                if let Some(job) = s.rects.pop_front() { break Task::Rects(job); }
                if let Some((d, p)) = s.layers.pop_front() { break Task::Layer(d, p); }
                if let Some(o) = s.outline.pop_front() { break Task::Outline(o); }
                if let Some((d, p, w, h, look)) = s.thumbs.pop_front() {
                    break Task::Thumb(d, p, w, h, look);
                }
                if let Some(job) = s.print.take() {
                    break Task::Print(job);
                }
                if let Some(task) = s.batch_print.pop_front() { break Task::BatchPrint(task) }
                if let Some(job) = s.searches.pop_front() {
                    break Task::Search(job);
                }
                s = match next_timer {
                    Some(t) => c.wait_timeout(s, t.saturating_duration_since(Instant::now())).unwrap().0,
                    None => c.wait(s).unwrap(),
                };
            }
        };
        // (what waits for a disk or a network is done before taking the turn)
        let mut source = None;
        let task = match task {
            Task::Open(id, path, password) => {
                let fetched = shared.0.lock().unwrap().fetching.remove(&id);
                if !fetched && in_cloud(&path) {
                    fetch_then_open(&shared, id, path, password);
                    continue;
                }
                source = Some(Source::open(&path));
                Task::Open(id, path, password)
            }
            task => task,
        };
        let turn = ENGINE.take();
        match task {
            // (the documents close within this window's turn, then its hold on PDFium)
            Task::Quit => {
                docs.clear();
                return;
            }
            Task::BatchPrint(task) => task(api.as_ref().ok()),
            Task::Close(id) => {
                docs.remove(&id);
                recent.retain(|(k, _)| k.doc != id);
            }
            Task::Release(id) => {
                if let Some(d) = docs.get_mut(&id) {
                    d.release_preview_copy();
                }
            }
            Task::Open(id, path, password) => {
                let api = match &api {
                    Ok(a) => a,
                    Err(e) => {
                        let _ = tx.send(Msg::OpenFailed { doc: id, path, error: OpenError::Engine(e.clone()) });
                        continue;
                    }
                };
                let source = source.expect("opened before the turn");
                match source.and_then(|source| Document::load(api, &path, source, password.as_deref())) {
                    Ok(d) => {
                        trace::mark("document parsed");
                        let (mut widest, mut tallest) = (1.0_f32, 1.0_f32);
                        let (mut wide_sum, mut tall) = (0.0, 0.0);
                        for &(w, h) in d.pages.iter() {
                            widest = widest.max(w);
                            tallest = tallest.max(h);
                            wide_sum += w;
                            tall += h;
                        }
                        let info = DocInfo {
                            path,
                            pages: d.pages.clone(),
                            widest, tall, tallest, wide_sum,
                            title: d.title(),
                            can_print: d.can_print,
                            can_copy: d.can_copy,
                            forms: d.forms,
                            // (bit 6: annotations and forms; bit 9: filling in alone)
                            can_fill: d.can_fill,
                            can_annotate: d.can_annotate && d.forms != 2,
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
                let Some(d) = docs.get_mut(&req.key.doc) else { continue };
                let now = Instant::now();
                while recent.front().is_some_and(|(_, t)| now - *t > Duration::from_secs(2)) {
                    recent.pop_front();
                }
                if recent.iter().any(|(k, _)| *k == req.key) {
                    continue;
                }
                if let Some(bytes) = d.render_tile(&req) {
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
                let Some(d) = docs.get_mut(&d_id) else { continue };
                let key = TileKey { doc: d_id, page, page_w: w as u32, page_h: h as u32, tx: 0, ty: 0, look };
                let valid = (page as usize) < d.pages.len() && (1..=2048).contains(&w) && (1..=2048).contains(&h);
                let image = valid.then(|| d.render_tile(&TileReq { key, x: 0, y: 0, w, h })).flatten()
                    .and_then(|buf| image::RgbaImage::from_raw(w as u32, h as u32, buf));
                let msg = if let Some(img) = image {
                    let image = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(img)]));
                    Msg::Thumb { doc: d_id, page, w, h, look, image }
                } else {
                    Msg::ThumbFailed { doc: d_id, page, w, h, look }
                };
                let _ = tx.send(msg);
            }
            Task::Form(d_id, ev) => {
                let Some(d) = docs.get_mut(&d_id) else { continue };
                let out = d.form_event(ev);
                send_form(&tx, d_id, out, &mut recent);
                let _ = tx.send(Msg::FormDone { doc: d_id });
            }
            Task::Timers => {
                for (&d_id, d) in docs.iter_mut() {
                    let mut out = FormOut::default();
                    d.form_timers(&mut out);
                    send_form(&tx, d_id, out, &mut recent);
                }
            }
            Task::Note(doc, change) => {
                let page = change.page;
                let result = docs.get_mut(&doc).ok_or("This document has closed.").and_then(|d| d.change_note(&change));
                if result.is_ok() {
                    let out = FormOut { dirty: vec![(page, [0., 0., 1., 1.])], changed: true, ..Default::default() };
                    send_form(&tx, doc, out, &mut recent);
                }
                let _ = tx.send(Msg::NoteDone { doc, page, result });
            }
            Task::Save(d_id, target) => {
                let Some(d) = docs.get_mut(&d_id) else { continue };
                let path = target.path(&d.path).to_owned();
                let written = d.write_copy(&target);
                // (committing the field being typed in may have redrawn it)
                let mut out = FormOut::default();
                d.form_collect(&mut out);
                out.focus = Some(None);
                send_form(&tx, d_id, out, &mut recent);
                drop(turn);
                let result = written.and_then(|copy| d.commit(copy));
                let _ = tx.send(Msg::Saved { doc: d_id, path, result });
            }
            Task::Preview(req) => {
                let Some(d) = docs.get_mut(&req.doc) else { continue };
                if req.page as usize >= d.pages.len() || req.w <= 0 || req.h <= 0 || req.w > 4096 || req.h > 4096 {
                    let _ = tx.send(Msg::PreviewFailed { req });
                    continue;
                }
                if let Some(bytes) = d.printable().and_then(|doc| doc.render_page(req.page, req.w, req.h, req.rotate, req.gray)) {
                    let img = image::RgbaImage::from_raw(req.w as u32, req.h as u32, bytes).expect("preview size");
                    let image = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(img)]));
                    let _ = tx.send(Msg::Preview { req, image });
                } else {
                    let _ = tx.send(Msg::PreviewFailed { req });
                }
            }
            Task::Outline(outline) => {
                let Some(d) = docs.get_mut(&outline.doc()) else { continue };
                let mut job = match outline { Outline::Start(doc) => d.outline(doc), Outline::Going(job) => job };
                if d.outline_step(&mut job) {
                    let _ = tx.send(Msg::Outline { doc: job.doc, items: Arc::new(job.items) });
                } else {
                    shared.0.lock().unwrap().outline.push_back(Outline::Going(job));
                }
            }
            Task::Layer(d_id, page) => {
                let Some(d) = docs.get_mut(&d_id) else { continue };
                if page as usize >= d.pages.len() {
                    continue;
                }
                let layer = Arc::new(d.layer(page));
                let _ = tx.send(Msg::Layer { doc: d_id, page, layer });
            }
            Task::Copy(mut job) => {
                let Some(d) = docs.get_mut(&job.doc) else { continue };
                if !d.can_copy {
                    continue;
                }
                // pages for ~10 ms, then back in the queue behind the tiles
                let last = job.to.page.min((d.pages.len() as u32).saturating_sub(1));
                let started = Instant::now();
                let mut failed = false;
                while job.next <= last && started.elapsed() < Duration::from_millis(10) {
                    if job.append(&d.copy_part(job.next, job.from, job.to)).is_err() {
                        failed = true;
                        break;
                    }
                }
                if failed {
                    let _ = tx.send(Msg::CopyFailed { doc: job.doc });
                } else if job.next > last {
                    let _ = tx.send(Msg::Copied { doc: job.doc, text: job.finish() });
                } else {
                    let (m, _) = &*shared;
                    let mut s = m.lock().unwrap();
                    if s.copy.is_none() {
                        s.copy = Some(job);
                    }
                }
            }
            Task::Rects(job) => {
                let Some(d) = docs.get_mut(&job.doc) else { continue };
                if job.page as usize >= d.pages.len() {
                    continue;
                }
                let rects = d.hit_rects(job.page, &job.hits);
                let _ = tx.send(Msg::HitRects { id: job.id, page: job.page, rects });
            }
            Task::Search(mut job) => {
                let Some(d) = docs.get_mut(&job.doc) else { continue };
                // a slice of pages at a time (~10 ms), so tiles and new wishes never wait long
                let started = Instant::now();
                while job.next < job.order.len() && started.elapsed() < Duration::from_millis(10) {
                    let page = job.order[job.next];
                    job.next += 1;
                    if page as usize >= d.pages.len() {
                        continue;
                    }
                    let hits = crate::search::find_all(d.text(page), &job.query);
                    if !hits.is_empty() {
                        let _ = tx.send(Msg::Found { id: job.id, page, hits: Arc::new(hits) });
                    }
                }
                let _ = tx.send(Msg::Searched { id: job.id, done: job.next, total: job.order.len() });
                if job.next < job.order.len() {
                    let (m, _) = &*shared;
                    let mut s = m.lock().unwrap();
                    if s.search_ids.get(&job.doc) == Some(&job.id) {
                        s.searches.push_back(job);
                    }
                }
            }
            Task::Print(mut job) => {
                let result = match docs.get_mut(&job.doc) {
                    Some(d) if !d.can_print => Some(Err("This PDF doesn't allow printing.".into())),
                    Some(d) => crate::print::step(d, &mut job),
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

    /// Every window has a PDF thread; PDFium must see them one at a time, and stay set up while
    /// any of them is left.
    #[test]
    fn windows_share_pdfium_without_disturbing_each_other() {
        let _one = PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let file = root.join("target/testpdf/text.pdf");
        fixtures(&file);
        let window = |pages: std::ops::Range<u32>| {
            let w = Worker::start(root.join("vendor/pdfium"), false);
            w.open(1, file.clone(), None);
            w.with(|s| s.thumbs.extend(pages.map(|p| (1, p, 140, 198, 0))));
            w
        };
        let next = |w: &Worker| loop {
            match w.rx.recv_timeout(Duration::from_secs(20)).expect("no answer") {
                Msg::Thumb { page, image, .. } => return (page, image.as_bytes(0).unwrap().to_vec()),
                Msg::ThumbFailed { page, .. } => panic!("page {page} failed"),
                _ => {}
            }
        };
        let alone = window(0..30);
        let expected: HashMap<_, _> = (0..30).map(|_| next(&alone)).collect();
        drop(alone);
        let mut windows: Vec<_> = (0..5).map(|_| window(0..30)).collect();
        for i in 0..30 {
            // Windows close in the middle of it, their threads still at work.
            if i % 10 == 5 { windows.pop(); }
            for w in &windows {
                let (page, bytes) = next(w);
                assert!(expected[&page] == bytes, "page {page} differs");
            }
        }
    }

    /// A one-page PDF (200 × 100 pt) with a black square at (20, 20)–(70, 70) in PDF coordinates.
    pub(crate) fn tiny_pdf() -> Vec<u8> {
        tiny_pdf_with_boxes("/MediaBox [0 0 200 100]")
    }

    pub(crate) fn tiny_pdf_with_boxes(boxes: &str) -> Vec<u8> {
        let content = "0 0 0 rg 20 20 50 50 re f";
        let objs = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            format!("<< /Type /Page /Parent 2 0 R {boxes} /Contents 4 0 R >>"),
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

    /// A one-page PDF (200 × 100 pt) with "Hello Skyleaf, hello" set in Helvetica 12 at (20, 50).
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
        use crate::select::Caret;
        assert_eq!(doc.text_between(Caret { page: 0, pos: 0 }, Caret { page: 0, pos: 5 }), "Hello");
        let hits = crate::search::find_all(doc.text(0), &crate::search::fold_query("HELLO"));
        assert_eq!(hits.len(), 2);
        let rects = doc.hit_rects(0, &hits);
        let r = rects.get(0).unwrap()[0];
        // the first "Hello" starts 20 pt from the left of a 200 pt page, its baseline 50 pt up
        assert!((r[0] - 0.10).abs() < 0.02, "{r:?}");
        assert!(r[1] > 0.30 && r[3] < 0.55 && r[3] > r[1], "{r:?}");
        assert!(rects.get(1).unwrap()[0][0] > r[2], "the second hello is further right");
        doc.texts.clear();
        doc.text_bytes = TEXT_BUDGET;
        assert_eq!(crate::search::find_all(doc.text(0), &crate::search::fold_query("HELLO")), hits);
        assert!(doc.texts.is_empty(), "can still search beyond the cache budget");
        drop(doc);
        let _ = std::fs::remove_file(&path);
    }

    fn dll_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium")
    }

    #[test]
    fn scroll_jump_culls_only_the_old_pages_of_the_affected_pane() {
        let worker = Worker { shared: Arc::new((Mutex::new(State::default()), Condvar::new())), rx: flume::unbounded().1 };
        for doc in [1, 2] {
            for page in 0..100 {
                worker.layer(doc, page);
                worker.rects(RectsJob { id: doc, doc, page, hits: Arc::new(vec![(1, 1)]) });
            }
        }
        worker.retain_page_work(1, 55..75, Some(1));
        worker.with(|s| {
            assert_eq!(s.layers.len(), 120);
            assert_eq!(s.rects.len(), 121);
            assert!(s.rects.iter().any(|r| r.doc == 1 && r.page == 1));
            assert_eq!(s.layers.iter().filter(|(d, _)| *d == 2).count(), 100);
            assert_eq!(s.rects.iter().filter(|r| r.doc == 2).count(), 100);
        });
    }

    #[test]
    fn split_search_and_pending_form_saves_are_independent() {
        let worker = Worker { shared: Arc::new((Mutex::new(State::default()), Condvar::new())), rx: flume::unbounded().1 };
        for (doc, id) in [(10, 1), (20, 2)] {
            worker.search(doc, Some(SearchJob { id, doc, query: crate::search::fold_query("a"), order: vec![1, 0], next: 0 }));
            worker.rects(RectsJob { id, doc, page: 1, hits: Arc::new(vec![(1, 1)]) });
        }
        worker.search(10, None);
        worker.with(|s| {
            assert_eq!(s.searches.len(), 1);
            assert_eq!(s.searches[0].doc, 20);
            assert_eq!(s.rects.len(), 1);
            assert_eq!(s.rects[0].id, 2);
            assert_eq!(s.search_ids.get(&10), None);
        });
        worker.form(20, FormEvent::Text("last letter".into()));
        worker.save(20, SaveTarget::Current);
        worker.close(20);
        worker.with(|s| {
            assert!(s.searches.is_empty() && s.rects.is_empty() && s.search_ids.is_empty());
            assert!(matches!(&s.forms[0].1, FormOp::Event(FormEvent::Text(_))));
            assert!(matches!(&s.forms[1].1, FormOp::Save(_)));
        });
    }

    #[test]
    fn copy_streams_utf16_preserving_blank_pages_and_skips_empty_selections() {
        use crate::select::Caret;
        let new = || CopyJob::new(12, Caret { page: 5, pos: 0 }, Caret { page: 8, pos: 5 });
        let mut job = new();
        for s in ["", "Ž 😀", "", "last"] { job.append(s).unwrap(); }
        assert_eq!(job.next, 9);
        assert_eq!(String::from_utf16(&job.finish()).unwrap(), "\r\nŽ 😀\r\n\r\nlast");
        let mut blank = new();
        for s in ["", "  ", "\r\n", "\t"] { blank.append(s).unwrap(); }
        assert!(blank.finish().is_empty());
    }

    #[test]
    fn bitmap_bounds_are_checked_before_rendering() {
        assert!(white_bitmap(-1, -1).is_none());
        assert!(white_bitmap(0, 100).is_none());
        assert!(white_bitmap(65536, 65536).is_none());
        assert_eq!(white_bitmap(2, 1).unwrap(), [255; 8]);
    }

    #[test]
    fn save_as_checks_what_was_confirmed_before_waiting_for_the_pdf_thread() {
        let _one = PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&dll_dir()).unwrap();
        let dir = std::env::temp_dir().join(format!("skyleaf-confirm-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let src = dir.join("source.pdf");
        let dest = dir.join("out.pdf");
        std::fs::write(&src, tiny_pdf()).unwrap();
        let mut doc = Document::open(&api, &src, None).unwrap();
        let chosen = || SaveTarget::Chosen { path: dest.clone(), expected: crate::forms::stamp(&dest) };
        let new_file = chosen();
        std::fs::write(&dest, b"created while queued").unwrap();
        assert_eq!(doc.save(&new_file), Err(SaveError::Changed));
        let existing = chosen();
        std::fs::write(&dest, b"another app just saved its work").unwrap();
        assert_eq!(doc.save(&existing), Err(SaveError::Changed));
        assert_eq!(doc.path, src);
        assert_eq!(std::fs::read(&dest).unwrap(), b"another app just saved its work");

        // A new confirmation authorizes precisely that version.
        doc.save(&chosen()).unwrap();
        assert_eq!(doc.path, dest);
        assert!(std::fs::read(&dest).unwrap().starts_with(b"%PDF"));
        drop(doc);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn early_return_releases_file_and_page_handles() {
        use std::os::windows::fs::OpenOptionsExt;
        let _one = PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&dll_dir()).unwrap();
        let path = std::env::temp_dir().join(format!("skyleaf-release-{}.pdf", std::process::id()));
        let exclusive = || File::options().read(true).share_mode(0).open(&path);
        std::fs::write(&path, tiny_pdf()).unwrap();
        let inspect = || -> Result<(), OpenError> {
            let mut doc = Document::open(&api, &path, None)?;
            assert!(doc.page(0).is_some());
            assert!(exclusive().is_err());
            Err(OpenError::Security)
        };
        assert_eq!(inspect(), Err(OpenError::Security));
        drop(exclusive().expect("file released on early return"));
        std::fs::write(&path, b"not a PDF").unwrap();
        assert_eq!(inspect(), Err(OpenError::NotPdf));
        drop(exclusive().expect("file released on failed load"));
        std::fs::remove_file(path).unwrap();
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
        assert_eq!(doc.pages.as_slice(), &[(200.0, 100.0)]);
        assert!(doc.layer(1).fields.is_empty());
        assert_eq!(Arc::strong_count(&doc.pages), 1);
        // the page at 2 px per point is 400 × 200; take the tile 0..200 × 0..200 (the left half)
        let key = TileKey { doc: 1, page: 0, page_w: 400, page_h: 200, tx: 0, ty: 0, look: 0 };
        let px = doc.render_tile(&TileReq { key, x: 0, y: 0, w: 200, h: 200 }).expect("render");
        let at = |x: usize, y: usize| &px[(y * 200 + x) * 4..(y * 200 + x) * 4 + 4];
        // the square spans x 40..140 and (from the top) y 60..160 at this size
        assert_eq!(at(90, 110), &[0, 0, 0, 255]);
        assert_eq!(at(10, 10), &[255, 255, 255, 255]);
        assert_eq!(at(150, 110), &[255, 255, 255, 255]);
        // an offset tile sees the same page moved: x 100..300 holds the square's right part
        let px2 = doc.render_tile(&TileReq { key, x: 100, y: 0, w: 200, h: 200 }).unwrap();
        assert_eq!(&px2[(110 * 200 + 20) * 4..(110 * 200 + 20) * 4 + 4], &[0, 0, 0, 255]);
        assert_eq!(&px2[(110 * 200 + 60) * 4..(110 * 200 + 60) * 4 + 4], &[255, 255, 255, 255]);
        drop(doc);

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
        let chars: usize = (0..n).map(|p| doc.text(p).len()).sum();
        let index = t.elapsed();
        let q = crate::search::fold_query("skyleaf page");
        let t = Instant::now();
        let hits: usize = (0..n).map(|p| crate::search::find_all(doc.text(p), &q).len()).sum();
        let search = t.elapsed();
        println!("{n} pages, {chars} chars: text read in {index:?}; a search over all of it in {search:?} ({hits} hits), {} bytes indexed", doc.text_bytes);
        drop(doc);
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
        let layer = doc.layer(0);
        let text: String = layer.chars.iter().collect();
        assert!(text.contains("Unlocked: Skyleaf"), "{text:?}");
        // every visible character has a box on the page
        assert!(layer.boxes.iter().zip(&layer.chars).filter(|(_, c)| !c.is_whitespace()).all(|(b, _)| b[2] > b[0] && b[0] >= 0.0 && b[2] <= 1.0));
        drop(doc);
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
        let layer = doc.layer(0);
        println!("{:#?}", layer.links);
        let to_page = layer.links.iter().find(|l| matches!(l.target, Target::Page { .. })).expect("page link");
        assert!(matches!(to_page.target, Target::Page { page: 2, .. }), "{:?}", to_page.target);
        // the link box is around "Chapter three ... page 3": x 70..300 pt, y 108..128 pt from the top
        let r = to_page.rects[0];
        assert!((r[0] - 70.0 / 595.0).abs() < 0.01 && (r[1] - 108.0 / 842.0).abs() < 0.01, "{r:?}");
        let web = layer.links.iter().find(|l| matches!(&l.target, Target::Uri(u) if u.contains("example.com"))).expect("web link");
        assert!(web.rects[0][1] > r[3], "the web address is below the contents line");
        drop(doc);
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
        let mut o = doc.outline(1);
        while !doc.outline_step(&mut o) {}
        let o = o.items;
        let titles: Vec<(&str, u8)> = o.iter().map(|i| (i.title.as_str(), i.depth)).collect();
        assert_eq!(titles, vec![("Contents", 0), ("Chapter three", 0), ("Section 3.1", 1)]);
        assert!(matches!(o[1].target, Some(Target::Page { page: 2, y: Some(y) }) if y.abs() < 0.001), "{:?}", o[1].target);
        assert!(matches!(o[2].target, Some(Target::Page { page: 2, y: Some(y) }) if (y - 0.5).abs() < 0.01));
        // a thumbnail is a whole page drawn small
        let key = TileKey { doc: 1, page: 0, page_w: 60, page_h: 85, tx: 0, ty: 0, look: 0 };
        let px = doc.render_tile(&TileReq { key, x: 0, y: 0, w: 60, h: 85 }).unwrap();
        assert_eq!(px.len(), 60 * 85 * 4);
        let _ = &mut doc;
        drop(doc);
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
        let layer = doc.layer(0);
        let kinds: Vec<u8> = layer.fields.iter().map(|f| f.kind).collect();
        assert_eq!(kinds, vec![FIELD_TEXT, FIELD_TEXT, FIELD_CHECKBOX, FIELD_COMBO, FIELD_TEXT]);
        let name = layer.fields[0].rect;
        assert!((name[0] - 140.0 / 595.0).abs() < 0.01 && (name[1] - 118.0 / 842.0).abs() < 0.01, "{name:?}");

        // a click in Name gives it the keyboard
        let (cx, cy) = ((name[0] + name[2]) / 2.0, (name[1] + name[3]) / 2.0);
        for kind in [MouseKind::Down, MouseKind::Up] {
            let out = doc.form_event(FormEvent::Mouse { page: 0, fx: cx, fy: cy, kind, mods: 0 });
            if kind == MouseKind::Up {
                let focus = out.focus.expect("focus asked").expect("a field has focus");
                assert_eq!((focus.0, focus.1), (0, FIELD_TEXT));
            }
        }
        let out = doc.form_event(FormEvent::Text("Field Š".into()));
        assert!(out.changed, "typing changes the document");
        assert!(!out.dirty.is_empty(), "and redraws the field");
        // Backspace in an empty field changes nothing (Note is empty)
        let note = layer.fields[1].rect;
        let (nx, ny) = ((note[0] + note[2]) / 2.0, (note[1] + note[3]) / 2.0);
        doc.form_event(FormEvent::Mouse { page: 0, fx: nx, fy: ny, kind: MouseKind::Down, mods: 0 });
        doc.form_event(FormEvent::Mouse { page: 0, fx: nx, fy: ny, kind: MouseKind::Up, mods: 0 });
        let out = doc.form_event(FormEvent::Key { vk: 0x08, ch: Some(8), mods: 0 });
        assert!(!out.changed, "Backspace in an empty field is no change");
        // an emoji goes in whole
        let out = doc.form_event(FormEvent::Text("a😀b".into()));
        assert!(out.changed);
        doc.form_event(FormEvent::SelectAll);
        assert_eq!(doc.form_event(FormEvent::Copy).copied.as_deref(), Some("a😀b"));
        // No owner window. Refusal must leave both the text and its selection intact.
        let failed = doc.form_event(FormEvent::Cut { owner: 0 });
        assert!(failed.copy_failed && !failed.changed);
        assert_eq!(doc.form_event(FormEvent::Copy).copied.as_deref(), Some("a😀b"));
        let mut received = String::new();
        let cut = doc.apply_form_event(FormEvent::Cut { owner: 42 }, |owner, units| {
            assert_eq!(owner, 42);
            received = String::from_utf16(units).unwrap();
            true
        });
        assert_eq!(received, "a😀b");
        assert!(cut.changed && !cut.copy_failed && cut.copied.is_none());
        doc.form_event(FormEvent::SelectAll);
        assert!(doc.form_event(FormEvent::Copy).copied.is_none());
        doc.form_event(FormEvent::Text(received));
        // back to Name
        doc.form_event(FormEvent::Mouse { page: 0, fx: cx, fy: cy, kind: MouseKind::Down, mods: 0 });
        doc.form_event(FormEvent::Mouse { page: 0, fx: cx, fy: cy, kind: MouseKind::Up, mods: 0 });
        doc.form_event(FormEvent::Key { vk: 0x23, ch: None, mods: 0 });
        // Backspace, then select all and copy
        doc.form_event(FormEvent::Key { vk: 0x08, ch: Some(8), mods: 0 });
        doc.form_event(FormEvent::SelectAll);
        let copied = doc.form_event(FormEvent::Copy).copied;
        assert_eq!(copied.as_deref(), Some("Field "));
        // the check box
        let agree = layer.fields[2].rect;
        let (ax, ay) = ((agree[0] + agree[2]) / 2.0, (agree[1] + agree[3]) / 2.0);
        doc.form_event(FormEvent::Mouse { page: 0, fx: ax, fy: ay, kind: MouseKind::Down, mods: 0 });
        let up = doc.form_event(FormEvent::Mouse { page: 0, fx: ax, fy: ay, kind: MouseKind::Up, mods: 0 });
        assert!(up.changed, "checking it changes the document");
        // drawn with its fields
        let key = TileKey { doc: 1, page: 0, page_w: 595, page_h: 842, tx: 0, ty: 0, look: 0 };
        assert!(doc.render_tile(&TileReq { key, x: 0, y: 0, w: 595, h: 842 }).is_some());

        // printed (and previewed) from a copy with the fields flattened in: what was typed shows,
        // a field marked not to print doesn't
        let dark_in = |px: &[u8], r: [f32; 4]| {
            let (x0, y0, x1, y1) = ((r[0] * 595.0) as usize, (r[1] * 842.0) as usize, (r[2] * 595.0) as usize, (r[3] * 842.0) as usize);
            (y0 + 3..y1 - 3).flat_map(|y| (x0 + 3..x1 - 3).map(move |x| (x, y))).filter(|&(x, y)| px[(y * 595 + x) * 4] < 100).count()
        };
        let screen = layer.fields[4].rect;
        let original_sizes = doc.pages.clone();
        assert!(Arc::ptr_eq(&doc.printable().unwrap().pages, &original_sizes));
        let px = doc.printable().unwrap().render_page(0, 595, 842, 0, false).unwrap();
        assert!(dark_in(&px, name) > 20, "the typed name prints ({} dark pixels)", dark_in(&px, name));
        assert_eq!(dark_in(&px, screen), 0, "a field marked not to print stays off paper");
        doc.drop_print_copy();

        // saved, the values are in the file
        let out_path = std::env::temp_dir().join(format!("skyleaf-form-{}.pdf", std::process::id()));
        doc.save(&SaveTarget::Chosen { path: out_path.clone(), expected: None }).unwrap();
        assert_eq!(doc.stamp, crate::forms::stamp(&out_path));
        doc.save(&SaveTarget::Current).unwrap();
        assert_eq!(doc.stamp, crate::forms::stamp(&out_path));
        drop(doc);
        let saved = std::fs::read(&out_path).unwrap();
        assert!(saved.len() > std::fs::metadata(&path).unwrap().len() as usize);
        let mut again = Document::open(&api, &out_path, None).unwrap();
        assert_eq!(again.forms, 1);
        let _ = again.layer(0);
        drop(again);
        let text = String::from_utf8_lossy(&saved);
        assert!(text.contains("Field") || text.contains("00460069"), "the typed name is saved");
        assert!(text.contains("/V /Yes") || text.contains("/V/Yes"), "the check box is saved checked");
        let _ = std::fs::remove_file(&out_path);

        // saving over a file another app changed since it was opened is refused
        let path2 = std::env::temp_dir().join(format!("skyleaf-form2-{}.pdf", std::process::id()));
        std::fs::copy(&path, &path2).unwrap();
        let mut doc = Document::open(&api, &path2, None).unwrap();
        doc.form_event(FormEvent::Text("x".into()));
        std::thread::sleep(std::time::Duration::from_millis(20));
        let mut other = std::fs::read(&path2).unwrap();
        other.extend_from_slice(b"
% changed elsewhere
");
        std::fs::write(&path2, &other).unwrap();
        assert_eq!(doc.save(&SaveTarget::Current), Err(SaveError::Changed));
        assert_eq!(std::fs::read(&path2).unwrap(), other, "the other app's file is untouched");
        drop(doc);
        let _ = std::fs::remove_file(&path2);
    }
}
