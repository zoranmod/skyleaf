//! The pieces the window is made of: buttons, icons, tips, fields.

use super::*;

/// A small, non-interactive position indicator for short menus and Settings.
/// The scroll handle has the measured viewport and content extent at paint time.
pub(super) fn overflow_thumb(scroll: &gpui::ScrollHandle, tint: Hsla) -> impl IntoElement {
    let scroll = scroll.clone();
    canvas(|_, _, _| (), move |bounds, _, window, _| {
        let h = f32::from(bounds.size.height);
        let extra = f32::from(scroll.max_offset().height);
        if h < 8. || extra < 1. { return; }
        let thumb = (h * h / (h + extra)).clamp(8., h);
        let travel = (-f32::from(scroll.offset().y) / extra).clamp(0., 1.);
        let y = bounds.origin.y + px(((h - thumb) * travel).round());
        let rect = Bounds::new(point(bounds.origin.x, y), size(bounds.size.width, px(thumb)));
        window.paint_quad(gpui::fill(rect, tint).corner_radii(px(theme::tokens::radius::SCROLL_THUMB)));
    })
    .absolute().top(px(6.)).bottom(px(6.)).right(px(1.)).w(px(3.))
}

/// "Skyleaf 0.3.2 · 29 Nov 2026": the version and the day it was built.
pub(super) fn version_label() -> String {
    format!("Skyleaf {} · {}", env!("CARGO_PKG_VERSION"), env!("SKYLEAF_BUILD_DATE"))
}

pub(super) fn with_alpha(mut c: Hsla, a: f32) -> Hsla {
    c.a = a;
    c
}

fn lighter(mut c: Hsla, by: f32) -> Hsla {
    c.l = (c.l + by).min(1.0);
    c
}

/// `c` with `a` (0 to 1) of white over it.
fn whiten(c: Hsla, a: f32) -> Hsla {
    let mut r: gpui::Rgba = c.into();
    r.r += (1.0 - r.r) * a;
    r.g += (1.0 - r.g) * a;
    r.b += (1.0 - r.b) * a;
    r.into()
}

/// The primary button's look (Sky design D22): white words, 12 px semibold, on `fill` with a
/// slight top light and a darker bottom edge; under the pointer a little whiter, with the glow.
pub(crate) fn primary_look(d: Stateful<Div>, t: &Theme) -> Stateful<Div> {
    let fill = t.fill;
    let tile = t.hover_tile(false, true);
    let lit = whiten(fill, crate::theme::tokens::hover_tile::PRIMARY_HOVER_WHITE_ALPHA / 255.0);
    d.rounded(px(crate::theme::tokens::radius::CONTROL))
        .bg(linear_gradient(180., linear_color_stop(whiten(fill, 0.06), 0.), linear_color_stop(fill, 1.)))
        .border_1()
        .border_color(lighter(fill, -0.10))
        .text_color(t.fill_text)
        .text_size(px(crate::theme::tokens::type_::button::SIZE))
        .font_weight(FontWeight::SEMIBOLD)
        .hover(move |s| tile.on(s).bg(linear_gradient(180., linear_color_stop(whiten(lit, 0.06), 0.), linear_color_stop(lit, 1.))))
        .active(move |s| s.bg(lighter(fill, -0.04)))
}

/// A floating panel on the family's drawn glass (Sky design section 7): the backdrop under the
/// content, clipped to the panel's corners, a one-pixel hairline and the soft shadow of what
/// floats; solid `surface` where there is no backdrop. The caller places the returned box
/// (absolute, left, top, width, max height) and puts the content (scrolling if need be) inside.
pub(crate) fn glass_box(bd: Option<&crate::glass::Backdrop>, t: &Theme, radius: f32, scale: f32) -> Div {
    let lit = bd.is_some() && t.kind == theme::Kind::Dark;
    let edge = gpui::rgb(0xd4e5ff).into();
    let hairline = if lit { with_alpha(edge, 0.21) }
        else if t.dark() { with_alpha(gpui::white(), 30.0 / 255.0) } else { with_alpha(gpui::black(), 30.0 / 255.0) };
    // (the hairline and the contact line are one physical pixel, as Skyshot's, at any scale)
    let one = 1.0 / scale.max(1.0);
    let d = div()
        .relative()
        .rounded(px(radius))
        .overflow_hidden()
        .border(px(one))
        .border_color(hairline)
        .shadow(vec![
            BoxShadow { color: with_alpha(if lit { gpui::rgb(0x050b20).into() } else { gpui::black() }, if t.dark() { 0.36 } else { 0.16 }),
                offset: point(px(0.), px(if lit { 11. } else { 8. })), blur_radius: px(if lit { 32. } else { 28. }), spread_radius: px(0.) },
            BoxShadow { color: with_alpha(gpui::black(), 70.0 / 255.0 * if t.dark() { 1.0 } else { 0.4 }), offset: point(px(0.), px(0.)), blur_radius: px(0.5 * one), spread_radius: px(one) },
        ]);
    match bd {
        Some(b) => d.child(img(b.image.clone()).absolute().top(px(-one)).left(px(-one)).w(px(b.size.0)).h(px(b.size.1)))
            .when(lit, |d| d.child(div().absolute().top_0().left(px(radius)).right(px(radius)).h(px(one)).bg(with_alpha(edge, 0.14)))),
        None => d.bg(t.pill),
    }
}

/// The group a row with a hover tile carries (the tile is drawn on a part of the row).
pub(crate) const ROW_GROUP: &str = "sky-row";

/// Something that went wrong (Sky design D23): the warning sign and the words in red, wrapped
/// onto more lines rather than cut off.
pub(crate) fn error_line(t: &Theme, text: impl Into<SharedString>, size: f32) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(6.0))
        .text_size(px(size))
        .line_height(px(size + 6.0))
        .text_color(t.err)
        .child(div().flex_none().h(px(size + 6.0)).flex().items_center().child(icon("warn", size + 2.0, t.err)))
        .child(div().flex_1().min_w_0().whitespace_normal().child(text.into()))
}

/// Skyleaf's logo in colour (Sky design section 13): the family's leaf with Skyleaf's green
/// gradient, from design/logos/skyleaf.svg, drawn by GPUI from the SVG at any size.
pub(crate) fn logo(size: f32) -> impl IntoElement {
    // Embedded SVGs go through GPUI's RGBA-to-BGRA conversion. Raw SVG
    // Image bytes skip it and swap red and blue on Windows.
    img(crate::icons::LOGO).size(px(size)).flex_none()
}

/// Sky's keyboard focus (section 6): a 2 px ring just outside what the keyboard is on, laid
/// over it (a shadow would fill under it); only when the keyboard put it there.
pub(super) fn key_ring<E: Styled + ParentElement + gpui::prelude::FluentBuilder>(e: E, on: bool, radius: f32, t: &Theme) -> E {
    let ring = t.focus_ring;
    e.when(on, move |e| {
        // GPUI is relative by default. Forcing a position here moves
        // explicitly placed controls (Settings Done and Close) on Tab.
        e.child(
            div().absolute().top(px(-3.0)).left(px(-3.0)).right(px(-3.0)).bottom(px(-3.0))
                .rounded(px(radius + 3.0)).border_2().border_color(ring),
        )
    })
}

/// The 2 px `lit` underline of a field the keyboard is in (Sky design section 5), inside its
/// bottom edge; the field is `relative`.
pub(super) fn field_line(on: bool, t: &Theme) -> Div {
    div().absolute().left(px(3.0)).right(px(3.0)).bottom_0().h(px(2.0)).rounded(px(1.0)).when(on, |d| d.bg(t.lit))
}

pub(super) fn caption_sign(name: &str, close: bool, t: &Theme, active: bool) -> impl IntoElement {
    use theme::tokens::size::{CAPTION_BUTTON_TILE, CAPTION_BUTTON_TILE_RADIUS};
    let tile = t.hover_tile(close, true);
    let rest = if active { t.text2 } else { with_alpha(t.text2, t.text2.a * 0.45) };
    div().size(px(CAPTION_BUTTON_TILE)).rounded(px(CAPTION_BUTTON_TILE_RADIUS))
        .flex().items_center().justify_center()
        .border_1().border_color(gpui::transparent_black())
        .group_hover(theme::TILE_GROUP, move |s| tile.on(s).border_color(tile.edge))
        .child(icon_on(name, 16.0, rest, tile.ink))
}

pub(super) fn icon(name: &str, size_px: f32, color: Hsla) -> impl IntoElement {
    // (on a button's hover tile it takes the tile's ink: deep blue on Light, white on the dark themes)
    icon_on(name, size_px, color, crate::theme::tile_ink())
}

/// An icon that takes `ink` on the hover tile of the button it is in (a red tile's ink, say).
pub(super) fn icon_on(name: &str, size_px: f32, color: Hsla, ink: Hsla) -> impl IntoElement {
    svg().path(icons::path(name)).size(px(size_px)).flex_none().text_color(color)
        .group_hover(crate::theme::TILE_GROUP, move |s| s.text_color(ink))
}

/// A narrow cut edge follows the mask, never the hit rectangle. On content we
/// use paired light/dark contours, so the same symbols work on photos and paper.
#[derive(Clone, Copy)]
pub(super) struct Relief {
    face: Hsla,
    edge: Hsla,
    drop: f32,
}

impl Reader {
    pub(super) fn relief(&self) -> Relief {
        let light = self.t.photo.is_some() || self.settings.night;
        let graphite = gpui::rgb(0x192334).into();
        Relief {
            face: if light { gpui::white() } else { graphite },
            edge: if light { with_alpha(gpui::black(), 0.78) } else { with_alpha(gpui::white(), 0.91) },
            drop: 1. / self.scale.max(1.),
        }
    }
}

impl Relief {
    pub(super) fn sign(self, name: &str, size: f32, selected: bool, enabled: bool, danger: bool) -> AnyElement {
        let ink = if selected { self.accent() } else { self.face };
        let over = if danger { gpui::rgb(0xe93e4f).into() } else { self.accent() };
        div().relative().flex_none().size(px(size))
            .when(!enabled, |d| d.opacity(0.46))
            .child(svg().absolute().left_0().top(px(self.drop * 0.5)).size_full()
                .path(icons::path(&format!("rim-{name}"))).text_color(self.edge))
            .child(svg().absolute().inset_0().size_full().path(icons::path(name)).text_color(ink)
                .when(enabled, |d| d.group_hover(theme::TILE_GROUP, move |s| s.text_color(over))))
            .into_any_element()
    }

    fn accent(self) -> Hsla {
        gpui::rgb(if self.face.l > 0.5 { 0x97cbff } else { 0x2466c9 }).into()
    }

    pub(super) fn number(self, text: String, size: f32) -> AnyElement {
        let unit = self.drop;
        let mut label = div().relative().font_family(NUM_FONT).text_size(px(size)).font_weight(FontWeight::SEMIBOLD);
        for (x, y) in [(0., -unit), (-unit, 0.), (unit, 0.), (0., unit)] {
            label = label.child(div().absolute().left(px(x)).top(px(y)).whitespace_nowrap().text_color(self.edge).child(text.clone()));
        }
        label.child(div().relative().whitespace_nowrap().text_color(self.face).child(text)).into_any_element()
    }
}

/// On a solid toolbar a single reflected edge is enough.
pub(super) fn toolbar_icon(name: &str, size: f32, color: Hsla, scale: f32) -> AnyElement {
    let edge = if color.l > 0.5 { with_alpha(gpui::black(), 0.38) } else { with_alpha(gpui::white(), 0.82) };
    div().relative().size(px(size)).flex_none()
        .child(svg().absolute().left_0().top(px(1. / scale.max(1.))).size_full().path(icons::path(name)).text_color(edge))
        .child(icon(name, size, color)).into_any_element()
}

pub(super) struct Tip {
    text: SharedString,
    theme: Theme,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        div()
            .font_family(UI_FONT)
            .text_size(px(12.0))
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(crate::theme::tokens::radius::CONTROL))
            .bg(t.pill)
            .border_1()
            .border_color(t.stroke2)
            .text_color(t.text)
            .shadow(vec![BoxShadow { color: t.shadow2, offset: point(px(0.), px(4.)), blur_radius: px(12.), spread_radius: px(0.) }])
            .child(self.text.clone())
    }
}

pub(super) fn tip(text: impl Into<SharedString>, theme: &Theme) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let text = text.into();
    let theme = theme.clone();
    move |_, cx| cx.new(|_| Tip { text: text.clone(), theme: theme.clone() }).into()
}

impl Reader {
    /// A quiet button (title bar, size bar): hover and press fills, the icon or text in the
    /// quieter text colour, brighter under the pointer.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ghost(
        &self,
        id: &'static str,
        t: &Theme,
        w: f32,
        h: f32,
        enabled: bool,
        chosen: bool,
        tooltip: String,
        content: impl FnOnce(Hsla) -> AnyElement,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Reader, &mut Window, &mut Context<Reader>) + 'static,
    ) -> Stateful<Div> {
        self.ghost_tile(id, t, w, h, enabled, chosen, false, tooltip, content, cx, on)
    }

    /// A ghost button that closes something: the red hover tile (D21), as the tabs' ×.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ghost_close(
        &self,
        id: &'static str,
        t: &Theme,
        w: f32,
        h: f32,
        tooltip: String,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Reader, &mut Window, &mut Context<Reader>) + 'static,
    ) -> Stateful<Div> {
        let tile = t.hover_tile(true, true);
        self.ghost_tile(id, t, w, h, true, false, true, tooltip, move |c| icon_on("close", 14.0, c, tile.ink).into_any_element(), cx, on)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn ghost_tile(
        &self,
        id: &'static str,
        t: &Theme,
        w: f32,
        h: f32,
        enabled: bool,
        chosen: bool,
        danger: bool,
        tooltip: String,
        content: impl FnOnce(Hsla) -> AnyElement,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Reader, &mut Window, &mut Context<Reader>) + 'static,
    ) -> Stateful<Div> {
        let color = if !enabled {
            t.disabled
        } else if chosen {
            t.text
        } else {
            t.text2
        };
        div()
            .id(id)
            .h(px(h))
            .min_w(px(w))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(crate::theme::tokens::radius::CONTROL))
            .group(crate::theme::TILE_GROUP)
            // what is in use: the quiet blue tile; under the pointer: the glowing one (D21)
            .when(chosen, |d| t.in_use_tile().on(d))
            .when(enabled, |d| {
                let tile = t.hover_tile(danger, true);
                d.hover(move |s| tile.on(s).text_color(tile.ink))
            })
            .text_color(color)
            .child(content(color))
            .when(!self.menu_open(), |d| d.tooltip(tip(tooltip, t)))
            .when(enabled, |d| d.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| on(this, window, cx))))
    }

    pub(super) fn primary_button(&self, id: &'static str, label: &'static str, t: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        primary_look(div().id(id).h(px(32.0)).px(px(16.0)).flex().items_center().justify_center(), t)
            .child(label)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.ask_open(window, cx)))
    }
}
