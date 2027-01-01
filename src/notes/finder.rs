//! Find a note by what it says: one field and the notes below it, newest first. The list is read
//! when the window opens and forgotten when it closes; nothing is indexed or kept running.
use super::*;
use crate::dib::Dib;
use crate::search::fold;
use chrome::{Font, label, veil};
use std::time::SystemTime;
use windows::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DwmSetWindowAttribute};

const FINDER_CLASS: PCWSTR = w!("SkyleafFinder");
const WIDTH: i32 = 440;
const FIELD: i32 = 50;
const ROW: i32 = 48;
const ROWS: usize = 7;
/// Only the beginning of a very long file is searched.
const READ: u64 = 512 * 1024;

struct Entry {
    file: PathBuf,
    name: String,
    text: String,
    folded: String,
    changed: SystemTime,
    open: bool,
}

struct Finder {
    hwnd: HWND,
    from: Rc<Note>,
    notes: Vec<Entry>,
    query: RefCell<String>,
    hits: RefCell<Vec<usize>>,
    chosen: Cell<usize>,
    glass: RefCell<Option<Dib>>,
}

thread_local! {
    static OPEN: RefCell<Option<Rc<Finder>>> = const { RefCell::new(None) };
}

fn folded(s: &str) -> String {
    s.chars().map(fold).collect()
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

fn collect() -> Vec<Entry> {
    use std::io::Read;
    let mut files = reminders::notebook::files();
    if let Some(dir) = autosave::draft_folder().and_then(|d| std::fs::read_dir(d).ok()) {
        files.extend(dir.flatten().map(|e| e.path()).filter(|p| is_text(p)));
    }
    let open = all();
    let mut notes: Vec<Entry> = Vec::new();
    for file in files {
        if notes.iter().any(|n| crate::forms::same_path(&n.file, &file)) {
            continue;
        }
        let Ok(mut f) = std::fs::File::open(&file) else { continue };
        let Ok(meta) = f.metadata() else { continue };
        let mut bytes = Vec::with_capacity(meta.len().min(READ) as usize);
        if f.by_ref().take(READ).read_to_end(&mut bytes).is_err() {
            continue;
        }
        let text = storage::peek(&bytes);
        if text.trim().is_empty() {
            continue;
        }
        let shown = open.iter().any(|n| n.path.borrow().as_ref().is_some_and(|p| crate::forms::same_path(p, &file)));
        let name = if autosave::is_draft(&file) {
            heading(&text).unwrap_or_else(|| "New note".into())
        } else {
            file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        };
        let whole = format!("{}\n{}", folded(&name), folded(&text));
        let changed = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        notes.push(Entry { file, name, folded: whole, text, changed, open: shown });
    }
    notes.sort_by_key(|n| std::cmp::Reverse(n.changed));
    notes.truncate(1000);
    notes
}

impl Note {
    pub(super) fn open_finder(&self) {
        if OPEN.with_borrow(Option::is_some) {
            return;
        }
        let Some(me) = lookup(self.hwnd) else { return };
        self.flush_note(false);
        let (w, h) = (self.px(WIDTH), self.px(FIELD + ROW * ROWS as i32 + 8));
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
            let _ = GetWindowRect(self.hwnd, &mut r);
            let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST), &mut m);
            let area = m.rcWork;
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
                Some(self.hwnd),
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
            let finder = Rc::new(Finder {
                hwnd,
                from: me,
                notes: collect(),
                query: RefCell::default(),
                hits: RefCell::default(),
                chosen: Cell::new(0),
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
        let words = self.words();
        let hits = self.notes.iter().enumerate().filter(|(_, n)| matches(&words, &n.folded)).map(|(i, _)| i);
        // the last row offers to write what was not found
        let room = if words.is_empty() { ROWS } else { ROWS - 1 };
        self.hits.replace(hits.take(room).collect());
        self.chosen.set(0);
        // as tall as its list: an empty field promises nothing
        let (w, h) = (self.from.px(WIDTH), self.from.px(FIELD + ROW * self.rows().max(1) as i32 + 8));
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, 0, 0, w, h, SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER);
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn rows(&self) -> usize {
        self.hits.borrow().len() + usize::from(!self.query.borrow().trim().is_empty())
    }

    fn close(&self) {
        OPEN.set(None);
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }

    fn choose(&self, row: usize) {
        if row >= self.rows() {
            return;
        }
        let hit = self.hits.borrow().get(row).copied();
        let from = self.from.clone();
        let query = self.query.borrow().trim().to_owned();
        let file = hit.map(|i| self.notes[i].file.clone());
        self.close();
        let result = create(file.clone(), Some(&from), false);
        match result {
            Ok(note) if file.is_none() => note.insert(&query),
            Ok(_) => {}
            Err(e) => error(Some(from.hwnd), &e),
        }
    }

    fn paint(&self, screen: HDC) {
        let note = &self.from;
        let p = note.palette();
        let px = |v: i32| note.px(v);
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
        let field = RECT { bottom: px(FIELD), ..r };
        glyph::plain(dc, RECT { left: px(12), right: px(36), ..field }, "search", p.muted, px(18));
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
        veil(dc, RECT { left: x, right: x + px(2).max(2), top: px(15), bottom: px(FIELD - 15) }, 1, p.accent, 1.);
        chrome::fill(dc, RECT { left: px(12), right: r.right - px(12), top: px(FIELD) - 1, bottom: px(FIELD) }, p.border);
        let words = self.words();
        let hits = self.hits.borrow();
        for row in 0..self.rows() {
            let top = px(FIELD + 4 + ROW * row as i32);
            let area = RECT { left: px(6), right: r.right - px(6), top, bottom: top + px(ROW) };
            if row == self.chosen.get() {
                veil(dc, area, px(6), p.text, 0.1);
            }
            let sign = RECT { left: px(12), right: px(36), ..area };
            let upper = RECT { left: px(44), right: r.right - px(76), top: top + px(5), bottom: top + px(25) };
            let Some(n) = hits.get(row).map(|&i| &self.notes[i]) else {
                glyph::plain(dc, sign, "plus", p.accent_fg, px(17));
                let middle = RECT { right: r.right - px(16), ..RECT { left: px(44), ..area } };
                label(dc, middle, &format!("New note “{}”", query.trim()), bold.0, p.text, DT_LEFT);
                continue;
            };
            glyph::plain(dc, sign, "document", if n.open { p.accent_fg } else { p.muted }, px(17));
            label(dc, upper, &n.name, bold.0, p.text, DT_LEFT);
            let lower = RECT { top: top + px(24), bottom: top + px(43), right: r.right - px(16), ..upper };
            label(dc, lower, &excerpt(&n.text, &words), small.0, p.muted, DT_LEFT);
            let side = RECT { left: r.right - px(74), right: r.right - px(16), ..upper };
            label(dc, side, &if n.open { "open".into() } else { when(n.changed) }, small.0, p.muted, DT_RIGHT);
        }
        if self.rows() == 0 {
            let empty = RECT { top: px(FIELD + 8), bottom: px(FIELD + 40), left: px(44), right: r.right - px(16) };
            label(dc, empty, "Your notes will be listed here.", small.0, p.muted, DT_LEFT);
        }
        unsafe {
            let _ = BitBlt(screen, 0, 0, r.right, r.bottom, Some(dc), 0, 0, SRCCOPY);
        }
    }

    fn row_at(&self, l: LPARAM) -> Option<usize> {
        let y = (l.0 >> 16) as i16 as i32 - self.from.px(FIELD + 4);
        let row = y.div_euclid(self.from.px(ROW).max(1));
        (row >= 0 && (row as usize) < self.rows()).then_some(row as usize)
    }

    fn select(&self, row: usize) {
        if self.chosen.replace(row) != row {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd), None, false);
            }
        }
    }

    fn message(&self, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        match msg {
            WM_CHAR => {
                let mut q = self.query.borrow().clone();
                match char::from_u32(w.0 as u32) {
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
                    0x0d => self.choose(self.chosen.get()),
                    0x28 => self.select((self.chosen.get() + 1) % n),
                    0x26 => self.select((self.chosen.get() + n - 1) % n),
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
    fn notes_are_found_by_any_words_without_accents() {
        let text = folded("Ćevapi u subotu\nKupiti luk i lepinje");
        let words = |q: &str| folded(q).split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        assert!(matches(&words("cevapi"), &text));
        assert!(matches(&words("LUK subotu"), &text));
        assert!(!matches(&words("luk nedjelja"), &text));
        assert!(matches(&words(""), &text));
    }

    #[test]
    fn the_line_shown_is_where_the_words_are() {
        let text = "Cabin\n\nAsk about the key\nBook the boat";
        assert_eq!(excerpt(text, &["boat".into()]), "Book the boat");
        assert_eq!(excerpt(text, &[]), "Ask about the key");
        assert_eq!(excerpt("Cabin", &["cabin".into()]), "");
    }
}
