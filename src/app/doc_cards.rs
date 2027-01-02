//! The cards in place of a document: its password, or why it did not open.

use super::*;

impl Reader {
    pub(super) fn submit_password(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = &self.t.password else { return };
        let pw = self.pw_input.read(cx).content.to_string();
        if pw.is_empty() {
            return;
        }
        let path = prompt.path.clone();
        self.pw_input.update(cx, |i, cx| i.set_text("", cx));
        self.open_with(path, Some(pw), cx);
    }

    pub(super) fn cancel_password(&mut self, cx: &mut Context<Self>) {
        self.pw_input.update(cx, |i, cx| i.set_text("", cx));
        if self.t.opening.take().is_some() {
            // (a late answer for it finds no tab and is closed)
            let id = std::mem::take(&mut self.t.opening_id);
            self.worker.close(id);
        }
        if let Some(p) = self.t.password.take() {
            self.focus_pw = false;
            self.focus_doc = true;
            self.t.error = Some((OpenError::Password, p.path));
            cx.notify();
        }
    }

    /// A paper-sized window may be smaller than a dialog. Let the whole card scroll,
    /// keeping its normal layout and focus target inside the viewport.
    pub(super) fn fit_clean_card(&self, id: &'static str, width: f32, card: Stateful<Div>) -> AnyElement {
        if !self.clean || (width >= 400.0 && self.win.1 >= 320.0) {
            return card.into_any_element();
        }
        self.scroll_card(id, width, 400.0, None, card)
    }

    /// The buttons are at the bottom. Keyboard navigation can bring them
    /// back into view even in a short landscape window.
    pub(super) fn scroll_card(&self, id: &'static str, width: f32, max_w: f32, scroll: Option<&gpui::ScrollHandle>, card: Stateful<Div>) -> AnyElement {
        let height = (self.win.1 - self.top_h() - 8.0).max(1.0);
        if scroll.is_some() && width >= max_w + 32.0 && height >= 520.0 {
            return card.into_any_element();
        }
        div().id(id).occlude()
            .w(px((width - 8.0).clamp(1.0, max_w)))
            .max_h(px(height))
            .overflow_y_scroll()
            .when_some(scroll, |d, s| d.track_scroll(s))
            .child(card.block_mouse_except_scroll().w_full().p(px(if width < 200.0 { 6.0 } else { 12.0 })))
            .into_any_element()
    }

    /// Tab in the password card: the field, Cancel, Open, round (`by` 1 forward, 2 back).
    fn pw_tab(&mut self, by: u8, window: &mut Window, cx: &mut Context<Self>) {
        let field = gpui::Focusable::focus_handle(self.pw_input.read(cx), cx);
        let at = if field.is_focused(window) { 0 } else { self.pw_key.unwrap_or(0) };
        let next = (at + by) % 3;
        if next == 0 {
            self.pw_key = None;
            window.focus(&field);
        } else {
            self.pw_key = Some(next);
            window.focus(&self.pw_focus);
        }
        cx.notify();
    }

    pub(super) fn password_card(&self, t: &Theme, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let prompt = self.t.password.as_ref()?;
        let name = file_name(&prompt.path);
        let narrow = self.clean && self.view.0 < 225.0;
        Some(
            div().absolute().inset_0().flex().items_center().justify_center().pb(px(self.top_h())).child(self.fit_clean_card("password-scroll", self.view.0,
                div()
                    .id("password")
                    .occlude()
                    .track_focus(&self.pw_focus)
                    .key_context("PwCard")
                    .on_action(cx.listener(|r, _: &TabNext, w, cx| r.pw_tab(1, w, cx)))
                    .on_action(cx.listener(|r, _: &TabPrev, w, cx| r.pw_tab(2, w, cx)))
                    .on_action(cx.listener(|r, _: &DialogRun, _, cx| match r.pw_key {
                        Some(1) => r.cancel_password(cx),
                        Some(2) => r.submit_password(cx),
                        _ => {}
                    }))
                    .on_mouse_down(MouseButton::Left, cx.listener(|r, _, _, _| r.pw_key = None))
                    // (Space on a button; not bound as a key, so the field still types spaces)
                    .on_key_down(cx.listener(|r, ev: &gpui::KeyDownEvent, _, cx| {
                        if ev.keystroke.key == "space" && r.pw_key.is_some() {
                            match r.pw_key {
                                Some(1) => r.cancel_password(cx),
                                _ => r.submit_password(cx),
                            }
                            cx.stop_propagation();
                        }
                    }))
                    .w(px(400.0))
                    .p(px(24.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .rounded(px(crate::theme::tokens::radius::WINDOW))
                    .bg(t.pill)
                    .border_1()
                    .border_color(t.stroke2)
                    .shadow(vec![BoxShadow { color: t.shadow2, offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.) }])
                    .child(div().flex().items_center().gap(px(8.0))
                        .child(icon("lock", 20.0, t.accent_fg))
                        .child(div().when(narrow, |d| d.flex_1().min_w_0()).font_family(DISPLAY_FONT).text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("This PDF is protected")))
                    .child(div().text_size(px(13.0)).line_height(px(20.0)).text_color(t.text2).child(format!("Enter the password to open {name}.")))
                    .child(
                        div()
                            .mt(px(8.0))
                            .h(px(32.0))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .rounded(px(crate::theme::tokens::radius::CONTROL))
                            .relative()
                            .bg(with_alpha(t.text, 0.05))
                            .border_1()
                            .border_color(if prompt.wrong { t.err } else { t.stroke2 })
                            .text_size(px(13.0))
                            .line_height(px(20.0))
                            .text_color(t.text)
                            .child(self.pw_input.clone())
                            .child(field_line(self.field_on[2] && !prompt.wrong, t)),
                    )
                    .when(prompt.wrong, |d| d.child(error_line(t, "That password didn't work. Try again.", 12.0)))
                    .child(
                        div()
                            .mt(px(12.0))
                            .flex()
                            .justify_end()
                            .when(narrow, |r| r.flex_col())
                            .gap(px(8.0))
                            .child(key_ring(self.ghost("pw-cancel", t, 80.0, 32.0, true, false, "Esc".into(),
                                |c| div().px(px(12.0)).text_size(px(13.0)).text_color(c).child("Cancel").into_any_element(), cx,
                                |this, _, cx| this.cancel_password(cx)).when(narrow, |b| b.min_w_0()), self.pw_key == Some(1), crate::theme::tokens::radius::CONTROL, t))
                            .child(key_ring(
                                primary_look(
                                    div()
                                        .id("pw-open")
                                        .h(px(32.0))
                                        .px(px(20.0))
                                        .flex()
                                        .items_center()
                                        .when(narrow, |b| b.px(px(4.0)).justify_center()),
                                    t,
                                )
                                    .child("Open")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.submit_password(cx))),
                                self.pw_key == Some(2),
                                crate::theme::tokens::radius::CONTROL,
                                t,
                            )),
                    ),
            )),
        )
    }

    pub(super) fn error_card(&self, t: &Theme, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (err, path) = self.t.error.as_ref()?;
        let name = file_name(path);
        // (an error: the warning sign and its title in red, D23; a locked PDF is not an error)
        let failed = *err != OpenError::Password;
        let glyph = if failed { "warn" } else { "lock" };
        Some(
            div().absolute().inset_0().flex().items_center().justify_center().pb(px(self.top_h())).child(self.fit_clean_card("error-scroll", self.view.0,
                div()
                    .id("error")
                    .occlude()
                    .w(px(420.0))
                    .p(px(24.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .rounded(px(crate::theme::tokens::radius::WINDOW))
                    .bg(t.pill)
                    .border_1()
                    .border_color(t.stroke2)
                    .shadow(vec![BoxShadow { color: t.shadow2, offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.) }])
                    .child(div().flex().items_center().gap(px(8.0))
                        .child(icon(glyph, 20.0, if failed { t.err } else { t.accent_fg }))
                        .child(div().flex_1().min_w_0().whitespace_normal().font_family(DISPLAY_FONT).text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).text_color(if failed { t.err } else { t.text }).child(err.title())))
                    .child(div().text_size(px(13.0)).line_height(px(20.0)).text_color(t.text2).child(err.detail()))
                    .child(div().text_size(px(12.0)).text_color(t.text3).truncate().child(name))
                    .child(div().mt(px(12.0)).flex().justify_end().child(self.primary_button("open-other", "Open a file", t, cx)
                        .when(self.clean && self.view.0 < 180.0, |b| b.px(px(4.0)).h_auto().min_h(px(32.0))))),
            )),
        )
    }
}
