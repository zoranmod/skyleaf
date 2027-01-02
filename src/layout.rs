//! Where the pages go, in whole device pixels (so every page and tile sits exactly on the screen's
//! pixel grid and is shown 1:1, never stretched), how big they are at a zoom, and how they are cut
//! into tiles. Pure maths, no GPUI: tested below.

use std::ops::Range;

/// Logical pixels per PDF point at 100 % (a point is 1/72 inch, a logical pixel 1/96 inch).
pub const PT_TO_PX: f32 = 96.0 / 72.0;
/// Space between pages in logical pixels. With external controls the first
/// and last page reach the sheet edges. Keep the gap between consecutive pages.
pub const GAP: f32 = 12.0;
pub const SIDE: f32 = 0.0;
pub const TOP: f32 = 0.0;
pub const BOTTOM: f32 = 0.0;
/// Space between consecutive sheets in clean view, in logical pixels.
pub const TIGHT_GAP: f32 = 8.0;
/// Largest tile side in device pixels.
pub const TILE: i32 = 1024;

pub const MIN_ZOOM: f32 = 0.1;
pub const MAX_ZOOM: f32 = 8.0;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageBox {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub pages: Vec<PageBox>,
    pub width: i32,
    pub height: i32,
}

pub fn page_px(pt: (f32, f32), zoom: f32, scale: f32) -> (i32, i32) {
    let k = zoom * PT_TO_PX * scale;
    (((pt.0 * k).round() as i32).max(1), ((pt.1 * k).round() as i32).max(1))
}

fn dev(v: f32, scale: f32) -> i32 {
    (v * scale).round() as i32
}

/// Pages one under another, each centred; `view_w` is the viewport's width in device pixels.
#[cfg(test)]
pub fn layout(pts: &[(f32, f32)], zoom: f32, scale: f32, view_w: i32) -> Layout {
    column(pts, false, pts.iter().map(|p| p.0).fold(0., f32::max), zoom, scale, view_w)
}

/// Use the dimensions recorded at open time. Only the final page boxes need storage.
pub fn column(pts: &[(f32, f32)], rotated: bool, widest_pt: f32, zoom: f32, scale: f32, view_w: i32) -> Layout {
    let (gap, side, top, bottom) = (dev(GAP, scale), dev(SIDE, scale), dev(TOP, scale), dev(BOTTOM, scale));
    let widest = if pts.is_empty() { 0 } else { page_px((widest_pt, 0.), zoom, scale).0 };
    let width = (widest + 2 * side).max(view_w);
    let mut y = top;
    let mut pages = Vec::with_capacity(pts.len());
    for &(pw, ph) in pts {
        let (w, h) = page_px(if rotated { (ph, pw) } else { (pw, ph) }, zoom, scale);
        pages.push(PageBox { x: (width - w) / 2, y, w, h });
        y = y.saturating_add(h).saturating_add(gap);
    }
    let height = if pages.is_empty() { 0 } else { y.saturating_sub(gap).saturating_add(bottom) };
    Layout { pages, width, height }
}

/// A continuous column at the client width. Only the gap between sheets depends on DPI.
pub fn paper_layout(pts: &[(f32, f32)], rotated: bool, paper_w: i32, scale: f32) -> Layout {
    let paper_w = paper_w.max(1);
    let max_height = 1_i64 << 30;
    let gap = i64::from(dev(TIGHT_GAP, scale)).min((max_height / pts.len().max(1) as i64 - 1).max(0)) as i32;
    let mut y = 0i32;
    let pages = pts.iter().enumerate().map(|(i, &(w, h))| {
        if i > 0 { y += gap; }
        let (w, h) = if rotated { (h, w) } else { (w, h) };
        // Leave a gap and at least one row for every remaining sheet of an extreme document.
        let room = max_height - i64::from(y) - (pts.len() - i - 1) as i64 * (i64::from(gap) + 1);
        let h = ((paper_w as f64 * h as f64 / w.max(0.01) as f64).round() as i32).clamp(1, room.max(1) as i32);
        let page = PageBox { x: 0, y, w: paper_w, h };
        y = y.saturating_add(h);
        page
    }).collect();
    Layout { pages, width: paper_w, height: y }
}

/// The largest zoom at which a document with pages `total_h` points tall in all stays well within
/// i32 device pixels (a very long document at a deep zoom would otherwise overflow).
pub fn max_zoom_for(total_h: f32, pages: usize, scale: f32) -> f32 {
    let room = (1u64 << 30) as f32 - pages as f32 * (GAP + 2.0) * scale - (TOP + BOTTOM) * scale;
    (room / (total_h * PT_TO_PX * scale).max(1.0)).clamp(MIN_ZOOM, MAX_ZOOM)
}

/// The zoom at which the widest page fills the viewport's width (logical pixels).
pub fn fit_width(pts: &[(f32, f32)], view_w: f32) -> f32 {
    let widest = pts.iter().map(|p| p.0).fold(1.0, f32::max);
    ((view_w - 2.0 * SIDE) / (widest * PT_TO_PX)).clamp(MIN_ZOOM, MAX_ZOOM)
}

/// The zoom at which one whole page fits in the viewport.
pub fn fit_page(pt: (f32, f32), view_w: f32, view_h: f32) -> f32 {
    let by_w = (view_w - 2.0 * SIDE) / (pt.0 * PT_TO_PX);
    let by_h = (view_h - TOP - BOTTOM) / (pt.1 * PT_TO_PX);
    by_w.min(by_h).clamp(MIN_ZOOM, MAX_ZOOM)
}

/// The zoom ladder (as macOS Preview's): what − and + step through, with the current fit level
/// added as a stop of its own (see `ladder_step`).
pub const LADDER: [f32; 13] = [0.15, 0.2, 0.3, 0.4, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0];

/// The next stop up (`dir` > 0) or down from `zoom` on the ladder with `fit` (if any) added as
/// a stop; a ladder stop within 2 % of the fit level gives way to it. Returns the zoom and
/// whether it is the fit stop.
pub fn ladder_step(zoom: f32, dir: i32, fit: Option<f32>) -> (f32, bool) {
    let mut stops: Vec<(f32, bool)> = LADDER
        .iter()
        .copied()
        .filter(|&s| fit.is_none_or(|f| (s / f - 1.0).abs() > 0.02))
        .map(|s| (s, false))
        .collect();
    // (as it is: a large photo fits below MIN_ZOOM, and a stop above its fit that still said
    // "fit" would hold + there)
    if let Some(f) = fit {
        stops.push((f, true));
    }
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let eps = zoom * 0.005;
    let next = if dir > 0 {
        stops.iter().copied().find(|&(s, _)| s > zoom + eps)
    } else {
        stops.iter().rev().copied().find(|&(s, _)| s < zoom - eps)
    };
    next.unwrap_or(if dir > 0 { (zoom.max(MAX_ZOOM), false) } else { (zoom.min(MIN_ZOOM.max(LADDER[0])), false) })
}

impl Layout {
    /// At the end of a clean document the viewport has the *last* page's height. A taller
    /// preceding viewport must not make the final sheets unreachable during a continuous scroll.
    pub fn paper_scroll_limit(&self, work_height: i32) -> f64 {
        self.pages.last().map_or(0.0, |last| f64::from(last.y) + f64::from((last.h - work_height.max(1)).max(0)))
    }

    /// The page at height `y` (or the one just above it, in a gap).
    pub fn page_at(&self, y: i32) -> usize {
        match self.pages.binary_search_by(|p| p.y.cmp(&y)) {
            Ok(i) => i,
            Err(0) => 0,
            Err(i) => i - 1,
        }
    }

    /// Where Page Down (`dir` > 0) or Page Up stops when a page fills the view: the next
    /// page's top (or this one's, scrolled past), `margin` below the view's. None where a page
    /// is longer than the view, or several fit in it, unless the view takes `each` page's shape.
    pub fn page_stop(&self, from: f64, margin: f64, view_h: f64, dir: i32, each: bool) -> Option<f64> {
        let top_of = |i: usize| f64::from(self.pages[i].y) - margin;
        let fills = |i: usize| {
            let h = f64::from(self.pages[i].h);
            h <= view_h + 2.0 && (each || 2.0 * h > view_h)
        };
        if self.pages.is_empty() {
            return None;
        }
        let here = self.page_at((from + margin + 1.0).floor() as i32);
        let to = if dir > 0 {
            here + 1
        } else if from - top_of(here) > 1.5 {
            here
        } else {
            here.checked_sub(1)?
        };
        (to < self.pages.len() && fills(here) && fills(to)).then(|| top_of(to))
    }

    /// The page being read at scroll `y`: the one whose top lies at the view's (`margin` below
    /// it), where going to a page stops, else the one in the middle.
    pub fn shown(&self, y: f64, margin: f64, view_h: f64) -> usize {
        let i = self.page_at((y + margin + 1.5).floor() as i32);
        match self.pages.get(i) {
            Some(p) if (f64::from(p.y) - margin - y).abs() <= 1.5 => i,
            _ => self.page_at((y + view_h / 2.0) as i32),
        }
    }

    /// The place in `new` (another zoom) of scroll `y` here: a page's top stays that page's, the
    /// end stays the end, else what is in the middle stays there. None if another page would be
    /// the one shown, which in fit page would ask for yet another zoom, back and forth.
    pub fn refit(&self, new: &Layout, y: f64, margin: f64, view: (f64, f64)) -> Option<f64> {
        let end = |l: &Layout| l.max_scroll(view.0 as i32, view.1 as i32).1;
        let page = self.shown(y, margin, view.1);
        let top = |l: &Layout| f64::from(l.pages[page].y) - margin;
        let to = if self.pages.is_empty() {
            return None;
        } else if (top(self) - y).abs() <= 1.5 {
            top(new)
        } else if y >= end(self) - 1.0 {
            end(new)
        } else {
            Anchor::at(self, (0.0, y), view.0 / 2.0, view.1 / 2.0)?.scroll_in(new).1
        };
        let to = to.clamp(0.0, end(new));
        (new.shown(to, margin, view.1) == page).then_some(to)
    }

    /// Pages that reach into the band y0..y1.
    pub fn visible(&self, y0: i32, y1: i32) -> Range<usize> {
        if self.pages.is_empty() {
            return 0..0;
        }
        let first = self.page_at(y0);
        let first = if self.pages[first].y + self.pages[first].h <= y0 { first + 1 } else { first };
        let mut last = self.page_at(y1);
        if self.pages[last].y >= y1 && last > 0 {
            last -= 1;
        }
        first.min(self.pages.len())..(last + 1).max(first).min(self.pages.len())
    }

    pub fn max_scroll(&self, view_w: i32, view_h: i32) -> (f64, f64) {
        ((self.width - view_w).max(0) as f64, (self.height - view_h).max(0) as f64)
    }
}

/// How a page of `w` × `h` device pixels is cut: as few tiles as possible, all the same size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub nx: i32,
    pub ny: i32,
    pub tw: i32,
    pub th: i32,
}

pub fn grid(w: i32, h: i32) -> Grid {
    let nx = (w + TILE - 1) / TILE;
    let ny = (h + TILE - 1) / TILE;
    Grid { nx, ny, tw: (w + nx - 1) / nx, th: (h + ny - 1) / ny }
}

impl Grid {
    /// Tile (tx, ty) of a page w × h: x, y, width, height (the last row and column may be smaller).
    pub fn rect(&self, w: i32, h: i32, tx: i32, ty: i32) -> (i32, i32, i32, i32) {
        let (x, y) = (tx * self.tw, ty * self.th);
        (x, y, self.tw.min(w - x), self.th.min(h - y))
    }
}

/// A point of the document that should stay where it is on screen while the layout changes (the
/// spot under the pointer when zooming, the top of the view when the window is resized).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub page: usize,
    pub fx: f64,
    pub fy: f64,
    pub view_x: f64,
    pub view_y: f64,
}

impl Anchor {
    pub fn at(layout: &Layout, scroll: (f64, f64), view_x: f64, view_y: f64) -> Option<Anchor> {
        if layout.pages.is_empty() {
            return None;
        }
        let (x, y) = (scroll.0 + view_x, scroll.1 + view_y);
        let page = layout.page_at(y.floor() as i32);
        let p = layout.pages[page];
        Some(Anchor { page, fx: (x - p.x as f64) / p.w as f64, fy: (y - p.y as f64) / p.h as f64, view_x, view_y })
    }

    /// The scroll position that puts the anchor back under its spot in `layout`.
    pub fn scroll_in(&self, layout: &Layout) -> (f64, f64) {
        let p = layout.pages[self.page.min(layout.pages.len() - 1)];
        (p.x as f64 + self.fx * p.w as f64 - self.view_x, p.y as f64 + self.fy * p.h as f64 - self.view_y)
    }
}

#[cfg(test)]
mod ladder_tests {
    use super::*;

    #[test]
    fn the_ladder_includes_the_fit_level() {
        // a small photo whose fit is 121.5 %: 100 → fit → 150 → 200
        assert_eq!(ladder_step(1.0, 1, Some(1.215)), (1.215, true));
        assert_eq!(ladder_step(1.215, 1, Some(1.215)), (1.5, false));
        // a large photo at fit 21.3 %: up to 30, back to fit, then 20
        assert_eq!(ladder_step(0.213, 1, Some(0.213)), (0.3, false));
        assert_eq!(ladder_step(0.3, -1, Some(0.213)), (0.213, true));
        assert_eq!(ladder_step(0.213, -1, Some(0.213)), (0.2, false));
        // a ladder stop next to the fit level gives way to it
        assert_eq!(ladder_step(0.4, 1, Some(0.505)), (0.505, true));
        assert_eq!(ladder_step(0.505, 1, Some(0.505)), (0.75, false));
        // no fit level: the plain ladder; off-ladder zooms go to the next stop
        assert_eq!(ladder_step(0.87, 1, None), (1.0, false));
        assert_eq!(ladder_step(0.87, -1, None), (0.75, false));
        // a panorama that fits at 6 %: up from there is the ladder's first stop, and back
        assert_eq!(ladder_step(0.06, 1, Some(0.06)), (0.15, false));
        assert_eq!(ladder_step(0.15, -1, Some(0.06)), (0.06, true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A4: (f32, f32) = (595.0, 842.0);

    #[test]
    fn a4_at_100_percent_is_its_real_size() {
        assert_eq!(page_px(A4, 1.0, 1.0), (793, 1123));
        assert_eq!(page_px(A4, 1.0, 1.5), (1190, 1684));
        assert_eq!(page_px(A4, 0.0001, 1.0), (1, 1));
    }

    #[test]
    fn rotated_column_matches_pre_rotated_points() {
        let pts = [A4, (842., 595.), (300., 900.)];
        let swapped = pts.map(|(w, h)| (h, w));
        for scale in [1., 1.25, 1.5, 2.] {
            for zoom in [MIN_ZOOM, 0.93, 1.0, MAX_ZOOM] {
                assert_eq!(column(&pts, true, 900., zoom, scale, 973), layout(&swapped, zoom, scale, 973));
            }
        }
    }

    #[test]
    fn pages_stack_centred_on_whole_pixels() {
        let l = layout(&[A4, (842.0, 595.0), A4], 1.0, 1.25, 800);
        let wide = page_px((842.0, 595.0), 1.0, 1.25).0;
        let (side, top, bottom) = (0, 0, 0);
        assert_eq!(l.width, wide + 2 * side);
        assert_eq!(l.pages[0].y, top);
        assert_eq!(l.pages[1].y, l.pages[0].y + l.pages[0].h + 15);
        assert_eq!(l.pages[1].x, side);
        assert_eq!(l.pages[0].x, (l.width - l.pages[0].w) / 2);
        assert_eq!(l.height, l.pages[2].y + l.pages[2].h + bottom);
        // a wide viewport centres them in it
        let l = layout(&[A4], 0.5, 1.0, 2000);
        assert_eq!(l.width, 2000);
        assert_eq!(l.pages[0].x, (2000 - 397) / 2);
    }

    #[test]
    fn mixed_paper_fills_the_client_at_each_rotation() {
        let pts = [(595.0, 842.0), (1191.0, 842.0), (595.0, 2400.0)];
        for rotated in [false, true] {
            let l = paper_layout(&pts, rotated, 617, 1.25);
            for (i, p) in l.pages.iter().enumerate() {
                assert_eq!((p.x, p.w), (0, 617));
                let (w, h) = pts[i];
                let ratio = if rotated { w / h } else { h / w };
                assert!((p.h as f32 - p.w as f32 * ratio).abs() <= 0.5);
                if i > 0 { assert_eq!(p.y, l.pages[i - 1].y + l.pages[i - 1].h + 10); }
            }
        }
    }

    #[test]
    fn tall_viewport_can_scroll_to_short_final_sheets() {
        let l = paper_layout(&[(100.0, 400.0), (100.0, 140.0), (100.0, 70.0)], false, 430, 1.0);
        let third = l.pages[2].y;
        assert!(l.max_scroll(430, 1376).1 < f64::from(l.pages[1].y));
        assert_eq!(l.paper_scroll_limit(1376), f64::from(third));
        assert_eq!(l.page_at(third), 2);
        let tall_last = paper_layout(&[(100.0, 60.0), (100.0, 400.0)], false, 430, 1.0);
        assert_eq!(tall_last.paper_scroll_limit(1376), f64::from(tall_last.height - 1376));
    }

    #[test]
    fn a_zone_scrolls_through_full_width_sheets_and_only_the_gap() {
        for pt in [A4, (1191.0, 842.0)] {
            for (w, h, scale) in [(1280, 1376, 1.0), (791, 689, 1.25), (2560, 1376, 1.5)] {
                let l = paper_layout(&[pt; 4], false, w, scale);
                let ph = (w as f64 * f64::from(pt.1) / f64::from(pt.0)).round() as i32;
                let gap = dev(TIGHT_GAP, scale);
                for (i, &p) in l.pages.iter().enumerate() {
                    assert_eq!(p, PageBox { x: 0, y: i as i32 * (ph + gap), w, h: ph });
                }
                assert_eq!(l.visible(ph - 1, ph + gap + 1), 0..2);
                assert_eq!(l.visible(ph, ph + gap), 1..1);
                assert_eq!(l.height, 4 * ph + 3 * gap);
                assert_eq!(l.max_scroll(w, h), (0.0, f64::from(l.height - h)));
                if w == 2560 { assert!(ph > h); }
            }
        }
    }

    #[test]
    fn long_paper_keeps_room_for_later_sheets_and_gaps() {
        let l = paper_layout(&[(1.0, f32::MAX), A4, A4], false, 1024, 1.25);
        assert_eq!(l.height, 1 << 30);
        assert_eq!((l.pages[1].h, l.pages[2].h), (1, 1));
        assert_eq!(l.pages[2].y, l.pages[1].y + 1 + 10);
    }

    #[test]
    fn fits() {
        let (width, height) = (1000, 800);
        let z = fit_width(&[A4], 1000.0);
        assert!((page_px(A4, z, 1.0).0 - width).abs() <= 1);
        let z = fit_page(A4, 1000.0, 800.0);
        assert_eq!(page_px(A4, z, 1.0).1, height);
        assert_eq!(fit_width(&[A4], 0.0), MIN_ZOOM);
    }

    #[test]
    fn page_keys_stop_at_page_tops_only_when_a_page_fills_the_view() {
        let l = column(&[(595., 842.); 5], false, 595., 1.0, 1.0, 700);
        let (top, step) = (f64::from(TOP), f64::from(l.pages[1].y - l.pages[0].y));
        let view = f64::from(l.pages[0].h) + top + 20.0;
        let stop = |from, dir| l.page_stop(from, top, view, dir, false);
        for i in 0..4 {
            assert_eq!(stop(i as f64 * step, 1), Some((i + 1) as f64 * step));
            assert_eq!(stop((i + 1) as f64 * step, -1), Some(i as f64 * step));
        }
        // Part-way down a page: on to the next, or back to this one's top.
        assert_eq!((stop(step + 300.0, 1), stop(step + 300.0, -1)), (Some(2.0 * step), Some(step)));
        assert_eq!((stop(4.0 * step, 1), stop(0.0, -1)), (None, None));
        // Longer than the view, or several in it: a step of the view's height.
        assert_eq!(l.page_stop(0.0, top, 600.0, 1, false), None);
        assert_eq!(l.page_stop(0.0, top, 3000.0, 1, false), None);
        // A clean window as tall as each sheet in turn stops at every one that fits the screen.
        let mixed = paper_layout(&[(595., 842.), (842., 595.), (595., 842.), (595., 2000.)], false, 700, 1.0);
        let y = |i: usize| Some(f64::from(mixed.pages[i].y));
        assert_eq!(mixed.page_stop(0.0, 0.0, 1040.0, 1, true), y(1));
        assert_eq!(mixed.page_stop(y(1).unwrap(), 0.0, 1040.0, 1, true), y(2));
        assert_eq!(mixed.page_stop(y(2).unwrap(), 0.0, 1040.0, 1, true), None);
        assert_eq!(column(&[], false, 1., 1.0, 1.0, 700).page_stop(0.0, top, 900.0, 1, true), None);
    }

    #[test]
    fn fit_page_takes_one_zoom_on_the_way_to_any_mixed_sheet_and_stops_at_its_top() {
        let pages = [(595., 842.), (842., 595.), (612., 792.), (1684., 400.), (420., 595.), (2000., 300.), (595., 842.), (595., 842.)];
        let margin = f64::from(TOP);
        for (vw, vh) in [(974., 1372.), (700., 500.), (1800., 900.)] {
            let view = (f64::from(vw), f64::from(vh));
            let make = |page: usize| column(&pages, false, 2000., fit_page(pages[page], vw, vh), 1.0, vw as i32);
            // As a frame does it: the zoom of the page shown where the glide ends, then a step.
            let run = |from: usize, y: f64, to: Option<usize>| {
                let mut l = make(from);
                let end = l.max_scroll(vw as i32, vh as i32).1;
                let mut y = y.min(end);
                let mut target = to.map(|p| (f64::from(l.pages[p].y) - margin).min(end));
                let (mut changes, mut page) = (0, from);
                for _ in 0..120 {
                    if let Some(t) = target {
                        y += (t - y) * 0.12;
                        if (t - y).abs() < 0.5 { (y, target) = (t, None); }
                    }
                    let now = l.shown(target.unwrap_or(y), margin, view.1);
                    if now == page { continue; }
                    let next = make(now);
                    let Some(goal) = l.refit(&next, target.unwrap_or(y), margin, view) else { continue };
                    y = if target.is_some() { l.refit(&next, y, margin, view).unwrap_or(goal) } else { goal };
                    target = target.map(|_| goal);
                    (l, page, changes) = (next, now, changes + 1);
                }
                (l, y, changes)
            };
            for from in 0..pages.len() {
                let start = f64::from(make(from).pages[from].y) - margin;
                for to in 0..pages.len() {
                    let (l, y, changes) = run(from, start, Some(to));
                    assert!(changes <= 1, "{vw}x{vh}: {from} to {to} changed the zoom {changes} times");
                    let top = (f64::from(l.pages[to].y) - margin).min(l.max_scroll(vw as i32, vh as i32).1);
                    assert!((y - top).abs() < 1.0, "{vw}x{vh}: {from} to {to} stopped at {y}, not {top}");
                }
                // Left anywhere at all, it comes to rest too.
                for n in 0..100 {
                    assert!(run(from, f64::from(n) * 71.0, None).2 <= 1);
                }
            }
        }
    }

    #[test]
    fn finds_visible_pages() {
        let l = layout(&[A4; 10], 1.0, 1.0, 900);
        assert_eq!(l.visible(0, 500), 0..1);
        let p3 = l.pages[3];
        assert_eq!(l.visible(p3.y + 10, p3.y + p3.h + 50), 3..5);
        // a band that ends inside the gap after page 3 shows only page 3
        assert_eq!(l.visible(p3.y + 10, p3.y + p3.h + 5), 3..4);
        let last = 9..10;
        assert_eq!(l.visible(l.height - 10, l.height + 1000), last);
        assert_eq!(l.visible(l.height, l.height + 1000), 10..10);
        assert_eq!(l.page_at(-50), 0);
        assert_eq!(l.page_at(p3.y + p3.h + 3), 3);
    }

    #[test]
    fn tiles_cover_the_page_exactly() {
        for &(w, h) in &[(500, 700), (1024, 1024), (1025, 3000), (4000, 5657)] {
            let g = grid(w, h);
            assert!(g.tw <= TILE && g.th <= TILE);
            let mut area = 0;
            for ty in 0..g.ny {
                for tx in 0..g.nx {
                    let (_, _, tw, th) = g.rect(w, h, tx, ty);
                    assert!(tw > 0 && th > 0);
                    area += (tw * th) as i64;
                }
            }
            assert_eq!(area, (w * h) as i64);
        }
        assert_eq!(grid(1025, 10), Grid { nx: 2, ny: 1, tw: 513, th: 10 });
    }

    #[test]
    fn anchor_keeps_the_spot_under_the_pointer() {
        let l1 = layout(&[A4; 5], 1.0, 1.0, 1000);
        let a = Anchor::at(&l1, (0.0, 2000.0), 400.0, 300.0).unwrap();
        let l2 = layout(&[A4; 5], 2.0, 1.0, 1000);
        let s = a.scroll_in(&l2);
        let b = Anchor::at(&l2, s, 400.0, 300.0).unwrap();
        assert_eq!(a.page, b.page);
        assert!((a.fx - b.fx).abs() < 1e-6 && (a.fy - b.fy).abs() < 1e-6);
    }
}
