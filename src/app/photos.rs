//! Photo geometry uses device pixels. The preview and native-resolution crop share a
//! single rectangle, including after a quarter turn or a change in display scaling.
use super::*;
use crate::photo::Region;

const DETAIL_PIXELS: u64 = 32 * 1024 * 1024;

#[derive(Default)]
pub(super) struct PhotoView {
    pub(super) failed_thumbs: HashSet<PathBuf>,
    clean_zoom: Option<f32>,
    detail_size: Option<(u32, u32)>,
}

impl PhotoView {
    pub(super) fn accepts_detail(&self, r: Region, image: &RenderImage) -> bool {
        let Some((w, h)) = self.detail_size else {
            return false;
        };
        let k = (f64::from(w) / f64::from(r.width))
            .min(f64::from(h) / f64::from(r.height))
            .min(1.0);
        let pixels = image.size(0);
        pixels.width.0 == (f64::from(r.width) * k).round().max(1.) as i32
            && pixels.height.0 == (f64::from(r.height) * k).round().max(1.) as i32
    }
}

/// How long a photo's zoom takes to glide to its new size (seconds).
const GLIDE: f32 = 0.16;

pub(super) struct ZoomGlide {
    from: f32,
    to: f32,
    at: Option<(f64, f64)>,
    start: Instant,
    /// Ends fitted to the window.
    fit: bool,
}

fn photo_box(native: (f32, f32), viewport: (i32, i32), zoom: f32) -> layout::PageBox {
    let w = (native.0 * zoom).round().clamp(1.0, (1 << 29) as f32) as i32;
    let h = (native.1 * zoom).round().clamp(1.0, (1 << 29) as f32) as i32;
    layout::PageBox {
        x: (viewport.0 - w).max(0) / 2,
        y: (viewport.1 - h).max(0) / 2,
        w,
        h,
    }
}

fn fit_zoom(native: (f32, f32), viewport: (i32, i32)) -> f32 {
    (viewport.0 as f32 / native.0).min(viewport.1 as f32 / native.1).min(1.0)
}

/// The regular pane's focal point before the photo gets its own floating window.
#[derive(Clone, Copy)]
pub(super) struct ReturnView {
    viewport: (i32, i32),
    origin: (i32, i32),
    focus: (f64, f64),
    turns: u8,
}

pub(super) struct ReturnFrame {
    pub(super) origin: (i32, i32),
    pub(super) width: i32,
    pub(super) scroll: (f64, f64),
}

impl ReturnView {
    pub(super) fn frame(self, native: (f32, f32), turns: u8, fit: Fit, fixed: f32) -> ReturnFrame {
        let (vw, vh) = self.viewport;
        let page = photo_box(
            native,
            self.viewport,
            if fit == Fit::Free {
                fixed
            } else {
                fit_zoom(native, self.viewport)
            },
        );
        let (fx, fy) = if turns == self.turns {
            self.focus
        } else {
            let (x, y) = rot_point(
                (turns + 4 - self.turns) % 4,
                (self.focus.0 as f32, self.focus.1 as f32),
            );
            (f64::from(x), f64::from(y))
        };
        let scroll = (
            (f64::from(page.x) + fx * f64::from(page.w) - f64::from(vw) / 2.)
                .clamp(0., f64::from((page.w - vw).max(0))),
            (f64::from(page.y) + fy * f64::from(page.h) - f64::from(vh) / 2.)
                .clamp(0., f64::from((page.h - vh).max(0))),
        );
        ReturnFrame {
            width: page.w,
            scroll,
            origin: (
                self.origin.0 + page.x - scroll.0.floor() as i32,
                self.origin.1 + page.y - scroll.1.floor() as i32,
            ),
        }
    }
}

/// Native WIC crop in EXIF-correct source coordinates. Small pans reuse the unread margin;
/// a 4K display can still show the entire native-detail patch at 100%.
fn native_region(
    source: (u32, u32),
    rotated: u8,
    page: layout::PageBox,
    scroll: (f64, f64),
    viewport: (i32, i32),
) -> Option<Region> {
    let x = scroll.0 - f64::from(page.x);
    let y = scroll.1 - f64::from(page.y);
    let fraction = |a: f64, length: i32| (a / f64::from(length)).clamp(0.0, 1.0) as f32;
    let vr = [
        fraction(x, page.w),
        fraction(y, page.h),
        fraction(x + f64::from(viewport.0), page.w),
        fraction(y + f64::from(viewport.1), page.h),
    ];
    let sr = rot_rect((4 - rotated % 4) % 4, vr);
    let axis = |lo: f32, hi: f32, length: u32, margin: bool| {
        let first = (lo * length as f32).floor() as u32;
        let end = (hi * length as f32).ceil() as u32;
        if !margin {
            return (first, end.min(length).saturating_sub(first));
        }
        let a = first.saturating_sub(64) / 128 * 128;
        let b = end
            .saturating_add(64)
            .div_ceil(128)
            .saturating_mul(128)
            .min(length);
        (a, b.saturating_sub(a))
    };
    let region = |margin| {
        let (x, width) = axis(sr[0], sr[2], source.0, margin);
        let (y, height) = axis(sr[1], sr[3], source.1, margin);
        Region {
            x,
            y,
            width,
            height,
        }
    };
    let mut r = region(true);
    let native_width = if rotated % 2 == 0 { source.0 } else { source.1 };
    if page.w as u32 >= native_width
        && (r.width.max(r.height) > 16_384
            || u64::from(r.width) * u64::from(r.height) > DETAIL_PIXELS)
    {
        // Keep an 8K viewport at exact native resolution before spending pixels outside it.
        r = region(false);
    }
    (r.width > 0 && r.height > 0).then_some(r)
}

/// Select the next higher sampling density. Maximizing a small preview refines it at
/// the new display size even when the whole 50 MP original is still in the viewport.
fn detail_size(r: Region, zoom: f32) -> (u32, u32) {
    let (w, h) = (f64::from(r.width), f64::from(r.height));
    // Quarter-octave steps avoid a re-decode for every pixel of a native resize while
    // keeping WIC's area-filtered result close to the physical size being displayed.
    let k = 2.0_f64
        .powf((f64::from(zoom).log2() * 4.).ceil() / 4.)
        .min(1.)
        .min(16_384. / w.max(h))
        .min((DETAIL_PIXELS as f64 / (w * h)).sqrt());
    (
        (w * k).floor().max(1.) as u32,
        (h * k).floor().max(1.) as u32,
    )
}

pub(super) struct PhotoPaint {
    bounds: layout::PageBox,
    image: Arc<RenderImage>,
    detail: Option<([f32; 4], Arc<RenderImage>)>,
    turns: u8,
}

impl PhotoPaint {
    pub(super) fn draw(
        self,
        rect: impl Fn(f32, f32, f32, f32) -> Bounds<Pixels>,
        matte: Hsla,
        window: &mut Window,
    ) {
        let p = self.bounds;
        let bounds = rect(p.x as f32, p.y as f32, p.w as f32, p.h as f32);
        let _ = window.paint_image_rotated(bounds, Corners::default(), self.image, self.turns);
        if let Some((r, pixels)) = self.detail {
            let x = (r[0] * p.w as f32).round();
            let y = (r[1] * p.h as f32).round();
            let w = (r[2] * p.w as f32).round() - x;
            let h = (r[3] * p.h as f32).round() - y;
            if w > 0.0 && h > 0.0 {
                let part = rect(p.x as f32 + x, p.y as f32 + y, w, h);
                // Composite transparent pixels exactly once on the same opaque theme surface.
                window.paint_quad(gpui::fill(part, matte));
                let _ = window.paint_image_rotated(part, Corners::default(), pixels, self.turns);
            }
        }
    }
}

impl Reader {
    pub(super) fn regular_photo_view(
        &self,
        p: layout::PageBox,
        screen: (i32, i32),
    ) -> Option<ReturnView> {
        self.t.photo.as_ref()?;
        let (vw, vh) = self.view_dev();
        let (sx, sy) = self.t.scroll;
        Some(ReturnView {
            viewport: (vw.round() as i32, vh.round() as i32),
            origin: (
                screen.0 - p.x + sx.floor() as i32,
                screen.1 - p.y + sy.floor() as i32,
            ),
            focus: (
                (sx + vw / 2. - f64::from(p.x)) / f64::from(p.w),
                (sy + vh / 2. - f64::from(p.y)) / f64::from(p.h),
            ),
            turns: self.t.rot,
        })
    }

    pub(super) fn photo_native_size(&self) -> Option<(f32, f32)> {
        let (w, h) = self.t.photo.as_ref()?.size;
        if w == 0 || h == 0 {
            return None;
        }
        Some(if self.t.rot % 2 == 0 {
            (w as f32, h as f32)
        } else {
            (h as f32, w as f32)
        })
    }

    pub(super) fn prepare_photo(&mut self) {
        let Some(native) = self.photo_native_size() else {
            return;
        };
        let (w, h) = self.view_dev();
        let viewport = ((w.round() as i32).max(1), (h.round() as i32).max(1));
        let fit = fit_zoom(native, viewport);
        let tight = self.clean && self.paper_window.is_some() && !self.background;
        let manual = self.t.photo.as_ref().and_then(|p| p.view.clean_zoom);
        let zoom = if tight && self.clean_anim.is_some() {
            self.clean_width(viewport.0) as f32 / native.0
        } else if tight {
            manual.unwrap_or_else(|| {
                if self.clean_zone {
                    fit
                } else {
                    viewport.0 as f32 / native.0
                }
            })
        } else if let Some(z) = self.exit_zoom() {
            z
        } else if self.t.fit == Fit::Free {
            self.t.zoom
        } else {
            fit
        };
        if !tight && let Some(p) = self.t.photo.as_mut() {
            p.view.clean_zoom = None;
        }
        self.t.zoom = zoom;
        let page = photo_box(native, viewport, zoom);
        let key = LayoutKey {
            doc: self.t.doc_id,
            zoom: zoom.to_bits(),
            scale: self.scale.to_bits(),
            view_w: viewport.0,
            rot: self.t.rot,
            tight,
        };
        let total = (page.w.max(viewport.0), page.h.max(viewport.1));
        if self
            .t
            .layout
            .as_ref()
            .is_none_or(|(k, l)| *k != key || l.height != total.1 || l.pages.first() != Some(&page))
        {
            let next = Rc::new(Layout {
                pages: vec![page],
                width: total.0,
                height: total.1,
            });
            if let Some(a) = self.t.anchor.take() {
                self.t.scroll = a.scroll_in(&next);
            }
            self.t.layout = Some((key, next));
        }
        let l = &self.t.layout.as_ref().unwrap().1;
        if let Some(scroll) = self.transition_scroll(l) {
            self.t.scroll = scroll;
        } else {
            self.t.scroll = (
                self.t.scroll.0.clamp(0., f64::from(total.0 - viewport.0)),
                self.t.scroll.1.clamp(0., f64::from(total.1 - viewport.1)),
            );
        }
        self.t.anchor = None;
        if self.zoom_glide.is_some() {
            return;
        }
        let p = self.t.photo.as_mut().unwrap();
        let Some(im) = &p.image else { return };
        let preview = im.size(0);
        let preview_zoom = (preview.width.0 as f32 / p.size.0 as f32)
            .min(preview.height.0 as f32 / p.size.1 as f32);
        let refine = preview_zoom < 0.999 && zoom > preview_zoom * 1.02;
        let minify = zoom < preview_zoom * 0.8;
        let detail = if (refine || minify) && self.clean_anim.is_none() {
            native_region(p.size, self.t.rot, page, self.t.scroll, viewport)
        } else {
            None
        };
        let output = detail.map(|r| detail_size(r, zoom));
        if detail != p.detail_wanted || output != p.view.detail_size {
            p.detail_wanted = detail;
            p.view.detail_size = output;
            if detail.is_none() {
                self.to_drop.extend(p.detail.take().map(|(_, image)| image));
            }
            if let Some(worker) = &self.photo_worker {
                match (detail, output) {
                    (Some(r), Some(size)) if size != (r.width, r.height) => {
                        worker.detail_scaled(self.t.doc_id, p.path.clone(), r, size)
                    }
                    _ => worker.detail(self.t.doc_id, p.path.clone(), detail),
                }
            }
        }
    }

    pub(super) fn photo_paint(&self) -> Option<PhotoPaint> {
        let p = self.t.photo.as_ref()?;
        let mut bounds = *self.t.layout.as_ref()?.1.pages.first()?;
        bounds.x -= self.t.scroll.0.floor() as i32;
        bounds.y -= self.t.scroll.1.floor() as i32;
        let detail = p.detail.as_ref().map(|(r, pixels)| {
            let (w, h) = (p.size.0 as f32, p.size.1 as f32);
            let source = [
                r.x as f32 / w,
                r.y as f32 / h,
                (r.x + r.width) as f32 / w,
                (r.y + r.height) as f32 / h,
            ];
            (rot_rect(self.t.rot, source), pixels.clone())
        });
        Some(PhotoPaint {
            bounds,
            image: p.image.as_ref()?.clone(),
            detail,
            turns: self.t.rot,
        })
    }

    /// Where the zoom is going: the end of a glide, or the zoom now.
    pub(super) fn zoom_goal(&self) -> f32 {
        self.zoom_glide.as_ref().map_or(self.t.zoom, |g| g.to)
    }

    /// Whether a photo's zoom glides here (not while a clean window grows with it).
    fn glides(&self) -> bool {
        self.t.photo.is_some() && !(self.clean && !self.clean_zone) && self.t.layout.is_some()
    }

    fn start_glide(&mut self, to: f32, at: Option<(f64, f64)>, fit: bool, cx: &mut Context<Self>) {
        let from = self.t.zoom;
        if (to / from.max(0.0001) - 1.0).abs() < 0.002 {
            self.zoom_glide = None;
            if fit {
                self.photo_fit_now(cx);
            }
            return;
        }
        self.zoom_glide = Some(ZoomGlide { from, to, at, start: Instant::now(), fit });
        cx.notify();
    }

    /// Moves a gliding zoom on by this frame (eased out, even in proportion).
    pub(super) fn step_zoom_glide(&mut self, window: &mut Window) {
        let Some(g) = &self.zoom_glide else { return };
        let (from, to, at, fit) = (g.from, g.to, g.at, g.fit);
        let e = (g.start.elapsed().as_secs_f32() / GLIDE).min(1.0);
        let k = 1.0 - (1.0 - e).powi(3);
        let z = from * (to / from).powf(k);
        if e >= 1.0 {
            self.zoom_glide = None;
        } else {
            window.request_animation_frame();
        }
        if e >= 1.0 && fit {
            let p = self.t.photo.as_mut().unwrap();
            p.view.clean_zoom = None;
            self.t.fit = Fit::Page;
            self.t.scroll = (0., 0.);
            self.t.target = None;
            self.t.anchor = None;
            return;
        }
        self.zoom_now(z, at);
    }

    /// The zoom set at once, keeping the point `at` (or the middle) where it is.
    fn zoom_now(&mut self, zoom: f32, at: Option<(f64, f64)>) {
        let Some((_, l)) = &self.t.layout else { return };
        let (vw, vh) = self.view_dev();
        let (ax, ay) = at.unwrap_or((vw / 2., vh / 2.));
        self.t.anchor = Anchor::at(l, self.t.scroll, ax, ay);
        if self.clean {
            self.t.photo.as_mut().unwrap().view.clean_zoom = Some(zoom);
        }
        self.t.fit = Fit::Free;
        self.t.zoom = zoom.clamp(0.0001, 16.0);
        self.t.target = None;
    }

    pub(super) fn photo_zoom(&mut self, zoom: f32, at: Option<(f64, f64)>, cx: &mut Context<Self>) {
        if self.glides() {
            self.start_glide(zoom.clamp(0.0001, 16.0), at, false, cx);
            return;
        }
        self.zoom_glide = None;
        let Some((_, l)) = &self.t.layout else { return };
        let (vw, vh) = self.view_dev();
        let (ax, ay) = at.unwrap_or((vw / 2., vh / 2.));
        self.t.anchor = Anchor::at(l, self.t.scroll, ax, ay);
        let zoom = zoom.clamp(0.0001, 16.0);
        // clean view, as for a PDF: the window grows and shrinks with the photo while it fits on
        // the screen; past that the window stays at its largest and the photo zooms inside it
        if self.clean && !self.clean_zone {
            if let Some(fits) = self.photo_fits_window(zoom) {
                if self.zoom_paper(Some(zoom)) && fits {
                    self.t.photo.as_mut().unwrap().view.clean_zoom = None;
                    self.t.fit = Fit::Free;
                    self.t.zoom = zoom;
                    self.t.target = None;
                    cx.notify();
                    return;
                }
            }
        }
        if self.clean {
            self.t.photo.as_mut().unwrap().view.clean_zoom = Some(zoom);
        }
        self.t.fit = Fit::Free;
        self.t.zoom = zoom;
        self.t.target = None;
        cx.notify();
    }

    /// Whether the whole photo is in view (nothing to move it by).
    pub(super) fn photo_fits_view(&self) -> bool {
        let Some((_, l)) = &self.t.layout else { return true };
        let (vw, vh) = self.view_dev();
        let (mx, my) = l.max_scroll(vw as i32, vh as i32);
        mx < 1.0 && my < 1.0
    }

    pub(super) fn photo_fit(&mut self, cx: &mut Context<Self>) {
        if self.glides() && let Some(native) = self.photo_native_size() {
            let (w, h) = self.view_dev();
            let fit = fit_zoom(native, ((w.round() as i32).max(1), (h.round() as i32).max(1)));
            self.start_glide(fit, None, true, cx);
            return;
        }
        self.photo_fit_now(cx);
    }

    fn photo_fit_now(&mut self, cx: &mut Context<Self>) {
        self.zoom_glide = None;
        self.t.photo.as_mut().unwrap().view.clean_zoom = None;
        self.t.fit = Fit::Page;
        self.t.scroll = (0., 0.);
        self.t.target = None;
        self.t.anchor = None;
        if self.clean && !self.clean_zone {
            self.zoom_paper(None);
        }
        cx.notify();
    }

    pub(super) fn photo_rotate(&mut self, by: i8, cx: &mut Context<Self>) {
        let (vw, vh) = self.view_dev();
        if let Some((_, layout)) = &self.t.layout
            && let Some(mut a) = Anchor::at(layout, self.t.scroll, vw / 2., vh / 2.)
        {
            let pos = rot_point(by.rem_euclid(4) as u8, (a.fx as f32, a.fy as f32));
            (a.fx, a.fy) = (f64::from(pos.0), f64::from(pos.1));
            self.t.anchor = Some(a);
        }
        self.t.rot = (self.t.rot as i8 + by).rem_euclid(4) as u8;
        self.clean_shape = None;
        cx.notify();
    }

    pub(super) fn photo_pointer(&self, pos: gpui::Point<Pixels>) -> (f64, f64) {
        (
            f64::from((f32::from(pos.x) - self.left) * self.scale),
            f64::from((f32::from(pos.y) - self.top_h()) * self.scale),
        )
    }

    pub(super) fn photo_step(&mut self, direction: i32, cx: &mut Context<Self>) {
        if let Some(p) = &self.t.photo
            && let Some(i) = p.index.checked_add_signed(direction as isize)
        {
            self.go_photo(i, cx);
        }
    }

    pub(super) fn doc_bound(&mut self, last: bool, cx: &mut Context<Self>) {
        if let Some(p) = &self.t.photo {
            self.go_photo(
                if last {
                    p.folder.len().saturating_sub(1)
                } else {
                    0
                },
                cx,
            );
        } else {
            self.scroll_to(
                (self.t.scroll.0, if last { f64::MAX } else { 0. }),
                true,
                cx,
            );
        }
    }
}

impl Reader {
    /// − and +: the next stop on the zoom ladder, with "the whole page / photo" as a stop of its
    /// own (landing on it stays fitted as the window changes).
    pub(super) fn zoom_step(&mut self, direction: i32, cx: &mut Context<Self>) {
        let fit = self.fit_level();
        let (z, is_fit) = layout::ladder_step(self.zoom_goal(), direction, fit);
        if is_fit {
            self.set_fit(Fit::Page, cx);
        } else {
            self.zoom_to(z, None, cx);
        }
    }

    /// The zoom at which the whole page (or photo) fits the view now, if there is one.
    fn fit_level(&self) -> Option<f32> {
        if self.clean {
            return None;
        }
        let (vw, vh) = self.view;
        if let Some(native) = self.photo_native_size() {
            let (w, h) = self.view_dev();
            return Some(fit_zoom(native, ((w.round() as i32).max(1), (h.round() as i32).max(1))));
        }
        let doc = self.t.doc.as_ref()?;
        let p = *doc.pages.get(self.current_page())?;
        let p = if self.t.rot % 2 == 1 { (p.1, p.0) } else { p };
        Some(layout::fit_page(p, vw, vh))
    }

    pub(super) fn photo_arrows(&self, t: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(p) = &self.t.photo else {
            return vec![];
        };
        let left_shift = if self.flown_out() || self.sidebar_docked() { 0.0 } else { self.t.side.t.clamp(0.0, 1.0) * (SIDE_W + 12.0) };
        [-1, 1]
            .into_iter()
            .filter_map(|dir| {
                let next = p.index.checked_add_signed(dir as isize)?;
                if next >= p.folder.len() {
                    return None;
                }
                let (name, edge) = if dir < 0 {
                    ("left", "photo-left")
                } else {
                    ("right", "photo-right")
                };
                let button = div()
                    .id(edge)
                    .occlude()
                    .size(px(36.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(with_alpha(t.pill, 0.94))
                    .border_1()
                    .border_color(t.stroke2)
                    .opacity(0.)
                    .group_hover(edge, |s| s.opacity(1.))
                    .hover(|s| s.opacity(1.))
                    .cursor(CursorStyle::PointingHand)
                    .child(icon(name, 19., t.text))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |r, _: &ClickEvent, _, cx| r.photo_step(dir, cx)));
                Some(
                    div()
                        .id((edge, 1usize))
                        .group(edge)
                        .absolute()
                        .top(px(self.view.1 * 0.16))
                        .bottom(px(self.view.1 * 0.16))
                        .w(px(66.0))
                        // (beside the small pages when they are out, never under them)
                        .when(dir < 0, |d| d.left(px(8.0 + left_shift)))
                        .when(dir > 0, |d| d.right(px(8.0)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(button)
                        .into_any_element(),
                )
            })
            .collect()
    }

    pub(super) fn photo_error(&self, t: &Theme) -> Option<AnyElement> {
        let message = self.t.photo.as_ref()?.error.clone()?;
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .px(px(22.))
                .child(
                    div()
                        .font_family(DISPLAY_FONT)
                        .text_size(px(19.))
                        .text_color(t.text)
                        .child("Couldn’t open this image"),
                )
                .child(
                    div()
                        .mt(px(7.))
                        .max_w(px(430.))
                        .text_center()
                        .text_size(px(13.))
                        .text_color(t.text2)
                        .child(message),
                )
                .into_any_element(),
        )
    }

    pub(super) fn photo_sheet_list(
        &mut self,
        t: &Theme,
        scale: f32,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(p) = &self.t.photo else {
            return div().into_any_element();
        };
        if !self.t.side.hovered && self.t.side.followed != Some((p.index, false)) {
            self.t.side.followed = Some((p.index, false));
            self.t
                .side
                .pages
                .scroll_to_item(p.index, ScrollStrategy::Center);
        }
        let theme = t.clone();
        let requests = Rc::new(std::cell::RefCell::new(Vec::new()));
        let collected = requests.clone();
        let id = self.t.doc_id;
        let reader = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = reader.update(cx, |r, _| {
                if r.t.doc_id != id || !r.settings.thumbnails || r.t.side.t == 0.0 {
                    return;
                }
                let Some(photo) = &mut r.t.photo else { return };
                let mut paths = std::mem::take(&mut *collected.borrow_mut());
                paths.sort();
                paths.dedup();
                if paths.len() != photo.thumb_pending.len()
                    || paths.iter().any(|path| !photo.thumb_pending.contains(path))
                {
                    photo.thumb_pending = paths.iter().cloned().collect();
                    if let Some(worker) = &r.photo_worker {
                        worker.thumbnails(
                            id,
                            paths,
                            (width * scale).ceil().clamp(48., 256.) as u32,
                        );
                    }
                }
            });
        });
        uniform_list(
            "folder-sheets",
            p.folder.len(),
            cx.processor(move |r, range, _, cx| {
                r.photo_sheet_rows(range, width, &theme, &mut requests.borrow_mut(), cx)
            }),
        )
        .track_scroll(self.t.side.pages.clone())
        .size_full()
        .into_any_element()
    }

    fn photo_sheet_rows(
        &mut self,
        range: std::ops::Range<usize>,
        width: f32,
        t: &Theme,
        missing: &mut Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(p) = &mut self.t.photo else {
            return vec![];
        };
        let range = range.start.min(p.folder.len())..range.end.min(p.folder.len());
        let row_h = width.min(93.) + 7.;
        let mut rows = Vec::with_capacity(range.len());
        if range.len() > 1 && p.thumbs.len() > 48 {
            let nearby =
                &p.folder[range.start.saturating_sub(8)..(range.end + 8).min(p.folder.len())];
            p.thumbs.retain(|path, image| {
                let keep = nearby.contains(path);
                if !keep {
                    self.to_drop.push(image.clone());
                }
                keep
            });
        }
        for i in range {
            let path = &p.folder[i];
            let image = p.thumbs.get(path).cloned();
            if image.is_none() && !p.view.failed_thumbs.contains(path) {
                missing.push(path.clone());
            }
            let (w, h) = image.as_ref().map_or((width * 0.75, row_h * 0.68), |im| {
                let s = im.size(0);
                let scale =
                    (width / s.width.0.max(1) as f32).min((row_h - 7.) / s.height.0.max(1) as f32);
                (
                    (s.width.0 as f32 * scale).round().max(1.),
                    (s.height.0 as f32 * scale).round().max(1.),
                )
            });
            let current = i == p.index;
            let radius = px(4.);
            let tile = div()
                .id(("photo-sheet", i))
                .relative()
                .occlude()
                .w(px(w))
                .h(px(h))
                .rounded(radius)
                .bg(with_alpha(t.pill, 0.94))
                .shadow(vec![BoxShadow {
                    color: with_alpha(gpui::black(), 0.25),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(4.),
                    spread_radius: px(0.),
                }])
                .when_some(image, |d, im| d.child(img(im).size_full().rounded(radius)))
                .when(current, |d| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(radius)
                            .border_1()
                            .border_color(t.accent_fg),
                    )
                })
                .cursor(CursorStyle::PointingHand)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |r, _: &ClickEvent, _, cx| r.go_photo(i, cx)));
            rows.push(
                div()
                    .w_full()
                    .h(px(row_h))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(tile)
                    .into_any_element(),
            );
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_uses_both_axes_and_actual_size_uses_native_pixels_at_any_dpi() {
        let small = (800., 600.);
        let large = (1600, 1200);
        let centered = photo_box(small, large, fit_zoom(small, large));
        assert_eq!((centered.x, centered.y, centered.w, centered.h), (400, 300, 800, 600));
        let native = (6000.0, 4000.0);
        for dpi in [1.0, 1.25, 1.5, 2.0] {
            let vp = ((800.0 * dpi) as i32, (600.0 * dpi) as i32);
            let page = photo_box(native, vp, fit_zoom(native, vp));
            assert_eq!(page.w, vp.0);
            assert!(page.h <= vp.1 && (vp.1 - page.h - 2 * page.y).abs() <= 1);
            let actual = photo_box(native, vp, 1.);
            assert_eq!((actual.w, actual.h), (6000, 4000));
        }
    }

    #[test]
    fn pointer_anchor_stays_on_the_same_source_pixel_at_new_zoom() {
        let vp = (800, 600);
        let make = |zoom| Layout {
            pages: vec![photo_box((2100., 1400.), vp, zoom)],
            width: 2100,
            height: 1400,
        };
        let ray = (185., 291.);
        let old = make(0.7);
        let a = Anchor::at(&old, (350., 280.), ray.0, ray.1).unwrap();
        let new = make(1.0);
        let now = Anchor::at(&new, a.scroll_in(&new), ray.0, ray.1).unwrap();
        assert!((now.fx - a.fx).abs() < 1e-12 && (now.fy - a.fy).abs() < 1e-12);
    }

    #[test]
    fn detail_fetches_the_visible_source_quadrant_after_a_quarter_turn() {
        let size = (6000, 4000);
        let vp = (700, 550);
        let rotated = photo_box((4000., 6000.), vp, 1.);
        let r = native_region(size, 1, rotated, (0., 0.), vp).unwrap();
        assert_eq!(r.x, 0);
        assert!(r.y <= 3300 && r.y >= 3000);
        assert_eq!(r.y + r.height, size.1);
        assert!(r.width >= 550 && r.width <= 768);
    }

    #[test]
    fn sharper_detail_fits_the_current_display_and_preserves_native_5k() {
        let full = Region {
            x: 0,
            y: 0,
            width: 8192,
            height: 6144,
        };
        assert_eq!(detail_size(full, 0.44), (4096, 3072));
        let native = Region {
            x: 20,
            y: 10,
            width: 5376,
            height: 3200,
        };
        assert_eq!(detail_size(native, 1.0), (5376, 3200));
        let (w, h) = detail_size(full, 1.0);
        assert!(u64::from(w) * u64::from(h) <= 32 * 1024 * 1024);
    }

    #[test]
    fn an_8k_viewport_uses_native_pixels_before_prefetching_its_edges() {
        let viewport = (7680, 4320);
        let page = photo_box((16384., 12288.), viewport, 1.);
        let r = native_region((16384, 12288), 0, page, (1024., 1024.), viewport).unwrap();
        assert_eq!((r.width, r.height), (7680, 4320));
        assert_eq!(detail_size(r, 1.), (7680, 4320));
    }

    #[test]
    fn clean_return_keeps_the_normal_focal_point_and_turns_it_with_the_photo() {
        let view = ReturnView {
            viewport: (800, 600),
            origin: (100, 200),
            focus: (0.375, 0.5),
            turns: 0,
        };
        let before = view.frame((1600., 1200.), 0, Fit::Free, 1.);
        assert_eq!(before.scroll, (200., 300.));
        assert_eq!(before.origin, (-100, -100));
        let turned = view.frame((1200., 1600.), 1, Fit::Free, 1.);
        assert_eq!(turned.scroll, (200., 300.));
        let fit = view.frame((1200., 1600.), 1, Fit::Page, 1.);
        assert_eq!(fit.width, 450);
        assert_eq!(fit.scroll, (0., 0.));
    }
}
