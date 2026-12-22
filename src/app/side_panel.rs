//! The panel with small pages and the outline.

use super::*;

pub(super) const SIDE_W: f32 = 168.0;
/// One small page in the panel: the box it fits in, and the row it takes.
const THUMB_BOX: (f32, f32) = (112.0, 140.0);
const THUMB_ROW: f32 = 172.0;
const TOC_ROW: f32 = 30.0;
/// The panel slides away this long after the last scroll (unless the pointer is on it).
const HIDE_AFTER: Duration = Duration::from_millis(1400);

/// A page's thumbnail and its number on one plate (Preview's shape): the page shown has the
/// quiet in-use tile under both, 6 px beyond the thumbnail, and the row under the pointer the
/// hover tile (Sky design D21).
fn page_plate(t: &Theme, here: bool, (w, h): (f32, f32), (paper, stroke): (Hsla, Hsla), image: Option<Arc<RenderImage>>, number: usize) -> Div {
    let tile = t.hover_tile(false, false);
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(4.0))
        .px(px(6.0))
        .pt(px(6.0))
        .pb(px(3.0))
        .rounded(px(crate::theme::tokens::radius::CARD))
        .when(here, |d| t.in_use_tile().on(d))
        .when(!here, |d| d.group_hover(ROW_GROUP, move |s| tile.on(s)))
        .child(
            div()
                .w(px(w))
                .h(px(h))
                .flex_none()
                .bg(paper)
                .rounded(px(crate::theme::tokens::radius::MENU_ITEM))
                .overflow_hidden()
                .when(!here, |d| d.border_1().border_color(stroke))
                .when_some(image, |d, im| d.child(img(im).size_full())),
        )
        .child(
            div()
                .font_family(NUM_FONT)
                .text_size(px(11.0))
                .text_color(if here { t.text } else { t.text3 })
                .child(number.to_string()),
        )
}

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
        let (show, hide) = if self.clean { (0.17, 0.16) } else { (0.20, 0.26) };
        s.t = if s.target > s.t { (s.t + dt / show).min(s.target) } else { (s.t - dt / hide).max(s.target) };
        window.request_animation_frame();
    }

    /// The size a page is drawn at in the panel (logical pixels).
    fn thumb_size(&self, page: usize) -> (f32, f32) {
        let (w, h) = self.t.doc.as_ref().and_then(|d| d.pages.get(page).copied()).unwrap_or((612.0, 792.0));
        let (w, h) = if self.t.rot % 2 == 1 { (h, w) } else { (w, h) };
        let k = (THUMB_BOX.0 / w).min(THUMB_BOX.1 / h);
        ((w * k).round().max(8.0), (h * k).round().max(8.0))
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

    /// The rows the panel's page list shows: asks for the small pages it lacks.
    fn thumb_rows(&mut self, range: std::ops::Range<usize>, t: &Theme, scale: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let current = self.current_page();
        let look = self.look();
        let paper = self.paper_color();
        let mut missing = vec![];
        let rows: Vec<AnyElement> = range
            .clone()
            .map(|i| {
                let (w, h) = self.thumb_size(i);
                let (dw, dh) = ((w * scale).round() as i32, (h * scale).round() as i32);
                let image = self.thumbnail_image(i, (dw, dh), look, &mut missing);
                let here = i == current;
                let stroke = t.stroke2;
                div()
                    .id(("thumb", i))
                    .h(px(THUMB_ROW))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .group(ROW_GROUP)
                    .child(page_plate(t, here, (w, h), (paper, stroke), image, i + 1))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.go_to_page(i, cx)))
                    .into_any_element()
            })
            .collect();
        // a few rows beyond the view too, so scrolling the list shows pages at once
        let n = self.t.doc.as_ref().map(|d| d.pages.len()).unwrap_or(0);
        for i in range.end..(range.end + 3).min(n) {
            let (w, h) = self.thumb_size(i);
            let (dw, dh) = ((w * scale).round() as i32, (h * scale).round() as i32);
            if !self.t.side.thumbs.get(&(i as u32)).is_some_and(|th| th.w == dw && th.h == dh && th.look == look) {
                missing.push((self.t.doc_id, i as u32, dw, dh, look));
            }
        }
        self.request_thumbnails(missing);
        rows
    }

    /// The outline entry the reader is in: the last one starting at or before the current page.
    pub(super) fn current_section(&self) -> Option<usize> {
        let items = self.t.side.outline.as_ref()?;
        let page = self.current_page() as u32;
        items.iter().rposition(|it| matches!(it.target, Some(Target::Page { page: p, .. }) if p <= page))
    }

    fn toc_rows(&mut self, range: std::ops::Range<usize>, t: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(items) = self.t.side.outline.clone() else { return vec![] };
        let here = self.current_section();
        range
            .filter_map(|i| items.get(i).map(|it| (i, it.clone())))
            .map(|(i, it)| {
                let current = here == Some(i);
                let tile = t.hover_tile(false, false);
                let target = it.target.clone();
                div()
                    .id(("toc", i))
                    .h(px(TOC_ROW))
                    .w_full()
                    .flex()
                    .items_center()
                    .pl(px(10.0 + it.depth as f32 * 12.0))
                    .pr(px(8.0))
                    .rounded(px(crate::theme::tokens::radius::CONTROL))
                    .text_size(px(12.5))
                    .text_color(if current { t.text } else { t.text2 })
                    .when(current, |d| t.in_use_tile().on(d).font_weight(FontWeight::SEMIBOLD))
                    .when(!current, move |d| d.hover(move |s| tile.on(s)))
                    .child(div().min_w_0().truncate().child(it.title.clone()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(tg) = target.clone() {
                            this.follow(tg, cx);
                        }
                    }))
                    .into_any_element()
            })
            .collect()
    }

    pub(super) fn side_panel(&mut self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        if self.clean {
            return self.clean_thumbnail_strip(t, self.scale, self.view, false, cx);
        }
        if self.t.photo.is_some() {
            let w = thumbnail_strip::WIDTH.min(self.view.0).max(1.0);
            let (top, height) = self.strip_vertical(w, self.view.1);
            let bd = self.panel_glass("photos", (self.left, self.top_h() + top, w, height), t);
            let strip = self.clean_thumbnail_strip(t, self.scale, (w, height), true, cx);
            return glass_box(bd.as_ref(), t, theme::tokens::radius::WINDOW, self.scale)
                .id("photo-panel").absolute().left_0().top(px(top)).w(px(w)).h(px(height))
                .opacity(self.t.side.t)
                .on_hover(cx.listener(|r, hover: &bool, _, cx| r.side_hover(*hover, cx)))
                .child(strip).into_any_element();
        }
        let scale = self.scale;
        let e = 1.0 - (1.0 - self.t.side.t).powi(3); // ease-out
        let x = 12.0 - (1.0 - e) * (SIDE_W + 24.0);
        let pages = self.t.doc.as_ref().map(|d| d.pages.len()).unwrap_or(0);
        let has_toc = self.t.side.outline.as_ref().is_some_and(|o| !o.is_empty());
        let contents = self.t.side.contents && has_toc;
        let toc_len = self.t.side.outline.as_ref().map(|o| o.len()).unwrap_or(0);
        // keep the current page (or section) in the middle of the list while reading
        let current = self.current_page();
        if !self.t.side.hovered && self.t.side.followed != Some((current, contents)) {
            self.t.side.followed = Some((current, contents));
            if contents {
                if let Some(s) = self.current_section() {
                    self.t.side.toc.scroll_to_item(s, ScrollStrategy::Center);
                }
            } else {
                self.t.side.pages.scroll_to_item(current, ScrollStrategy::Center);
            }
        }
        // (a segmented choice: the chosen segment white on `fill`, D22; the other lit by the hover tile)
        let tab = |id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>| {
            let (tile, fill) = (t.hover_tile(false, true), t.fill);
            div()
                .id(id)
                .flex_1()
                .h(px(26.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(crate::theme::tokens::radius::CONTROL))
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if on { t.fill_text } else { t.text2 })
                .when(on, move |d| d.bg(fill))
                .when(!on, move |d| d.hover(move |s| tile.on(s)))
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.t.side.contents = id == "tab-toc";
                    this.t.side.followed = None;
                    cx.notify();
                }))
        };
        let theme = t.clone();
        let theme2 = t.clone();
        let bottom = if self.view.0 >= 2.0 * (SIDE_W + 24.0) + 380.0 { 12.0 } else { 72.0 };
        // (on the family's drawn glass, D13: taken where it comes to rest, once, as it starts to
        // slide in; it slides with the panel)
        let bd = self.panel_glass("side", (self.left + 12.0, self.top_h() + 12.0, SIDE_W, (self.view.1 - 12.0 - bottom).max(1.0)), t);
        glass_box(bd.as_ref(), t, crate::theme::tokens::radius::WINDOW, self.scale)
            .id("side")
            .occlude()
            .absolute()
            // as far from the bottom as from the top; above the size bar only where they'd meet
            .top(px(12.0))
            .bottom(px(bottom))
            .left(px(x))
            .w(px(SIDE_W))
            .opacity(e)
            .flex()
            .flex_col()
            .p(px(6.0))
            .gap(px(4.0))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| this.side_hover(*hovered, cx)))
            .when(has_toc, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(px(2.0))
                        .p(px(2.0))
                        .rounded(px(crate::theme::tokens::radius::CARD))
                        .bg(t.hover)
                        .child(tab("tab-pages", "Pages", !contents, cx))
                        .child(tab("tab-toc", "Contents", contents, cx)),
                )
            })
            .child(
                div().flex_1().min_h_0().child(if contents {
                    uniform_list("toc", toc_len, cx.processor(move |this, range, _, cx| this.toc_rows(range, &theme2, cx)))
                        .track_scroll(self.t.side.toc.clone())
                        .size_full()
                        .into_any_element()
                } else {
                    uniform_list("pages", pages, cx.processor(move |this, range, _, cx| this.thumb_rows(range, &theme, scale, cx)))
                        .track_scroll(self.t.side.pages.clone())
                        .size_full()
                        .into_any_element()
                }),
            )
            .into_any_element()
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
