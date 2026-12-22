//! Photo geometry uses device pixels. The preview and native-resolution crop share a
//! single rectangle, including after a quarter turn or a change in display scaling.
use super::*;
use crate::photo::{DetailRequest, Region};

const DETAIL_PIXELS: u64 = 32 * 1024 * 1024;

/// Every pixel of the photo, for the GPU. Until its texture is filled (a band of rows with each
/// frame while nothing moves) `image` holds the pixels and the preview is still what is shown;
/// from then on `image` only stands for the texture, and the photo is drawn from that alone:
/// sharp at any zoom and place, with nothing to read, decode or swap while it moves.
pub(super) struct Whole {
    pub(super) image: Arc<RenderImage>,
    ready: bool,
}

impl Whole {
    pub(super) fn new(image: Arc<RenderImage>) -> Self {
        Self { image, ready: false }
    }
}

/// What became of the whole photo's texture in the frame last painted.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Painted {
    #[default]
    Nothing,
    Shown,
    /// Still on its way to the GPU (the preview was painted).
    Coming,
    /// The window's textures were made anew and this one is gone.
    Lost,
    /// The GPU has no room for it.
    Failed,
}

/// About how long a zoom takes to come to rest at its new size (seconds), whatever the step.
pub(super) const GLIDE: f32 = 0.23;
/// How briskly a zoom follows where it is going (1/s): a critically damped spring, half way in
/// about 45 ms and to within half a pixel in about 230 ms. It keeps its speed when a new step
/// comes, so wheel notches in a row are one even movement rather than a jolt each.
const SPRING: f64 = 38.0;
/// A zoom lands once it is within this many screen pixels of where it goes and slower than
/// `REST_SPEED` pixels a second.
const REST_PX: f64 = 0.5;
const REST_SPEED: f64 = 30.0;

/// One frame (`dt` seconds) of a critically damped spring: how far from its goal (`e`) and how
/// fast (`v`) it is after it. Exact, whatever the frame's length.
pub(super) fn spring(e: f64, v: f64, dt: f64) -> (f64, f64) {
    let w = SPRING;
    let c = v + w * e;
    let k = (-w * dt).exp();
    ((e + c * dt) * k, (v - w * c * dt) * k)
}

/// Whether a spring this far off and this fast (in screen pixels) has come to rest.
pub(super) fn at_rest(e_px: f64, v_px: f64) -> bool {
    e_px.abs() < REST_PX && v_px.abs() < REST_SPEED
}
/// The wheel's or a touchpad's zooming counts as over this long after its last move.
const DIRECT_REST: Duration = Duration::from_millis(120);

/// The screen's refresh time in seconds, if Windows says.
fn refresh_interval() -> Option<f32> {
    use windows::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo};
    let mut info = DWM_TIMING_INFO { cbSize: size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
    unsafe { DwmGetCompositionTimingInfo(windows::Win32::Foundation::HWND::default(), &mut info) }.ok()?;
    let (n, d) = (info.rateRefresh.uiNumerator, info.rateRefresh.uiDenominator);
    (n > 0 && d > 0).then(|| d as f32 / n as f32).filter(|s| (0.002..0.05).contains(s))
}

/// The clock of a glide: one step with each frame drawn. Frames come a screen refresh apart,
/// give or take when their drawing began; counting whole refreshes keeps the steps as even as
/// the frames on the screen are (a late frame counts for as many as it took).
pub(super) struct GlideClock {
    last: Option<Instant>,
    interval: Option<f32>,
}

impl GlideClock {
    pub(super) fn new() -> Self {
        Self { last: None, interval: refresh_interval() }
    }

    /// Moves on by this frame: its length in seconds.
    pub(super) fn tick(&mut self) -> f64 {
        let now = Instant::now();
        let frame = self.interval.unwrap_or(1.0 / 60.0);
        let mut dt = self.last.map_or(frame, |last| (now - last).as_secs_f32());
        if let Some(interval) = self.interval {
            let n = (dt / interval).round().max(1.0);
            if (dt - n * interval).abs() < 0.3 * interval {
                dt = n * interval;
            }
        }
        self.last = Some(now);
        f64::from(dt.min(0.1))
    }
}

/// A photo's zoom in motion. What moves is the part of the photo in view, as a rectangle (left,
/// top, width, height in the turned photo's own pixels; it reaches past the photo where that is
/// smaller than the pane): from where it was to where it will rest, evenly. So a step to four
/// times the size is as calm as one to a third more, and the point zoomed about stays put.
pub(super) struct ZoomGlide {
    /// How fast `now` moves (per second): kept when a new step turns the glide.
    vel: [f64; 4],
    to: [f64; 4],
    now: [f64; 4],
    /// The zoom and scroll it ends at, and whether it ends fitted to the window.
    goal: f32,
    scroll: (f64, f64),
    fit: bool,
    clock: GlideClock,
    viewport: (i32, i32),
    /// The point zoomed about: where in the pane, and which point of the photo (fractions). A
    /// further step at the same place keeps to it, so a run of wheel notches does not creep.
    about: ((f64, f64), (f64, f64)),
    /// Not a glide but a touchpad's own zooming, which the photo follows at once: when it last
    /// moved (it is over DIRECT_REST later, and the photo settles on whole pixels).
    direct: Option<Instant>,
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

/// The part of the photo in view for where its box and the scroll are (see `ZoomGlide`).
fn view_rect(native: (f32, f32), viewport: (i32, i32), page: layout::PageBox, scroll: (f64, f64)) -> [f64; 4] {
    let (kx, ky) = (f64::from(native.0) / f64::from(page.w), f64::from(native.1) / f64::from(page.h));
    [
        (scroll.0.floor() - f64::from(page.x)) * kx,
        (scroll.1.floor() - f64::from(page.y)) * ky,
        f64::from(viewport.0) * kx,
        f64::from(viewport.1) * ky,
    ]
}

/// Where the whole photo is drawn for a part in view: left, top, width, height in the pane's
/// device pixels (to a fraction of one).
fn paint_rect(native: (f32, f32), viewport: (i32, i32), r: [f64; 4]) -> [f32; 4] {
    let (sx, sy) = (f64::from(viewport.0) / r[2], f64::from(viewport.1) / r[3]);
    [(-r[0] * sx) as f32, (-r[1] * sy) as f32, (f64::from(native.0) * sx) as f32, (f64::from(native.1) * sy) as f32]
}

/// Where a zoom comes to rest with the photo's point `focus` (fractions of the photo) under the
/// pane's point `at`: the photo's box and the scroll, as `prepare_photo` lays them out (a photo
/// smaller than the pane sits in its middle, a larger one leaves no gap at an edge).
fn settle(
    native: (f32, f32),
    viewport: (i32, i32),
    zoom: f32,
    focus: (f64, f64),
    at: (f64, f64),
) -> (layout::PageBox, (f64, f64)) {
    let page = photo_box(native, viewport, zoom);
    // (on whole pixels: the nearest, so the point is within half a pixel of where it was)
    let scroll = |x: i32, w: i32, f: f64, at: f64, view: i32| {
        (f64::from(x) + f * f64::from(w) - at).round().clamp(0.0, f64::from((w - view).max(0)))
    };
    (page, (scroll(page.x, page.w, focus.0, at.0, viewport.0), scroll(page.y, page.h, focus.1, at.1, viewport.1)))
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
    /// Where the whole photo goes: left, top, width, height (device pixels in the pane).
    rect: [f32; 4],
    /// At rest: on whole pixels. Moving: where it is to a fraction of a pixel.
    snap: bool,
    image: Arc<RenderImage>,
    /// The whole photo's texture to draw from (or to fill further), and its size in pixels.
    whole: Option<(Arc<RenderImage>, (u32, u32))>,
    detail: Option<([f32; 4], Arc<RenderImage>)>,
    turns: u8,
    painted: Rc<std::cell::Cell<Painted>>,
}

impl PhotoPaint {
    pub(super) fn draw(
        self,
        rect: impl Fn(f32, f32, f32, f32) -> Bounds<Pixels>,
        matte: Hsla,
        window: &mut Window,
    ) {
        let [x, y, w, h] = self.rect;
        let bounds = rect(x, y, w, h);
        if let Some((image, size)) = self.whole {
            let began = Instant::now();
            let painted = match window.paint_photo(bounds, image, self.turns, self.snap) {
                Ok(Some(s)) if (s.width.0, s.height.0) == (size.0 as i32, size.1 as i32) => Painted::Shown,
                Ok(Some(_)) => Painted::Lost,
                Ok(None) => Painted::Coming,
                Err(_) => Painted::Failed,
            };
            if painted != Painted::Shown || began.elapsed() > Duration::from_micros(300) {
                trace::zoom(|| format!("whole photo to the GPU: {:.2} ms", began.elapsed().as_secs_f64() * 1000.0));
            }
            self.painted.set(painted);
            if painted == Painted::Shown {
                return;
            }
        }
        let _ = window.paint_photo(bounds, self.image, self.turns, self.snap);
        if let Some((r, pixels)) = self.detail {
            let edge = |v: f32| if self.snap { v.round() } else { v };
            let (px, py) = (edge(r[0] * w), edge(r[1] * h));
            let (pw, ph) = (edge(r[2] * w) - px, edge(r[3] * h) - py);
            if pw > 0.0 && ph > 0.0 {
                let part = rect(x + px, y + py, pw, ph);
                // Composite transparent pixels exactly once on the same opaque theme surface.
                window.paint_quad(gpui::fill(part, matte));
                let _ = window.paint_photo(part, pixels, self.turns, self.snap);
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

    pub(super) fn prepare_photo(&mut self, window: &mut Window) {
        let Some(native) = self.photo_native_size() else {
            return;
        };
        self.photo_painted(window);
        let viewport = self.photo_viewport();
        let fit = fit_zoom(native, viewport);
        let tight = self.clean && self.paper_window.is_some() && !self.background;
        let manual = self.t.photo.as_ref().and_then(|p| p.clean_zoom);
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
            p.clean_zoom = None;
        }
        self.t.zoom = zoom;
        let (key, page, total) = self.photo_layout(native, viewport, zoom, tight);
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
        if self.zoom_glide.is_some() && !self.background {
            return;
        }
        let p = self.t.photo.as_mut().unwrap();
        let Some(im) = &p.image else { return };
        let preview = im.size(0);
        let preview_zoom = (preview.width.0 as f32 / p.size.0 as f32)
            .min(preview.height.0 as f32 / p.size.1 as f32);
        // Sharp parts are read from the file only for a photo the GPU cannot take whole: any
        // other is sharp from its texture (or will be in a moment), and one no larger than
        // the window came whole as its preview.
        let parts = p.whole.is_none() && !p.whole_coming && preview_zoom < 0.999;
        let refine = zoom > preview_zoom * 1.02;
        let minify = zoom < preview_zoom * 0.8;
        let detail = if parts && (refine || minify) && self.clean_anim.is_none() {
            native_region(p.size, self.t.rot, page, self.t.scroll, viewport)
        } else {
            None
        };
        let request = detail.map(|region| DetailRequest { region, max_size: detail_size(region, zoom) });
        if request != p.detail_wanted {
            trace::zoom(|| format!("part asked {request:?}"));
            p.detail_wanted = request;
            p.detail_retried = false;
            if request.is_none() {
                self.to_drop.extend(p.detail.take().map(|(_, image)| image));
            }
            if let Some(worker) = &self.photo_worker {
                worker.detail(self.t.doc_id, request);
            }
        }
    }

    /// The photo's layout at a zoom: its key, the photo's box, and the size of all there is to
    /// scroll over (the box, or the pane where that is larger).
    fn photo_layout(&self, native: (f32, f32), viewport: (i32, i32), zoom: f32, tight: bool) -> (LayoutKey, layout::PageBox, (i32, i32)) {
        let page = photo_box(native, viewport, zoom);
        let key = LayoutKey {
            doc: self.t.doc_id,
            zoom: zoom.to_bits(),
            scale: self.scale.to_bits(),
            view_w: viewport.0,
            rot: self.t.rot,
            tight,
        };
        (key, page, (page.w.max(viewport.0), page.h.max(viewport.1)))
    }

    /// Takes note of what the last frame's painting did with the whole photo's texture, and
    /// keeps frames coming while the texture is being filled.
    fn photo_painted(&mut self, window: &mut Window) {
        if self.background {
            return;
        }
        let painted = self.painted.take();
        let Some(p) = self.t.photo.as_mut() else { return };
        match (painted, p.whole.as_mut()) {
            (Painted::Shown, Some(whole)) if !whole.ready => {
                trace::zoom(|| "whole photo shown".into());
                // (its pixels are the texture's now: only a stand-in for them is kept)
                whole.ready = true;
                whole.image = Arc::new(whole.image.stand_in());
                p.detail_wanted = None;
                self.to_drop.extend(p.detail.take().map(|(_, image)| image));
            }
            (Painted::Lost | Painted::Failed, Some(_)) => {
                trace::zoom(|| format!("whole photo {}", if painted == Painted::Lost { "lost" } else { "failed" }));
                self.to_drop.extend(p.whole.take().map(|whole| whole.image));
                if painted == Painted::Lost {
                    self.want_whole();
                }
            }
            _ => {}
        }
        if self.t.photo.as_ref().is_some_and(|p| p.whole.as_ref().is_some_and(|w| !w.ready)) && !self.photo_busy() {
            window.request_animation_frame();
        }
    }

    /// Something is moving the photo (its texture is not filled further meanwhile).
    fn photo_busy(&self) -> bool {
        self.zoom_glide.is_some() || self.drag.is_some() || self.t.target.is_some()
    }

    /// Asks for the whole photo of the tab in front, if it has none (and is larger than its preview).
    pub(super) fn want_whole(&mut self) {
        if self.background || self.t.opening.is_some() {
            return;
        }
        if let (Some(p), Some(worker)) = (self.t.photo.as_mut(), &self.photo_worker)
            && let Some(preview) = p.image.as_ref().map(|im| im.size(0))
            && p.whole.is_none()
            && !p.whole_coming
            && crate::photo::whole_fits(p.size)
            && (preview.width.0 as u32, preview.height.0 as u32) != p.size
        {
            p.whole_coming = true;
            worker.whole(self.t.doc_id);
        }
    }

    /// Gives the GPU's copy of the whole photo back (its tab is no longer the one in front).
    pub(super) fn release_whole(&mut self, still_visible: bool) {
        if let Some(p) = self.t.photo.as_mut() {
            p.whole_coming = false;
            self.to_drop.extend(p.whole.take().map(|whole| whole.image));
            if !still_visible {
                if let Some(worker) = &self.photo_worker { worker.park(self.t.opening_id); }
                self.to_drop.extend(p.detail.take().map(|(_, image)| image));
                p.detail_wanted = None;
                p.thumbs.clear(&mut self.to_drop);
            }
        }
    }

    pub(super) fn photo_paint(&self) -> Option<PhotoPaint> {
        let p = self.t.photo.as_ref()?;
        let page = *self.t.layout.as_ref()?.1.pages.first()?;
        let glide = self.zoom_glide.as_ref().filter(|_| !self.background).zip(self.photo_native_size());
        let (rect, snap) = match glide {
            Some((g, native)) => (paint_rect(native, g.viewport, g.now), false),
            None => (
                [
                    (page.x - self.t.scroll.0.floor() as i32) as f32,
                    (page.y - self.t.scroll.1.floor() as i32) as f32,
                    page.w as f32,
                    page.h as f32,
                ],
                true,
            ),
        };
        // (a texture still being filled waits while the photo moves: that frame is for moving)
        let whole = p
            .whole
            .as_ref()
            .filter(|w| !self.background && (w.ready || !self.photo_busy()))
            .map(|w| (w.image.clone(), p.size));
        let detail = p.detail.as_ref().and_then(|(r, pixels)| {
            let (w, h) = (p.size.0 as f32, p.size.1 as f32);
            let source = [
                r.x as f32 / w,
                r.y as f32 / h,
                (r.x + r.width) as f32 / w,
                (r.y + r.height) as f32 / h,
            ];
            let part = rot_rect(self.t.rot, source);
            // While the zoom moves, a sharp part that no longer fills the view would show its
            // edge against the softer preview: then the preview alone, until the new part.
            let fills = glide.is_none_or(|(g, native)| {
                let edge = |from: f64, size: f64, native: f32| {
                    let n = f64::from(native);
                    ((from.max(0.) / n) as f32, ((from + size).min(n) / n) as f32)
                };
                let ((x0, x1), (y0, y1)) = (edge(g.now[0], g.now[2], native.0), edge(g.now[1], g.now[3], native.1));
                let slack = 0.5 / w.max(h);
                part[0] <= x0 + slack && part[1] <= y0 + slack && part[2] >= x1 - slack && part[3] >= y1 - slack
            });
            fills.then(|| (part, pixels.clone()))
        });
        Some(PhotoPaint {
            rect,
            snap,
            image: p.image.as_ref()?.clone(),
            whole,
            detail,
            turns: self.t.rot,
            painted: self.painted.clone(),
        })
    }

    /// Where the zoom is going: the end of a glide, or the zoom now.
    pub(super) fn zoom_goal(&self) -> f32 {
        if let Some(g) = self.zoom_glide.as_ref().filter(|_| self.t.photo.is_some()) {
            return g.goal;
        }
        self.page_glide.as_ref().filter(|g| g.doc == self.t.doc_id).map_or(self.t.zoom, |g| g.to)
    }

    /// Whether a photo's zoom glides here (not while a clean window grows with it).
    fn glides(&self) -> bool {
        self.t.photo.is_some()
            && !(self.clean && !self.clean_zone)
            && self.clean_anim.is_none()
            && !self.background
            && self.t.layout.is_some()
    }

    fn photo_viewport(&self) -> (i32, i32) {
        let (w, h) = self.view_dev();
        ((w.round() as i32).max(1), (h.round() as i32).max(1))
    }

    /// The part of the photo in view now (see `ZoomGlide`).
    fn photo_view_now(&self) -> Option<[f64; 4]> {
        if let Some(g) = &self.zoom_glide {
            return Some(g.now);
        }
        let page = *self.t.layout.as_ref()?.1.pages.first()?;
        Some(view_rect(self.photo_native_size()?, self.photo_viewport(), page, self.t.scroll))
    }

    /// Starts (or turns) a glide from the part in view now to where the photo rests with this
    /// box and scroll. A glide already running goes on from where it is, at once: several
    /// steps in a row are one movement, not a queue.
    fn glide_to(
        &mut self,
        page: layout::PageBox,
        scroll: (f64, f64),
        goal: f32,
        fit: bool,
        about: ((f64, f64), (f64, f64)),
        cx: &mut Context<Self>,
    ) {
        let (Some(native), Some(from)) = (self.photo_native_size(), self.photo_view_now()) else { return };
        let viewport = self.photo_viewport();
        let to = view_rect(native, viewport, page, scroll);
        let px = f64::from(viewport.0) / to[2].min(from[2]);
        let still = (0..4).all(|i| ((from[i] - to[i]) * px).abs() < 0.01);
        trace::zoom(|| format!("glide to {goal:.5} from {:.5}{}", f64::from(viewport.0) / from[2], if still { " (there)" } else { "" }));
        self.t.target = None;
        // (one running goes on at its speed; a touchpad's zooming stops where the fingers left it)
        let (vel, clock) = match self.zoom_glide.take() {
            Some(g) if g.direct.is_none() && g.viewport == viewport => (g.vel, g.clock),
            _ => ([0.; 4], GlideClock::new()),
        };
        let still = still && vel.iter().all(|v| (v * px).abs() < REST_SPEED);
        self.zoom_glide = Some(ZoomGlide { vel, to, now: from, goal, scroll, fit, clock, viewport, about, direct: None });
        if still {
            self.finish_glide();
        }
        cx.notify();
    }

    /// Ends a glide at once, where it was going (something else moves the photo now).
    pub(super) fn finish_glide(&mut self) {
        let Some(g) = self.zoom_glide.take() else { return };
        // (a touchpad's zooming has set its zoom and place already)
        if g.direct.is_some() {
            return;
        }
        let Some(p) = self.t.photo.as_mut() else { return };
        self.t.target = None;
        self.t.anchor = None;
        if g.fit {
            p.clean_zoom = None;
            self.t.fit = Fit::Page;
            self.t.scroll = (0., 0.);
        } else {
            if self.clean {
                p.clean_zoom = Some(g.goal);
            }
            self.t.fit = Fit::Free;
            self.t.scroll = g.scroll;
        }
        self.t.zoom = g.goal;
        // (laid out as it lands, for whatever moves the photo next before a frame is drawn)
        if let Some(native) = self.photo_native_size() {
            let tight = self.clean && self.paper_window.is_some();
            let (key, page, total) = self.photo_layout(native, g.viewport, g.goal, tight);
            self.t.layout = Some((key, Rc::new(Layout { pages: vec![page], width: total.0, height: total.1 })));
        }
    }

    /// Moves a gliding zoom on by this frame. Only the picture's place and size change: it is
    /// drawn from what the GPU already holds.
    pub(super) fn step_zoom_glide(&mut self, window: &mut Window) {
        let (Some(native), viewport) = (self.photo_native_size(), self.photo_viewport()) else {
            self.zoom_glide = None;
            return;
        };
        let Some(g) = self.zoom_glide.as_mut() else { return };
        if g.viewport != viewport {
            // (the window changed under it: it lands, and the new size is laid out)
            self.finish_glide();
            return;
        }
        if let Some(moved) = g.direct {
            if moved.elapsed() >= DIRECT_REST {
                self.zoom_glide = None;
                trace::zoom(|| "touchpad zoom at rest".into());
            } else {
                window.request_animation_frame();
            }
            return;
        }
        let dt = g.clock.tick();
        // (screen pixels to the photo's)
        let px = f64::from(viewport.0) / g.to[2];
        let mut rest = true;
        for i in 0..4 {
            let (e, v) = spring(g.now[i] - g.to[i], g.vel[i], dt);
            g.now[i] = g.to[i] + e;
            g.vel[i] = v;
            rest &= at_rest(e * px, v * px);
        }
        if rest {
            trace::zoom(|| format!("glide ends {:.5}", g.goal));
            self.finish_glide();
            return;
        }
        let now = g.now;
        trace::zoom(|| format!("glide zoom {:.5}", f64::from(viewport.0) / now[2]));
        window.request_animation_frame();
        self.follow_view(native, viewport, now);
    }

    /// Sets the zoom and scroll that go with a part in view, for everything but the painting
    /// (the size shown, the pointer's place on the photo, where a drag starts from).
    fn follow_view(&mut self, native: (f32, f32), viewport: (i32, i32), r: [f64; 4]) {
        let zoom = ((f64::from(viewport.0) / r[2]) as f32).clamp(0.0001, 16.0);
        let page = photo_box(native, viewport, zoom);
        let scroll = |left: f64, x: i32, w: i32, native: f32, view: i32| {
            (left * f64::from(w) / f64::from(native) + f64::from(x)).clamp(0.0, f64::from((w - view).max(0)))
        };
        self.t.scroll = (scroll(r[0], page.x, page.w, native.0, viewport.0), scroll(r[1], page.y, page.h, native.1, viewport.1));
        self.t.zoom = zoom;
        self.t.fit = Fit::Free;
        self.t.target = None;
        self.t.anchor = None;
        if self.clean && let Some(p) = self.t.photo.as_mut() {
            p.clean_zoom = Some(zoom);
        }
    }

    /// A step of zoom (keys, buttons, a double click, a notch of a mouse's wheel): the photo
    /// glides there, the point `at` (or the middle) staying where it is.
    pub(super) fn photo_zoom(&mut self, zoom: f32, at: Option<(f64, f64)>, cx: &mut Context<Self>) {
        let zoom = zoom.clamp(0.0001, 16.0);
        if self.glides() && let (Some(native), Some(now)) = (self.photo_native_size(), self.photo_view_now()) {
            let viewport = self.photo_viewport();
            let (vw, vh) = (f64::from(viewport.0), f64::from(viewport.1));
            let at = at.unwrap_or((vw / 2., vh / 2.));
            let kept = self.zoom_glide.as_ref().filter(|g| g.direct.is_none() && !g.fit).map(|g| g.about);
            let focus = match kept {
                Some((was, focus)) if (was.0 - at.0).abs() < 1.0 && (was.1 - at.1).abs() < 1.0 => focus,
                _ => (
                    (now[0] + at.0 / vw * now[2]) / f64::from(native.0),
                    (now[1] + at.1 / vh * now[3]) / f64::from(native.1),
                ),
            };
            let (page, scroll) = settle(native, viewport, zoom, focus, at);
            self.glide_to(page, scroll, zoom, false, (at, focus), cx);
            return;
        }
        self.zoom_glide = None;
        let Some((_, l)) = &self.t.layout else { return };
        let (vw, vh) = self.view_dev();
        let (ax, ay) = at.unwrap_or((vw / 2., vh / 2.));
        self.t.anchor = Anchor::at(l, self.t.scroll, ax, ay);
        // clean view, as for a PDF: the window grows and shrinks with the photo while it fits on
        // the screen; past that the window stays at its largest and the photo zooms inside it
        if self.clean && !self.clean_zone {
            if let Some(fits) = self.photo_fits_window(zoom) {
                if self.zoom_paper(Some(zoom), cx) && fits {
                    self.t.photo.as_mut().unwrap().clean_zoom = None;
                    self.t.fit = Fit::Free;
                    self.t.zoom = zoom;
                    self.t.target = None;
                    cx.notify();
                    return;
                }
            }
        }
        if self.clean {
            self.t.photo.as_mut().unwrap().clean_zoom = Some(zoom);
        }
        self.t.fit = Fit::Free;
        self.t.zoom = zoom;
        self.t.target = None;
        cx.notify();
    }

    /// A touchpad's zooming (or a wheel that turns freely): the photo follows at once by
    /// `factor`, the point `at` staying under the pointer. No glide and no smoothing; the photo
    /// sits where the fingers put it to a fraction of a pixel until they have rested.
    pub(super) fn photo_zoom_by(&mut self, factor: f32, at: (f64, f64), cx: &mut Context<Self>) {
        let (true, Some(native), Some(now)) = (self.glides(), self.photo_native_size(), self.photo_view_now()) else {
            self.photo_zoom(self.t.zoom * factor, Some(at), cx);
            return;
        };
        let viewport = self.photo_viewport();
        let (vw, vh) = (f64::from(viewport.0), f64::from(viewport.1));
        let zoom = ((vw / now[2]) as f32 * factor).clamp(0.0001, 16.0);
        let (w, h) = (vw / f64::from(zoom), vh / f64::from(zoom));
        // (held in the pane as at rest: in its middle where smaller, no gap at an edge where larger)
        let hold = |from: f64, was: f64, at: f64, size: f64, native: f32| {
            let native = f64::from(native);
            if native <= size { (native - size) / 2. } else { (from + at * was - at * size).clamp(0., native - size) }
        };
        let r = [hold(now[0], now[2], at.0 / vw, w, native.0), hold(now[1], now[3], at.1 / vh, h, native.1), w, h];
        trace::zoom(|| format!("touchpad zoom {zoom:.5}"));
        self.zoom_glide = Some(ZoomGlide {
            vel: [0.; 4],
            to: r,
            now: r,
            goal: zoom,
            scroll: (0., 0.),
            fit: false,
            clock: GlideClock::new(),
            viewport,
            about: (at, (0., 0.)),
            direct: Some(Instant::now()),
        });
        self.follow_view(native, viewport, r);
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
            let viewport = self.photo_viewport();
            let fit = fit_zoom(native, viewport);
            self.glide_to(photo_box(native, viewport, fit), (0., 0.), fit, true, ((0., 0.), (0., 0.)), cx);
            return;
        }
        self.photo_fit_now(cx);
    }

    fn photo_fit_now(&mut self, cx: &mut Context<Self>) {
        self.zoom_glide = None;
        self.t.photo.as_mut().unwrap().clean_zoom = None;
        self.t.fit = Fit::Page;
        self.t.scroll = (0., 0.);
        self.t.target = None;
        self.t.anchor = None;
        if self.clean && !self.clean_zone {
            self.zoom_paper(None, cx);
        }
        cx.notify();
    }

    pub(super) fn photo_rotate(&mut self, by: i8, cx: &mut Context<Self>) {
        if !self.photo_ready() { return; }
        // (a glide lands first: the turn is about the middle of where it was going)
        let view = self.zoom_glide.as_ref().map(|g| g.to).or_else(|| self.photo_view_now());
        self.finish_glide();
        let (vw, vh) = self.view_dev();
        if let (Some(r), Some(native)) = (view, self.photo_native_size()) {
            let middle = (((r[0] + r[2] / 2.) / f64::from(native.0)) as f32, ((r[1] + r[3] / 2.) / f64::from(native.1)) as f32);
            let pos = rot_point(by.rem_euclid(4) as u8, middle);
            self.t.anchor = Some(Anchor { page: 0, fx: f64::from(pos.0), fy: f64::from(pos.1), view_x: vw / 2., view_y: vh / 2. });
        }
        self.t.rot = (self.t.rot as i8 + by).rem_euclid(4) as u8;
        self.show_rotation_action(cx);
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
            self.finish_page_glide();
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
        match self.next_stop(direction) {
            Some((_, true)) => self.set_fit(Fit::Page, cx),
            Some((z, false)) => self.zoom_to(z, None, cx),
            // (no stop further that way: nothing changes, and a fit stays a fit)
            None => {}
        }
    }

    /// Where − (`direction` < 0) or + would take the zoom: the stop and whether it is the fit;
    /// `None` when there is no stop further that way (the buttons show it).
    pub(super) fn next_stop(&self, direction: i32) -> Option<(f32, bool)> {
        let goal = self.zoom_goal();
        let (z, is_fit) = layout::ladder_step(goal, direction, self.fit_level());
        (is_fit || (z - goal).abs() > goal * 0.005).then_some((z, is_fit))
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
                let arrow_tile = t.hover_tile(false, true);
                let button = div()
                    .id(edge)
                    .occlude()
                    .relative()
                    .size(px(36.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(t.pill)
                    .border_1()
                    .border_color(t.stroke2)
                    .opacity(0.)
                    .group_hover(edge, |s| s.opacity(1.))
                    .hover(|s| s.opacity(1.))
                    .cursor(CursorStyle::PointingHand)
                    // (the glowing tile inside the round button, its arrow in the tile's ink: D21)
                    .child(
                        div().absolute().inset_0().rounded_full().group(crate::theme::TILE_GROUP).flex().items_center().justify_center()
                            .hover(move |s| arrow_tile.on(s))
                            .child(icon(name, 19., t.text)),
                    )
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

    pub(super) fn photo_error(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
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
                // (D23: the failure in red with the warning sign, the reason below it)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .font_family(DISPLAY_FONT)
                        .text_size(px(20.))
                        .text_color(t.err)
                        .child(icon("warn", 20., t.err))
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
                // what to do next (section 14): another copy, or another file
                .child(div().mt(px(4.)).max_w(px(430.)).text_center().text_size(px(13.)).text_color(t.text2)
                    .child("Try another copy of it, or open a different file."))
                .child(div().mt(px(16.)).child(self.primary_button("photo-open-other", "Open a file", t, cx)))
                .into_any_element(),
        )
    }

    pub(super) fn photo_sheet_list(
        &mut self,
        flown: bool,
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
        let rows = Rc::new(std::cell::RefCell::new(Vec::new()));
        let collected = rows.clone();
        let id = self.t.doc_id;
        let edge = (width * scale).ceil().clamp(48., 256.) as u32;
        let reader = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = reader.update(cx, |r, _| {
                if r.t.doc_id != id || !r.sidebar_pref().enabled || r.t.side.t == 0.0
                    || (r.flown_out() || r.sidebar_docked()) != flown {
                    return;
                }
                let (Some(photo), Some(worker)) = (&mut r.t.photo, &r.photo_worker) else { return };
                let visible = std::mem::take(&mut *collected.borrow_mut());
                if let Some(paths) = photo.thumbs.requests(&photo.folder, visible, edge, &mut r.to_drop) {
                    worker.thumbnails(id, paths, edge);
                }
            });
        });
        uniform_list(
            "folder-sheets",
            p.folder.len(),
            cx.processor(move |r, range: std::ops::Range<usize>, _, cx| {
                rows.borrow_mut().extend(range.clone());
                r.photo_sheet_rows(range, width, &theme, cx)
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
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(p) = &mut self.t.photo else {
            return vec![];
        };
        let range = range.start.min(p.folder.len())..range.end.min(p.folder.len());
        // (9 px between photos: room for the plate, 4 beyond the photo, DESIGN-NOTES)
        let row_h = width.min(93.) + 9.;
        let mut rows = Vec::with_capacity(range.len());
        for i in range {
            let path = &p.folder[i];
            let image = p.thumbs.get(path);
            let (w, h) = image.as_ref().map_or((width * 0.75, row_h * 0.68), |im| {
                let s = im.size(0);
                let scale =
                    (width / s.width.0.max(1) as f32).min((row_h - 9.) / s.height.0.max(1) as f32);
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
                .cursor(CursorStyle::PointingHand)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |r, _: &ClickEvent, _, cx| r.go_photo(i, cx)));
            // the photo shown in the family's ring of a chosen thing (2 px of `lit`, a gap inside):
            // a plate alone was lost against photos of its own tone, and there is no number here
            // to mark it; the one under the pointer on the hover tile
            let (lit, ring) = (t.hover_tile(false, true), t.lit);
            let plate = div()
                .p(px(2.))
                .border_2()
                .border_color(gpui::transparent_black())
                .rounded(px(crate::theme::tokens::radius::CONTROL))
                .when(current, |d| d.border_color(ring))
                .when(!current, |d| d.hover(move |s| lit.on(s)))
                .child(tile);
            rows.push(
                div()
                    .w_full()
                    .h(px(row_h))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(plate)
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
    fn a_glide_moves_the_part_in_view_evenly_and_keeps_the_point_zoomed_about() {
        let (native, vp) = ((5400., 3600.), (1600, 1066));
        // from half size, scrolled into the photo, to actual size about a point off the middle
        let start = photo_box(native, vp, 0.5);
        let from = view_rect(native, vp, start, (400., 300.));
        let at = (500., 355.);
        let focus = ((from[0] + at.0 / 1600. * from[2]) / 5400., (from[1] + at.1 / 1066. * from[3]) / 3600.);
        let (page, scroll) = settle(native, vp, 1.0, focus, at);
        let to = view_rect(native, vp, page, scroll);
        for step in 0..=10 {
            let k = f64::from(step) / 10.;
            let now: [f64; 4] = std::array::from_fn(|i| from[i] + (to[i] - from[i]) * k);
            // the photo's point under the pointer has not moved (the rest is on whole pixels:
            // within half of one)
            let r = paint_rect(native, vp, now);
            let x = f64::from(r[0]) + focus.0 * f64::from(r[2]);
            let y = f64::from(r[1]) + focus.1 * f64::from(r[3]);
            assert!((x - at.0).abs() <= 0.51 && (y - at.1).abs() <= 0.51, "step {step}: {x} {y}");
            // what is in view shrinks evenly: so 1 / zoom does, not the zoom
            let zoom = 1600. / now[2];
            assert!((1. / zoom - (2. + (1. - 2.) * k)).abs() < 1e-3, "step {step}: zoom {zoom}");
        }
        // it lands exactly where the photo rests: its box, on whole pixels
        let r = paint_rect(native, vp, to);
        assert_eq!(r.map(f32::round), [(page.x as f64 - scroll.0) as f32, (page.y as f64 - scroll.1) as f32, 5400., 3600.]);
        assert!((0..4).all(|i| (r[i] - r[i].round()).abs() < 1e-3));
    }

    #[test]
    fn a_photo_smaller_than_the_pane_rests_in_its_middle_whatever_the_point() {
        let (native, vp) = ((800., 600.), (1600, 1066));
        let (page, scroll) = settle(native, vp, 1.5, (0.1, 0.9), (1500., 40.));
        assert_eq!((page.x, page.y, page.w, page.h), (200, 83, 1200, 900));
        assert_eq!(scroll, (0., 0.));
        let r = paint_rect(native, vp, view_rect(native, vp, page, scroll));
        assert_eq!(r.map(f32::round), [200., 83., 1200., 900.]);
        // larger than the pane: no gap at an edge, however far out the point
        let (page, scroll) = settle(native, vp, 4.0, (0.0, 1.0), (1500., 40.));
        assert_eq!(scroll, (0., f64::from(page.h - 1066)));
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
