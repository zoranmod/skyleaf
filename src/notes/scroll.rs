//! Notes keep RichEdit's native wrapping, selection, and keyboard navigation.
//! The thumb lives in the unused margin between the editor and the resize border.
use super::*;
use crate::dib::Dib;
use std::time::{Duration, Instant};
use windows::Win32::UI::Controls::{EM_GETFIRSTVISIBLELINE, EM_GETLINECOUNT, EM_GETRECT, EM_LINEINDEX, EM_LINESCROLL};

// Match the reader's 1.2 seconds, including a 240 ms fade.
const TIMER: usize = 303;
const HOLD: Duration = Duration::from_millis(960);
const FADE: Duration = Duration::from_millis(240);

#[derive(Default)]
pub(super) struct Scroll {
    fade_at: Cell<Option<Instant>>,
    hot: Cell<bool>,
    drag: Cell<Option<i32>>,
    remainder: Cell<i32>,
    zoom_remainder: Cell<i32>,
    pub(super) end: Cell<i32>,
}

#[derive(Clone, Copy)]
struct Thumb {
    offset: i32,
    length: i32,
    travel: i32,
    last: i32,
    first: i32,
}

impl Thumb {
    // Use wrapped line indices. EM_GETSCROLLPOS truncates large pixel offsets to 16 bits.
    fn new(height: i32, min_length: i32, total: i32, visible: i32, first: i32) -> Option<Self> {
        if height < 2 || total <= visible || visible < 1 {
            return None;
        }
        let length = ((height as f64 * visible as f64 / total as f64).round() as i32)
            .clamp(min_length.min(height / 2), height - 1);
        let travel = height - length;
        let last = total - visible;
        let mut offset = (first.clamp(0, last) as f64 * travel as f64 / last as f64).round() as i32;
        if first > 0 && first < last && travel >= 2 {
            offset = offset.clamp(1, travel - 1);
        }
        Some(Self { offset, length, travel, last, first })
    }

    fn at(self, offset: i32) -> i32 {
        // A pixel may span thousands of lines. Grabbing the thumb alone must not move the text.
        if offset == self.offset {
            return self.first;
        }
        (offset.clamp(0, self.travel) as f64 * self.last as f64 / self.travel as f64).round() as i32
    }
}

impl Note {
    pub(super) fn reset_scroll(&self) {
        self.scroll.hot.set(false);
        self.scroll.fade_at.take();
        unsafe {
            let _ = KillTimer(Some(self.hwnd.get()), TIMER);
            if self.scroll.drag.take().is_some() && GetCapture() == self.hwnd.get() {
                let _ = ReleaseCapture();
            }
        }
    }

    /// Whether lines go on above and below what is shown.
    pub(super) fn continuation(&self) -> (bool, bool) {
        self.gutter().and_then(|r| self.thumb(r)).map_or((false, false), |t| (t.first > 0, t.first < t.last))
    }

    pub(super) fn on_scroll_track(&self, pt: POINT) -> bool {
        self.gutter().is_some_and(|r|chrome::inside(r, pt) && self.thumb(r).is_some())
    }

    fn gutter(&self) -> Option<RECT> {
        let mut edit = RECT::default();
        let mut origin = POINT::default();
        unsafe {
            GetClientRect(self.edit, &mut edit).ok()?;
            if !ClientToScreen(self.edit, &mut origin).as_bool() || !ScreenToClient(self.hwnd.get(), &mut origin).as_bool() {
                return None;
            }
        }
        let right = self.bounds().right;
        let left = (right - self.px(20)).max(origin.x + edit.right);
        let right = right - self.px(5);
        (edit.bottom >= self.px(20) && right - left >= self.px(6)).then_some(RECT {
            left,
            right,
            top: origin.y,
            bottom: origin.y + edit.bottom,
        })
    }

    fn thumb(&self, gutter: RECT) -> Option<Thumb> {
        let total = self.send(EM_GETLINECOUNT, 0, 0) as i32;
        if total < 2 {
            return None;
        }
        let first = self.send(EM_GETFIRSTVISIBLELINE, 0, 0) as i32;
        let height = gutter.bottom - gutter.top;
        let mut format = RECT::default();
        self.send(EM_GETRECT, 0, &mut format as *mut _ as isize);
        let client = (format.bottom - format.top).clamp(1, height);
        // Measure two adjacent baselines near the viewport, so font zoom and
        // screen DPI affect both the thumb length and its drag range.
        let line_y = |line| {
            let ch = self.send(EM_LINEINDEX, line as usize, 0);
            let mut p = POINT::default();
            if ch >= 0 {
                // RichEdit's pointer form (Richedit.h), not the packed Winuser variant.
                self.send(WM_USER + 38, &mut p as *mut _ as usize, ch);
            }
            p.y
        };
        let start = first.clamp(0, total - 2);
        let stride = line_y(start + 1) - line_y(start);
        let stride = if stride > 0 { stride } else { (self.px(21) * self.zoom.get() / 100).max(1) };
        Thumb::new(height, self.px(28), total, (client / stride).max(1), first)
    }

    fn redraw_scroll(&self) {
        if let Some(r) = self.gutter() {
            unsafe {
                let _ = InvalidateRect(Some(self.hwnd.get()), Some(&r), false);
            }
        }
    }

    fn show_scroll(&self) {
        self.redraw_scroll();
        if !self.scroll.hot.get() {
            self.scroll.fade_at.set(Some(Instant::now() + HOLD));
            unsafe {
                SetTimer(Some(self.hwnd.get()), TIMER, HOLD.as_millis() as u32, None);
            }
        }
    }

    fn scroll_hover(&self, hot: bool) {
        if self.scroll.hot.replace(hot) == hot {
            return;
        }
        if hot {
            self.scroll.fade_at.set(None);
            unsafe {
                let _ = KillTimer(Some(self.hwnd.get()), TIMER);
                let mut req = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: self.hwnd.get(),
                    ..Default::default()
                };
                let _ = TrackMouseEvent(&mut req);
            }
        }
        self.show_scroll();
    }

    fn drag_to(&self, thumb: Thumb, offset: i32) {
        if self.scroll.end.replace(0) != 0 {
            self.layout();
        }
        let target = thumb.at(offset);
        if target == 0 || target == thumb.last {
            let edge = if target == 0 { SB_TOP } else { SB_BOTTOM };
            self.send(WM_VSCROLL, edge.0 as usize, 0);
        } else if target != thumb.first {
            self.send(EM_LINESCROLL, 0, (target - thumb.first) as isize);
        }
        self.redraw_scroll();
    }

    pub(super) fn scroll_event(&self, msg: u32, w: WPARAM, l: LPARAM) -> bool {
        let state = &self.scroll;
        match msg {
            WM_COMMAND if l.0 == self.edit.0 as isize => match (w.0 >> 16) as u32 {
                EN_VSCROLL => self.show_scroll(),
                EN_CHANGE if state.hot.get() || state.fade_at.get().is_some() => self.redraw_scroll(),
                _ => {}
            },
            WM_TIMER if w.0 == TIMER => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd.get()), TIMER);
                }
                if let Some(start) = state.fade_at.get() {
                    if start.elapsed() >= FADE {
                        state.fade_at.set(None);
                    } else {
                        unsafe {
                            SetTimer(Some(self.hwnd.get()), TIMER, 16, None);
                        }
                    }
                    self.redraw_scroll();
                }
                return true;
            }
            WM_MOUSEWHEEL => {
                self.wheel(w);
                return true;
            }
            WM_MOUSELEAVE if state.drag.get().is_none() => self.scroll_hover(false),
            WM_CAPTURECHANGED | WM_CANCELMODE if state.drag.take().is_some() => {
                self.scroll_hover(false);
                if msg == WM_CANCELMODE && unsafe { GetCapture() } == self.hwnd.get() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP if self.pressed.get() == 0 => {
                let x = l.0 as i16 as i32;
                let y = (l.0 >> 16) as i16 as i32;
                if let Some(grab) = state.drag.get() {
                    if let Some(r) = self.gutter()
                        && let Some(thumb) = self.thumb(r)
                    {
                        self.drag_to(thumb, y - r.top - grab);
                    }
                    if msg == WM_LBUTTONUP || w.0 & 1 == 0 {
                        state.drag.set(None);
                        self.scroll_hover(false);
                        if unsafe { GetCapture() } == self.hwnd.get() {
                            unsafe {
                                let _ = ReleaseCapture();
                            }
                        }
                    }
                    return true;
                }
                if msg != WM_LBUTTONUP
                    && x >= self.bounds().right - self.px(20)
                    && let Some(r) = self.gutter()
                    && (r.left..r.right).contains(&x)
                    && (r.top..r.bottom).contains(&y)
                    && let Some(thumb) = self.thumb(r)
                {
                    self.scroll_hover(true);
                    if msg == WM_LBUTTONDOWN {
                        unsafe {
                            SetCapture(self.hwnd.get());
                        }
                        let dy = y - r.top - thumb.offset;
                        if (0..thumb.length).contains(&dy) {
                            state.drag.set(Some(dy));
                        } else {
                            state.drag.set(Some(thumb.length / 2));
                            self.drag_to(thumb, y - r.top - thumb.length / 2);
                        }
                    }
                    return true;
                }
                self.scroll_hover(false);
            }
            _ => {}
        }
        false
    }

    pub(super) fn draw_scroll(&self, dc: HDC) {
        let hot = self.scroll.hot.get();
        let opacity = if hot {
            1.0
        } else if let Some(start) = self.scroll.fade_at.get() {
            1.0 - start.elapsed().as_secs_f32() / FADE.as_secs_f32()
        } else {
            return;
        };
        if opacity <= 0.0 {
            return;
        }
        let Some(r) = self.gutter() else { return };
        if !unsafe { RectVisible(dc, &r) }.as_bool() {
            return;
        }
        let Some(thumb) = self.thumb(r) else { return };
        let w = self.px(if hot { 6 } else { 4 });
        let x = r.left + (r.right - r.left - w) / 2;
        let color = self.palette().muted;
        paint(dc, x, r.top + thumb.offset, w, thumb.length, color, opacity);
    }
}

// The thumb blends over the actual glass. Its two caps stay round at fractional DPI.
fn paint(dc: HDC, x: i32, y: i32, w: i32, h: i32, color: u32, opacity: f32) {
    let Some(mut layer) = Dib::new(w, h) else { return };
    let r = w as f32 / 2.;
    let pixels = layer.pixels();
    for row in 0..h {
        let dy = (r - row.min(h - row - 1) as f32 - 0.5).max(0.);
        for col in 0..w {
            let dx = col as f32 + 0.5 - r;
            let a = (255. * (r + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0., 1.)) as u32;
            let channel = |shift: u32| (((color >> shift) & 255) * a + 127) / 255;
            pixels[(row * w + col) as usize] = a << 24 | channel(24) << 16 | channel(16) << 8 | channel(8);
        }
    }
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: (255. * opacity) as u8,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    unsafe {
        let _ = GdiAlphaBlend(dc, x, y, w, h, layer.dc, 0, 0, w, h, blend);
    }
}

// Without WS_VSCROLL RichEdit handles keys and EM_LINESCROLL but may ignore
// wheel messages. Keep partially accumulated precision-wheel deltas per tab.
impl Note {
    fn wheel(&self, w: WPARAM) {
        let delta = (w.0 >> 16) as i16 as i32;
        let mut lines = 3u32;
        unsafe {
            let _ = SystemParametersInfoW(
                SPI_GETWHEELSCROLLLINES,
                0,
                Some((&mut lines as *mut u32).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            );
        }
        if lines == 0 {
            return;
        }
        let pages = lines == u32::MAX;
        let units = self.scroll.remainder.get() - delta * if pages { 1 } else { lines.min(120) as i32 };
        self.scroll.remainder.set(units % 120);
        if units.abs() >= 120 {
            let direction = units.signum();
            let end = self.scroll.end.get();
            if end != 0 {
                if end != direction {
                    self.scroll.end.set(0);
                    self.layout();
                }
                return;
            }
            let before = self.send(EM_GETFIRSTVISIBLELINE, 0, 0);
            if pages {
                let op = if units < 0 { SB_PAGEUP } else { SB_PAGEDOWN };
                for _ in 0..(units.abs() / 120).min(10) {
                    self.send(WM_VSCROLL, op.0 as usize, 0);
                }
            } else {
                self.send(EM_LINESCROLL, 0, (units / 120) as isize);
            }
            if !self.finding.get() && !self.says_failed()
                && before == self.send(EM_GETFIRSTVISIBLELINE, 0, 0)
                && (direction < 0 && before == 0 || direction > 0)
            {
                self.scroll.end.set(direction);
                self.layout();
                if direction > 0 {
                    self.send(WM_VSCROLL, SB_BOTTOM.0 as usize, 0);
                }
            }
            self.show_scroll();
        }
    }
}

unsafe extern "system" fn editor(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    // These messages belong to the document, even while its host is showing
    // a different tab. Never route retries or expiry by the active window.
    if matches!(msg, WM_TIMER | EXPIRE) && let Some(n) = lookup(hwnd).filter(|n| n.edit == hwnd) {
        match (msg, w.0) {
            (WM_TIMER, AUTOSAVE | CHECKPOINT) => {
                if !n.modal.get() {
                    n.flush_note(n.selected.get());
                }
                return LRESULT(0);
            }
            (WM_TIMER, super::FADE) => {
                n.fade();
                return LRESULT(0);
            }
            (EXPIRE, _) => {
                n.expire();
                return LRESULT(0);
            }
            _ => {}
        }
    }
    if msg == WM_MOUSEWHEEL && let Some(n) = lookup(hwnd) {
        n.rails().hide();
        if w.0 & 8 == 0 {
            n.wheel(w);
        } else {
            // Keep RichEdit, the size menu and Fit using the same percentage.
            let units = n.scroll.zoom_remainder.get() + (w.0 >> 16) as i16 as i32;
            n.scroll.zoom_remainder.set(units % 120);
            for _ in 0..(units.abs() / 120).min(10) {
                n.command(if units > 0 { BIGGER } else { SMALLER });
            }
        }
        return LRESULT(0);
    }
    let pass = || unsafe { windows::Win32::UI::Shell::DefSubclassProc(hwnd, msg, w, l) };
    let Some(n) = lookup(hwnd).filter(|n| !n.composing.get()) else { return pass() };
    match msg {
        WM_NCHITTEST if hwnd == n.edit && !n.takes_mouse(hwnd, POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 }) => {
            return LRESULT(HTTRANSPARENT as isize);
        }
        WM_MOUSEMOVE => n.rails().editor_motion(hwnd, l, w),
        windows::Win32::UI::Controls::WM_MOUSELEAVE => n.rails().leave(),
        WM_CHAR | WM_PASTE | WM_CUT | WM_IME_STARTCOMPOSITION | WM_KEYDOWN if hwnd == n.edit => {
            if msg != WM_KEYDOWN {
                n.rails().hide();
            }
            if n.scroll.end.replace(0) != 0 {
                n.layout();
            }
        }
        // The note paints for the editor, with the glass under its letters.
        WM_PAINT => {
            let mut r = RECT::default();
            unsafe {
                let _ = GetUpdateRect(hwnd, Some(&mut r), false);
                let _ = ValidateRect(Some(hwnd), None);
                let _ = MapWindowPoints(Some(hwnd), Some(n.hwnd.get()), from_rect(&mut r));
            }
            n.compose(r);
            n.follow_caret();
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK if hwnd == n.edit => {
            let p = POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
            if let Some(mark) = n.box_at(p) {
                unsafe {
                    let _ = SetFocus(Some(hwnd));
                }
                n.click_box(mark);
                return LRESULT(0);
            }
        }
        WM_SETCURSOR if hwnd == n.edit && l.0 & 0xffff == HTCLIENT as isize => {
            let mut p = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut p);
                let _ = ScreenToClient(hwnd, &mut p);
                if n.box_at(p).is_some() {
                    let _ = SetCursor(LoadCursorW(None, IDC_HAND).ok());
                    return LRESULT(1);
                }
            }
        }
        _ => {}
    }
    let result = pass();
    if matches!(msg, WM_SETFOCUS | WM_KILLFOCUS | WM_KEYDOWN | WM_CHAR | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE | WM_SIZE)
        || (0xb0..=0xf0).contains(&msg) // (the editor's own messages: selecting, replacing, scrolling)
    {
        n.follow_caret();
    }
    result
}

fn from_rect(r: &mut RECT) -> &mut [POINT] {
    // (a rectangle is its two corners, as MapWindowPoints takes it)
    unsafe { std::slice::from_raw_parts_mut((r as *mut RECT).cast(), 2) }
}
pub(super) fn attach(hwnd: HWND) -> bool {
    unsafe { windows::Win32::UI::Shell::SetWindowSubclass(hwnd, Some(editor), 1, 0).as_bool() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_and_small_tracks() {
        assert!(Thumb::new(200, 28, 10, 10, 0).is_none());
        assert!(Thumb::new(0, 28, 20, 10, 0).is_none());
        let t = Thumb::new(24, 28, 30, 1, 6).unwrap();
        assert_eq!(t.length, 12);
        assert!(t.travel > 0);
        assert_eq!(t.at(-200), 0);
        assert_eq!(t.at(200), 29);
    }

    #[test]
    fn long_notes_keep_full_range() {
        let near_start = Thumb::new(400, 28, 4_000_000, 20, 123).unwrap();
        assert_eq!(near_start.at(near_start.offset), 123);
        assert_eq!(near_start.at(0), 0);
        let t = Thumb::new(5000, 84, 4_000_000, 80, 3_999_920).unwrap();
        assert_eq!(t.length, 84);
        assert_eq!(t.offset + t.length, 5000);
        assert_eq!(t.at(t.travel), 3_999_920);
        assert_eq!(t.at(t.travel / 2), 1_999_960);
    }
}
