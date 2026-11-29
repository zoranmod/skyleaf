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

/// A page's text as compared, one char per PDFium character.
pub fn fold_text(chars: impl IntoIterator<Item = char>) -> Box<[char]> {
    chars.into_iter().map(fold).collect()
}

/// The query as compared: folded, white space runs as one ' ', trimmed. Empty: nothing to find.
pub fn fold_query(q: &str) -> Vec<char> {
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
    out
}

/// Every match of `q` in `text` (both folded), as (first char, char count), not overlapping. A
/// space in the query matches any run of white space in the text (a line break, two spaces);
/// a word broken across lines with a hyphen ("docu-⏎ment") matches too.
pub fn find_all(text: &[char], q: &[char]) -> Vec<(u32, u32)> {
    let mut hits = vec![];
    if q.is_empty() {
        return hits;
    }
    let first = q[0];
    let mut i = 0;
    while i < text.len() {
        if text[i] == first {
            if let Some(end) = match_at(text, i, q) {
                hits.push((i as u32, (end - i) as u32));
                i = end;
                continue;
            }
        }
        i += 1;
    }
    hits
}

/// Where a match of `q` starting at `start` ends (exclusive), if there is one.
fn match_at(text: &[char], start: usize, q: &[char]) -> Option<usize> {
    let mut t = start;
    for (k, &c) in q.iter().enumerate() {
        if c == ' ' {
            let from = t;
            while t < text.len() && text[t] == ' ' {
                t += 1;
            }
            if t == from {
                return None;
            }
            continue;
        }
        if t < text.len() && text[t] == c {
            t += 1;
            while t < text.len() && text[t] == '\u{FFFF}' {
                t += 1;
            }
            continue;
        }
        // a hyphen at the end of a line inside a word: "docu-⏎ment"
        if k > 0 && q[k - 1] != ' ' && t < text.len() && text[t] == '-' {
            let mut u = t + 1;
            let ws = u;
            while u < text.len() && text[u] == ' ' {
                u += 1;
            }
            if u > ws && u < text.len() && text[u] == c {
                t = u + 1;
                continue;
            }
        }
        return None;
    }
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(text: &str, q: &str) -> Vec<(u32, u32)> {
        let t = fold_text(text.chars());
        find_all(&t, &fold_query(q))
    }

    #[test]
    fn steps_over_the_filler_after_an_emoji() {
        // as PDFium's text arrives: an emoji is two UTF-16 units, decoded to the char + U+FFFF
        let units: Vec<u32> = "x😀Ay".encode_utf16().map(u32::from).collect();
        let t = fold_text(crate::select::decode_units(&units));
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
    fn one_char_per_pdfium_char() {
        let t = fold_text("Ab\r\nČ".chars());
        assert_eq!(t.len(), 5);
        assert_eq!(&*t, &['a', 'b', ' ', ' ', 'c']);
    }
}
