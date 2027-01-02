//! The sending RichEdit remains intact and read-only until the other frame
//! has loaded the exact saved revision. Moving is never "close and forget".
use super::*;
use crate::ipc::moves::{self, Ticket, View};
use windows::Win32::UI::Controls::{EM_GETFIRSTVISIBLELINE, EM_LINESCROLL, EM_SETREADONLY};
// Reserve a spare before starting the last text tab's move. If Windows
// cannot create another editor, the original remains writable.
pub(super) struct Sending {
    token: usize,
    pending: moves::Pending,
    spare: Option<Rc<Note>>,
}
pub(super) const POLL: usize = 0x5951;

impl Note {
    pub(super) fn send_tab(&self, tab: &Note, owner: isize, point: (i32, i32)) {
        if self.modal.get()
            || tab.modal.get()
            || tab.carrier.get()
            || self.outgoing.borrow().is_some()
        {
            self.move_failed();
            return;
        }
        tab.flush_note(false);
        if tab.dirty.get()
            || tab.auto_blocked.get()
            || tab.recovery.borrow().is_some()
            || tab.ensure_draft().is_err()
        {
            self.move_failed();
            return;
        }
        let Some((path, stamp)) = tab.doc.borrow().saved().cloned() else {
            self.move_failed();
            return;
        };
        // RichEdit must exactly match the saved document, even for an IME
        // composition that has not delivered its final EN_CHANGE.
        if !tab.text().is_ok_and(|t| t == tab.doc.borrow().text)
            || tab.send(EM_SETREADONLY, 1, 0) == 0
        {
            self.move_failed();
            return;
        }
        let mut selection = CHARRANGE::default();
        tab.send(EM_EXGETSEL, 0, &raw mut selection as isize);
        let view = View::Text {
            revision: tab.doc.borrow().revision(),
            start: selection.cpMin,
            end: selection.cpMax,
            line: tab.send(EM_GETFIRSTVISIBLELINE, 0, 0),
            zoom: tab.zoom.get(),
        };
        let mut spare = None;
        if !self.has_tabs() && self.has_media() {
            let Ok(blank) = build_note(None, 0) else {
                tab.send(EM_SETREADONLY, 0, 0);
                return self.move_failed();
            };
            blank.carrier.set(true);
            blank.passing.set(true);
            spare = Some(blank);
        }
        let h = self.hwnd.get();
        if unsafe { SetTimer(Some(h), POLL, 20, None) } != 0
            && let Some(p) = moves::begin(h.0 as _, owner, point, path, stamp, view)
        {
            self.modal.set(true);
            tab.modal.set(true);
            self.outgoing.replace(Some(Sending {
                token: tab.token,
                pending: p,
                spare,
            }));
        } else {
            unsafe {
                let _ = KillTimer(Some(h), POLL);
                if let Some(blank) = spare {
                    let _ = DestroyWindow(blank.hwnd.get());
                }
            }
            tab.send(EM_SETREADONLY, 0, 0);
            self.move_failed();
        }
    }
    pub(super) fn poll_move(&self) {
        let Some((token, ok)) = self
            .outgoing
            .borrow()
            .as_ref()
            .and_then(|s| Some((s.token, s.pending.result()?)))
        else {
            return;
        };
        unsafe {
            let _ = KillTimer(Some(self.hwnd.get()), POLL);
        }
        let Some(mut transfer) = self.outgoing.take() else {
            return;
        };
        let discard = |spare: Option<Rc<Note>>| {
            if let Some(blank) = spare {
                unsafe {
                    let _ = DestroyWindow(blank.hwnd.get());
                }
            }
        };

        self.modal.set(false);
        let members = self.members();
        let Some(tab) = members.iter().find(|n| n.token == token) else {
            discard(transfer.spare.take());
            return;
        };
        tab.modal.set(false);
        if !ok || tab.dirty.get() {
            discard(transfer.spare.take());
            tab.send(EM_SETREADONLY, 0, 0);
            self.move_failed();
            return;
        }
        let mut next = members
            .iter()
            .find(|n| n.token != token && (n.selected.get() || self.token == token))
            .cloned();
        if next.is_none() && self.has_media() {
            next = transfer.spare.take();
        }
        discard(transfer.spare.take());
        if tab.selected.get()
            && let Some(n) = &next
        {
            n.take_frame(tab, false);
        }
        unsafe {
            let _ = DestroyWindow(tab.hwnd.get());
        }
        if let Some(n) = next {
            n.remember_tabs();
            n.removed_text(token);
            n.update_rails();
            if n.carrier.get() {
                n.park_empty();
            }
        }
    }
    pub(super) fn import_text(&self, t: &Ticket) -> bool {
        let View::Text {
            revision,
            start,
            end,
            line,
            zoom,
        } = t.view
        else {
            return false;
        };
        if !t.valid()
            || self.modal.get()
            || all().iter().any(|n| {
                n.doc
                    .borrow()
                    .saved()
                    .is_some_and(|(_, s)| s.same_file(t.stamp))
                    && !n.members().iter().any(|m| {
                        m.outgoing
                            .borrow()
                            .as_ref()
                            .is_some_and(|s| s.token == n.token && s.pending.ticket.same(t))
                    })
            })
        {
            return false;
        }
        let Ok(note) = build_note(Some(t.path.clone()), 0) else {
            return false;
        };
        if !note
            .doc
            .borrow()
            .saved()
            .is_some_and(|(_, s)| *s == t.stamp)
            || note.doc.borrow().revision() != revision
            || !t.accept()
        {
            unsafe {
                let _ = DestroyWindow(note.hwnd.get());
            }
            return false;
        }
        let placeholder = self.carrier.get()
            || (t.detached
                && !self.dirty.get()
                && self.path.borrow().is_none()
                && self.text().is_ok_and(|s| s.is_empty()));
        note.join(self);
        if placeholder && !self.dirty.get() && self.text().is_ok_and(|s| s.is_empty()) {
            unsafe {
                let _ = DestroyWindow(self.hwnd.get());
            }
        }
        let zoom = zoom.clamp(50, 300);
        if note.send(EM_SETZOOM, zoom as usize, 100) != 0 {
            note.zoom.set(zoom);
        }
        note.layout();
        note.send(EM_SETSEL, start.max(0) as usize, end.max(0) as isize);
        let now = note.send(EM_GETFIRSTVISIBLELINE, 0, 0);
        note.send(EM_LINESCROLL, 0, line.saturating_sub(now));
        if mixed_tabs::attached(&note) {
            note.restore_slot(Some(t.to));
        } else {
            note.arrange_tab(t.to);
        }
        note.redraw_all();
        note.remember_tabs();
        note.update_rails();
        true
    }
}
