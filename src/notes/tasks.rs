//! The checkbox is part of the file. Replace just the marker in one undo step.
use super::*;
use windows::Win32::UI::Controls::{EM_REPLACESEL, EM_SCROLLCARET};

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

impl Note {
    pub(super) fn toggle_task(&self) {
        let text = match self.text() {
            Ok(s) => s,
            Err(e) => return error(Some(self.hwnd), &e),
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
