//! Small, DPI-aware frame around the Windows plain-text control.
#[path = "menu.rs"]
mod menu;

use super::*;
use windows::Win32::Graphics::Dwm::{
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};

pub(super) fn rgb(c: u32) -> COLORREF {
    COLORREF(c.swap_bytes() & 0x00ff_ffff)
}

pub(super) fn frame(hwnd: HWND, kind: Kind) {
    unsafe {
        let dark = i32::from(kind != Kind::Light);
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
    }
}

pub(super) fn place(hwnd: HWND, kind: Kind) {
    frame(hwnd, kind);
    unsafe {
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() {
            return;
        }
        let r = m.rcWork;
        let dpi = GetDpiForWindow(hwnd) as i32;
        let w = (536 * dpi / 96).min(r.right - r.left);
        let h = (382 * dpi / 96).min(r.bottom - r.top);
        let mut last = RECT::default();
        let mut x = r.left + (r.right - r.left - w) / 2;
        let mut y = r.top + (r.bottom - r.top - h) / 2;
        // Cascade new notes instead of completely hiding the current one.
        let fg = GetForegroundWindow();
        let mut class = [0; 32];
        let n = GetClassNameW(fg, &mut class);
        if class[..n.max(0) as usize].iter().copied().eq("SkyleafNote".encode_utf16())
            && GetWindowRect(fg, &mut last).is_ok()
            && !IsIconic(fg).as_bool()
        {
            let offset = 30 * dpi / 96;
            if last.left >= r.left
                && last.top >= r.top
                && last.left + w + offset <= r.right
                && last.top + h + offset <= r.bottom
            {
                x = last.left + offset;
                y = last.top + offset;
            }
        }
        let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED);
    }
}

struct Button {
    id: usize,
    rect: RECT,
    label: &'static str,
    hint: &'static str,
}

impl Note {
    pub(super) fn px(&self, dip: i32) -> i32 {
        (dip * unsafe { GetDpiForWindow(self.hwnd) } as i32 + 48) / 96
    }

    pub(super) fn bounds(&self) -> RECT {
        let mut rect = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rect);
        }
        rect
    }

    pub(super) fn repaint(&self) {
        let mut r = self.bounds();
        let h = r.bottom;
        unsafe {
            r.bottom = self.top();
            let _ = InvalidateRect(Some(self.hwnd), Some(&r), false);
            r.top = h - self.px(58);
            r.bottom = h;
            let _ = InvalidateRect(Some(self.hwnd), Some(&r), false);
        }
    }

    pub(super) fn redraw_all(&self) {
        unsafe {
            let _ = RedrawWindow(Some(self.hwnd), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
        }
    }

    pub(super) fn top(&self) -> i32 {
        self.px(if self.clean.get() { 36 } else { 44 })
    }

    pub(super) fn layout(&self) {
        let r = self.bounds();
        let pad = (r.right / 14).clamp(self.px(20), self.px(36));
        let top = self.top() + self.px(if self.clean.get() { 5 } else { 14 });
        let bottom = r.bottom - self.px(58);
        unsafe {
            if self.finding.get() {
                let _ = SetWindowPos(
                    self.find,
                    None,
                    self.px(58),
                    r.bottom - self.px(34),
                    (r.right - self.px(172)).max(1),
                    self.px(23),
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
            let _ = SetWindowPos(
                self.edit,
                None,
                pad,
                top,
                (r.right - 2 * pad).max(1),
                (bottom - top).max(1),
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
        self.redraw_all();
    }

    // Idle notes reserve narrow margins, so revealing the tools never moves text or the caret.
    fn buttons(&self, r: RECT) -> [Button; 12] {
        let top = (self.top() - self.px(32)) / 2;
        let head = |id, label, hint, i| {
            let right = r.right - self.px(7 + 32 * i);
            Button { id, label, hint, rect: RECT { left: right - self.px(32), right, top, bottom: top + self.px(32) } }
        };
        let y = r.bottom - self.px(32);
        let width = (r.right - self.px(32)).min(self.px(388));
        let button = self.px(32);
        let mut left = (r.right - width) / 2;
        let mut next = |id, label, hint, size| {
            let rect = RECT { left, top: y - button / 2, right: left + size, bottom: y + button / 2 };
            left += size;
            Button { id, label, hint, rect }
        };
        let mut items = [
            head(CLOSE, "\u{e8bb}", "Close window  ·  Alt+F4", 0),
            head(MINIMIZE, "\u{e921}", "Minimize", 1),
            head(MORE, "\u{e712}", "More  ·  F10", 2),
            head(THEME, "\u{e793}", "App theme", 3),
            next(NEW, "\u{e710}", "New tab  ·  Ctrl+N", button),
            next(OPEN, "\u{e838}", "Open  ·  Ctrl+O", button),
            next(SAVE, "\u{e74e}", "Save  ·  Ctrl+S", button),
            next(VOICE, "\u{e720}", "Voice typing  ·  Win+H", button),
            next(FIND, "\u{e721}", "Find  ·  Ctrl+F", button),
            next(CLEAN, if self.clean.get() { "\u{e73f}" } else { "\u{e740}" }, "Clean view  ·  Ctrl+Shift+F", button),
            next(
                PIN,
                if self.pinned.get() { "\u{e840}" } else { "\u{e718}" },
                "Always on top  ·  Ctrl+Shift+T",
                button,
            ),
            next(OPACITY, "", "Opacity  ·  Ctrl+Shift+O", width - 7 * button),
        ];
        if self.finding.get() {
            for b in &mut items[4..] {
                b.rect = RECT::default();
            }
            for (i, (id, label)) in
                [(PREV, "\u{e70e}"), (NEXT, "\u{e70d}"), (DISMISS, "\u{e8bb}")].into_iter().enumerate()
            {
                let x = r.right - self.px(104 - i as i32 * 32);
                items[i + 4] = Button {
                    id,
                    label,
                    hint: "",
                    rect: RECT {
                        left: x,
                        right: x + self.px(30),
                        top: r.bottom - self.px(38),
                        bottom: r.bottom - self.px(8),
                    },
                };
            }
        }
        items
    }

    pub(super) fn voice_anchor(&self) -> Option<POINT> {
        let r = self.buttons(self.bounds()).into_iter().find(|b| b.id == VOICE && b.rect.right > b.rect.left)?.rect;
        let mut pt = POINT { x: (r.left + r.right) / 2, y: r.top - self.px(6) };
        unsafe { ClientToScreen(self.hwnd, &mut pt) }.as_bool().then_some(pt)
    }

    fn track(&self, rect: RECT) -> (i32, i32) {
        (rect.left + self.px(13), rect.right - self.px(48))
    }

    pub(super) fn slide(&self, x: i32) {
        let (a, b) = self.track(self.buttons(self.bounds())[11].rect);
        if b <= a {
            return;
        }
        let value = crate::settings::opacity_at((x - a) as f32 / (b - a) as f32);
        if value != self.alpha.get() {
            self.change_opacity(value);
            self.repaint();
        }
    }

    pub(super) fn reveal(&self) {
        if !self.clean.get() {
            return;
        }
        if !self.revealed.replace(true) {
            self.repaint();
        }
        unsafe {
            SetTimer(Some(self.hwnd), HIDE_TOOLS, 1600, None);
        }
    }

    pub(super) fn hide_tools(&self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), HIDE_TOOLS);
        }
        self.key_focus.set(0);
        self.pin_notice.set(false);
        if self.revealed.replace(false) {
            self.hover.set(0);
            self.repaint();
        }
    }

    pub(super) fn tools_visible(&self) -> bool {
        !self.clean.get() || self.revealed.get() || self.finding.get()
    }

    pub(super) fn toolbar_order(&self) -> Vec<usize> {
        let items = self.buttons(self.bounds());
        items[..4]
            .iter()
            .rev()
            .chain(items[4..].iter())
            .filter(|b| b.rect.left < b.rect.right && b.rect.top < b.rect.bottom)
            .map(|b| b.id)
            .collect()
    }

    pub(super) fn button_at(&self, p: POINT) -> usize {
        self.buttons(self.bounds())
            .into_iter()
            .find(|b| {
                let r = b.rect;
                (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y)
            })
            .map_or(0, |b| b.id)
    }

    pub(super) fn hit(&self, pt: POINT) -> u32 {
        let r = self.bounds();
        let edge = self.px(5);
        if !unsafe { IsZoomed(self.hwnd) }.as_bool() {
            let left = pt.x < edge;
            let right = pt.x >= r.right - edge;
            if pt.y < edge {
                return if left {
                    HTTOPLEFT
                } else if right {
                    HTTOPRIGHT
                } else {
                    HTTOP
                };
            }
            if pt.y >= r.bottom - edge {
                return if left {
                    HTBOTTOMLEFT
                } else if right {
                    HTBOTTOMRIGHT
                } else {
                    HTBOTTOM
                };
            }
            if left {
                return HTLEFT;
            }
            if right {
                return HTRIGHT;
            }
        }
        if pt.y < self.top() && self.button_at(pt) == 0 { HTCAPTION } else { HTCLIENT }
    }

    /// Both the tab painter and the hit test use the same title region.
    pub(super) fn tab_span(&self) -> (i32, i32) {
        let r = self.bounds();
        let clean = self.clean.get();
        let left = if clean {
            (r.right / 14).clamp(self.px(20), self.px(36))
        } else if r.right >= self.px(390) {
            self.px(15) + self.px(20) + self.px(8)
        } else {
            self.px(15)
        };
        let limit = if !self.has_tabs() && !clean && !self.finding.get() && r.right > self.px(474) {
            r.right - self.px(328)
        } else {
            self.buttons(r)[3].rect.left - self.px(6)
        };
        let end = if clean && self.pin_notice.get() && r.right >= self.px(414) { limit - self.px(120) } else { limit };
        (left, end)
    }

    pub(super) fn draw(&self, dc: HDC) {
        if dc.is_invalid() {
            return;
        }
        let p = self.palette();
        let r = self.bounds();
        let clean = self.clean.get();
        let buttons = self.buttons(r);
        let hot = self.hover.get();
        let at = |left, top, right, bottom| RECT { left, top, right, bottom };
        unsafe {
            self.paper_background(dc, r);
            self.draw_scroll(dc);
            // Scroll fading only invalidates the gutter. Reuse the button pixels
            // already on the window when neither edge needs a repaint.
            if !RectVisible(dc, &at(0, 0, r.right, self.top())).as_bool()
                && !RectVisible(dc, &at(0, r.bottom - self.px(58), r.right, r.bottom)).as_bool()
            {
                return;
            }
            if !self.tools_visible() {
                if self.dirty.get() {
                    let k = self.px(4);
                    tile(dc, at(r.right - 5 * k, r.bottom - 5 * k, r.right - 4 * k, r.bottom - 4 * k), k, p.accent);
                }
                return;
            }
            if !clean {
                fill(dc, at(0, 0, r.right, self.top()), p.bg);
                fill(dc, at(0, self.top() - 1, r.right, self.top()), p.border);
            }
            let _ = SetBkMode(dc, TRANSPARENT);
            let face = |sz, weight, font| face(self.px(sz), weight, font);
            let glyph = face(16, 400, w!("Segoe MDL2 Assets"));
            let title = face(14, 600, w!("Segoe UI"));
            let small = face(12, 400, w!("Segoe UI"));
            let label = |rect, s: &str, font, color, align| label(dc, rect, s, font, color, align);
            let (left, end) = self.tab_span();
            if !clean && r.right >= self.px(390) {
                let sz = self.px(20);
                let _ = DrawIconEx(dc, self.px(15), (self.top() - sz) / 2, self.icon, sz, sz, 0, None, DI_NORMAL);
            }
            if !self.draw_tabs(dc, left, end) {
                let caption = if self.dirty.get() { format!("•  {}", self.name()) } else { self.name() };
                label(at(left, 0, end, self.top()), &caption, title, p.text, DT_LEFT);
            }
            if clean && self.pin_notice.get() && r.right >= self.px(414) {
                let right = end + self.px(114);
                let badge = at(right - self.px(108), self.px(7), right, self.top() - self.px(7));
                label(
                    badge,
                    if self.pinned.get() { "Pinned on top" } else { "Unpinned" },
                    small,
                    p.accent_fg,
                    DT_CENTER,
                );
            }
            if self.finding.get() {
                label(
                    at(self.px(10), r.bottom - self.px(38), self.px(56), r.bottom - self.px(8)),
                    if self.missing.get() { "No hits" } else { "Find" },
                    small,
                    if self.missing.get() { p.err_text } else { p.accent_fg },
                    DT_CENTER,
                );
                fill(
                    dc,
                    at(self.px(56), r.bottom - self.px(10), r.right - self.px(112), r.bottom - self.px(9)),
                    p.accent,
                );
            } else {
                let target = if self.key_focus.get() != 0 { self.key_focus.get() } else { hot };
                let hint = buttons.iter().find(|b| b.id == target).map(|b| b.hint);
                if !self.has_tabs() && !clean && r.right > self.px(474) {
                    let status = if let Some(hint) = hint {
                        hint.to_owned()
                    } else {
                        let state = if self.dirty.get() {
                            "Unsaved"
                        } else if self.draft_saved.get() {
                            "Draft saved"
                        } else if self.path.borrow().is_some() {
                            "Saved"
                        } else {
                            "New note"
                        };
                        if self.zoom.get() == 100 {
                            state.to_owned()
                        } else {
                            format!("{state}  ·  Zoom {}%", self.zoom.get())
                        }
                    };
                    label(
                        at(r.right - self.px(322), 0, buttons[3].rect.left - self.px(10), self.top()),
                        &status,
                        small,
                        p.muted,
                        DT_RIGHT,
                    );
                }
            }
            let ink = buttons.each_ref().map(|b| {
                let active = (b.id == PIN && self.pinned.get()) || (b.id == SAVE && self.dirty.get());
                if b.id == hot && b.id == CLOSE {
                    p.err_text
                } else if active || b.id == hot || self.key_focus.get() == b.id {
                    p.accent_fg
                } else {
                    p.text
                }
            });
            for (b, color) in buttons.iter().zip(ink) {
                if b.rect.right <= b.rect.left {
                    continue;
                }
                let icon = if b.id == THEME { self.appearance.get().icon() } else { b.id };
                if b.id != OPACITY
                    && !glyph::draw(
                        dc,
                        b.rect,
                        icon,
                        color,
                        self.px(20),
                        self.appearance.get().kind != Kind::Light,
                        self.pinned.get(),
                    )
                {
                    label(b.rect, b.label, glyph, color, DT_CENTER);
                }
                if self.key_focus.get() == b.id {
                    let pen = CreatePen(PS_SOLID, self.px(2), rgb(p.focus_ring));
                    let old = SelectObject(dc, pen.into());
                    let brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
                    let rr = b.rect;
                    let diameter = self.px(8);
                    let _ = RoundRect(dc, rr.left, rr.top, rr.right, rr.bottom, diameter, diameter);
                    SelectObject(dc, brush);
                    SelectObject(dc, old);
                    let _ = DeleteObject(pen.into());
                }
                if b.id == OPACITY {
                    let (x, end) = self.track(b.rect);
                    let center = (b.rect.top + b.rect.bottom) / 2;
                    let value = self.alpha.get();
                    let knob = x + (end - x) * (value as i32 - 50) / 50;
                    let h = (self.px(3) + 1) / 2;
                    let k = self.px(7);
                    tile(dc, at(x, center - h, end, center + h), 2 * h, p.border_strong);
                    if knob > x {
                        tile(dc, at(x, center - h, knob, center + h), 2 * h, p.accent);
                    }
                    material::thumb(dc, knob, center, k, self.px(1), p.border_strong);
                    label(
                        at(end + self.px(6), b.rect.top, b.rect.right, b.rect.bottom),
                        &format!("{value}%"),
                        small,
                        color,
                        DT_CENTER,
                    );
                }
            }
            for f in [glyph, title, small] {
                let _ = DeleteObject(f.into());
            }
        }
    }
}

fn face(height: i32, weight: i32, font: PCWSTR) -> HFONT {
    unsafe {
        CreateFontW(
            -height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            font,
        )
    }
}

fn label(dc: HDC, mut rect: RECT, s: &str, font: HFONT, color: u32, align: DRAW_TEXT_FORMAT) {
    unsafe {
        let old = SelectObject(dc, font.into());
        SetTextColor(dc, rgb(color));
        let mut chars = s.encode_utf16().collect::<Vec<_>>();
        DrawTextW(dc, &mut chars, &mut rect, align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
        SelectObject(dc, old);
    }
}

pub(super) fn fill(dc: HDC, rect: RECT, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(rgb(color));
        FillRect(dc, &rect, brush);
        let _ = DeleteObject(brush.into());
    }
}

fn tile(dc: HDC, rect: RECT, diameter: i32, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(rgb(color));
        let old = SelectObject(dc, brush.into());
        let pen = SelectObject(dc, GetStockObject(NULL_PEN));
        let _ = RoundRect(dc, rect.left, rect.top, rect.right, rect.bottom, diameter, diameter);
        SelectObject(dc, pen);
        SelectObject(dc, old);
        let _ = DeleteObject(brush.into());
    }
}
