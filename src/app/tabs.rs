//! The tabs, and two of them side by side.

use super::*;

/// A position in a document as page index + fraction of that page (with the gap below it).
fn page_pos(l: &Layout, y: f64) -> f64 {
    if l.pages.is_empty() {
        return 0.0;
    }
    let i = l.page_at(y as i32).min(l.pages.len() - 1);
    let p = l.pages[i];
    let next = l.pages.get(i + 1).map_or(p.y + p.h, |n| n.y);
    i as f64 + ((y - p.y as f64) / (next - p.y).max(1) as f64).clamp(0.0, 1.0)
}

/// The scroll position for `page_pos`.
fn page_y(l: &Layout, pos: f64) -> f64 {
    if l.pages.is_empty() {
        return 0.0;
    }
    let i = (pos.floor().max(0.0) as usize).min(l.pages.len() - 1);
    let p = l.pages[i];
    let next = l.pages.get(i + 1).map_or(p.y + p.h, |n| n.y);
    p.y as f64 + (pos - i as f64).clamp(0.0, 1.0) * (next - p.y) as f64
}

impl Reader {
    /// Runs `f` with tab `i` as the live tab (for a tab not shown), then puts things back.
    pub(super) fn with_tab<R>(&mut self, i: usize, f: impl FnOnce(&mut Self) -> R) -> R {
        if i == self.cur {
            return f(self);
        }
        std::mem::swap(&mut self.t, &mut self.tabs[i]);
        let was = std::mem::replace(&mut self.background, true);
        let r = f(self);
        self.background = was;
        std::mem::swap(&mut self.t, &mut self.tabs[i]);
        r
    }

    /// Shows tab `i`.
    pub(super) fn switch_to(&mut self, i: usize, cx: &mut Context<Self>) {
        if i == self.cur || i >= self.tabs.len() || self.ask_save.is_some() || self.note.is_some() {
            return;
        }
        self.remember_position();
        // (a glide lands, and the GPU's copy of a photo is only kept for the tab in front)
        self.finish_glide();
        self.finish_page_glide();
        // (its caret must not go on blinking behind another tab)
        self.form_leave(cx);
        self.t.page_edit = false;
        self.release_whole(self.split.is_some_and(|s| s.other == i));
        let old = self.cur;
        std::mem::swap(&mut self.t, &mut self.tabs[self.cur]);
        std::mem::swap(&mut self.t, &mut self.tabs[i]);
        self.cur = i;
        // side by side: the other pane's tab becomes the live one (the panes stay where they are);
        // any other tab takes the live pane's place
        if let Some(s) = &mut self.split
            && s.other == i
        {
            s.other = old;
            s.live_left = !s.live_left;
            // (scrolling together goes on from how the two stood)
            s.sync_at = None;
        }
        if let Some(s) = self.split {
            self.sync_scroll(s);
        }
        self.after_switch(cx);
    }

    /// A press or wheel in pane `side` (0 left, 1 right) makes it the live one first.
    pub(super) fn focus_pane(&mut self, side: usize, cx: &mut Context<Self>) {
        let Some(s) = self.split else { return };
        let live = if s.live_left { 0 } else { 1 };
        if side != live {
            self.switch_to(s.other, cx);
            (self.left, self.view.0) = self.panes[side];
        }
    }

    pub(super) fn toggle_split(&mut self, cx: &mut Context<Self>) {
        if self.clean {
            self.toggle_clean(cx);
            if self.split.is_some() { return; }
        }
        if let Some(split) = self.split.take() {
            self.with_tab(split.other, |r| r.release_whole(false));
        } else if self.tabs.len() >= 2 {
            let other = if self.cur + 1 < self.tabs.len() { self.cur + 1 } else { self.cur - 1 };
            self.split = Some(Split { other, live_left: other > self.cur, ratio: 0.5, sync: false, sync_at: None });
        } else {
            self.show_toast("Open a second file to see both side by side".into(), cx);
        }
        cx.notify();
    }

    pub(super) fn toggle_sync(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.split {
            s.sync = !s.sync;
            s.sync_at = None;
            let text = if s.sync { "Scrolling together" } else { "Scrolling apart" };
            self.show_toast(text.into(), cx);
        }
        cx.notify();
    }

    /// Side by side with sync on: the other document follows the live one, page for page, keeping
    /// the lead it had when they were linked.
    pub(super) fn sync_scroll(&mut self, s: Split) {
        if !s.sync {
            return;
        }
        let Some((_, l)) = &self.t.layout else { return };
        let live = page_pos(l, self.t.scroll.1);
        let o = &mut self.tabs[s.other];
        let Some((_, ol)) = o.layout.clone() else { return };
        let pair = (self.cur, s.other, self.t.doc_id, o.doc_id);
        let Some(split) = self.split.as_mut() else { return };
        match split.sync_at {
            Some(both) if both.pair == pair => {
                if (live - both.at).abs() > 1e-9 {
                    o.scroll.1 = page_y(&ol, live + both.lead);
                    o.target = None;
                    split.sync_at = Some(Together { at: live, ..both });
                }
            }
            _ => split.sync_at = Some(Together { pair, lead: page_pos(&ol, o.scroll.1) - live, at: live }),
        }
    }

    /// The window's shared parts follow the tab now shown.
    fn after_switch(&mut self, cx: &mut Context<Self>) {
        if !self.presentation_held {
            self.chrome.fade.begin(&mut self.chrome.under);
        }
        self.chrome.keep_paper = self.clean && self.paper_window.is_some() && self.document_sheet()
            && (!self.presentation_held || self.chrome.keep_paper);
        if self.chrome.keep_paper {
            self.clean_padding = (0, 0);
            self.clean_shape = None;
        }
        self.zoom_cover = None;
        if self.opening_paper.take().is_some() && let Some(native) = &self.paper_window {
            native.cancel();
        }
        self.recycle_prompt = None;
        self.close_print(cx);
        self.close_menus();
        self.recent_dirty = true;
        self.title_dirty = true;
        self.press = None;
        self.hover = Hover::None;
        self.drag = None;
        self.t.page_edit = false;
        self.find_above = false;
        let q = self.t.find.query.clone();
        self.find_input.update(cx, |i, cx| i.set_text(&q, cx));
        self.pw_input.update(cx, |i, cx| i.set_text("", cx));
        self.focus_pw = self.t.password.is_some();
        self.focus_doc = !self.focus_pw;
        if self.settings.pdf_side.enabled {
            self.worker.thumbs(vec![]);
        }
        self.t.side.wanted.clear();
        self.hide_side();
        self.zoom_glide = None;
        self.page_glide = None;
        self.tiles_hold = None;
        self.tiles_wait = None;
        self.painted.take();
        self.want_whole();
        if self.t.side.outline.is_none() {
            self.t.side.outline_asked = false;
        }
        let f = &self.t.find;
        if f.open && f.progress.1 == 0 && !f.query.is_empty() {
            self.restart_search(cx);
        }
        cx.notify();
    }

    /// A new empty tab after the current one, shown.
    pub(super) fn new_tab(&mut self, cx: &mut Context<Self>) {
        let (fit, zoom) = Self::opening_zoom(self.settings.default_zoom, self.zoom_setting());
        if let Some(s) = &mut self.split
            && s.other > self.cur
        {
            s.other += 1;
        }
        self.tabs.insert(self.cur + 1, TabState::new(fit, zoom, 0, None));
        self.switch_to(self.cur + 1, cx);
    }

    /// Closes tab `i` (its document and what was drawn for it). The last tab leaves the window
    /// empty, ready for another file.
    pub(super) fn close_tab(&mut self, i: usize, cx: &mut Context<Self>) {
        if i >= self.tabs.len() {
            return;
        }
        // a tab side by side closes the split (the one left fills the window)
        let mut prefer = None;
        if let Some(s) = self.split
            && (i == s.other || i == self.cur)
        {
            self.split = None;
            if i == self.cur {
                prefer = Some(s.other);
            }
        }
        if i != self.cur {
            self.with_tab(i, |r| r.remember_position());
            self.with_tab(i, |r| r.drop_photo());
            let ids = (self.tabs[i].doc_id, self.tabs[i].opening_id);
            let gone = self.tabs.remove(i);
            for (_, th) in gone.side.thumbs {
                self.to_drop.push(th.image);
            }
            if i < self.cur {
                self.cur -= 1;
            }
            if let Some(s) = &mut self.split
                && s.other > i
            {
                s.other -= 1;
            }
            self.forget_doc(ids.0, ids.1);
            cx.notify();
            return;
        }
        self.remember_position();
        self.positions.save();
        let ids = (self.t.doc_id, self.t.opening_id);
        self.drop_photo();
        if self.tabs.len() == 1 {
            let (fit, zoom) = (self.t.fit, self.t.zoom);
            self.drop_thumbs();
            self.t = TabState::new(fit, zoom, 0, None);
            self.forget_doc(ids.0, ids.1);
            self.after_switch(cx);
            if self.pair.is_some() {
                self.mixed_titles();
                if let Some(key) = self.pair.as_ref().and_then(|p|p.link.order.first_of(true)) {
                    self.offer(crate::mixed::Pick::Select(key),cx);
                }
            }
            return;
        }
        self.drop_thumbs();
        let next = prefer.unwrap_or(if i + 1 < self.tabs.len() { i + 1 } else { i - 1 });
        std::mem::swap(&mut self.t, &mut self.tabs[next]);
        // (the closed tab's state, now in the slot of the tab shown, goes: that slot is a placeholder)
        self.tabs[next] = TabState::new(Fit::Width, 1.0, 0, None);
        self.tabs.remove(i);
        self.cur = if next > i { next - 1 } else { next };
        self.forget_doc(ids.0, ids.1);
        self.after_switch(cx);
    }

    /// Closes a document on the PDF thread and drops its tiles.
    pub(super) fn forget_doc(&mut self, doc_id: u64, opening_id: u64) {
        for id in [doc_id, if opening_id != doc_id { opening_id } else { 0 }] {
            if id != 0 {
                self.worker.close(id);
                self.stale.retain(|k| k.doc != id);
                // (its tiles' failures go with it: the map doesn't grow with each file opened)
                self.failed.retain(|k, _| k.doc != id);
                let keys: Vec<TileKey> = self.tiles.keys().filter(|k| k.doc == id).copied().collect();
                for k in keys {
                    if let Some(t) = self.tiles.remove(&k) {
                        self.tile_bytes -= t.bytes;
                        self.to_drop.push(t.image);
                    }
                }
            }
        }
    }

    /// Whether document `id` belongs to an open tab.
    pub(super) fn has_doc(&self, id: u64) -> bool {
        id != 0 && (self.t.doc_id == id || self.tabs.iter().enumerate().any(|(i, t)| i != self.cur && t.doc_id == id))
    }

    /// The tab a message belongs to: by document id (or the id being opened).
    pub(super) fn tab_of(&self, id: u64, opening: bool) -> Option<usize> {
        let m = |t: &TabState| if opening { t.opening_id == id } else { t.doc_id == id };
        if m(&self.t) {
            return Some(self.cur);
        }
        (0..self.tabs.len()).find(|&i| i != self.cur && m(&self.tabs[i]))
    }

    pub(super) fn tab_name(t: &TabState) -> String {
        if let Some(p) = &t.photo {
            return file_name(&p.path);
        }
        match (&t.doc, &t.opening) {
            (Some(d), _) => file_name(&d.path),
            (None, Some(p)) => file_name(p),
            // (waiting for its password, or it couldn't be opened: still named after its file)
            _ => match (&t.password, &t.error) {
                (Some(pw), _) => file_name(&pw.path),
                (None, Some((_, p))) => file_name(p),
                _ => "New tab".into(),
            },
        }
    }
}

/// The PDFium worker and the image cache belong to the window. Do not pass
/// handles between workers. Keep the original until the new worker succeeds.
pub(super) struct Transfer {
    pub(super) ticket: moves::Ticket,
    pub(super) origin: Option<(i32, i32)>,
    pub(super) size: (f32, f32),
}
use crate::ipc::moves;
fn identity(tab: &TabState) -> Option<crate::forms::FileStamp> {
    tab.doc
        .as_ref()
        .and_then(|d| d.stamp)
        .or_else(|| tab.photo.as_ref().and_then(|p| p.stamp))
}

fn movable(tab: &TabState) -> Option<&PathBuf> {
    if tab.dirty || tab.inflight != 0 || tab.saving || tab.opening.is_some() || tab.form_focus.is_some() {
        return None;
    }
    tab.doc.as_ref().map(|d| &d.path).or_else(|| {
        tab.photo
            .as_ref()
            .filter(|p| p.image.is_some() && p.reloading.is_none() && p.error.is_none())
            .map(|p| &p.path)
    })
}

fn shifted(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}

impl Reader {
    fn reorder(&mut self, from: usize, to: usize) {
        let to = to.min(self.tabs.len() - 1);
        let moved = self.tabs.remove(from);
        self.tabs.insert(to, moved);
        self.cur = shifted(self.cur, from, to);
        if let Some(split) = &mut self.split {
            split.other = shifted(split.other, from, to);
        }
    }

    pub(super) fn can_detach(&self) -> bool {
        self.tabs.len() > 1 || self.pair.as_ref().and_then(|p| p.link.order.first_of(true)).is_some()
    }
    pub(super) fn detach_current(&mut self, cx: &mut Context<Self>) {
        self.move_tab(self.cur, 0, usize::MAX, (0, 0), cx);
    }

    pub(super) fn move_tab(&mut self, from: usize, owner: isize, to: usize, point: (i32, i32), cx: &mut Context<Self>) {
        if from >= self.tabs.len()
            || self.clean_controls_blocked()
            || self.chrome.transfer.is_some()
            || self.chrome.outgoing.is_some()
        {
            return;
        }
        if owner == self.hwnd {
            self.reorder(from, to);
            cx.notify();
            return;
        }
        if owner == 0 && !self.can_detach() {
            return;
        }
        let saved = self.with_tab(from, |r| {
            let path = movable(&r.t)?.clone();
            let stamp = identity(&r.t)?;
            r.remember_position();
            let (vw, vh) = r.view_dev();
            let (page, x, fraction) =
                r.t.layout
                    .as_ref()
                    .and_then(|(_, l)| Anchor::at(l, r.t.scroll, vw * 0.5, vh * 0.5))
                    .map(|a| (a.page, a.fx, a.fy))
                    .unwrap_or((r.current_page(), 0.5, 0.5));
            Some((
                r.t.token,
                path,
                stamp,
                moves::View::Page {
                    page,
                    x,
                    fraction,
                    rotation: r.t.rot,
                    zoom: r.t.zoom,
                },
            ))
        });
        let Some((token, path, stamp, view)) = saved else {
            return self.move_failed(cx);
        };
        let Some(pending) = moves::begin(self.hwnd, owner, point, path.clone(), stamp, view) else {
            return self.move_failed(cx);
        };
        self.positions.save();
        if owner == 0 {
            let origin = if point != (0, 0) {
                Some((point.0 - 60, point.1 - 16))
            } else {
                clean::paper_window::client_rect(windows::Win32::Foundation::HWND(self.hwnd as *mut _))
                    .map(|r| (r.left + 32, r.top + 32))
            };
            let transfer = Transfer {
                ticket: pending.ticket.clone(),
                origin,
                size: self.win,
            };
            cx.defer(move |cx| instances::open_at(Some(path), None, Some(transfer), cx));
        }
        self.chrome.outgoing = Some(pending);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(20)).await;
                if this.update(cx, |r, cx| r.poll_move(token, cx)).unwrap_or(true) {
                    break;
                }
            }
        })
        .detach();
    }
    pub(super) fn move_failed(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &self.pair
            && p.link.turn.phase == crate::mixed::Phase::Away
        {
            p.link.send(crate::mixed::Message::MoveFailed);
        } else {
            self.show_toast("Finish editing and save changes before moving the tab.".into(), cx);
        }
    }
    fn poll_move(&mut self, token: usize, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.chrome.outgoing.as_ref() else {
            return true;
        };
        let Some(ok) = p.result() else { return false };
        let Some(p) = self.chrome.outgoing.take() else {
            return true;
        };
        let Some(i) = (0..self.tabs.len()).find(|&i| self.slot(i).token == token) else {
            return true;
        };
        let tab = self.slot(i);
        if !ok
            || movable(tab) != Some(&p.ticket.path)
            || identity(tab) != Some(p.ticket.stamp)
            || self.clean_controls_blocked()
        {
            self.move_failed(cx);
            return true;
        }
        if let Some(pair) = &mut self.pair {
            let key = crate::mixed::Key::Page(token);
            pair.link.order.forget(key);
            pair.link.send(crate::mixed::Message::Removed(key));
        }
        if self.tabs.len() == 1 && self.pair.as_ref().and_then(|p| p.link.order.first_of(true)).is_none() {
            self.close_window_pending = true;
        } else {
            self.close_tab(i, cx);
        }
        cx.notify();
        true
    }

    pub(super) fn receive_tab(&mut self, t: moves::Ticket, cx: &mut Context<Self>) {
        if !t.valid()
            || self.print_only
            || self.clean_controls_blocked()
            || self.chrome.transfer.is_some()
            || self.chrome.outgoing.is_some()
            || self.close_window_pending
            || self.close_later.is_some()
        {
            return t.refuse();
        }
        if t.text() {
            self.offer(crate::mixed::Pick::Import(Box::new(t)), cx);
            return;
        }
        if (0..self.tabs.len()).any(|i| {
            let tab = self.slot(i);
            identity(tab).is_some_and(|s| s.same_file(t.stamp)) || tab.opening.as_ref() == Some(&t.path)
        }) {
            return t.refuse();
        }
        self.open_tab(t.path.clone(), cx);
        if let Some((_, from)) = self.mixed_titles()
            && let Some(p) = &mut self.pair
        {
            p.link.order.move_to(from, t.to);
        } else {
            self.reorder(self.cur, t.to);
        }
        self.chrome.transfer = Some(Transfer {
            ticket: t,
            origin: None,
            size: self.win,
        });
        cx.notify();
    }
    pub(super) fn finish_transfer(&mut self, cx: &mut Context<Self>) {
        if self.chrome.transfer.is_none()
            || self.t.opening.is_some()
            || self
                .t
                .photo
                .as_ref()
                .is_some_and(|p| p.image.is_none() && p.error.is_none())
        {
            return;
        }
        let Some(transfer) = self.chrome.transfer.take() else {
            return;
        };
        let t = &transfer.ticket;
        if movable(&self.t) != Some(&t.path) || identity(&self.t) != Some(t.stamp) || !t.accept() {
            t.refuse();
            return;
        }
        if let moves::View::Page {
            page,
            x,
            fraction,
            rotation,
            zoom,
        } = t.view
        {
            self.t.rot = rotation % 4;
            self.t.zoom = zoom;
            self.t.fit = Fit::Free;
            self.t.arrival = Some((page, x, fraction));
            self.t.anchor = None;
            self.t.layout = None;
            self.t.target = None;
            self.t.restore = self.t.doc.as_ref().map(|_| (page, fraction));
            if let Some(photo) = self.t.photo.as_mut() {
                photo.clean_zoom = Some(zoom);
            }
            self.wanted.clear();
            cx.notify();
        }
    }
}

#[test]
fn reorder_keeps_the_active_slot_and_companion_attached() {
    for from in 0..5 {
        for to in 0..5 {
            let mut slots = [0, 1, 2, 3, 4].to_vec();
            let moved = slots.remove(from);
            slots.insert(to, moved);
            for original in 0..5 {
                assert_eq!(slots[shifted(original, from, to)], original);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_positions_round_trip() {
        // a short page among letter pages, at two zooms (as two documents side by side would be)
        let pts = [(612.0, 792.0), (612.0, 792.0), (300.0, 400.0), (612.0, 792.0)];
        for zoom in [0.5f32, 1.3] {
            let l = layout::layout(&pts, zoom, 1.5, 900);
            for pos in [0.0, 0.25, 1.0, 1.5, 2.9, 3.0, 3.4] {
                let y = page_y(&l, pos);
                assert!((page_pos(&l, y) - pos).abs() < 0.01, "zoom {zoom} pos {pos}: y {y} -> {}", page_pos(&l, y));
            }
            // above the first page and past the end stay in range
            assert_eq!(page_pos(&l, -50.0), 0.0);
            assert!(page_pos(&l, l.height as f64 * 2.0) <= 4.0);
            assert!(page_y(&l, 99.0) <= l.height as f64);
        }
        // the same place in both layouts: page 2's middle lines up whatever the zoom
        let (a, b) = (layout::layout(&pts, 0.5, 1.0, 600), layout::layout(&pts, 1.3, 1.0, 600));
        let pb = page_pos(&b, page_y(&b, page_pos(&a, page_y(&a, 2.5))));
        assert!((pb - 2.5).abs() < 0.01);
        assert_eq!(page_pos(&layout::layout(&[], 1.0, 1.0, 600), 10.0), 0.0);
    }
}
