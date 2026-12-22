//! The text and links on a page: finding, following, copying.

use super::*;

impl Reader {
    /// The page under a window position and the point on it as fractions (0..1). With `clamp`,
    /// a point beside or between pages counts for the nearest page (and is kept on it).
    pub(super) fn page_point(&self, x: f32, y: f32, clamp: bool) -> Option<(usize, f32, f32)> {
        let (_, l) = self.t.layout.as_ref()?;
        if l.pages.is_empty() {
            return None;
        }
        let dx = (x - self.left) as f64 * self.scale as f64 + self.t.scroll.0;
        let dy = (y - self.top_h()) as f64 * self.scale as f64 + self.t.scroll.1;
        let mut i = l.page_at(dy as i32);
        if clamp && i + 1 < l.pages.len() {
            // in the gap below a page: the nearer of the two
            let (a, b) = (l.pages[i], l.pages[i + 1]);
            if dy > (a.y + a.h) as f64 && dy - ((a.y + a.h) as f64) > (b.y as f64 - dy) {
                i += 1;
            }
        }
        let p = l.pages[i];
        let fx = ((dx - p.x as f64) / p.w as f64) as f32;
        let fy = ((dy - p.y as f64) / p.h as f64) as f32;
        let q = self.t.rot;
        if clamp {
            let (x, y) = unrot_point(q, (fx.clamp(-0.01, 1.01), fy.clamp(-0.01, 1.01)));
            return Some((i, x, y));
        }
        let (x, y) = unrot_point(q, (fx, fy));
        ((0.0..=1.0).contains(&fx) && (0.0..=1.0).contains(&fy)).then_some((i, x, y))
    }

    /// Keep the full visible range, including when many tiny pages fit on the screen.
    /// Retire queued work and its UI tracking together, so a return trip can request it again.
    pub(super) fn request_layers(&mut self, visible: std::ops::Range<usize>) {
        let nearby = visible.start.saturating_sub(8)..visible.end.saturating_add(8);
        let before = self.t.layers_asked.len();
        let keep = |page: u32| nearby.contains(&(page as usize));
        if self.t.layers.len() > visible.len() + 16 {
            self.t.layers.retain(|&p, _| keep(p));
        }
        self.t.layers_asked.retain(|&p| keep(p));
        let pruned = self.t.find.trim(&nearby);
        if pruned || self.t.layers_asked.len() != before {
            self.worker.retain_page_work(self.t.doc_id, nearby, self.t.find.current.map(|(p, _)| p));
        }
        for p in visible {
            let p = p as u32;
            if !self.t.layers.contains_key(&p) && self.t.layers_asked.insert(p) {
                self.worker.layer(self.t.doc_id, p);
            }
        }
    }

    pub(super) fn follow(&mut self, target: Target, cx: &mut Context<Self>) {
        match target {
            Target::Page { page, y } => {
                self.finish_page_glide();
                let Some((_, l)) = &self.t.layout else { return };
                let Some(p) = l.pages.get(page as usize).copied() else { return };
                let top = (self.margin_top() * self.scale) as f64;
                // (turned a quarter, "how far down" no longer is: the page's top)
                let y = match (y, self.t.rot) {
                    (Some(f), 0) => p.y as f64 + f as f64 * p.h as f64 - top,
                    (Some(f), 2) => p.y as f64 + (1.0 - f) as f64 * p.h as f64 - top,
                    _ => p.y as f64 - top,
                };
                let x = self.t.target.unwrap_or(self.t.scroll).0;
                self.scroll_to((x, y), true, cx);
            }
            Target::Uri(uri) => {
                if crate::select::safe_uri(&uri) {
                    cx.open_url(uri.trim());
                } else {
                    self.show_toast("Skyleaf only opens web and e-mail links".into(), cx);
                }
            }
        }
    }

    pub(super) fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if self.t.doc.as_ref().is_some_and(|d| !d.can_copy) {
            self.show_toast("This PDF doesn't allow copying its text".into(), cx);
            return;
        }
        if let Some(sel) = self.t.selection.filter(|s| !s.is_empty()) {
            let (a, b) = sel.ordered();
            self.worker.copy(self.t.doc_id, a, b);
        }
    }

    pub(super) fn select_all(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = &self.t.doc else { return };
        let last = doc.pages.len().saturating_sub(1) as u32;
        self.t.selection = Some(Selection { anchor: Caret { page: 0, pos: 0 }, focus: Caret { page: last, pos: u32::MAX } });
        cx.notify();
    }
}
