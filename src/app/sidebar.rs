//! The sidebar (as macOS Preview's): a column of pages (or the contents, or the folder's photos)
//! on the left of the window that pushes the document aside, never covering it. A button in the
//! title bar and F9 open and close it, with a short slide; it starts closed for each new window. Clean view
//! keeps its own floating pages beside the paper instead.

use super::*;

/// The column: the pages' strip and room round it (logical px).
pub(super) const COLUMN: f32 = thumbnail_strip::WIDTH + 24.0;
/// How long the column takes to open or close.
const SLIDE: f32 = 0.22;

/// Initial dimensions may arrive during graphics setup or later, on a slow
/// file. Both paths use the same rules and the same saved quarter turns.
pub(super) enum Content {
    Page((f32, f32)),
    Image((u32, u32)),
}

pub(super) struct OpeningSize {
    pub width: f32,
    pub short_height: Option<f32>,
}

impl Content {
    pub fn opening_size(self, height: f32, scale: f32, turns: u8, title: f32, column: f32) -> Option<OpeningSize> {
        let (mut w, mut h) = match self {
            Self::Page(pt) => pt,
            Self::Image((w, h)) => (w as f32, h as f32),
        };
        if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 || scale <= 0.0 {
            return None;
        }
        if turns % 2 == 1 { std::mem::swap(&mut w, &mut h); }
        let (content, short_height) = match self {
            Self::Image(_) => {
                let fit = (height - title) * w / h;
                let short = (w / scale < fit).then_some((h / scale + title).max(320.0));
                (fit.min(w / scale), short)
            }
            Self::Page(_) => {
                let room = (height - title - layout::TOP - layout::BOTTOM).max(100.0);
                (room * w / h + 2.0 * layout::SIDE + 16.0, None)
            }
        };
        let width = (content + column).round().clamp(420.0, (height * 1.8).max(420.0));
        Some(OpeningSize { width, short_height })
    }
}

impl Reader {
    /// Whether this window has something for a sidebar: several pages, contents, or several photos.
    pub(super) fn sidebar_wanted(&self) -> bool {
        !self.clean && self.sidebar_fed()
    }

    /// The same, whatever the view (clean view has no sidebar, but leaves room for it on the way out).
    pub(super) fn sidebar_fed(&self) -> bool {
        if self.print_only || !self.sidebar_pref().enabled {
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
        self.sidebar_open() && self.sidebar_wanted()
    }

    pub(super) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        if self.clean {
            if !self.sidebar_fed() || self.clean_controls_blocked() { return; }
            if self.t.side.target > 0.0 {
                self.hide_side();
            } else {
                self.side_timer = None;
                self.t.side.held = true;
                self.poke_side(cx);
            }
            cx.notify();
            return;
        }
        if !self.sidebar_wanted() {
            return;
        }
        self.sidebar_open[usize::from(self.t.photo.is_some())] = !self.sidebar_open();
        self.hide_side();
        // (a menu opened on the page would be left where the page no longer is)
        self.menu = None;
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
        // (clean view: the window is the paper, and the column is gone with the title bar, at once)
        if self.clean {
            self.sidebar_t = 0.0;
            self.sidebar_step = None;
            return;
        }
        // The contents, asked for once: the column's other list, and for a document of one page
        // what decides whether there is a sidebar at all.
        if self.sidebar_open() && self.sidebar_pref().enabled && !self.print_only && !self.t.side.outline_asked && self.t.doc.is_some() {
            self.t.side.outline_asked = true;
            self.worker.outline(self.t.doc_id);
        }
        let docked = self.sidebar_docked();
        if docked {
            // (the list for the column: shown without the hover panel's timer)
            self.side_timer = None;
            self.t.side.target = 1.0;
            self.t.side.t = 1.0;
        } else if self.sidebar_t > 0.0 {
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
        window.request_animation_frame();
    }

    /// Once, for the first document of a window not yet sized by hand: the window keeps its
    /// height (the screen's) and takes the width that shows the whole first page (as
    /// Preview's), staying centred; a photo smaller than that gets its own height too. A new window starts
    /// with the sidebar closed, so sizing need not wait for a directory scan. Called with
    /// every frame until it has been done: nothing happens while there is nothing to fit yet.
    pub(super) fn fit_window_to_doc(&mut self) {
        if !self.size_to_doc || self.background || self.hwnd == 0 {
            return;
        }
        let scale = if self.scale > 0.0 { self.scale } else { 1.0 };
        let (w0, h0) = self.opened_size;
        // (a start window, or one that asked for a password, grows to the screen's height)
        let h = match super::clean::work_area(windows::Win32::Foundation::HWND(self.hwnd as *mut _)) {
            Some(work) if self.compact => (work.bottom - work.top) as f32 / scale,
            _ => h0,
        };
        // (clean view shapes the window itself; a window sized by hand meanwhile stays as it is)
        let client = (self.win.0, self.win.1 + self.top_h());
        if self.clean || (client.0 - w0).abs() > 4.0 || (client.1 - h0).abs() > 4.0 {
            self.size_to_doc = false;
            return;
        }
        let content = match (&self.t.doc, &self.t.photo) {
            (_, Some(p)) if p.image.is_some() => Content::Image(p.size),
            (Some(d), None) if !d.pages.is_empty() => Content::Page(d.pages[0]),
            _ => return,
        };
        let column = if self.sidebar_docked() { COLUMN } else { 0.0 };
        let Some(OpeningSize { width: w, short_height: client_h }) =
            content.opening_size(h, scale, self.t.rot, self.normal_title_h(), column) else { return };
        self.size_to_doc = false;
        if !std::mem::take(&mut self.compact) && (w - w0).abs() < 8.0 && client_h.is_none_or(|ch| (ch - h).abs() < 8.0) {
            return;
        }
        // The size the window really gets comes back (see `fit_reported`): it is the size it
        // "opened at", so only one the user gives it later counts as theirs.
        let (tx, rx) = flume::bounded(1);
        self.fitted = Some(rx);
        let (hwnd, client_w) = (self.hwnd, (w * scale).round() as i32);
        let client_h = client_h.map(|ch| (ch * scale).round() as i32);
        let origin = super::placement::origin(self.hwnd);
        // (from a thread of its own: sized from inside GPUI's handling, the new size is lost)
        std::thread::spawn(move || unsafe {
            use windows::Win32::Foundation::{HWND, RECT};
            use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
            use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetWindowRect, IsIconic, IsZoomed, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos};
            let hwnd = HWND(hwnd as *mut _);
            let (mut r, mut c) = (RECT::default(), RECT::default());
            if IsZoomed(hwnd).as_bool() || IsIconic(hwnd).as_bool() || GetWindowRect(hwnd, &mut r).is_err() || GetClientRect(hwnd, &mut c).is_err() {
                return;
            }
            let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let work = if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() { Some(m.rcWork) } else { None };
            // (the window is sized by its outside: its own edges round the pages come on top)
            let mut width = client_w + (r.right - r.left - c.right).max(0);
            let mut height = client_h.map_or(r.bottom - r.top, |ch| ch + (r.bottom - r.top - c.bottom).max(0));
            let centre = (r.left + r.right) / 2;
            let mut left = centre - width / 2;
            let mut top = r.top;
            if let Some(wk) = work {
                width = width.min(((wk.right - wk.left) as f32 * 0.92) as i32);
                let dx = (r.right - r.left - c.right).max(0) / 2;
                left = origin.map_or(centre - width / 2, |(x, _)| x - dx)
                    .clamp(wk.left - dx, (wk.right - width + dx).max(wk.left - dx));
                // (a shorter window for a small photo: in the middle of the screen's height;
                // otherwise the client from the top of the work area to the taskbar)
                if client_h.is_some() {
                    height = height.min(wk.bottom - wk.top);
                    top = origin.and_then(|(_, y)| super::clean::paper_window::client_rect(hwnd)
                        .map(|c| (y - (c.top - r.top)).clamp(wk.top - (c.top - r.top), wk.bottom - height)))
                        .unwrap_or(wk.top + (wk.bottom - wk.top - height) / 2);
                } else {
                    (top, height) = full_height(hwnd, r, c, wk);
                }
            }
            let _ = SetWindowPos(hwnd, None, left, top, width, height, SWP_NOACTIVATE | SWP_NOZORDER);
            if GetClientRect(hwnd, &mut c).is_ok() {
                let _ = tx.send((c.right, c.bottom));
            }
        });
    }

    /// Takes the size the window got from `fit_window_to_doc` as the size it opened at.
    pub(super) fn fit_reported(&mut self) {
        let Some(rx) = &self.fitted else { return };
        match rx.try_recv() {
            Ok((w, h)) => {
                let scale = if self.scale > 0.0 { self.scale } else { 1.0 };
                self.opened_size = (w as f32 / scale, h as f32 / scale);
                self.fitted = None;
            }
            Err(flume::TryRecvError::Disconnected) => self.fitted = None,
            Err(flume::TryRecvError::Empty) => {}
        }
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
            // (flat, the same as behind the pages: the owner's decision 1; a hairline parts them)
            .bg(t.bg)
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

/// The window's top and height that put its client exactly on the work area's top and bottom
/// (the window's own edges, partly invisible, outside it).
unsafe fn full_height(
    hwnd: windows::Win32::Foundation::HWND,
    r: windows::Win32::Foundation::RECT,
    c: windows::Win32::Foundation::RECT,
    work: windows::Win32::Foundation::RECT,
) -> (i32, i32) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    let mut p = POINT::default();
    if !unsafe { ClientToScreen(hwnd, &mut p) }.as_bool() {
        return (r.top, r.bottom - r.top);
    }
    let above = p.y - r.top;
    let below = r.bottom - (p.y + c.bottom);
    (work.top - above, work.bottom - work.top + above + below)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_uses_oriented_dimensions_and_limits_small_photos_to_native_pixels() {
        let opening = |size, turns| Content::Image(size).opening_size(1048., 2., turns, 36., 0.).unwrap();
        let small = opening((800, 600), 0);
        assert_eq!((small.width, small.short_height), (420., Some(336.)));
        let landscape = opening((8192, 6144), 0);
        assert_eq!((landscape.width, landscape.short_height), (1349., None));
        assert_eq!(opening((4000, 3000), 1).width, 759.);
        assert_eq!(opening((3000, 4000), 0).width, 759.);
        assert_eq!(opening((800, 600), 3).short_height, Some(436.));
        assert_eq!(opening((100, 100), 0).short_height, Some(320.));
        assert!((opening((8192, 200), 0).width - 1886.4).abs() < 0.01);
    }

    #[test]
    fn pdf_opening_size_accounts_for_saved_rotation_and_the_actual_title_height() {
        let opening = |turns, title, column| Content::Page((600., 800.)).opening_size(1048., 1.5, turns, title, column).unwrap();
        let page = opening(0, 36., 0.);
        assert_eq!((page.width, page.short_height), (760., None));
        assert_eq!(opening(1, 36., 0.).width, 1301.);
        assert_eq!(opening(2, 48., COLUMN).width, 751. + COLUMN);
        assert!(Content::Page((1., 0.)).opening_size(1000., 1., 0, 36., 0.).is_none());
    }
}
