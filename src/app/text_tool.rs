//! A small inline text tool. The page remains a reader until explicitly activated.
//! Keep the draft here until the PDF thread confirms the edit, even during a close.
use super::*;
use crate::pdf::notes::{self, Change, Draft};
use crate::select::Note;
use theme::tokens::{font, radius, size as control, space, type_};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    page: u32,
    at: (f32, f32),
    turn: u8,
}

impl Spot {
    fn original(page: u32, note: &Note) -> Self {
        let r = rot_rect(note.turn, note.rect);
        Self { page, at: (r[0], r[1]), turn: note.turn }
    }

    fn in_view(self, view: u8) -> (f32, f32) {
        rot_point(view, unrot_point(self.turn, self.at))
    }

    /// Arrow directions follow the screen even when this note was written in
    /// another page orientation. Keep the note's own baseline unchanged.
    fn nudge(&mut self, view: u8, (pw, ph): (f32, f32), dx: f32, dy: f32) {
        let (w, h) = if view.is_multiple_of(2) { (pw, ph) } else { (ph, pw) };
        let (x, y) = self.in_view(view);
        let at = ((x + dx / w).clamp(0., 1.), (y + dy / h).clamp(0., 1.));
        self.at = rot_point(self.turn, unrot_point(view, at));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Button { Smaller, Larger, Delete, Cancel, Apply }

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Done { Apply, Delete, Save(bool) }

pub(super) struct Editor {
    input: Entity<TextInput>,
    _events: [gpui::Subscription; 2],
    focus: FocusHandle,
    key: Option<Button>,
    spot: Option<Spot>,
    old: Option<Note>,
    size: u8,
    error: Option<&'static str>,
    pending: Option<Done>,
}

impl Editor {
    fn focus(&self, w: &mut Window, cx: &App) {
        if self.key.is_some() || self.spot.is_none() || self.pending.is_some() {
            w.focus(&self.focus);
        } else {
            w.focus(&gpui::Focusable::focus_handle(self.input.read(cx), cx));
        }
    }

    fn changed(&self, cx: &App) -> bool {
        let Some(spot) = self.spot else { return false };
        let text = self.input.read(cx).content.as_ref();
        match &self.old {
            None => !text.trim().is_empty(),
            Some(old) => old.text != text || old.size != self.size || spot != Spot::original(spot.page, old),
        }
    }
}

impl Reader {
    pub(super) fn note_ready(&self) -> bool {
        self.t.doc.as_ref().is_some_and(|d| d.can_annotate) && !self.t.saving && !self.asking
            && self.printing_doc != Some(self.t.doc_id) && self.close_later.is_none()
    }

    fn note_point(&self, (x, y): (f32, f32)) -> Option<(u32, f32, f32)> {
        if x < self.left || x >= self.left + self.view.0 || y < self.top_h() { return None; }
        let (p, x, y) = self.page_point(x, y, false)?;
        Some((p as u32, x, y))
    }

    pub(super) fn note_under(&self, pos: (f32, f32)) -> Option<&Note> {
        let (p, x, y) = self.note_point(pos)?;
        self.t.layers.get(&p)?.note_at(x, y)
    }

    /// The context menu and double-click already have a position. Ctrl+T and More let
    /// the reader choose one with a click, or Enter followed by Alt+arrows.
    pub(super) fn begin_note(&mut self, pos: Option<(f32, f32)>, w: &mut Window, cx: &mut Context<Self>) {
        if self.modal_open() || self.t.doc.is_none() || self.clean_open_pending() { return; }
        if !self.note_ready() {
            self.show_toast(if self.t.doc.as_ref().is_some_and(|d| !d.can_annotate) {
                "This PDF doesn't allow adding text."
            } else { "Wait for saving or printing to finish." }.into(), cx);
            return;
        }
        self.close_menus();
        self.close_find(w, cx);
        if self.t.page_edit { self.end_page_edit(false, w, cx); }
        self.form_leave(cx);
        self.finish_page_glide();
        self.press = None;
        self.drag = None;
        self.t.target = None;
        self.t.selection = None;
        self.clicks = None;
        let t = self.theme();
        let input = cx.new(|cx| {
            let mut field = TextInput::new("Type here", cx);
            field.multiline = Some((notes::MAX_UNITS, notes::MAX_LINES));
            field.colors = [t.text, t.text2, t.accent_fg, with_alpha(t.btn, 0.32)];
            field
        });
        let changed = cx.subscribe(&input, |r, _, _: &input::Changed, cx| {
            if let Some(e) = &mut r.note { e.error = None; }
            cx.notify();
        });
        let limit = cx.subscribe(&input, |r, _, _: &input::TooLong, cx| {
            if let Some(e) = &mut r.note {
                e.error = Some("Use up to 1,024 characters and 24 lines.");
            }
            cx.notify();
        });
        self.note = Some(Editor {
            input, _events: [changed, limit], focus: cx.focus_handle(), key: None,
            old: None, spot: None, size: 12, error: None, pending: None,
        });
        self.place_note(pos.and_then(|at| self.note_point(at)), w, cx);
    }

    fn place_note(&mut self, point: Option<(u32, f32, f32)>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.note.as_mut() else { return };
        if e.pending.is_some() { return; }
        if let Some((page, x, y)) = point {
            if e.old.is_some() && e.spot.is_some_and(|s| s.page != page) {
                e.error = Some("Move this text within its page.");
            } else {
                let layer = self.t.layers.get(&page);
                let old = layer.and_then(|l| l.note_at(x, y)).filter(|_| e.spot.is_none());
                if let Some(n) = old {
                    e.old = Some(n.clone());
                    e.spot = Some(Spot::original(page, n));
                    e.size = n.size;
                    e.input.update(cx, |i, cx| i.set_text(&n.text, cx));
                } else {
                    e.spot = Some(Spot { page, at: rot_point(self.t.rot, (x, y)), turn: self.t.rot });
                }
                e.key = None;
                e.error = None;
            }
        }
        e.focus(w, cx);
        cx.notify();
    }

    pub(super) fn cancel_note(&mut self, cx: &mut Context<Self>) {
        if self.note.as_ref().is_none_or(|e| e.pending.is_some()) { return; }
        self.note = None;
        self.focus_doc = true;
        cx.notify();
    }

    pub(super) fn apply_note(&mut self, done: Done, cx: &mut Context<Self>) {
        let Some(e) = self.note.as_mut() else { return };
        if e.pending.is_some() { return; }
        let deleting = done == Done::Delete;
        if deleting && e.old.is_none() { return; }
        if !deleting && !e.changed(cx) {
            self.cancel_note(cx);
            if let Done::Save(copy) = done { self.save_pdf(copy, cx); }
            return;
        }
        let Some(spot) = e.spot else { return };
        let text = e.input.read(cx).content.to_string();
        if !deleting && text.trim().is_empty() {
            e.error = Some("Type some text or use Delete to remove it.");
            cx.notify();
            return;
        }
        let after = (!deleting).then_some(Draft { at: spot.at, turn: spot.turn, size: e.size, text });
        e.pending = Some(done);
        self.t.inflight += 1;
        self.worker.note(self.t.doc_id, Change { page: spot.page, before: e.old.clone(), after });
        cx.notify();
    }

    /// A close may proceed to the usual pending-write check after queuing the draft.
    pub(super) fn finish_note_for_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.note.is_none() { return true; }
        self.apply_note(Done::Apply, cx);
        self.note.as_ref().is_none_or(|e| e.pending.is_some())
    }

    pub(super) fn got_note(&mut self, page: u32, result: Result<(), &'static str>, cx: &mut Context<Self>) {
        self.t.inflight = self.t.inflight.saturating_sub(1);
        // Removal shifts annotation indices. Discard this page's hit targets, including
        // a stale layer that may have arrived just before the worker's acknowledgement.
        self.t.layers.remove(&page);
        self.t.layers_asked.remove(&page);
        if self.background { return; }
        let Some(e) = self.note.as_mut() else { return };
        let Some(done) = e.pending.take() else { return };
        if let Err(message) = result {
            e.error = Some(message);
            e.key = None;
        } else {
            let edited = e.old.is_some();
            self.cancel_note(cx);
            if let Done::Save(copy) = done {
                self.save_pdf(copy, cx);
            } else if self.close_later.is_none() {
                let verb = if done == Done::Delete { "removed" } else if edited { "updated" } else { "added" };
                self.show_toast(format!("Text {verb}  ·  Ctrl+S to save"), cx);
            }
        }
        cx.notify();
    }

    fn note_button(&mut self, b: Button, w: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.note.as_mut() else { return };
        if e.pending.is_some() { return; }
        match b {
            Button::Smaller | Button::Larger => {
                let delta = if b == Button::Smaller { -1 } else { 1 };
                e.size = e.size.saturating_add_signed(delta).clamp(notes::MIN_SIZE, notes::MAX_SIZE);
                e.error = None;
                e.focus(w, cx);
                cx.notify();
            }
            Button::Apply => self.apply_note(Done::Apply, cx),
            Button::Delete => self.apply_note(Done::Delete, cx),
            Button::Cancel => self.cancel_note(cx),
        }
    }

    pub(super) fn note_enter(&mut self, newline: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = &self.note else { return };
        if e.pending.is_some() { return; }
        if e.spot.is_none() {
            // The centre can fall in a gap between pages.
            let nearest = self.page_point(self.left + self.view.0 * 0.5, self.top_h() + self.view.1 * 0.5, true)
                .map(|(p, x, y)| (p as u32, x.clamp(0., 1.), y.clamp(0., 1.)));
            self.place_note(nearest, w, cx);
        } else if newline && e.key.is_none() {
            e.input.update(cx, |i, cx| i.line_break(w, cx));
        } else {
            self.note_button(e.key.unwrap_or(Button::Apply), w, cx);
        }
    }

    fn note_tab(&mut self, step: isize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = &mut self.note else { return };
        if e.spot.is_none() || e.pending.is_some() { return; }
        let mut stops = vec![None];
        if e.size > notes::MIN_SIZE { stops.push(Some(Button::Smaller)); }
        if e.size < notes::MAX_SIZE { stops.push(Some(Button::Larger)); }
        if e.old.is_some() { stops.push(Some(Button::Delete)); }
        stops.extend([Some(Button::Cancel), Some(Button::Apply)]);
        let i = stops.iter().position(|k| *k == e.key).unwrap_or(0);
        e.key = stops[(i as isize + step).rem_euclid(stops.len() as isize) as usize];
        e.focus(w, cx);
        cx.notify();
    }

    fn note_key(&mut self, ev: &gpui::KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = &mut self.note else { return };
        if e.pending.is_some() { return; }
        let k = &ev.keystroke;
        if let Some(b) = e.key && k.key == "space" && !ev.is_held {
            self.note_button(b, w, cx);
        } else if k.modifiers.alt && let Some(spot) = &mut e.spot {
            let Some((pw, ph)) = self.t.doc.as_ref().and_then(|d| d.pages.get(spot.page as usize)).copied() else { return };
            let step = if k.modifiers.shift { 10. } else { 1. };
            let (dx, dy) = match k.key.as_str() {
                "left" => (-step, 0.), "right" => (step, 0.),
                "up" => (0., -step), "down" => (0., step),
                _ => return,
            };
            spot.nudge(self.t.rot, (pw, ph), dx, dy);
            cx.notify();
        } else { return; }
        cx.stop_propagation();
    }
}

// Geometry in window points relative to the top of the document. The controls can move
// above or below the line; neither the document nor its scroll position moves.
struct BoxLayout {
    x: f32, y: f32, w: f32, h: f32,
    bar_x: f32, bar_y: f32, bar_w: f32, bar_h: f32,
}

fn arrange(view: (f32, f32), at: (f32, f32), text: (f32, f32), bar: (f32, f32)) -> BoxLayout {
    let (vw, vh) = view;
    let gap = space::XS;
    let bar_w = bar.0.min((vw - 2. * gap).max(1.));
    let bar_h = bar.1.min((vh - gap).max(1.));
    let w = (text.0 + 2. * gap + 2.).max(120.).min((vw - 2. * gap).max(1.));
    let h = (text.1 + 2. * gap + 2.).min((vh - bar_h - 4. * gap).max(1.));
    let x = (at.0 - gap - 1.).clamp(gap, (vw - w - gap).max(gap));
    let bar_x = x.min((vw - bar_w - gap).max(gap));
    let above = at.1 - gap - 1. >= bar_h + 2. * gap;
    let y = if above {
        (at.1 - gap - 1.).min(vh - h - gap)
    } else {
        (at.1 - gap - 1.).clamp(gap, (vh - h - bar_h - 2. * gap).max(gap))
    }.max(gap);
    let bar_y = if above { (y - bar_h - gap).max(gap) } else { y + h + gap };
    BoxLayout { x, y, w, h, bar_x, bar_y, bar_w, bar_h }
}

impl Reader {
    fn note_controls(&self, e: &Editor, layout: &BoxLayout, t: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let compact = layout.bar_w < if e.old.is_some() { 276. } else { 252. };
        let side = if compact { 24. } else { control::CONTROL_HEIGHT };
        let icon_button = |b, id, glyph, title: &str, enabled, cx: &mut Context<Self>| {
            let danger = b == Button::Delete;
            let ink = t.hover_tile(danger, true).ink;
            let d = self.ghost_tile(id, t, side, side, enabled, false, danger, title.into(),
                move |c| icon_on(glyph, space::L, c, ink).into_any_element(), cx,
                move |r, w, cx| r.note_button(b, w, cx));
            key_ring(d, e.key == Some(b), radius::CONTROL, t)
        };
        let mut bar = div().id("pdf-text-bar").absolute().occlude().cursor_default()
            .left(px(layout.bar_x)).top(px(layout.bar_y)).w(px(layout.bar_w)).h(px(layout.bar_h))
            .px(px(space::XS)).flex().items_center().gap(px(space::XXS))
            .bg(t.pill).rounded(px(radius::CARD)).border_1().border_color(t.stroke2)
            .shadow(vec![BoxShadow { color: t.shadow2, offset: point(px(0.), px(space::XS)), blur_radius: px(space::M), spread_radius: px(0.) }])
            .on_mouse_down(MouseButton::Left, |_, w, cx| { w.prevent_default(); cx.stop_propagation(); })
            .child(icon_button(Button::Smaller, "text-smaller", "minus", "Smaller text", e.size > notes::MIN_SIZE, cx))
            .child(div().text_size(px(type_::caption::SIZE)).font_family(NUM_FONT).text_color(t.text)
                .child(if compact { e.size.to_string() } else { format!("{} pt", e.size) }))
            .child(icon_button(Button::Larger, "text-larger", "plus", "Larger text", e.size < notes::MAX_SIZE, cx))
            .when(layout.bar_w < 184., |d| d.flex_wrap().content_center().justify_center().child(div().w_full().h(px(0.))))
            .when(layout.bar_w >= 184., |d| d.child(div().flex_1().min_w_0()));
        if e.old.is_some() {
            bar = bar.child(icon_button(Button::Delete, "text-delete", "trash", "Delete text", true, cx));
        }
        if compact {
            bar = bar.child(icon_button(Button::Cancel, "text-cancel", "close", "Cancel (Esc)", true, cx));
        } else {
            let cancel = self.ghost("text-cancel", t, 58., side, true, false, "Cancel (Esc)".into(),
                |_| div().text_size(px(type_::button::SIZE)).child("Cancel").into_any_element(), cx,
                |r, _, cx| r.cancel_note(cx));
            bar = bar.child(key_ring(cancel, e.key == Some(Button::Cancel), radius::CONTROL, t));
        }
        let apply = primary_look(div().id("text-apply").flex_none().h(px(side)).px(px(if compact { space::XS } else { space::M }))
            .flex().items_center().justify_center(), t)
            .tooltip(tip("Apply (Enter) · New line (Shift+Enter)", t))
            .on_click(cx.listener(|r, _: &ClickEvent, _, cx| r.apply_note(Done::Apply, cx)))
            .child(if e.pending.is_some() { "…" } else if e.old.is_some() { "Apply" } else { "Add" });
        bar.child(key_ring(apply, e.key == Some(Button::Apply), radius::CONTROL, t))
    }

    pub(super) fn note_overlay(&self, t: &Theme, w: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let e = self.note.as_ref()?;
        e.focus(w, cx);
        let mut overlay = div().id("pdf-text").absolute().inset_0().top(px(self.top_h())).occlude()
            .track_focus(&e.focus).key_context("PdfText").cursor(CursorStyle::Crosshair)
            .on_action(cx.listener(|r, _: &DialogRun, w, cx| r.note_enter(false, w, cx)))
            .on_action(cx.listener(|r, _: &TabNext, w, cx| r.note_tab(1, w, cx)))
            .on_action(cx.listener(|r, _: &TabPrev, w, cx| r.note_tab(-1, w, cx)))
            .on_key_down(cx.listener(Self::note_key))
            .on_mouse_down(MouseButton::Left, cx.listener(|r, ev: &MouseDownEvent, w, cx| {
                w.prevent_default();
                r.place_note(r.note_point((ev.position.x.into(), ev.position.y.into())), w, cx);
                cx.stop_propagation();
            }));
        let hint = |text: &'static str, error: bool, bottom: bool| {
            div().absolute().left_0().right_0().px(px(space::S)).flex().justify_center()
                .when(bottom, |d| d.bottom(px(space::M))).when(!bottom, |d| d.top(px(space::M)))
                .child(div().bg(t.pill).border_1().border_color(if error { t.err } else { t.stroke2 })
                    .rounded(px(radius::CARD)).px(px(space::M)).py(px(space::S)).text_size(px(type_::caption::SIZE))
                    .text_color(if error { t.err } else { t.text }).child(text))
        };
        if let Some(spot) = e.spot {
            let (_, layout) = self.t.layout.as_ref()?;
            let page = layout.pages.get(spot.page as usize)?;
            let &(pw, ph) = self.t.doc.as_ref()?.pages.get(spot.page as usize)?;
            let (fx, fy) = spot.in_view(self.t.rot);
            let x = self.left + (page.x as f64 - self.t.scroll.0 + fx as f64 * page.w as f64) as f32 / self.scale;
            let y = (page.y as f64 - self.t.scroll.1 + fy as f64 * page.h as f64) as f32 / self.scale;
            let scale = (page.w as f32 / self.scale) / if self.t.rot.is_multiple_of(2) { pw } else { ph };
            let font_size = (e.size as f32 * scale).clamp(type_::body::SIZE, 72.);
            let line_height = font_size * 1.35;
            let content = e.input.read(cx).content.clone();
            let mut width = 0f32;
            let mut lines = 0;
            for line in content.split('\n') {
                let run = gpui::TextRun { len: line.len(), font: gpui::font(font::TEXT[2]), color: t.text,
                    background_color: None, underline: None, strikethrough: None };
                let shaped = w.text_system().shape_line(line.to_owned().into(), px(font_size), &[run], None);
                width = width.max(shaped.width.into());
                lines += 1;
            }
            let bar_h = if self.win.0 < 184. + 2. * space::XS { 48. + 2. * space::XXS } else { control::CONTROL_HEIGHT };
            let layout = arrange(self.win, (x, y), (width + space::S, line_height * lines as f32),
                (if e.old.is_some() { 276. } else { 252. }, bar_h + 2. * space::XS + 2.));
            let field = div().id("pdf-text-field").absolute().occlude()
                .left(px(layout.x)).top(px(layout.y)).w(px(layout.w)).h(px(layout.h)).p(px(space::XS))
                .flex().font_family(font::TEXT[2]).text_size(px(font_size)).line_height(px(line_height))
                .bg(t.pill).rounded(px(radius::CONTROL)).border_1().border_color(if e.error.is_some() { t.err } else { t.accent_fg })
                .on_mouse_down(MouseButton::Left, cx.listener(|r, _, _, cx| {
                    if let Some(e) = &mut r.note { e.key = None; }
                    cx.stop_propagation();
                }))
                .child(e.input.clone());
            overlay = overlay.child(field).child(self.note_controls(e, &layout, t, cx));
            let bottom = layout.y < self.win.1 / 2.;
            if let Some(message) = e.error {
                overlay = overlay.child(hint(message, true, bottom));
            } else if self.win.1 > 200. && self.win.0 > 310. && content.is_empty() {
                overlay = overlay.child(hint("Click to move  ·  Shift+Enter for a new line", false, bottom));
            }
        } else {
            overlay = overlay.child(hint("Click a page to add text  ·  Esc to cancel", false, false));
        }
        if e.pending.is_some() {
            // A slow PDF must not accept further input after handing off the draft.
            overlay = overlay.child(div().absolute().inset_0().occlude().cursor_default());
        }
        Some(overlay.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_text_follows_the_current_view() {
        for turn in 0..4 {
            for view in 0..4 {
                let mut spot = Spot { page: 0, at: (0.25, 0.5), turn };
                let (x, y) = spot.in_view(view);
                let (w, h) = if view % 2 == 0 { (400., 600.) } else { (600., 400.) };
                spot.nudge(view, (400., 600.), -2., 1.);
                let (nx, ny) = spot.in_view(view);
                assert!(((nx - x) * w + 2.).abs() < 0.001 && ((ny - y) * h - 1.).abs() < 0.001);
                assert_eq!(spot.turn, turn);
            }
        }
    }

    #[test]
    fn controls_do_not_hide_the_draft_at_page_edges() {
        for (w, h) in [(125., 102.), (280., 150.), (900., 800.)] {
            for at in [(0., 0.), (w, 0.), (w, h), (0., h), (w * 0.5, h * 0.5)] {
                for text in [(30., 24.), (2000., 2400.)] {
                    let r = arrange((w, h), at, text, (276., 62.));
                    assert!(r.x >= 0. && r.x + r.w <= w && r.y >= 0. && r.y + r.h <= h);
                    assert!(r.bar_x >= 0. && r.bar_x + r.bar_w <= w && r.bar_y >= 0. && r.bar_y + r.bar_h <= h);
                    assert!(r.y + r.h <= r.bar_y || r.bar_y + r.bar_h <= r.y);
                }
            }
        }
    }
}
