//! The PDF thread of a window. The window asks for tiles; this thread renders the newest wishes
//! first, opens documents and prints, and sends the results back over a channel.

use super::*;

pub(super) enum FormOp {
    Event(FormEvent),
    Note(notes::Change),
    Save(SaveTarget),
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

/// Text being gathered for the clipboard, a page at a time.
pub struct CopyJob {
    pub(super) doc: u64,
    pub(super) from: crate::select::Caret,
    pub(super) to: crate::select::Caret,
    pub(super) next: u32,
    pub(super) text: Vec<u16>,
    pub(super) has_text: bool,
}

impl CopyJob {
    pub(super) fn new(doc: u64, from: crate::select::Caret, to: crate::select::Caret) -> Self {
        Self { doc, from, to, next: from.page, text: Vec::new(), has_text: false }
    }

    // Encode on the PDF thread, one page at a time. The final UI handoff
    // needs one contiguous copy into CF_UNICODETEXT, even for Select All.
    pub(super) fn append(&mut self, page: &str) -> Result<(), std::collections::TryReserveError> {
        self.text.try_reserve(page.len().saturating_add(2))?;
        if self.next != self.from.page {
            self.text.extend([13, 10]);
        }
        self.has_text |= !page.trim_start().is_empty();
        self.text.extend(page.encode_utf16());
        self.next += 1;
        Ok(())
    }

    pub(super) fn finish(self) -> Vec<u16> {
        if self.has_text { self.text } else { Vec::new() }
    }
}

#[derive(Default)]
pub(super) struct State {
    /// Keep the error channel alive if Windows could not start this window's worker.
    pub(super) unavailable: Option<flume::Sender<Msg>>,
    pub(super) batch_print: VecDeque<PrintTask>,
    /// Files to open, in the order asked (one per tab).
    pub(super) open: VecDeque<(u64, PathBuf, Option<Zeroizing<String>>)>,
    /// Keep passwords here so closing a tab erases them even if the cloud fetch stalls.
    pub(super) fetching: HashMap<u64, Option<Zeroizing<String>>>,
    pub(super) layers: VecDeque<(u64, u32)>,
    pub(super) copy: Option<CopyJob>,
    pub(super) wanted: VecDeque<TileReq>,
    pub(super) print: Option<PrintJob>,
    pub(super) searches: VecDeque<SearchJob>,
    /// Latest query per document. A slice already running must not resurrect
    /// itself when the user replaces that query or closes its tab.
    pub(super) search_ids: HashMap<u64, u64>,
    pub(super) rects: VecDeque<RectsJob>,
    /// Tiles the window dropped: rendered again when asked, even if just rendered.
    pub(super) forget: Vec<TileKey>,
    /// Small pages wished for by the side panel (doc, page, w, h), most important first.
    pub(super) thumbs: VecDeque<(u64, u32, i32, i32, u8)>,
    pub(super) outline: VecDeque<Outline>,
    pub(super) close: Vec<u64>,
    /// Documents whose print dialog closed: their print copy goes.
    pub(super) release: Vec<u64>,
    pub(super) preview: Option<PreviewReq>,
    /// Form edits and saves, in the order asked (a save includes every edit before it).
    pub(super) forms: VecDeque<(u64, FormOp)>,
    pub(super) quit: bool,
}

/// The window's side of the PDF thread.
pub struct Worker {
    pub(super) shared: Arc<(Mutex<State>, Condvar)>,
    pub rx: flume::Receiver<Msg>,
}

impl Worker {
    /// PDF launches load PDFium during window creation. A photo launch waits for its first PDF.
    pub fn start(dll_dir: PathBuf, photo_start: bool) -> Worker {
        let shared = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let (tx, rx) = flume::unbounded();
        let s = shared.clone();
        let errors = tx.clone();
        let started = std::thread::Builder::new()
            .name("pdf".into())
            .spawn(move || {
                if photo_start {
                    let (lock, signal) = &*s;
                    let pending = signal.wait_while(lock.lock().unwrap(), |s| s.open.is_empty() && s.batch_print.is_empty() && !s.quit).unwrap();
                    if pending.quit { return }
                }
                run(dll_dir, s, tx)
            });
        if started.is_err() {
            shared.0.lock().unwrap().unavailable = Some(errors);
        }
        Worker { shared, rx }
    }

    pub(super) fn with(&self, f: impl FnOnce(&mut State)) {
        let (m, c) = &*self.shared;
        f(&mut m.lock().unwrap());
        c.notify_one();
    }

    pub fn open(&self, doc: u64, path: PathBuf, password: Option<String>) {
        let password = password.map(Zeroizing::new);
        self.with(|s| {
            if let Some(tx) = &s.unavailable {
                let _ = tx.send(Msg::OpenFailed { doc, path, error: OpenError::Worker });
            } else {
                s.open.push_back((doc, path, password));
            }
        });
    }

    /// Print work with PDFs runs on the PDF thread, during its turn: long work passes the turn on
    /// now and then. Photo-only work has a thread of its own and no turn.
    pub fn print_work<T: Send + 'static>(
        &self,
        pdf: bool,
        f: impl FnOnce(Option<&Api>, Option<&mut Turn>) -> Result<T, String> + Send + 'static,
    ) -> flume::Receiver<Result<T, String>> {
        let (tx, rx) = flume::bounded(1);
        let errors = tx.clone();
        let task: PrintTask = Box::new(move |api, turn| {
            if !tx.is_disconnected() {
                let _ = tx.send(f(api, turn));
            }
        });
        if pdf {
            self.with(|s| {
                if s.unavailable.is_some() {
                    let _ = errors.send(Err(OpenError::Worker.detail()));
                } else {
                    s.batch_print.push_back(task);
                }
            });
        } else if std::thread::Builder::new().name("photo-print".into()).spawn(move || task(None, None)).is_err() {
            let _ = errors.send(Err("The print worker couldn't start. Try closing a few windows.".into()));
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
            if s.unavailable.is_some() { return; }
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
        self.with(|s| {
            s.quit = true;
            s.open.clear();
            s.fetching.clear();
        });
    }
}

/// An outline asked for, or partly worked out.
pub(super) enum Outline {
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
    BatchPrint(PrintTask),
    Close(u64),
    Release(u64),
    Open(u64, PathBuf, Option<Zeroizing<String>>),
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

/// Holds PDFium until it is dropped or let go.
pub struct Turn {
    of: &'static Turns,
    held: bool,
}

type PrintTask = Box<dyn FnOnce(Option<&Api>, Option<&mut Turn>) + Send>;

impl Turns {
    fn take(&'static self) -> Turn {
        self.wait();
        Turn { of: self, held: true }
    }

    fn wait(&self) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let ticket = s.0;
        s.0 += 1;
        while s.1 != ticket {
            s = self.moved.wait(s).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Turn {
    /// Runs `f`, which needs no PDFium, while the others may use it.
    pub fn without<R>(&mut self, f: impl FnOnce() -> R) -> R {
        self.let_go();
        let out = f();
        self.of.wait();
        self.held = true;
        out
    }

    fn let_go(&mut self) {
        if std::mem::take(&mut self.held) {
            self.of.state.lock().unwrap_or_else(|e| e.into_inner()).1 += 1;
            self.of.moved.notify_all();
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.let_go();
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
fn fetch_then_open(
    shared: &Arc<(Mutex<State>, Condvar)>, id: u64, path: PathBuf, password: Option<Zeroizing<String>>,
) -> std::io::Result<()> {
    {
        let mut s = shared.0.lock().unwrap();
        if s.quit || s.close.contains(&id) { return Ok(()); }
        s.fetching.insert(id, password);
    }
    let shared = shared.clone();
    std::thread::Builder::new().name("pdf-fetch".into()).spawn(move || {
        if let Ok(file) = File::open(&path) {
            let _ = std::io::copy(&mut std::io::BufReader::with_capacity(1 << 20, file), &mut std::io::sink());
        }
        // (its tab may have closed meanwhile)
        let mut s = shared.0.lock().unwrap();
        if let Some(pending) = s.fetching.get_mut(&id) {
            let password = pending.take();
            s.open.push_back((id, path, password));
            drop(s);
            shared.1.notify_one();
        }
    })?;
    Ok(())
}

/// GPUI expects a tightly packed buffer. ImageBuffer alone also accepts trailing bytes.
pub(super) fn bitmap(w: i32, h: i32, pixels: Vec<u8>) -> Option<image::RgbaImage> {
    if pixels.len() != bitmap_len(w, h)? { return None; }
    image::RgbaImage::from_raw(w as u32, h as u32, pixels)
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
                if !(copy_yield && !s.wanted.is_empty())
                    && let Some(job) = s.copy.take()
                {
                    copy_yield = true;
                    break Task::Copy(job);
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
                let fetched = shared.0.lock().unwrap().fetching.remove(&id).is_some();
                if !fetched && in_cloud(&path) {
                    if let Err(e) = fetch_then_open(&shared, id, path.clone(), password) {
                        shared.0.lock().unwrap().fetching.remove(&id);
                        let _ = tx.send(Msg::OpenFailed { doc: id, path, error: OpenError::File(e.to_string()) });
                    }
                    continue;
                }
                source = Some(Source::open(&path));
                Task::Open(id, path, password)
            }
            task => task,
        };
        let mut turn = ENGINE.take();
        match task {
            // (the documents close within this window's turn, then its hold on PDFium)
            Task::Quit => {
                docs.clear();
                return;
            }
            Task::BatchPrint(task) => task(api.as_ref().ok(), Some(&mut turn)),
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
                let source = source.unwrap_or_else(|| Err(OpenError::File("the source is unavailable".into())));
                let result = source.and_then(|source| Document::load(api, &path, source, password.as_ref().map(|p| p.as_str())));
                drop(password);
                match result {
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
                            stamp: d.stamp,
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
                let tile = d.render_tile(&req).and_then(|bytes| bitmap(req.w, req.h, bytes));
                if let Some(img) = tile {
                    let n = img.as_raw().len();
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
                    .and_then(|buf| bitmap(w, h, buf));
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
                let preview = d.printable().and_then(|doc| doc.render_page(req.page, req.w, req.h, req.rotate, req.gray))
                    .and_then(|bytes| bitmap(req.w, req.h, bytes));
                if let Some(img) = preview {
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
