//! Paint on the caller's matte. Only the groups of commands receive a backing,
//! leaving the document and the open parts of the caption untouched.
use super::*;
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};

pub fn glass_allowed() -> bool {
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    let high = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            Some((&mut contrast as *mut HIGHCONTRASTW).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && contrast.dwFlags.contains(HCF_HIGHCONTRASTON)
    };
    !high && crate::backdrop::transparency_on()
}

fn leaf(dc: HDC, r: RECT, side: i32) {
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        let id = windows::core::PCWSTR(std::ptr::without_provenance(1));
        if let Ok(h) = LoadImageW(Some(HINSTANCE(module.0)), id, IMAGE_ICON, side, side, LR_SHARED) {
            let _ = DrawIconEx(
                dc,
                (r.left + r.right - side) / 2,
                (r.top + r.bottom - side) / 2,
                HICON(h.0),
                side,
                side,
                0,
                None,
                DI_NORMAL,
            );
        }
    }
}

fn palette(kind: Kind) -> tokens::Palette {
    match kind {
        Kind::Dark => tokens::DARK,
        Kind::Light => tokens::LIGHT,
        Kind::Oled => tokens::OLED,
    }
}
fn inset(r: RECT, amount: i32) -> RECT {
    RECT {
        left: r.left + amount,
        right: r.right - amount,
        top: r.top + amount,
        bottom: r.bottom - amount,
    }
}

fn text_width(dc: HDC, font: HFONT, text: &str) -> i32 {
    let chars: Vec<_> = text.encode_utf16().take(512).collect();
    if chars.is_empty() {
        return 0;
    }
    let mut size = SIZE::default();
    unsafe {
        let old = SelectObject(dc, font.into());
        let _ = GetTextExtentPoint32W(dc, &chars, &mut size);
        SelectObject(dc, old);
    }
    size.cx
}

/// Each plate ends at its last target. In particular the large unused part
/// of the caption belongs to the document, including between the two groups.
pub(super) fn group(id: Target) -> Option<usize> {
    Some(match id {
        Leaf | Title | Tab(_) | New | TabList | Page | PhotoPrev | Position | PhotoNext => 0,
        Pin | Glass => 1,
        More | Min | Max | Close | Fit | ZoomOut | Actual | ZoomIn => 2,
        CloseTab(_) => return None,
    })
}

pub(super) fn plates(items: &[(Target, RECT)], height: i32) -> [Option<RECT>; 3] {
    let mut groups: [Option<RECT>; 3] = [None; 3];
    for &(id, r) in items {
        let Some(group) = group(id) else { continue };
        let plate = groups[group].get_or_insert(RECT {
            top: 0,
            bottom: height,
            ..r
        });
        plate.left = plate.left.min(r.left);
        plate.right = plate.right.max(r.right);
    }
    groups
}

/// Relative to the row. A single document has a title but no underline.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Indicator {
    pub(super) x: i32,
    pub(super) width: i32,
}
impl Indicator {
    fn target(items: &[(Target, RECT)], current: usize, m: layout::Metrics) -> Self {
        for &(id, r) in items {
            if id == Tab(current) || id == Title {
                let width = if id == Title { 0 } else { (r.right - r.left - m.px(16)).min(m.tool(72)) };
                return Self { x: (r.left + r.right) / 2, width };
            }
        }
        Self { x: m.px(40), width: 0 }
    }

    fn towards(self, to: Self, elapsed: std::time::Duration) -> Self {
        let t = (elapsed.as_secs_f32() * 1000. / TAB_MS as f32).min(1.);
        let k = t * t * (3. - 2. * t);
        let mix = |x: i32, y: i32| x + ((y - x) as f32 * k).round() as i32;
        Self { x: mix(self.x, to.x), width: mix(self.width, to.width) }
    }
}

impl State {
    /// Measure only on a change of title, scale or type size. Hit testing,
    /// the sampled backing and both paint passes use exactly the same '+'.
    pub(super) fn title_width(&self, m: layout::Metrics) -> i32 {
        if let Some((dpi, size, width)) = self.title_width.get()
            && (dpi, size) == (m.dpi, m.size)
        {
            return width;
        }
        let semibold = Font::new(m.tool(13).max(m.px(10)), 600);
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            return 0;
        }
        let width = text_width(dc, semibold.0, &self.title.borrow()) + m.px(12);
        unsafe {
            let _ = DeleteDC(dc);
        }
        self.title_width.set(Some((m.dpi, m.size, width)));
        width
    }

    pub(super) fn indicator(&self, items: &[(Target, RECT)], now: Instant) -> Indicator {
        let to = Indicator::target(items, self.current.get(), self.metrics());
        self.glide.get().map_or(to, |(start, from)| from.towards(to, now.saturating_duration_since(start)))
    }

    pub(super) fn start_glide(&self) {
        if !self.interactive() || !motion_enabled() {
            self.glide.take();
            return;
        }
        if let Some([r, _]) = self.layout() {
            let items = self.targets(true, r.right - r.left, r.bottom - r.top);
            let now = Instant::now();
            self.glide.set(Some((now, self.indicator(&items, now))));
            self.timer(HOVER, 15);
        }
    }

    /// The viewer supplies plates sampled under each group. A note takes its text
    /// away under the whole row, so its commands stand on the sheet without a box.
    fn draw_plates(&self, head: bool, dc: HDC, items: &[(Target, RECT)], h: i32) {
        if !self.viewer.get() {
            return;
        }
        let p = palette(self.kind.get());
        let corner = self.px(8).min(h / 2);
        let backs = self.backs[usize::from(!head)].borrow();
        for (i, plate) in plates(items, h).into_iter().enumerate() {
            let Some(plate) = plate else { continue };
            let radius = corner.min((plate.right - plate.left) / 2);
            // A sampled plate is its own image under the signs.
            if backs.get(i).and_then(Option::as_ref).is_none() {
                veil(dc, plate, radius, p.text, 0.14);
                veil(dc, inset(plate, 1), radius - 1, p.surface, 1.);
            }
        }
    }

    fn hover_value(&self, id: Target, now: Instant) -> f32 {
        let hot = self.hot.get() == Some(id);
        if let Some((start, from, ms)) = self.hover.get() {
            let progress = now.duration_since(start).as_secs_f32() * 1000. / ms as f32;
            let left = (1. - progress.clamp(0., 1.)).powi(3);
            if from == Some(id) {
                return left;
            }
            if hot {
                return 1. - left;
            }
        }
        if hot { 1. } else { 0. }
    }
    fn track_glass(&self, dc: HDC, r: RECT, h: i32, font: HFONT, p: tokens::Palette) {
        let m = self.metrics();
        if !self.glass_allowed.get() || self.glass_floor.get() == 100 {
            let why = if r.right - r.left >= m.tool(123).max(m.px(105)) {
                "Transparency off"
            } else {
                "Glass off"
            };
            label(dc, r, why, font, p.muted, DT_CENTER);
            return;
        }
        let (left, right) = (r.left + m.slider_inset(), r.right - m.slider_inset());
        let value = self.value.get().clamp(MIN_GLASS, 100);
        let x = left + (right - left) * i32::from(value - MIN_GLASS) / 90;
        let radius = m.tool(7).max(m.px(5));
        let mut start = left;
        let mut end = right;
        if self.hot.get() == Some(Glass)
            || self.focus.get() == Some(Glass)
            || self.down.get() == Some(Glass)
            || self.show_value.get()
        {
            // Place the readout at the far end of the track, including on the
            // narrowest windows. Never shift the thumb under the pointer.
            let text = format!("{value}%");
            let width = text_width(dc, font, &text) + m.px(6);
            let gap = m.px(2);
            let area = if x < (left + right) / 2 {
                end = (r.right - width - gap).max(x);
                RECT {
                    left: end.max(x + radius),
                    ..r
                }
            } else {
                start = (r.left + width + gap).min(x);
                RECT {
                    right: start.min(x - radius),
                    ..r
                }
            };
            label(dc, area, &text, font, p.text, DT_CENTER);
        }
        let height = m.tool(3).max(2);
        let bar = |last| rect(start, (h - height) / 2, last - start, height);
        if end > start {
            veil(dc, bar(end), height / 2, p.text, 0.26);
        }
        if x > start {
            veil(dc, bar(x), height / 2, p.lit, 1.);
        }
        let floor = self.glass_floor.get();
        if floor > MIN_GLASS {
            let limit = left + (right - left) * i32::from(floor - MIN_GLASS) / 90;
            let tick = m.tool(8).max(m.px(6));
            if (start..end).contains(&limit) {
                fill(dc, rect(limit, (h - tick) / 2, m.px(1), tick), p.muted);
            }
        }
        material::thumb(dc, x, h / 2, radius, m.px(1), p.border_strong);
    }
    fn draw_tab(&self, dc: HDC, r: RECT, i: usize, font: HFONT, selected: HFONT, p: tokens::Palette) {
        let m = self.metrics();
        let current = i == self.current.get();
        let on = matches!(self.hot.get(),Some(Tab(j)|CloseTab(j)) if i==j) || self.focus.get() == Some(Tab(i));
        let close = m.tab_close(r);
        // A close button may light up, but the tab's name never shifts under the pointer.
        let end = close.left;
        let text = rect(r.left + m.px(5), 0, end - r.left - m.px(10), r.bottom);
        if let Some(name) = self.tabs.borrow().get(i) {
            label(
                dc,
                text,
                name,
                if current { selected } else { font },
                if current { p.text } else { p.muted },
                DT_CENTER,
            );
        }
        if on {
            let hot = self.hot.get() == Some(CloseTab(i));
            if hot {
                veil(dc, inset(close, m.px(2)), m.px(5), p.danger, 0.22);
            }
            glyph::plain(
                dc,
                close,
                "close",
                if hot { p.danger_ink } else { p.muted },
                m.tool(14).max(m.px(11)),
            );
        }
    }
    /// Both mattes of a translucent frame must see the same hover opacity.
    pub(super) fn draw(&self, head: bool, dc: HDC, w: i32, h: i32, now: Instant) {
        use tokens::hover_tile as hover;
        let m = self.metrics();
        let px = |n| m.px(n);
        let theme = palette(self.kind.get());
        unsafe {
            let _ = SetBkMode(dc, TRANSPARENT);
        }
        let num = Font::numbers(m.tool(12).max(px(10)));
        let font = Font::new(m.tool(13).max(px(10)), 400);
        let semibold = Font::new(m.tool(13).max(px(10)), 600);
        let items = self.targets(head, w, h);
        self.draw_plates(head, dc, &items, h);
        let backs = self.backs[usize::from(!head)].borrow();
        let oled = self.kind.get() == Kind::Oled;
        for &(id, r) in &items {
            // Each sign takes the ink that reads on its own spot of the plate.
            let p = group(id)
                .filter(|_| self.viewer.get())
                .and_then(|g| backs.get(g)?.as_ref())
                .map_or(theme, |back| frost::ink(back.dark, oled));
            let density = if p.text == tokens::LIGHT.text { hover::FILL_SCALE_LIGHT } else { 1. };
            let focused = self.focus.get() == Some(id);
            let hot = self.hot.get() == Some(id);
            let on = id == Pin && self.pinned.get();
            let amount = self.hover_value(id, now);
            let caption = matches!(id, Min | Max | Close);
            if (on || amount > 0.) && !matches!(id, Title | Position | Glass) {
                let edge = if caption { px(26) } else { m.tool(24).max(px(18)) };
                let edge = edge.min(h - px(4)).min(r.right - r.left - px(2));
                let width = if matches!(id, Tab(_) | TabList | Page | Actual) {
                    (r.right - r.left - px(4)).max(1)
                } else {
                    edge
                };
                let tile = rect((r.left + r.right - width) / 2, (h - edge) / 2, width, edge);
                let radius = if caption { px(7) } else { px(6) };
                let peak = if matches!(id, Tab(_) | TabList | Page | Actual) {
                    hover::row::FILL_ALPHA
                } else {
                    hover::single::FILL_ALPHA
                };
                let initial = if on { hover::in_use::FILL_ALPHA } else { 0. };
                veil(
                    dc,
                    tile,
                    radius,
                    if id == Close { p.danger } else { p.lit },
                    (initial + (peak - initial) * amount) * density / 255.,
                );
            }
            if focused {
                ring(dc, inset(r, px(2)), px(6), px(2), p.focus_ring);
            }
            let ink = if hot && id == Close {
                p.danger_ink
            } else if hot {
                p.lit_ink
            } else if on {
                p.accent_fg
            } else if caption {
                // Shown only under the pointer, so they are wanted in a window behind too.
                p.muted
            } else {
                p.text
            };
            let name = match id {
                Title => {
                    if r.right - r.left > px(12) {
                        let area = RECT {
                            right: r.right - px(8),
                            ..r
                        };
                        label(dc, area, &self.title.borrow(), semibold.0, p.text, DT_LEFT);
                    }
                    continue;
                }
                Tab(i) => {
                    self.draw_tab(dc, r, i, font.0, semibold.0, p);
                    continue;
                }
                TabList => "down",
                Leaf => {
                    leaf(dc, r, px(20));
                    continue;
                }
                Page | Position => {
                    label(
                        dc,
                        r,
                        &self.position.borrow(),
                        num.0,
                        if hot && id == Page { p.lit_ink } else { p.text },
                        DT_CENTER,
                    );
                    continue;
                }
                Actual => {
                    if let Some(zoom) = self.zoom.get() {
                        label(dc, r, &format!("{zoom}%"), num.0, ink, DT_CENTER);
                    }
                    continue;
                }
                Glass => {
                    self.track_glass(dc, r, h, num.0, p);
                    continue;
                }
                New | ZoomIn => "plus",
                ZoomOut => "minus",
                Fit => "fit-page",
                Pin if on => "pin-on",
                Pin => "pin",
                More => "more",
                Min => "minimize",
                Max if unsafe { IsZoomed(self.owner) }.as_bool() => "restore",
                Max => "maximize",
                Close | CloseTab(_) => "close",
                PhotoPrev => "left",
                PhotoNext => "right",
            };
            glyph::plain(
                dc,
                r,
                name,
                ink,
                if caption { px(16) } else { m.tool(GLYPH).max(px(13)).min(r.right - r.left - px(2)) },
            );
        }
        if head {
            let mark = self.indicator(&items, now);
            let stroke = px(2);
            if mark.width > 0 && let Some((_, end)) = items.iter().find(|(id, _)| *id == New) {
                // Closing or moving a tab can shorten the plate within this frame.
                let width = mark.width.min(end.left - px(40));
                if width > 0 {
                    let x = (mark.x - width / 2).clamp(px(40), end.left - width);
                    let r = rect(x, h - stroke - px(3), width, stroke);
                    veil(dc, r, stroke / 2, theme.lit, 1.);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_glide_continues_from_the_visible_marker_on_reversal() {
        use std::time::Duration;
        let m = layout::Metrics { dpi: 96, size: 100 };
        let items = m.head(900, TOP, 3, 0, 0);
        let first = Indicator::target(&items, 0, m);
        let last = Indicator::target(&items, 2, m);
        let time = Duration::from_millis(TAB_MS.into());
        let partial = first.towards(last, time / 3);
        assert!(first.x < partial.x && partial.x < last.x);
        assert_eq!(partial.towards(first, Duration::ZERO), partial);
        assert_eq!(partial.towards(first, time), first);
        assert_eq!(first.towards(last, time * 2), last);
        let single = Indicator::target(&m.head(900, TOP, 1, 0, 88), 0, m);
        assert_eq!(single.width, 0);
        assert_eq!(last.towards(single, time), single);
    }

    #[test]
    fn empty_space_stays_clear_between_viewer_groups() {
        for dpi in [96, 120, 144, 192] {
            for size in [50, 100, 150] {
                let m = layout::Metrics { dpi, size };
                let (head, foot) = layout::heights(size);
                for width in [260, 320, 536, 660, 800, 1280] {
                    let w = m.px(width);
                    for (items, h) in [
                        (m.head(w, m.px(head), 1, 0, m.px(120)), m.px(head)),
                        (m.head(w, m.px(head), 10, 2, 0), m.px(head)),
                        (m.foot(w, m.px(foot), true, true, true), m.px(foot)),
                        (m.foot(w, m.px(foot), true, false, true), m.px(foot)),
                    ] {
                        let mut prior = -1;
                        for plate in plates(&items, h).into_iter().flatten() {
                            assert!(plate.left > prior && plate.right <= w);
                            prior = plate.right;
                        }
                    }
                }
            }
        }
    }
}
