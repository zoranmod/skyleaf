//! Optional content-shaped geometry. The viewer always uses the same controls,
//! focus model and glass regardless of its current bounds.

use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, IsZoomed, PostMessageW, SW_MAXIMIZE, WINDOWPLACEMENT, WM_SYSCOMMAND,
};

use super::*;

const BAR_SHOWS: Duration = Duration::from_millis(1200);
pub(super) const BAR_FADE: Duration = Duration::from_millis(240);
pub(super) fn work_area(hwnd: HWND) -> Option<RECT> {
    unsafe {
        super::placement::monitor_work(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST))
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
/// consecutive file changes even when a different tab is opened or the paper is resized.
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

/// Windows' thin line round the window: none during a content fit (only the paper shows).
impl Reader {
    /// Post a late first-page size on the owning UI thread. The temporary
    /// subclass checks Shell ownership again when applying it and is dropped
    /// as soon as Windows has processed the placement.
    pub(super) fn size_first_sheet(&mut self, work: RECT, w: f32, h: f32) {
        let hwnd = HWND(self.hwnd as *mut _);
        let Some(native) = PaperWindow::attach(hwnd) else { return };
        if native.shell_owns() { return; }
        let w = ((w * self.scale).round() as i32).clamp(1, width(work));
        let h = ((h * self.scale).round() as i32).clamp(1, height(work));
        let (x, y) = super::placement::origin(self.hwnd)
            .unwrap_or((work.left + (width(work) - w) / 2, work.top + (height(work) - h) / 2));
        let left = x.clamp(work.left, work.right - w);
        let top = y.clamp(work.top, work.bottom - h);
        let target = RECT { left, top, right: left + w, bottom: top + h };
        if client_rect(hwnd) != Some(target) {
            native.post(Command::Client(target));
            self.first_placement = Some(native);
        }
    }

    /// Later manual zoom and resize can use the full monitor.
    fn first_paper(&self, sheet: Paper, work: RECT) -> RECT {
        let available = super::instances::first_sheet_height(height(work) as f32 / self.scale);
        let dx = (width(work) as f32 * 0.04).ceil() as i32;
        let dy = ((height(work) - (available * self.scale).round() as i32) / 2).max(0);
        let room = RECT { left: work.left + dx, right: work.right - dx, top: work.top + dy, bottom: work.bottom - dy };
        let r = sheet.opening(room, self.photo_native_size().map(|(w, _)| w as i32), None);
        let (x, y) = super::placement::origin(self.hwnd).unwrap_or((r.left, r.top));
        sheet.at(x, y, width(r), work)
    }

    /// Only Start and the non-document fallback have an in-client caption.
    pub(super) fn top_h(&self) -> f32 {
        if self.print_only { 0. } else { self.normal_title_h() }
    }

    pub(super) fn margin_top(&self) -> f32 { layout::TOP }

    pub(super) fn margin_bottom(&self) -> f32 { layout::BOTTOM }

    /// Whether the photo at `zoom` fits a window on this screen (None: not in a paper window).
    pub(super) fn photo_fits_window(&self, zoom: f32) -> Option<bool> {
        self.paper_window.as_ref()?;
        self.photo_native_size()?;
        let work = work_area(HWND(self.hwnd as *mut _))?;
        let (unit, sheet) = self.paper_geometry(0)?;
        let (min, max) = sheet.limits(work);
        let w = (unit * zoom).round() as i32;
        Some((min..=max).contains(&w) && (w as f64 * sheet.ratio).round() <= height(work) as f64)
    }

    fn paper_geometry(&self, page: usize) -> Option<(f32, Paper)> {
        let min_width = (sidebar::MIN_WIDTH * self.scale).round() as i32;
        let min_height = (sidebar::MIN_HEIGHT * self.scale).round() as i32;
        if let Some((w, h)) = self.photo_native_size() {
            return Some((w, Paper { ratio: f64::from(h) / f64::from(w), min_width, min_height, max_width: (w * 16.0).round() as i32, fit_height: true }));
        }
        let &(w, h) = self.t.doc.as_ref()?.pages.get(page)?;
        let (w, h) = if self.t.rot.is_multiple_of(2) { (w, h) } else { (h, w) };
        let unit = w * layout::PT_TO_PX * self.scale;
        Some((unit, Paper {
            ratio: h as f64 / w as f64,
            min_width: min_width.max((unit * layout::MIN_ZOOM).round() as i32),
            min_height,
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
            self.first_placement = None;
            self.paper_window = PaperWindow::attach(hwnd);
        }
        let Some(native) = self.paper_window.as_ref() else { return false };
        native.cancel();
        let to = if animate || docked {
            sheet.at(paper.0, paper.1, pb.w, work)
        } else {
            self.first_paper(sheet, work)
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
        true
    }

    fn leave_paper(&mut self) {
        let hwnd = HWND(self.hwnd as *mut _);
        // Opening a regular tab from a floating photo must not resurrect the
        // old centred restore rectangle. Repeating Fit restores the original view.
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
            let column = if self.sidebar_docked() { (sidebar::COLUMN * before.scale).round() as i32 } else { 0 };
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
        self.bar_near = None;
        self.bar_hover = None;
        self.bar_until = None;
        self.bar_timer = None;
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
        self.chrome.keep_paper = false;
        self.paper_window = None;
        self.clean_padding = (0, 0);
        self.clean_work_height = 0;
        self.clean_zone = false;
        self.clean_undocking = false;
        self.clean_anim = None;
    }

    pub(super) fn update_clean_zone(&mut self) {
        if !self.clean || self.clean_anim.is_some() { return }
        let Some(native) = &self.paper_window else { return };
        let docked = native.shell_owns();
        if docked == self.clean_zone { return }
        self.chrome.keep_paper = false;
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
        // This tab supplies the aspect for the next user resize, not a command
        // to resize the window just because the user switched documents.
        if std::mem::take(&mut self.chrome.keep_paper) && !self.clean_undocking { return }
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
        if self.clean_zone || self.chrome.keep_paper || native.moving() {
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
                let target = self.first_paper(sheet, work);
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
        let placing = self.first_placement.as_ref().is_some_and(PaperWindow::positioning);
        if placing {
            window.request_animation_frame();
        } else {
            self.first_placement = None;
        }
        // The first presentation of a new document window waits for a usable
        // scene at its final size. Error and password screens must always show.
        let loading = self.t.error.is_none() && self.t.password.is_none()
            && (self.t.opening.is_some() || (tiles == VisibleTiles::Pending
                && (self.t.doc.is_some() || self.t.photo.as_ref().is_some_and(|p| p.error.is_none()))));
        let mut hold = pending || (!self.clean && self.presentation_held && (placing || loading));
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
        if self.clean_zone || native.shell_owns() { return false }
        if self.clean_moving() { return true }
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
                if new_zoom.is_some() && self.alpha == 255 {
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
        if !self.clean || self.alpha != 255 || self.clean_moving() || self.clean_controls_blocked() || self.clean_zone
            || self.zoom_cover.as_mut().is_some_and(|c| c.done(self.t.doc_id, self.t.rot)) {
            crate::trace::zoom(|| "cover gone".into());
            self.zoom_cover = None;
        } else {
            window.request_animation_frame();
        }
    }

    pub(super) fn clean_controls_blocked(&self) -> bool {
        self.modal_open() || self.t.password.is_some() || self.asking
    }

    /// Feed the scroll indicator directly from pointer events. Leaving the
    /// client sends MouseExit, so no timer has to poll a resting window.
    pub(super) fn scroll_edge(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        let inside = !self.clean_controls_blocked() && y >= self.top_h() && y < self.win.1 + self.top_h();
        let edge = self.panes.iter().position(|&(left, width)| {
            inside && x >= left && x >= left + width - 28. && x < left + width
        });
        if edge.is_none() { self.bar_hover = None; }
        if self.bar_near != edge {
            self.bar_near = edge;
            cx.notify();
        }
    }

    /// Only one timer survives a sequence of scroll events.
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
        unsafe {
            let _ = ReleaseCapture();
            // Sending another caption mouse-down here would dispatch back into the focused pane.
            let command = (SC_MOVE | HTCAPTION) as usize;
            let _ = PostMessageW(Some(HWND(self.hwnd as *mut _)), WM_SYSCOMMAND, WPARAM(command), LPARAM(0));
        }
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
