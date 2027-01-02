//! The reading sheet, explicit Find and temporary messages in the lower margin.
#[path = "error_ui.rs"]
mod error_ui;
#[path = "menu.rs"]
pub(crate) mod menu;

use super::*;
use crate::dib::Dib;
use std::sync::OnceLock;
use std::time::Instant;
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmSetWindowAttribute,
};

const IN: f32 = 0.12;
const TICK: u32 = 15;
pub(super) const READING_MARGIN: i32 = 14;
const FIND_HEIGHT: i32 = 48;

// The centre is always the same RichEdit child. Neither command
// visibility nor a transient Saved/Undo message changes the editor bounds.
fn sheet_editor(r: RECT, finding: bool, size: u8, end: i32, px: impl Fn(i32) -> i32) -> RECT {
    let margin = px(READING_MARGIN);
    // Only an explicit scroll past a boundary buys extra space there.
    let clear = px(crate::one_app::margin(size) + 3);
    let top = if end < 0 { clear } else { margin };
    let foot = if finding { px(FIND_HEIGHT) } else if end > 0 { clear } else { margin };
    RECT {
        left: margin,
        top,
        right: r.right - margin,
        bottom: r.bottom - foot,
    }
}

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
        let mut m = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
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
        if class[..n.max(0) as usize]
            .iter()
            .copied()
            .eq("SkyleafNote".encode_utf16())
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
    Reader,
    Move,
    Saved,
    FinderKey,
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
            Said::FinderKey | Said::Move | Said::Reader => 2.5,
            Said::Closed(_) => 5.,
        }
    }
    fn strength(&self) -> f32 {
        let t = self.since.elapsed().as_secs_f32();
        let end = IN + self.hold();
        if t < IN {
            t / IN
        } else {
            1. - ((t - end) / 0.24).clamp(0., 1.)
        }
    }
}

struct Button {
    id: usize,
    rect: RECT,
}

impl Note {
    pub(super) fn px(&self, dip: i32) -> i32 {
        (dip * unsafe { GetDpiForWindow(self.hwnd.get()) } as i32 + 48) / 96
    }

    pub(super) fn bounds(&self) -> RECT {
        let mut rect = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd.get(), &mut rect);
        }
        rect
    }

    pub(super) fn repaint(&self) {
        self.update_rails();
        self.invalidate_foot();
    }

    pub(super) fn sync_footer(&self) {
        self.rails()
            .footer(!self.finding.get() && !self.failed.get() && self.notice.borrow().is_none());
    }

    pub(super) fn invalidate_foot(&self) {
        if !self.selected.get() { return; }
        self.sync_footer();
        let mut r = self.bounds();
        r.top = r.bottom - self.foot().max(2 * self.command_height() + self.px(16));
        // Resize only on a transition to/from a persistent warning. Changing
        // the editor height makes the buttons real parent hits, preserves
        // selection and wrapping, and keeps the caret out from under them.
        let mut editor = RECT::default();
        if unsafe { GetClientRect(self.edit, &mut editor) }.is_ok()
            && editor.bottom != (r.bottom - self.editor_foot() - self.top_margin()).max(1)
        {
            self.layout();
            return;
        }
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd.get()), Some(&r), false);
        }
    }

    pub(super) fn redraw_all(&self) {
        self.update_rails();
        self.ground_changed.set(true);
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd.get()), None, false);
        }
    }

    fn foot(&self) -> i32 {
        if !self.finding.get() && self.notice.borrow().is_some() {
            self.command_height()
        } else {
            self.editor_foot()
        }
    }

    fn editor_rect(&self, r: RECT) -> RECT {
        let mut body = sheet_editor(r, self.finding.get(), self.appearance.get().ui_size,
            self.scroll.end.get(), |n| self.px(n));
        if self.says_failed() {
            body.bottom = r.bottom - self.warning(r).height;
        }
        body
    }

    pub(super) fn editor_foot(&self) -> i32 {
        let r = self.bounds();
        r.bottom - self.editor_rect(r).bottom
    }

    pub(super) fn top_margin(&self) -> i32 {
        self.editor_rect(self.bounds()).top
    }

    pub(super) fn command_height(&self) -> i32 {
        self.px(crate::one_app::margin(self.appearance.get().ui_size))
    }

    pub(super) fn layout(&self) {
        if !self.selected.get() { return; }
        let r = self.bounds();
        let editor = self.editor_rect(r);
        unsafe {
            let _ = SetWindowPos(self.body, None, 0, 0, r.right.max(1), r.bottom.max(1),
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOREDRAW);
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
                editor.left,
                editor.top,
                (editor.right - editor.left).max(1),
                (editor.bottom - editor.top).max(1),
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOREDRAW,
            );
        }
        self.redraw_all();
    }

    // Keep the transient Undo action available even on the last line.
    pub(super) fn notice_bottom(&self, height: i32) -> i32 {
        if self.notice.borrow().is_some() && !self.finding.get()
            && let Some(caret) = self.caret.get().filter(|r| r.bottom >= height - self.command_height())
        {
            return (caret.top - self.px(3)).max(self.command_height());
        }
        height
    }

    fn buttons(&self, r: RECT) -> Vec<Button> {
        if self.says_failed() {
            return Vec::from(self.warning(r).actions());
        }
        let y = self.notice_bottom(r.bottom) - self.foot() / 2;
        let side = self.px(32).min(self.foot());
        let foot = |id, left, width: i32| Button {
            id,
            rect: RECT {
                left,
                top: y - side / 2,
                right: left + width,
                bottom: y + side / 2,
            },
        };
        if self.finding.get() {
            let x = |i: i32| r.right - self.px(104 - i * 32);
            Vec::from([(PREV, 0), (NEXT, 1), (DISMISS, 2)].map(|(id, i)| foot(id, x(i), self.px(32))))
        } else if self
            .notice
            .borrow()
            .as_ref()
            .is_some_and(|n| matches!(n.said, Said::Closed(_)))
        {
            vec![foot(UNDO, r.right / 2 + self.px(66), self.px(56))]
        } else {
            Vec::new()
        }
    }

    pub(super) fn menu_anchor(&self) -> Option<POINT> {
        self.rails().menu_anchor().or_else(|| {
            let mut pt = POINT {
                x: self.bounds().right - self.px(8),
                y: self.px(4),
            };
            unsafe { ClientToScreen(self.hwnd.get(), &mut pt) }.as_bool().then_some(pt)
        })
    }

    pub(super) fn fade(&self) {
        let (done, rest) = self.notice.borrow().as_ref().map_or((false, None), |n| {
            let t = n.since.elapsed().as_secs_f32();
            (
                t > IN + n.hold() + 0.24,
                (t > IN && t < IN + n.hold()).then(|| IN + n.hold() - t),
            )
        });
        if done {
            self.notice.take();
            if self.passing.get() && !self.dirty.get() {
                // nobody wanted the closed note back
                return unsafe {
                    let _ = PostMessageW(Some(self.edit), EXPIRE, WPARAM(0), LPARAM(0));
                };
            }
        }
        self.invalidate_foot();
        unsafe {
            if self.notice.borrow().is_some() && rest.is_none() {
                SetTimer(Some(self.edit), FADE, TICK, None);
            } else if let Some(rest) = rest {
                SetTimer(Some(self.edit), FADE, (rest * 1000.) as u32 + 1, None);
            } else {
                let _ = KillTimer(Some(self.edit), FADE);
            }
        }
    }

    pub(super) fn say(&self, said: Said) {
        // (a way back is worth more than a word that all is well)
        if self.notice.borrow().as_ref().is_some_and(|n| match n.said {
            Said::Closed(_) => !matches!(said, Said::Closed(_)),
            Said::FinderKey | Said::Move | Said::Reader => matches!(said, Said::Saved),
            Said::Saved => false,
        }) {
            return;
        }
        self.notice.replace(Some(Notice {
            said,
            since: Instant::now(),
        }));
        self.fade();
    }

    pub(super) fn notice_strength(&self) -> f32 {
        self.notice.borrow().as_ref().map_or(0., Notice::strength)
    }

    /// The foot says that the text is not saved, whenever nothing else is there.
    pub(super) fn says_failed(&self) -> bool {
        self.failed.get() && !self.finding.get() && self.notice.borrow().is_none()
    }

    pub(super) fn button_at(&self, p: POINT) -> usize {
        self.buttons(self.bounds())
            .into_iter()
            .find(|b| inside(b.rect, p))
            .map_or(0, |b| b.id)
    }

    pub(super) fn hit(&self, pt: POINT) -> u32 {
        let r = self.bounds();
        // The shared subclass has already handled resize edges, the title
        // and visible commands. Keep the scroll track and notices interactive.
        let foot = pt.y >= r.bottom - self.foot().max(self.command_height());
        if self.button_at(pt) != 0 || foot && (self.says_failed() || self.finding.get()) {
            return HTCLIENT;
        }
        if (pt.y >= r.bottom - self.editor_foot() || pt.x < self.px(READING_MARGIN) || pt.x >= r.right - self.px(READING_MARGIN))
            && !self.on_scroll_track(pt)
        {
            return HTCAPTION;
        }
        HTCLIENT
    }

    /// The controls and notices, on whatever ground `dc` has (see canvas.rs).
    pub(super) fn draw(&self, dc: HDC) {
        let p = self.palette();
        let r = self.bounds();
        let at = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        unsafe {
            let _ = SetBkMode(dc, TRANSPARENT);
        }
        let small = Font::new(self.px(12), 400);
        let r = RECT { bottom: self.notice_bottom(r.bottom), ..r };
        let foot = r.bottom - self.foot();
        let notice = self.notice.borrow();
        let buttons = self.buttons(r);
        if let Some(n) = notice.as_ref().filter(|_| !self.finding.get()) {
            let half = self.px(if matches!(n.said, Said::Saved) { 46 } else { 150 })
                .min(r.right / 2 - self.px(4));
            let plate = at(r.right / 2 - half, foot + self.px(2), r.right / 2 + half, r.bottom - self.px(2));
            veil(dc, plate, self.px(8), p.surface, 0.97);
            let (words, right) = match &n.said {
                Said::Move => ("This tab can’t move to that window.".to_owned(), r.right - self.px(16)),
                Said::Reader => ("Reader unavailable".to_owned(), r.right - self.px(16)),
                Said::FinderKey => ("Find a note  ·  Ctrl+Shift+P".to_owned(), r.right - self.px(16)),
                Said::Saved => ("Saved".to_owned(), r.right - self.px(16)),
                Said::Closed(c) => (format!("Closed “{}”", c.name), r.right / 2 + self.px(62)),
            };
            let align = if matches!(n.said, Said::Closed(_)) {
                DT_RIGHT
            } else {
                DT_CENTER
            };
            label(
                dc,
                at(plate.left + self.px(6), foot, right.min(plate.right - self.px(6)), r.bottom),
                &words,
                small.0,
                p.text,
                align,
            );
        }
        if self.says_failed() {
            self.draw_warning(dc, r);
            return;
        }
        if buttons.is_empty() {
            return;
        }
        let hot = self.hover.get();
        let title = Font::new(self.px(13), 600);
        if self.finding.get() {
            let missing = self.missing.get();
            label(
                dc,
                at(self.px(10), foot, self.px(56), r.bottom),
                if missing { "No hits" } else { "Find" },
                small.0,
                if missing { p.muted } else { p.lit_ink },
                DT_CENTER,
            );
            fill(
                dc,
                at(
                    self.px(58),
                    r.bottom - self.px(11),
                    r.right - self.px(114),
                    r.bottom - self.px(10),
                ),
                p.lit,
            );
        }
        for b in &buttons {
            let ink = if b.id == hot {
                let tile = canvas::grow(b.rect, -self.px(2));
                highlight(dc, tile, self.px(6), b.id == DISMISS, self.appearance.get())
            } else if b.id == UNDO {
                p.lit_ink
            } else {
                p.text
            };
            if b.id == UNDO {
                label(dc, b.rect, "Undo", title.0, ink, DT_CENTER);
            } else {
                glyph::draw(
                    dc,
                    b.rect,
                    b.id,
                    ink,
                    self.px(18),
                    self.appearance.get().kind != Kind::Light,
                    false,
                );
            }
        }
    }
}

pub(super) fn highlight(dc: HDC, rect: RECT, radius: i32, danger: bool, appearance: Appearance) -> u32 {
    let p = appearance.palette();
    let (tint, edge, ink) = if danger {
        (p.danger, p.danger_edge, p.danger_ink)
    } else {
        (p.lit, p.lit_edge, p.lit_ink)
    };
    let density = if appearance.kind == Kind::Light { 0.7 } else { 1. };
    veil(dc, rect, radius, tint, 52. * density / 255.);
    outline(dc, rect, radius, 1, edge, 110. / 255.);
    ink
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
        let mut font = LOGFONTW {
            lfCharSet: DEFAULT_CHARSET,
            ..Default::default()
        };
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

pub(crate) struct Font(pub(crate) HFONT);

impl Font {
    /// The text face: regular (400) or semibold (600).
    pub(crate) fn new(height: i32, weight: i32) -> Self {
        crate::typeface::lend_to_gdi();
        Self::face(
            if weight < 600 {
                crate::typeface::TEXT
            } else {
                crate::typeface::TEXT_SEMIBOLD
            },
            height,
            weight,
        )
    }

    pub(crate) fn numbers(height: i32) -> Self {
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

pub(crate) fn label(dc: HDC, mut rect: RECT, s: &str, font: HFONT, color: u32, align: DRAW_TEXT_FORMAT) {
    // An empty Vec has a dangling sentinel, not a string for DrawTextW.
    if s.is_empty() {
        return;
    }
    unsafe {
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
    }
}

pub(crate) fn fill(dc: HDC, rect: RECT, color: u32) {
    unsafe {
        let brush = CreateSolidBrush(rgb(color));
        FillRect(dc, &rect, brush);
        let _ = DeleteObject(brush.into());
    }
}

/// How much of a pixel lies inside a rounded rectangle of this size, 0 to 1.
pub(crate) fn covered(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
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
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    unsafe {
        let _ = GdiAlphaBlend(dc, rect.left, rect.top, w, h, layer.dc, 0, 0, w, h, blend);
    }
}

/// A rounded tile of `color`, `strength` solid.
pub(crate) fn veil(dc: HDC, rect: RECT, radius: i32, color: u32, strength: f32) {
    let r = radius as f32;
    shape(dc, rect, color, |x, y, w, h| covered(x, y, w, h, r.max(0.5)) * strength);
}

/// A rounded outline of `width` inside the edge.
pub(crate) fn ring(dc: HDC, rect: RECT, radius: i32, width: i32, color: u32) {
    outline(dc, rect, radius, width, color, 1.);
}

fn outline(dc: HDC, rect: RECT, radius: i32, width: i32, color: u32, strength: f32) {
    let (r, n) = (radius as f32, width as f32);
    shape(dc, rect, color, |x, y, w, h| {
        let inner = if x < n || y < n || x > w - n || y > h - n {
            0.
        } else {
            covered(x - n, y - n, w - 2. * n, h - 2. * n, (r - n).max(0.5))
        };
        (covered(x, y, w, h, r) - inner) * strength
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_footer_has_no_page_label() {
        let surface = Dib::new(64, 24).unwrap();
        let font = Font::numbers(12);
        label(
            surface.dc,
            RECT {
                right: 64,
                bottom: 24,
                ..Default::default()
            },
            "",
            font.0,
            0,
            DT_LEFT,
        );
    }

    #[test]
    fn sheet_keeps_stable_reading_margins_and_find_only_changes_height() {
        for dpi in [96, 120, 144, 168, 192] {
            let px = |dip: i32| (dip * dpi + 48) / 96;
            for (w, h) in [(260, 150), (536, 382), (1488, 900)] {
                let r = RECT {
                    right: px(w),
                    bottom: px(h),
                    ..RECT::default()
                };
                let body = sheet_editor(r, false, 100, 0, px);
                assert_eq!(
                    [body.left, body.top, r.right - body.right, r.bottom - body.bottom],
                    [px(14); 4]
                );
                for size in [90, 100, 125] {
                    // Control scale and visibility cannot affect wrapping or scroll.
                    assert_eq!(body, sheet_editor(r, false, size, 0, px));
                    let first = sheet_editor(r, false, size, -1, px);
                    let last = sheet_editor(r, false, size, 1, px);
                    assert_eq!(first, RECT { top: px(crate::one_app::margin(size) + 3), ..body });
                    assert_eq!(last, RECT { bottom: r.bottom - first.top, ..body });
                }
                let with_find = sheet_editor(r, true, 100, 0, px);
                assert_eq!(
                    with_find,
                    RECT {
                        bottom: r.bottom - px(48),
                        ..body
                    }
                );
            }
        }
    }

    #[test]
    fn tiles_are_full_inside_and_round_at_the_corners() {
        assert_eq!(covered(16., 16., 32., 32., 6.), 1.);
        assert_eq!(covered(0.5, 16., 32., 32., 6.), 1.);
        assert!(covered(0.5, 0.5, 32., 32., 6.) < 0.1);
        assert_eq!(covered(0.5, 0.5, 32., 32., 6.), covered(31.5, 31.5, 32., 32., 6.));
    }
}
