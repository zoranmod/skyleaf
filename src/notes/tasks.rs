//! The checkbox is part of the file. Replace just the marker in one undo step.
use super::*;
use windows::Win32::UI::Controls::{
    EM_CHARFROMPOS, EM_GETFIRSTVISIBLELINE, EM_GETLINECOUNT, EM_LINEFROMCHAR, EM_LINEINDEX, EM_LINELENGTH, EM_REPLACESEL,
    EM_SCROLLCARET,
};

/// RichEdit's own form of EM_POSFROMCHAR, with a pointer (Richedit.h).
const POS_FROM_CHAR: u32 = WM_USER + 38;
/// What a new task begins with, by the kind of marker its neighbour has.
const MARKERS: [(&str, &str); 5] = [("☐", "☐"), ("☑", "☐"), ("[ ]", "[ ]"), ("[x]", "[ ]"), ("[X]", "[ ]")];

/// A task's box on the screen, drawn over its character.
pub(super) struct Mark {
    box_: RECT,
    /// What the task says, as far as it is visible, to draw a finished one more quietly.
    pub(super) line: RECT,
    pub(super) done: bool,
}

impl Mark {
    pub(super) fn draw(&self, note: &Note, dc: HDC, ground: u32) {
        let p = note.palette();
        let r = self.box_;
        if r.right <= r.left {
            return;
        }
        chrome::fill(dc, r, ground);
        // centred on the letters, as large as they are
        let side = ((r.bottom - r.top) * 7 / 10).max(8);
        let (x, y) = (r.left, (r.top + r.bottom - side) / 2);
        let area = RECT { left: x, top: y, right: x + side, bottom: y + side };
        if self.done {
            glyph::plain(dc, area, "box-full", p.fill, side);
            glyph::plain(dc, chrome_inset(area), "check", p.fill_text, side * 3 / 4);
        } else {
            glyph::plain(dc, area, "box", p.muted, side);
        }
    }
}

fn chrome_inset(r: RECT) -> RECT {
    canvas::grow(r, -(r.right - r.left) / 8)
}

/// RichEdit offsets count UTF-16 units, with one unit per paragraph break.
/// Work on the logical paragraph, even if the caret is on a wrapped line.
fn marker(text: &str, caret: i32, markdown: bool) -> (i32, i32, &'static str) {
    let mut start = 0;
    let mut line = "";
    for s in text.split('\n') {
        line = s;
        let end = start + s.encode_utf16().count() as i32;
        if caret <= end {
            break;
        }
        start = end + 1;
    }
    let item = line.trim_start_matches([' ', '\t']);
    start += (line.len() - item.len()) as i32;
    let bullet = item.starts_with("- ") || item.starts_with("* ") || item.starts_with("+ ");
    let content = if bullet { &item[2..] } else { item };
    if bullet {
        start += 2;
    }
    for (old, new) in [("☐", "☑"), ("☑", "☐"), ("[ ]", "[x]"), ("[x]", "[ ]"), ("[X]", "[ ]")] {
        if let Some(rest) = content.strip_prefix(old)
            && (rest.is_empty() || rest.starts_with(char::is_whitespace))
        {
            return (start, start + old.encode_utf16().count() as i32, new);
        }
    }
    (
        start,
        start,
        if bullet {
            "[ ] "
        } else if markdown {
            "- [ ] "
        } else {
            "☐ "
        },
    )
}

/// What Enter does at `caret` in a line with a task: Some(None) ends the list (the task is empty),
/// Some(Some(text)) begins the next one. None leaves the key to the editor.
fn next_task(text: &str, caret: i32) -> Option<(i32, i32, Option<String>)> {
    let mut start = 0;
    for line in text.split('\n') {
        let len = line.encode_utf16().count() as i32;
        if caret > start + len {
            start += len + 1;
            continue;
        }
        let item = line.trim_start_matches([' ', '\t']);
        let indent = &line[..line.len() - item.len()];
        let bullet = ["- ", "* ", "+ "].into_iter().find(|b| item.starts_with(b)).unwrap_or("");
        let content = &item[bullet.len()..];
        let (old, new) = MARKERS.into_iter().find(|(m, _)| content.starts_with(m))?;
        let words = &content[old.len()..];
        if !words.is_empty() && !words.starts_with(char::is_whitespace) {
            return None;
        }
        let marker = (line.len() - words.len()) - indent.len();
        let first = start + (indent.encode_utf16().count() + line[indent.len()..][..marker].encode_utf16().count()) as i32;
        if words.trim().is_empty() {
            return Some((start, start + len, None));
        }
        // before the box Enter only moves the task down
        return (caret > first).then(|| (caret, caret, Some(format!("\r{indent}{bullet}{new} "))));
    }
    None
}

impl Note {
    fn place_of(&self, ch: i32) -> POINT {
        let mut p = POINT::default();
        self.send(POS_FROM_CHAR, &mut p as *mut _ as usize, ch as isize);
        p
    }

    fn piece(&self, from: i32, to: i32) -> Vec<u16> {
        let mut buf = vec![0u16; (to - from).max(0) as usize + 2];
        let mut range = TEXTRANGEW { chrg: CHARRANGE { cpMin: from, cpMax: to }, lpstrText: windows::core::PWSTR(buf.as_mut_ptr()) };
        let n = self.send(EM_GETTEXTRANGE, 0, &mut range as *mut _ as isize);
        buf.truncate(n.max(0) as usize);
        buf
    }

    /// The boxes in the visible text that `area` of the window touches.
    pub(super) fn marks(&self, area: RECT) -> Vec<Mark> {
        let mut origin = POINT::default();
        let mut r = RECT::default();
        unsafe {
            let _ = ClientToScreen(self.edit, &mut origin);
            let _ = ScreenToClient(self.hwnd.get(), &mut origin);
            let _ = GetClientRect(self.edit, &mut r);
        }
        let mut all: Vec<Mark> = Vec::new();
        let lines = self.send(EM_GETLINECOUNT, 0, 0) as i32;
        let mut n = self.send(EM_GETFIRSTVISIBLELINE, 0, 0) as i32;
        // the first line on the screen may belong to a task that begins above it
        let starts = |n: i32| {
            let at = self.send(EM_LINEINDEX, n as usize, 0) as i32;
            (at, at == 0 || self.piece(at - 1, at).first() == Some(&13))
        };
        for _ in 0..60 {
            if n <= 0 || starts(n).1 {
                break;
            }
            n -= 1;
        }
        let mut task: Option<bool> = None;
        while n < lines {
            let (at, first) = starts(n);
            let y = self.place_of(at).y;
            if at < 0 || y >= r.bottom {
                break;
            }
            let len = self.send(EM_LINELENGTH, at as usize, 0) as i32;
            let next = if n + 1 < lines { self.place_of(self.send(EM_LINEINDEX, n as usize + 1, 0) as i32).y } else { 0 };
            let height = if next > y { next - y } else { self.px(21) * self.zoom.get() / 100 };
            let mut from = at;
            let mut mark = None;
            if first {
                let text = self.piece(at, at + len.min(64));
                let skip = text.iter().take_while(|&&c| c == 32 || c == 9).count();
                task = match text.get(skip) {
                    Some(0x2610) => Some(false),
                    Some(0x2611) => Some(true),
                    _ => None,
                };
                if task.is_some() {
                    let ch = at + skip as i32;
                    let (a, b) = (self.place_of(ch), self.place_of(ch + 1));
                    mark = Some((a.x, b.x.max(a.x + height / 2)));
                    from = ch + 1;
                }
            }
            if let Some(done) = task {
                let left = self.place_of(from).x;
                let row = |l: i32, right: i32| RECT { left: origin.x + l, top: origin.y + y, right: origin.x + right, bottom: origin.y + y + height };
                let line = row(left, r.right);
                if line.bottom > area.top && line.top < area.bottom {
                    let box_ = mark.map_or(RECT::default(), |(a, b)| row(a, b));
                    all.push(Mark { box_, line, done });
                }
            }
            n += 1;
        }
        all
    }

    /// The marker of a task under `p` (in the editor): where it stands and what a click makes of
    /// it. Boxes and Markdown's `[ ]` alike.
    pub(super) fn box_at(&self, p: POINT) -> Option<(i32, i32, &'static str)> {
        let point = POINTL { x: p.x, y: p.y };
        let ch = self.send(EM_CHARFROMPOS, 0, &point as *const _ as isize) as i32;
        // most of the text is no marker: look at the few characters here before the paragraph
        let near = self.piece((ch - 3).max(0), ch + 4);
        if !near.iter().any(|c| matches!(c, 0x2610 | 0x2611 | 0x5b | 0x5d)) {
            return None;
        }
        let (at, end) = self.paragraph(ch);
        let text = String::from_utf16_lossy(&self.piece(at, end));
        let (from, to, new) = marker(&text, 0, false);
        if from == to {
            return None;
        }
        let (a, b) = (self.place_of(at + from), self.place_of(at + to));
        let height = self.px(21) * self.zoom.get() / 100;
        let hit = RECT { left: a.x - self.px(2), right: b.x.max(a.x + height / 2), top: a.y, bottom: a.y + height };
        chrome::inside(hit, p).then_some((at + from, at + to, new))
    }

    /// Checks or unchecks a task by its marker. The caret stays where it was.
    pub(super) fn click_box(&self, (from, to, new): (i32, i32, &str)) {
        let mut sel = CHARRANGE::default();
        self.send(EM_EXGETSEL, 0, &mut sel as *mut _ as isize);
        let value = HSTRING::from(new);
        self.send(EM_SETSEL, from as usize, to as isize);
        self.send(EM_REPLACESEL, 1, value.as_ptr() as isize);
        self.send(EM_EXSETSEL, 0, &sel as *const _ as isize);
    }

    /// The paragraph around `ch`. A long note must not be copied to look at one line of it.
    fn paragraph(&self, ch: i32) -> (i32, i32) {
        let line = self.send(EM_LINEFROMCHAR, ch as usize, 0);
        let mut n = line;
        let mut at = self.send(EM_LINEINDEX, n as usize, 0) as i32;
        while n > 0 && line - n < 200 && self.piece(at - 1, at).first() != Some(&13) {
            n -= 1;
            at = self.send(EM_LINEINDEX, n as usize, 0) as i32;
        }
        let mut end = ch.max(at);
        loop {
            let more = self.piece(end, end + 256);
            let stop = more.iter().position(|&c| c == 13);
            end += stop.unwrap_or(more.len()) as i32;
            if stop.is_some() || more.len() < 256 {
                return (at, end);
            }
        }
    }

    /// Enter in a list of tasks goes on with the list, and on an empty task ends it.
    pub(super) fn enter(&self) -> bool {
        let mut sel = CHARRANGE::default();
        self.send(EM_EXGETSEL, 0, &mut sel as *mut _ as isize);
        if sel.cpMin != sel.cpMax {
            return false;
        }
        let (at, end) = self.paragraph(sel.cpMin);
        let text = String::from_utf16_lossy(&self.piece(at, end));
        let Some((from, to, new)) = next_task(&text, sel.cpMin - at) else { return false };
        let value = HSTRING::from(new.unwrap_or_default());
        self.send(EM_SETSEL, (at + from) as usize, (at + to) as isize);
        self.send(EM_REPLACESEL, 1, value.as_ptr() as isize);
        self.send(EM_SCROLLCARET, 0, 0);
        true
    }

    pub(super) fn toggle_task(&self) {
        let text = match self.text() {
            Ok(s) => s,
            Err(e) => return error(Some(self.hwnd.get()), &e),
        };
        let mut sel = CHARRANGE::default();
        self.send(EM_EXGETSEL, 0, &mut sel as *mut _ as isize);
        let markdown =
            self.path.borrow().as_ref().and_then(|p| p.extension()).is_some_and(|s| s.eq_ignore_ascii_case("md"));
        let (start, end, replacement) = marker(&text, sel.cpMin, markdown);
        let value = HSTRING::from(replacement);
        self.send(EM_SETSEL, start as usize, end as isize);
        self.send(EM_REPLACESEL, 1, value.as_ptr() as isize);
        let caret = if end == start { sel.cpMin.max(start) + value.len() as i32 } else { sel.cpMin };
        self.send(EM_SETSEL, caret as usize, caret as isize);
        self.send(EM_SCROLLCARET, 0, 0);
        unsafe {
            let _ = SetFocus(Some(self.edit));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_goes_on_with_a_list_and_ends_it_on_an_empty_task() {
        let next = |t: &str, c| next_task(t, c).map(|(a, b, s)| (a, b, s.unwrap_or_default()));
        assert_eq!(next("☐ Tea", 5), Some((5, 5, "\r☐ ".into())));
        assert_eq!(next("one\n  ☑ Tea", 11), Some((11, 11, "\r  ☐ ".into())));
        assert_eq!(next("- [x] Tea", 9), Some((9, 9, "\r- [ ] ".into())));
        assert_eq!(next("☐ ", 2), Some((0, 2, String::new())));
        assert_eq!(next("a\n☐", 3), Some((2, 3, String::new())));
        assert_eq!(next("☐ Tea", 0), None);
        assert_eq!(next("Tea", 3), None);
        assert_eq!(next("[x](url)", 8), None);
    }

    #[test]
    fn toggles_only_the_marker_on_the_current_line() {
        assert_eq!(marker("🖊\n  ☑ Test", 9, false), (5, 6, "☐"));
        assert_eq!(marker("first\n", 6, false), (6, 6, "☐ "));
        assert_eq!(marker("Task", 1, true), (0, 0, "- [ ] "));
        assert_eq!(marker("- [ ] Tea", 5, true), (2, 5, "[x]"));
        assert_eq!(marker("\t* [X] Tea", 2, true), (3, 6, "[ ]"));
        assert_eq!(marker("- Tea", 2, false), (2, 2, "[ ] "));
        assert_eq!(marker("[x](url)", 0, true), (0, 0, "- [ ] "));
    }
}
