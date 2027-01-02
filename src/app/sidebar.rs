//! Prefer outside thumbnails. Explicit F9 can also open a column when
//! the work area leaves no room for the owned window.

use super::*;

/// The column: the pages' strip and room round it (logical px).
pub(super) const COLUMN: f32 = thumbnail_strip::WIDTH;
/// How long the column takes to open or close.
const SLIDE: f32 = 0.22;

/// Initial dimensions may arrive during graphics setup or later, on a slow
/// file. Both paths use the same rules and the same saved quarter turns.
pub(super) enum Content {
    Page((f32, f32)),
    Image((u32, u32)),
}

pub(super) const MIN_WIDTH: f32 = 260.;
pub(super) const MIN_HEIGHT: f32 = 150.;

pub(super) struct OpeningSize {
    pub width: f32,
    pub height: f32,
}

impl Content {
    /// Constrain both axes together before creating the HWND. Limiting only
    /// its width would leave a band above and below a wide photo. Round the
    /// resulting dimensions once, in device pixels, to match the renderer.
    pub fn opening_size(self, work_width: f32, height: f32, scale: f32, turns: u8, column: f32) -> Option<OpeningSize> {
        let (mut w, mut h) = match self {
            Self::Page(pt) => pt,
            Self::Image((w, h)) => (w as f32, h as f32),
        };
        if [w, h, work_width, height, scale].iter().any(|v| !v.is_finite() || *v <= 0.) {
            return None;
        }
        if turns % 2 == 1 { std::mem::swap(&mut w, &mut h); }
        let max_w = ((work_width * 0.92 - column) * scale).floor().max(1.);
        let max_h = (height * scale).floor().max(1.);
        let factor = (max_w / w).min(max_h / h);
        let factor = if matches!(self, Self::Image(_)) { factor.min(1.) } else { factor };
        Some(OpeningSize {
            width: ((w * factor).round() / scale + column).max(MIN_WIDTH),
            height: ((h * factor).round() / scale).max(MIN_HEIGHT),
        })
    }
}

impl Reader {
    /// Whether thumbnails can be shown in either the docked or floating strip.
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

    /// The column is the explicit fallback when there is no outside room.
    pub(super) fn sidebar_docked(&self) -> bool {
        self.sidebar_open() && !self.t.side.held && self.sidebar_fed()
    }

    pub(super) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        if self.clean_controls_blocked() || !self.sidebar_pref().enabled
            || (self.t.doc.is_none() && self.t.photo.is_none()) { return; }
        self.sidebar_open[usize::from(self.t.photo.is_some())] = !self.sidebar_open();
        self.hide_side();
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
        // The contents, asked for once: the column's other list, and for a document of one page
        // what decides whether there is a sidebar at all.
        if self.sidebar_open() && self.sidebar_pref().enabled && !self.print_only && !self.t.side.outline_asked && self.t.doc.is_some() {
            self.t.side.outline_asked = true;
            self.worker.outline(self.t.doc_id);
        }
        let explicit = self.sidebar_open() && self.sidebar_fed();
        let outside = explicit && self.outside_strip_fits(window);
        let docked = explicit && !outside;
        if explicit {
            self.side_timer = None;
            self.t.side.held = outside;
            self.t.side.target = 1.;
            if docked { self.t.side.t = 1.; }
            else if self.t.side.t < 1. { window.request_animation_frame(); }
        } else if self.t.side.held || self.sidebar_t > 0. {
            self.t.side.held = false;
            self.t.side.target = 0.;
            self.t.side.t = 0.;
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

    /// Size a first file whose metadata arrived after window creation, also
    /// when opening from Start. Never undo a manual resize or a Shell placement.
    pub(super) fn fit_window_to_doc(&mut self) {
        if !self.size_to_doc || self.background || self.hwnd == 0 {
            return;
        }
        let (w0, h0) = self.opened_size;
        if self.clean || (self.win.0 - w0).abs() > 4. || (self.win.1 + self.top_h() - h0).abs() > 4. {
            self.size_to_doc = false;
            return;
        }
        let content = match (&self.t.doc, &self.t.photo) {
            (_, Some(p)) if p.image.is_some() => Content::Image(p.size),
            (Some(d), None) if !d.pages.is_empty() => Content::Page(d.pages[0]),
            _ => return,
        };
        self.size_to_doc = false;
        let hwnd = windows::Win32::Foundation::HWND(self.hwnd as *mut _);
        let Some(work) = super::clean::work_area(hwnd) else { return };
        let width = (work.right - work.left) as f32 / self.scale;
        let height = super::instances::first_sheet_height((work.bottom - work.top) as f32 / self.scale, self.settings.ui_size);
        let column = if self.sidebar_docked() { COLUMN } else { 0. };
        if let Some(size) = content.opening_size(width, height, self.scale, self.t.rot, column) {
            self.size_first_sheet(work, size.width, size.height);
        }
    }

    /// The column itself, `width` wide this frame (it slides in from the left edge).
    pub(super) fn sidebar_column(&mut self, t: &Theme, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let height = self.view.1;
        let strip = self.thumbnail_strip(t, self.scale, (thumbnail_strip::WIDTH, height), true, cx);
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
                    .left(px(width - COLUMN))
                    .w(px(thumbnail_strip::WIDTH))
                    .child(strip),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_uses_oriented_dimensions_and_limits_small_photos_to_native_pixels() {
        let opening = |size, turns| Content::Image(size).opening_size(2000., 1000., 2., turns, 0.).unwrap();
        let small = opening((800, 600), 0);
        assert_eq!((small.width, small.height), (400., 300.));
        let landscape = opening((8192, 4096), 0);
        assert_eq!((landscape.width, landscape.height), (1840., 920.));
        assert_eq!(opening((4000, 3000), 1).width, 750.);
        assert_eq!(opening((3000, 4000), 0).width, 750.);
        assert_eq!(opening((800, 600), 3).height, 400.);
        let tiny = opening((100, 100), 0);
        assert_eq!((tiny.width, tiny.height), (MIN_WIDTH, MIN_HEIGHT));
    }

    #[test]
    fn pdf_opening_size_accounts_for_saved_rotation_and_manual_sidebar() {
        let opening = |turns, column| Content::Page((600., 800.)).opening_size(2000., 1000., 1.5, turns, column).unwrap();
        let page = opening(0, 0.);
        assert_eq!((page.width, page.height), (750., 1000.));
        assert_eq!(opening(1, 0.).width, 2000. / 1.5);
        assert_eq!(opening(2, COLUMN).width, 750. + COLUMN);
        assert!(Content::Page((1., 0.)).opening_size(1600., 1000., 1., 0, 0.).is_none());
    }

    #[test]
    fn new_sheet_leaves_room_for_controls_outside_its_client() {
        use super::super::instances::first_sheet_height;
        for size in (50..=150).step_by(5) {
            let h = first_sheet_height(900., size);
            let room = (900. - h) / 2.;
            let (top, foot) = crate::one_app::heights(size);
            assert!(room >= top.max(foot) as f32 + 4.);
        }
        assert_eq!(first_sheet_height(240., 150), MIN_HEIGHT);
    }

    #[test]
    fn a_fitted_page_uses_the_entire_sheet_at_each_dpi() {
        let pt = (600., 800.);
        for scale in [1., 1.25, 1.5, 2.] {
            let sheet = Content::Page(pt).opening_size(1520., 1024., scale, 0, 0.).unwrap();
            let zoom = layout::fit_page(pt, sheet.width, 1024.);
            let width = (sheet.width * scale).round() as i32;
            let height = (1024. * scale).round() as i32;
            let l = layout::layout(&[pt], zoom, scale, width);
            assert_eq!(l.pages[0], layout::PageBox { x: 0, y: 0, w: width, h: height });
            assert_eq!(l.max_scroll(width, height), (0., 0.));
        }
    }
}
