//! All rail coordinates are derived once in the owner monitor's device pixels.
//! This geometry is shared by paint, pointer hit testing and keyboard navigation.
use super::*;

pub fn heights(size: u8) -> (i32, i32) {
    let button = ((BUTTON * i32::from(size.clamp(50, 150)) + 50) / 100).max(24);
    (TOP.max(button + 4), FOOT.max(button + 16))
}

#[derive(Clone, Copy)]
pub(super) struct Metrics {
    pub dpi: i32,
    pub size: u8,
}
impl Metrics {
    pub fn px(self, n: i32) -> i32 {
        units(self.dpi, n)
    }
    pub fn tool(self, n: i32) -> i32 {
        (self.dpi * n * i32::from(self.size.clamp(50, 150)) + 4800) / 9600
    }
    pub fn button(self) -> i32 {
        self.tool(BUTTON).max(self.px(24))
    }

    /// Keep a genuine caption drag area, even when all tabs collapse to +N.
    pub fn head(self, w: i32, h: i32, count: usize, current: usize) -> Items {
        let px = |n| self.px(n);
        let caption = px(46);
        let more = self.button();
        let end = w - caption * 3 - more;
        let mut v = vec![(Leaf, rect(0, 0, px(38), h))];
        let start = px(40);
        let room = (end - px(10) - start).max(0);
        if count <= 1 {
            v.push((Title, rect(start, 0, room, h)));
        } else {
            let min = self.tool(88).max(px(64));
            let extra = self.tool(48).max(px(32)).min(room);
            let fits = count <= (room / min) as usize;
            let usable = if fits { room } else { room - extra };
            let n = (usable / min) as usize;
            let visible = n.min(count);
            let first = current.saturating_sub(visible.saturating_sub(1)).min(count - visible);
            let width = (usable / visible.max(1) as i32).min(self.tool(184).max(min));
            for i in 0..visible {
                let x = start + i as i32 * width;
                v.push((Tab(first + i), rect(x, 0, width, h)));
            }
            if !fits {
                v.push((TabList, rect(start + visible as i32 * width, 0, extra, h)));
            }
        }
        v.push((More, rect(end, 0, more, h)));
        for (i, id) in [Min, Max, Close].into_iter().enumerate() {
            v.push((id, rect(w - (3 - i as i32) * caption, 0, caption, h)));
        }
        v
    }

    pub fn foot(self, w: i32, h: i32, viewer: bool, pdf: bool, has_position: bool) -> Items {
        let px = |n| self.px(n);
        let b = self.button();
        let y = (h - b) / 2;
        let gap = self.tool(GAP);
        let slider = self.tool(SLIDER).min(w - 2 * b - gap - 2 * px(8)).max(px(44));
        let left = (w - b * 2 - gap - slider) / 2;
        let mut v = Vec::with_capacity(10);
        let padding = px(8);
        let room = left - padding - px(4);
        // Neither hiding a command nor changing type ever shifts the central controls.
        if viewer && has_position {
            let arrow = if !pdf && room >= b * 2 + self.tool(72) { b } else { 0 };
            let width = room - arrow * 2;
            if width >= self.tool(46).max(px(38)) {
                if arrow > 0 {
                    v.push((PhotoPrev, rect(padding, y, b, b)));
                }
                let label = width.min(self.tool(110).max(px(72)));
                v.push((if pdf { Page } else { Position }, rect(padding + arrow, y, label, b)));
                if arrow > 0 {
                    v.push((PhotoNext, rect(padding + arrow + label, y, b, b)));
                }
            }
        }
        v.extend([
            (New, rect(left, y, b, b)),
            (Pin, rect(left + b, y, b, b)),
            (Glass, rect(left + b * 2 + gap, y, slider, b)),
        ]);
        if viewer && room >= 2 * b {
            let x = w - padding - b;
            let number = self.tool(56).max(px(36));
            if room >= 3 * b + number {
                v.push((Fit, rect(x - 2 * b - number, y, b, b)));
                v.push((ZoomOut, rect(x - b - number, y, b, b)));
                v.push((Actual, rect(x - number, y, number, b)));
            } else {
                if room >= 3 * b {
                    v.push((Fit, rect(x - 2 * b, y, b, b)));
                }
                v.push((ZoomOut, rect(x - b, y, b, b)));
            }
            v.push((ZoomIn, rect(x, y, b, b)));
        }
        v
    }
    pub fn tab_close(self, r: RECT) -> RECT {
        let b = self.tool(23).max(self.px(24));
        rect(r.right - b, (r.top + r.bottom - b) / 2, b, b)
    }
}

pub(super) type Items = Vec<(Target, RECT)>;

impl State {
    pub(super) fn metrics(&self) -> Metrics {
        Metrics {
            dpi: self.dpi(),
            size: self.size.get(),
        }
    }
    pub(super) fn targets(&self, head: bool, w: i32, h: i32) -> Items {
        if head {
            self.metrics().head(w, h, self.tabs.borrow().len(), self.current.get())
        } else {
            self.metrics().foot(
                w,
                h,
                self.viewer.get(),
                self.pdf.get(),
                !self.position.borrow().is_empty(),
            )
        }
    }
    pub(super) fn controls(&self) -> Items {
        let Some([head, foot]) = self.layout(true) else {
            return Vec::new();
        };
        focus_order(
            self.targets(true, head.right - head.left, head.bottom - head.top),
            self.targets(false, foot.right - foot.left, foot.bottom - foot.top),
            self.glass_allowed.get() && self.glass_floor.get() < 100,
        )
    }
}

fn focus_order(mut head: Items, foot: Items, glass_enabled: bool) -> Items {
    head.extend(foot);
    head.retain(|(id, _)| !matches!(id, Title | Position) && (*id != Glass || glass_enabled));
    head
}

/// Two separate windows leave no transparent hit area on the sheet. Use only
/// the monitor the owner belongs to, even when another screen touches it.
pub(super) fn placement(r: RECT, work: RECT, m: Metrics, explicit: bool) -> Option<[RECT; 2]> {
    let px = |n| m.px(n);
    let (a, b) = heights(m.size);
    let (a, b) = (px(a), px(b));
    let total = a + b;
    let w = (r.right - r.left).max(px(260)).min(work.right - work.left);
    if w < px(242) || work.bottom - work.top < total {
        return None;
    }
    let x = r.left.clamp(work.left, work.right - w);
    let above = r.top - work.top;
    let below = work.bottom - r.bottom;
    let stack = |x, y, w| [rect(x, y, w, a), rect(x, y + a, w, b)];
    if above >= a && below >= b {
        return Some([rect(x, r.top - a, w, a), rect(x, r.bottom, w, b)]);
    }
    if below >= total && r.bottom >= work.top {
        return Some(stack(x, r.bottom, w));
    }
    if above >= total && r.top <= work.bottom {
        return Some(stack(x, r.top - total, w));
    }
    let narrow = px(280).min(work.right - work.left);
    let y = r.top.clamp(work.top, work.bottom - total);
    if r.right >= work.left && work.right - r.right >= narrow {
        return Some(stack(r.right, y, narrow));
    }
    if r.left <= work.right && r.left - work.left >= narrow {
        return Some(stack(r.left - narrow, y, narrow));
    }
    // Never obscure a maximized sheet on hover. F6 is an explicit request.
    explicit.then(|| {
        stack(
            work.right - narrow - px(8).min(work.right - work.left - narrow),
            y,
            narrow,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_order(items: &Items, w: i32, h: i32) {
        let mut end = 0;
        for (id, r) in items {
            assert!(
                end <= r.left && r.left < r.right && r.right <= w,
                "{id:?} {r:?} width {w}"
            );
            assert!(
                r.top >= 0 && r.bottom > r.top && r.bottom <= h,
                "{id:?} {r:?} height {h}"
            );
            end = r.right;
        }
    }
    #[test]
    fn central_targets_do_not_move_between_notes_pdfs_and_photos() {
        for dpi in [96, 120, 144, 168, 192] {
            for size in (50..=150).step_by(5) {
                let m = Metrics { dpi, size };
                let (top, foot) = heights(size);
                let (top, foot) = (m.px(top), m.px(foot));
                for dip in [260, 280, 320, 420, 536, 600, 740, 960, 1400] {
                    let w = m.px(dip);
                    let note = m.foot(w, foot, false, false, false);
                    check_order(&note, w, foot);
                    assert_eq!(note.len(), 3);
                    for pdf in [true, false] {
                        let viewer = m.foot(w, foot, true, pdf, true);
                        check_order(&viewer, w, foot);
                        for target in &note {
                            assert!(viewer.contains(target));
                        }
                        if dip == 960 {
                            for id in [Fit, ZoomOut, Actual, ZoomIn, if pdf { Page } else { PhotoPrev }] {
                                assert!(viewer.iter().any(|(k, _)| *k == id));
                            }
                        }
                    }
                    for (count, active) in [(1, 0), (2, 1), (7, 4), (300, 299)] {
                        let tabs = m.head(w, top, count, active);
                        check_order(&tabs, w, top);
                        if count > 1 && tabs.iter().any(|(id, _)| matches!(id, Tab(_))) {
                            assert!(tabs.iter().any(|(id, _)| *id == Tab(active)));
                        }
                        if count == 300 {
                            assert!(tabs.iter().any(|(id, _)| *id == TabList));
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn keyboard_visits_every_visible_action_in_reading_order() {
        let m = Metrics { dpi: 96, size: 100 };
        let order = |count, viewer, pdf, glass| {
            focus_order(m.head(960, TOP, count, 0), m.foot(960, FOOT, viewer, pdf, true), glass)
                .into_iter()
                .map(|(id, _)| id)
                .collect::<Vec<_>>()
        };
        assert_eq!(order(1, false, false, false), [Leaf, More, Min, Max, Close, New, Pin]);
        assert_eq!(
            order(2, true, true, true),
            [
                Leaf,
                Tab(0),
                Tab(1),
                More,
                Min,
                Max,
                Close,
                Page,
                New,
                Pin,
                Glass,
                Fit,
                ZoomOut,
                Actual,
                ZoomIn,
            ]
        );
        assert_eq!(
            order(1, true, false, true),
            [
                Leaf, More, Min, Max, Close, PhotoPrev, PhotoNext, New, Pin, Glass, Fit, ZoomOut, Actual, ZoomIn,
            ]
        );
        let narrow = focus_order(m.head(260, TOP, 18, 7), m.foot(260, FOOT, true, true, true), true);
        let ids = narrow.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
        assert_eq!(ids, [Leaf, TabList, More, Min, Max, Close, New, Pin, Glass]);
    }

    #[test]
    fn free_blocked_and_maximized_sheets_preserve_the_whole_viewport() {
        for dpi in [96, 144, 192] {
            for size in [50, 100, 150] {
                let m = Metrics { dpi, size };
                let px = |n| m.px(n);
                let screen = rect(-px(1600), -px(180), px(1600), px(1000));
                let sheet = rect(-px(1400), px(10), px(950), px(612));
                let [a, b] = placement(sheet, screen, m, false).unwrap();
                assert_eq!(a.bottom, sheet.top);
                assert_eq!(b.top, sheet.bottom);
                assert_eq!(a.left, sheet.left);
                assert_eq!(b.right, sheet.right);
                let top = rect(sheet.left, screen.top, px(950), px(612));
                let [a, b] = placement(top, screen, m, false).unwrap();
                assert_eq!(a.top, top.bottom);
                assert_eq!(a.bottom, b.top);
                let left = rect(screen.left, screen.top, px(760), px(1000));
                let [a, b] = placement(left, screen, m, false).unwrap();
                assert_eq!(a.left, left.right);
                assert_eq!(a.bottom, b.top);
                assert!(placement(screen, screen, m, false).is_none());
                let [a, b] = placement(screen, screen, m, true).unwrap();
                assert_eq!(a.top, screen.top);
                assert_eq!(b.right, screen.right - px(8));
            }
        }
    }
}
