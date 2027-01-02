//! A tab transition uses the old pane's already resident tiles and photo preview.
//! Nothing is read back from the desktop or the GPU. The signs, find field and
//! input handlers are outside this layer and belong to the new tab immediately.
use super::*;
use crate::one_app::{TAB_MS, motion_enabled};
use under::Region;

#[derive(Default)]
pub(super) struct Fade {
    // A second source only during an interruption. Never build a chain of old tabs.
    sources: Vec<(Rc<Region>, f32)>,
    pending: Option<Instant>,
    started: Option<Instant>,
    animate: bool,
}

impl Fade {
    pub fn begin(&mut self, under: &mut under::Under) {
        if under.regions.len() > 1 {
            self.sources.clear();
            return;
        }
        let now = Instant::now();
        if let Some(old) = under.regions.pop().filter(|r| !r.layers.is_empty()) {
            self.capture(old, now);
        } else {
            // Leave a welcome tab or interrupt a load before a new image exists.
            // Do not flash the discarded document at full opacity.
            let alpha = self.alpha(now);
            for (_, a) in &mut self.sources {
                *a *= alpha;
            }
        }
        self.animate = motion_enabled();
        self.pending = Some(now);
        self.started = None;
    }

    fn capture(&mut self, old: Region, now: Instant) {
        // Preserve the composition at the instant of interruption.
        let alpha = self.alpha(now);
        let mut above = self.sources.pop();
        if !self.sources.is_empty() && above.as_ref().is_some_and(|(_, a)| *a * alpha < 0.5) {
            above = self.sources.pop();
        }
        self.sources.clear();
        self.sources.push((Rc::new(old), 1.));
        if let Some((frame, a)) = above.filter(|(_, a)| a * alpha > 0.01) {
            self.sources.push((frame, a * alpha));
        }
    }

    fn alpha(&self, now: Instant) -> f32 {
        let Some(start) = self.started else { return 1. };
        let t = (now.saturating_duration_since(start).as_secs_f32() * 1000. / TAB_MS as f32).min(1.);
        1. - t * t * (3. - 2. * t)
    }

    /// A cold tab can need several frames for its tiles. Keep the last usable
    /// picture for that short gap, even with animations off, but never hide an
    /// error, password dialog or the loading state of a slow file indefinitely.
    fn advance(&mut self, now: Instant, ready: bool, valid: bool) -> bool {
        if self.sources.is_empty() {
            return false;
        }
        if valid {
            if !ready
                && self
                    .pending
                    .is_some_and(|t| now.duration_since(t) < Duration::from_millis(200))
            {
                return true;
            }
            self.pending = None;
            self.started.get_or_insert(now);
            if self.animate && self.alpha(now) > 0. {
                return true;
            }
        }
        self.sources.clear();
        false
    }

    pub fn retains(&self, image: &Arc<RenderImage>) -> bool {
        self.sources
            .iter()
            .any(|(r, _)| r.layers.iter().any(|l| Arc::ptr_eq(&l.image, image)))
    }

    pub fn overlay(&self, scale: f32, ground: Hsla) -> Option<Div> {
        if self.sources.is_empty() {
            return None;
        }
        // Leave through the bare sheet. The outgoing bitmap stays opaque
        // until it disappears completely under the neutral surface.
        let elapsed = self.started.map_or(0., |at| at.elapsed().as_secs_f32() * 1000. / TAB_MS as f32);
        let entering = elapsed >= 0.36;
        let t = if entering { ((1. - elapsed) / 0.64).max(0.) } else { elapsed / 0.36 };
        let matte = div().absolute().inset_0().bg(with_alpha(ground, t * t * (3. - 2. * t)));
        if entering { return Some(matte); }
        let mut view = div().absolute().inset_0();
        for (source, amount) in &self.sources {
            // Keep the *departing* pane's origin, even if a sidebar is sliding
            // on the other tab. Old tile coordinates are local to that pane.
            let [left, top, width, height] = source.frame.map(|v| px(v / scale));
            let source = source.clone();
            let image = canvas(
                |_, _, _| (),
                move |bounds, _, window, _| paint(&source, bounds, scale, window),
            )
            .size_full();
            view = view.child(
                div()
                    .absolute()
                    .left(left)
                    .top(top)
                    .w(width)
                    .h(height)
                    .opacity(*amount)
                    .child(image),
            );
        }
        Some(view.child(matte))
    }
}

impl Reader {
    pub(super) fn tab_frame(&mut self, visible: VisibleTiles, window: &mut Window) {
        if self.presentation_held || self.chrome.fade.sources.is_empty() {
            return;
        }
        let valid = self.split.is_none()
            && self.document_sheet()
            && !self.clean_controls_blocked()
            && self.t.error.is_none()
            && self.t.photo.as_ref().is_none_or(|p| p.error.is_none());
        let welcome = self.t.opening.is_none() && self.t.doc.is_none() && self.t.photo.is_none();
        if self
            .chrome
            .fade
            .advance(Instant::now(), welcome || visible != VisibleTiles::Pending, valid)
            || !self.to_drop.is_empty()
        {
            // The last frame also retires textures whose tab was closed during the fade.
            window.request_animation_frame();
        }
    }
}

// GPUI multiplies each primitive by the parent opacity. Draw the matte only
// around the pictures: fading two overlapping full-window fills bleaches text.
fn margins(w: f32, h: f32, boxes: &[[f32; 4]], mut fill: impl FnMut([f32; 4])) {
    let mut cursor = 0f32;
    for &[x, y, width, height] in boxes {
        let top = y.clamp(cursor, h);
        let bottom = (y + height).clamp(top, h);
        if bottom <= top {
            continue;
        }
        let left = x.clamp(0., w);
        let right = (x + width).clamp(left, w);
        if top > cursor {
            fill([0., cursor, w, top - cursor]);
        }
        if left > 0. {
            fill([0., top, left, bottom - top]);
        }
        if right < w {
            fill([right, top, w - right, bottom - top]);
        }
        cursor = bottom;
    }
    if cursor < h {
        fill([0., cursor, w, h - cursor]);
    }
}

fn paint(source: &Region, bounds: Bounds<Pixels>, scale: f32, window: &mut Window) {
    let o = bounds.origin;
    let rect = |[x, y, w, h]: [f32; 4]| {
        Bounds::new(
            point(o.x + px(x / scale), o.y + px(y / scale)),
            size(px(w / scale), px(h / scale)),
        )
    };
    let photo = source.pages.is_empty();
    let boxes = if photo {
        let Some(first) = source.layers.first() else { return };
        std::slice::from_ref(&first.rect)
    } else {
        source.pages.as_slice()
    };
    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
        margins(source.frame[2], source.frame[3], boxes, |area| {
            window.paint_quad(gpui::fill(rect(area), gpui::rgb(source.ground)));
        });
        for layer in &source.layers {
            if photo {
                let _ = window.paint_photo(rect(layer.rect), layer.image.clone(), layer.turns, true);
            } else {
                let _ = window.paint_image(rect(layer.rect), Corners::default(), layer.image.clone(), 0, false);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame() -> Region {
        Region {
            frame: [0., 0., 12., 12.],
            ground: 0,
            paper: 0xffffff,
            pages: vec![],
            layers: vec![under::Layer {
                rect: [1., 1., 10., 10.],
                turns: 0,
                image: Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(
                    image::RgbaImage::new(1, 1)
                )])),
            }],
        }
    }

    #[test]
    fn interruption_is_continuous_and_releases_images_after_the_last_frame() {
        let start = Instant::now();
        let mut fade = Fade {
            animate: true,
            ..Fade::default()
        };
        let image = frame();
        let first = image.layers[0].image.clone();
        fade.capture(image, start);
        assert!(fade.advance(start, true, true));
        let half = start + Duration::from_millis(u64::from(TAB_MS) / 2);
        fade.capture(frame(), half);
        assert_eq!(fade.sources.len(), 2);
        assert!(fade.retains(&first));
        assert!((fade.sources[1].1 - 0.5).abs() < 0.01);
        fade.started = None;
        assert!(fade.advance(half, true, true));
        assert!(!fade.advance(half + Duration::from_millis(TAB_MS.into()), true, true));
        assert!(!fade.retains(&first));
    }

    #[test]
    fn rapid_switches_keep_only_two_departing_images() {
        let mut fade = Fade {
            animate: true,
            ..Fade::default()
        };
        let now = Instant::now();
        for i in 0..40 {
            let time = now + Duration::from_millis(i * 20);
            fade.capture(frame(), time);
            fade.started = Some(time);
            assert!(fade.sources.len() <= 2);
        }
        let images = fade
            .sources
            .iter()
            .map(|(old, _)| Arc::downgrade(&old.layers[0].image))
            .collect::<Vec<_>>();
        assert!(!fade.advance(now + Duration::from_secs(1), true, true));
        assert!(images.iter().all(|image| image.upgrade().is_none()));
    }

    #[test]
    fn no_motion_holds_for_missing_tiles_only_and_never_covers_a_dialog() {
        let start = Instant::now();
        for (ready, valid, ms) in [(true, true, 30), (false, false, 30), (false, true, 210)] {
            let mut fade = Fade {
                pending: Some(start),
                ..Fade::default()
            };
            fade.capture(frame(), start);
            assert!(fade.advance(start, false, true));
            assert!(!fade.advance(start + Duration::from_millis(ms), ready, valid));
        }
    }

    #[test]
    fn background_meets_paper_without_a_second_layer_of_opacity() {
        let mut pixels = [[0; 6]; 7];
        let mut add = |[x, y, w, h]: [f32; 4]| {
            for row in &mut pixels[y as usize..(y + h) as usize] {
                for pixel in &mut row[x as usize..(x + w) as usize] {
                    *pixel += 1;
                }
            }
        };
        margins(6., 7., &[[1., -2., 4., 4.], [-1., 3., 5., 6.]], &mut add);
        add([1., 0., 4., 2.]);
        add([0., 3., 4., 4.]);
        assert_eq!(pixels, [[1; 6]; 7]);
    }
}
