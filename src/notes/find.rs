//! Keep Find in the footer. Search in RichEdit's UTF-16 coordinates, including
//! paragraph breaks, so a supplementary character never offsets a selection.
use super::*;
use windows::Win32::UI::Controls::{Dialogs::FR_DOWN, EM_SCROLLCARET};

impl Note {
    pub(super) fn show_find(&self, visible: bool) {
        self.rails().hide();
        self.finding.set(visible);
        self.hover.set(0);
        self.layout();
        unsafe {
            let _ = ShowWindow(self.find, if visible { SW_SHOW } else { SW_HIDE });
            let _ = SetFocus(Some(if visible { self.find } else { self.edit }));
            if visible {
                SendMessageW(self.find, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            }
        }
    }

    pub(super) fn find_match(&self, backward: bool, typing: bool) {
        if !self.finding.get() {
            self.show_find(true);
        }
        let mut query = [0u16; 513];
        if unsafe { GetWindowTextW(self.find, &mut query) } == 0 {
            self.missing.set(false);
            self.repaint();
            return;
        }
        let mut selection = CHARRANGE::default();
        self.send(EM_EXGETSEL, 0, &mut selection as *mut _ as isize);
        let from = if backward || typing { selection.cpMin } else { selection.cpMax };
        let end = if backward { 0 } else { -1 };
        let wrap = if backward { unsafe { GetWindowTextLengthW(self.edit) } } else { 0 };
        let mut found = false;
        for start in [from, wrap] {
            let mut search = FINDTEXTEXW {
                chrg: CHARRANGE { cpMin: start, cpMax: end },
                lpstrText: PCWSTR(query.as_ptr()),
                ..Default::default()
            };
            let flags = if backward { 0 } else { FR_DOWN.0 as usize };
            if self.send(EM_FINDTEXTEXW, flags, &mut search as *mut _ as isize) >= 0 {
                let hit = search.chrgText;
                self.send(EM_EXSETSEL, 0, &hit as *const _ as isize);
                self.send(EM_SCROLLCARET, 0, 0);
                found = true;
                break;
            }
        }
        self.missing.set(!found);
        self.repaint();
    }
}
