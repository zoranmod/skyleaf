//! Finding text: a forgiving match (case, accents and line breaks don't matter: "sta" finds
//! "Šta", "cevapi" finds "Ćevapi", "fast reader" finds "fast⏎reader"), done over each page's
//! text kept in memory, so typing a query searches a whole book in milliseconds. Pure, no PDFium:
//! one char of folded text per PDFium character, so a match's position is PDFium's char index.

/// One character as compared: lower case, without accents, any white space as ' '.
pub fn fold(c: char) -> char {
    if c.is_whitespace() || c == '\u{0}' {
        return ' ';
    }
    let c = if c.is_ascii() {
        c.to_ascii_lowercase()
    } else {
        c.to_lowercase().next().unwrap_or(c)
    };
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ĥ' | 'ħ' => 'h',
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
        'ĵ' => 'j',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => 's',
        'ţ' | 'ť' | 'ŧ' | 'ț' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => 'u',
        'ŵ' => 'w',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        // typographic look-alikes
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{2032}' => '\'',
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{2033}' => '"',
        // (PDFium marks a hyphen that breaks a word across lines with U+0002 / U+FFFE)
        '\u{2}' | '\u{FFFE}' | '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2212}' | '\u{00AD}' => '-',
        '\u{FB01}' => 'f', // (ligatures rarely reach here: PDFium splits most)
        _ => c,
    }
}

/// Each index still corresponds to one PDFium character. Most pages contain
/// only ASCII after case and accent folding, so keep one byte per character.
/// Mixed scripts and UTF-16 surrogate fillers use the full representation.
pub enum PageText {
    Ascii(Box<str>),
    Unicode(Box<[char]>),
}

impl PageText {
    pub fn bytes(&self) -> usize {
        match self {
            Self::Ascii(s) => s.len(),
            Self::Unicode(s) => std::mem::size_of_val(&**s),
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        match self { Self::Ascii(s) => s.len(), Self::Unicode(s) => s.len() }
    }
}

impl Default for PageText {
    fn default() -> Self { Self::Ascii(Box::default()) }
}

pub fn fold_text(chars: impl IntoIterator<Item = char>) -> PageText {
    let text: String = chars.into_iter().map(fold).collect();
    if text.is_ascii() {
        PageText::Ascii(text.into_boxed_str())
    } else {
        PageText::Unicode(text.chars().collect())
    }
}

pub struct Query {
    chars: Vec<char>,
    first_word: Option<Box<memchr::memmem::Finder<'static>>>,
}

impl Query {
    pub fn is_empty(&self) -> bool { self.chars.is_empty() }
}

/// Fold and compile just once per query. On a plain page the first word
/// including its first space cannot overlap another occurrence of itself.
pub fn fold_query(q: &str) -> Query {
    let mut out: Vec<char> = Vec::with_capacity(q.len());
    for c in q.chars().map(fold) {
        if c == ' ' && (out.is_empty() || out.last() == Some(&' ')) {
            continue;
        }
        out.push(c);
    }
    while out.last() == Some(&' ') {
        out.pop();
    }
    let first_word = (!out.is_empty() && out.iter().all(char::is_ascii)).then(|| {
        let len = out.iter().position(|&c| c == ' ').map_or(out.len(), |i| i + 1);
        let prefix: String = out[..len].iter().collect();
        Box::new(memchr::memmem::Finder::new(&prefix).into_owned())
    });
    Query { chars: out, first_word }
}

/// Every match of `q` in `text` (both folded), as (first char, char count), not overlapping. A
/// space in the query matches any run of white space in the text (a line break, two spaces);
/// a word broken across lines with a hyphen ("docu-⏎ment") matches too.
pub fn find_all(text: &PageText, query: &Query) -> Vec<(u32, u32)> {
    let q = &query.chars;
    let Some(&first) = q.first() else { return vec![] };
    match text {
        PageText::Ascii(s) => {
            let Some(word) = &query.first_word else { return vec![] };
            let bytes = s.as_bytes();
            if q.len() > bytes.len() { return vec![]; }
            if q.len() > 1 && memchr::memmem::find(bytes, b"- ").is_some() {
                // A hyphenated line break can split even the first word.
                return matches(bytes, q, memchr::memchr_iter(first as u8, bytes));
            }
            let starts = word.find_iter(bytes);
            if word.needle().len() == q.len() {
                return starts.map(|i| (i as u32, q.len() as u32)).collect();
            }
            matches(bytes, q, starts)
        }
        PageText::Unicode(s) => matches(s, q, (0..s.len()).filter(|&i| s[i] == first)),
    }
}

fn matches<T: Copy + Into<char>>(text: &[T], q: &[char], starts: impl Iterator<Item = usize>) -> Vec<(u32, u32)> {
    let mut hits = vec![];
    let mut next = 0;
    for i in starts {
        if i >= next && let Some(end) = match_at(text, i, q) {
            hits.push((i as u32, (end - i) as u32));
            next = end;
        }
    }
    hits
}

/// Where a match of `q` starting at `start` ends (exclusive), if there is one.
fn match_at<T: Copy + Into<char>>(text: &[T], start: usize, q: &[char]) -> Option<usize> {
    let mut t = start;
    for (k, &c) in q.iter().enumerate() {
        if c == ' ' {
            let from = t;
            while t < text.len() && text[t].into() == ' ' {
                t += 1;
            }
            if t == from {
                return None;
            }
            continue;
        }
        if t < text.len() && text[t].into() == c {
            t += 1;
            while t < text.len() && text[t].into() == '\u{FFFF}' {
                t += 1;
            }
            continue;
        }
        // a hyphen at the end of a line inside a word: "docu-⏎ment"
        if k > 0 && q[k - 1] != ' ' && t < text.len() && text[t].into() == '-' {
            let mut u = t + 1;
            let ws = u;
            while u < text.len() && text[u].into() == ' ' {
                u += 1;
            }
            if u > ws && u < text.len() && text[u].into() == c {
                t = u + 1;
                while t < text.len() && text[t].into() == '\u{FFFF}' { t += 1; }
                continue;
            }
        }
        return None;
    }
    Some(t)
}

/// Results stay shareable while a visible page is being measured on the PDF thread.
pub type PageHits = std::sync::Arc<Vec<(u32, u32)>>;

/// The rectangles for a page in two contiguous allocations. Most hits use one box,
/// but a line break can split a hit, and an unmeasurable hit must keep its index.
#[derive(Default, Debug)]
pub struct HitRects {
    boxes: Vec<[f32; 4]>,
    ends: Vec<usize>,
}

impl HitRects {
    pub fn with_capacity(hits: usize) -> Self {
        Self { boxes: Vec::with_capacity(hits), ends: Vec::with_capacity(hits) }
    }

    /// Adds a hit. Some PDFs place every letter by itself, and PDFium then gives a box per
    /// letter: those on one line become one box, so a word is marked as a word.
    pub fn push(&mut self, bounds: impl IntoIterator<Item = [f32; 4]>) {
        let start = self.boxes.len();
        for b in bounds {
            match self.boxes[start..].last_mut() {
                Some(r) if same_line(r, &b) => {
                    *r = [r[0].min(b[0]), r[1].min(b[1]), r[2].max(b[2]), r[3].max(b[3])];
                }
                _ => self.boxes.push(b),
            }
        }
        self.ends.push(self.boxes.len());
    }

    pub fn get(&self, hit: usize) -> Option<&[[f32; 4]]> {
        let end = *self.ends.get(hit)?;
        let start = if hit == 0 { 0 } else { self.ends[hit - 1] };
        Some(&self.boxes[start..end])
    }

    pub fn iter(&self) -> impl Iterator<Item = &[[f32; 4]]> {
        let mut start = 0;
        self.ends.iter().map(move |&end| {
            let boxes = &self.boxes[start..end];
            start = end;
            boxes
        })
    }
}

/// Whether two boxes of one hit stand on the same line: they share at least a third of the lower
/// one's height (a comma or an accent beside a capital does; the next line does not).
fn same_line(a: &[f32; 4], b: &[f32; 4]) -> bool {
    let shared = a[3].min(b[3]) - a[1].max(b[1]);
    let lower = (a[3] - a[1]).min(b[3] - b[1]);
    shared > 0.0 && shared >= lower / 3.0
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_box_per_letter_becomes_one_per_line() {
        let mut r = super::HitRects::with_capacity(3);
        // "Ri," with a low comma, then "dge" on the next line, whose tops nearly touch the comma
        r.push([
            [0.10, 0.10, 0.12, 0.12], [0.121, 0.099, 0.125, 0.12], [0.126, 0.117, 0.128, 0.124],
            [0.05, 0.126, 0.07, 0.14], [0.071, 0.13, 0.09, 0.145], [0.091, 0.13, 0.11, 0.14],
        ]);
        // another hit on that same line stays apart
        r.push([[0.30, 0.13, 0.32, 0.14], [0.321, 0.13, 0.34, 0.14]]);
        assert_eq!(r.get(0).unwrap(), &[[0.10, 0.099, 0.128, 0.124], [0.05, 0.126, 0.11, 0.145]]);
        assert_eq!(r.get(1).unwrap(), &[[0.30, 0.13, 0.34, 0.14]]);
    }

    #[test]
    fn compact_boxes_keep_empty_and_multiline_match_indices() {
        let mut r = super::HitRects::with_capacity(3);
        r.push([[1.; 4]]);
        r.push([]);
        r.push([[2.; 4], [3.; 4]]);
        assert_eq!(r.get(0).unwrap(), &[[1.; 4]]);
        assert!(r.get(1).unwrap().is_empty());
        assert_eq!(r.get(2).unwrap(), &[[2.; 4], [3.; 4]]);
        assert!(r.get(3).is_none());
        assert_eq!(r.iter().map(|s| s.len()).collect::<Vec<_>>(), [1, 0, 2]);
    }

    use super::*;

    fn find(text: &str, q: &str) -> Vec<(u32, u32)> {
        let t = fold_text(text.chars());
        find_all(&t, &fold_query(q))
    }

    #[test]
    fn steps_over_the_filler_after_an_emoji() {
        // as PDFium's text arrives: an emoji is two UTF-16 units, decoded to the char + U+FFFF
        let units: Vec<u32> = "x😀Ay".encode_utf16().map(u32::from).collect();
        let t = fold_text(crate::select::decode_units(units.len(), |i| units[i]));
        assert_eq!(find_all(&t, &fold_query("😀A")), vec![(1, 3)]);
        assert_eq!(find_all(&t, &fold_query("a")), vec![(3, 1)]);
    }

    #[test]
    fn ignores_case_and_accents() {
        assert_eq!(find("Šta je ovo? ŠTA!", "sta"), vec![(0, 3), (12, 3)]);
        assert_eq!(find("Ćevapi u Sarajevu", "cevapi"), vec![(0, 6)]);
        assert_eq!(find("Đurđevdan", "durdevdan"), vec![(0, 9)]);
        assert_eq!(find("Ä café", "CAFE"), vec![(2, 4)]);
    }

    #[test]
    fn spaces_match_line_breaks() {
        assert_eq!(find("fast\r\nreader", "fast reader"), vec![(0, 12)]);
        assert_eq!(find("fast   reader", "  fast reader "), vec![(0, 13)]);
        assert_eq!(find("fastreader", "fast reader"), vec![]);
        assert_eq!(find("aaaa b", "aaa b"), vec![(1, 5)]);
        assert_eq!(find("a a a a a", "a a"), vec![(0, 3), (4, 3)]);
    }

    #[test]
    fn hyphenated_words() {
        assert_eq!(find("a docu-\r\nment here", "document"), vec![(2, 11)]);
        assert_eq!(find("well-known", "well-known"), vec![(0, 10)]);
        assert_eq!(find("well-known", "wellknown"), vec![]);
    }

    #[test]
    fn matches_do_not_overlap_and_empty_finds_nothing() {
        assert_eq!(find("aaaa", "aa"), vec![(0, 2), (2, 2)]);
        assert_eq!(find("anything", "   "), vec![]);
        assert_eq!(find("", "a"), vec![]);
    }

    #[test]
    fn both_representations_return_identical_pdfium_offsets() {
        for sample in ["Šta je ovo? ŠTA!", "here is a very long query twice here is a very long query",
                       "Čć šđž \r\n testa čć", "docu-\r\nment document", "a a  a", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaa"] {
            let narrow = fold_text(sample.chars());
            let wide = PageText::Unicode(sample.chars().map(fold).collect());
            assert!(matches!(narrow, PageText::Ascii(_)));
            assert_eq!(narrow.bytes() * 4, wide.bytes());
            for q in ["sta", "very long query twice", "very long query", "cc sdz", "sdz testa", "document", "a a", "aaaaaaaaaaaaaaaaa", "Ж"] {
                let query = fold_query(q);
                assert_eq!(find_all(&narrow, &query), find_all(&wide, &query), "{sample:?} {q}");
            }
        }
        assert_eq!(find("word- \n😀\u{FFFF}next", "word😀next"), [(0, 13)]);
        assert_eq!(find("Писмо Руски", "руски"), [(6, 5)]);
    }

    #[test]
    fn one_char_per_pdfium_char() {
        let t = fold_text("Ab\r\nČ".chars());
        assert_eq!(t.len(), 5);
        assert_eq!(t.bytes(), 5);
        assert!(matches!(t, PageText::Ascii(s) if &*s == "ab  c"));
    }
}
