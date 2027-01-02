//! Explicit page entry from the external foot or Ctrl+G.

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
            .occlude().h(px(36.)).pl(px(10.)).pr(px(10.)).rounded(px(crate::theme::tokens::radius::CARD))
            .bg(t.pill).border_1().border_color(t.stroke2)
            .flex().items_center().gap(px(4.))
            .when(self.view.0 >= 185., |d| d.child(div().text_size(px(12.)).text_color(t.text2).child("Page")))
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
}
