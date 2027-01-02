//! Find a note by what it says: one field and the notes below it, newest first. The names are there
//! at once; the texts are read and searched on a thread of their own, which ends with the window.
//! Nothing is indexed or kept afterwards.
use super::*;
use crate::dib::Dib;
use crate::search::fold;
use chrome::{Font, label, veil};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use windows::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DwmSetWindowAttribute};

const FINDER_CLASS: PCWSTR = w!("SkyleafFinder");
const WIDTH: i32 = 440;
const FIELD: i32 = 50;
const ROW: i32 = 48;
const ROWS: usize = 7;
/// Told by the searching thread: there is something new in `Found`.
const NEWS: u32 = WM_APP + 9;
/// A note's name and second line are in its first bytes.
const HEAD: u64 = 4096;
/// Texts kept for the next letter of the query. The rest are read again.
const KEEP: usize = 24 * 1024 * 1024;

/// A file to look in, before it is opened.
#[derive(Clone)]
struct Source {
    file: PathBuf,
    changed: SystemTime,
    open: bool,
    draft: bool,
}

struct Hit {
    file: PathBuf,
    name: String,
    line: String,
    changed: SystemTime,
    open: bool,
}

/// What the thread has found for the query numbered `query` and the window has not taken yet.
#[derive(Default)]
struct Found {
    query: usize,
    hits: Vec<Hit>,
    done: bool,
}

/// Keep metrics immutable for this transient popup so paint, hit tests and
/// keyboard paging use exactly the same rows while a search is in flight.
#[derive(Clone, Copy)]
struct Metrics {
    dpi: i32,
    width: i32,
    capacity: usize,
}

impl Metrics {
    fn new(dpi: i32, scale: u8, area: RECT) -> Self {
        let dpi = (dpi * i32::from(scale.clamp(50, 150)) + 50) / 100;
        let mut popup = Self { dpi, width: 0, capacity: ROWS };
        popup.width = popup.px(WIDTH).min((area.right - area.left).max(1));
        while popup.capacity > 1 && popup.height(popup.capacity) > area.bottom - area.top {
            popup.capacity -= 1;
        }
        popup
    }

    fn px(self, units: i32) -> i32 {
        (self.dpi * units + 48) / 96
    }

    fn height(self, rows: usize) -> i32 {
        self.px(FIELD + ROW * rows.clamp(1, self.capacity) as i32 + 8)
    }
}

struct Finder {
    metrics: Metrics,
    hwnd: HWND,
    from: Rc<Note>,
    ask: flume::Sender<(usize, Vec<String>)>,
    found: Arc<Mutex<Found>>,
    query: RefCell<String>,
    /// The number of the query typed last, and of the one whose hits are shown.
    asked: Cell<usize>,
    shown: Cell<usize>,
    done: Cell<bool>,
    hits: RefCell<Vec<Hit>>,
    chosen: Cell<usize>,
    first: Cell<usize>,
    wheel: Cell<i32>,
    /// Enter was pressed before there was anything to open.
    waiting: Cell<bool>,
    /// The first half of a character outside the basic plane.
    half: Cell<u16>,
    glass: RefCell<Option<Dib>>,
}

thread_local! {
    static OPEN: RefCell<Option<Rc<Finder>>> = const { RefCell::new(None) };
}

fn folded(s: &str) -> String {
    // (plain English text, most of what there is, needs no look at each character)
    if s.is_ascii() { s.to_ascii_lowercase() } else { s.chars().map(|c| if c == '\n' { c } else { fold(c) }).collect() }
}

/// Every word of the query, anywhere in the note.
fn matches(words: &[String], text: &str) -> bool {
    words.iter().all(|w| text.contains(w.as_str()))
}

/// The line to show under a note's name: where the query is, or the first one after the name.
fn excerpt(text: &str, words: &[String]) -> String {
    let lines = || text.lines().map(str::trim).filter(|l| !l.is_empty());
    words
        .first()
        .and_then(|w| lines().skip(1).find(|l| folded(l).contains(w.as_str())))
        .or_else(|| lines().nth(1))
        .unwrap_or_default()
        .chars()
        .take(120)
        .collect()
}

fn when(t: SystemTime) -> String {
    let age = t.elapsed().unwrap_or_default().as_secs();
    match age {
        0..=59 => "now".into(),
        60..=3599 => format!("{} min", age / 60),
        3600..=86_399 => format!("{} h", age / 3600),
        _ => format!("{} d", age / 86_400),
    }
}

/// Every note there is, newest first, without opening any.
fn sources() -> Vec<Source> {
    let key = |p: &Path| p.to_string_lossy().to_lowercase();
    let open: HashSet<String> = all().iter().filter_map(|n| n.path.borrow().as_ref().map(|p| key(p))).collect();
    let mut seen = HashSet::new();
    let mut list = Vec::new();
    let mut add = |file: PathBuf, changed: Option<SystemTime>, draft: bool| {
        let key = key(&file);
        if let Some(changed) = changed
            && seen.insert(key.clone())
        {
            list.push(Source { open: open.contains(&key), file, changed, draft });
        }
    };
    if let Some(dir) = autosave::draft_folder().and_then(|d| std::fs::read_dir(d).ok()) {
        for e in dir.flatten() {
            let file = e.path();
            if is_text(&file) {
                // (Windows gives the time with the name: no file is touched)
                add(file, e.metadata().ok().and_then(|m| m.modified().ok()), true);
            }
        }
    }
    for file in reminders::notebook::files() {
        let changed = std::fs::metadata(&file).ok().and_then(|m| m.modified().ok());
        add(file, changed, false);
    }
    list.sort_by_key(|s| std::cmp::Reverse(s.changed));
    list
}

fn read(file: &Path, most: u64) -> Option<String> {
    let mut bytes = Vec::new();
    std::fs::File::open(file).ok()?.take(most).read_to_end(&mut bytes).ok()?;
    Some(storage::peek(&bytes))
}

/// The thread's work: one query after another, dropping one as soon as the next is typed.
fn search(list: &[Source], asked: &flume::Receiver<(usize, Vec<String>)>, mut tell: impl FnMut(usize, Vec<Hit>, bool) -> bool) {
    let mut texts: HashMap<usize, (Arc<str>, Arc<str>)> = HashMap::new();
    let mut kept = 0;
    let mut heads: HashMap<usize, Arc<str>> = HashMap::new();
    while let Ok(mut query) = asked.recv() {
        while let Ok(newer) = asked.try_recv() {
            query = newer;
        }
        let (number, words) = query;
        let (mut hits, mut last) = (Vec::new(), Instant::now());
        // (an answer at once, even "nothing yet", ends what the last query showed)
        let mut told = false;
        for (i, s) in list.iter().enumerate() {
            if !asked.is_empty() || asked.is_disconnected() {
                break;
            }
            let text: Arc<str> = if words.is_empty() {
                match heads.get(&i) {
                    Some(t) => t.clone(),
                    None => {
                        let Some(t) = read(&s.file, HEAD) else { continue };
                        heads.entry(i).or_insert(t.into()).clone()
                    }
                }
            } else {
                let (text, low) = match texts.get(&i) {
                    Some(t) => t.clone(),
                    None => {
                        let Some(t) = read(&s.file, storage::MAX_BYTES as u64) else { continue };
                        let pair: (Arc<str>, Arc<str>) = (t.as_str().into(), folded(&t).into());
                        if kept + 2 * t.len() <= KEEP {
                            kept += 2 * t.len();
                            texts.insert(i, pair.clone());
                        }
                        pair
                    }
                };
                // (a file is also found by its name, a note's name is in its text)
                let named = || {
                    let name = s.file.file_name().map(|n| folded(&n.to_string_lossy())).unwrap_or_default();
                    !s.draft && words.iter().all(|w| low.contains(w.as_str()) || name.contains(w.as_str()))
                };
                if !matches(&words, &low) && !named() {
                    continue;
                }
                text
            };
            if text.trim().is_empty() {
                continue;
            }
            let name = if s.draft {
                heading(&text).unwrap_or_else(|| "New note".into())
            } else {
                s.file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
            };
            hits.push(Hit { file: s.file.clone(), name, line: excerpt(&text, &words), changed: s.changed, open: s.open });
            if (!told && hits.len() >= ROWS) || last.elapsed() > Duration::from_millis(60) {
                if !tell(number, std::mem::take(&mut hits), false) {
                    return;
                }
                (told, last) = (true, Instant::now());
            }
        }
        if asked.is_empty() && !tell(number, hits, true) {
            return;
        }
    }
}

impl Note {
    pub(super) fn open_finder(&self) {
        if OPEN.with_borrow(Option::is_some) {
            return;
        }
        let Some(me) = lookup(self.hwnd.get()) else { return };
        self.flush_note(false);
        self.rails().hide();
        unsafe {
            let Ok(module) = GetModuleHandleW(None) else { return };
            let instance = HINSTANCE(module.0);
            let class = WNDCLASSW {
                lpfnWndProc: Some(finder_proc),
                hInstance: instance,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: FINDER_CLASS,
                ..Default::default()
            };
            RegisterClassW(&class);
            let mut r = RECT::default();
            let _ = GetWindowRect(self.hwnd.get(), &mut r);
            let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if !GetMonitorInfoW(MonitorFromWindow(self.hwnd.get(), MONITOR_DEFAULTTONEAREST), &mut m).as_bool() {
                return;
            }
            let area = m.rcWork;
            let metrics = Metrics::new(GetDpiForWindow(self.hwnd.get()).max(96) as i32, self.appearance.get().ui_size, area);
            let (w, h) = (metrics.width, metrics.height(ROWS));
            let x = ((r.left + r.right - w) / 2).min(area.right - w).max(area.left);
            let y = (r.top + self.px(24)).min(area.bottom - h).max(area.top);
            let Ok(hwnd) = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                FINDER_CLASS,
                w!("Find a note"),
                WS_POPUP,
                x,
                y,
                w,
                h,
                Some(self.hwnd.get()),
                None,
                Some(instance),
                None,
            ) else {
                return;
            };
            chrome::frame(hwnd, self.appearance.get().kind);
            let edge = chrome::rgb(self.palette().border);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &edge as *const _ as _, 4);
            let look = self.appearance.get();
            let scale = GetDpiForWindow(hwnd) as f32 / 96.;
            let glass = look.glass.then(|| crate::glass::take_screen((x, y, w, h), scale, look.kind)).flatten();
            let (ask, asked) = flume::unbounded();
            let found = Arc::new(Mutex::new(Found::default()));
            let (list, shared, window) = (sources(), found.clone(), hwnd.0 as isize);
            std::thread::spawn(move || {
                search(&list, &asked, |query, hits, done| {
                    let Ok(mut f) = shared.lock() else { return false };
                    if f.query != query {
                        *f = Found { query, ..Default::default() };
                    }
                    f.hits.extend(hits);
                    f.done = done;
                    PostMessageW(Some(HWND(window as *mut _)), NEWS, WPARAM(0), LPARAM(0)).is_ok()
                });
            });
            let finder = Rc::new(Finder {
                metrics,
                hwnd,
                from: me,
                ask,
                found,
                query: RefCell::default(),
                asked: Cell::new(0),
                shown: Cell::new(0),
                done: Cell::new(false),
                hits: RefCell::default(),
                chosen: Cell::new(0),
                first: Cell::new(0),
                wheel: Cell::new(0),
                waiting: Cell::new(false),
                half: Cell::new(0),
                glass: RefCell::new(glass.and_then(|b| material::materialize(&b, w, h))),
            });
            finder.search();
            OPEN.set(Some(finder));
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
        }
    }
}

impl Finder {
    fn words(&self) -> Vec<String> {
        folded(&self.query.borrow()).split_whitespace().map(str::to_owned).collect()
    }

    fn search(&self) {
        self.asked.set(self.asked.get() + 1);
        self.waiting.set(false);
        let _ = self.ask.send((self.asked.get(), self.words()));
        self.redraw();
    }

    /// Takes what the thread has found since the last time.
    fn take(&self) {
        let (hits, done) = {
            let Ok(mut f) = self.found.lock() else { return };
            if f.query != self.asked.get() {
                return; // (the answer to an older query)
            }
            (std::mem::take(&mut f.hits), f.done)
        };
        if self.shown.replace(self.asked.get()) != self.asked.get() {
            self.hits.borrow_mut().clear();
            self.chosen.set(0);
            self.first.set(0);
        }
        self.hits.borrow_mut().extend(hits);
        self.done.set(done);
        self.fit();
        self.name_choice();
        if self.waiting.get() && self.rows() > 0 {
            self.choose(0);
        }
    }

    /// The query has its full answer and there is none: the one row offers to write it.
    fn offers_new(&self) -> bool {
        self.settled() && self.hits.borrow().is_empty() && !self.query.borrow().trim().is_empty()
    }

    fn settled(&self) -> bool {
        self.done.get() && self.shown.get() == self.asked.get()
    }

    fn rows(&self) -> usize {
        self.hits.borrow().len() + usize::from(self.offers_new())
    }

    /// As tall as its list: an empty field promises nothing.
    fn fit(&self) {
        let (w, h) = (self.metrics.width, self.metrics.height(self.rows()));
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, 0, 0, w, h, SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER);
        }
        self.redraw();
    }

    fn redraw(&self) {
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    /// The window is called by what is chosen in it, which is what a screen reader says.
    fn name_choice(&self) {
        let hits = self.hits.borrow();
        let name = hits.get(self.chosen.get()).map_or("Find a note".to_owned(), |h| {
            format!("{}, {} of {}. Find a note", h.name, self.chosen.get() + 1, hits.len())
        });
        unsafe {
            let _ = SetWindowTextW(self.hwnd, &HSTRING::from(name));
        }
    }

    fn close(&self) {
        OPEN.set(None);
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }

    fn choose(&self, row: usize) {
        if self.rows() == 0 || self.shown.get() != self.asked.get() {
            // (a note is never made because the answer is still on its way)
            self.waiting.set(!self.settled());
            return;
        }
        if row >= self.rows() {
            return;
        }
        let file = self.hits.borrow().get(row).map(|h| h.file.clone());
        let from = self.from.clone();
        let query = self.query.borrow().trim().to_owned();
        self.close();
        match create(file.clone(), Some(&from), false) {
            Ok(note) if file.is_none() => note.insert(&query),
            Ok(_) => {}
            Err(e) => error(Some(from.hwnd.get()), &e),
        }
    }

    fn paint(&self, screen: HDC) {
        let note = &self.from;
        let p = note.palette();
        let px = |v: i32| self.metrics.px(v);
        let mut r = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut r) };
        let Some(page) = Dib::new(r.right, r.bottom) else { return };
        let dc = page.dc;
        match self.glass.borrow().as_ref() {
            Some(g) => unsafe {
                let _ = BitBlt(dc, 0, 0, r.right, r.bottom, Some(g.dc), 0, 0, SRCCOPY);
            },
            None => chrome::fill(dc, r, p.surface),
        }
        unsafe {
            let _ = SetBkMode(dc, TRANSPARENT);
        }
        let big = Font::new(px(17), 400);
        let bold = Font::new(px(14), 600);
        let small = Font::new(px(12), 400);
        let numbers = Font::numbers((self.metrics.dpi * 25 + 96) / 192);
        let field = RECT { bottom: px(FIELD), ..r };
        glyph::plain(dc, RECT { left: px(12), right: px(36), ..field }, "search", p.lit_ink, px(18));
        let query = self.query.borrow();
        let words_at = RECT { left: px(44), right: r.right - px(16), ..field };
        if query.is_empty() {
            label(dc, words_at, "Find a note", big.0, p.muted, DT_LEFT);
        } else {
            label(dc, words_at, &query, big.0, p.text, DT_LEFT);
        }
        let mut size = SIZE::default();
        unsafe {
            let units: Vec<u16> = query.encode_utf16().collect();
            let old = SelectObject(dc, big.0.into());
            let _ = GetTextExtentPoint32W(dc, &units, &mut size);
            SelectObject(dc, old);
        }
        let x = (words_at.left + size.cx + 1).min(words_at.right);
        veil(dc, RECT { left: x, right: x + px(2).max(2), top: px(15), bottom: px(FIELD - 15) }, 1, p.lit, 1.);
        chrome::fill(dc, RECT { left: px(12), right: r.right - px(12), top: px(FIELD) - px(2).max(1), bottom: px(FIELD) }, p.lit);
        let hits = self.hits.borrow();
        for (place, row) in (self.first.get()..self.rows()).take(self.metrics.capacity).enumerate() {
            let top = px(FIELD + 4 + ROW * place as i32);
            let area = RECT { left: px(6), right: r.right - px(6), top, bottom: top + px(ROW) };
            if row == self.chosen.get() {
                chrome::highlight(dc, area, px(6), false, note.appearance.get());
            }
            let sign = RECT { left: px(12), right: px(36), ..area };
            let upper = RECT { left: px(44), right: r.right - px(76), top: top + px(5), bottom: top + px(25) };
            let Some(n) = hits.get(row) else {
                glyph::plain(dc, sign, "plus", p.accent_fg, px(17));
                let middle = RECT { right: r.right - px(16), ..RECT { left: px(44), ..area } };
                label(dc, middle, &format!("New note “{}”", query.trim()), bold.0, p.text, DT_LEFT);
                continue;
            };
            glyph::plain(dc, sign, "document", if n.open { p.accent_fg } else { p.muted }, px(17));
            label(dc, upper, &n.name, bold.0, p.text, DT_LEFT);
            let lower = RECT { top: top + px(24), bottom: top + px(43), right: r.right - px(16), ..upper };
            label(dc, lower, &n.line, small.0, p.muted, DT_LEFT);
            let side = RECT { left: r.right - px(74), right: r.right - px(16), ..upper };
            if n.open {
                label(dc, side, "open", small.0, p.muted, DT_RIGHT);
            } else {
                label(dc, side, &when(n.changed), numbers.0, p.muted, DT_RIGHT);
            }
        }
        if self.rows() == 0 {
            let empty = RECT { top: px(FIELD + 8), bottom: px(FIELD + 40), left: px(44), right: r.right - px(16) };
            let words = if self.settled() { "Your notes will be listed here." } else { "Searching…" };
            label(dc, empty, words, small.0, p.muted, DT_LEFT);
        } else if self.rows() > self.metrics.capacity {
            // where in the list this is
            let all = px(ROW * self.metrics.capacity as i32);
            let (rows, first) = (self.rows() as i32, self.first.get() as i32);
            let length = (all * self.metrics.capacity as i32 / rows).max(px(24));
            let top = px(FIELD + 4) + (all - length) * first / (rows - self.metrics.capacity as i32);
            veil(dc, RECT { left: r.right - px(5), right: r.right - px(2), top, bottom: top + length }, px(1), p.muted, 0.7);
        }
        unsafe {
            let _ = BitBlt(screen, 0, 0, r.right, r.bottom, Some(dc), 0, 0, SRCCOPY);
        }
    }

    fn row_at(&self, l: LPARAM) -> Option<usize> {
        let y = (l.0 >> 16) as i16 as i32 - self.metrics.px(FIELD + 4);
        let place = y.div_euclid(self.metrics.px(ROW).max(1));
        let row = self.first.get() + usize::try_from(place).ok().filter(|&p| p < self.metrics.capacity)?;
        (row < self.rows()).then_some(row)
    }

    fn select(&self, row: usize) {
        if self.chosen.replace(row) != row {
            // (the chosen row is always one that can be seen)
            self.first.set(self.first.get().clamp((row + 1).saturating_sub(self.metrics.capacity), row));
            self.name_choice();
            self.redraw();
        }
    }

    fn scroll(&self, delta: i32) {
        let sum = self.wheel.get() - delta;
        self.wheel.set(sum % 40);
        let last = self.rows().saturating_sub(self.metrics.capacity) as i32;
        let first = (self.first.get() as i32 + sum / 40).clamp(0, last) as usize;
        if self.first.replace(first) != first {
            self.chosen.set(self.chosen.get().clamp(first, first + self.metrics.capacity - 1));
            self.redraw();
        }
    }

    fn message(&self, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        match msg {
            WM_CHAR => {
                let mut q = self.query.borrow().clone();
                let unit = w.0 as u16;
                let typed = match unit {
                    0xd800..=0xdbff => {
                        self.half.set(unit);
                        return true;
                    }
                    0xdc00..=0xdfff => char::decode_utf16([self.half.take(), unit]).next().and_then(Result::ok),
                    _ => char::from_u32(w.0 as u32),
                };
                match typed {
                    Some('\u{8}') => drop(q.pop()),
                    // Ctrl+Backspace
                    Some('\u{7f}') => q.truncate(q.trim_end().rfind(' ').map_or(0, |i| i + 1)),
                    Some(c) if !c.is_control() && q.chars().count() < 80 => q.push(c),
                    _ => return true,
                }
                self.query.replace(q);
                self.search();
            }
            WM_KEYDOWN => {
                let n = self.rows().max(1);
                match w.0 {
                    0x1b => self.close(),
                    0x24 => self.select(0),
                    0x23 => self.select(n - 1),
                    0x0d => self.choose(self.chosen.get()),
                    0x28 => self.select((self.chosen.get() + 1) % n),
                    0x26 => self.select((self.chosen.get() + n - 1) % n),
                    0x22 => self.select((self.chosen.get() + self.metrics.capacity).min(n - 1)),
                    0x21 => self.select(self.chosen.get().saturating_sub(self.metrics.capacity)),
                    _ => return false,
                }
            }
            WM_MOUSEMOVE => {
                if let Some(row) = self.row_at(l) {
                    self.select(row);
                }
            }
            WM_LBUTTONUP => {
                if let Some(row) = self.row_at(l) {
                    self.choose(row);
                }
            }
            WM_MOUSEWHEEL => self.scroll((w.0 >> 16) as i16 as i32),
            NEWS => self.take(),
            WM_ACTIVATE if w.0 & 0xffff == 0 => self.close(),
            WM_ERASEBKGND => {}
            WM_PAINT => unsafe {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(self.hwnd, &mut ps);
                self.paint(dc);
                let _ = EndPaint(self.hwnd, &ps);
            },
            _ => return false,
        }
        true
    }
}

unsafe extern "system" fn finder_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if let Some(f) = OPEN.with_borrow(Clone::clone).filter(|f| f.hwnd == hwnd)
        && f.message(msg, w, l)
    {
        return LRESULT(isize::from(msg == WM_ERASEBKGND));
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_fits_a_small_work_area_at_large_ui_size() {
        let area = RECT { left: -800, top: 10, right: 0, bottom: 570 };
        for dpi in [96, 144, 192] {
            for scale in [50, 100, 150] {
                let m = Metrics::new(dpi, scale, area);
                assert!(m.width <= area.right - area.left);
                assert!(m.height(ROWS) <= area.bottom - area.top);
                assert!(m.px(ROW) >= dpi / 4);
                assert!((1..=ROWS).contains(&m.capacity));
            }
        }
    }

    #[test]
    fn notes_are_found_by_any_words_without_accents() {
        let text = folded("Ćevapi u subotu\nKupiti luk i lepinje");
        let words = |q: &str| folded(q).split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        assert!(matches(&words("cevapi"), &text));
        assert!(matches(&words("LUK subotu"), &text));
        assert!(!matches(&words("luk nedjelja"), &text));
        assert!(matches(&words(""), &text));
    }

    #[test]
    fn every_note_is_searched_to_its_end_and_an_older_query_is_dropped() {
        let dir = std::env::temp_dir().join(format!("skyleaf-finder-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&dir).unwrap();
        let list: Vec<Source> = (0..30)
            .map(|i| {
                let file = dir.join(format!("n{i}.txt"));
                let far = if i == 20 { format!("{}žuta kuća", "x\n".repeat(400_000)) } else { String::new() };
                std::fs::write(&file, format!("Note {i}\nshared line\n{far}")).unwrap();
                Source { file, changed: SystemTime::UNIX_EPOCH, open: false, draft: true }
            })
            .collect();
        let run = |queries: &[(usize, &str)]| {
            let (ask, asked) = flume::unbounded();
            for (n, q) in queries {
                ask.send((*n, folded(q).split_whitespace().map(str::to_owned).collect())).unwrap();
            }
            let mut found: Vec<(usize, Vec<String>)> = Vec::new();
            search(&list, &asked, |n, hits, done| {
                found.push((n, hits.into_iter().map(|h| h.name).collect()));
                !done
            });
            drop(ask);
            (found.last().unwrap().0, found.into_iter().flat_map(|f| f.1).collect::<Vec<_>>())
        };
        assert_eq!(run(&[(1, "")]).1.len(), 30);
        assert_eq!(run(&[(1, "shared")]).1.len(), 30);
        assert_eq!(run(&[(1, "zuta kuca")]).1, ["Note 20"]);
        assert_eq!(run(&[(1, "shared"), (2, "s"), (3, "note 7")]), (3, ["Note 7", "Note 17", "Note 27"].map(str::to_owned).to_vec()));
        assert!(run(&[(1, "nowhere")]).1.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_line_shown_is_where_the_words_are() {
        let text = "Cabin\n\nAsk about the key\nBook the boat";
        assert_eq!(excerpt(text, &["boat".into()]), "Book the boat");
        assert_eq!(excerpt(text, &[]), "Ask about the key");
        assert_eq!(excerpt("Cabin", &["cabin".into()]), "");
    }
}
