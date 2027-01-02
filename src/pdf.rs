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
use zeroize::Zeroizing;

mod api;
mod blocks;
mod lettering;
pub mod notes;
mod outline;
mod source;
#[cfg(test)]
pub(crate) mod tests;
mod worker;
pub use api::Api;
pub use outline::{OutlineItem, OutlineJob};
use outline::{DestGeo, dest_target};
pub use source::Source;
use source::{FileAccess, Input, Reader, get_block};
pub use worker::{RectsJob, SearchJob, Turn, Worker};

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
    Worker,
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
            OpenError::Engine(_) | OpenError::Worker => "Skyleaf can't read PDFs right now",
            _ => "This file can't be opened",
        }
    }

    pub fn detail(&self) -> String {
        match self {
            OpenError::Engine(e) => format!("Its PDF engine is missing or damaged: {e}. Reinstalling Skyleaf should fix this."),
            OpenError::Worker => "The PDF worker couldn't start. Close a few windows and reopen Skyleaf.".into(),
            OpenError::File(e) => format!("Windows couldn't read it: {e}"),
            OpenError::NotPdf => "It isn't a PDF, or the PDF is damaged.".into(),
            OpenError::Password => "It needs its password. Open it again to enter it.".into(),
            OpenError::Security => "It uses a kind of protection Skyleaf doesn't support.".into(),
            OpenError::TooLarge => "It is larger than 4 GB.".into(),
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
    password: Option<Zeroizing<Vec<u8>>>,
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

const OPEN_PAGES: usize = 12;
/// Characters read from one page at most (a page with more is cut there).
const MAX_CHARS: i32 = 200_000;
/// Beyond this much indexed text, search one page at a time without evicting
/// the entire index on the next forward scan.
const TEXT_BUDGET: usize = 32 << 20;
/// Longest web address or title taken from a file (bytes).
const MAX_TEXT_BYTES: u64 = 16 * 1024;
/// Per page, across both clickable annotations and URLs inferred from the text.
const MAX_LINKS: usize = 4096;
const MAX_LINK_BYTES: usize = 512 * 1024;
const MAX_WEB_RECTS: i32 = 8192;
const MAX_RECTS_PER_URL: i32 = 128;

/// Both the BGRA stride and total byte count must fit before handing them to native code.
fn bitmap_len(w: i32, h: i32) -> Option<usize> {
    if w <= 0 || h <= 0 { return None; }
    Some(w.checked_mul(4)?.checked_mul(h)? as usize)
}

fn white_bitmap(w: i32, h: i32) -> Option<Vec<u8>> {
    let bytes = bitmap_len(w, h)?;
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
        // PDFium takes a C string. Reject embedded NUL rather than retrying with no password.
        if password.is_some_and(|s| s.as_bytes().contains(&0)) {
            return Err(OpenError::Password);
        }
        let pw = password.map(|s| {
            let mut bytes = Zeroizing::new(Vec::with_capacity(s.len() + 1));
            bytes.extend_from_slice(s.as_bytes());
            bytes.push(0);
            bytes
        });
        let Source { file, len, stamp } = source;
        let reader = Box::into_raw(Box::new(Reader { file, len, blocks: RefCell::default() }));
        let access = Box::into_raw(Box::new(FileAccess { len, get_block, param: reader as *mut c_void }));
        let input = Input::File { reader, access };
        let raw = unsafe { (api.load_custom)(access, pw.as_ref().map_or(std::ptr::null(), |p| p.as_ptr().cast())) };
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
                    // Only fillable documents reopen a separate print snapshot.
                    doc.password = pw;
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
                let pw = self.password.as_ref().map_or(std::ptr::null(), |p| p.as_ptr().cast());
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
        if let Some(info) = self.form_info
            && unsafe { (*info).state.pages.get(&index) == Some(&p) }
        {
            unsafe {
                (api.form_before_close)(p, self.form);
                (*info).state.pages.remove(&index);
                // A later page may be allocated at this same address.
                (*info).state.invalid.retain(|(handle, _)| *handle != p);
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
            // Search matches never overlap. At most one box per character is needed.
            let mut rects_left = MAX_CHARS;
            for &(start, len) in hits {
                let n = (api.text_count_rects)(tp, start as i32, len as i32).clamp(0, rects_left);
                rects_left -= n;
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
            let mut bytes_left = MAX_LINK_BYTES;
            for _ in 0..MAX_LINKS {
                let before = pos;
                if (api.link_enumerate)(p, &mut pos, &mut link) == 0 || link.is_null() || pos <= before {
                    break;
                }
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
                                if n <= 1 || n as u64 > MAX_TEXT_BYTES || n as usize > bytes_left {
                                    continue;
                                }
                                let mut buf = vec![0u8; n as usize];
                                if (api.action_uri)(raw, action, buf.as_mut_ptr() as *mut c_void, n) != n {
                                    continue;
                                }
                                while buf.last() == Some(&0) {
                                    buf.pop();
                                }
                                let uri = String::from_utf8_lossy(&buf).trim().to_string();
                                if uri.is_empty() || uri.contains('\0') || uri.len() > bytes_left {
                                    continue;
                                }
                                bytes_left -= uri.len();
                                Some(Target::Uri(uri))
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
            let chars = (api.text_count)(tp);
            let n = chars.clamp(0, MAX_CHARS);
            layer.boxes.reserve(n as usize);
            layer.chars = crate::select::decode_units(n as usize, |i| (api.text_unicode)(tp, i as i32)).collect();
            for i in 0..n {
                let mut r = RectF::default();
                let ok = (api.text_loose_box)(tp, i, &mut r) != 0 && r.right > r.left && r.top != r.bottom;
                layer.boxes.push(if ok { rect(r.left as f64, r.top as f64, r.right as f64, r.bottom as f64) } else { [0.0; 4] });
            }
            // web addresses written in the text
            let remaining = (MAX_LINKS - layer.links.len()) as i32;
            let web = if remaining > 0 && bytes_left > 0 && (1..=MAX_CHARS).contains(&chars) {
                (api.web_load)(tp)
            } else {
                std::ptr::null_mut()
            };
            if !web.is_null() {
                let mut rects_left = MAX_WEB_RECTS;
                for k in 0..(api.web_count)(web).clamp(0, remaining) {
                    if rects_left == 0 || bytes_left == 0 { break; }
                    let len = (api.web_url)(web, k, std::ptr::null_mut(), 0);
                    if len <= 1 || len as u64 > MAX_TEXT_BYTES / 2 || (len - 1) as usize > bytes_left {
                        continue;
                    }
                    let mut buf = vec![0u16; len as usize];
                    if (api.web_url)(web, k, buf.as_mut_ptr(), len) != len { continue; }
                    while buf.last() == Some(&0) {
                        buf.pop();
                    }
                    let url = String::from_utf16_lossy(&buf);
                    if url.is_empty() || url.contains('\0') || url.len() > bytes_left { continue; }
                    let count = (api.web_count_rects)(web, k).clamp(0, MAX_RECTS_PER_URL.min(rects_left));
                    rects_left -= count;
                    let rects: Vec<[f32; 4]> = (0..count)
                        .filter_map(|j| {
                            let (mut l, mut t, mut r, mut b) = (0.0, 0.0, 0.0, 0.0);
                            ((api.web_rect)(web, k, j, &mut l, &mut t, &mut r, &mut b) != 0).then(|| rect(l, t, r, b))
                        })
                        .collect();
                    if !rects.is_empty() {
                        bytes_left -= url.len();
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

    /// The text between two carets, as it goes to the clipboard (pages joined by line breaks).
    #[cfg(test)]
    pub fn text_between(&mut self, from: crate::select::Caret, to: crate::select::Caret) -> String {
        let last = (self.pages.len() as u32).saturating_sub(1);
        let mut job = worker::CopyJob::new(0, from, to);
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
            if !(2..=4 << 20).contains(&n) {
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
            FormEvent::Key { vk: 0x08 | 0x2E | 0x0D | 0x20, .. } => EvKind::Edit,
            FormEvent::Key { vk: 0x21..=0x28, .. } => EvKind::Nav,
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
    pub fn render_to_dc(&mut self, index: u32, dc: *mut c_void, (x, y, w, h): (i32, i32, i32, i32), rotate: i32, gray: bool) -> bool {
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

/// A document written beside its destination, not yet in its place.
pub struct WrittenCopy {
    writer: Writer,
    tmp: PathBuf,
    path: PathBuf,
    expected: Option<crate::forms::FileStamp>,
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
    for px in buf.as_chunks_mut::<4>().0 {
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
    pub stamp: Option<crate::forms::FileStamp>,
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
