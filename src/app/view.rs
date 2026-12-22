//! Scrolling and zooming a document.

use super::*;

/// The wheel's or a touchpad's zooming counts as over this long after its last move (its tiles
/// are asked for then), as Skyshot's pins.
const PINCH_REST: Duration = Duration::from_millis(120);

impl Reader {
    pub(super) fn view_dev(&self) -> (f64, f64) {
        ((self.view.0 * self.scale).round() as f64, (self.view.1 * self.scale).round() as f64)
    }

    pub(super) fn current_page(&self) -> usize {
        match &self.t.layout {
            Some((_, l)) => l.shown(self.t.scroll.1, f64::from(self.margin_top() * self.scale), self.view_dev().1),
            // (not laid out yet: the page it opens at)
            None => self.t.restore.map_or(0, |(page, _)| page),
        }
    }

    pub(super) fn scroll_limit(&self, l: &Layout, vh: f64) -> f64 {
        if self.clean && self.t.photo.is_none() && !self.clean_zone && self.clean_work_height > 0 {
            l.paper_scroll_limit(self.clean_work_height)
        } else {
            l.max_scroll(0, vh as i32).1
        }
    }

    pub(super) fn clamp(&self, s: (f64, f64)) -> (f64, f64) {
        let Some((_, l)) = &self.t.layout else { return (0.0, 0.0) };
        let (vw, vh) = self.view_dev();
        let mx = (f64::from(l.width) - vw).max(0.0);
        let my = self.scroll_limit(l, vh);
        let (top, bottom) = if self.clean { self.clean_padding } else { (0, 0) };
        (s.0.clamp(0.0, mx), s.1.clamp(-f64::from(top), my + f64::from(bottom)))
    }

    /// Scroll by (dx, dy) device pixels; `smooth` glides there (wheel notches, keys).
    pub(super) fn scroll_by(&mut self, dx: f64, dy: f64, smooth: bool, cx: &mut Context<Self>) {
        // (a zoom still gliding lands first: the scroll is from where the pages will be)
        self.finish_page_glide();
        let from = if smooth { self.t.target.unwrap_or(self.t.scroll) } else { self.t.scroll };
        self.scroll_to((from.0 + dx, from.1 + dy), smooth, cx);
    }

    pub(super) fn scroll_to(&mut self, to: (f64, f64), smooth: bool, cx: &mut Context<Self>) {
        let to = self.clamp(to);
        if !smooth && to != self.t.scroll {
            self.show_clean_scroll(Instant::now(), cx);
        }
        if smooth {
            self.t.target = Some(to);
        } else {
            self.t.target = None;
            self.t.scroll = to;
        }
        cx.notify();
    }

    /// A step of zoom (keys, buttons): the pages glide there,
    /// the point `at` (or the middle) keeping its place.
    pub(super) fn zoom_to(&mut self, zoom: f32, at: Option<(f64, f64)>, cx: &mut Context<Self>) {
        if self.t.photo.is_some() { self.photo_zoom(zoom, at, cx); return }
        if self.clean && self.zoom_paper(Some(zoom), cx) { return }
        let Some(anchor) = self.zoom_anchor(at) else { return };
        self.glide_page(zoom.clamp(layout::MIN_ZOOM, self.zoom_cap()), anchor, Fit::Free, cx);
    }

    /// The wheel or a touchpad with Ctrl: the pages follow at once,
    /// scaled as they are; they are drawn anew once the fingers have rested.
    pub(super) fn zoom_by(&mut self, factor: f32, at: (f64, f64), cx: &mut Context<Self>) {
        if self.clean && self.zoom_paper(Some(self.t.zoom * factor), cx) { return }
        let Some(anchor) = self.zoom_anchor(Some(at)) else { return };
        self.page_glide = None;
        self.t.anchor = Some(anchor);
        self.t.zoom = (self.t.zoom * factor).clamp(layout::MIN_ZOOM, self.zoom_cap());
        self.t.fit = Fit::Free;
        let now = Instant::now();
        self.tiles_wait = Some(now + PINCH_REST);
        self.tiles_hold = Some(now + PINCH_REST + TILES_HOLD);
        cx.notify();
    }

    /// The point a zoom keeps in place: under `at` (or the middle of the view). A glide turned
    /// about the same place keeps to its point, so a run of steps does not creep.
    fn zoom_anchor(&mut self, at: Option<(f64, f64)>) -> Option<Anchor> {
        let (_, l) = self.t.layout.as_ref()?;
        let (vw, vh) = self.view_dev();
        let (ax, ay) = at.unwrap_or((vw / 2.0, vh / 2.0));
        let base = self.t.target.take().unwrap_or(self.t.scroll);
        self.t.scroll = base;
        let kept = self.page_glide.as_ref().map(|g| g.anchor).filter(|a| (a.view_x - ax).abs() < 1.0 && (a.view_y - ay).abs() < 1.0);
        kept.or_else(|| Anchor::at(l, base, ax, ay))
    }

    /// The largest zoom this document's length allows.
    fn zoom_cap(&self) -> f32 {
        let turned = self.t.rot % 2 == 1;
        self.t.doc.as_ref().map_or(layout::MAX_ZOOM, |doc| {
            layout::max_zoom_for(if turned { doc.wide_sum } else { doc.tall }, doc.pages.len(), self.scale)
        })
    }

    /// The zoom a fit comes to in this view, for the page shown (or the one being gone to).
    pub(super) fn fit_zoom_of(&self, fit: Fit) -> Option<f32> {
        let doc = self.t.doc.as_ref()?;
        let shown = match (&self.t.layout, self.t.target) {
            (Some((_, l)), Some(t)) => l.shown(t.1, f64::from(self.margin_top() * self.scale), self.view_dev().1),
            _ => self.current_page(),
        };
        let turned = self.t.rot % 2 == 1;
        let page = *doc.pages.get(shown.min(doc.pages.len().checked_sub(1)?))?;
        let page = if turned { (page.1, page.0) } else { page };
        let (vw, vh) = self.view;
        let zoom = match fit {
            Fit::Width => layout::fit_width(&[(if turned { doc.tallest } else { doc.widest }, 1.0)], vw),
            Fit::Page => layout::fit_page(page, vw, vh),
            Fit::Free => self.t.zoom,
        };
        Some(zoom.min(self.zoom_cap()))
    }

    pub(super) fn set_fit(&mut self, fit: Fit, cx: &mut Context<Self>) {
        if self.t.photo.is_some() { self.photo_fit(cx); return }
        if self.clean && self.zoom_paper(if fit == Fit::Page { None } else { Some(self.t.zoom) }, cx) { return }
        // keep the page in view, its top at the top of the window
        let anchor = self.t.layout.is_some().then(|| Anchor {
            page: self.current_page(),
            fx: 0.5,
            fy: 0.0,
            view_x: self.view_dev().0 / 2.0,
            view_y: (self.margin_top() * self.scale) as f64,
        });
        self.t.target = None;
        match (anchor, self.fit_zoom_of(fit)) {
            (Some(anchor), Some(zoom)) if !self.clean => self.glide_page(zoom, anchor, fit, cx),
            _ => {
                self.page_glide = None;
                self.t.anchor = anchor;
                self.t.fit = fit;
                cx.notify();
            }
        }
    }

    /// Starts (or turns) a PDF's glide to `zoom`, ending in `fit`. One already running goes on
    /// from where it is: several steps in a row are one movement.
    fn glide_page(&mut self, zoom: f32, anchor: Anchor, fit: Fit, cx: &mut Context<Self>) {
        let from = self.t.zoom;
        self.t.target = None;
        trace::zoom(|| format!("pages glide to {zoom:.5} from {from:.5}"));
        if self.clean || (zoom / from.max(0.0001) - 1.0).abs() < 0.001 {
            // (there already: only the fit, and the page's place, may change; and no glide
            // in clean view)
            self.page_glide = None;
            self.t.zoom = zoom;
            self.t.fit = fit;
            self.t.anchor = Some(anchor);
        } else {
            // (one running goes on at its speed)
            let (vel, clock) = match self.page_glide.take() {
                Some(g) if g.doc == self.t.doc_id && g.view == self.view => (g.vel, g.clock),
                _ => (0.0, photos::GlideClock::new()),
            };
            self.page_glide = Some(PageGlide {
                doc: self.t.doc_id,
                now: 1.0 / f64::from(from.max(0.0001)),
                vel,
                to: zoom,
                anchor,
                fit,
                clock,
                view: self.view,
                rest: None,
            });
            self.t.fit = Fit::Free;
            self.tiles_wait = None;
            self.tiles_hold = Some(Instant::now() + Duration::from_secs_f32(photos::GLIDE) + TILES_HOLD);
        }
        cx.notify();
    }

    /// Ends a PDF's glide at once, where it was going (something else moves the pages now).
    pub(super) fn finish_page_glide(&mut self) {
        let Some(g) = self.page_glide.take() else { return };
        self.t.zoom = g.to;
        self.t.fit = g.fit;
        self.t.target = None;
        match g.rest {
            // (the layout it lands in is there already: what follows starts from its scroll)
            Some((rest, scroll)) if g.doc == self.t.doc_id && g.view == self.view => {
                let key = LayoutKey {
                    doc: g.doc,
                    zoom: g.to.to_bits(),
                    scale: self.scale.to_bits(),
                    view_w: self.view_dev().0 as i32,
                    rot: self.t.rot,
                    tight: false,
                };
                self.t.layout = Some((key, rest));
                self.t.scroll = scroll;
                self.t.anchor = None;
            }
            _ => self.t.anchor = Some(g.anchor),
        }
    }

    /// Moves a PDF's gliding zoom on by this frame (the layout that follows places the pages).
    /// Whether one did.
    pub(super) fn step_page_glide(&mut self, window: &mut Window) -> bool {
        let Some(g) = self.page_glide.as_mut() else { return false };
        if g.doc != self.t.doc_id || self.clean || self.clean_anim.is_some() {
            self.page_glide = None;
            return false;
        }
        // (the window changed under it: it lands at once, and a fit is worked out for the new size)
        let b = 1.0 / f64::from(g.to.max(0.0001));
        let last = g.view != self.view || {
            let (e, v) = photos::spring(g.now - b, g.vel, g.clock.tick());
            g.now = b + e;
            g.vel = v;
            // (how far off and how fast, in screen pixels across the view)
            let px = f64::from(self.view.0 * self.scale) / b;
            photos::at_rest(e * px, v * px)
        };
        self.t.anchor = Some(g.anchor);
        self.t.target = None;
        if last {
            trace::zoom(|| format!("pages glide ends {:.5}", g.to));
            self.t.zoom = g.to;
            self.t.fit = g.fit;
            self.page_glide = None;
            return true;
        }
        self.t.zoom = (1.0 / g.now) as f32;
        self.t.fit = Fit::Free;
        trace::zoom(|| format!("pages glide zoom {:.5}", self.t.zoom));
        window.request_animation_frame();
        true
    }

    pub(super) fn page_step(&mut self, dir: i32, cx: &mut Context<Self>) {
        if self.t.photo.is_some() { self.photo_step(dir, cx); return }
        self.finish_page_glide();
        let (_, vh) = self.view_dev();
        let (x, y) = self.t.target.unwrap_or(self.t.scroll);
        let margin = f64::from(self.margin_top() * self.scale);
        // (whole pages: from top to top, or each step would cut them a little further on)
        let (room, each) = if self.clean && !self.clean_zone && self.clean_work_height > 0 {
            (f64::from(self.clean_work_height), true)
        } else if !self.clean && self.t.fit == Fit::Page {
            (f64::INFINITY, true)
        } else {
            (vh, false)
        };
        match self.t.layout.as_ref().and_then(|(_, l)| l.page_stop(y, margin, room, dir, each)) {
            Some(y) => self.scroll_to((x, y), true, cx),
            None => self.scroll_by(0.0, dir as f64 * (vh * 0.9).max(1.0), true, cx),
        }
    }

    pub(super) fn go_to_page(&mut self, page: usize, cx: &mut Context<Self>) {
        self.finish_page_glide();
        let Some((_, l)) = &self.t.layout else { return };
        let Some(p) = l.pages.get(page) else { return };
        let y = p.y as f64 - (self.margin_top() * self.scale) as f64;
        let x = self.t.target.unwrap_or(self.t.scroll).0;
        self.scroll_to((x, y), true, cx);
    }

    pub(super) fn sideways(&mut self, dir: i32, cx: &mut Context<Self>) {
        if self.t.photo.is_some() { self.photo_step(dir, cx); return }
        // (the page shown, not the widest in the document: a wide sheet further on doesn't count)
        let page = self.current_page();
        let wide = self.t.layout.as_ref().and_then(|(_, l)| l.pages.get(page)).is_some_and(|p| f64::from(p.w) > self.view_dev().0);
        if wide {
            self.scroll_by(dir as f64 * (LINE * 2.0 * self.scale) as f64, 0.0, true, cx);
        } else {
            let p = self.current_page() as i64 + dir as i64;
            if p >= 0 {
                self.go_to_page(p as usize, cx);
            }
        }
    }

    /// Glides the scroll position toward its target (frame-rate independent).
    pub(super) fn step_animation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.t.target else {
            self.t.last_step = None;
            return;
        };
        let now = Instant::now();
        if t != self.t.scroll {
            self.show_clean_scroll(now, cx);
        }
        let dt = self.t.last_step.map(|l| (now - l).as_secs_f64()).unwrap_or(1.0 / 60.0).clamp(0.001, 0.05);
        self.t.last_step = Some(now);
        let k = 1.0 - (-dt * 18.0).exp();
        let (dx, dy) = (t.0 - self.t.scroll.0, t.1 - self.t.scroll.1);
        if dx.abs() < 0.5 && dy.abs() < 0.5 {
            self.t.scroll = t;
            self.t.target = None;
            self.t.last_step = None;
        } else {
            self.t.scroll = (self.t.scroll.0 + dx * k, self.t.scroll.1 + dy * k);
            window.request_animation_frame();
        }
    }
}
