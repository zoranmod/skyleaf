//! The bar with the zoom and the page number.

use super::*;

impl Reader {
    pub(super) fn start_page_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.t.doc.is_none() || self.clean_controls_blocked() {
            return;
        }
        self.close_menus();
        self.t.page_edit = true;
        let n = (self.current_page() + 1).to_string();
        self.page_input.update(cx, |i, cx| i.set_text(&n, cx));
        let handle = gpui::Focusable::focus_handle(self.page_input.read(cx), cx);
        window.focus(&handle);
        cx.notify();
    }

    pub(super) fn end_page_edit(&mut self, go: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.t.page_edit {
            return;
        }
        self.t.page_edit = false;
        if go {
            let text = self.page_input.read(cx).content.to_string();
            let digits: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
            if let (Ok(n), Some(doc)) = (digits.parse::<usize>(), &self.t.doc) {
                let page = n.clamp(1, doc.pages.len()) - 1;
                self.go_to_page(page, cx);
            }
        }
        window.focus(&self.focus);
        cx.notify();
    }

    pub(super) fn page_editor(&self, t: &Theme, pages: usize, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("page-edit")
            .pl(px(6.0))
            .pr(px(10.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .when(self.clean, |d| {
                d.occlude().h(px(34.0)).pl(px(10.0)).rounded(px(crate::theme::tokens::radius::CARD)).bg(t.pill)
                    .border_1().border_color(t.stroke2)
                    .child(div().text_size(px(12.0)).text_color(t.text2).child("Page"))
            })
            .on_mouse_down_out(cx.listener(|this, _, w, cx| this.end_page_edit(false, w, cx)))
            .child(
                div()
                    .relative()
                    .w(px(48.0))
                    .h(px(32.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .rounded(px(crate::theme::tokens::radius::CONTROL))
                    .bg(with_alpha(t.text, 0.06))
                    .border_1()
                    .border_color(t.stroke2)
                    .font_family(NUM_FONT)
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(t.text)
                    .child(self.page_input.clone())
                    .child(field_line(self.field_on[1], t)),
            )
            .child(div().font_family(NUM_FONT).text_size(px(12.0)).text_color(t.text2).child(format!("/ {pages}")))
    }

    /// A transient toolbar in the clean window. It never changes document geometry.
    pub(super) fn clean_tools(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let pct = (self.t.zoom * 100.).round() as i32;
        let accent = t.accent_fg;
        let sign = |name: &'static str, on: bool| move |c: Hsla| icon(name, 17., if on { accent } else { c }).into_any_element();
        let minus = self.next_stop(-1).is_some();
        let plus = self.next_stop(1).is_some();
        capsule(div(), t, 40.).id("clean-tools").occlude().px(px(6.))
            .flex().justify_center().items_center().gap(px(2.))
            .child(self.ghost("dock-note", t, 32., 32., true, false, "Open notes (Ctrl+N)".into(),
                sign("document", false), cx, |r,w,cx| r.new_note(w,cx)))
            .child(self.ghost("dock-pin", t, 32., 32., true, false,
                if self.pinned { "Unpin (Ctrl+Shift+T)" } else { "Pin on top (Ctrl+Shift+T)" }.into(),
                sign("pin", self.pinned), cx, |r,_,cx| r.toggle_pin(cx)))
            .child(div().mx(px(3.)).w(px(1.)).h(px(16.)).bg(t.stroke2))
            .child(self.ghost("dock-smaller", t, 32., 32., minus, false, "Smaller (Ctrl −)".into(),
                sign("minus", false), cx, |r,_,cx| r.zoom_step(-1,cx)))
            .child(self.ghost("dock-percent", t, 52., 32., true, false, "Actual size (Ctrl+0)".into(),
                move |c| figure(format!("{pct}%"), 12.5, c),
                cx, |r,_,cx| r.zoom_to(1.,None,cx)))
            .child(self.ghost("dock-larger", t, 32., 32., plus, false, "Larger (Ctrl +)".into(),
                sign("plus", false), cx, |r,_,cx| r.zoom_step(1,cx)))
            .child(self.ghost("dock-fit", t, 32., 32., true, false, "Fit (Ctrl+9)".into(),
                sign("fit-page", self.t.fit == Fit::Page), cx, |r,_,cx| r.set_fit(Fit::Page,cx)))
    }

    pub(super) fn size_bar(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let pct = (self.t.zoom * 100.0).round() as i32;
        let photo = self.t.photo.as_ref();
        let pages = photo.map_or_else(|| self.t.doc.as_ref().map_or(0, |d| d.pages.len()), |p| p.folder.len());
        let page = photo.map_or_else(|| self.current_page() + 1, |p| p.index + 1);
        let room = self.view.0 / 280.0;
        let scale = self.ui_scale().min(room).max(0.75);
        let button = (theme::tokens::size::ICON_BUTTON * scale).round();
        let sep = || div().w(px(1.0)).h(px(16.0 * scale)).mx(px(4.0)).flex_none().bg(t.stroke2);
        let num = move |s: String, c: Hsla| figure(s, 12.5 * scale.max(0.85), c);
        let sign = |name: &'static str| move |c: Hsla| icon(name, 17. * scale, c).into_any_element();
        // One sign for the fit: it shows the one in use, and a second click changes page for width.
        let to_width = photo.is_none() && self.t.fit == Fit::Page;
        let fitted = matches!(self.t.fit, Fit::Page | Fit::Width);
        let fit_sign = if self.t.fit == Fit::Width { "fit-width" } else { "fit-page" };
        let accent = t.accent_fg;
        capsule(div(), t, button + 8.0)
            .id("sizebar")
            .occlude()
            .flex()
            .items_center()
            .px(px(6.0))
            .gap(px(2.0))
            .child(self.ghost("fit", t, button, button, true, false,
                if photo.is_some() { "Fit photo (Ctrl+9)" } else if to_width { "Fit width" } else { "Fit page (Ctrl+9)" }.into(),
                move |c| icon(fit_sign, 17. * scale, if fitted { accent } else { c }).into_any_element(), cx,
                move |this, _, cx| this.set_fit(if to_width { Fit::Width } else { Fit::Page }, cx)))
            .child(sep())
            .child(self.ghost("smaller", t, button, button, self.next_stop(-1).is_some(), false, "Smaller (Ctrl −)".into(),
                sign("minus"), cx, |this, _, cx| this.zoom_step(-1, cx)))
            .child(self.ghost("percent", t, 52.0 * scale, button, true, false, format!("Actual size is 100% (Ctrl+0); now {pct}%"),
                move |c| num(format!("{pct}%"), c), cx, |this, _, cx| this.zoom_to(1.0, None, cx)))
            .child(self.ghost("larger", t, button, button, self.next_stop(1).is_some(), false, "Larger (Ctrl +)".into(),
                sign("plus"), cx, |this, _, cx| this.zoom_step(1, cx)))
            .child(sep())
            .child(if photo.is_some() {
                div().px(px(8.)).child(num(format!("{page} / {pages}"), t.text2)).into_any_element()
            } else if self.t.page_edit {
                self.page_editor(t, pages, cx).into_any_element()
            } else {
                self.ghost("page", t, 64.0 * scale, button, true, false, "Go to page (Ctrl+G)".into(),
                    move |c| div().px(px(8.0)).child(num(format!("{page} / {pages}"), c)).into_any_element(), cx,
                    |this, w, cx| this.start_page_edit(w, cx))
                    .into_any_element()
            })
    }
}
