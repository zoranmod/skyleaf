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
        self.find_left = false;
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
        // the find bar over the top right of the view: a hit under it is not seen
        let (bar_l, bar_t, bar_w, bar_h) = self.find_bar_rect(false);
        let bar = (
            ((bar_l - self.left) * self.scale) as f64,
            ((bar_l + bar_w - self.left) * self.scale) as f64,
            ((bar_t + bar_h - self.top_h() + 8.0) * self.scale).max(0.0) as f64,
        );
        let under_bar = |x0: f64, x1: f64, y0: f64, at: (f64, f64)| x1 - at.0 > bar.0 && x0 - at.0 < bar.1 && y0 - at.1 < bar.2;
        let to = match self.t.find.rects.get(&p).and_then(|r| r.get(i)).filter(|r| !r.is_empty()) {
            Some(rs) => {
                let rs: Vec<[f32; 4]> = rs.iter().map(|r| rot_rect(self.t.rot, *r)).collect();
                let x0 = rs.iter().map(|r| r[0]).fold(1.0f32, f32::min) as f64 * page.w as f64 + page.x as f64;
                let x1 = rs.iter().map(|r| r[2]).fold(0.0f32, f32::max) as f64 * page.w as f64 + page.x as f64;
                let y0 = rs.iter().map(|r| r[1]).fold(1.0f32, f32::min) as f64 * page.h as f64 + page.y as f64;
                let y1 = rs.iter().map(|r| r[3]).fold(0.0f32, f32::max) as f64 * page.h as f64 + page.y as f64;
                self.t.find.reveal = false;
                let y_ok = y0 >= base.1 + margin && y1 <= base.1 + vh - bottom && !under_bar(x0, x1, y0, base);
                let x_ok = x0 >= base.0 + margin / 2.0 && x1 <= base.0 + vw - margin / 2.0;
                if y_ok && x_ok {
                    self.find_left = false;
                    return;
                }
                let y = if y_ok { base.1 } else { y0 - vh * 0.3 };
                let x = if x_ok { base.0 } else { x0 - vw * 0.3 };
                // (at the top of the document there is no scrolling it out from under the bar:
                // the bar moves to the left instead)
                let to = self.clamp((x, y));
                self.find_left = under_bar(x0, x1, y0, to);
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

    /// The find bar's place in the window (left, top, width, height); `left` when a hit at the
    /// top of the document would be under it on the right.
    fn find_bar_rect(&self, left: bool) -> (f32, f32, f32, f32) {
        let narrow = self.clean && self.grip_button_rows() > 0;
        let margin = if narrow { 4.0 } else { 24.0 };
        let width = (self.view.0 - 2.0 * margin).clamp(1.0, 360.0);
        let width = if narrow { width } else { width.max(200.0) };
        let count_row = narrow && width < 130.0 && !self.t.find.query.trim().is_empty();
        let height = if count_row { 76.0 } else if narrow { 58.0 } else { 40.0 };
        let top = if self.clean {
            if !self.settings.clean_toolbar || (narrow && self.win.1 < self.grip_bottom() + height + 12.0) {
                4.0
            } else {
                self.grip_bottom() + 8.0
            }
        } else {
            self.top_h() + 8.0
        };
        let x = if left { self.left + margin } else { self.left + self.view.0 - margin - width };
        (x, top, width, height)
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
        let narrow = self.clean && self.grip_button_rows() > 0;
        let (x, top, width, height) = self.find_bar_rect(self.find_left);
        let count_row = narrow && height > 60.0;
        let (button_w, button_h) = if narrow { (20.0, 28.0) } else { (32.0, 32.0) };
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
            .pl(px(10.0))
            .pr(px(4.0))
            .when(narrow, |d| d.flex_wrap().justify_center().gap(px(1.0)).px(px(2.0)))
            .rounded(px(crate::theme::tokens::radius::WINDOW))
            .bg(t.pill)
            .border_1()
            .border_color(t.stroke2)
            .shadow(vec![
                BoxShadow { color: t.shadow2, offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.) },
                BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) },
            ])
            .when(!narrow, |d| d.child(icon("search", 16.0, t.text3)))
            // (the bar is the field: its underline while it has the keyboard)
            .child(div().absolute().left(px(12.0)).right(px(12.0)).bottom_0().h(px(2.0)).when(self.field_on[0], |d| d.bg(t.lit)))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .when(!narrow, |d| d.ml(px(6.0)).flex_1())
                    .when(narrow, |d| d.w_full().flex_none().h(px(24.0)).px(px(3.0)))
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(t.text)
                    .child(self.find_input.clone()),
            )
            .when(!narrow || !count.is_empty(), |d| {
                d.child(div().px(px(if narrow { 1.0 } else { 6.0 })).min_w_0().truncate()
                    .when(count_row, |d| d.w_full().flex_none().text_center())
                    .font_family(if has { NUM_FONT } else { UI_FONT }).text_size(px(12.0)).text_color(count_color).child(count))
            })
            .when(!narrow, |d| d.child(div().w(px(1.0)).h(px(16.0)).mx(px(2.0)).flex_none().bg(t.stroke2)))
            .child(self.ghost("find-prev", t, button_w, button_h, has, false, "Previous (Shift+Enter)".into(),
                |c| icon("up", 16.0, c).into_any_element(), cx, |this, w, cx| this.find_step(-1, w, cx)))
            .child(self.ghost("find-next", t, button_w, button_h, has, false, "Next (Enter)".into(),
                |c| icon("down", 16.0, c).into_any_element(), cx, |this, w, cx| this.find_step(1, w, cx)))
            // (closing: the red tile, D21)
            .child(self.ghost_close("find-close", t, button_w, button_h, "Close (Esc)".into(), cx, |this, w, cx| this.close_find(w, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
