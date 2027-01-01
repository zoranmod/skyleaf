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

#[derive(Clone, Copy)]
pub(super) struct Drag {
    tab: HWND,
    origin: POINT,
    offset: POINT,
    torn: bool,
    slid: bool,
}
/// Room for the number of tabs that don't fit.
const MORE_TABS: i32 = 38;

/// A tab just closed, as Undo needs it.
pub(super) struct Closed {
    pub(super) name: String,
    file: PathBuf,
    reminder: Option<reminders::Item>,
}

struct Slot {
    tab: HWND,
    r: RECT,
    name: String,
    selected: bool,
}

fn screen(h: HWND, p: POINT) -> POINT {
    let mut q = p;
    unsafe {
        let _ = ClientToScreen(h, &mut q);
    }
    q
}
fn rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(h, &mut r);
    }
    r
}
fn near(r: RECT, others: &[RECT], gap: i32) -> RECT {
    let (mut dx, mut dy) = (gap + 1, gap + 1);
    for t in others {
        let overlap_y = r.bottom >= t.top - gap && r.top <= t.bottom + gap;
        let overlap_x = r.right >= t.left - gap && r.left <= t.right + gap;
        if overlap_y {
            for delta in [t.left - r.right, t.right - r.left] {
                if delta.abs() < dx.abs() {
                    dx = delta;
                }
            }
        }
        if overlap_x {
            for delta in [t.top - r.bottom, t.bottom - r.top] {
                if delta.abs() < dy.abs() {
                    dy = delta;
                }
            }
        }
        if overlap_y && ((r.right - t.left).abs() <= gap || (r.left - t.right).abs() <= gap) {
            for delta in [t.top - r.top, t.bottom - r.bottom] {
                if delta.abs() < dy.abs() {
                    dy = delta;
                }
            }
        }
        if overlap_x && ((r.top - t.bottom).abs() <= gap || (r.bottom - t.top).abs() <= gap) {
            for delta in [t.left - r.left, t.right - r.right] {
                if delta.abs() < dx.abs() {
                    dx = delta;
                }
            }
        }
    }
    if dx.abs() > gap {
        dx = 0;
    }
    if dy.abs() > gap {
        dy = 0;
    }
    RECT { left: r.left + dx, top: r.top + dy, right: r.right + dx, bottom: r.bottom + dy }
}

impl Note {
    pub(super) fn members(&self) -> Vec<Rc<Note>> {
        all().into_iter().filter(|n| n.group.get() == self.group.get()).collect()
    }
    pub(super) fn active_tab(&self) -> bool {
        self.selected.get()
    }
    pub(super) fn has_tabs(&self) -> bool {
        self.members().len() > 1
    }
    fn peers(&self) -> Vec<Rc<Note>> {
        all()
            .into_iter()
            .filter(|n| {
                n.group.get() != self.group.get()
                    && n.selected.get()
                    && !n.modal.get()
                    && unsafe { IsWindowVisible(n.hwnd).as_bool() && !IsIconic(n.hwnd).as_bool() }
            })
            .collect()
    }

    /// The tabs that fit, and how many more there are.
    fn slots(&self, left: i32, end: i32) -> (Vec<Slot>, usize) {
        let tabs = self.members();
        let Some(active) = tabs.iter().position(|n| n.hwnd == self.hwnd) else { return (vec![], 0) };
        if tabs.len() < 2 {
            return (vec![], 0);
        }
        let all = (end - left).max(1);
        let least = self.px(84);
        let fit = |room: i32| (room / least).max(1).min(tabs.len() as i32) as usize;
        let mut count = fit(all);
        let mut width = all;
        if count < tabs.len() {
            width = (all - self.px(MORE_TABS)).max(1);
            count = fit(width);
        }
        let start = active.saturating_sub(count / 2).min(tabs.len() - count);
        let stride = (width / count as i32).min(self.px(210));
        let slots = tabs
            .iter()
            .skip(start)
            .take(count)
            .enumerate()
            .map(|(i, n)| {
                let x = left + stride * i as i32;
                Slot {
                    tab: n.hwnd,
                    r: RECT { left: x, top: self.px(4), right: x + stride - self.px(4), bottom: self.top() - self.px(4) },
                    name: n.name(),
                    selected: n.hwnd == self.hwnd,
                }
            })
            .collect();
        (slots, tabs.len() - count)
    }

    /// Where the number of hidden tabs stands, when there are any.
    fn more_tabs(&self, left: i32, end: i32) -> Option<(RECT, usize)> {
        let (slots, hidden) = self.slots(left, end);
        let last = slots.last()?.r;
        (hidden > 0).then(|| (RECT { left: last.right, right: last.right + self.px(MORE_TABS), ..last }, hidden))
    }

    /// The list of every tab, when `p` is on the number of hidden ones.
    fn open_tab_list(&self, p: POINT) -> bool {
        let (left, end) = self.tab_span();
        let Some((r, _)) = self.more_tabs(left, end).filter(|(r, _)| chrome::inside(*r, p)) else { return false };
        let tabs = self.members();
        let at = screen(self.hwnd, POINT { x: r.left, y: r.bottom + self.px(4) });
        if !self.modal.replace(true) {
            let chosen = self.tab_menu(at, &tabs);
            self.modal.set(false);
            if let Some(n) = chosen {
                n.activate_tab();
            }
        }
        true
    }

    pub(super) fn draw_tabs(&self, dc: HDC, left: i32, end: i32) -> bool {
        let (slots, _) = self.slots(left, end);
        if slots.is_empty() {
            return false;
        }
        let p = self.palette();
        let font = chrome::Font::new(self.px(13), 400);
        let bold = chrome::Font::new(self.px(13), 600);
        for slot in slots {
            let mut r = slot.r;
            let hot = self.hover_tab.get() == slot.tab;
            if slot.selected {
                let y = r.bottom - self.px(2);
                let line = RECT { left: r.left + self.px(4), right: r.right - self.px(4), top: y, bottom: r.bottom };
                chrome::veil(dc, line, self.px(1), p.accent, 1.);
            } else if hot {
                chrome::veil(dc, r, self.px(6), p.text, 0.08);
            }
            r.left += self.px(6);
            r.right -= self.px(6);
            if hot && self.wide(slot.r) {
                let cross = RECT { left: r.right - self.px(14), ..r };
                glyph::plain(dc, cross, "close", p.muted, self.px(14));
                r.right = cross.left - self.px(2);
            }
            let ink = if slot.selected { p.text } else { p.muted };
            chrome::label(dc, r, &slot.name, if slot.selected { bold.0 } else { font.0 }, ink, DT_LEFT);
        }
        if let Some((r, hidden)) = self.more_tabs(left, end) {
            chrome::label(dc, r, &format!("+{hidden}"), chrome::Font::numbers(self.px(12)).0, p.accent_fg, DT_CENTER);
        }
        true
    }

    fn wide(&self, r: RECT) -> bool {
        r.right - r.left > self.px(56)
    }

    /// The tab under `p`, and whether `p` is on its closing sign.
    pub(super) fn hit_tab(&self, p: POINT) -> Option<(HWND, bool)> {
        if p.y >= self.top() || !self.tools_visible() {
            return None;
        }
        let (left, right) = self.tab_span();
        if !self.has_tabs()
            && p.y >= self.px(5)
            && p.x >= left
            && p.x < right.min(left + self.px(155))
            && !unsafe { IsZoomed(self.hwnd) }.as_bool()
        {
            return Some((self.hwnd, false));
        }
        self.slots(left, right)
            .0
            .into_iter()
            .find(|s| chrome::inside(s.r, p))
            .map(|s| (s.tab, self.wide(s.r) && p.x >= s.r.right - self.px(22)))
    }

    pub(super) fn on_tab_row(&self, p: POINT) -> bool {
        let (left, right) = self.tab_span();
        self.hit_tab(p).is_some()
            || self.tools_visible() && self.more_tabs(left, right).is_some_and(|(r, _)| chrome::inside(r, p))
    }

    /// Takes the place of the tab at `p` in the row, among the tabs of this window.
    fn move_to(&self, over: &Note, p: POINT) {
        let (left, right) = over.tab_span();
        let Some(slot) = over.slots(left, right).0.into_iter().find(|s| (s.r.left..s.r.right).contains(&p.x)) else { return };
        if slot.tab == self.hwnd {
            return;
        }
        // (wait for the middle of the neighbour, or a wide one would keep jumping back)
        WINDOWS.with(|list| {
            let mut list = list.borrow_mut();
            let place = |h: HWND, l: &[Rc<Note>]| l.iter().position(|n| n.hwnd == h);
            let (Some(from), Some(to)) = (place(self.hwnd, &list), place(slot.tab, &list)) else { return };
            let middle = (slot.r.left + slot.r.right) / 2;
            if (from < to && p.x > middle) || (from > to && p.x < middle) {
                let note = list.remove(from);
                list.insert(to, note);
            }
        });
        over.repaint();
    }

    fn present(&self, focus: bool) {
        unsafe {
            let _ = ShowWindow(self.hwnd, if IsIconic(self.hwnd).as_bool() { SW_RESTORE } else { SW_SHOWNOACTIVATE });
            self.set_pin(self.pinned.get());
            if focus {
                let _ = SetForegroundWindow(self.hwnd);
                let _ = SetFocus(Some(if self.finding.get() { self.find } else { self.edit }));
            }
        }
        self.reveal();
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
        self.tools.set(other.tools.get());
        other.canvas.take();
        other.caret.set(None);
        unsafe {
            if IsIconic(other.hwnd).as_bool() {
                let _ = ShowWindow(other.hwnd, SW_RESTORE);
            }
            let r = rect(other.hwnd);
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
                let mut placement =
                    WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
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
        if let Some(active) = self.members().into_iter().find(|n| n.selected.get() && n.hwnd != self.hwnd) {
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
        let Some(next) = self.members().into_iter().find(|n| n.hwnd != self.hwnd) else { return };
        let r = rect(self.hwnd);
        if self.selected.get() {
            next.replace(self, false);
        }
        self.group.set(new_id());
        self.selected.set(true);
        let mut target = at.unwrap_or(POINT { x: r.left + self.px(32), y: r.top + self.px(32) });
        if at.is_none() {
            let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if unsafe { GetMonitorInfoW(MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST), &mut m) }.as_bool() {
                let w = m.rcWork;
                target.x = target.x.clamp(w.left, (w.right - (r.right - r.left)).max(w.left));
                target.y = target.y.clamp(w.top, (w.bottom - (r.bottom - r.top)).max(w.top));
            }
        }
        unsafe {
            if IsZoomed(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
            let _ = SetWindowPos(self.hwnd, None, target.x, target.y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER);
        }
        self.present(true);
        self.layout();
        self.reveal();
        self.remember();
    }

    /// Closes a tab that may not be the one shown.
    fn close_from(&self, shown: &Note) {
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
        let Some(file) = self.path.borrow().clone() else { return Ok(None) };
        let reminder = self.stop_reminder(&file)?;
        notebook::remove(&file).map_err(|_| "Couldn't update the list of open notes. Your note is still saved.")?;
        Ok(Some(Closed { name: self.name(), file, reminder }))
    }

    pub(super) fn reopen_closed(&self) {
        let Some(chrome::Notice { said: chrome::Said::Closed(closed), .. }) = self.notice.take() else { return };
        if let Err(e) = create(Some(closed.file.clone()), Some(self), false) {
            return error(Some(self.hwnd), &e);
        }
        if let Some(item) = closed.reminder {
            let _ = reminders::change(&closed.file, Some(item), true);
        }
    }

    fn target(&self, cursor: POINT) -> Option<Rc<Note>> {
        self.peers().into_iter().find(|n| {
            let r = rect(n.hwnd);
            cursor.x >= r.left && cursor.x < r.right && (r.top..r.top + n.top()).contains(&cursor.y)
        })
    }
    fn snap(&self, r: RECT) -> RECT {
        if unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0 {
            return r;
        }
        let bounds: Vec<_> = self.peers().iter().map(|n| rect(n.hwnd)).collect();
        near(r, &bounds, self.px(12))
    }
    pub(super) fn tab_event(&self, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        let p = POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
        unsafe {
            match msg {
                WM_ACTIVATE if w.0 & 0xffff != 0 => tray::focused(self.hwnd),
                WM_MOUSEWHEEL if self.has_tabs() && !self.modal.get() => {
                    let mut cursor = p;
                    if ScreenToClient(self.hwnd, &mut cursor).as_bool()
                        && (0..self.top()).contains(&cursor.y)
                        && self.tools_visible()
                    {
                        let delta = self.tab_delta.get() + (w.0 >> 16) as i16 as i32;
                        if delta.abs() >= 120 {
                            self.tab_delta.set(0);
                            self.next_tab(delta > 0);
                        } else {
                            self.tab_delta.set(delta);
                        }
                        return true;
                    }
                }
                WM_LBUTTONDOWN => {
                    self.key_focus.set(0);
                    if self.tools_visible() && self.button_at(p) == 0 && self.open_tab_list(p) {
                        return true;
                    }
                    if let Some((tab, close)) = self.hit_tab(p) {
                        if close {
                            if let Some(n) = lookup(tab) {
                                n.close_from(self);
                            }
                            return true;
                        }
                        let origin = screen(self.hwnd, p);
                        SetCapture(self.hwnd);
                        self.drag.set(Some(Drag { tab, origin, offset: p, torn: false, slid: false }));
                        return true;
                    }
                }
                WM_MBUTTONUP => {
                    if let Some(n) = self.hit_tab(p).and_then(|(tab, _)| lookup(tab)) {
                        n.close_from(self);
                        return true;
                    }
                }
                WM_MOUSEMOVE | WM_LBUTTONUP if self.drag.get().is_some() => {
                    let Some(mut d) = self.drag.get() else { return false };
                    let Some(note) = lookup(d.tab) else {
                        self.drag.set(None);
                        return false;
                    };
                    let point = screen(self.hwnd, p);
                    let mut pos = POINT { x: point.x - d.offset.x, y: point.y - d.offset.y };
                    // Along the row a tab takes another place; out of it, it gets a window.
                    let window = rect(self.hwnd);
                    let in_row = self.has_tabs()
                        && (window.left..window.right).contains(&point.x)
                        && (window.top - self.px(12)..window.top + self.top() + self.px(18)).contains(&point.y);
                    let far = (point.y - d.origin.y).abs().max((point.x - d.origin.x).abs()) > self.px(8);
                    if !d.torn && in_row && far && msg == WM_MOUSEMOVE {
                        note.move_to(self, p);
                        d.slid = true;
                        self.drag.set(Some(d));
                    }
                    if !d.torn && !in_row && far {
                        d.torn = true;
                        self.drag.set(None);
                        if !note.selected.get() {
                            note.replace(self, true);
                        }
                        note.detach(Some(pos));
                        SetCapture(note.hwnd);
                    }
                    if d.torn {
                        let r = rect(note.hwnd);
                        let area = note.snap(RECT {
                            left: pos.x,
                            top: pos.y,
                            right: pos.x + r.right - r.left,
                            bottom: pos.y + r.bottom - r.top,
                        });
                        pos = POINT { x: area.left, y: area.top };
                        let _ = SetWindowPos(
                            note.hwnd,
                            None,
                            pos.x,
                            pos.y,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                    if msg == WM_LBUTTONUP || w.0 & 1 == 0 {
                        self.drag.set(None);
                        note.drag.set(None);
                        if GetCapture() == note.hwnd || GetCapture() == self.hwnd {
                            let _ = ReleaseCapture();
                        }
                        if d.slid && !d.torn {
                            self.remember_tabs();
                        } else if !d.torn {
                            note.activate_tab();
                        } else if let Some(target) = note.target(point) {
                            note.join(&target);
                        }
                        note.remember();
                    } else if d.torn {
                        note.drag.set(Some(d));
                    }
                    return true;
                }
                WM_CANCELMODE | WM_CAPTURECHANGED => self.drag.set(None),
                WM_MOVING if l.0 != 0 => {
                    self.moving.set(true);
                    let r = l.0 as *mut RECT;
                    *r = self.snap(*r);
                    return true;
                }
                WM_EXITSIZEMOVE => {
                    if self.moving.replace(false) && !self.has_tabs() {
                        let mut cursor = POINT::default();
                        if GetCursorPos(&mut cursor).is_ok()
                            && let Some(other) = self.target(cursor)
                        {
                            self.join(&other);
                        }
                    }
                    self.remember();
                }
                _ => {}
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn magnet_only_catches_nearby_edges() {
        let a = RECT { left: -603, top: 14, right: -3, bottom: 414 };
        let b = RECT { left: 0, top: 10, right: 500, bottom: 470 };
        let result = near(a, &[b], 10);
        assert_eq!((result.left, result.top, result.right, result.bottom), (-600, 10, 0, 410));
        assert_eq!(near(a, &[b], 2), a);
        assert_eq!(near(a, &[RECT { top: 500, bottom: 900, ..b }], 10), a);
    }
}
