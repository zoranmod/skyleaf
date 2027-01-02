//! Start, print and file-open errors keep a caption in the client. PDF and
//! photo sheets delegate all window controls to the external title row.

use super::*;

impl Reader {
    pub(super) fn ui_scale(&self) -> f32 { self.settings.ui_size as f32 / 100.0 }

    pub(super) fn normal_title_h(&self) -> f32 {
        if self.document_sheet() { 0. } else { crate::one_app::heights(self.settings.ui_size).0.max(36) as f32 }
    }

    pub(super) fn title_bar(&self, t: &Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let b = (theme::tokens::size::ICON_BUTTON * self.ui_scale()).round().max(24.);
        let glyph = (18. * self.ui_scale()).round().clamp(10., b - 6.);
        let max_glyph = if window.is_maximized() { "restore" } else { "maximize" };
        let caption = |id: &'static str, name: &'static str, area: WindowControlArea, close: bool| {
            div().id(id).w(px(theme::tokens::size::CAPTION_BUTTON_WIDTH)).h_full().flex_none()
                .flex().items_center().justify_center().group(theme::TILE_GROUP)
                .window_control_area(area)
                .child(caption_sign(name, close, t, window.is_window_active()))
        };
        let title = if self.print_only { "Print with Skyleaf".to_string() }
            else if self.t.password.is_some() || self.t.error.is_some() { Self::tab_name(&self.t) }
            else { "Skyleaf".to_string() };
        div().h(px(self.normal_title_h())).w_full().flex().flex_none().items_center()
            .child(div().h_full().flex_1().min_w_0().flex().items_center().pl(px(12.))
                .window_control_area(WindowControlArea::Drag)
                .gap(px(8.)).child(logo(18.))
                .child(div().min_w_0().truncate().text_color(t.text).text_size(px(13.)).child(title)))
            .when(!self.print_only, |d| d.child(self.ghost("more", t, b, b, !self.modal_open(), self.more,
                "More (F10)".into(), |c| toolbar_icon("more", glyph, c, self.scale), cx, |this, w, cx| {
                    let just_closed = this.more_closed.is_some_and(|c| c.elapsed() < Duration::from_millis(200));
                    this.more = !this.more && !just_closed;
                    this.menu = None;
                    this.tab_menu = false;
                    if this.more { this.focus_menu(false, w, cx); }
                    cx.notify();
                })))
            .child(caption("min", "minimize", WindowControlArea::Min, false))
            .child(caption("max", max_glyph, WindowControlArea::Max, false))
            .child(caption("close", "close", WindowControlArea::Close, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_zoom_is_independent_of_the_previous_fit() {
        use crate::settings::DefaultZoom;
        for z in [Zoom::Page, Zoom::Width, Zoom::Fixed(1.25)] {
            assert_eq!(Reader::opening_zoom(DefaultZoom::Page, z), (Fit::Page, 1.0));
            assert_eq!(Reader::opening_zoom(DefaultZoom::Width, z), (Fit::Width, 1.0));
        }
        assert_eq!(Reader::opening_zoom(DefaultZoom::Last, Zoom::Fixed(1.25)), (Fit::Free, 1.25));
        assert_eq!(Reader::opening_zoom(DefaultZoom::Last, Zoom::Page), (Fit::Page, 1.0));
    }
}
