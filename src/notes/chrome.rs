//! What surrounds the text: a title row and three controls, there only while they are wanted.
#[path = "menu.rs"]
mod menu;

use super::*;
use crate::dib::Dib;
use std::sync::OnceLock;
use std::time::Instant;
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
};

/// The controls come in and go out softly, unless Windows is set to show no animations.
const IN: f32 = 0.12;
const OUT: f32 = 0.2;
const TICK: u32 = 15;
/// They stay this long once the pointer is still, as in the reader.
const STAY: u32 = 1200;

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

/// A short line at the foot of a note: what just happened, and a way back where there is one.
pub(super) enum Said {
    Saved,
    Closed(tabs::Closed),
}

pub(super) struct Notice {
    pub(super) said: Said,
    since: Instant,
}

impl Notice {
    fn hold(&self) -> f32 {
        match self.said {
            Said::Saved => 1.1,
            Said::Closed(_) => 5.,
        }
    }
    fn strength(&self) -> f32 {
        let t = self.since.elapsed().as_secs_f32();
        let end = IN + self.hold();
        if t < IN { t / IN } else { 1. - ((t - end) / 0.24).clamp(0., 1.) }
    }
}

struct Button {
    id: usize,
    rect: RECT,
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

    /// The title row and the foot, without the text between them.
    pub(super) fn repaint(&self) {
        let mut r = self.bounds();
        let h = r.bottom;
        unsafe {
            r.bottom = self.top();
            let _ = InvalidateRect(Some(self.hwnd), Some(&r), false);
            r.top = h - self.foot();
            r.bottom = h;
            let _ = InvalidateRect(Some(self.hwnd), Some(&r), false);
        }
    }

    pub(super) fn redraw_all(&self) {
        self.ground_changed.set(true);
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    pub(super) fn top(&self) -> i32 {
        self.px(36)
    }

    pub(super) fn foot(&self) -> i32 {
        self.px(48)
    }

    /// The space beside the text; a wide note keeps its lines at a length that is easy to read.
    fn margin(&self, width: i32) -> i32 {
        let even = (width / 14).clamp(self.px(20), self.px(36));
        let column = self.px(760) * self.zoom.get().max(100) / 100;
        even.max((width - column) / 2)
    }

    pub(super) fn layout(&self) {
        let r = self.bounds();
        let pad = self.margin(r.right);
        let top = self.top() + self.px(5);
        let bottom = r.bottom - self.foot();
        unsafe {
            let _ = SetWindowPos(
                self.find,
                None,
                self.px(58),
                r.bottom - self.px(36),
                (r.right - self.px(172)).max(1),
                self.px(23),
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOREDRAW,
            );
            let _ = SetWindowPos(
                self.edit,
                None,
                pad,
                top,
                (r.right - 2 * pad).max(1),
                (bottom - top).max(1),
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOREDRAW,
            );
        }
        self.redraw_all();
    }

    // The margins are always there, so revealing the controls never moves the text or the caret.
    fn buttons(&self, r: RECT) -> Vec<Button> {
        let side = self.px(32);
        let top = (self.top() - side) / 2;
        let head = |id, hint, i| {
            let right = r.right - self.px(7) - side * i;
            Button { id, hint, rect: RECT { left: right - side, right, top, bottom: top + side } }
        };
        let mut all =
            vec![head(CLOSE, "", 0), head(MINIMIZE, "", 1), head(MORE, "", 2)];
        let y = r.bottom - self.foot() / 2;
        let foot = |id, hint, left: i32, width: i32| Button {
            id,
            hint,
            rect: RECT { left, top: y - side / 2, right: left + width, bottom: y + side / 2 },
        };
        if self.finding.get() {
            let x = |i: i32| r.right - self.px(104 - i * 32);
            all.extend([(PREV, 0), (NEXT, 1), (DISMISS, 2)].map(|(id, i)| foot(id, "", x(i), self.px(30))));
        } else if let Some(said) = self.notice.borrow().as_ref() {
            if matches!(said.said, Said::Closed(_)) {
                all.push(foot(UNDO, "", r.right / 2 + self.px(66), self.px(56)));
            }
        } else {
            let slider = self.px(136);
            let left = (r.right - 2 * side - self.px(8) - slider) / 2;
            all.extend([
                foot(NEW, "New note  ·  Ctrl+N", left, side),
                foot(PIN, if self.pinned.get() { "Unpin" } else { "Keep on top" }, left + side, side),
                foot(OPACITY, "Glass", left + 2 * side + self.px(8), slider),
            ]);
        }
        all
    }

    pub(super) fn menu_anchor(&self) -> Option<POINT> {
        let r = self.buttons(self.bounds()).into_iter().find(|b| b.id == MORE)?.rect;
        let mut pt = POINT { x: r.right, y: r.bottom + self.px(4) };
        unsafe { ClientToScreen(self.hwnd, &mut pt) }.as_bool().then_some(pt)
    }

    fn track(&self, rect: RECT) -> (i32, i32) {
        (rect.left + self.px(10), rect.right - self.px(10))
    }

    pub(super) fn slide(&self, x: i32) {
        let Some(b) = self.buttons(self.bounds()).into_iter().find(|b| b.id == OPACITY) else { return };
        let (a, b) = self.track(b.rect);
        if b <= a {
            return;
        }
        let part = ((x - a) as f32 / (b - a) as f32).clamp(0., 1.);
        self.change_glass(CLEAREST + (part * f32::from(100 - CLEAREST) / 5.).round() as u8 * 5);
    }

    /// Shows the controls, until the pointer has been still for a moment.
    pub(super) fn reveal(&self) {
        unsafe {
            SetTimer(Some(self.hwnd), HIDE_TOOLS, STAY, None);
        }
        if !self.revealed.replace(true) {
            self.animate();
        }
    }

    pub(super) fn hide_tools(&self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), HIDE_TOOLS);
        }
        self.key_focus.set(0);
        if self.revealed.replace(false) {
            self.hover.set(0);
            self.animate();
        }
    }

    pub(super) fn animate(&self) {
        self.ticked.set(Some(Instant::now()));
        unsafe {
            SetTimer(Some(self.hwnd), FADE, TICK, None);
        }
    }

    /// One step of the controls' and the notice's fades.
    pub(super) fn fade(&self) {
        let now = Instant::now();
        let dt = self.ticked.replace(Some(now)).map_or(0., |t| (now - t).as_secs_f32());
        let goal = f32::from(u8::from(self.tools_visible()));
        let old = self.tools.get();
        let new = if !animated() {
            goal
        } else if goal > old {
            (old + dt / IN).min(1.)
        } else {
            (old - dt / OUT).max(0.)
        };
        self.tools.set(new);
        let (done, rest) = self.notice.borrow().as_ref().map_or((false, None), |n| {
            let t = n.since.elapsed().as_secs_f32();
            (t > IN + n.hold() + 0.24, (t > IN && t < IN + n.hold()).then(|| IN + n.hold() - t))
        });
        if done {
            self.notice.take();
            if self.passing.get() && !self.dirty.get() {
                // nobody wanted the closed note back
                return unsafe {
                    let _ = PostMessageW(Some(self.hwnd), EXPIRE, WPARAM(0), LPARAM(0));
                };
            }
        }
        self.repaint();
        unsafe {
            if new != goal || (self.notice.borrow().is_some() && rest.is_none()) {
                SetTimer(Some(self.hwnd), FADE, TICK, None);
            } else if let Some(rest) = rest {
                SetTimer(Some(self.hwnd), FADE, (rest * 1000.) as u32 + 1, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), FADE);
            }
        }
    }

    pub(super) fn say(&self, said: Said) {
        // (a way back is worth more than a word that all is well)
        if matches!(said, Said::Saved)
            && self.notice.borrow().as_ref().is_some_and(|n| matches!(n.said, Said::Closed(_)))
        {
            return;
        }
        self.notice.replace(Some(Notice { said, since: Instant::now() }));
        self.animate();
    }

    pub(super) fn notice_strength(&self) -> f32 {
        self.notice.borrow().as_ref().map_or(0., Notice::strength)
    }

    /// The foot says that the text is not saved, whenever nothing else is there.
    pub(super) fn says_failed(&self) -> bool {
        self.failed.get() && self.tools.get() <= 0. && !self.finding.get() && self.notice.borrow().is_none()
    }

    pub(super) fn tools_visible(&self) -> bool {
        self.revealed.get() || self.finding.get()
    }

    pub(super) fn toolbar_order(&self) -> Vec<usize> {
        let items = self.buttons(self.bounds());
        items[..3].iter().rev().chain(items[3..].iter()).map(|b| b.id).collect()
    }

    pub(super) fn button_at(&self, p: POINT) -> usize {
        self.buttons(self.bounds()).into_iter().find(|b| inside(b.rect, p)).map_or(0, |b| b.id)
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
        let left = (r.right / 14).clamp(self.px(20), self.px(36));
        (left, r.right - self.px(7 + 3 * 32 + 6))
    }

    /// The controls and notices, on whatever ground `dc` has (see canvas.rs).
    pub(super) fn draw(&self, dc: HDC) {
        let p = self.palette();
        let r = self.bounds();
        let at = |left, top, right, bottom| RECT { left, top, right, bottom };
        unsafe {
            let _ = SetBkMode(dc, TRANSPARENT);
        }
        self.draw_scroll(dc);
        let small = Font::new(self.px(12), 400);
        let foot = r.bottom - self.foot();
        let notice = self.notice.borrow();
        let buttons = self.buttons(r);
        if let Some(n) = notice.as_ref().filter(|_| !self.finding.get()) {
            let (words, right) = match &n.said {
                Said::Saved => ("Saved".to_owned(), r.right - self.px(16)),
                Said::Closed(c) => (format!("Closed “{}”", c.name), r.right / 2 + self.px(62)),
            };
            let align = if matches!(n.said, Said::Saved) { DT_CENTER } else { DT_RIGHT };
            label(dc, at(self.px(16), foot, right, r.bottom), &words, small.0, p.text, align);
        }
        if self.says_failed() {
            let safe = self.recovery.borrow().is_some() && !self.exposed.get();
            let words = if safe { "Kept as a separate note" } else { "Not saved yet" };
            let text = Font::new(self.px(13), 600);
            label(dc, at(self.px(16), foot, r.right - self.px(16), r.bottom), words, text.0, p.err_text, DT_CENTER);
        }
        if self.tools.get() <= 0. && notice.is_none() {
            return;
        }
        let hot = self.hover.get();
        let title = Font::new(self.px(13), 600);
        let (left, end) = self.tab_span();
        if !self.draw_tabs(dc, left, end) {
            label(dc, at(left, 0, end, self.top()), &self.name(), title.0, p.text, DT_LEFT);
        }
        if self.finding.get() {
            let missing = self.missing.get();
            label(
                dc,
                at(self.px(10), foot, self.px(56), r.bottom),
                if missing { "No hits" } else { "Find" },
                small.0,
                if missing { p.err_text } else { p.accent_fg },
                DT_CENTER,
            );
            fill(dc, at(self.px(58), r.bottom - self.px(11), r.right - self.px(114), r.bottom - self.px(10)), p.accent);
        }
        for b in &buttons {
            let focused = self.key_focus.get() == b.id;
            let lit = b.id == hot || focused;
            let on = b.id == PIN && self.pinned.get();
            if b.id == hot && b.id != OPACITY {
                let pad = self.px(2);
                let color = if b.id == CLOSE { p.danger } else { p.text };
                veil(dc, canvas::grow(b.rect, -pad), self.px(6), color, if b.id == CLOSE { 0.22 } else { 0.1 });
            }
            let ink = if lit && b.id == CLOSE {
                p.err_text
            } else if on || (lit && b.id != OPACITY) {
                p.accent_fg
            } else {
                p.text
            };
            match b.id {
                OPACITY => self.draw_slider(dc, b.rect),
                UNDO => label(dc, b.rect, "Undo", title.0, p.accent_fg, DT_CENTER),
                id => {
                    let dark = self.appearance.get().kind != Kind::Light;
                    glyph::draw(dc, b.rect, id, ink, self.px(18), dark, self.pinned.get());
                }
            }
            if focused {
                ring(dc, b.rect, self.px(8), self.px(2), p.focus_ring);
            }
        }
        let target = if self.key_focus.get() != 0 { self.key_focus.get() } else { hot };
        if let Some(b) = buttons.iter().find(|b| b.id == target && !b.hint.is_empty())
            && let Some(last) = buttons.iter().map(|b| b.rect).filter(|r| r.top > foot).max_by_key(|r| r.right)
            && target != OPACITY
        {
            label(dc, at(last.right + self.px(8), foot, r.right - self.px(10), r.bottom), b.hint, small.0, p.muted, DT_LEFT);
        }
    }

    fn draw_slider(&self, dc: HDC, rect: RECT) {
        let p = self.palette();
        let (x, end) = self.track(rect);
        let center = (rect.top + rect.bottom) / 2;
        let value = self.alpha.get();
        let knob = x + (end - x) * i32::from(value - CLEAREST) / i32::from(100 - CLEAREST);
        let h = self.px(3).max(2);
        let bar = |left, right| RECT { left, top: center - h / 2, right, bottom: center - h / 2 + h };
        veil(dc, bar(x, end), h / 2, p.text, 0.28);
        if knob > x {
            veil(dc, bar(x, knob), h / 2, p.accent, 1.);
        }
        // Where the background asks for more glass than the slider, a mark shows where that begins.
        let least = (self.least.get() * 100.).round() as i32;
        if self.appearance.get().glass && least > i32::from(CLEAREST) {
            let at = x + (end - x) * (least - i32::from(CLEAREST)) / i32::from(100 - CLEAREST);
            let half = self.px(5);
            let w = self.px(2).max(2);
            veil(dc, RECT { left: at - w / 2, right: at - w / 2 + w, top: center - half, bottom: center + half }, 1, p.muted, 1.);
        }
        material::thumb(dc, knob, center, self.px(7), self.px(1), p.border_strong);
        if self.pressed.get() == OPACITY || self.key_focus.get() == OPACITY {
            let r = self.bounds();
            let font = Font::numbers(self.px(12));
            let side = RECT { left: rect.right + self.px(8), right: r.right - self.px(10), ..rect };
            if side.right - side.left >= self.px(40) {
                label(dc, side, &format!("{value}%"), font.0, p.text, DT_LEFT);
            } else {
                // (a narrow note has room only above the thumb)
                let wide = self.px(24);
                let over = RECT { left: knob - wide, right: knob + wide, top: r.bottom - self.foot(), bottom: center - self.px(7) };
                label(dc, over, &format!("{value}%"), font.0, p.text, DT_CENTER);
            }
        }
    }
}

fn animated() -> bool {
    let mut on = windows::core::BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut on as *mut windows::core::BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    on.as_bool()
}

pub(super) fn inside(r: RECT, p: POINT) -> bool {
    (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y)
}

/// The family's face for numbers and keys, or the older one where Windows doesn't bring it.
fn number_face() -> &'static str {
    static NAME: OnceLock<&str> = OnceLock::new();
    NAME.get_or_init(|| {
        unsafe extern "system" fn found(_: *const LOGFONTW, _: *const TEXTMETRICW, _: u32, l: LPARAM) -> i32 {
            unsafe { *(l.0 as *mut bool) = true };
            0
        }
        let mut font = LOGFONTW { lfCharSet: DEFAULT_CHARSET, ..Default::default() };
        for (to, c) in font.lfFaceName.iter_mut().zip(crate::theme::NUM_FONT.encode_utf16()) {
            *to = c;
        }
        let mut there = false;
        unsafe {
            let dc = GetDC(None);
            EnumFontFamiliesExW(dc, &font, Some(found), LPARAM(&mut there as *mut _ as isize), 0);
            ReleaseDC(None, dc);
        }
        if there { crate::theme::NUM_FONT } else { "Consolas" }
    })
}

pub(super) struct Font(pub(super) HFONT);

impl Font {
    /// The text face: regular (400) or semibold (600).
    pub(super) fn new(height: i32, weight: i32) -> Self {
        crate::typeface::lend_to_gdi();
        Self::face(if weight < 600 { crate::typeface::TEXT } else { crate::typeface::TEXT_SEMIBOLD }, height, weight)
    }

    pub(super) fn numbers(height: i32) -> Self {
        Self::face(number_face(), height, 400)
    }

    fn face(name: &str, height: i32, weight: i32) -> Self {
        let name = HSTRING::from(name);
        Self(unsafe {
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
                ANTIALIASED_QUALITY,
                0,
                &name,
            )
        })
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

pub(super) fn label(dc: HDC, mut rect: RECT, s: &str, font: HFONT, color: u32, align: DRAW_TEXT_FORMAT) {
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

/// How much of a pixel lies inside a rounded rectangle of this size, 0 to 1.
fn covered(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let dx = (r - x).max(x - (w - r)).max(0.);
    let dy = (r - y).max(y - (h - r)).max(0.);
    (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0., 1.)
}

fn shape(dc: HDC, rect: RECT, color: u32, alpha: impl Fn(f32, f32, f32, f32) -> f32) {
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    let Some(mut layer) = Dib::new(w, h) else { return };
    for (i, pixel) in layer.pixels().iter_mut().enumerate() {
        let (x, y) = ((i as i32 % w) as f32 + 0.5, (i as i32 / w) as f32 + 0.5);
        let a = (alpha(x, y, w as f32, h as f32) * 255.) as u32;
        let part = |shift: u32| ((color >> shift & 255) * a + 127) / 255;
        *pixel = a << 24 | part(24) << 16 | part(16) << 8 | part(8);
    }
    let blend =
        BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    unsafe {
        let _ = GdiAlphaBlend(dc, rect.left, rect.top, w, h, layer.dc, 0, 0, w, h, blend);
    }
}

/// A rounded tile of `color`, `strength` solid.
pub(super) fn veil(dc: HDC, rect: RECT, radius: i32, color: u32, strength: f32) {
    let r = radius as f32;
    shape(dc, rect, color, |x, y, w, h| covered(x, y, w, h, r.max(0.5)) * strength);
}

/// A rounded outline of `width` inside the edge.
pub(super) fn ring(dc: HDC, rect: RECT, radius: i32, width: i32, color: u32) {
    let (r, n) = (radius as f32, width as f32);
    shape(dc, rect, color, |x, y, w, h| {
        let inner = if x < n || y < n || x > w - n || y > h - n {
            0.
        } else {
            covered(x - n, y - n, w - 2. * n, h - 2. * n, (r - n).max(0.5))
        };
        covered(x, y, w, h, r) - inner
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_are_full_inside_and_round_at_the_corners() {
        assert_eq!(covered(16., 16., 32., 32., 6.), 1.);
        assert_eq!(covered(0.5, 16., 32., 32., 6.), 1.);
        assert!(covered(0.5, 0.5, 32., 32., 6.) < 0.1);
        assert_eq!(covered(0.5, 0.5, 32., 32., 6.), covered(31.5, 31.5, 32., 32., 6.));
    }
}
