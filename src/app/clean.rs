//! Clean view and pinning.
//!
//! Clean view shows only the pages: no title bar, tabs or size bar. A small grip floats in at the
//! top when the pointer comes near (it moves the window and holds pin, fade, More, back and
//! close), the scroll line shows while scrolling or near the right edge, and the small pages fly
//! out to the left of the window, in a little window of their own, where the screen has room.
//!
//! Pinned, the window stays above the others; with "Fade when pinned" it fades to a ghost while
//! the pointer is elsewhere and comes back as the pointer arrives. Both cost nothing while off.

use std::cell::Cell;

use gpui::WeakEntity;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_COLOR_NONE, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, ReleaseCapture, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW, GetWindowRect, HWND_NOTOPMOST, HWND_TOPMOST, IsZoomed, LWA_ALPHA,
    PostMessageW, SW_MAXIMIZE, SW_RESTORE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_SYSCOMMAND, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use super::*;

/// How far a pinned window fades while the pointer is elsewhere (of 255).
const GHOST: u8 = 96;
/// The grip shows while the pointer is this close to the top (logical px).
const GRIP_ZONE: f32 = 56.0;
/// The scroll line shows this long after a scroll, in clean view.
const BAR_SHOWS: Duration = Duration::from_millis(1200);
/// Between the window and the small pages flown out (logical px).
const FLY_GAP: f32 = 8.0;
/// The flyout window: just the panel (Windows gives it its edge, round corners and shadow).
const FLY_W: f32 = SIDE_W;

fn visible_rect(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut RECT as *mut _, std::mem::size_of::<RECT>() as u32) }.ok()?;
    Some(r)
}

fn work_area(hwnd: HWND) -> Option<RECT> {
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(mon, &mut info).as_bool().then_some(info.rcWork)
    }
}

fn inside(r: &RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

/// How the window was before clean view (it goes back there).
pub(super) struct Before {
    rect: RECT,
    maximized: bool,
    fit: Fit,
    zoom: f32,
}

/// The window on its way round the paper (in) or back (out).
pub(super) struct CleanAnim {
    start: Instant,
    from: RECT,
    to: RECT,
    /// The page held in place, where it was, and where it ends (None: where the layout puts it).
    page: usize,
    paper_from: (f32, f32),
    paper_to: Option<(f32, f32)>,
}

const ANIM: Duration = Duration::from_millis(260);

impl CleanAnim {
    fn progress(&self) -> f32 {
        (self.start.elapsed().as_secs_f32() / ANIM.as_secs_f32()).min(1.0)
    }
}

fn ease(a: f32) -> f32 {
    1.0 - (1.0 - a).powi(3)
}

fn lerp_rect(a: RECT, b: RECT, e: f32) -> RECT {
    let l = |x: i32, y: i32| (x as f32 + (y - x) as f32 * e).round() as i32;
    RECT { left: l(a.left, b.left), top: l(a.top, b.top), right: l(a.right, b.right), bottom: l(a.bottom, b.bottom) }
}

/// Puts the window's visible part at `v` (the window itself is a little larger: its invisible
/// resize border).
fn place_window(hwnd: HWND, v: RECT) {
    let (Some(now), mut w) = (visible_rect(hwnd), RECT::default()) else { return };
    unsafe {
        if GetWindowRect(hwnd, &mut w).is_err() {
            return;
        }
        let (dl, dt, dr, db) = (now.left - w.left, now.top - w.top, w.right - now.right, w.bottom - now.bottom);
        let _ = SetWindowPos(
            hwnd,
            None,
            v.left - dl,
            v.top - dt,
            (v.right - v.left) + dl + dr,
            (v.bottom - v.top) + dt + db,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Moves the window from another thread: done here, inside GPUI's own handling, the window's
/// new size would not reach GPUI (it lays out for the old one).
fn place_later(hwnd: HWND, v: RECT) {
    let h = hwnd.0 as isize;
    std::thread::spawn(move || place_window(HWND(h as *mut _), v));
}

/// The window's way from `from` to `to`, a step every few milliseconds, on a thread of its own
/// (see place_later); the paper's shift follows the same clock (CleanAnim::progress).
fn animate_window(hwnd: HWND, from: RECT, to: RECT, start: Instant) {
    let h = hwnd.0 as isize;
    std::thread::spawn(move || loop {
        let a = (start.elapsed().as_secs_f32() / ANIM.as_secs_f32()).min(1.0);
        place_window(HWND(h as *mut _), lerp_rect(from, to, ease(a)));
        if a >= 1.0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(7));
    });
}

/// Windows' thin line round the window: none in clean view (only the paper shows).
fn set_border(hwnd: HWND, on: bool) {
    let color: u32 = if on { DWMWA_COLOR_DEFAULT } else { DWMWA_COLOR_NONE };
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &color as *const u32 as *const _, 4);
    }
}

/// The small pages' own window, beside a window in clean view: it draws the side panel of the
/// Reader it belongs to, and never takes the keyboard.
pub(super) struct Flyout {
    reader: WeakEntity<Reader>,
    /// Where it should be (physical px: x, y, w, h), set by the Reader every frame.
    place: Rc<Cell<(i32, i32, i32, i32)>>,
    placed: (i32, i32, i32, i32),
    /// Its window (0 until the first frame), shared with the Reader for the pointer check.
    hwnd: Rc<Cell<isize>>,
}

impl Render for Flyout {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.hwnd.get() == 0 {
            if let Some(h) = backdrop::hwnd(window) {
                self.hwnd.set(h.0 as isize);
                unsafe {
                    let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
                    SetWindowLongPtrW(h, GWL_EXSTYLE, ex | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize);
                    // round corners, as the cards in the window
                    let round = DWMWCP_ROUND;
                    let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as *const _, std::mem::size_of_val(&round) as u32);
                }
            }
        }
        let place = self.place.get();
        if place != self.placed && place.2 > 0 && self.hwnd.get() != 0 {
            self.placed = place;
            // (from another thread: see place_later)
            let h = self.hwnd.get();
            std::thread::spawn(move || unsafe {
                let _ = SetWindowPos(HWND(h as *mut _), Some(HWND_TOPMOST), place.0, place.1, place.2, place.3, SWP_NOACTIVATE);
            });
        }
        let panel = self.reader.upgrade().map(|r| {
            r.update(cx, |r, cx| {
                let t = r.theme();
                r.side_panel(&t, true, cx).into_any_element()
            })
        });
        div().id("flyout").relative().size_full().children(panel)
    }
}

impl Reader {
    /// How tall the title bar is: none in clean view.
    pub(super) fn top_h(&self) -> f32 {
        if self.clean { 0.0 } else { TITLE_H }
    }

    /// The pages' margins in this view (none in clean view: the window is the paper).
    pub(super) fn margin_top(&self) -> f32 {
        if self.clean { 0.0 } else { layout::TOP }
    }

    pub(super) fn margin_bottom(&self) -> f32 {
        if self.clean { 0.0 } else { layout::BOTTOM }
    }

    /// Where page `page` sits on the screen now (physical px, its top left corner).
    fn paper_on_screen(&self, page: usize) -> Option<(f32, f32)> {
        let (_, l) = self.t.layout.as_ref()?;
        let p = l.pages.get(page)?;
        let mut o = POINT::default();
        unsafe { ClientToScreen(HWND(self.hwnd as *mut _), &mut o) }.ok().ok()?;
        let s = self.scale;
        Some((
            o.x as f32 + self.left * s + p.x as f32 - self.t.scroll.0 as f32,
            o.y as f32 + self.top_h() * s + p.y as f32 - self.t.scroll.1 as f32,
        ))
    }

    /// Clean view on or off. On, the window draws in round the paper (the page in view keeps its
    /// place on the screen) until only the paper is left; off, it lets go back to where it was.
    pub(super) fn toggle_clean(&mut self, cx: &mut Context<Self>) {
        if self.clean_anim.is_some() {
            return;
        }
        self.grip = false;
        self.more = false;
        self.menu = None;
        self.t.side.target = 0.0;
        self.t.side.t = 0.0;
        self.wanted.clear();
        let hwnd = HWND(self.hwnd as *mut _);
        let has_paper = self.t.doc.is_some() && self.t.layout.is_some() && self.hwnd != 0;
        if !self.clean {
            self.split = None;
            let page = self.current_page();
            let (Some(v0), Some(work), Some(paper), true) = (visible_rect(hwnd), work_area(hwnd), self.paper_on_screen(page), has_paper) else {
                self.clean = true;
                self.watch_pointer(cx);
                cx.notify();
                return;
            };
            let l = self.t.layout.as_ref().unwrap().1.clone();
            let pb = l.pages[page];
            let widest = l.pages.iter().map(|p| p.w).max().unwrap_or(pb.w);
            let (ww, wh) = (work.right - work.left, work.bottom - work.top);
            let w = widest.min(ww);
            let h = pb.h.min(wh);
            let x = ((paper.0.round() as i32) - (widest - pb.w) / 2).clamp(work.left, work.right - w);
            let (y, off) = if pb.h <= wh {
                ((paper.1.round() as i32).clamp(work.top, work.bottom - h), 0)
            } else {
                // a page taller than the screen: the window takes the screen's height, and the
                // part of the page in view stays in view
                (work.top, (work.top - paper.1.round() as i32).clamp(0, pb.h - h))
            };
            let to = RECT { left: x, top: y, right: x + w, bottom: y + h };
            let paper_to = ((x + (w - pb.w) / 2) as f32, (y - off) as f32);
            let maximized = unsafe { IsZoomed(hwnd) }.as_bool();
            self.before_clean = Some(Before { rect: v0, maximized, fit: self.t.fit, zoom: self.t.zoom });
            if maximized {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                place_later(hwnd, v0);
            }
            self.t.fit = Fit::Free;
            self.clean = true;
            self.place_after = Some((page, off as f64));
            self.clean_anim = Some(CleanAnim { start: Instant::now(), from: v0, to, page, paper_from: paper, paper_to: Some(paper_to) });
            set_border(hwnd, false);
        } else {
            let page = self.current_page();
            let before = self.before_clean.take();
            let (Some(v0), Some(paper), true) = (visible_rect(hwnd), self.paper_on_screen(page), has_paper) else {
                self.clean = false;
                if let Some(b) = before {
                    self.t.fit = b.fit;
                }
                set_border(hwnd, true);
                cx.notify();
                return;
            };
            let off = self.t.layout.as_ref().and_then(|(_, l)| l.pages.get(page)).map_or(0.0, |p| self.t.scroll.1 - p.y as f64);
            let to = before.as_ref().map_or(v0, |b| b.rect);
            self.clean = false;
            self.place_after = Some((page, off - (layout::TOP * self.scale) as f64));
            self.clean_anim = Some(CleanAnim { start: Instant::now(), from: v0, to, page, paper_from: paper, paper_to: None });
            self.before_clean = before;
            set_border(hwnd, true);
        }
        self.run_clean_anim(cx);
        cx.notify();
    }

    /// Moves the window (about a quarter of a second, easing out) and redraws meanwhile.
    fn run_clean_anim(&mut self, cx: &mut Context<Self>) {
        self.watch_pointer(cx);
        if let Some(a) = &self.clean_anim {
            animate_window(HWND(self.hwnd as *mut _), a.from, a.to, a.start);
        }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(8)).await;
            let go_on = this
                .update(cx, |r, cx| {
                    let Some(a) = &r.clean_anim else { return false };
                    cx.notify();
                    // (a moment past the end, for the last move to arrive)
                    if a.start.elapsed() < ANIM + Duration::from_millis(40) {
                        return true;
                    }
                    // arrived: the document fits the paper from now on (or as it was, back out)
                    let entering = r.clean;
                    r.clean_anim = None;
                    r.place_after = None;
                    r.paint_shift = (0.0, 0.0);
                    if entering {
                        r.t.fit = Fit::Width;
                    } else if let Some(b) = r.before_clean.take() {
                        r.t.fit = b.fit;
                        if b.fit == Fit::Free {
                            r.t.zoom = b.zoom;
                        }
                        if b.maximized {
                            unsafe {
                                let _ = ShowWindow(HWND(r.hwnd as *mut _), SW_MAXIMIZE);
                            }
                        }
                    }
                    false
                })
                .unwrap_or(false);
            if !go_on {
                break;
            }
        })
        .detach();
    }

    /// How far the pages are drawn off their place this frame (logical px), so the paper keeps
    /// its spot on the screen while the window moves round it.
    pub(super) fn clean_shift(&self, _window: &Window) -> (f32, f32) {
        let Some(a) = &self.clean_anim else { return (0.0, 0.0) };
        let Some(now) = self.paper_on_screen(a.page) else { return (0.0, 0.0) };
        let e = ease(a.progress());
        let to = a.paper_to.unwrap_or(now);
        let want = (a.paper_from.0 + (to.0 - a.paper_from.0) * e, a.paper_from.1 + (to.1 - a.paper_from.1) * e);
        ((want.0 - now.0) / self.scale, (want.1 - now.1) / self.scale)
    }

    /// After the window was sized by hand in clean view: it takes the paper's height again
    /// (the paper follows the width; a page taller than the screen keeps the screen's height).
    fn snap_to_paper(&mut self) {
        if !self.clean || self.clean_anim.is_some() || self.t.doc.is_none() {
            return;
        }
        let hwnd = HWND(self.hwnd as *mut _);
        if unsafe { IsZoomed(hwnd) }.as_bool() {
            return;
        }
        let (Some(v), Some(work), Some((_, l))) = (visible_rect(hwnd), work_area(hwnd), self.t.layout.as_ref()) else { return };
        let page = self.current_page();
        let Some(pb) = l.pages.get(page) else { return };
        // (only once the layout has caught up with the window's width)
        if (l.width - (v.right - v.left)).abs() > 2 {
            return;
        }
        let h = pb.h.min(work.bottom - work.top);
        if ((v.bottom - v.top) - h).abs() <= 2 {
            return;
        }
        let top = v.top.min(work.bottom - h).max(work.top);
        place_later(hwnd, RECT { left: v.left, top, right: v.right, bottom: top + h });
    }

    pub(super) fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        self.pinned = !self.pinned;
        let hwnd = HWND(self.hwnd as *mut _);
        unsafe {
            let _ = SetWindowPos(hwnd, Some(if self.pinned { HWND_TOPMOST } else { HWND_NOTOPMOST }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        if !self.pinned {
            self.set_alpha(255);
        }
        self.watch_pointer(cx);
        let text = if self.pinned { "Pinned on top" } else { "Unpinned" };
        self.show_toast(text.into(), cx);
    }

    pub(super) fn toggle_ghost(&mut self, cx: &mut Context<Self>) {
        self.settings.ghost = !self.settings.ghost;
        self.settings.zoom = self.zoom_setting();
        self.settings.save();
        let text = if self.settings.ghost { "Fade when pinned: on" } else { "Fade when pinned: off" };
        self.show_toast(text.into(), cx);
    }

    pub(super) fn toggle_clean_start(&mut self, cx: &mut Context<Self>) {
        self.settings.clean_start = !self.settings.clean_start;
        self.settings.zoom = self.zoom_setting();
        self.settings.save();
        let text = if self.settings.clean_start { "Opens in clean view" } else { "Opens with the title bar" };
        self.show_toast(text.into(), cx);
    }

    /// The window's see-through amount (255 solid); the window becomes layered for it once.
    fn set_alpha(&mut self, a: u8) {
        if a == self.alpha || self.hwnd == 0 {
            return;
        }
        let hwnd = HWND(self.hwnd as *mut _);
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if ex & WS_EX_LAYERED.0 as isize == 0 {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
            }
            let _ = SetLayeredWindowAttributes(hwnd, windows::Win32::Foundation::COLORREF(0), a, LWA_ALPHA);
        }
        self.alpha = a;
    }

    /// While pinned or in clean view: where the pointer is, a few times a second (the window
    /// isn't told when the pointer leaves it). Fades a pinned window, hides the grip.
    pub(super) fn watch_pointer(&mut self, cx: &mut Context<Self>) {
        if self.watching {
            return;
        }
        self.watching = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(40)).await;
            let go_on = this
                .update(cx, |r, cx| {
                    if !r.pinned && !r.clean {
                        r.watching = false;
                        r.set_alpha(255);
                        return false;
                    }
                    let mut p = POINT::default();
                    let _ = unsafe { GetCursorPos(&mut p) };
                    // (SKYLEAF_POINTER=inside|outside, or file:<path> holding one of them: test
                    // runs, whose pointer is elsewhere)
                    let forced = std::env::var("SKYLEAF_POINTER").ok().map(|v| match v.strip_prefix("file:") {
                        Some(f) => std::fs::read_to_string(f).unwrap_or_default().trim().to_string(),
                        None => v,
                    });
                    let over = forced.as_deref().map(|f| f == "inside").unwrap_or(false)
                        || (forced.is_none() && visible_rect(HWND(r.hwnd as *mut _)).is_some_and(|w| inside(&w, p)))
                        || (r.fly_hwnd.get() != 0 && visible_rect(HWND(r.fly_hwnd.get() as *mut _)).is_some_and(|w| inside(&w, p)));
                    // (a button held: moving or sizing the window, or dragging out of it)
                    let held = unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 || GetAsyncKeyState(VK_RBUTTON.0 as i32) < 0 };
                    let solid = !r.pinned || !r.settings.ghost || over || held || r.drag.is_some() || r.ask_save.is_some() || r.update.is_some();
                    let target = if solid { 255 } else { GHOST };
                    if r.alpha != target {
                        // a short fade: about a sixth of a second
                        let step = 40i32;
                        let a = r.alpha as i32;
                        let next = if target > r.alpha { (a + step * 2).min(255) } else { (a - step).max(target as i32) };
                        r.set_alpha(next as u8);
                    }
                    if !over && r.grip && !r.grip_hover && !held {
                        r.grip = false;
                        cx.notify();
                    }
                    if !held {
                        r.snap_to_paper();
                    }
                    true
                })
                .unwrap_or(false);
            if !go_on {
                break;
            }
        })
        .detach();
    }

    /// The pointer moved in clean view: the grip near the top, the scroll line near the right.
    pub(super) fn clean_pointer(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        if !self.clean {
            return;
        }
        let grip = y < GRIP_ZONE;
        let edge = x > self.left + self.view.0 - 28.0;
        if grip != self.grip || edge != self.bar_near {
            self.grip = grip;
            self.bar_near = edge;
            cx.notify();
        }
    }

    /// Whether the scroll line shows (always outside clean view).
    pub(super) fn bar_shown(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.clean {
            return true;
        }
        let recent = self.last_scroll.is_some_and(|t| t.elapsed() < BAR_SHOWS);
        if recent && !self.bar_timer {
            // hide it again once the scrolling stops
            self.bar_timer = true;
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(300)).await;
                    let done = this
                        .update(cx, |r, cx| {
                            if r.last_scroll.is_some_and(|t| t.elapsed() < BAR_SHOWS) {
                                return false;
                            }
                            r.bar_timer = false;
                            cx.notify();
                            true
                        })
                        .unwrap_or(true);
                    if done {
                        break;
                    }
                }
            })
            .detach();
        }
        recent || self.bar_near || matches!(self.drag, Some(Drag::Thumb { .. }))
    }

    /// Alt + drag anywhere moves the window: Windows' own move, as from a title bar.
    pub(super) fn start_window_move(&self) {
        unsafe {
            let _ = ReleaseCapture();
            // (SC_MOVE | HTCAPTION: "move with the mouse", which follows the held button)
            let _ = PostMessageW(Some(HWND(self.hwnd as *mut _)), WM_SYSCOMMAND, WPARAM(0xF012), LPARAM(0));
        }
    }

    /// Opens, places, redraws or closes the flyout to match the side panel (clean view only).
    pub(super) fn sync_flyout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let want = self.clean && self.t.doc.is_some() && self.t.side.t > 0.0 && self.print.is_none();
        let main = HWND(self.hwnd as *mut _);
        let room = want.then(|| (visible_rect(main), work_area(main))).and_then(|(r, w)| Some((r?, w?)));
        let scale = window.scale_factor();
        let fly_w = (FLY_W * scale).round() as i32;
        let gap = (FLY_GAP * scale).round() as i32;
        let place = room.and_then(|(r, work)| {
            let x = r.left - gap - fly_w;
            (x >= work.left).then_some((x, r.top, fly_w, r.bottom - r.top))
        });
        match (place, &self.flyout) {
            (Some(p), Some(handle)) => {
                self.fly_place.set(p);
                let handle = *handle;
                // (the other window is redrawn after this one's frame)
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, w, _| w.refresh());
                });
            }
            (Some(p), None) if !self.fly_opening => {
                self.fly_opening = true;
                self.fly_place.set(p);
                let weak = cx.entity().downgrade();
                let (place, hwnd) = (self.fly_place.clone(), self.fly_hwnd.clone());
                let b = window.bounds();
                let bounds = Bounds::new(point(b.origin.x - px(FLY_W + FLY_GAP), b.origin.y), size(px(FLY_W), b.size.height));
                cx.defer(move |cx| {
                    use gpui::{WindowBackgroundAppearance, WindowKind, WindowOptions};
                    let w = weak.clone();
                    let handle = cx
                        .open_window(
                            WindowOptions {
                                window_bounds: Some(WindowBounds::Windowed(bounds)),
                                titlebar: None,
                                focus: false,
                                show: true,
                                kind: WindowKind::PopUp,
                                is_movable: false,
                                is_resizable: false,
                                is_minimizable: false,
                                window_background: WindowBackgroundAppearance::Transparent,
                                app_id: Some("Skyleaf".into()),
                                ..Default::default()
                            },
                            |_, cx| cx.new(|_| Flyout { reader: w, place, placed: (0, 0, 0, 0), hwnd }),
                        )
                        .ok();
                    let _ = weak.update(cx, |r, cx| {
                        r.fly_opening = false;
                        r.flyout = handle;
                        cx.notify();
                    });
                });
            }
            (None, Some(handle)) => {
                let handle = *handle;
                self.flyout = None;
                self.fly_hwnd.set(0);
                self.t.side.hovered = false;
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, w, _| w.remove_window());
                });
            }
            _ => {}
        }
    }

    /// Whether the side panel is drawn in the flyout (not over the pages).
    pub(super) fn flown_out(&self) -> bool {
        self.flyout.is_some() || self.fly_opening
    }

    /// The grip at the top of a window in clean view.
    pub(super) fn clean_grip(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self
            .t
            .doc
            .as_ref()
            .and_then(|d| d.path.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "Skyleaf".into());
        let button = |id: &'static str, icon_name: &'static str, tip_text: &str, on: bool, cx: &mut Context<Self>, f: fn(&mut Reader, &mut Window, &mut Context<Reader>)| {
            self.ghost(id, t, 30.0, 26.0, true, on, tip_text.into(), |c| icon(icon_name, 15.0, c).into_any_element(), cx, f)
        };
        let max_name = ((self.win.0 - 260.0) / 7.0).clamp(6.0, 48.0) as usize;
        let name = if name.chars().count() > max_name {
            let c: Vec<char> = name.chars().collect();
            format!("{}…", c[..max_name.saturating_sub(1)].iter().collect::<String>())
        } else {
            name
        };
        div()
            .absolute()
            .top(px(8.0))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .id("clean-grip")
                    .occlude()
                    .h(px(34.0))
                    .px(px(4.0))
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .rounded(px(10.0))
                    .bg(with_alpha(t.pill, if t.dark() { 0.86 } else { 0.90 }))
                    .border_1()
                    .border_color(t.stroke2)
                    .shadow(vec![
                        BoxShadow { color: t.shadow2, offset: point(px(0.), px(6.)), blur_radius: px(18.), spread_radius: px(0.) },
                        BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) },
                    ])
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.grip_hover = *h;
                        cx.notify();
                    }))
                    // the name: holding it moves the window (double-click maximizes)
                    .child(
                        div()
                            .h_full()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .pl(px(8.0))
                            .pr(px(10.0))
                            .window_control_area(WindowControlArea::Drag)
                            .child(icon("mark", 14.0, t.accent_fg))
                            .child(div().text_size(px(12.0)).text_color(t.text2).whitespace_nowrap().child(name)),
                    )
                    .child(div().w(px(1.0)).h(px(16.0)).bg(t.stroke2))
                    .child(button("grip-pin", "pin", if self.pinned { "Unpin (Ctrl+Shift+T)" } else { "Pin on top (Ctrl+Shift+T)" }, self.pinned, cx, |r, _, cx| r.toggle_pin(cx)))
                    .child(button("grip-fade", "fade", if self.settings.ghost { "Fade when pinned: on" } else { "Fade when pinned: off" }, self.settings.ghost, cx, |r, _, cx| r.toggle_ghost(cx)))
                    .child(button("grip-more", "more", "More", self.more, cx, |r, _, cx| {
                        let just_closed = r.more_closed.is_some_and(|c| c.elapsed() < Duration::from_millis(200));
                        r.more = !r.more && !just_closed;
                        r.menu = None;
                        cx.notify();
                    }))
                    .child(button("grip-exit", "clean", "Leave clean view (Ctrl+Shift+F, Esc)", false, cx, |r, _, cx| r.toggle_clean(cx)))
                    .child(button("grip-close", "close", "Close", false, cx, |r, w, cx| {
                        if r.request_close_window(w, cx) {
                            w.remove_window();
                        }
                    })),
            )
    }
}
