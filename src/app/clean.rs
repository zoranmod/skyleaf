//! Clean view and pinning.
//!
//! Clean view shows only the pages: no title bar, tabs or size bar. A small grip floats in at the
//! top when the pointer comes near (it moves the window and holds pin, fade, More, back,
//! maximize/Snap and close), the scroll line shows while scrolling or near the right edge, and the small pages fly
//! out to the left of the window, in a little window of their own, where the screen has room.
//!
//! Pinned, the window stays above the others; with "Fade when pinned" it fades to a ghost while
//! the pointer is elsewhere and comes back as the pointer arrives. Both cost nothing while off.

use gpui::AnimationExt as _;

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_COLOR_NONE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW, GetWindowRect, HWND_NOTOPMOST, HWND_TOPMOST, IsZoomed, LWA_ALPHA,
    PostMessageW, SW_MAXIMIZE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetLayeredWindowAttributes,
    SetWindowLongPtrW, SetWindowPos, WINDOWPLACEMENT, WM_SYSCOMMAND, WS_EX_LAYERED,
};

use super::*;

/// The grip shows while the pointer is this close to the top (logical px).
const GRIP_ZONE: f32 = 56.0;
/// The scroll line shows this long after a scroll, in clean view.
const BAR_SHOWS: Duration = Duration::from_millis(1200);
/// The scroll bar fades out over the last part of that (Preview's, about a second in all).
pub(super) const BAR_FADE: Duration = Duration::from_millis(240);
pub(super) fn work_area(hwnd: HWND) -> Option<RECT> {
    unsafe {
        super::placement::monitor_work(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST))
    }
}

fn native_drag(main: HWND) -> bool {
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{GetGUIThreadInfo, GUITHREADINFO};
    unsafe {
        if GetCapture() == main {
            return true;
        }
        let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        GetGUIThreadInfo(GetCurrentThreadId(), &mut info).is_ok() && info.hwndMoveSize == main
    }
}

#[path = "paper_window.rs"]
pub(super) mod paper_window;
pub(super) use paper_window::PaperWindow;
#[path = "zoom_cover.rs"]
mod zoom_cover;
pub(super) use zoom_cover::ZoomCover;
use paper_window::{Command, Paper, client_rect, height, placement, width};

#[derive(Clone, Copy)]
pub(super) struct OpeningPaper {
    doc: u64,
    target: RECT,
    requested: bool,
    placement_started: Option<Instant>,
}

impl OpeningPaper {
    fn use_actual_bounds(&self, positioning: bool, now: Instant) -> bool {
        (self.requested && !positioning)
            || self.placement_started.is_some_and(|started| now.duration_since(started) >= Duration::from_millis(500))
    }
}

/// The regular window's exact restore bounds and normal/maximized placement, kept across
/// the entire clean session even when a different tab is opened or the paper is resized.
pub(super) struct Before {
    client: RECT,
    outer: RECT,
    placement: WINDOWPLACEMENT,
    arranged: bool,
    scale: f32,
    doc: u64,
    fit: Fit,
    zoom: f32,
    split: Option<(Split, u64)>,
    photo: Option<photos::ReturnView>,
    paper: (i32, i32),
    page: usize,
    entry_depth: f64,
}

pub(super) struct CleanAnim {
    start: Instant,
    doc: u64,
    from: RECT,
    to: RECT,
    page: usize,
    paper_from: (i32, i32),
    paper_to: (i32, i32),
    first_width: i32,
    last_width: i32,
    final_posted: bool,
    restored: bool,
    keep_placement: bool,
}

const ANIM: Duration = Duration::from_millis(240);

impl CleanAnim {
    fn progress(&self) -> f32 {
        let t = (self.start.elapsed().as_secs_f32() / ANIM.as_secs_f32()).min(1.0);
        1.0 - (1.0 - t).powi(3)
    }

    fn lerp(&self, a: i32, b: i32) -> i32 {
        a + ((b - a) as f32 * self.progress()).round() as i32
    }

    fn rect(&self) -> RECT {
        RECT { left: self.lerp(self.from.left, self.to.left), top: self.lerp(self.from.top, self.to.top),
            right: self.lerp(self.from.right, self.to.right), bottom: self.lerp(self.from.bottom, self.to.bottom) }
    }
}

/// Windows' thin line round the window: none in clean view (only the paper shows).
fn set_border(hwnd: HWND, on: bool) {
    let color: u32 = if on { DWMWA_COLOR_DEFAULT } else { DWMWA_COLOR_NONE };
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &color as *const u32 as *const _, 4);
    }
}

impl Reader {
    /// How tall the title bar is: none in clean view.
    pub(super) fn top_h(&self) -> f32 {
        if self.print_only { return 0.0 }
        if self.clean && (self.paper_window.is_some() || self.paper_unavailable || (self.t.doc.is_none() && self.photo_native_size().is_none())) { 0.0 } else { self.normal_title_h() }
    }

    /// The pages' margins in this view (none in clean view: the window is the paper).
    pub(super) fn margin_top(&self) -> f32 {
        if self.clean && self.paper_window.is_some() { 0.0 } else { layout::TOP }
    }

    pub(super) fn margin_bottom(&self) -> f32 {
        if self.clean && self.paper_window.is_some() { 0.0 } else { layout::BOTTOM }
    }

    /// Whether the photo at `zoom` fits a window on this screen (None: not in a paper window).
    pub(super) fn photo_fits_window(&self, zoom: f32) -> Option<bool> {
        self.paper_window.as_ref()?;
        self.photo_native_size()?;
        let work = work_area(HWND(self.hwnd as *mut _))?;
        let (unit, sheet) = self.paper_geometry(0)?;
        let (_, max) = sheet.limits(work);
        Some((unit * zoom).round() as i32 <= max)
    }

    fn paper_geometry(&self, page: usize) -> Option<(f32, Paper)> {
        if let Some((w, h)) = self.photo_native_size() {
            return Some((w, Paper { ratio: f64::from(h) / f64::from(w), min_width: 1, max_width: (w * 16.0).round() as i32, fit_height: true }));
        }
        let &(w, h) = self.t.doc.as_ref()?.pages.get(page)?;
        let (w, h) = if self.t.rot.is_multiple_of(2) { (w, h) } else { (h, w) };
        let unit = w * layout::PT_TO_PX * self.scale;
        Some((unit, Paper {
            ratio: h as f64 / w as f64,
            min_width: (unit * layout::MIN_ZOOM).round().max(1.0) as i32,
            max_width: (unit * layout::MAX_ZOOM).round().max(1.0) as i32,
            fit_height: false,
        }))
    }

    fn paper_position(&self, page: usize, client: RECT) -> Option<(i32, i32)> {
        let p = self.t.layout.as_ref()?.1.pages.get(page)?;
        Some((client.left + (self.left * self.scale).round() as i32 + p.x - self.t.scroll.0.floor() as i32,
            client.top + (self.top_h() * self.scale).round() as i32 + p.y - self.t.scroll.1.floor() as i32))
    }

    fn enter_paper(&mut self, animate: bool) -> bool {
        let hwnd = HWND(self.hwnd as *mut _);
        let arranged = paper_window::arranged(hwnd);
        let docked = arranged || unsafe { IsZoomed(hwnd) }.as_bool();
        let reading_y = self.t.scroll.1 + f64::from((self.margin_top() * self.scale).round());
        let page = if docked { self.t.layout.as_ref().map_or(0, |(_, l)| l.page_at(reading_y.floor() as i32)) }
            else { self.current_page() };
        let (Some(from), Some(work), Some(wp), Some((_, sheet))) =
            (client_rect(hwnd), work_area(hwnd), placement(hwnd), self.paper_geometry(page)) else { return false };
        let (Some(paper), Some(pb)) = (self.paper_position(page, from),
            self.t.layout.as_ref().and_then(|(_, l)| l.pages.get(page).copied())) else { return false };
        if self.paper_window.is_none() {
            self.paper_window = PaperWindow::attach(hwnd);
        }
        let Some(native) = self.paper_window.as_ref() else { return false };
        native.cancel();
        let to = if animate || docked {
            sheet.at(paper.0, paper.1, pb.w, work)
        } else {
            sheet.opening(work, self.photo_native_size().map(|(w, _)| w as i32), super::placement::origin(self.hwnd))
        };
        self.clean_float_width = width(to) as f32 / self.scale;
        self.clean_undocking = false;
        self.clean_work_height = height(work);
        let paper_h = (width(to) as f64 * sheet.ratio).round().max(1.0) as i32;
        // If the new window reaches the work-area boundary before it reaches the paper,
        // extend the paper colour up/down to that boundary. Its ink stays exactly still.
        let final_y = if animate || docked { paper.1 } else { to.top };
        let last = self.photo_native_size().is_some() || self.t.doc.as_ref().is_some_and(|d| page + 1 == d.pages.len());
        self.clean_padding = (
            if page == 0 { (final_y - to.top).clamp(0, height(to)) } else { 0 },
            if last { (to.bottom.saturating_sub(final_y.saturating_add(paper_h))).clamp(0, height(to)) } else { 0 },
        );
        let entry_depth = if docked {
            ((reading_y - f64::from(pb.y)) / f64::from(pb.h)).clamp(0.0, 1.0)
        } else { (to.top - final_y) as f64 / paper_h as f64 };
        if self.before_clean.is_none() {
            let mut outer = RECT::default();
            let _ = unsafe { GetWindowRect(hwnd, &mut outer) };
            let split = self.split.and_then(|s| self.tabs.get(s.other).map(|other| (s, other.doc_id)));
            self.before_clean = Some(Before { client: from, outer, placement: wp, arranged, scale: self.scale, doc: self.t.doc_id,
                fit: self.t.fit, zoom: self.t.zoom, split, paper, page, entry_depth, photo: self.regular_photo_view(pb, paper) });
        }
        self.split = None;
        self.t.target = None;
        self.clean_shape = None;
        native.paper(Some(sheet));
        if docked {
            // Windows keeps the zone and its restore bounds. Carry the reading position
            // from the regular pane to the top of the width-fitted column.
            self.clean_zone = true;
            self.clean_padding = (0, 0);
            self.clean_anim = None;
            self.t.anchor = Some(Anchor { page, fx: 0.0, fy: entry_depth, view_x: 0.0, view_y: 0.0 });
        } else if !animate {
            self.clean_zone = false;
            self.clean_anim = None;
            self.opening_paper = Some(OpeningPaper { doc: self.t.doc_id, target: to, requested: false, placement_started: None });
            self.t.anchor = Some(Anchor { page, fx: 0.0, fy: 0.0, view_x: 0.0, view_y: f64::from(final_y - to.top) });
        } else {
            self.clean_zone = false;
            self.clean_anim = Some(CleanAnim { start: Instant::now(), doc: self.t.doc_id, from, to, page,
                paper_from: paper, paper_to: (to.left, final_y), first_width: pb.w, last_width: width(to),
                final_posted: false, restored: false, keep_placement: false });
        }
        set_border(hwnd, false);
        true
    }

    fn leave_paper(&mut self) {
        let hwnd = HWND(self.hwnd as *mut _);
        // Opening a regular tab from a floating photo must not resurrect the
        // old centred restore rectangle. Esc still restores the original view.
        if let Some(before) = self.before_clean.as_mut()
            && self.t.doc_id != before.doc && !before.arranged
            && before.placement.showCmd != SW_MAXIMIZE.0 as u32
            && self.paper_window.as_ref().is_some_and(|w| !w.shell_owns())
            && let Some((x, y)) = super::placement::origin(self.hwnd) {
            let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if unsafe { GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut m) }.as_bool() {
                let work = m.rcWork;
                let r = before.client;
                let left = x.clamp(work.left, (work.right - width(r)).max(work.left));
                let top = y.clamp(work.top, (work.bottom - height(r)).max(work.top));
                let shift = |r: RECT, dx, dy| RECT {
                    left: r.left + dx, right: r.right + dx, top: r.top + dy, bottom: r.bottom + dy,
                };
                before.client = shift(r, left - r.left, top - r.top);
                before.placement.rcNormalPosition = shift(before.outer,
                    left - r.left + m.rcMonitor.left - work.left,
                    top - r.top + m.rcMonitor.top - work.top);
            }
        }
        let Some(before) = self.before_clean.as_ref() else { return };
        let Some(native) = self.paper_window.as_ref() else { return };
        native.cancel();
        let page = if self.clean_zone { self.t.layout.as_ref().map_or(0, |(_, l)| l.page_at(self.t.scroll.1.floor() as i32)) }
            else { self.current_page() };
        let from = client_rect(hwnd).unwrap_or(before.client);
        let paper = self.paper_position(page, from).unwrap_or((from.left, from.top));
        let (pw, ph) = self.t.layout.as_ref().and_then(|(_, l)| l.pages.get(page))
            .map_or((width(from), height(from)), |p| (p.w, p.h));
        let to = before.client;
        let same_doc = self.t.doc_id == before.doc;
        let target_zoom = if same_doc { before.zoom } else { self.t.zoom };
        let photo_return = before.photo.filter(|_| same_doc).zip(self.photo_native_size())
            .map(|(view, size)| view.frame(size, self.t.rot, before.fit, before.zoom));
        let dpi = if self.photo_native_size().is_some() { 1.0 } else { before.scale / self.scale };
        let last_width = photo_return.as_ref().map_or_else(|| self.paper_geometry(page).map_or(pw,
            |(unit, _)| (unit * dpi * target_zoom).round().max(1.0) as i32), |p| p.width);
        self.split = before.split.and_then(|(mut s, other)| {
            let companion = if self.t.doc_id == other {
                s.live_left = !s.live_left;
                before.doc
            } else { other };
            s.other = self.tabs.iter().enumerate().find(|(i,t)| *i != self.cur && t.doc_id == companion)?.0;
            Some(s)
        });
        let depth = (from.top - paper.1) as f64 / ph.max(1) as f64;
        let target_h = ph as f64 * last_width as f64 / pw.max(1) as f64;
        let screen_target = if let Some(p) = &photo_return { p.origin } else if same_doc && before.page == page {
            (before.paper.0, before.paper.1 - ((depth - before.entry_depth) * target_h).round() as i32)
        } else {
            // (the sidebar's column is back by the time the window is: the pages land beside it)
            let column = if self.sidebar_open() && self.sidebar_fed() { (sidebar::COLUMN * before.scale).round() as i32 } else { 0 };
            let room = width(to) - column;
            let left = column + self.split.filter(|s| !s.live_left).map_or(0, |s| (room as f32 * s.ratio).round() as i32);
            let pane_w = self.split.map_or(room, |s| (room as f32 * if s.live_left { s.ratio } else { 1.0 - s.ratio }).round() as i32);
            (to.left + left + (pane_w - last_width) / 2,
             to.top + ((self.normal_title_h() + layout::TOP) * before.scale).round() as i32 - (depth * target_h).round() as i32)
        };
        native.paper(None);
        self.t.target = None;
        // Paper fills the top frame, so an unchanged Snap zone can have different
        // client heights on entry and exit. Compare the shell's outer bounds.
        let mut outer = RECT::default();
        let keep_placement = native.shell_owns()
            && (before.arranged || before.placement.showCmd == SW_MAXIMIZE.0 as u32)
            && unsafe { GetWindowRect(hwnd, &mut outer) }.is_ok() && outer == before.outer;
        self.clean_anim = Some(CleanAnim { start: Instant::now(), doc: self.t.doc_id, from, to, page,
            paper_from: paper, paper_to: screen_target, first_width: pw, last_width,
            final_posted: false, restored: keep_placement || before.arranged, keep_placement });
    }

    pub(super) fn toggle_clean(&mut self, cx: &mut Context<Self>) {
        self.zoom_cover = None;
        // (a zoom's glide lands first: the window wraps round the page as it will be)
        self.finish_glide();
        self.finish_page_glide();
        self.paper_unavailable = false;
        self.reset_clean_controls();
        self.close_menus();
        self.hide_side();
        self.wanted.clear();
        if self.clean {
            self.leave_paper();
            self.clean = false;
        } else {
            self.presented_file = self.loaded_file();
            self.enter_paper(true);
            self.clean = true;
            self.watch_pointer(cx);
        }
        cx.notify();
    }

    pub(super) fn clean_moving(&self) -> bool {
        self.clean_anim.is_some() || self.paper_window.as_ref().is_some_and(PaperWindow::moving)
    }

    /// All animation is driven by presented GPUI frames. Geometry is posted to our subclass:
    /// synchronous WM_SIZE/WM_MOVE then arrive with no Reader or GPUI Window borrowed.
    pub(super) fn step_clean_window(&mut self, window: &mut Window) {
        let Some(native) = self.paper_window.as_ref() else { return };
        if native.interrupted() && self.clean_anim.is_some() {
            // The user's native move or resize takes ownership immediately.
            self.clean_anim = None;
            if !self.clean {
                self.finish_leave();
            }
            return;
        }
        let Some(a) = self.clean_anim.as_mut() else { return };
        if self.clean && a.doc != self.t.doc_id {
            native.cancel();
            self.clean_anim = None;
            self.clean_shape = None;
            return;
        }
        if !a.final_posted {
            let done = a.start.elapsed() >= ANIM;
            if !a.keep_placement {
                native.post(Command::Animation(if done { a.to } else { a.rect() }));
            }
            a.final_posted = done;
        }
        window.request_animation_frame();
    }

    fn finish_leave(&mut self) {
        if let Some(before) = self.before_clean.take()
            && before.doc == self.t.doc_id
        {
            self.t.fit = before.fit;
            self.t.zoom = before.zoom;
            if let (Some(view), Some(size)) = (before.photo, self.photo_native_size()) {
                self.t.scroll = view.frame(size, self.t.rot, before.fit, before.zoom).scroll;
                self.t.anchor = None;
                self.t.target = None;
            }
        }
        self.clean_shape = None;
        self.paper_window = None;
        self.clean_padding = (0, 0);
        self.clean_work_height = 0;
        self.clean_zone = false;
        self.clean_undocking = false;
        self.clean_anim = None;
        set_border(HWND(self.hwnd as *mut _), true);
    }

    pub(super) fn update_clean_zone(&mut self) {
        if !self.clean || self.clean_anim.is_some() { return }
        let Some(native) = &self.paper_window else { return };
        let docked = native.shell_owns();
        if docked == self.clean_zone { return }
        self.clean_zone = docked;
        self.clean_undocking = !docked;
        self.clean_shape = None;
        self.clean_padding = (0, 0);
    }

    /// Run after layout so the last real client rectangle and document anchor have both landed.
    pub(super) fn clean_after_layout(&mut self, window: &mut Window) {
        if self.clean && self.paper_window.is_none() && !self.paper_unavailable {
            if self.enter_paper(!self.clean_open_pending()) {
                window.request_animation_frame();
            } else if self.t.layout.is_some() && self.loaded_file().is_some() {
                // If placement is unavailable, present the first complete scene in the actual client.
                self.paper_unavailable = true;
                window.request_animation_frame();
            }
            return;
        }
        let Some(native) = self.paper_window.as_ref() else { return };
        if let Some(a) = &mut self.clean_anim {
            if !a.final_posted || native.positioning() { return }
            if !self.clean {
                if !a.restored {
                    if let Some(b) = &self.before_clean { native.post(Command::Restore(b.placement)); }
                    a.restored = true;
                    window.request_animation_frame();
                    return;
                }
                self.finish_leave();
                window.request_animation_frame();
                return;
            }
            self.clean_anim = None;
            window.request_animation_frame();
        }
        if !self.clean || self.clean_zone || self.clean_open_pending() || native.moving() || native.positioning() { return }
        if native.shape_changed() { self.clean_shape = None; }
        let Some((_, l)) = &self.t.layout else {
            native.paper(None);
            self.clean_shape = None;
            return;
        };
        let page = l.page_at(self.t.scroll.1.floor() as i32);
        let key = (self.t.doc_id, self.t.rot, page, self.scale.to_bits());
        if self.clean_shape == Some(key) && !self.clean_undocking { return }
        let Some((_, sheet)) = self.paper_geometry(page) else { return };
        self.clean_shape = Some(key);
        native.paper(Some(sheet));
        let hwnd = HWND(self.hwnd as *mut _);
        if let (Some(c), Some(work)) = (client_rect(hwnd), work_area(hwnd)) {
            self.clean_work_height = height(work);
            let w = if self.clean_undocking { (self.clean_float_width * self.scale).round() as i32 } else { width(c) };
            self.clean_undocking = false;
            self.clean_float_width = w as f32 / self.scale;
            let to = sheet.at(c.left, c.top, w, work);
            if width(to) != width(c) || height(to) != height(c) {
                native.post(Command::Client(to));
            }
        }
    }

    pub(super) fn clean_width(&self, viewport: i32) -> i32 {
        self.clean_anim.as_ref().map_or(viewport, |a| a.lerp(a.first_width, a.last_width).max(1))
    }

    fn loaded_file(&self) -> Option<u64> {
        (self.t.doc.is_some() || self.t.photo.as_ref().is_some_and(|p| p.image.is_some())).then_some(self.t.doc_id)
    }

    pub(super) fn clean_open_pending(&self) -> bool {
        self.clean && self.clean_anim.is_none()
            && (self.t.opening.is_some() || self.loaded_file().is_some_and(|id| self.presented_file != Some(id)))
    }

    /// Prepare the final tile grid while the previous swapchain image is still on screen.
    /// The first complete target scene can then be presented inside its synchronous WM_SIZE.
    pub(super) fn project_opening_paper(&mut self) {
        let Some(native) = &self.paper_window else { return };
        if self.t.opening.is_some() || self.loaded_file().is_none() { return }
        if self.clean_zone || native.moving() {
            self.opening_paper = None;
            return;
        }
        let hwnd = HWND(self.hwnd as *mut _);
        if self.opening_paper.is_none_or(|p| p.doc != self.t.doc_id) {
            let pages = self.t.doc.as_ref().map_or(1, |d| d.pages.len());
            let page = self.t.restore.map(|(i, _)| i).filter(|i| *i < pages)
                .or_else(|| self.t.layout.as_ref().map(|(_, l)| l.page_at(self.t.scroll.1.floor() as i32))).unwrap_or(0);
            if let (Some((_, sheet)), Some(work)) = (self.paper_geometry(page), work_area(hwnd)) {
                self.clean_padding = (0, 0);
                let target = sheet.opening(work, self.photo_native_size().map(|(w, _)| w as i32), super::placement::origin(self.hwnd));
                self.clean_float_width = width(target) as f32 / self.scale;
                native.paper(Some(sheet));
                self.opening_paper = Some(OpeningPaper { doc: self.t.doc_id, target,
                    requested: false, placement_started: None });
                self.clean_work_height = height(work);
            }
        }
        if let Some(p) = &mut self.opening_paper {
            if p.use_actual_bounds(native.positioning(), Instant::now()) && let Some(actual) = client_rect(hwnd) {
                // A constrained or delayed placement must not keep a fully loaded window
                // cloaked. Prepare at the physical size Windows currently gives us.
                p.target = actual;
            }
            let r = p.target;
            self.view = (width(r) as f32 / self.scale, height(r) as f32 / self.scale);
        }
    }

    pub(super) fn present_opening_paper(&mut self, pending: bool, tiles: VisibleTiles, window: &mut Window, cx: &mut Context<Self>) {
        let mut hold = pending;
        if pending && tiles != VisibleTiles::Pending && self.t.opening.is_none() {
            let hwnd = HWND(self.hwnd as *mut _);
            if let (Some(p), Some(native)) = (&mut self.opening_paper, &self.paper_window)
                && client_rect(hwnd).is_some_and(|c| c != p.target) && !native.moving() {
                p.placement_started.get_or_insert_with(Instant::now);
                if !p.requested && !native.positioning() {
                    p.requested = true;
                    native.post(Command::Client(p.target));
                }
                window.request_animation_frame();
            } else if self.paper_window.is_some() || self.paper_unavailable {
                self.presented_file = Some(self.t.doc_id);
                hold = false;
                if tiles == VisibleTiles::Partial {
                    self.show_toast("Part of this page could not be displayed".into(), cx);
                }
            }
        }
        if !hold {
            self.opening_paper = None;
            if self.clean { self.presented_file = self.loaded_file(); }
        }
        if self.presentation_held != hold {
            self.presentation_held = hold;
            window.hold_presentation(hold);
        }
    }

    pub(super) fn exit_zoom(&self) -> Option<f32> {
        let a = self.clean_anim.as_ref()?;
        if self.clean || self.background || a.doc != self.t.doc_id { return None }
        Some(a.lerp(a.first_width, a.last_width).max(1) as f32 / self.paper_geometry(a.page)?.0)
    }

    /// Feed the same integer translation to tile selection, painting and page hit-testing.
    /// The source is the actual client origin at this frame, including any native frame insets.
    pub(super) fn transition_scroll(&self, l: &layout::Layout) -> Option<(f64, f64)> {
        let a = self.clean_anim.as_ref()?;
        if self.background || a.doc != self.t.doc_id { return None }
        let p = l.pages.get(a.page)?;
        let c = client_rect(HWND(self.hwnd as *mut _))?;
        let x = a.lerp(a.paper_from.0, a.paper_to.0);
        let y = a.lerp(a.paper_from.1, a.paper_to.1);
        Some(((p.x + c.left + (self.left * self.scale).round() as i32 - x) as f64,
            (p.y + c.top + (self.top_h() * self.scale).round() as i32 - y) as f64))
    }

    pub(super) fn clean_saved_zoom(&self) -> Option<Zoom> {
        let b = self.before_clean.as_ref()?;
        (b.doc == self.t.doc_id).then_some(match b.fit { Fit::Width => Zoom::Width, Fit::Page => Zoom::Page, Fit::Free => Zoom::Fixed(b.zoom) })
    }

    pub(super) fn zoom_paper(&mut self, new_zoom: Option<f32>, cx: &App) -> bool {
        let Some(native) = &self.paper_window else { return false };
        if !self.clean { return false }
        if self.clean_zone || native.shell_owns() || self.clean_moving() { return true }
        let hwnd = HWND(self.hwnd as *mut _);
        // (while a zoom's cover is up, the window is going where the cover is)
        let base = self.zoom_cover.as_ref().map(|c| c.target).or_else(|| client_rect(hwnd));
        if let (Some(c), Some(work), Some((unit,sheet))) = (base, work_area(hwnd), self.paper_geometry(self.current_page())) {
            let w = new_zoom.map_or_else(|| width(c).min((height(work) as f64 / sheet.ratio).round() as i32),
                |z| (unit * z).round() as i32);
            let w = if self.t.photo.is_some() && new_zoom.is_none() { w.min(unit as i32) } else { w };
            // (grown or shrunk round its middle, so the paper stays where it was on the screen)
            let (min, max) = sheet.limits(work);
            let w = w.clamp(min, max);
            let h = sheet.height(w, work);
            let to = sheet.at(c.left + (width(c) - w) / 2, c.top + (height(c) - h) / 2, w, work);
            if to != c {
                // A zoom step: the cover shows the new size at once, the window follows under it.
                if new_zoom.is_some() {
                    if self.zoom_cover.is_none() {
                        self.zoom_cover = ZoomCover::start(hwnd, c, self.t.doc_id, self.t.rot);
                    }
                    if self.zoom_cover.as_mut().is_some_and(|cover| !cover.show(to, cx.background_executor())) {
                        self.zoom_cover = None;
                    }
                } else {
                    self.zoom_cover = None;
                }
                crate::trace::zoom(|| format!("window to {}x{}", width(to), height(to)));
                native.post(Command::Client(to));
            }
        }
        true
    }

    /// Takes a zoom's cover away once the window under it has been drawn at its new size.
    pub(super) fn step_zoom_cover(&mut self, window: &mut Window) {
        if self.zoom_cover.is_none() { return; }
        if !self.clean || self.clean_moving() || self.clean_controls_blocked() || self.clean_zone
            || self.zoom_cover.as_mut().is_some_and(|c| c.done(self.t.doc_id, self.t.rot)) {
            crate::trace::zoom(|| "cover gone".into());
            self.zoom_cover = None;
        } else {
            window.request_animation_frame();
        }
    }

    pub(super) fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        let hwnd = HWND(self.hwnd as *mut _);
        let pinned = !self.pinned;
        let order = if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST };
        if self.hwnd == 0 || unsafe { SetWindowPos(hwnd, Some(order), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) }.is_err() {
            self.show_toast("Windows couldn't change the pin state".into(), cx);
            return;
        }
        if !pinned { self.close_opacity(cx); }
        self.pinned = pinned;
        self.sync_pin_fade(cx);
        if pinned { self.show_opacity(cx); }
        let text = if self.pinned { "Pinned on top" } else { "Unpinned" };
        self.show_toast(text.into(), cx);
    }

    pub(super) fn sync_pin_fade(&mut self, cx: &mut Context<Self>) {
        if self.pinned && self.settings.ghost {
            self.watch_pointer(cx);
        } else {
            self.release_alpha();
        }
    }

    /// Keep the layer through a fade cycle. The original window style returns on unpin.
    pub(super) fn set_alpha(&mut self, a: u8) {
        if a == self.alpha || self.hwnd == 0 {
            return;
        }
        let hwnd = HWND(self.hwnd as *mut _);
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if ex & WS_EX_LAYERED.0 as isize == 0 {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
                if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_LAYERED.0 as isize == 0 {
                    return;
                }
                self.owns_layer = true;
            }
            if SetLayeredWindowAttributes(hwnd, windows::Win32::Foundation::COLORREF(0), a, LWA_ALPHA).is_ok() {
                self.alpha = a;
            }
        }
    }

    fn release_alpha(&mut self) {
        self.set_alpha(255);
        if self.owns_layer && self.hwnd != 0 {
            let hwnd = HWND(self.hwnd as *mut _);
            unsafe {
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED.0 as isize));
                if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_LAYERED.0 as isize == 0 {
                    self.owns_layer = false;
                    self.alpha = 255;
                }
            }
        }
    }

    /// Whether anything shown depends on where the pointer is: a pinned window that fades, or
    /// clean view's controls until the pointer leaves the window.
    fn follows_pointer(&self) -> bool {
        self.opacity.is_some() || (self.pinned && self.settings.ghost) || (self.clean && (self.grip || self.clean_dock || self.bar_near.is_some()))
    }

    /// Windows doesn't send a reader mouse move when the pointer crosses into another HWND.
    /// Sample slowly at rest and at frame rate only for the duration of a fade.
    pub(super) fn watch_pointer(&mut self, cx: &mut Context<Self>) {
        if self.watching || !self.follows_pointer() {
            return;
        }
        self.watching = true;
        let pointer_override = std::env::var("SKYLEAF_POINTER").ok();
        cx.spawn(async move |this, cx| {
            let mut delay = 16;
            let mut last = Instant::now();
            loop {
                cx.background_executor().timer(Duration::from_millis(delay)).await;
                let now = Instant::now();
                let dt = now.duration_since(last).as_secs_f32().min(0.032);
                last = now;
                match this.update(cx, |r, cx| r.pointer_tick(pointer_override.as_deref(), dt, cx)) {
                    Ok(Some(next)) => delay = next,
                    _ => break,
                }
            }
        })
        .detach();
    }

    fn pointer_tick(&mut self, forced: Option<&str>, dt: f32, cx: &mut Context<Self>) -> Option<u64> {
        use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, IsIconic, WindowFromPoint};
        if !self.follows_pointer() {
            self.watching = false;
            self.release_alpha();
            return None;
        }
        let main = HWND(self.hwnd as *mut _);
        if self.hwnd == 0 || unsafe { IsIconic(main) }.as_bool() {
            return Some(200);
        }
        let (over_main, over_flyout) = if let Some(value) = forced {
            let file_value = value.strip_prefix("file:").and_then(|path| std::fs::read_to_string(path).ok());
            (file_value.as_deref().unwrap_or(value).trim() == "inside", false)
        } else {
            let mut point = POINT::default();
            let window = unsafe { GetCursorPos(&mut point).ok().map(|()| GetAncestor(WindowFromPoint(point), GA_ROOT)) };
            (window == Some(main), window.is_some() && window == self.flyout_hwnd())
        };
        if self.opacity.is_some() && self.opacity_tick(over_main, cx) {
            return Some(64);
        }
        let moving = self.clean_moving() || (self.pinned && native_drag(main));
        if self.clean && !moving && !over_main && self.drag.is_none() {
            self.clear_clean_hover(cx);
        }
        let locked = moving || self.drag.is_some() || self.clean_controls_blocked() || self.menu.is_some() || self.more;
        let target = if self.pinned && self.settings.ghost && !locked && !over_main && !over_flyout { ((u16::from(self.settings.pin_opacity) * 255 + 50) / 100) as u8 } else { 255 };
        if self.alpha != target {
            let speed = if target == 255 { 1650.0 } else { 950.0 };
            let step = (speed * dt).round().max(1.0) as u8;
            let next = if locked { 255 } else if target > self.alpha { self.alpha.saturating_add(step).min(target) } else { self.alpha.saturating_sub(step).max(target) };
            self.set_alpha(next);
        }
        Some(if self.alpha == target { 64 } else { 16 })
    }

    pub(super) fn clean_controls_blocked(&self) -> bool {
        self.modal_open() || self.t.password.is_some() || self.asking
    }

    pub(super) fn reset_clean_controls(&mut self) {
        self.grip = false;
        self.clean_dock = false;
        self.bar_near = None;
        self.bar_until = None;
        self.bar_timer = None;
    }

    pub(super) fn clear_clean_hover(&mut self, cx: &mut Context<Self>) {
        if self.grip || self.clean_dock || self.bar_near.is_some() {
            self.grip = false;
            self.clean_dock = false;
            self.bar_near = None;
            cx.notify();
        }
    }

    pub(super) fn clean_home(&self) -> bool {
        self.clean && self.t.doc.is_none() && self.t.photo.is_none() && self.t.opening.is_none()
    }

    pub(super) fn corner_controls(&self) -> bool {
        self.clean && !self.settings.clean_toolbar && !self.clean_home()
    }

    pub(super) fn grip_button(&self) -> f32 {
        (theme::tokens::size::ICON_BUTTON * self.ui_scale()).round()
            .clamp(24.0, ((self.win.0 - 96.0) / 6.0).floor().max(32.0))
    }

    /// A narrow sheet keeps a full draggable name row above the six controls.
    pub(super) fn grip_button_rows(&self) -> usize {
        if self.win.0 >= 288.0 {
            return 0;
        }
        // 12 px window inset, 8 px of border and padding, 24 px buttons (the family's least to
        // press), 2 px gaps.
        let columns = ((self.win.0 - 18.0) / 26.0).floor().clamp(1.0, 6.0) as usize;
        6usize.div_ceil(columns)
    }

    pub(super) fn grip_bottom(&self) -> f32 {
        match self.grip_button_rows() {
            0 => self.grip_button() + 16.0,
            rows => 39.0 + 26.0 * rows as f32,
        }
    }

    /// The grip follows the top of the client; each pane has its own right edge.
    /// (In normal view only the scroll bar's edge is followed: the bar shows near it.)
    pub(super) fn clean_pointer(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        if self.clean_controls_blocked() {
            return;
        }
        let inside = x >= 0.0 && x < self.win.0 && y >= self.top_h() && y < self.win.1 + self.top_h();
        if self.opacity.as_ref().is_some_and(|p| p.preview.is_some()) { return; }
        let grip = self.clean && inside && if self.corner_controls() {
            let count = if self.corner_opacity() { 4. } else { 3. };
            x >= self.win.0 - (count * self.grip_button() + 28.0) && y < GRIP_ZONE.max(self.grip_button() + 22.0)
        } else {
            y < GRIP_ZONE.max(self.grip_bottom() + 6.0)
        };
        let edge = self.panes.iter().position(|&(left, width)| {
            inside && x >= left && x >= left + width - 28.0 && x < left + width
        });
        if edge.is_none() {
            self.bar_hover = None;
        }
        // A narrow entry zone avoids covering the last lines while reading.
        // Once visible, keep the dock reachable across its full height and gap.
        let dock = self.clean && inside && self.win.1 >= 144. && self.view.0 >= 258.
            && (x - self.left - self.view.0 / 2.).abs() <= 128.
            && self.win.1 - y <= if self.clean_dock { 72. } else { 22. };
        if dock != self.clean_dock || grip != self.grip || edge != self.bar_near {
            self.clean_dock = dock;
            self.grip = grip;
            self.bar_near = edge;
            cx.notify();
        }
    }

    /// Keep one timer until the last scroll ends. Leaving clean view drops it immediately.
    pub(super) fn show_clean_scroll(&mut self, now: Instant, cx: &mut Context<Self>) {
        self.bar_until = Some((self.t.doc_id, now + BAR_SHOWS));
        self.bar_gen = self.bar_gen.wrapping_add(1);
        if self.bar_timer.is_some() {
            return;
        }
        self.bar_timer = Some(cx.spawn(async move |this, cx| {
            let mut wait = BAR_SHOWS - BAR_FADE;
            loop {
                cx.background_executor().timer(wait).await;
                let remaining = this.update(cx, |r, cx| {
                    if let Some((_, until)) = r.bar_until {
                        let remaining = until.saturating_duration_since(Instant::now());
                        if remaining > BAR_FADE {
                            return Some(remaining - BAR_FADE);
                        }
                        if !remaining.is_zero() {
                            // (the fade starts: drawn once, it runs by itself)
                            cx.notify();
                            return Some(remaining);
                        }
                    }
                    r.bar_until = None;
                    r.bar_timer = None;
                    cx.notify();
                    None
                });
                let Ok(Some(remaining)) = remaining else { break };
                wait = remaining;
            }
        }));
    }

    pub(super) fn bar_shown(&self, side: usize, live: bool) -> bool {
        self.bar_near == Some(side)
            || self.bar_until.is_some_and(|(doc, _)| doc == self.t.doc_id || self.split.is_some_and(|s| s.sync))
            || (live && matches!(self.drag, Some(Drag::Thumb { .. })))
    }

    /// Alt + drag anywhere moves the window: Windows' own move, as from a title bar.
    pub(super) fn start_window_move(&mut self) {
        use windows::Win32::UI::WindowsAndMessaging::{HTCAPTION, SC_MOVE};
        if self.hwnd == 0 || self.clean_controls_blocked() {
            return;
        }
        self.set_alpha(255);
        unsafe {
            let _ = ReleaseCapture();
            // Sending another caption mouse-down here would dispatch back into the focused pane.
            let command = (SC_MOVE | HTCAPTION) as usize;
            let _ = PostMessageW(Some(HWND(self.hwnd as *mut _)), WM_SYSCOMMAND, WPARAM(command), LPARAM(0));
        }
    }

    /// The grip at the top of a window in clean view.
    pub(super) fn clean_grip(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self
            .t
            .doc
            .as_ref()
            .map(|d| file_name(&d.path))
            .or_else(|| Some(file_name(&self.t.photo.as_ref()?.path)))
            .unwrap_or_else(|| "Skyleaf".into());
        let corner = self.corner_controls();
        let compact = !corner && self.grip_button_rows() != 0;
        let b = if compact { 24.0 } else { self.grip_button() };
        let glyph = (16.0 * self.ui_scale()).round().clamp(10.0, b - 6.0);
        let maximized = unsafe { IsZoomed(HWND(self.hwnd as *mut _)) }.as_bool();
        // (the same hover tile as the grip's other buttons: it is drawn by Skyleaf, not Windows)
        let tile = t.hover_tile(false, true);
        // Returning HTMAXBUTTON lets Windows offer its own Snap Layouts over this grip.
        let max_button = div().id("grip-max").flex_none().flex().items_center().justify_center()
            .size(px(b))
            .rounded(px(crate::theme::tokens::radius::CONTROL)).text_color(t.text2)
            .hover(move |s| tile.on(s).text_color(tile.ink))
            .window_control_area(WindowControlArea::Max)
            .group(theme::TILE_GROUP)
            .child(icon(if maximized { "restore" } else { "maximize" }, glyph, t.text2));
        let button = |id: &'static str, icon_name: &'static str, tip_text: &str, on: bool, cx: &mut Context<Self>, f: fn(&mut Reader, &mut Window, &mut Context<Reader>)| {
            let (w, h) = (b, b);
            if corner {
                let accent = t.accent_fg;
                self.ghost_tile(id, t, w, h, true, false, id == "grip-close", tip_text.into(),
                    |c| icon(icon_name, glyph + 1., if on { accent } else { c }).into_any_element(), cx, f)
            } else if id == "grip-close" {
                // (closing: the red tile, D21)
                self.ghost_close(id, t, w, h, tip_text.into(), cx, f)
            } else {
                self.ghost(id, t, w, h, true, on, tip_text.into(), |c| icon(icon_name, glyph, c).into_any_element(), cx, f)
            }
        };
        let controls = div().flex().flex_none().items_center().justify_center().gap(px(2.0))
            .when(compact, |d| d.w_full().flex_wrap())
            .when(!corner, |d| d
                .child(button("grip-pin", "pin", if self.pinned { "Unpin (Ctrl+Shift+T)" } else { "Pin on top (Ctrl+Shift+T)" }, self.pinned, cx, |r, _, cx| r.toggle_pin(cx)))
                .child(button("grip-fade", "fade", if self.pinned { "Pinned opacity" } else if self.settings.ghost { "Fade when pinned: on" } else { "Fade when pinned: off" }, self.settings.ghost, cx, |r, _, cx| if r.pinned { r.show_opacity(cx); } else { r.toggle_setting(super::settings_ui::Key::Ghost, cx) })))
            .when(self.corner_opacity(), |d| d.child(button("grip-opacity", "fade", "Pinned opacity", self.opacity.is_some(), cx, |r, _, cx| r.show_opacity(cx))))
            .child(button("grip-more", "more", "More (F10)", self.more, cx, |r, w, cx| {
                let just_closed = r.more_closed.is_some_and(|c| c.elapsed() < Duration::from_millis(200));
                r.more = !r.more && !just_closed;
                r.menu = None;
                if r.more {
                    r.focus_menu(false, w, cx);
                }
                cx.notify();
            }))
            .child(button("grip-exit", "clean", "Leave clean view (Ctrl+Shift+F, Esc)", false, cx, |r, _, cx| r.toggle_clean(cx)))
            .when(!corner, |d| d.child(max_button))
            .child(button("grip-close", "close", "Close", false, cx, |r, w, cx| {
                if r.request_close_window(cx) {
                    w.remove_window();
                }
            }));
        div()
            .absolute()
            .top(px(8.0))
            .right(px(if corner { 8.0 } else { 0.0 }))
            .flex()
            .when(!corner, |d| d.left_0().justify_center())
            .child(
                div()
                    .id("clean-grip")
                    .occlude()
                    .max_w(px((self.win.0 - 16.0).max(1.0)))
                    .h(px(b + 8.0))
                    .px(px(4.0))
                    .flex()
                    .when(compact, |d| {
                        let width = (self.win.0 - 12.0).clamp(1.0, 200.0);
                        d.w(px(width)).max_w(px(width)).h(px(self.grip_bottom() - 8.0)).flex_col().p(px(3.0))
                    })
                    .items_center()
                    .gap(px(2.0))
                    .when(corner, |d| capsule(d, t, b + 8.0))
                    .when(!corner, |d| d.rounded(px(crate::theme::tokens::radius::WINDOW))
                    // (solid: a name over a moving page stays readable, DESIGN-NOTES)
                    .bg(t.pill)
                    .border_1()
                    .border_color(t.stroke2)
                    .shadow(vec![
                        BoxShadow { color: t.shadow2, offset: point(px(0.), px(6.)), blur_radius: px(18.), spread_radius: px(0.) },
                        BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) },
                    ]))
                    // the name: holding it moves the window (double-click maximizes)
                    .when(!corner, |d| d.child(
                        div()
                            .h_full()
                            .min_w_0()
                            .max_w(px(300.0))
                            .flex()
                            .items_center()
                            .when(compact, |d| d.w_full().h(px(23.0)).flex_none().justify_center())
                            .gap(px(6.0))
                            .pl(px(8.0))
                            .pr(px(10.0))
                            .window_control_area(WindowControlArea::Drag)
                            .child(super::logo(14.0))
                            .child(div().min_w_0().truncate().text_size(px(12.0)).text_color(t.text2).child(name)),
                    ))
                    .when(!compact && !corner, |d| d.child(div().w(px(1.0)).h(px(16.0)).bg(t.stroke2)))
                    .child(controls),
            )
            .with_animation(
                "clean-grip-appear",
                gpui::Animation::new(Duration::from_millis(110)).with_easing(gpui::ease_out_quint()),
                |d, progress| d.top(px(4.0 + progress * 4.0)).opacity(progress),
            )
    }
}

#[cfg(test)]
mod opening_tests {
    use super::*;

    #[test]
    fn rejected_and_delayed_placements_reveal_at_actual_bounds() {
        let start = Instant::now();
        let mut paper = OpeningPaper { doc: 1, target: RECT::default(), requested: false, placement_started: None };
        assert!(!paper.use_actual_bounds(true, start + Duration::from_secs(3)));
        paper.placement_started = Some(start);
        assert!(!paper.use_actual_bounds(true, start + Duration::from_millis(100)));
        assert!(paper.use_actual_bounds(true, start + Duration::from_millis(500)));
        paper.requested = true;
        assert!(paper.use_actual_bounds(false, start + Duration::from_millis(5)));
    }
}
