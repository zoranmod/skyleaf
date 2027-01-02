//! One real RichEdit instance per tab keeps undo, selection and scroll position
//! across switches, tears and merges. Only the selected frame in a group is shown.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
pub(super) fn new_id() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
pub(super) fn next_title(preferred: usize) -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    if (1..=1_000_000).contains(&preferred) && !all().iter().any(|n| n.untitled == preferred) {
        NEXT.fetch_max(preferred + 1, Ordering::Relaxed);
        return preferred;
    }
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A tab just closed, as Undo needs it.
pub(super) struct Closed {
    pub(super) name: String,
    file: PathBuf,
    reminder: Option<reminders::Item>,
}

pub(super) fn rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    r
}

/// Reorder just the slots belonging to this group. Other windows can be
/// interleaved in WINDOWS, and keep both their slots and keyboard order.
fn reorder<T>(list: &mut [T], from: usize, to: usize, belongs: impl Fn(&T) -> bool) {
    let slots: Vec<_> = list
        .iter()
        .enumerate()
        .filter(|(_, item)| belongs(item))
        .map(|(i, _)| i)
        .collect();
    if from >= slots.len() {
        return;
    }
    let to = to.min(slots.len() - 1);
    if from < to {
        for i in from..to {
            list.swap(slots[i], slots[i + 1]);
        }
    } else {
        for i in (to..from).rev() {
            list.swap(slots[i], slots[i + 1]);
        }
    }
}

impl Note {
    pub(super) fn members(&self) -> Vec<Rc<Note>> {
        all()
            .into_iter()
            .filter(|n| n.group.get() == self.group.get())
            .collect()
    }
    pub(super) fn active_tab(&self) -> bool {
        self.selected.get()
    }
    pub(super) fn has_tabs(&self) -> bool {
        self.members().len() > 1
    }
    fn arrange_tab(&self, to: usize) {
        let group = self.group.get();
        let Some(from) = self.members().iter().position(|tab| tab.hwnd == self.hwnd) else {
            return;
        };
        WINDOWS.with_borrow_mut(|list| reorder(list, from, to, |n| n.group.get() == group));
        self.remember_tabs();
        if let Some(current) = self.members().iter().find(|tab| tab.selected.get()) {
            current.update_rails();
        }
    }

    pub(super) fn move_tab(&self, from: usize, owner: isize, to: usize, pt: POINT) {
        let members = self.members();
        let Some(tab) = members.get(from).filter(|tab| !tab.modal.get()) else {
            return;
        };
        if owner == self.hwnd.0 as isize {
            tab.arrange_tab(to);
            return;
        }
        if owner == 0 {
            tab.detach(Some(POINT {
                x: pt.x - self.px(24),
                y: pt.y + self.px(8),
            }));
            return;
        }

        // Only a live selected frame on this UI thread can host a native tab.
        let hwnd = HWND(owner as *mut _);
        let Some(target) = lookup(hwnd).filter(|t| {
            t.hwnd == hwnd
                && t.group.get() != self.group.get()
                && t.selected.get()
                && !t.modal.get()
                && unsafe { IsWindowVisible(hwnd) }.as_bool()
        }) else {
            return;
        };
        let remaining = members
            .iter()
            .filter(|n| n.hwnd != tab.hwnd)
            .max_by_key(|n| n.selected.get());
        if tab.selected.get()
            && let Some(next) = remaining
        {
            next.replace(tab, false);
        }
        tab.replace(&target, true);
        tab.arrange_tab(to);
        if let Some(next) = remaining {
            next.remember_tabs();
            next.update_rails();
        }
    }

    fn present(&self, focus: bool) {
        unsafe {
            let _ = ShowWindow(
                self.hwnd,
                if IsIconic(self.hwnd).as_bool() {
                    SW_RESTORE
                } else {
                    SW_SHOWNOACTIVATE
                },
            );
            self.set_pin(self.pinned.get());
            if focus {
                let _ = SetForegroundWindow(self.hwnd);
                let _ = SetFocus(Some(if self.finding.get() { self.find } else { self.edit }));
            }
        }
        self.redraw_all();
        self.schedule_paper();
    }

    fn replace(&self, other: &Note, focus: bool) {
        if self.hwnd == other.hwnd {
            self.present(focus);
            return;
        }
        other.flush_note(false);
        self.take_frame(other, focus);
        self.remember_tabs();
    }

    fn take_frame(&self, other: &Note, focus: bool) {
        self.group.set(other.group.get());
        self.selected.set(true);
        other.selected.set(false);
        self.pinned.set(other.pinned.get());
        self.alpha.set(other.alpha.get());
        self.least.set(other.least.get());
        other.rails.hide();
        other.canvas.take();
        other.caret.set(None);
        unsafe {
            if IsIconic(other.hwnd).as_bool() {
                let _ = ShowWindow(other.hwnd, SW_RESTORE);
            }
            let r = self.tab_bounds(other);
            if IsZoomed(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
            let _ = SetWindowPos(
                self.hwnd,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            if IsZoomed(other.hwnd).as_bool() {
                let mut placement = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                if GetWindowPlacement(other.hwnd, &mut placement).is_ok() {
                    let _ = SetWindowPlacement(self.hwnd, &placement);
                }
            }
            self.layout();
            let _ = KillTimer(Some(self.hwnd), REFRESH_GLASS);
            let pending = KillTimer(Some(other.hwnd), REFRESH_GLASS).is_ok();
            let paper = other.paper.take();
            let reusable = !pending && self.appearance.get() == other.appearance.get();
            self.paper.replace(paper.filter(|_| reusable));
            let _ = ShowWindow(other.hwnd, SW_HIDE);
        }
        self.present(focus);
    }
    pub(super) fn join(&self, parent: &Note) {
        if self.group.get() == parent.group.get() {
            self.activate_tab();
            return;
        }
        if self.has_tabs() {
            self.detach(None);
        }
        self.replace(parent, true);
    }
    pub(super) fn activate_tab(&self) {
        if let Some(active) = self
            .members()
            .into_iter()
            .find(|n| n.selected.get() && n.hwnd != self.hwnd)
        {
            if active.modal.get() {
                return;
            }
            self.replace(&active, true);
        } else {
            self.present(true);
        }
    }
    pub(super) fn next_tab(&self, back: bool) {
        let tabs = self.members();
        let count = tabs.len();
        if let Some(i) = tabs.iter().position(|n| n.hwnd == self.hwnd)
            && count > 1
        {
            tabs[if back { (i + count - 1) % count } else { (i + 1) % count }].replace(self, true);
        }
    }

    pub(super) fn detach(&self, at: Option<POINT>) {
        let Some(next) = self
            .members()
            .into_iter()
            .filter(|n| n.hwnd != self.hwnd)
            .max_by_key(|n| n.selected.get())
        else {
            return;
        };
        let r = rect(if self.selected.get() { self.hwnd } else { next.hwnd });
        if self.selected.get() {
            next.replace(self, false);
        } else {
            // A background tab's old HWND is not the visible frame.
            self.pinned.set(next.pinned.get());
            self.alpha.set(next.alpha.get());
            self.least.set(next.least.get());
            let _ = self.tab_bounds(&next);
        }
        self.paper.take();
        self.group.set(new_id());
        self.selected.set(true);
        let mut target = at.unwrap_or(POINT {
            x: r.left + self.px(32),
            y: r.top + self.px(32),
        });
        {
            let mut m = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(MonitorFromPoint(target, MONITOR_DEFAULTTONEAREST), &mut m) }.as_bool() {
                let w = m.rcWork;
                target.x = target.x.clamp(w.left, (w.right - (r.right - r.left)).max(w.left));
                target.y = target.y.clamp(w.top, (w.bottom - (r.bottom - r.top)).max(w.top));
            }
        }
        unsafe {
            if IsZoomed(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
            let _ = SetWindowPos(
                self.hwnd,
                None,
                target.x,
                target.y,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
        next.remember_tabs();
        next.update_rails();
        self.present(true);
        self.layout();
        self.remember();
    }

    /// Closes a tab that may not be the one shown.
    pub(super) fn close_from(&self, shown: &Note) {
        if self.hwnd == shown.hwnd {
            return self.command(CLOSE_TAB);
        }
        self.flush_note(false);
        if self.dirty.get() {
            return self.activate_tab();
        }
        match self.forget_tab() {
            Ok(closed) => {
                unsafe {
                    let _ = DestroyWindow(self.hwnd);
                }
                shown.remember_tabs();
                shown.update_rails();
                if let Some(closed) = closed {
                    shown.say(chrome::Said::Closed(closed));
                }
            }
            Err(e) => error(Some(shown.hwnd), &e),
        }
    }

    pub(super) fn close_tabs(&self, window: bool) {
        let tabs = self.members();
        self.remember();
        if window {
            for n in &tabs {
                if n.hwnd != self.hwnd && n.modal.get() {
                    return;
                }
                if n.dirty.get() {
                    n.flush_note(false);
                    if n.dirty.get() {
                        if !n.selected.get()
                            && let Some(other) = tabs.iter().find(|other| other.selected.get())
                        {
                            n.replace(other, true);
                        }
                        if !n.confirm_close() {
                            return;
                        }
                    }
                }
            }
            for n in tabs {
                unsafe {
                    let _ = DestroyWindow(n.hwnd);
                }
            }
        } else if self.confirm_close() {
            let closed = match self.forget_tab() {
                Ok(closed) => closed,
                Err(e) => return error(Some(self.hwnd), &e),
            };
            if self.selected.get()
                && let Some(next) = tabs.iter().find(|n| n.hwnd != self.hwnd)
            {
                next.take_frame(self, true);
                if let Some(closed) = closed {
                    next.say(chrome::Said::Closed(closed));
                }
            } else if let Some(closed) = closed
                // The last one leaves an empty note behind, as long as Undo can be pressed.
                && let Ok(empty) = build_note(None, 0)
            {
                empty.passing.set(true);
                empty.take_frame(self, true);
                empty.say(chrome::Said::Closed(closed));
            }
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            for n in tabs {
                if n.hwnd != self.hwnd {
                    n.remember_tabs();
                    n.repaint();
                }
            }
        }
    }

    /// The empty note that held Undo goes, with its window only if nothing else is in it.
    pub(super) fn expire(&self) {
        if !self.passing.get() || self.dirty.get() || self.modal.get() {
            return;
        }
        let others: Vec<_> = self.members().into_iter().filter(|n| n.hwnd != self.hwnd).collect();
        if self.selected.get()
            && let Some(next) = others.first()
        {
            next.take_frame(self, true);
        }
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
        for n in others {
            n.remember_tabs();
            n.repaint();
        }
    }

    /// Takes the tab out of the notebook and stops its reminder. The text stays on disk.
    fn forget_tab(&self) -> Result<Option<Closed>, String> {
        let Some(file) = self.path.borrow().clone() else {
            return Ok(None);
        };
        let reminder = self.stop_reminder(&file)?;
        notebook::remove(&file).map_err(|_| "Couldn't update the list of open notes. Your note is still saved.")?;
        Ok(Some(Closed {
            name: self.name(),
            file,
            reminder,
        }))
    }

    pub(super) fn reopen_closed(&self) {
        let Some(chrome::Notice {
            said: chrome::Said::Closed(closed),
            ..
        }) = self.notice.take()
        else {
            return;
        };
        if let Err(e) = create(Some(closed.file.clone()), Some(self), false) {
            return error(Some(self.hwnd), &e);
        }
        if let Some(item) = closed.reminder {
            let _ = reminders::change(&closed.file, Some(item), true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::reorder;

    #[test]
    fn reordering_uses_the_final_index_without_disturbing_other_windows() {
        let mut list = ['a', '1', 'b', '2', 'c', 'd'];
        reorder(&mut list, 0, 2, char::is_ascii_alphabetic);
        assert_eq!(list, ['b', '1', 'c', '2', 'a', 'd']);
        reorder(&mut list, 3, 0, char::is_ascii_alphabetic);
        assert_eq!(list, ['d', '1', 'b', '2', 'c', 'a']);
        reorder(&mut list, 0, usize::MAX, char::is_ascii_alphabetic);
        assert_eq!(list, ['b', '1', 'c', '2', 'a', 'd']);
        reorder(&mut list, 10, 0, char::is_ascii_alphabetic);
        assert_eq!(list, ['b', '1', 'c', '2', 'a', 'd']);
    }
}
