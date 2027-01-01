//! Small, DPI-aware frame around the Windows plain-text control.
use super::*;
use windows::Win32::Graphics::Dwm::{
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};

pub(super) fn rgb(c: u32) -> COLORREF {
    COLORREF(c.swap_bytes() & 0x00ff_ffff)
}

pub(super) fn place(hwnd: HWND, kind: Kind) {
    unsafe {
        let dark = i32::from(kind != Kind::Light);
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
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
            let _ = RedrawWindow(Some(self.hwnd), None, None, RDW_INVALIDATE | RDW_ALLCHILDREN);
        }
    }

    fn top(&self) -> i32 {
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
    fn buttons(&self, r: RECT) -> [Button; 10] {
        let top = (self.top() - self.px(28)) / 2;
        let head = |id, label, hint, i| {
            let right = r.right - self.px(8 + 32 * i);
            Button { id, label, hint, rect: RECT { left: right - self.px(30), right, top, bottom: top + self.px(28) } }
        };
        let y = r.bottom - self.px(32);
        let width = (r.right - self.px(32)).min(self.px(356));
        let button = self.px(32);
        let mut left = (r.right - width) / 2;
        let mut next = |id, label, hint, size| {
            let rect = RECT { left, top: y - button / 2, right: left + size, bottom: y + button / 2 };
            left += size;
            Button { id, label, hint, rect }
        };
        let mut items = [
            head(CLOSE, "\u{e8bb}", "Close  ·  Ctrl+W", 0),
            head(MINIMIZE, "\u{e921}", "Minimize", 1),
            head(MORE, "\u{e712}", "More  ·  F10", 2),
            next(NEW, "\u{e710}", "New note  ·  Ctrl+N", button),
            next(OPEN, "\u{e838}", "Open  ·  Ctrl+O", button),
            next(SAVE, "\u{e74e}", "Save  ·  Ctrl+S", button),
            next(FIND, "\u{e721}", "Find  ·  Ctrl+F", button),
            next(CLEAN, if self.clean.get() { "\u{e73f}" } else { "\u{e740}" }, "Clean view  ·  Ctrl+Shift+F", button),
            next(PIN, if self.pinned.get() { "\u{e840}" } else { "\u{e718}" }, "Pin on top  ·  Ctrl+Shift+T", button),
            next(OPACITY, "", "Opacity  ·  Ctrl+Shift+O", width - 6 * button),
        ];
        if self.finding.get() {
            for b in &mut items[3..] {
                b.rect = RECT::default();
            }
            for (i, (id, label)) in
                [(PREV, "\u{e70e}"), (NEXT, "\u{e70d}"), (DISMISS, "\u{e8bb}")].into_iter().enumerate()
            {
                let x = r.right - self.px(104 - i as i32 * 32);
                items[i + 3] = Button {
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

    fn track(&self, rect: RECT) -> (i32, i32) {
        (rect.left + self.px(13), rect.right - self.px(48))
    }

    pub(super) fn slide(&self, x: i32) {
        let (a, b) = self.track(self.buttons(self.bounds())[9].rect);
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
        self.pin_notice.set(false);
        if self.revealed.replace(false) {
            self.hover.set(0);
            self.repaint();
        }
    }

    pub(super) fn tools_visible(&self) -> bool {
        !self.clean.get() || self.revealed.get() || self.finding.get()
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

    pub(super) fn edit_menu(&self, pt: POINT) {
        use windows::Win32::UI::Controls::{EM_CANUNDO, EM_UNDO};
        unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };
            let mut sel = CHARRANGE::default();
            self.send(EM_EXGETSEL, 0, &mut sel as *mut _ as isize);
            let selected = sel.cpMin != sel.cpMax;
            for (id, label, enabled) in [
                (EM_UNDO, "Undo\tCtrl+Z", self.send(EM_CANUNDO, 0, 0) != 0),
                (EM_REDO, "Redo\tCtrl+Y", self.send(EM_CANREDO, 0, 0) != 0),
                (0, "", true),
                (WM_CUT, "Cut\tCtrl+X", selected),
                (WM_COPY, "Copy\tCtrl+C", selected),
                (WM_PASTE, "Paste\tCtrl+V", self.send(EM_CANPASTE, 0, 0) != 0),
                (0, "", true),
                (EM_SETSEL, "Select all\tCtrl+A", true),
            ] {
                let flags = if id == 0 {
                    MF_SEPARATOR
                } else if enabled {
                    MF_STRING
                } else {
                    MF_GRAYED
                };
                let _ = AppendMenuW(menu, flags, id as usize, &HSTRING::from(label));
            }
            let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, pt.x, pt.y, None, self.hwnd, None).0 as u32;
            let _ = DestroyMenu(menu);
            if cmd != 0 {
                self.send(cmd, 0, if cmd == EM_SETSEL { -1 } else { 0 });
            }
        }
    }

    pub(super) fn menu(&self) -> usize {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else { return 0 };
            let r = self.buttons(self.bounds())[2].rect;
            let mut anchor = POINT { x: r.right, y: r.bottom + self.px(3) };
            let _ = ClientToScreen(self.hwnd, &mut anchor);
            for (id, label) in [
                (NEW, "New note\tCtrl+N"),
                (OPEN, "Open…\tCtrl+O"),
                (SAVE, "Save\tCtrl+S"),
                (SAVE_AS, "Save as…\tF12"),
                (FIND, "Find…\tCtrl+F"),
                (TASK, "Toggle checklist item\tCtrl+Enter"),
                (0, ""),
                (PIN, "Pin on top\tCtrl+Shift+T"),
                (OPACITY, "Cycle opacity\tCtrl+Shift+O"),
                (CLEAN, if self.clean.get() { "Exit clean view\tEsc" } else { "Clean view\tCtrl+Shift+F" }),
                (0, ""),
                (BIGGER, "Zoom in\tCtrl++"),
                (SMALLER, "Zoom out\tCtrl+−"),
                (RESET, "Actual size\tCtrl+0"),
            ] {
                let flags = if id == 0 {
                    MF_SEPARATOR
                } else if (id == PIN && self.pinned.get()) || (id == CLEAN && self.clean.get()) {
                    MF_CHECKED
                } else {
                    MF_STRING
                };
                let _ = AppendMenuW(menu, flags, id, &HSTRING::from(label));
            }
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTALIGN,
                anchor.x,
                anchor.y,
                None,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            cmd.0 as usize
        }
    }

    pub(super) fn draw(&self, dc: HDC) {
        if dc.is_invalid() {
            return;
        }
        let p = self.palette;
        let r = self.bounds();
        let clean = self.clean.get();
        let buttons = self.buttons(r);
        let hot = self.hover.get();
        let at = |left, top, right, bottom| RECT { left, top, right, bottom };
        unsafe {
            self.paper_background(dc, r);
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
            let face = |sz, weight, font| {
                CreateFontW(
                    -self.px(sz),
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
            };
            let glyph = face(14, 400, w!("Segoe MDL2 Assets"));
            let title = face(14, 600, w!("Segoe UI"));
            let small = face(12, 400, w!("Segoe UI"));
            let label = |mut rect: RECT, s: &str, font: HFONT, color: u32, align| {
                let old = SelectObject(dc, font.into());
                SetTextColor(dc, rgb(color));
                let mut chars = s.encode_utf16().collect::<Vec<_>>();
                DrawTextW(
                    dc,
                    &mut chars,
                    &mut rect,
                    align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                SelectObject(dc, old);
            };
            let mut left = if clean { (r.right / 14).clamp(self.px(20), self.px(36)) } else { self.px(15) };
            if !clean && r.right >= self.px(390) {
                let sz = self.px(20);
                let _ = DrawIconEx(dc, left, (self.top() - sz) / 2, self.icon, sz, sz, 0, None, DI_NORMAL);
                left += sz + self.px(8);
            }
            let caption = if self.dirty.get() { format!("•  {}", self.name()) } else { self.name() };
            let limit = if !clean && !self.finding.get() && r.right > self.px(474) {
                r.right - self.px(296)
            } else {
                buttons[2].rect.left - self.px(6)
            };
            let end =
                if clean && self.pin_notice.get() && r.right >= self.px(414) { limit - self.px(120) } else { limit };
            label(at(left, 0, end, self.top()), &caption, title, if clean { p.muted } else { p.text }, DT_LEFT);
            if clean && self.pin_notice.get() && r.right >= self.px(414) {
                let right = limit - self.px(6);
                let badge = at(right - self.px(108), self.px(7), right, self.top() - self.px(7));
                tile(dc, badge, self.px(22), p.accent_soft);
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
                let bar = at(
                    buttons[3].rect.left - self.px(6),
                    buttons[3].rect.top - self.px(5),
                    buttons[9].rect.right + self.px(6),
                    buttons[3].rect.bottom + self.px(5),
                );
                let radius = self.px(24);
                if !self.glass || !material::plate(dc, bar, radius / 2, self.px(5), self.kind == Kind::Dark) {
                    tile(dc, bar, radius, p.border);
                    let inner = at(bar.left + 1, bar.top + 1, bar.right - 1, bar.bottom - 1);
                    tile(dc, inner, radius - 1, p.bg);
                }
                let hint = buttons.iter().find(|b| b.id == hot).map(|b| b.hint);
                if !clean && r.right > self.px(474) {
                    let status = if let Some(hint) = hint {
                        hint.to_owned()
                    } else {
                        let state = if self.dirty.get() {
                            "Unsaved"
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
                        at(r.right - self.px(290), 0, buttons[2].rect.left - self.px(10), self.top()),
                        &status,
                        small,
                        p.muted,
                        DT_RIGHT,
                    );
                }
            }
            for b in buttons {
                if b.rect.right <= b.rect.left {
                    continue;
                }
                let on = (b.id == PIN && self.pinned.get()) || (b.id == SAVE && self.dirty.get());
                let round = clean && matches!(b.id, MORE | MINIMIZE | CLOSE);
                if round && b.id != hot && self.glass {
                    let k = self.px(2);
                    let cap = at(
                        b.rect.left + k + self.px(1),
                        b.rect.top + k,
                        b.rect.right - k - self.px(1),
                        b.rect.bottom - k,
                    );
                    material::plate(dc, cap, self.px(12), 0, self.kind == Kind::Dark);
                }
                let color = if b.id == OPACITY {
                    p.muted
                } else if b.id == hot || on {
                    let (bg, ink) = if b.id == CLOSE { (p.err_bg, p.err_text) } else { (p.accent_soft, p.accent_fg) };
                    let k = self.px(1);
                    let area = at(b.rect.left + k, b.rect.top + k, b.rect.right - k, b.rect.bottom - k);
                    if on {
                        tile(dc, area, self.px(12), p.accent_soft_border);
                    }
                    let inset = if on { 1 } else { 0 };
                    tile(
                        dc,
                        at(area.left + inset, area.top + inset, area.right - inset, area.bottom - inset),
                        self.px(if round { 26 } else { 12 }),
                        if on && b.id != hot { mix(p.surface, bg, 68) } else { bg },
                    );
                    ink
                } else {
                    p.muted
                };
                if b.id == OPACITY {
                    let (x, end) = self.track(b.rect);
                    let center = (b.rect.top + b.rect.bottom) / 2;
                    let value = self.alpha.get();
                    let knob = x + (end - x) * (value as i32 - 50) / 50;
                    let h = self.px(2);
                    let k = self.px(6);
                    tile(dc, at(x, center - h, end, center + h), 2 * h, p.border_strong);
                    if knob > x {
                        tile(dc, at(x, center - h, knob, center + h), 2 * h, p.accent);
                    }
                    tile(
                        dc,
                        at(knob - k - 1, center - k - 1, knob + k + 1, center + k + 1),
                        2 * k + 2,
                        p.border_strong,
                    );
                    tile(dc, at(knob - k, center - k, knob + k, center + k), 2 * k, 0xffffffff);
                    label(
                        at(end + self.px(6), b.rect.top, b.rect.right, b.rect.bottom),
                        &format!("{value}%"),
                        small,
                        color,
                        DT_CENTER,
                    );
                } else {
                    label(b.rect, b.label, glyph, color, DT_CENTER);
                }
            }
            for f in [glyph, title, small] {
                let _ = DeleteObject(f.into());
            }
        }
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

fn mix(base: u32, top: u32, percent: i32) -> u32 {
    let t = percent.clamp(0, 100) as u32;
    let component = |shift: u32| (((base >> shift & 255) * (100 - t) + (top >> shift & 255) * t + 50) / 100) << shift;
    component(24) | component(16) | component(8) | 255
}
