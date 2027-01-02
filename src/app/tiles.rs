//! A document's frame: its layout, the drawn tiles it needs and those kept.

use super::*;

/// Rendered tiles kept (CPU copy; the GPU holds the same again): about three screens' worth,
/// within these bounds. Tiles on screen are never dropped.
const TILE_BUDGET_MIN: usize = 24 << 20;
const TILE_BUDGET_MAX: usize = 96 << 20;
/// Tiles handed to the GPU in a frame ahead of being shown (a zoom's new tiles come in
/// together: handing them all over in that one frame would make it a long one).
const WARM_PER_FRAME: usize = 2;
/// A window being sized (a fit following it) counts as at rest this long after its last change.
const RESIZE_REST: Duration = Duration::from_millis(120);

/// The tiles of a page to have ready at a scroll: column, row, the tile's rectangle in the page
/// and whether it is on screen (the others: a quarter of a view to each side, half a view above
/// and below).
fn page_tiles(p: layout::PageBox, (sx, sy): (i32, i32), (vwi, vhi): (i32, i32), is_visible: bool) -> impl Iterator<Item = (i32, i32, (i32, i32, i32, i32), bool)> {
    let ahead = vhi / 2;
    let g = layout::grid(p.w, p.h);
    let cols = |from: i32, to: i32, size: i32, n: i32| ((from / size).clamp(0, n), (to / size + 1).clamp(0, n));
    let (tx0, tx1) = cols(sx - vwi / 4 - p.x, sx + vwi + vwi / 4 - p.x, g.tw.max(1), g.nx);
    let (ty0, ty1) = cols(sy - ahead - p.y, sy + vhi + ahead - p.y, g.th.max(1), g.ny);
    (ty0..ty1).flat_map(move |ty| {
        (tx0..tx1).filter_map(move |tx| {
            let (x, y, w, h) = g.rect(p.w, p.h, tx, ty);
            let (ax, ay) = (p.x + x, p.y + y);
            // only tiles across from the view (deep zoom: not the whole width)
            if ax + w < sx - vwi / 4 || ax > sx + vwi + vwi / 4 {
                return None;
            }
            let on_screen = is_visible && ax + w > sx && ax < sx + vwi && ay + h > sy && ay < sy + vhi;
            if !on_screen && !(ay + h > sy - ahead && ay < sy + vhi + ahead) {
                return None;
            }
            Some((tx, ty, (x, y, w, h), on_screen))
        })
    })
}

/// Map the edges of a cached tile to the resized page. Neighbours share the same rounded edge.
fn preview_rect(k: &TileKey, p: layout::PageBox) -> [i32; 4] {
    let (w, h) = (k.page_w as i32, k.page_h as i32);
    let (x, y, tw, th) = layout::grid(w, h).rect(w, h, k.tx, k.ty);
    let edge = |n: i32, from: i32, to: i32| ((i64::from(n) * i64::from(to) + i64::from(from / 2)) / i64::from(from)) as i32;
    [edge(x, w, p.w), edge(y, h, p.h), edge(x + tw, w, p.w), edge(y + th, h, p.h)]
}

/// A closer intermediate zoom may contain only the first tile. Keep the version that covers
/// the most visible paper until the new sharp tiles arrive. Of two that cover as much: the
/// nearest in size, or with `sharpest` the larger (a zoom's new tiles, once they are all there).
fn paper_preview_size(keys: &[TileKey], p: layout::PageBox, view: [i32; 4], sharpest: bool) -> Option<((u32, u32), bool)> {
    let mut coverage = HashMap::new();
    for k in keys {
        let size = (k.page_w, k.page_h);
        if size == (p.w as u32, p.h as u32) { continue }
        let [x0, y0, x1, y1] = preview_rect(k, p);
        let w = (x1.min(view[2]) - x0.max(view[0])).max(0);
        let h = (y1.min(view[3]) - y0.max(view[1])).max(0);
        *coverage.entry(size).or_insert(0i64) += i64::from(w) * i64::from(h);
    }
    coverage.into_iter().filter(|(_, area)| *area > 0)
        .max_by_key(|&((w, _), area)| (area, std::cmp::Reverse(if sharpest { 0 } else { w.abs_diff(p.w as u32) }), w))
        .map(|(size, area)| {
            let w = (view[2].min(p.w) - view[0].max(0)).max(0);
            let h = (view[3].min(p.h) - view[1].max(0)).max(0);
            (size, area == i64::from(w) * i64::from(h))
        })
}

impl Reader {
    /// The tiles to have ready for a layout at a scroll (see `page_tiles`), nearest the middle
    /// of the view first: those not here yet and those to draw again. Those here count as used.
    fn tile_wishes(&mut self, l: &Layout, scroll: (f64, f64), look: u8) -> Vec<(i64, TileReq)> {
        let (vw, vh) = self.view_dev();
        let (sx, sy) = (scroll.0.floor() as i32, scroll.1.floor() as i32);
        let (vwi, vhi) = (vw as i32, vh as i32);
        let ahead = vhi / 2;
        let visible = l.visible(sy, sy + vhi);
        let (cx_, cy_) = (sx + vwi / 2, sy + vhi / 2);
        let mut want = vec![];
        for i in l.visible(sy - ahead, sy + vhi + ahead) {
            let p = l.pages[i];
            for (tx, ty, (x, y, w, h), on_screen) in page_tiles(p, (sx, sy), (vwi, vhi), visible.contains(&i)) {
                let key = TileKey { doc: self.t.doc_id, page: i as u32, page_w: p.w as u32, page_h: p.h as u32, tx, ty, look };
                let dist = ((p.x + x + w / 2 - cx_) as i64).abs() + ((p.y + y + h / 2 - cy_) as i64).abs();
                let prio = if on_screen { dist } else { 1_000_000_000 + dist };
                match self.tiles.get_mut(&key) {
                    Some(t) => {
                        t.used = self.frame;
                        if on_screen && !t.warm && self.warm.len() < WARM_PER_FRAME {
                            t.warm = true;
                            self.warm.push(t.image.clone());
                        }
                        if self.stale.contains(&key) && self.failed.get(&key).is_none_or(|&n| n < 2) {
                            want.push((prio, TileReq { key, x, y, w, h }));
                        }
                    }
                    None if self.failed.get(&key).is_none_or(|&n| n < 2) => want.push((prio, TileReq { key, x, y, w, h })),
                    None => {}
                }
            }
        }
        want
    }

    /// Lays the document out for this frame, works out which tiles are needed, asks the PDF
    /// thread for the missing ones and returns what to paint.
    pub(super) fn prepare(&mut self, window: &mut Window, want_all: &mut Vec<(i64, TileReq)>) -> (Vec<PaintPage>, Option<Bar>, VisibleTiles) {
        if !self.background {
            self.step_zoom_cover(window);
        }
        if self.t.photo.is_some() {
            if !self.background {
                self.step_zoom_glide(window);
            }
            self.prepare_photo(window);
            let ready = self.t.photo.as_ref().is_some_and(|p| p.image.is_some()) && self.t.layout.is_some()
                && (!self.clean || self.paper_window.is_some() || self.paper_unavailable);
            return (vec![], None, if ready { VisibleTiles::Complete } else { VisibleTiles::Pending });
        }
        let live = !self.background;
        let glided = live && self.step_page_glide(window);
        let sized = live && std::mem::replace(&mut self.tiles_view, self.view) != self.view;
        let Some(doc) = &self.t.doc else {
            return (vec![], None, VisibleTiles::Pending);
        };
        let scale = self.scale;
        let (vw, vh) = self.view_dev();
        let current = self.current_page();
        let turned = self.t.rot % 2 == 1;
        let look = self.look();
        // Shell-owned windows zoom inside their fixed bounds.
        let tight = self.clean && !self.clean_zone && self.paper_window.is_some() && !self.background;
        let resizing = tight && self.paper_window.as_ref().is_some_and(|paper| paper.resizing());
        let paper_width = if tight { self.clean_width((vw as i32).max(1)) } else { 0 };
        let page = doc.pages[current.min(doc.pages.len() - 1)];
        let page = if turned { (page.1, page.0) } else { page };
        self.t.zoom = if tight {
            paper_width as f32 / (page.0 * layout::PT_TO_PX * scale)
        } else if let Some(zoom) = self.exit_zoom() {
            zoom
        } else {
            self.fit_zoom_of(self.t.fit).unwrap_or(self.t.zoom)
        };
        // The window can change width on every animation frame while every sheet remains
        // exactly its original size. The screen anchor supplies that frame's translation.
        let mut key = LayoutKey { doc: self.t.doc_id, zoom: if tight { paper_width as u32 } else { self.t.zoom.to_bits() },
            scale: scale.to_bits(), view_w: if tight { paper_width } else { vw as i32 }, rot: self.t.rot, tight };
        // the pages one under another at a zoom (turned, if the view is)
        let column = |zoom: f32| {
            let widest = if turned { doc.tallest } else { doc.widest };
            Rc::new(layout::column(&doc.pages, turned, widest, zoom, scale, vw as i32))
        };
        // Fit page on sheets of different sizes: the page shown has just become another. Where a
        // glide is going decides, so the zoom changes once and the glide still arrives.
        let mut refit = None;
        if let Some((k, old)) = &self.t.layout && !tight && !glided && self.t.fit == Fit::Page
            && self.t.anchor.is_none() && self.clean_anim.is_none()
            && *k != key && (LayoutKey { zoom: key.zoom, ..*k }) == key
        {
            let new = column(self.t.zoom);
            let place = |y: f64| old.refit(&new, y, f64::from(layout::TOP * scale), (vw, vh));
            let goal = self.t.target.map(|t| place(t.1));
            refit = match goal {
                Some(goal) => goal.map(|y| (place(self.t.scroll.1).unwrap_or(y), Some(y))),
                None => place(self.t.scroll.1).map(|y| (y, None)),
            };
            if refit.is_none() {
                self.t.zoom = f32::from_bits(k.zoom);
                key = *k;
            }
        }
        if self.t.layout.as_ref().map(|(k, _)| *k) != Some(key) {
            let new = if tight { Rc::new(layout::paper_layout(&doc.pages, turned, paper_width, scale)) } else { column(self.t.zoom) };
            // A fit following the window (it or the sidebar being sized): the pages are scaled as
            // they are until that rests, rather than drawn anew at every size on the way.
            let follows = |k: &LayoutKey| k.doc == key.doc && k.zoom != key.zoom && k.rot == key.rot && k.scale == key.scale && !k.tight;
            if sized && !glided && !tight && self.clean_anim.is_none() && self.t.fit != Fit::Free
                && self.t.layout.as_ref().is_some_and(|(k, _)| follows(k))
            {
                let now = Instant::now();
                self.tiles_wait = Some(now + RESIZE_REST);
                self.tiles_hold = Some(now + RESIZE_REST + TILES_HOLD);
            }
            if let Some((y, goal)) = refit {
                let x = f64::from((new.width - vw as i32).max(0) / 2);
                self.t.scroll = (x, y);
                self.t.target = goal.map(|y| (x, y));
            } else if let Some((old_key, old)) = &self.t.layout
                && let Some(a) = self.t.anchor.take().or_else(||
            {
                if old_key.doc != key.doc || self.t.scroll.1 < 1.0 {
                    None
                } else {
                    Anchor::at(old, self.t.scroll, vw / 2.0, 0.0)
                }
            }) {
                    self.t.scroll = a.scroll_in(&new);
                    self.t.target = None;
                }
            if let Some((page,fx,fy))=self.t.arrival.take() {
                self.t.scroll=Anchor{page,fx,fy,view_x:vw*0.5,view_y:vh*0.5}.scroll_in(&new);
                self.t.restore=None;
            } else if self.t.layout.is_none()
                && let Some((page, f)) = self.t.restore.take()
                && let Some(p) = new.pages.get(page)
            {
                self.t.scroll.1 = p.y as f64 + f * p.h as f64 - (self.margin_top() * scale) as f64;
                self.t.target = None;
            }
            if !tight && self.t.fit == Fit::Page && self.clean_anim.is_none() {
                // Mixed sheets share a document centre. Fit-page may put the current sheet
                // far inside a wider, rotated neighbour's horizontal extent.
                self.t.scroll.0 = f64::from((new.width - vw as i32).max(0) / 2);
            }
            self.t.layout = Some((key, new));
        }
        self.t.anchor = None;
        if let Some(s) = self.t.layout.as_ref().and_then(|(_, l)| self.transition_scroll(l)) {
            self.t.scroll = s;
            self.t.target = None;
        } else {
            self.t.scroll = self.clamp(self.t.scroll);
            if self.clean && self.clean_padding != (0, 0) {
                let max_y = self.scroll_limit(&self.t.layout.as_ref().unwrap().1, vh);
                self.clean_padding.0 = self.clean_padding.0.min((-self.t.scroll.1).ceil().max(0.0) as i32);
                self.clean_padding.1 = self.clean_padding.1.min((self.t.scroll.1 - max_y).ceil().max(0.0) as i32);
            }
        }
        if let Some(t) = self.t.target {
            self.t.target = Some(self.clamp(t));
        }
        let l = self.t.layout.as_ref().unwrap().1.clone();
        // The regular layout supplies the saved window/reading position on clean startup.
        // Only the following, final paper layout should ask PDFium to rasterize tiles.
        if self.clean_open_pending() && self.paper_window.is_none() && !self.paper_unavailable && !self.background {
            return (vec![], None, VisibleTiles::Pending);
        }

        // While a glide runs the tiles to draw are those of where it lands: the layout there,
        // and where the anchored point puts the scroll in it.
        if live && let Some(g) = self.page_glide.as_mut() && g.rest.is_none() {
            let rest = column(g.to);
            let (mx, my) = rest.max_scroll(vw as i32, vh as i32);
            let s = g.anchor.scroll_in(&rest);
            let x = if g.fit == Fit::Page { f64::from((rest.width - vw as i32).max(0) / 2) } else { s.0.clamp(0.0, mx) };
            g.rest = Some((rest, (x, s.1.clamp(0.0, my))));
        }
        let now = Instant::now();
        let gliding = live && self.page_glide.is_some();
        // (the other pane waits with it, and while the line between them is dragged)
        let waiting = !gliding && (self.tiles_wait.is_some_and(|until| now < until)
            || (!live && matches!(self.drag, Some(Drag::Divider))));
        let holding = live && self.tiles_hold.is_some_and(|until| now < until);
        if live && !waiting {
            self.tiles_wait = None;
        }

        let (sx, sy) = (self.t.scroll.0.floor() as i32, self.t.scroll.1.floor() as i32);
        let (vwi, vhi) = (vw as i32, vh as i32);
        let visible = l.visible(sy, sy + vhi);
        self.find_frame(&l, visible.clone(), window);
        self.request_layers(visible.clone());
        let ahead = vhi / 2;
        let near = l.visible(sy - ahead, sy + vhi + ahead);
        let (cx_, cy_) = (sx + vwi / 2, sy + vhi / 2);

        // tiles we have, by page (to draw something while a page's sharp tiles are coming): made
        // only when one is needed, not on every frame
        let mut by_page: Option<HashMap<u32, Vec<TileKey>>> = None;

        let mut pages = vec![];
        let mut want: Vec<(i64, TileReq)> = vec![];
        let mut visible_tiles = VisibleTiles::Complete;
        // (a page's sharp tiles were held back this frame)
        let mut held_back = false;
        for i in near.clone() {
            let p = l.pages[i];
            let is_visible = visible.contains(&i);
            if resizing && !is_visible { continue }
            let page_wants = want.len();
            let mut tiles = vec![];
            let mut shown = vec![];
            let mut missing = false;
            // (some of its sharp tiles are here but not yet with the GPU)
            let mut cold = false;
            for (tx, ty, (x, y, w, h), on_screen) in page_tiles(p, (sx, sy), (vwi, vhi), is_visible) {
                let (ax, ay) = (p.x + x, p.y + y);
                let key = TileKey {
                    doc: self.t.doc_id,
                    page: i as u32,
                    page_w: p.w as u32,
                    page_h: p.h as u32,
                    tx,
                    ty,
                    look,
                };
                if let Some(t) = self.tiles.get_mut(&key) {
                    t.used = self.frame;
                    if on_screen {
                        tiles.push(PaintTile {
                            x: (ax - sx) as f32,
                            y: (ay - sy) as f32,
                            w: w as f32,
                            h: h as f32,
                            image: t.image.clone(),
                        });
                        shown.push(key);
                        cold |= !t.warm;
                    }
                    if self.stale.contains(&key) && self.failed.get(&key).is_none_or(|&n| n < 2) {
                        let dist = ((ax + w / 2 - cx_) as i64).abs() + ((ay + h / 2 - cy_) as i64).abs();
                        want.push((if on_screen { dist } else { 1_000_000_000 + dist }, TileReq { key, x, y, w, h }));
                    }
                } else {
                    let retry = self.failed.get(&key).is_none_or(|&n| n < 2);
                    if on_screen {
                        missing = true;
                        visible_tiles.missing(retry);
                    }
                    let dist = ((ax + w / 2 - cx_) as i64).abs() + ((ay + h / 2 - cy_) as i64).abs();
                    let prio = if on_screen { dist } else { 1_000_000_000 + dist };
                    if retry {
                        want.push((prio, TileReq { key, x, y, w, h }));
                    }
                }
            }
            if !is_visible {
                continue;
            }
            let mut under = vec![];
            // (its sharp tiles are kept back this frame: another size is shown alone)
            let mut kept = false;
            if missing || (holding && cold && !tight) {
                // another size of this page, stretched into place until the sharp one comes
                let by_page = by_page.get_or_insert_with(|| {
                    let mut m: HashMap<u32, Vec<TileKey>> = HashMap::new();
                    for k in self.tiles.keys() {
                        if k.doc == self.t.doc_id && k.look == look && visible.contains(&(k.page as usize)) {
                            m.entry(k.page).or_default().push(*k);
                        }
                    }
                    m
                });
                if let Some(keys) = by_page.get(&(i as u32)) {
                    let in_view = [sx - p.x, sy - p.y, sx + vwi - p.x, sy + vhi - p.y];
                    // (the size, and whether only its tiles the GPU has are drawn)
                    let best = if tight {
                        paper_preview_size(keys, p, in_view, false)
                            .map(|(size, covers_view)| {
                                if resizing && covers_view {
                                    // Scale cached PDF tiles into this frame's exact paper bounds.
                                    // A pause or release requests sharp tiles at the settled size.
                                    want.truncate(page_wants);
                                    window.request_animation_frame();
                                }
                                (size, false)
                            })
                    } else {
                        // The size that covers most of the page in view (of those, the sharpest).
                        // Just after a zoom, while it covers all of it, it is shown alone: the
                        // sharp tiles come in together once the last is here, not one by one.
                        // First of the tiles the GPU has: one never drawn goes there in the
                        // frame that draws it, and several of them make that frame a long one.
                        let with_gpu: Vec<TileKey> = keys.iter().copied().filter(|k| self.tiles.get(k).is_some_and(|t| t.warm)).collect();
                        match paper_preview_size(&with_gpu, p, in_view, true) {
                            Some((size, true)) => {
                                kept = holding;
                                Some((size, true))
                            }
                            // (they do not cover it: of all there is, while a sharp tile is missing)
                            _ if missing => paper_preview_size(keys, p, in_view, true).map(|(size, covers_view)| {
                                kept = holding && covers_view;
                                (size, false)
                            }),
                            _ => None,
                        }
                    };
                    if kept {
                        tiles.clear();
                        held_back = true;
                    }
                    if let Some(((bw, bh), with_gpu)) = best {
                        for k in keys.iter().filter(|k| k.page_w == bw && k.page_h == bh) {
                            let [x0, y0, x1, y1] = preview_rect(k, p);
                            if let Some(t) = self.tiles.get_mut(k).filter(|t| t.warm || !with_gpu) {
                                t.used = self.frame;
                                t.warm = true;
                                under.push(PaintTile {
                                    x: (p.x - sx + x0) as f32,
                                    y: (p.y - sy + y0) as f32,
                                    w: (x1 - x0) as f32,
                                    h: (y1 - y0) as f32,
                                    image: t.image.clone(),
                                });
                            }
                        }
                    }
                }
            }
            // (drawn, the sharp tiles go to the GPU with this frame; kept back, a couple a frame)
            for key in shown {
                if let Some(t) = self.tiles.get_mut(&key) && !t.warm && (!kept || self.warm.len() < WARM_PER_FRAME) {
                    t.warm = true;
                    if kept {
                        self.warm.push(t.image.clone());
                    }
                }
            }
            let mut marks = vec![];
            // At high zoom a long selection or a common search term can extend
            // far beyond this pane. Do not enqueue invisible quads for GPUI.
            let mut mark = |bounds, pad: f32, kind| {
                let r = rot_rect(self.t.rot, bounds);
                let x = (p.x - sx) as f32 + r[0] * p.w as f32 - pad;
                let y = (p.y - sy) as f32 + r[1] * p.h as f32 - pad;
                let w = (r[2] - r[0]) * p.w as f32 + 2.0 * pad;
                let h = (r[3] - r[1]) * p.h as f32 + 2.0 * pad;
                if x < vw as f32 && y < vh as f32 && x + w > 0. && y + h > 0. {
                    marks.push((x, y, w, h, kind));
                }
            };
            if let Some(rects) = self.t.find.rects.get(&(i as u32)) {
                for (n, hit) in rects.iter().enumerate() {
                    let current = self.t.find.current == Some((i as u32, n));
                    for &r in hit {
                        mark(r, 1.5 * scale, current as u8);
                    }
                }
            }
            if let (Some(sel), Some(layer)) = (self.t.selection, self.t.layers.get(&(i as u32))) {
                let (a, b) = sel.on_page(i as u32, layer.chars.len() as u32);
                for r in layer.rects(a, b) {
                    mark(r, 0., 2);
                }
            }
            pages.push(PaintPage { x: p.x - sx, y: p.y - sy, w: p.w, h: p.h, under, tiles, marks });
        }

        if live {
            if visible_tiles == VisibleTiles::Complete && !held_back {
                self.tiles_hold = None;
            }
            // (moving or waiting, no size on the way is drawn: only where the glide lands)
            if gliding || waiting {
                want.clear();
            }
            if let Some((rest, scroll)) = self.page_glide.as_ref().and_then(|g| g.rest.clone()) {
                want = self.tile_wishes(&rest, scroll, look);
            }
            if waiting || (holding && (held_back || visible_tiles != VisibleTiles::Complete)) {
                window.request_animation_frame();
            }
        } else if waiting {
            want.clear();
        }
        want_all.extend(want);

        let max = self.scroll_limit(&l, vh);
        let bar = if max > 0.0 {
            let track = self.view.1 - 2.0 * BAR_PAD;
            let len = (track * (vh / (vh + max)) as f32).max(32.0).min(track);
            let top = BAR_PAD + ((self.t.scroll.1 / max).clamp(0.0, 1.0) as f32) * (track - len);
            Some(Bar { top, len, track })
        } else {
            None
        };
        (pages, bar, visible_tiles)
    }

    /// Update the worker after preparing both panes. Resend even an unchanged
    /// list if a requested tile was just evicted from the duplicate filter.
    pub(super) fn finish_frame(&mut self, mut want: Vec<(i64, TileReq)>, window: &mut Window) {
        want.sort_by_key(|(p, _)| *p);
        let l = self.t.layout.as_ref().map(|(_, l)| l.clone());
        self.evict(l.as_deref(), window);
        let changed = self.wanted.len() != want.len() || self.wanted.iter().zip(&want).any(|(k, (_, r))| *k != r.key)
            || self.forgotten.iter().any(|k| self.wanted.contains(k));
        let requests = changed.then(|| {
            self.wanted.clear();
            self.wanted.extend(want.iter().map(|(_, r)| r.key));
            want.into_iter().map(|(_, r)| r).collect()
        });
        self.worker.tiles(requests, std::mem::take(&mut self.forgotten));
    }

    /// Retire other sizes unless still being used as stand-ins, then trim by age.
    pub(super) fn evict(&mut self, l: Option<&Layout>, window: &mut Window) {
        let frame = self.frame;
        let look = self.look();
        if !self.failed.is_empty() && let Some(layout) = l {
            self.failed.retain(|k, _| k.doc != self.t.doc_id || (k.look == look &&
                layout.pages.get(k.page as usize).is_some_and(|p| p.w as u32 == k.page_w && p.h as u32 == k.page_h)));
        }
        let stale: Vec<TileKey> = self
            .tiles
            .iter()
            .filter(|(k, t)| {
                t.used != frame
                    && (!self.has_doc(k.doc)
                        || (k.doc == self.t.doc_id && k.look != look)
                        || (k.doc == self.t.doc_id
                            && l.is_some_and(|l| {
                                l.pages.get(k.page as usize).is_none_or(|p| p.w as u32 != k.page_w || p.h as u32 != k.page_h)
                            })))
            })
            .map(|(k, _)| *k)
            .collect();
        for k in stale {
            self.remove_tile(&k, window);
        }
        // about three screens of pages (what's on screen, what's coming, what was just passed)
        let (vw, vh) = ((self.win.0 * self.scale) as f64, (self.win.1 * self.scale) as f64);
        let budget = ((3.0 * vw * vh * 4.0) as usize).clamp(TILE_BUDGET_MIN, TILE_BUDGET_MAX);
        if self.tile_bytes > budget {
            let mut old: Vec<(u64, TileKey)> =
                self.tiles.iter().filter(|(_, t)| t.used != frame).map(|(k, t)| (t.used, *k)).collect();
            old.sort_by_key(|(u, _)| *u);
            for (_, k) in old {
                if self.tile_bytes <= budget {
                    break;
                }
                self.remove_tile(&k, window);
            }
        }
    }

    fn remove_tile(&mut self, k: &TileKey, window: &mut Window) {
        self.stale.remove(k);
        if let Some(t) = self.tiles.remove(k) {
            self.tile_bytes -= t.bytes;
            if self.chrome.fade.retains(&t.image) {
                self.to_drop.push(t.image);
            } else {
                let _ = window.drop_image(t.image);
            }
            self.forgotten.push(*k);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tall_clean_sheet_keeps_distant_tile_rows_distinct() {
        let page = layout::paper_layout(&[(0.125, 14_400.)], false, 1024, 1.).pages[0];
        let grid = layout::grid(page.w, page.h);
        let row = 65_536;
        assert!(row < grid.ny);
        let first = TileKey { doc: 1, page: 0, page_w: page.w as u32, page_h: page.h as u32, tx: 0, ty: 0, look: 0 };
        let lower = TileKey { ty: row, ..first };
        assert_ne!(first, lower);
        assert_eq!(preview_rect(&lower, page)[1], grid.rect(page.w, page.h, 0, row).1);
    }

    #[test]
    fn clean_open_can_present_after_tile_retries_are_exhausted() {
        use super::VisibleTiles;
        let mut visible = VisibleTiles::Complete;
        visible.missing(false);
        assert_eq!(visible, VisibleTiles::Partial);
        visible.missing(true);
        assert_eq!(visible, VisibleTiles::Pending);
        visible.missing(false);
        assert_eq!(visible, VisibleTiles::Pending);
    }

    #[test]
    fn a_partial_resize_preview_does_not_erase_the_other_half_of_the_sheet() {
        let page = layout::PageBox { x: 0, y: 0, w: 1201, h: 900 };
        let full = TileKey { doc: 1, page: 0, page_w: 960, page_h: 720, tx: 0, ty: 0, look: 0 };
        let left = TileKey { page_w: 1100, page_h: 825, ..full };
        let right = TileKey { tx: 1, ..left };
        let entire = [0, 0, page.w, page.h];
        assert_eq!(paper_preview_size(&[full, left], page, entire, false), Some(((960, 720), true)));
        assert_eq!(paper_preview_size(&[left], page, entire, false), Some(((1100, 825), false)));
        let split = preview_rect(&left, page)[2];
        assert_eq!(split, preview_rect(&right, page)[0]);
        assert_eq!(preview_rect(&right, page)[2], page.w);
        assert_eq!(paper_preview_size(&[full, left], page, [0, 0, split, page.h], false), Some(((1100, 825), true)));
        assert_eq!(paper_preview_size(&[full, left, right], page, entire, false), Some(((1100, 825), true)));
        // a zoom's stand-in: what covers the view, and of those the sharpest
        let small = TileKey { page_w: 700, page_h: 525, ..full };
        assert_eq!(paper_preview_size(&[small, full, left], page, entire, true), Some(((960, 720), true)));
        assert_eq!(paper_preview_size(&[small, left], page, entire, true), Some(((700, 525), true)));
    }
}
