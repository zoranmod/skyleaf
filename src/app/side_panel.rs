//! The panel with small pages and the outline.

use super::*;

/// The panel slides away this long after the last scroll (unless the pointer is on it).
const HIDE_AFTER: Duration = Duration::from_millis(1400);

impl Reader {
    pub(super) fn hide_side(&mut self) {
        self.side_timer = None;
        if let Some(p) = &mut self.t.photo && p.thumbs.cancel() && let Some(w) = &self.photo_worker {
            w.thumbnails(self.t.doc_id, Vec::new(), 0);
        }
        let side = &mut self.t.side;
        side.target = 0.0;
        side.t = 0.0;
        side.hovered = false;
        side.held = false;
        side.last_step = None;
    }

    pub(super) fn sidebar_pref(&self) -> crate::settings::Sidebar {
        if self.t.photo.is_some() { self.settings.image_side } else { self.settings.pdf_side }
    }

    pub(super) fn sidebar_open(&self) -> bool {
        self.sidebar_open[usize::from(self.t.photo.is_some())]
    }

    pub(super) fn set_sidebar_pref(&mut self, images: bool, new: crate::settings::Sidebar) {
        let current = if images { &mut self.settings.image_side } else { &mut self.settings.pdf_side };
        let old = std::mem::replace(current, new);
        self.sidebar_changed(images, old);
    }

    pub(super) fn sidebar_changed(&mut self, images: bool, old: crate::settings::Sidebar) {
        let new = if images { self.settings.image_side } else { self.settings.pdf_side };
        if old == new { return; }
        if !new.enabled {
            self.sidebar_open[usize::from(images)] = false;
        }
        if self.t.photo.is_some() == images && (!new.enabled || (!new.edge && !self.sidebar_docked())) {
            self.hide_side();
        }
        if !new.enabled {
            if !images { self.worker.thumbs(vec![]); }
            for i in 0..self.tabs.len() {
                self.with_tab(i, |r| {
                    if r.t.photo.is_some() != images { return; }
                    r.drop_thumbs();
                    if let Some(p) = &mut r.t.photo {
                        if p.thumbs.cancel() && let Some(w) = &r.photo_worker {
                            w.thumbnails(r.t.doc_id, Vec::new(), 0);
                        }
                        p.thumbs.clear(&mut r.to_drop);
                    }
                    r.t.side.sheets = None;
                });
            }
        }
    }

    /// Brings the side panel in (or keeps it) and starts the countdown to hiding it.
    pub(super) fn poke_side(&mut self, cx: &mut Context<Self>) {
        if !self.sidebar_pref().enabled { return; }
        if let Some(photo) = &self.t.photo {
            if photo.folder.len() < 2 { return }
        } else {
            let Some(doc) = &self.t.doc else { return };
            if !self.t.side.outline_asked {
                self.t.side.outline_asked = true;
                self.worker.outline(self.t.doc_id);
            }
            if doc.pages.len() < 2 && self.t.side.outline.as_ref().is_none_or(|o| o.is_empty()) { return }
        }
        self.t.side.poked = Instant::now();
        if self.t.side.target < 1.0 {
            self.t.side.target = 1.0;
            cx.notify();
        }
        if self.side_timer.is_none() && !self.t.side.hovered && !self.t.side.held {
            self.side_timer = Some(cx.spawn(async move |this, cx| {
                let mut wait = HIDE_AFTER;
                loop {
                    cx.background_executor().timer(wait).await;
                    let next = this.update(cx, |r, cx| {
                        let remaining = HIDE_AFTER.saturating_sub(r.t.side.poked.elapsed());
                        if !remaining.is_zero() {
                            return Some(remaining);
                        }
                        if r.drag.is_some() {
                            return Some(Duration::from_millis(250));
                        }
                        r.t.side.target = 0.0;
                        r.side_timer = None;
                        cx.notify();
                        None
                    });
                    let Ok(Some(next)) = next else { break };
                    wait = next;
                }
            }));
        }
    }

    pub(super) fn side_hover(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if !self.sidebar_pref().enabled { return }
        self.t.side.hovered = hovered;
        if hovered {
            self.side_timer = None;
            self.t.side.target = 1.0;
        } else {
            self.poke_side(cx);
        }
        cx.notify();
    }

    /// Moves the panel toward where it is heading: in with ease-out over ~0.2 s, away a little
    /// slower. Costs nothing while it rests.
    pub(super) fn step_side(&mut self, window: &mut Window) {
        let s = &mut self.t.side;
        if s.t == s.target {
            s.last_step = None;
            return;
        }
        let now = Instant::now();
        let dt = s.last_step.map(|l| (now - l).as_secs_f32()).unwrap_or(1.0 / 60.0).clamp(0.001, 0.05);
        s.last_step = Some(now);
        let (show, hide) = (0.12, 0.20);
        s.t = if s.target > s.t { (s.t + dt / show).min(s.target) } else { (s.t - dt / hide).max(s.target) };
        window.request_animation_frame();
    }

    pub(super) fn thumbnail_image(&mut self, page: usize, dimensions: (i32, i32), look: u8, missing: &mut Vec<ThumbnailRequest>) -> Option<Arc<RenderImage>> {
        let (w, h) = dimensions;
        match self.t.side.thumbs.get_mut(&(page as u32)) {
            Some(th) if th.w == w && th.h == h && th.look == look => {
                th.used = self.frame;
                Some(th.image.clone())
            }
            _ => {
                missing.push((self.t.doc_id, page as u32, w, h, look));
                None
            }
        }
    }

    pub(super) fn request_thumbnails(&mut self, missing: Vec<ThumbnailRequest>) {
        if let Some(list) = self.t.side.thumbnail_requests(missing) {
            self.worker.thumbs(list);
        }
    }

    /// The outline entry the reader is in: the last one starting at or before the current page.
    pub(super) fn current_section(&self) -> Option<usize> {
        let items = self.t.side.outline.as_ref()?;
        let page = self.current_page() as u32;
        items.iter().rposition(|it| matches!(it.target, Some(Target::Page { page: p, .. }) if p <= page))
    }

    /// The same strip in a bounded panel when there is no outside space.
    /// Keep the list's request ownership in sync with the actual host.
    pub(super) fn side_panel(&mut self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let w = thumbnail_strip::WIDTH.min(self.view.0).max(1.);
        let (top, height) = self.strip_vertical(w, self.view.1);
        let bd = self.panel_glass("thumbnails", (self.left, self.top_h() + top, w, height), t);
        let strip = self.thumbnail_strip(t, self.scale, (w, height), false, cx);
        glass_box(bd.as_ref(), t, theme::tokens::radius::WINDOW, self.scale)
            .id("thumbnail-panel").absolute().left_0().top(px(top)).w(px(w)).h(px(height))
            .opacity(self.t.side.t)
            .on_hover(cx.listener(|r, hover: &bool, _, cx| r.side_hover(*hover, cx)))
            .child(strip).into_any_element()
    }

    /// Frees small pages beyond MAX_THUMBS, the least recently shown first.
    pub(super) fn evict_thumbs(&mut self, window: &mut Window, cx: &mut App) {
        if self.t.side.thumbs.len() <= MAX_THUMBS {
            return;
        }
        let mut old: Vec<(u64, u32)> = self.t.side.thumbs.iter().map(|(p, th)| (th.used, *p)).collect();
        old.sort_unstable();
        for (_, p) in old.into_iter().take(self.t.side.thumbs.len() - MAX_THUMBS) {
            if let Some(th) = self.t.side.thumbs.remove(&p) {
                if self.flown_out() {
                    cx.drop_image(th.image, Some(window));
                } else {
                    let _ = window.drop_image(th.image);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_thumbnail_retries_once_and_recovers_when_scrolled_back() {
        let mut side = Side::new();
        let item = (7, 2, 128, 140, 0);
        assert_eq!(side.thumbnail_requests(vec![item]), Some(vec![item]));
        assert_eq!(side.thumbnail_requests(vec![item]), None);
        side.thumbnail_failed(item);
        assert_eq!(side.thumbnail_requests(vec![item]), Some(vec![item]));
        side.thumbnail_failed(item);
        assert_eq!(side.thumbnail_requests(vec![item]), None);
        side.thumbnail_requests(vec![]);
        assert_eq!(side.thumbnail_requests(vec![item]), Some(vec![item]));
    }
}
