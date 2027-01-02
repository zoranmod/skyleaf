//! All rail coordinates are derived once in the owner monitor's device pixels.
//! This geometry is shared by paint, pointer hit testing and keyboard navigation.
use super::*;

pub fn heights(size: u8) -> (i32, i32) {
    let button = ((BUTTON * i32::from(size.clamp(50, 150)) + 50) / 100).max(24);
    (TOP.max(button + 2), FOOT.max(button + 2))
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

    pub(super) fn slider_inset(self) -> i32 {
        self.tool(13).max(self.px(8))
    }

    /// Reserve the new-tab button and a real drag gap before allocating tabs.
    /// If there is no room for a single useful label the list still reaches every tab.
    pub fn head(self, w: i32, h: i32, count: usize, current: usize, title: i32) -> Items {
        let px = |n| self.px(n);
        let caption = px(34);
        let start = px(40);
        let gap = px(16);
        let available = w - caption * 3 - start - gap;
        let more = self.button().min((available - px(24)) / 2);
        let end = w - caption * 3 - more;
        let room = available - 2 * more;
        let mut v = vec![(Leaf, rect(0, 0, px(38), h))];
        let mut x = start;
        let mut list = 0;
        if count <= 1 {
            if title > 0 && (title <= room || room >= px(72)) {
                let shown = title.min(room).min(px(288));
                v.push((Title, rect(x, 0, shown, h)));
                x += shown;
            }
        } else {
            let min = self.tool(88).max(px(64));
            if count > (room / min) as usize {
                list = more.min(room);
            }
            let usable = room - list;
            let visible = count.min((usable / min) as usize);
            let first = current.saturating_sub(visible.saturating_sub(1)).min(count - visible);
            let width = (usable / visible.max(1) as i32).min(self.tool(184).max(min));
            for i in 0..visible {
                v.push((Tab(first + i), rect(x, 0, width, h)));
                x += width;
            }
        }
        v.push((New, rect(x, 0, more, h)));
        if list > 0 {
            v.push((TabList, rect(x + more, 0, list, h)));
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
        let slider = self.tool(SLIDER).min(w - b - gap - 2 * px(8)).max(px(44));
        let left = (w - b - gap - slider) / 2;
        let mut v = Vec::with_capacity(10);
        let room = left - px(10);
        // Neither hiding a command nor changing type ever shifts the central controls.
        if viewer && has_position {
            let arrow = if !pdf && room >= b * 2 + self.tool(72) { b } else { 0 };
            let width = room - arrow * 2;
            if width >= self.tool(46).max(px(38)) {
                if arrow > 0 {
                    v.push((PhotoPrev, rect(0, y, b, b)));
                }
                let label = width.min(self.tool(78).max(px(60)));
                v.push((if pdf { Page } else { Position }, rect(arrow, y, label, b)));
                if arrow > 0 {
                    v.push((PhotoNext, rect(arrow + label, y, b, b)));
                }
            }
        }
        v.push((Pin, rect(left, y, b, b)));
        v.push((Glass, rect(left + b + gap, y, slider, b)));
        if viewer && room >= 2 * b {
            let x = w - b;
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
            let m = self.metrics();
            let count = self.tabs.borrow().len();
            let width = if count <= 1 { self.title_width(m) } else { 0 };
            m.head(w, h, count, self.current.get(), width)
        } else {
            self.metrics().foot(
                w,
                h,
                self.zoom.get().is_some(),
                self.pdf.get(),
                !self.position.borrow().is_empty(),
            )
        }
    }
    pub(super) fn controls(&self) -> Items {
        let Some([head, foot]) = self.layout() else {
            return Vec::new();
        };
        focus_order(
            self.targets(true, head.right - head.left, head.bottom - head.top),
            if self.footer.get() {
                self.targets(false, foot.right - foot.left, foot.bottom - foot.top)
            } else {
                Vec::new()
            },
            self.glass_allowed.get() && self.glass_floor.get() < 100,
        )
    }
}

fn focus_order(mut head: Items, foot: Items, glass_enabled: bool) -> Items {
    head.extend(foot);
    head.retain(|(id, _)| !matches!(id, Title | Position) && (*id != Glass || glass_enabled));
    head
}

/// The same rectangles drive composition, pointer hits and accessible keyboard stops.
/// Six logical pixels clear the resize band. Four more separate type from commands.
pub fn margin(size: u8) -> i32 {
    heights(size).0 + 10
}

pub(super) fn placement(r: RECT, m: Metrics) -> Option<[RECT; 2]> {
    let x = m.px(8);
    let y = m.px(6);
    let w = r.right - r.left - 2 * x;
    let h = m.px(heights(m.size).0);
    if w < m.px(236) || r.bottom - r.top < 2 * (h + y) {
        return None;
    }
    Some([
        rect(r.left + x, r.top + y, w, h),
        rect(r.left + x, r.bottom - y - h, w, h),
    ])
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
                for dip in [236, 244, 260, 280, 320, 420, 536, 600, 740, 960, 1400] {
                    let w = m.px(dip);
                    let note = m.foot(w, foot, false, false, false);
                    check_order(&note, w, foot);
                    assert_eq!(note.len(), 2);
                    assert_eq!((note[0].0, note[1].0), (Pin, Glass));
                    assert!((note[0].1.left + note[1].1.right - w).abs() <= 1);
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
                    for (count, active) in [(0, 0), (1, 0), (2, 1), (7, 4), (300, 299)] {
                        let tabs = m.head(w, top, count, active, m.px(116));
                        check_order(&tabs, w, top);
                        assert_eq!(tabs.iter().filter(|(id, _)| *id == New).count(), 1);
                        let plus = tabs.iter().position(|(id, _)| *id == New).unwrap();
                        let r = tabs[plus].1;
                        assert!(r.right - r.left >= m.px(24));
                        if tabs[plus - 1].0 != Leaf {
                            assert_eq!(tabs[plus - 1].1.right, r.left);
                        }
                        let end = tabs.iter().position(|(id, _)| *id == More).unwrap();
                        assert!(tabs[end].1.left - tabs[end - 1].1.right >= m.px(16));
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
            focus_order(
                m.head(960, TOP, count, 0, 104),
                m.foot(960, FOOT, viewer, pdf, true),
                glass,
            )
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>()
        };
        assert_eq!(order(1, false, false, false), [Leaf, New, More, Min, Max, Close, Pin]);
        assert_eq!(
            order(2, true, true, true),
            [
                Leaf,
                Tab(0),
                Tab(1),
                New,
                More,
                Min,
                Max,
                Close,
                Page,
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
                Leaf, New, More, Min, Max, Close, PhotoPrev, PhotoNext, Pin, Glass, Fit, ZoomOut, Actual, ZoomIn,
            ]
        );
        let narrow = focus_order(m.head(260, TOP, 18, 7, 104), m.foot(260, FOOT, true, true, true), true);
        let ids = narrow.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
        assert_eq!(ids, [Leaf, New, TabList, More, Min, Max, Close, Pin, Glass]);
    }

    #[test]
    fn internal_targets_clear_text_and_native_resize_edges() {
        for dpi in [96, 120, 144, 168, 192, 288] {
            for size in (50..=150).step_by(5) {
                let m = Metrics { dpi, size };
                for w in [260, 300, 540, 1200] {
                    let window = rect(-100, 101, m.px(w), m.px(150));
                    let [a, b] = placement(window, m).unwrap();
                    assert!(a.top > window.top + m.px(5));
                    assert!(a.bottom < window.top + m.px(margin(size)));
                    assert!(b.top > window.bottom - m.px(margin(size)));
                    assert!(b.bottom < window.bottom - m.px(5));
                    assert!(a.left >= window.left && a.right <= window.right);
                    assert_eq!((a.left, a.right), (b.left, b.right));
                }
            }
        }
    }
}
