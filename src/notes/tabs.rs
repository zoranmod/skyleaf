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
    index: Option<usize>,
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
    pub(super) fn arrange_tab(&self, to: usize) {
        let group = self.group.get();
        let Some(from) = self.members().iter().position(|tab| tab.hwnd.get() == self.hwnd.get()) else {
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
        if owner == self.hwnd.get().0 as isize {
            tab.arrange_tab(to);
            return;
        }
        if owner!=0 || members.len()>1 || self.has_media(){
            self.send_tab(tab,owner,(pt.x,pt.y));
        }
    }

    fn present(&self, focus: bool) {
        unsafe {
            let _ = ShowWindow(
                self.hwnd.get(),
                if IsIconic(self.hwnd.get()).as_bool() {
                    SW_RESTORE
                } else {
                    SW_SHOWNOACTIVATE
                },
            );
            self.set_pin(self.pinned.get());
            if focus {
                let _ = SetForegroundWindow(self.hwnd.get());
                let _ = SetFocus(Some(if self.finding.get() { self.find } else { self.edit }));
            }
        }
        self.redraw_all();
        self.schedule_paper();
    }

    fn replace(&self, other: &Note, focus: bool) {
        if self.hwnd.get() == other.hwnd.get() {
            self.present(focus);
            return;
        }
        let focus = focus && !mixed_tabs::preparing(other);
        other.flush_note(false);
        self.take_frame(other, focus);
        self.remember_tabs();
    }

    /// Each window owns one stable caption, shadow, backdrop and placement.
    /// Only move RichEdit children between this thread's own top-level hosts.
    /// Keeping the controls themselves retains IME, selection and native Undo.
    fn bind_frame(&self, other: &Note) -> bool {
        let (spare, host) = (self.hwnd.get(), other.hwnd.get());
        let moves = [(other.body, spare, host), (self.body, host, spare)];
        for (index, (child, parent, _)) in moves.iter().copied().enumerate() {
            if unsafe { SetParent(child, Some(parent)) }.is_err() {
                for &(moved, _, old) in moves[..index].iter().rev() {
                    let _ = unsafe { SetParent(moved, Some(old)) };
                }
                return false;
            }
        }
        self.hwnd.swap(&other.hwnd);
        self.rails.swap(&other.rails);
        self.around.swap(&other.around);
        self.paper.replace(other.paper.take());
        unsafe {
            // A dragged standalone window can itself be visible. Park it only
            // after both child moves have succeeded.
            if IsWindowVisible(spare).as_bool() {
                let _ = ShowWindow(spare, SW_HIDE);
            }
            for id in [CARET, TAB_BLEND] {
                let _ = KillTimer(Some(host), id);
                let _ = KillTimer(Some(spare), id);
            }
            let _ = KillTimer(Some(spare), REFRESH_GLASS);
        }
        true
    }

    pub(super) fn take_frame(&self, other: &Note, focus: bool) {
        self.group.set(other.group.get());
        self.selected.set(true);
        other.selected.set(false);
        self.pinned.set(other.pinned.get());
        self.alpha.set(other.alpha.get());
        self.least.set(other.least.get());
        self.composing.set(true);
        other.composing.set(true);
        self.reset_scroll();
        other.reset_scroll();
        other.caret.set(None);
        let _ = self.tab_bounds(other);
        let bound = self.bind_frame(other);
        self.composing.set(false);
        other.composing.set(false);
        if bound {
            let host = self.hwnd.get();
            let was_visible = !crate::mixed::parked(host) && unsafe { IsWindowVisible(host).as_bool() && !IsIconic(host).as_bool() };
            self.title();
            other.title();
            self.layout();
            if was_visible {
                self.switch_canvas(other);
            } else {
                other.canvas.take();
                if focus {
                    self.present(true);
                }
            }
            if focus {
                unsafe {
                    if GetForegroundWindow() != host {
                        let _ = SetForegroundWindow(host);
                    }
                    let _ = SetFocus(Some(if self.finding.get() { self.find } else { self.edit }));
                }
            }
            return;
        }

        // A failed native reparent must not cost the user their document.
        // Fall back to the original two-window presentation after rollback.
        other.rails().hide();
        other.canvas.take();
        unsafe {
            if IsIconic(other.hwnd.get()).as_bool() {
                let _ = ShowWindow(other.hwnd.get(), SW_RESTORE);
            }
            let r = self.tab_bounds(other);
            if IsZoomed(self.hwnd.get()).as_bool() {
                let _ = ShowWindow(self.hwnd.get(), SW_RESTORE);
            }
            let _ = SetWindowPos(
                self.hwnd.get(),
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            if IsZoomed(other.hwnd.get()).as_bool() {
                let mut placement = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                if GetWindowPlacement(other.hwnd.get(), &mut placement).is_ok() {
                    let _ = SetWindowPlacement(self.hwnd.get(), &placement);
                }
            }
            self.layout();
            let _ = KillTimer(Some(self.hwnd.get()), REFRESH_GLASS);
            let pending = KillTimer(Some(other.hwnd.get()), REFRESH_GLASS).is_ok();
            let paper = other.paper.take();
            let reusable = !pending && self.appearance.get() == other.appearance.get();
            self.paper.replace(paper.filter(|_| reusable));
            let _ = ShowWindow(other.hwnd.get(), SW_HIDE);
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
        if mixed_tabs::resume(self) { return; }
        if let Some(active) = self
            .members()
            .into_iter()
            .find(|n| n.selected.get() && n.hwnd.get() != self.hwnd.get())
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
        if let Some(i) = tabs.iter().position(|n| n.hwnd.get() == self.hwnd.get())
            && count > 1
        {
            tabs[if back { (i + count - 1) % count } else { (i + 1) % count }].replace(self, true);
        }
    }

    pub(super) fn detach(&self, at: Option<POINT>) {
        let Some(next) = self
            .members()
            .into_iter()
            .filter(|n| n.hwnd.get() != self.hwnd.get())
            .max_by_key(|n| n.selected.get())
        else {
            return;
        };
        let r = rect(if self.selected.get() { self.hwnd.get() } else { next.hwnd.get() });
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
            if IsZoomed(self.hwnd.get()).as_bool() {
                let _ = ShowWindow(self.hwnd.get(), SW_RESTORE);
            }
            let _ = SetWindowPos(
                self.hwnd.get(),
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
        if self.hwnd.get() == shown.hwnd.get() {
            return self.command(CLOSE_TAB);
        }
        self.flush_note(false);
        if self.dirty.get() {
            return self.activate_tab();
        }
        match self.forget_tab() {
            Ok(closed) => {
                unsafe {
                    let _ = DestroyWindow(self.hwnd.get());
                }
                shown.remember_tabs();
                shown.update_rails();
                if let Some(closed) = closed {
                    shown.say(chrome::Said::Closed(closed));
                }
            }
            Err(e) => error(Some(shown.hwnd.get()), &e),
        }
    }

    pub(super) fn close_tabs(&self, window: bool) {
        let tabs = self.members();
        self.remember();
        if window {
            for n in &tabs {
                if n.hwnd.get() != self.hwnd.get() && n.modal.get() {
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
                    let _ = DestroyWindow(n.hwnd.get());
                }
            }
        } else if self.confirm_close() {
            let closed = match self.forget_tab() {
                Ok(closed) => closed,
                Err(e) => return error(Some(self.hwnd.get()), &e),
            };
            if self.selected.get()
                && let Some(next) = tabs.iter().find(|n| n.hwnd.get() != self.hwnd.get())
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
                let _ = DestroyWindow(self.hwnd.get());
            }
            for n in tabs {
                if n.hwnd.get() != self.hwnd.get() {
                    n.remember_tabs();
                    n.repaint();
                }
            }
        }
    }

    /// The empty note that held Undo goes, with its window only if nothing else is in it.
    pub(super) fn disposable(&self) -> bool {
        self.passing.get() && !self.dirty.get() && self.text().is_ok_and(|s| s.is_empty())
    }

    pub(super) fn expire(&self) {
        if !self.disposable() || self.modal.get() || self.park_empty() {
            return;
        }
        let others: Vec<_> = self.members().into_iter().filter(|n| n.hwnd.get() != self.hwnd.get()).collect();
        if self.selected.get()
            && let Some(next) = others.first()
        {
            let focus = unsafe { GetForegroundWindow() == self.hwnd.get() && !IsIconic(self.hwnd.get()).as_bool() };
            next.take_frame(self, focus);
        }
        if !self.disposable() {
            self.passing.set(false);
            return;
        }
        unsafe {
            let _ = DestroyWindow(self.hwnd.get());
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
            index: self.mixed_index(),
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
        match create(Some(closed.file.clone()), Some(self), false) {
            Ok(n) => n.restore_slot(closed.index),
            Err(e) => return error(Some(self.hwnd.get()), &e),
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
