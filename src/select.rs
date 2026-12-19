//! A page's text layer (each character with its box, and the page's links) and text selection
//! over it: where the pointer is in the text, words and lines, the highlight rectangles, and
//! clean copied text. Boxes are fractions of the page as shown (0..1 from its top left), so this
//! is independent of zoom and DPI. Pure, no PDFium: tested below.

/// Where a link goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A page of this document, and how far down it (0..1) if the link says.
    Page { page: u32, y: Option<f32> },
    /// A web or mail address.
    Uri(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub rects: Vec<[f32; 4]>,
    pub target: Target,
}

/// A page's characters (one per PDFium character), their boxes ([0; 4] for characters PDFium
/// adds itself, such as line breaks) and the page's links.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    pub chars: Vec<char>,
    pub boxes: Vec<[f32; 4]>,
    pub links: Vec<Link>,
    /// The form's fields on the page (a PDF with a form).
    pub fields: Vec<Field>,
    /// Only printable, editable FreeText written by Skyleaf, in stacking order.
    pub notes: Vec<Note>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub index: i32,
    pub rect: [f32; 4],
    pub text: String,
    pub size: u8,
    pub turn: u8,
}

/// A form field on a page: where (fractions of the page as stored), what kind (forms::FIELD_*),
/// and whether it can be changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Field {
    pub rect: [f32; 4],
    pub kind: u8,
    pub read_only: bool,
}

impl Layer {
    pub fn note_at(&self, x: f32, y: f32) -> Option<&Note> {
        self.notes.iter().rev().find(|n| x >= n.rect[0] && x <= n.rect[2] && y >= n.rect[1] && y <= n.rect[3])
    }

    /// The field under a point of the page (fractions of the page as stored).
    pub fn field_at(&self, x: f32, y: f32) -> Option<Field> {
        self.fields.iter().rev().find(|f| x >= f.rect[0] && x <= f.rect[2] && y >= f.rect[1] && y <= f.rect[3]).copied()
    }
}

/// A position between characters: before character `pos` of `page` (`pos` = the count: after
/// the last). `u32::MAX` stands for "the end of the page" when the page isn't read yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Caret {
    pub page: u32,
    pub pos: u32,
}

/// The selection: where it started and where the pointer is now (either may come first).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Caret,
    pub focus: Caret,
}

impl Selection {
    pub fn ordered(&self) -> (Caret, Caret) {
        if self.anchor <= self.focus { (self.anchor, self.focus) } else { (self.focus, self.anchor) }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.focus
    }

    /// The selected characters of `page`, as a range (empty if none).
    pub fn on_page(&self, page: u32, len: u32) -> (u32, u32) {
        let (a, b) = self.ordered();
        if page < a.page || page > b.page {
            return (0, 0);
        }
        let from = if page == a.page { a.pos.min(len) } else { 0 };
        let to = if page == b.page { b.pos.min(len) } else { len };
        (from, to.max(from))
    }
}

fn has_area(b: &[f32; 4]) -> bool {
    b[2] > b[0] && b[3] > b[1]
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '\''
}

fn is_break(c: char) -> bool {
    c == '\r' || c == '\n'
}

impl Layer {
    /// The character under (x, y), if the point is on one (a little slack around each box).
    pub fn char_at(&self, x: f32, y: f32) -> Option<usize> {
        let slack = 0.002;
        self.boxes.iter().position(|b| {
            has_area(b) && x >= b[0] - slack && x <= b[2] + slack && y >= b[1] - slack && y <= b[3] + slack
        })
    }

    /// The caret position nearest (x, y): on the line at that height, the gap nearest in x; above
    /// all text the start, below it the end.
    pub fn caret_near(&self, x: f32, y: f32) -> u32 {
        let n = self.chars.len() as u32;
        let mut top = f32::MAX;
        let mut bottom = f32::MIN;
        for b in self.boxes.iter().filter(|b| has_area(b)) {
            top = top.min(b[1]);
            bottom = bottom.max(b[3]);
        }
        if top == f32::MAX || y < top {
            return 0;
        }
        if y > bottom {
            return n;
        }
        // on a line: the nearest box in x among those spanning y; else the nearest line
        let mut best: Option<(usize, f32, f32)> = None; // (index, dy, dx)
        for (i, b) in self.boxes.iter().enumerate() {
            if !has_area(b) {
                continue;
            }
            let dy = if y < b[1] { b[1] - y } else if y > b[3] { y - b[3] } else { 0.0 };
            let dx = if x < b[0] { b[0] - x } else if x > b[2] { x - b[2] } else { 0.0 };
            let better = match best {
                None => true,
                Some((_, by, bx)) => dy < by - 1e-6 || ((dy - by).abs() <= 1e-6 && dx < bx),
            };
            if better {
                best = Some((i, dy, dx));
            }
        }
        match best {
            Some((i, _, _)) => {
                let b = self.boxes[i];
                if x > (b[0] + b[2]) / 2.0 { i as u32 + 1 } else { i as u32 }
            }
            None => 0,
        }
    }

    /// The word around character `i` (a single character if it isn't part of a word).
    pub fn word_at(&self, i: usize) -> (u32, u32) {
        let c = &self.chars;
        if i >= c.len() {
            return (c.len() as u32, c.len() as u32);
        }
        if !is_word(c[i]) {
            return (i as u32, i as u32 + 1);
        }
        let mut a = i;
        while a > 0 && is_word(c[a - 1]) {
            a -= 1;
        }
        let mut b = i + 1;
        while b < c.len() && is_word(c[b]) {
            b += 1;
        }
        (a as u32, b as u32)
    }

    /// The line around character `i`.
    pub fn line_at(&self, i: usize) -> (u32, u32) {
        let c = &self.chars;
        let i = i.min(c.len());
        let mut a = i;
        while a > 0 && !is_break(c[a - 1]) {
            a -= 1;
        }
        let mut b = i;
        while b < c.len() && !is_break(c[b]) {
            b += 1;
        }
        (a as u32, b as u32)
    }

    /// The highlight of characters from..to: one rectangle per line.
    pub fn rects(&self, from: u32, to: u32) -> Vec<[f32; 4]> {
        let mut out: Vec<[f32; 4]> = vec![];
        let to = (to as usize).min(self.boxes.len());
        for i in (from as usize).min(to)..to {
            let b = self.boxes[i];
            if !has_area(&b) || self.chars[i].is_control() {
                continue;
            }
            if let Some(r) = out.last_mut() {
                let (h, rh) = (b[3] - b[1], r[3] - r[1]);
                let same_line = ((b[1] + b[3]) / 2.0 - (r[1] + r[3]) / 2.0).abs() < 0.5 * h.max(rh);
                if same_line && b[0] >= r[0] - h {
                    r[0] = r[0].min(b[0]);
                    r[1] = r[1].min(b[1]);
                    r[2] = r[2].max(b[2]);
                    r[3] = r[3].max(b[3]);
                    continue;
                }
            }
            out.push(b);
        }
        out
    }

    /// The link under (x, y), if any.
    pub fn link_at(&self, x: f32, y: f32) -> Option<&Link> {
        self.links.iter().find(|l| l.rects.iter().any(|r| x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3]))
    }
}

/// PDFium's characters as Rust chars, one per PDFium character (so positions stay PDFium's).
/// On Windows PDFium gives UTF-16 units: a surrogate pair (an emoji, a maths letter) becomes the
/// character followed by U+FFFF, a filler that `clean` drops; a lone surrogate becomes a space.
pub fn decode_units(n: usize, mut unit: impl FnMut(usize) -> u32) -> impl ExactSizeIterator<Item = char> {
    let mut filler = false;
    (0..n).map(move |i| {
        if std::mem::take(&mut filler) { return '\u{FFFF}'; }
        let u = unit(i);
        if (0xD800..0xDC00).contains(&u) && i + 1 < n {
            let low = unit(i + 1);
            if (0xDC00..0xE000).contains(&low) {
                filler = true;
                let scalar = 0x10000 + ((u - 0xD800) << 10) + low - 0xDC00;
                return char::from_u32(scalar).unwrap_or(' ');
            }
        }
        char::from_u32(u).unwrap_or(' ')
    })
}

/// Emit CRLF between lines, trim trailing space and drop PDFium filler.
/// Track where to trim so that no second copy or list of lines is needed.
pub fn clean(chars: impl IntoIterator<Item = char>) -> String {
    let chars = chars.into_iter();
    let mut s = String::with_capacity(chars.size_hint().0);
    let mut end = 0;
    let mut after_break = false;
    let mut cr = false;
    for raw in chars {
        let paired = cr && raw == '\n';
        cr = raw == '\r';
        let c = match raw {
            '\n' if paired => continue,
            '\r' | '\n' => {
                s.truncate(end);
                s.push_str("\r\n");
                end = s.len();
                after_break = true;
                continue;
            }
            '\u{2}' | '\u{FFFE}' => '-',
            '\u{FFFF}' => continue,
            '\t' => '\t',
            c if c.is_control() => continue,
            c => c,
        };
        s.push(c);
        if !c.is_whitespace() { end = s.len(); }
        after_break = false;
    }
    // Like str::lines, ignore one final line terminator.
    s.truncate(if after_break { end - 2 } else { end });
    s
}

/// Only these schemes are opened from a PDF (no files, scripts or programs).
pub fn safe_uri(uri: &str) -> bool {
    let l = uri.trim().to_ascii_lowercase();
    (l.starts_with("http://") || l.starts_with("https://") || l.starts_with("mailto:")) && !l.contains(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two lines: "ab cd" at y 0.1..0.2, "ef" at y 0.3..0.4; each char 0.05 wide.
    fn layer() -> Layer {
        let text = "ab cd\r\nef";
        let mut boxes = vec![];
        let (mut x, mut line) = (0.1f32, 0);
        for c in text.chars() {
            if c == '\r' || c == '\n' {
                boxes.push([0.0; 4]);
                if c == '\n' {
                    line += 1;
                    x = 0.1;
                }
                continue;
            }
            let y = 0.1 + line as f32 * 0.2;
            boxes.push([x, y, x + 0.05, y + 0.1]);
            x += 0.05;
        }
        Layer { chars: text.chars().collect(), boxes, ..Layer::default() }
    }

    #[test]
    fn finds_characters_and_carets() {
        let l = layer();
        assert_eq!(l.char_at(0.11, 0.15), Some(0));
        assert_eq!(l.char_at(0.16, 0.15), Some(1));
        assert_eq!(l.char_at(0.5, 0.5), None);
        // left half of 'b' → before it, right half → after it
        assert_eq!(l.caret_near(0.16, 0.15), 1);
        assert_eq!(l.caret_near(0.19, 0.15), 2);
        // right of the first line → its end (after 'd'); far left of line two → before 'e'
        assert_eq!(l.caret_near(0.9, 0.15), 5);
        assert_eq!(l.caret_near(0.0, 0.35), 7);
        // above all text → start, below → end
        assert_eq!(l.caret_near(0.5, 0.0), 0);
        assert_eq!(l.caret_near(0.5, 0.9), 9);
        // between the lines: the nearer one
        assert_eq!(l.caret_near(0.12, 0.22), 0);
    }

    #[test]
    fn words_lines_and_rectangles() {
        let l = layer();
        assert_eq!(l.word_at(4), (3, 5));
        assert_eq!(l.word_at(2), (2, 3));
        assert_eq!(l.line_at(1), (0, 5));
        assert_eq!(l.line_at(8), (7, 9));
        let r = l.rects(1, 8);
        assert_eq!(r.len(), 2, "{r:?}");
        assert!((r[0][0] - 0.15).abs() < 1e-6 && (r[0][2] - 0.35).abs() < 1e-6);
        assert!((r[1][0] - 0.1).abs() < 1e-6 && (r[1][2] - 0.15).abs() < 1e-6);
    }

    #[test]
    fn selections_across_pages() {
        let s = Selection { anchor: Caret { page: 3, pos: 5 }, focus: Caret { page: 1, pos: 2 } };
        assert_eq!(s.ordered().0, Caret { page: 1, pos: 2 });
        assert_eq!(s.on_page(1, 10), (2, 10));
        assert_eq!(s.on_page(2, 10), (0, 10));
        assert_eq!(s.on_page(3, 10), (0, 5));
        assert_eq!(s.on_page(4, 10), (0, 0));
        let all = Selection { anchor: Caret { page: 0, pos: 0 }, focus: Caret { page: 0, pos: u32::MAX } };
        assert_eq!(all.on_page(0, 7), (0, 7));
    }

    #[test]
    fn utf16_units_stay_one_per_character() {
        // "a😀b" as UTF-16: a, high, low, b — four PDFium characters, four chars, copied whole
        let units = [0x61, 0xD83D, 0xDE00, 0x62, 0xD800];
        let chars: Vec<_> = decode_units(units.len(), |i| units[i]).collect();
        assert_eq!(chars, vec!['a', '😀', '\u{FFFF}', 'b', ' ']);
        assert_eq!(clean(chars), "a😀b");
    }

    #[test]
    fn streaming_text_keeps_line_positions_and_trims_one_final_terminator() {
        for (raw, expected) in [
            ("", ""), ("\r\n", ""), ("\r\n\r\n", "\r\n"),
            ("a \t\r\n   ", "a\r\n"), ("a\n\u{FFFF}", "a"),
            ("č\u{2003}\t\n😀\r\n", "č\r\n😀"), ("\r\u{7}\n", "\r\n"),
            ("word\u{FFFE}\nnext", "word-\r\nnext"),
        ] {
            assert_eq!(clean(raw.chars()), expected);
        }
        let raw = [0xdc00, 0xd83d, 0xd83d, 0xde00, 0x1f600, 0x110000];
        let chars = decode_units(raw.len(), |i| raw[i]);
        assert_eq!(chars.len(), raw.len());
        assert_eq!(chars.collect::<String>(), "  😀\u{FFFF}😀 ");
    }

    #[test]
    fn clean_text_and_safe_links() {
        assert_eq!(clean("docu\u{2}\r\nment  \nnext\u{7}".chars()), "docu-\r\nment\r\nnext");
        assert!(safe_uri("https://example.com/a?b=c"));
        assert!(safe_uri("mailto:someone@example.com"));
        assert!(!safe_uri("file:///C:/Windows/notepad.exe"));
        assert!(!safe_uri("javascript:alert(1)"));
        assert!(!safe_uri("https://exa mple.com"));
    }
}
