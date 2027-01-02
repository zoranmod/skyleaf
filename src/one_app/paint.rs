//! Draw both external rows over the same material as a Notes menu. Never read
//! the desktop in WM_PAINT and never retain the backdrop while the tools sleep.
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

impl State {
    pub(super) fn sample_glass(&self, rows: [RECT; 2], refresh: bool) {
        let mut samples = [None, None];
        if self.glass_allowed.get() {
            let scale = self.dpi() as f32 / 96.;
            let kind = self.kind.get();
            for (i, r) in rows.into_iter().enumerate() {
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                if i64::from(w) * i64::from(h) > 4_194_304 {
                    continue;
                }
                let shot = if refresh {
                    crate::glass::take_behind(self.windows.get()[i], scale, kind)
                } else {
                    crate::glass::take_screen((r.left, r.top, w, h), scale, kind)
                };
                samples[i] = shot.and_then(|s| material::materialize(&s, w, h)).map(Rc::new);
            }
        }
        self.backgrounds.replace(samples);
    }
    pub(super) fn reset_glass(&self) {
        self.backgrounds.take();
        self.timer(FROST, 75)
    }
    fn hover_value(&self, id: Target) -> f32 {
        let hot = self.hot.get() == Some(id);
        if let Some((start, from, ms)) = self.hover.get() {
            let left = (1. - (start.elapsed().as_secs_f32() * 1000. / ms as f32).clamp(0., 1.)).powi(3);
            if from == Some(id) {
                return left;
            }
            if hot {
                return 1. - left;
            }
        }
        if hot { 1. } else { 0. }
    }
    fn track_glass(&self, dc: HDC, r: RECT, h: i32, font: HFONT, space: i32) {
        let m = self.metrics();
        let p = palette(self.kind.get());
        if !self.glass_allowed.get() || self.glass_floor.get() == 100 {
            let why = if r.right - r.left >= m.tool(123).max(m.px(105)) {
                "Transparency off"
            } else {
                "Glass off"
            };
            label(dc, r, why, font, p.muted, DT_CENTER);
            return;
        }
        let (left, right) = (r.left + m.tool(10), r.right - m.tool(10));
        let value = self.value.get().clamp(MIN_GLASS, 100);
        let x = left + (right - left) * i32::from(value - MIN_GLASS) / 90;
        let height = m.tool(3).max(2);
        let bar = |end| rect(left, (h - height) / 2, end - left, height);
        veil(dc, bar(right), height / 2, p.text, 0.26);
        if x > left {
            veil(dc, bar(x), height / 2, p.lit, 1.);
        }
        let floor = self.glass_floor.get();
        if floor > MIN_GLASS {
            let limit = left + (right - left) * i32::from(floor - MIN_GLASS) / 90;
            let tick = m.tool(8).max(m.px(6));
            fill(dc, rect(limit, (h - tick) / 2, m.px(1), tick), p.muted);
        }
        material::thumb(dc, x, h / 2, m.tool(7).max(m.px(5)), m.px(1), p.border_strong);
        if self.hot.get() == Some(Glass)
            || self.focus.get() == Some(Glass)
            || self.down.get() == Some(Glass)
            || self.show_value.get()
        {
            let width = m.tool(46).max(m.px(35));
            let label_area = if space >= width {
                rect(r.right, 0, width, h)
            } else {
                rect(x - width / 2, 0, width, h / 2 - m.tool(6))
            };
            label(dc, label_area, &format!("{value}%"), font, p.text, DT_CENTER);
        }
    }
    fn draw_tab(&self, dc: HDC, r: RECT, i: usize, font: HFONT, selected: HFONT) {
        let m = self.metrics();
        let p = palette(self.kind.get());
        let current = i == self.current.get();
        let on = matches!(self.hot.get(),Some(Tab(j)|CloseTab(j)) if i==j) || self.focus.get() == Some(Tab(i));
        let close = m.tab_close(r);
        let end = if on { close.left } else { r.right };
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
        if current {
            let stroke = m.px(2);
            fill(
                dc,
                rect(r.left + m.px(3), r.bottom - stroke, r.right - r.left - m.px(6), stroke),
                p.lit,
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
                if hot { p.err_text } else { p.muted },
                m.tool(14).max(m.px(11)),
            );
        }
    }
    pub(super) fn draw(&self, head: bool, dc: HDC, w: i32, h: i32) {
        let m = self.metrics();
        let px = |n| m.px(n);
        let p = palette(self.kind.get());
        let Some(buffer) = Dib::new(w, h) else { return };
        let d = buffer.dc;
        let backdrop = self.backgrounds.borrow()[usize::from(!head)].clone();
        let painted = backdrop.is_some_and(|bd| unsafe {
            StretchBlt(d, 0, 0, w, h, Some(bd.dc), 0, 0, bd.size.0, bd.size.1, SRCCOPY).as_bool()
        });
        if !painted {
            fill(d, rect(0, 0, w, h), p.surface)
        }
        let line = rect(0, if head { h - 1 } else { 0 }, w, 1);
        fill(d, line, p.border);
        unsafe {
            let _ = SetBkMode(d, TRANSPARENT);
        }
        let num = Font::numbers(m.tool(12).max(px(10)));
        let font = Font::new(m.tool(13).max(px(10)), 400);
        let semibold = Font::new(m.tool(13).max(px(10)), 600);
        let items = self.targets(head, w, h);
        let right = items
            .iter()
            .find(|(id, _)| matches!(id, Fit | ZoomOut))
            .map_or(w, |(_, r)| r.left);
        let visible = items.iter().filter(|(id, _)| matches!(id, Tab(_))).count();
        let active = unsafe { GetForegroundWindow() == self.owner };
        for (id, r) in items {
            let focused = self.focus.get() == Some(id);
            let hot = self.hot.get() == Some(id);
            let on = id == Pin && self.pinned.get();
            let amount = self.hover_value(id);
            let caption = matches!(id, Min | Max | Close);
            if (on || amount > 0.) && !matches!(id, Title | Position | Glass) {
                let edge = if caption { px(26) } else { m.tool(26).max(px(19)) };
                let width = if matches!(id, Tab(_) | TabList | Page | Actual) {
                    (r.right - r.left - px(4)).max(1)
                } else {
                    edge
                };
                let tile = rect((r.left + r.right - width) / 2, (h - edge) / 2, width, edge);
                let radius = px(if caption { 7 } else { 6 });
                veil(
                    d,
                    tile,
                    radius,
                    if id == Close { p.danger } else { p.lit },
                    if on { 0.16 + amount * 0.11 } else { amount * 0.21 },
                );
            }
            if focused {
                ring(d, inset(r, px(2)), px(6), px(2), p.focus_ring);
            }
            let ink = if hot && id == Close {
                p.err_text
            } else if hot || on {
                p.accent_fg
            } else if caption && !active {
                p.disabled
            } else {
                p.text
            };
            let name = match id {
                Title => {
                    label(
                        d,
                        RECT {
                            left: r.left + px(6),
                            ..r
                        },
                        &self.title.borrow(),
                        semibold.0,
                        p.text,
                        DT_LEFT,
                    );
                    continue;
                }
                Tab(i) => {
                    self.draw_tab(d, r, i, font.0, semibold.0);
                    continue;
                }
                TabList => {
                    let n = self.tabs.borrow().len().saturating_sub(visible);
                    label(d, r, &format!("+{n}"), num.0, ink, DT_CENTER);
                    continue;
                }
                Leaf => {
                    leaf(d, r, px(20));
                    continue;
                }
                Page | Position => {
                    label(
                        d,
                        r,
                        &self.position.borrow(),
                        num.0,
                        if hot && id == Page { p.accent_fg } else { p.muted },
                        DT_CENTER,
                    );
                    continue;
                }
                Actual => {
                    label(d, r, &format!("{}%", self.zoom.get()), num.0, ink, DT_CENTER);
                    continue;
                }
                Glass => {
                    self.track_glass(d, r, h, num.0, right - r.right);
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
                d,
                r,
                name,
                ink,
                if caption { px(16) } else { m.tool(GLYPH).max(px(13)) },
            );
        }
        unsafe {
            let _ = BitBlt(dc, 0, 0, w, h, Some(d), 0, 0, SRCCOPY);
        }
    }
}
