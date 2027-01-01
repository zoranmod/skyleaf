//! The title bar with its tabs and buttons.

use super::*;

/// The title bar: compact, as Windows 11 draws its own (a multiple of 4, so that it is a whole
/// number of device pixels at 125, 150 and 175 % too and pages stay on the pixel grid).
const TITLE_H: f32 = 36.0;

/// Symmetric rails keep the document at the window centre, independent of
/// how many commands are enabled. Reserve the native caption hit areas first.
pub(super) struct TitleFit {
    pub(super) button: f32,
    pub(super) caption: f32,
    pub(super) rail: f32,
    pub(super) theme: bool,
    pub(super) opacity: bool,
    pub(super) tabs: std::ops::Range<usize>,
    pub(super) more: bool,
    pub(super) plus: bool,
}

impl TitleFit {
    pub(super) fn new(width: f32, size: f32, count: usize, current: usize, tools: usize, pinned: bool) -> Self {
        let n = count.max(1);
        let button = (theme::tokens::size::ICON_BUTTON * size).round().clamp(24.0, ((width - 120.0) / 13.0).floor().max(24.0));
        let caption = if width < 560.0 { theme::tokens::size::TITLE_BAR_HEIGHT } else { theme::tokens::size::CAPTION_BUTTON_WIDTH };
        let step = button + 2.0;
        let left = 8.0 + tools as f32 * step;
        let right = 8.0 + 3.0 * caption + step;
        let theme = width >= 2.0 * (right + step).max(left) + 144.0;
        let right = right + if theme { step } else { 0. };
        let opacity = pinned && width >= 2. * (right + step).max(left) + 144.;
        let rail = left.max(right + if opacity { step } else { 0. });
        let room = (width - rail * 2.0 - 8.0).max(0.0);
        let more = n > 1 && room < n as f32 * 66.0;
        let shown = if more { (((room - step) / 66.0) as usize).clamp(1, n - 1) } else { n };
        let first = current.saturating_sub(shown / 2).min(n - shown);
        Self { button, caption, rail, theme, opacity, tabs: first..first + shown, more,
            // The Open button is always present. Reserve the second shortcut for roomy strips.
            plus: n > 1 && room >= n as f32 * 186.0 + step }
    }
}

impl Reader {
    pub(super) fn ui_scale(&self) -> f32 { self.settings.ui_size as f32 / 100.0 }

    pub(super) fn title_height(ui_size: u8) -> f32 {
        TITLE_H.max((theme::tokens::size::ICON_BUTTON * (ui_size as f32 / 100.)).round() + 4.0)
    }

    pub(super) fn normal_title_h(&self) -> f32 { Self::title_height(self.settings.ui_size) }

    pub(super) fn title_fit(&self) -> TitleFit {
        let tools = 3 + usize::from(self.tabs.len() >= 2) + usize::from(self.split.is_some()) + usize::from(self.sidebar_wanted());
        TitleFit::new(self.win.0, self.ui_scale(), self.tabs.len(), self.cur, tools, self.pinned)
    }

    pub(super) fn title_bar(&self, t: &Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fit = self.title_fit();
        let b = fit.button;
        let interactive = !self.print_only && !self.modal_open();
        let glyph = (16.0 * self.ui_scale()).round().clamp(10.0, b - 6.0);
        let has_doc = self.t.doc.is_some();
        let max_glyph = if window.is_maximized() { "restore" } else { "maximize" };
        let caption = |id: &'static str, name: &'static str, area: WindowControlArea, close: bool| {
            // Keep native hit testing across the entire button, including the quiet space around the tile.
            div().id(id).w(px(fit.caption)).h(px(theme::tokens::size::TITLE_BAR_HEIGHT)).flex_none()
                .flex().items_center().justify_center().group(theme::TILE_GROUP)
                .window_control_area(area)
                .child(caption_sign(name, close, t, window.is_window_active()))
        };
        let drag = || div().h_full().flex_1().min_w_0().window_control_area(WindowControlArea::Drag);
        let title = if self.print_only { "Print with Skyleaf".to_string() }
            else if self.t.doc.is_none() && self.t.photo.is_none() && self.t.opening.is_none()
                && self.t.password.is_none() && self.t.error.is_none() { "Skyleaf".to_string() }
            else { Self::tab_name(&self.t) };
        div().h(px(self.normal_title_h())).w_full().flex().flex_none().items_center()
            .child(div().flex().items_center().h_full().flex_none().w(px(fit.rail)).pl(px(6.0)).gap(px(2.0))
                .when(!self.print_only, |d| d
                    .when(self.tabs.len() >= 2, |d| {
                        d.child(self.ghost("split", t, b, b, interactive, self.split.is_some(),
                            "Two side by side (Ctrl+Shift+S)".into(),
                            |c| toolbar_icon("split", glyph, c, self.scale), cx, |this, _, cx| this.toggle_split(cx)))
                    })
                    .when(self.split.is_some(), |d| {
                        let on = self.split.is_some_and(|s| s.sync);
                        d.child(self.ghost("sync", t, b, b, interactive, on,
                            if on { "Sync scroll: on (Ctrl+Shift+L)" } else { "Sync scroll: scroll both together (Ctrl+Shift+L)" }.into(),
                            |c| toolbar_icon("link", glyph, c, self.scale), cx, |this, _, cx| this.toggle_sync(cx)))
                    })
                    .when(self.sidebar_wanted(), |d| {
                        d.child(self.ghost("sidebar", t, b, b, interactive, self.sidebar_open(),
                            if self.sidebar_open() { "Hide sidebar (F9)" } else { "Show sidebar (F9)" }.into(),
                            |c| toolbar_icon("sidebar", glyph, c, self.scale), cx, |this, _, cx| this.toggle_sidebar(cx)))
                    })
                    .when(self.t.photo.is_some(), |d| d.child(self.ghost("turn", t, b, b,
                        interactive && self.photo_ready(), false, "Rotate right (Ctrl+R)".into(),
                        |c| toolbar_icon("rotate-right", glyph, c, self.scale), cx, |this, _, cx| this.rotate(1, cx))))
                    .when(has_doc, |d| d.child(self.ghost("find", t, b, b, interactive, self.t.find.open, "Find (Ctrl+F)".into(),
                        |c| toolbar_icon("search", glyph, c, self.scale), cx, |this, w, cx| {
                            if this.t.find.open { this.close_find(w, cx) } else { this.open_find(w, cx) }
                        })))
                    .child(self.ghost("open", t, b, b, interactive, false, "Open a file (Ctrl+O)".into(),
                        |c| toolbar_icon("open", glyph, c, self.scale), cx, |this, w, cx| this.ask_open(w, cx)))
                    .when(has_doc || self.t.photo.is_some(), |d| d.child(self.ghost("print", t, b, b, (interactive || self.print.is_some()) && !self.printing && (self.t.doc.as_ref().is_some_and(|d| d.can_print) || self.photo_ready()), self.print.is_some(),
                        if self.print.is_some() { "Close print (Esc)" } else if self.t.doc.as_ref().is_some_and(|d| !d.can_print) { "This PDF doesn't allow printing" } else { "Print (Ctrl+P)" }.into(),
                        |c| toolbar_icon("print", glyph, c, self.scale), cx, |this, _, cx| this.ask_print(cx))))
                ).child(drag()))
            .when(self.tabs.len() < 2 || !interactive, |d| d.child(
                div().h_full().min_w_0().flex_1().flex().items_center().justify_center().gap(px(6.0))
                    .window_control_area(WindowControlArea::Drag)
                    .when(self.t.dirty, |d| d.child(div().size(px(7.0)).rounded_full().bg(t.accent_fg)))
                    .child(div().min_w_0().truncate().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text).child(title))))
            .when(self.tabs.len() >= 2 && interactive, |d| d.child(self.tab_strip(t, &fit, cx)))
            .child(div().flex().h_full().items_center().w(px(fit.rail)).flex_none().child(drag())
                .when(!self.print_only, |d| d.child(div().flex().items_center().gap(px(2.0)).mr(px(6.0))
                    .when(fit.opacity, |d| {
                        d.child(self.ghost("opacity", t, b, b, interactive, self.opacity.is_some(),
                            format!("Pinned opacity · {}%", self.pin_percent()),
                            |c| toolbar_icon("fade", glyph, c, self.scale), cx, |r, _, cx| r.show_opacity(cx)))
                    })
                    .child(self.ghost("more", t, b, b, interactive, self.more, "More (F10)".into(),
                        |c| toolbar_icon("more", glyph, c, self.scale), cx, |this, w, cx| {
                            let just_closed = this.more_closed.is_some_and(|c| c.elapsed() < Duration::from_millis(200));
                            this.more = !this.more && !just_closed;
                            this.menu = None;
                            this.tab_menu = false;
                            if this.more {
                                this.focus_menu(false, w, cx);
                            }
                            cx.notify();
                        }))
                    .when(fit.theme, |d| {
                        d.child(self.ghost("theme", t, b, b, interactive, false,
                            format!("{} theme · Switch to {}", self.settings.theme.name(), self.settings.theme.next().name()),
                            |c| toolbar_icon(self.settings.theme.glyph(), glyph, c, self.scale), cx, |this, _, cx| this.cycle_theme(cx)))
                    })
                ))
                .child(caption("min", "minimize", WindowControlArea::Min, false))
                .child(caption("max", max_glyph, WindowControlArea::Max, false))
                .child(caption("close", "close", WindowControlArea::Close, true)))
            .into_any_element()
    }

    fn tab_strip(&self, t: &Theme, fit: &TitleFit, cx: &mut Context<Self>) -> impl IntoElement {
        let n = self.tabs.len();
        let extra = if fit.more || fit.plus { fit.button + 2.0 } else { 0.0 };
        let width = ((self.win.0 - fit.rail * 2.0 - 8.0 - extra) / fit.tabs.len() as f32 - 2.0).clamp(64.0, 184.0);
        let tab = |i: usize, cx: &mut Context<Self>| {
            let state = if i == self.cur { &self.t } else { &self.tabs[i] };
            let name = Self::tab_name(state);
            let active = i == self.cur;
            let beside = self.split.is_some_and(|s| s.other == i);
            let busy = state.opening.is_some();
            let (chosen, text, text2, accent) = (t.chosen, t.text, t.text2, t.accent_fg);
            // (the chosen document tab stays quiet, as a browser's; Settings' tabs are the filled ones)
            let (tile, close_tile) = (t.hover_tile(false, false), t.hover_tile(true, true));
            let group: SharedString = format!("tab{i}").into();
            // Reserve both insets, the close target and gaps before GPUI measures the text.
            let mark = state.dirty || width >= 104.0;
            let label_width = width - 8.0 - 24.0 - 4.0 - if mark { 14.0 + 4.0 } else { 0.0 };
            div()
                .id(("tab", i))
                .group(group.clone())
                .h(px(28.0))
                .w(px(width))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.0))
                .pl(px(6.0))
                .pr(px(2.0))
                .rounded(px(crate::theme::tokens::radius::CONTROL))
                .when(active, move |d| {
                    d.bg(chosen).shadow(vec![BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(2.), spread_radius: px(0.) }])
                })
                .when(beside, move |d| d.bg(with_alpha(chosen, chosen.a * 0.45)))
                .when(!active, move |d| d.hover(move |s| tile.on(s)))
                .when(!state.dirty && mark, |d| d.child(logo(14.0)))
                // a document with unsaved changes: a dot instead of the leaf
                .when(state.dirty, |d| {
                    d.child(
                        div().size(px(14.0)).flex_none().flex().items_center().justify_center().child(
                            div().size(px(7.0)).rounded_full().bg(if active { accent } else { with_alpha(text2, 0.6) }),
                        ),
                    )
                })
                .child(
                    div()
                        .w(px(label_width))
                        .truncate()
                        .text_size(px(12.0))
                        .text_color(if active || beside { text } else { text2 })
                        .when(busy, |d| d.opacity(0.6))
                        .child(name.clone()),
                )
                .child(
                    div()
                        .id(("tab-close", i))
                        .size(px(24.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(crate::theme::tokens::radius::CONTROL))
                        .when(!active, |d| d.invisible().group_hover(group.clone(), |s| s.visible()))
                        // (closing: the red tile, D21)
                        .group(crate::theme::TILE_GROUP)
                        .hover(move |s| close_tile.on(s))
                        .child(icon_on("close", 12.0, text2, close_tile.ink))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.request_close_tab(i, cx);
                        })),
                )
                .tooltip(tip(name, t))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.switch_to(i, cx)))
                .on_mouse_up(MouseButton::Middle, cx.listener(move |this, _, _, cx| this.request_close_tab(i, cx)))
        };
        let hidden = n - fit.tabs.len();
        let tabs: Vec<_> = fit.tabs.clone().map(|i| tab(i, cx)).collect();
        div()
            .h_full()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .child(div().h_full().flex_1().min_w_0().window_control_area(WindowControlArea::Drag))
            // (clipped: a tab never runs under the buttons beside it)
            .child(div().flex().flex_shrink().min_w_0().overflow_x_hidden().items_center().gap(px(2.0)).children(tabs))
            .when(fit.more, |d| {
                d.child(self.ghost("all-tabs", t, fit.button, fit.button, true, self.tab_menu, format!("All tabs ({hidden} more)"),
                    |c| icon("down", 16.0, c).into_any_element(), cx, |this, w, cx| {
                        let just_closed = this.more_closed.is_some_and(|c| c.elapsed() < Duration::from_millis(200));
                        this.tab_menu = !this.tab_menu && !just_closed;
                        this.more = false;
                        this.menu = None;
                        if this.tab_menu {
                            this.focus_menu(false, w, cx);
                        }
                        cx.notify();
                    }))
            })
            .when(fit.plus, |d| {
                d.child(self.ghost("new-tab", t, fit.button, fit.button, true, false, "Open a file (Ctrl+O)".into(),
                    |c| icon("plus", 16.0, c).into_any_element(), cx, |this, w, cx| this.ask_open(w, cx)))
            })
            .child(div().h_full().flex_1().min_w_0().window_control_area(WindowControlArea::Drag))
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

    #[test]
    fn keep_names_before_showing_a_second_open_button() {
        let regular = TitleFit::new(786.0, 1.0, 2, 0, 5, false);
        assert!(!regular.plus && !regular.more);
        assert!(TitleFit::new(1200.0, 1.0, 2, 0, 5, false).plus);
    }

    #[test]
    fn pinned_control_only_takes_spare_space() {
        assert!(!TitleFit::new(920., 1., 1, 0, 3, false).opacity);
        assert!(!TitleFit::new(420., 1., 1, 0, 3, true).opacity);
        let fit = TitleFit::new(920., 1., 1, 0, 3, true);
        assert!(fit.opacity && fit.theme);
        assert!(fit.rail >= 3. * fit.caption + 3. * (fit.button + 2.));
    }

    #[test]
    fn keep_current_tab_and_click_targets_at_every_size() {
        for width in [420., 460., 560., 720., 1200.] {
            for size in [0.5, 1., 1.5] {
                for count in [1, 2, 9, 50] {
                    let f = TitleFit::new(width, size, count, count - 1, 6, true);
                    assert!(f.button >= 24.0 && f.tabs.contains(&(count - 1)));
                    assert!(2.0 * f.rail + 64.0 + if f.more { f.button } else { 0.0 } <= width);
                    assert_eq!(f.more, f.tabs.len() < count);
                }
            }
        }
    }
}
