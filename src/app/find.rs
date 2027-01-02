//! Search navigation and the floating Find bar. The PDF worker owns the text index.
use super::*;
use crate::pdf::{RectsJob, SearchJob};
use crate::search::{self, HitRects, PageHits};
use std::collections::BTreeMap;
use std::ops::{Bound, Range};

/// Text search: the query, the hits found so far (page → (first char, char count)), which one
/// is current, and where the hits on the pages shown lie.
#[derive(Default)]
pub(super) struct Finder {
    pub(super) open: bool,
    pub(super) query: String,
    pub(super) id: u64,
    hits: BTreeMap<u32, PageHits>,
    total: usize,
    ordinal: usize,
    pub(super) progress: (usize, usize),
    pub(super) current: Option<(u32, usize)>,
    pub(super) rects: HashMap<u32, HitRects>,
    asked: HashSet<u32>,
    reveal: bool,
}

impl Finder {
    fn searching(&self) -> bool {
        self.progress.0 < self.progress.1
    }

    /// Pages arrive starting at the current viewport and wrap to the start. Update the
    /// 1-based counter when a result arrives, instead of summing all earlier pages every frame.
    pub(super) fn found(&mut self, page: u32, hits: PageHits) {
        if hits.is_empty() { return; }
        let std::collections::btree_map::Entry::Vacant(slot) = self.hits.entry(page) else { return };
        self.total += hits.len();
        match self.current {
            None => {
                self.current = Some((page, 0));
                self.ordinal = 1;
                self.reveal = true;
            }
            Some((p, _)) if page < p => self.ordinal += hits.len(),
            _ => {}
        }
        slot.insert(hits);
    }

    pub(super) fn measured(&mut self, page: u32, rects: HitRects) {
        if self.asked.remove(&page) {
            self.rects.insert(page, rects);
        }
    }

    /// Keep the selected match measured even if the user scrolls away.
    pub(super) fn trim(&mut self, nearby: &Range<usize>) -> bool {
        let current = self.current.map(|(p, _)| p);
        let keep = |p| current == Some(p) || nearby.contains(&(p as usize));
        if self.rects.len() > nearby.len() + 1 {
            self.rects.retain(|&p, _| keep(p));
        }
        let before = self.asked.len();
        self.asked.retain(|&p| keep(p));
        before != self.asked.len()
    }

    fn step(&mut self, dir: i32) {
        let Some((p, i)) = self.current else { return };
        self.ordinal = if dir > 0 {
            self.ordinal % self.total + 1
        } else if self.ordinal > 1 {
            self.ordinal - 1
        } else {
            self.total
        };
        let here = self.hits.get(&p).map(|v| v.len()).unwrap_or(0);
        self.current = if dir > 0 {
            if i + 1 < here {
                Some((p, i + 1))
            } else {
                self.hits
                    .range((Bound::Excluded(p), Bound::Unbounded))
                    .next()
                    .or_else(|| self.hits.iter().next())
                    .map(|(&q, _)| (q, 0))
            }
        } else if i > 0 {
            Some((p, i - 1))
        } else {
            self.hits.range(..p).next_back().or_else(|| self.hits.iter().next_back()).map(|(&q, v)| (q, v.len() - 1))
        };
        self.reveal = true;
    }
}

impl Reader {
    pub(super) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menus();
        if let Some(rails) = &self.chrome.rails {
            rails.hide();
        }
        self.find_above = false;
        self.t.find.open = true;
        self.find_input.update(cx, |i, cx| i.select_all_text(cx));
        let handle = gpui::Focusable::focus_handle(self.find_input.read(cx), cx);
        window.focus(&handle);
        if !self.t.find.query.is_empty() && self.t.find.hits.is_empty() {
            self.restart_search(cx);
        }
        cx.notify();
    }

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.t.find.open {
            return;
        }
        self.t.find.open = false;
        self.find_above = false;
        self.search_seq += 1;
        self.t.find.id = self.search_seq;
        self.worker.search(self.t.doc_id, None);
        let query = std::mem::take(&mut self.t.find.query);
        self.t.find = Finder { id: self.t.find.id, query, ..Finder::default() };
        window.focus(&self.focus);
        cx.notify();
    }

    /// Starts the search again for the current query (it changed, or another document opened),
    /// from the page on screen on.
    pub(super) fn restart_search(&mut self, cx: &mut Context<Self>) {
        self.search_seq += 1;
        let id = self.search_seq;
        let query = std::mem::take(&mut self.t.find.query);
        let open = self.t.find.open;
        self.t.find = Finder { id, query, open, ..Finder::default() };
        self.find_above = false;
        let folded = search::fold_query(&self.t.find.query);
        if self.background {
            return; // (a tab not shown searches when it is shown again)
        }
        match &self.t.doc {
            Some(doc) if open && !folded.is_empty() => {
                let n = doc.pages.len() as u32;
                let start = (self.current_page() as u32).min(n.saturating_sub(1));
                let order: Vec<u32> = (start..n).chain(0..start).collect();
                self.t.find.progress = (0, order.len());
                self.worker.search(self.t.doc_id, Some(SearchJob { id, doc: self.t.doc_id, query: folded, order, next: 0 }));
            }
            _ => self.worker.search(self.t.doc_id, None),
        }
        cx.notify();
    }

    pub(super) fn find_step(&mut self, dir: i32, window: &mut Window, cx: &mut Context<Self>) {
        if !self.t.find.open {
            self.open_find(window, cx);
            return;
        }
        self.t.find.step(dir);
        cx.notify();
    }

    /// Asks for the hit rectangles of `pages` that have hits, and brings the current hit into
    /// view when it changed. Called while preparing a frame.
    pub(super) fn find_frame(&mut self, l: &Layout, visible: std::ops::Range<usize>, window: &mut Window) {
        if self.t.find.hits.is_empty() {
            return;
        }
        let find = &mut self.t.find;
        let current = find.current.map(|(page, _)| page);
        for page in current.into_iter().chain(visible.map(|p| p as u32)) {
            if let Some(hits) = find.hits.get(&page)
                && !find.rects.contains_key(&page) && find.asked.insert(page)
            {
                self.worker.rects(RectsJob { id: find.id, doc: self.t.doc_id, page, hits: hits.clone() });
            }
        }
        // (once a zoom's glide has landed: a scroll started on the way would be lost)
        let Some((p, i)) = self.t.find.current.filter(|_| self.t.find.reveal && self.page_glide.is_none()) else { return };
        let Some(page) = l.pages.get(p as usize).copied() else { return };
        let (vw, vh) = self.view_dev();
        let margin = (48.0 * self.scale) as f64;
        let bottom = (self.margin_bottom() * self.scale) as f64;
        let base = self.t.target.unwrap_or(self.t.scroll);
        // Find normally sits just above the foot. If a hit near the last
        // page cannot scroll clear of it, dock the field at the opposite edge.
        let (bar_l, bar_t, bar_w, _) = self.find_bar_rect(false);
        let bar = (
            ((bar_l - self.left) * self.scale) as f64,
            ((bar_l + bar_w - self.left) * self.scale) as f64,
            ((bar_t - self.top_h() - 8.) * self.scale).max(0.) as f64,
        );
        let under_bar = |x0: f64, x1: f64, y1: f64, at: (f64, f64)| {
            x1 - at.0 > bar.0 && x0 - at.0 < bar.1 && y1 - at.1 > bar.2
        };
        let to = match self.t.find.rects.get(&p).and_then(|r| r.get(i)).filter(|r| !r.is_empty()) {
            Some(rs) => {
                let rs: Vec<[f32; 4]> = rs.iter().map(|r| rot_rect(self.t.rot, *r)).collect();
                let x0 = rs.iter().map(|r| r[0]).fold(1.0f32, f32::min) as f64 * page.w as f64 + page.x as f64;
                let x1 = rs.iter().map(|r| r[2]).fold(0.0f32, f32::max) as f64 * page.w as f64 + page.x as f64;
                let y0 = rs.iter().map(|r| r[1]).fold(1.0f32, f32::min) as f64 * page.h as f64 + page.y as f64;
                let y1 = rs.iter().map(|r| r[3]).fold(0.0f32, f32::max) as f64 * page.h as f64 + page.y as f64;
                self.t.find.reveal = false;
                let y_ok = y0 >= base.1 + margin && y1 <= base.1 + vh - bottom && !under_bar(x0, x1, y1, base);
                let x_ok = x0 >= base.0 + margin / 2.0 && x1 <= base.0 + vw - margin / 2.0;
                if y_ok && x_ok {
                    self.find_above = false;
                    return;
                }
                let y = if y_ok { base.1 } else { y0 - vh * 0.3 };
                let x = if x_ok { base.0 } else { x0 - vw * 0.3 };
                let to = self.clamp((x, y));
                self.find_above = under_bar(x0, x1, y1, to);
                to
            }
            // not measured yet: go to its page now; the exact spot follows when it's known
            None => {
                // An invisible control character or a page without extractable
                // geometry can still be a match. Stop following it once measured.
                if self.t.find.rects.contains_key(&p) { self.t.find.reveal = false; }
                let top = page.y as f64;
                if top + page.h as f64 > base.1 && top < base.1 + vh {
                    return;
                }
                (base.0, top - (self.margin_top() * self.scale) as f64)
            }
        };
        self.t.target = Some(self.clamp(to));
        window.request_animation_frame();
    }

    fn find_bar_rect(&self, above: bool) -> (f32, f32, f32, f32) {
        let (x, y, w, h) = find_rect(self.view, above, !self.t.find.query.trim().is_empty());
        (x + self.left, y + self.top_h(), w, h)
    }

    pub(super) fn find_bar(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let f = &self.t.find;
        let (count, count_color) = if f.query.trim().is_empty() {
            (String::new(), t.text3)
        } else if f.total == 0 {
            // ("No results" is not an error: quiet, not red)
            (if f.searching() { "…".into() } else { "No results".into() }, t.text3)
        } else {
            (format!("{} / {}{}", f.ordinal, f.total, if f.searching() { "+" } else { "" }), t.text2)
        };
        let has = f.total > 0;
        let narrow = self.view.0 < 328.;
        let (x, top, width, height) = self.find_bar_rect(self.find_above);
        let count_row = narrow && height > 60.0;
        let (button_w, button_h) = if narrow { (24.0, 28.0) } else { (32.0, 32.0) };
        div()
            .id("findbar")
            .occlude()
            .absolute()
            .top(px(top))
            // (over the live pane, two side by side)
            .left(px(x))
            .w(px(width))
            .h(px(height))
            .flex()
            .items_center()
            .gap(px(2.0))
            .pl(px(4.0))
            .pr(px(4.0))
            .when(narrow, |d| d.flex_wrap().justify_center().gap(px(1.0)).px(px(2.0)))
            .rounded(px(crate::theme::tokens::radius::CARD))
            .bg(t.pill)
            .border_1()
            .border_color(t.stroke2)
            .shadow(vec![
                BoxShadow { color: t.shadow2, offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.) },
                BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) },
            ])
            .child(div()
                .relative().flex().items_center().gap(px(6.))
                .min_w_0().h(px(if narrow { 24. } else { 32. })).px(px(8.))
                .when(narrow, |d| d.w_full().flex_none())
                .when(!narrow, |d| d.flex_1().rounded(px(5.)).bg(t.glass_control)
                    .child(icon("search", 16., t.text3)))
                .child(div().flex_1().min_w_0().text_size(px(13.)).line_height(px(20.))
                    .text_color(t.text).child(self.find_input.clone()))
                .when(!narrow, |d| d.child(div().flex_none().max_w(px(100.)).truncate()
                    .font_family(if has { NUM_FONT } else { UI_FONT }).text_size(px(12.))
                    .text_color(count_color).child(count.clone())))
                .child(field_line(self.field_on[0], t)))
            .when(narrow && !count.is_empty(), |d| {
                d.child(div().px(px(3.)).min_w_0().truncate()
                    .when(count_row, |d| d.w_full().flex_none().text_center())
                    .font_family(if has { NUM_FONT } else { UI_FONT }).text_size(px(12.)).text_color(count_color).child(count))
            })
            .child(self.ghost("find-prev", t, button_w, button_h, has, false, "Previous (Shift+Enter)".into(),
                |c| icon("up", 16.0, c).into_any_element(), cx, |this, w, cx| this.find_step(-1, w, cx)))
            .child(self.ghost("find-next", t, button_w, button_h, has, false, "Next (Enter)".into(),
                |c| icon("down", 16.0, c).into_any_element(), cx, |this, w, cx| this.find_step(1, w, cx)))
            // (closing: the red tile, D21)
            .child(self.ghost_close("find-close", t, button_w, button_h, "Close (Esc)".into(), cx, |this, w, cx| this.close_find(w, cx)))
    }
}

/// Geometry in the live pane, independent of the title and foot HWNDs.
fn find_rect((w, h): (f32, f32), above: bool, query: bool) -> (f32, f32, f32, f32) {
    let narrow = w < 328.;
    let inset = if narrow { 4. } else { 8. };
    let width = (w - 2. * inset).clamp(1., 440.);
    let height = if narrow && width < 130. && query { 76. } else if narrow { 58. } else { 40. };
    let y = if above { inset } else { (h - height - inset).max(0.) };
    (((w - width) / 2.).round().max(0.), y, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_clears_the_last_hit_without_moving_the_pane() {
        assert_eq!(super::find_rect((660., 600.), false, true), (110., 552., 440., 40.));
        assert_eq!(super::find_rect((660., 600.), true, true), (110., 8., 440., 40.));
        assert_eq!(super::find_rect((260., 150.), false, true), (4., 88., 252., 58.));
    }

    #[test]
    fn navigating_while_results_arrive_keeps_the_correct_number() {
        let mut f = Finder::default();
        let matches = |n| Arc::new(vec![(10, 1); n]);
        f.found(50, matches(2));
        f.step(1);
        assert_eq!((f.ordinal, f.total), (2, 2));
        f.found(80, matches(1));
        f.found(10, matches(3));
        f.found(10, matches(3));
        assert_eq!((f.current, f.ordinal, f.total), (Some((50, 1)), 5, 6));
        for dir in [1, 1, -1, -1, 1, 1, 1] {
            f.step(dir);
            let (p, i) = f.current.unwrap();
            assert_eq!(f.ordinal, f.hits.range(..p).map(|(_, h)| h.len()).sum::<usize>() + i + 1);
        }
    }

    #[test]
    fn long_scroll_keeps_navigation_but_retires_unneeded_boxes_and_requests() {
        let mut f = Finder::default();
        for page in 0..300 {
            f.found(page, Arc::new(vec![(1, 2)]));
            f.asked.insert(page);
            if page != 1 { f.measured(page, HitRects::default()); }
        }
        assert!(f.trim(&(280..298)));
        f.measured(1, HitRects::default()); // stale answer
        assert_eq!(f.rects.len(), 19);
        assert!(f.rects.contains_key(&0));
        assert!(!f.rects.contains_key(&1));
        assert!(f.asked.insert(1));
        f.step(1);
        assert_eq!((f.current, f.total), (Some((1, 0)), 300));
    }
}
