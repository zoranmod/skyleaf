//! The sidebar (as macOS Preview's): a column of pages (or the contents, or the folder's photos)
//! on the left of the window that pushes the document aside, never covering it. A button in the
//! title bar and F9 open and close it, with a short slide; it stays as it was left. Clean view
//! keeps its own floating pages beside the paper instead.

use super::*;

/// The column: the pages' strip and room round it (logical px).
pub(super) const COLUMN: f32 = thumbnail_strip::WIDTH + 24.0;
/// How long the column takes to open or close.
const SLIDE: f32 = 0.22;

impl Reader {
    /// Whether this window has something for a sidebar: several pages, contents, or several photos.
    pub(super) fn sidebar_wanted(&self) -> bool {
        if self.clean || self.print_only || !self.settings.thumbnails {
            return false;
        }
        if let Some(p) = &self.t.photo {
            return p.folder.len() > 1;
        }
        let Some(doc) = &self.t.doc else { return false };
        doc.pages.len() > 1 || self.t.side.outline.as_ref().is_some_and(|o| !o.is_empty())
    }

    /// The sidebar is open (and has something to show).
    pub(super) fn sidebar_docked(&self) -> bool {
        self.settings.sidebar && self.sidebar_wanted()
    }

    pub(super) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        if !self.sidebar_wanted() {
            return;
        }
        self.settings.sidebar = !self.settings.sidebar;
        self.settings.zoom = self.zoom_setting();
        self.settings.save();
        cx.notify();
    }

    /// The column's width this frame (0 when closed), eased.
    pub(super) fn sidebar_width(&self) -> f32 {
        let t = self.sidebar_t.clamp(0.0, 1.0);
        let e = t * t * (3.0 - 2.0 * t); // ease in and out
        (COLUMN * e).round()
    }

    /// Moves the column toward open or closed; while open, the pages' list is held shown.
    pub(super) fn step_sidebar(&mut self, window: &mut Window) {
        let docked = self.sidebar_docked();
        if docked {
            // (the list for the column: asked for once, shown without the hover panel's timer)
            if !self.t.side.outline_asked && self.t.doc.is_some() {
                self.t.side.outline_asked = true;
                self.worker.outline(self.t.doc_id);
            }
            self.side_timer = None;
            self.t.side.target = 1.0;
            self.t.side.t = 1.0;
        } else if self.sidebar_t > 0.0 && !self.clean {
            self.t.side.target = 0.0;
            self.t.side.t = 0.0;
        }
        let target = if docked { 1.0 } else { 0.0 };
        if self.sidebar_t == target {
            self.sidebar_step = None;
            return;
        }
        let now = Instant::now();
        let dt = self.sidebar_step.map(|l| (now - l).as_secs_f32()).unwrap_or(1.0 / 60.0).clamp(0.001, 0.05);
        self.sidebar_step = Some(now);
        self.sidebar_t = if target > self.sidebar_t { (self.sidebar_t + dt / SLIDE).min(1.0) } else { (self.sidebar_t - dt / SLIDE).max(0.0) };
        // (the document keeps its place while the column pushes it)
        self.wanted.clear();
        window.request_animation_frame();
    }

    /// Once, for the first document of a window the user has not sized: the window keeps its
    /// height and takes the width that shows the whole first page (as Preview's), staying centred.
    pub(super) fn fit_window_to_doc(&mut self) {
        if !self.size_to_doc || self.background || self.hwnd == 0 {
            return;
        }
        self.size_to_doc = false;
        let first = match (&self.t.doc, &self.t.photo) {
            (_, Some(p)) if p.image.is_some() => Some((p.size.0 as f32, p.size.1 as f32)),
            (Some(d), None) => d.pages.first().copied(),
            _ => None,
        };
        let Some((pw, ph)) = first else { return };
        let (pw, ph) = if self.t.rot % 2 == 1 { (ph, pw) } else { (pw, ph) };
        if pw <= 0.0 || ph <= 0.0 {
            return;
        }
        let (_, h) = self.opened_size;
        let room = (h - TITLE_H - layout::TOP - layout::BOTTOM).max(100.0);
        let page_w = room * pw / ph;
        let column = if self.sidebar_docked() { COLUMN } else { 0.0 };
        let w = (page_w + 2.0 * layout::SIDE + 16.0 + column).round().clamp(420.0, h * 1.8);
        if (w - self.opened_size.0).abs() < 8.0 {
            return;
        }
        self.opened_size.0 = w;
        let scale = if self.scale > 0.0 { self.scale } else { 1.0 };
        let (hwnd, pw) = (self.hwnd, (w * scale).round() as i32);
        // (from a thread of its own: sized from inside GPUI's handling, the new size is lost)
        std::thread::spawn(move || unsafe {
            use windows::Win32::Foundation::{HWND, RECT};
            use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
            use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos};
            let hwnd = HWND(hwnd as *mut _);
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r).is_err() {
                return;
            }
            let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let work = if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() { Some(m.rcWork) } else { None };
            let mut width = pw;
            let centre = (r.left + r.right) / 2;
            let mut left = centre - width / 2;
            if let Some(wk) = work {
                width = width.min(((wk.right - wk.left) as f32 * 0.92) as i32);
                left = (centre - width / 2).clamp(wk.left, (wk.right - width).max(wk.left));
            }
            let _ = SetWindowPos(hwnd, None, left, r.top, width, r.bottom - r.top, SWP_NOACTIVATE | SWP_NOZORDER);
        });
    }

    /// The column itself, `width` wide this frame (it slides in from the left edge).
    pub(super) fn sidebar_column(&mut self, t: &Theme, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let height = self.view.1;
        let strip = self.clean_thumbnail_strip(t, self.scale, (thumbnail_strip::WIDTH, height), true, cx);
        div()
            .id("sidebar")
            .relative()
            .w(px(width))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .bg(with_alpha(t.pill, if t.dark() { 0.55 } else { 0.65 }))
            .border_r_1()
            .border_color(t.stroke2)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(width - COLUMN + 12.0))
                    .w(px(thumbnail_strip::WIDTH))
                    .child(strip),
            )
            .into_any_element()
    }
}
