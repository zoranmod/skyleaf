//! The mouse and the wheel over a document.

use super::*;

/// Wheel notches closer together than this make one run (it speeds up while it lasts).
const WHEEL_RUN: Duration = Duration::from_millis(220);
/// How much one notch of the wheel zooms a photo or the pages (with Ctrl): a tenth, at once.
const WHEEL_STEP: f32 = 1.1;

/// The lines Windows scrolls for one notch of the wheel (a wheel event's lines are the notches
/// turned times this).
fn wheel_lines() -> f32 {
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETWHEELSCROLLLINES, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let mut lines = 0u32;
    let _ = unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, Some(&mut lines as *mut u32 as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    if lines == 0 { 3.0 } else { lines as f32 }
}

/// What `wheel_lines` gives when Windows is set to scroll one screen at a time.
const WHEEL_SCREEN: f32 = u32::MAX as f32;

/// How much one wheel notch scrolls, `n` notches into a run: as usual for the first three, then
/// a little more with each, up to six times as much.
fn wheel_boost(n: u32) -> f32 {
    if n <= 3 { 1.0 } else { (1.0 + (n - 3) as f32 * 0.3).min(6.0) }
}

impl Reader {
    pub(super) fn on_doc_right(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.clean_open_pending() { return }
        window.focus(&self.focus);
        if self.t.doc.is_some() || self.t.photo.is_some() {
            self.menu = Some((ev.position.x.into(), ev.position.y.into()));
            self.more = false;
            self.tab_menu = false;
            self.focus_menu(false, window, cx);
            // GPUI otherwise re-focuses the pane after this right-click,
            // sending arrows, Home and Enter to the file behind the menu.
            window.prevent_default();
            cx.notify();
        }
    }

    /// A wheel event as notches turned (away from the hand: positive), and whether it is fine:
    /// from a touchpad or a wheel that turns freely. Those send small parts of a notch many
    /// times a second, where a mouse's wheel clicks whole ones.
    fn wheel_notches(&mut self, ev: &ScrollWheelEvent) -> Option<(f32, bool)> {
        let lines = match ev.delta {
            ScrollDelta::Lines(l) => l.y,
            ScrollDelta::Pixels(p) => f32::from(p.y) / LINE,
        };
        let notches = lines / wheel_lines();
        if notches == 0.0 || !notches.is_finite() {
            return None;
        }
        let whole = (notches - notches.round()).abs() < 0.02;
        let now = Instant::now();
        // (a whole notch among a touchpad's small turns is still the touchpad)
        let fine = !whole || self.wheel_fine.is_some_and(|at| now - at < WHEEL_RUN);
        if !whole {
            self.wheel_fine = Some(now);
        }
        Some((notches, fine))
    }

    pub(super) fn on_wheel(&mut self, ev: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.clean_open_pending() { return }
        if self.t.photo.is_some() {
            let Some((notches, _)) = self.wheel_notches(ev) else { return };
            // The wheel (a notch, or a touchpad's part of one) zooms at once, a tenth a notch,
            // as Skyshot's pins do: no glide, so the photo never lags behind the hand.
            let factor = WHEEL_STEP.powf(notches);
            let at = self.photo_pointer(ev.position);
            self.photo_zoom_by(factor, at, cx);
            return;
        }
        if self.t.doc.is_none() {
            return;
        }
        let d = ev.delta.pixel_delta(px(LINE));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        let turn = self.wheel_notches(ev);
        if ev.modifiers.control {
            if let Some((notches, _)) = turn {
                // (at once, a tenth a notch, as for photos: the pages stretched until the wheel rests)
                let factor = WHEEL_STEP.powf(notches);
                let at = (
                    ((f32::from(ev.position.x) - self.left) * self.scale) as f64,
                    ((f32::from(ev.position.y) - self.top_h()) * self.scale) as f64,
                );
                self.zoom_by(factor, at, cx);
            }
            return;
        }
        // a mouse's notches glide and go faster when kept turning; a touchpad (it sends small
        // parts of a notch, many a second) is followed as it is
        let smooth = !turn.is_some_and(|(_, fine)| fine);
        let mut dy = dy;
        if let Some((notches, _)) = turn && wheel_lines() == WHEEL_SCREEN {
            dy = notches * self.view.1 * 0.9;
        } else if smooth && dy != 0.0 {
            let now = Instant::now();
            let n = match self.wheel_run {
                Some((at, down, n)) if now - at <= WHEEL_RUN && down == (dy < 0.0) => n + 1,
                _ => 1,
            };
            self.wheel_run = Some((now, dy < 0.0, n));
            if self.settings.fast_wheel {
                dy *= wheel_boost(n);
            }
        }
        self.scroll_by(-(dx * self.scale) as f64, -(dy * self.scale) as f64, smooth, cx);
    }

    pub(super) fn on_doc_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.clean_open_pending() { return }
        window.focus(&self.focus);
        // Alt + drag anywhere moves the window (the way to move one in clean view without the grip)
        if ev.modifiers.alt {
            self.start_window_move();
            return;
        }
        self.menu = None;
        if self.t.photo.is_some() {
            if ev.click_count == 2 {
                self.drag = None;
                // (by where the zoom is going: a second double click during the glide turns back)
                let actual = self.zoom_glide.is_some() || self.t.fit == Fit::Free;
                if actual && (self.zoom_goal() - 1.0).abs() < 0.001 { self.photo_fit(cx); }
                else { self.photo_zoom(1.0, Some(self.photo_pointer(ev.position)), cx); }
            } else if (self.clean && !ev.modifiers.shift && !window.is_maximized())
                || (!self.clean && self.photo_fits_view() && !window.is_maximized()) {
                // Shift-drag pans a zoomed image when a clean window owns the plain drag.
                self.start_window_move();
            } else {
                // (a glide lands at once: the drag starts from where the photo was going)
                self.finish_glide();
                self.drag = Some(Drag::Pan { mouse: (ev.position.x.into(), ev.position.y.into()) });
                self.t.target = None;
                cx.notify();
            }
            return;
        }
        if self.t.doc.is_none() {
            return;
        }
        // (a glide lands at once: the press is on the pages where they were going)
        self.finish_page_glide();
        let pos: (f32, f32) = (ev.position.x.into(), ev.position.y.into());
        // count presses in a row by Windows' double-click time and distance
        let now = Instant::now();
        let limit = Duration::from_millis(unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() } as u64);
        let count = match self.clicks {
            Some((t, at, n)) if now - t <= limit && (pos.0 - at.0).abs() <= 4.0 && (pos.1 - at.1).abs() <= 4.0 => n + 1,
            _ => 1,
        };
        self.clicks = Some((now, pos, count));
        if count <= 2 && !ev.modifiers.shift && self.note_under(pos).is_some() {
            // The first click of a double-click must not follow a link under the text.
            window.prevent_default();
            self.press = None;
            if count == 2 { self.begin_note(Some(pos), window, cx); }
            return;
        }
        let hit = self.page_point(pos.0, pos.1, false);
        if hit.is_none() && count == 1 && !ev.modifiers.shift && !window.is_maximized() {
            // the grey round the pages: holding it moves the window (as a photo's)
            self.form_leave(cx);
            self.t.selection = None;
            self.start_window_move();
            return;
        }
        let layer = hit.and_then(|(p, _, _)| self.t.layers.get(&(p as u32)).cloned());
        if let (Some((page, fx, fy)), Some((fp, 4, rect))) = (hit, self.t.form_focus)
            && page as u32 == fp
        {
            let field = crate::select::Field { rect, kind: 4, read_only: false };
            if self.form_press(fp, fx, fy, field, &ev.modifiers, cx) {
                return;
            }
        }
        if let (Some((page, fx, fy)), Some(layer)) = (hit, &layer)
            && let Some(field) = layer.field_at(fx, fy)
            && self.form_press(page as u32, fx, fy, field, &ev.modifiers, cx)
        {
            return;
        }
        self.form_leave(cx);
        if let (Some((page, fx, fy)), Some(layer)) = (hit, layer) {
            let page = page as u32;
            if let Some(link) = layer.link_at(fx, fy).filter(|_| count == 1 && !ev.modifiers.shift) {
                // a link: followed on release, unless the page is dragged
                self.press = Some((link.target.clone(), pos));
            } else if let Some(i) = layer.char_at(fx, fy) {
                let (a, b) = match count {
                    2 => layer.word_at(i),
                    n if n >= 3 => layer.line_at(i),
                    _ => {
                        let c = Caret { page, pos: layer.caret_near(fx, fy) };
                        match self.t.selection.filter(|_| ev.modifiers.shift) {
                            Some(s) => self.t.selection = Some(Selection { anchor: s.anchor, focus: c }),
                            None => self.t.selection = Some(Selection { anchor: c, focus: c }),
                        }
                        self.drag = Some(Drag::Select);
                        self.t.target = None;
                        cx.notify();
                        return;
                    }
                };
                self.t.selection = Some(Selection { anchor: Caret { page, pos: a }, focus: Caret { page, pos: b } });
                cx.notify();
                return;
            }
        }
        if self.press.is_none() && !ev.modifiers.shift {
            self.t.selection = None;
        }
        self.drag = Some(Drag::Pan { mouse: pos });
        self.t.target = None;
        cx.notify();
    }

    pub(super) fn on_up(&mut self, ev: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let pos: (f32, f32) = (ev.position.x.into(), ev.position.y.into());
        if let Some(Drag::Field { page }) = self.drag {
            self.form_pointer(page, pos.0, pos.1, true);
            self.drag = None;
            cx.notify();
            return;
        }
        if let Some((target, at)) = self.press.take()
            && (pos.0 - at.0).abs() < 4.0 && (pos.1 - at.1).abs() < 4.0
        {
            self.drag = None;
            self.follow(target, cx);
            cx.notify();
            return;
        }
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    /// Without a button held: what's under the pointer (text, a link) for its shape.
    fn update_hover(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        let hover = self.hover_at(x, y);
        if hover != self.hover {
            self.hover = hover;
            cx.notify();
        }
    }

    pub(super) fn hover_at(&self, x: f32, y: f32) -> Hover {
        let mut hover = Hover::None;
        let inside = x >= self.left && x < self.left + self.view.0;
        if inside && self.t.doc.is_some() && y > self.top_h() && self.menu.is_none() && self.t.password.is_none()
            && let Some((p, fx, fy)) = self.page_point(x, y, false)
            && let Some(layer) = self.t.layers.get(&(p as u32))
        {
            let fillable = self.t.doc.as_ref().is_some_and(|d| d.forms == 1 && d.can_fill);
            if let Some(field) = layer.field_at(fx, fy).filter(|_| fillable) {
                hover = Hover::Field(if field.read_only { 0 } else { field.kind });
            } else if let Some(link) = layer.link_at(fx, fy) {
                hover = Hover::Link(match &link.target {
                    Target::Uri(u) => Some(u.clone()),
                    Target::Page { page, .. } => Some(format!("Page {}", page + 1)),
                });
            } else if layer.char_at(fx, fy).is_some() {
                hover = Hover::Text;
            }
        }
        hover
    }

    pub(super) fn on_bar_down(&mut self, ev: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        // (the press is the bar's: the page under it would take it for a pan and drop the thumb)
        cx.stop_propagation();
        self.finish_page_glide();
        let (Some(bar), Some((_, l))) = (self.t.bar, &self.t.layout) else { return };
        let y = f32::from(ev.position.y) - self.top_h();
        if y >= bar.top && y <= bar.top + bar.len {
            self.drag = Some(Drag::Thumb { grab: y - bar.top });
        } else {
            // jump so that the thumb's middle comes under the pointer
            let (_, vh) = self.view_dev();
            let max = self.scroll_limit(l, vh);
            let f = ((y - bar.len / 2.0 - BAR_PAD) / (bar.track - bar.len).max(1.0)).clamp(0.0, 1.0) as f64;
            self.drag = Some(Drag::Thumb { grab: bar.len / 2.0 });
            let x = self.t.scroll.0;
            self.scroll_to((x, f * max), false, cx);
        }
        cx.notify();
    }

    pub(super) fn on_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let pos: (f32, f32) = (ev.position.x.into(), ev.position.y.into());
        if self.print.is_some() {
            return;
        }
        let Some(drag) = self.drag else {
            self.update_hover(pos.0, pos.1, cx);
            if self.sidebar_pref().enabled && self.sidebar_pref().edge && !self.sidebar_docked()
                && self.sidebar_t == 0.0 && !self.more && self.menu.is_none() && !self.tab_menu
                && pos.1 > self.top_h() && !self.clean_controls_blocked()
                && ((pos.0 >= self.left && pos.0 < self.left + 16.0)
                    || (pos.0 >= self.win.0 - 16.0 && pos.0 < self.win.0
                        && self.sidebar_fed() && self.right_edge_opens_strip(window))) {
                self.poke_side(cx);
            }
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            self.press = None;
            cx.notify();
            return;
        }
        if let Some((_, at)) = &self.press
            && ((pos.0 - at.0).abs() >= 4.0 || (pos.1 - at.1).abs() >= 4.0)
        {
            self.press = None;
        }
        match drag {
            Drag::Field { page } => self.form_pointer(page, pos.0, pos.1, false),
            Drag::Divider => {
                // (the panes share what the sidebar's column leaves)
                let column = self.sidebar_width();
                let w = (self.win.0 - column - DIVIDER_W).max(1.0);
                if let Some(s) = &mut self.split {
                    s.ratio = ((pos.0 - column - DIVIDER_W / 2.0) / w).clamp(0.2, 0.8);
                }
                cx.notify();
            }
            Drag::Select => {
                // past the top or bottom edge: scroll along
                let edge = 28.0;
                let bottom = self.top_h() + self.view.1;
                if pos.1 < self.top_h() + edge {
                    self.scroll_by(0.0, -((self.top_h() + edge - pos.1) * self.scale) as f64, false, cx);
                } else if pos.1 > bottom - edge {
                    self.scroll_by(0.0, ((pos.1 - (bottom - edge)) * self.scale) as f64, false, cx);
                }
                if let Some((p, fx, fy)) = self.page_point(pos.0, pos.1, true)
                    && let (Some(layer), Some(sel)) = (self.t.layers.get(&(p as u32)), self.t.selection.as_mut())
                {
                    sel.focus = Caret { page: p as u32, pos: layer.caret_near(fx, fy) };
                }
                cx.notify();
            }
            Drag::Pan { mouse } => {
                let scale = f64::from(self.scale);
                let moved = |now: gpui::Pixels, from: f32| f64::from(f32::from(now) - from) * scale;
                let before = self.t.scroll;
                self.scroll_to((before.0 - moved(ev.position.x, mouse.0), before.1 - moved(ev.position.y, mouse.1)), false, cx);
                // (past an end the pages stay, and follow again once the pointer is back)
                let now = self.t.scroll;
                self.drag = Some(Drag::Pan { mouse: (mouse.0 + ((before.0 - now.0) / scale) as f32, mouse.1 + ((before.1 - now.1) / scale) as f32) });
            }
            Drag::Thumb { grab } => {
                let (Some(bar), Some((_, l))) = (self.t.bar, &self.t.layout) else { return };
                let (_, vh) = self.view_dev();
                let max = self.scroll_limit(l, vh);
                let y = f32::from(ev.position.y) - self.top_h() - grab - BAR_PAD;
                let f = (y / (bar.track - bar.len).max(1.0)).clamp(0.0, 1.0) as f64;
                let x = self.t.scroll.0;
                self.scroll_to((x, f * max), false, cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_speeds_up_gently() {
        assert_eq!((wheel_boost(1), wheel_boost(3)), (1.0, 1.0));
        assert!(wheel_boost(4) > 1.0 && wheel_boost(10) > wheel_boost(5));
        assert_eq!(wheel_boost(100), 6.0);
    }
}
