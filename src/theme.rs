//! The Sky family's palettes (Light, Dark and the nearly black OLED) as Skyleaf's colours, over
//! Windows' acrylic ("glass") or solid when Windows' transparency effects are off. The shared
//! values come from design/sky-tokens.json through build.rs (`tokens`); the few that are
//! Skyleaf's own are written here.

use gpui::{Hsla, Rgba};

/// The Sky family's design tokens, generated from design/sky-tokens.json by build.rs.
#[allow(dead_code, clippy::all)]
pub mod tokens {
    include!(concat!(env!("OUT_DIR"), "/sky_tokens.rs"));
}

/// The token file's version this code was written for (ADOPTION.md: a new copy is a deliberate step).
#[cfg_attr(not(test), allow(dead_code))]
pub const TOKENS_VERSION: &str = "0.5.2";

/// A token colour (0xRRGGBBAA).
fn t(c: u32) -> Hsla {
    Rgba { r: (c >> 24) as f32 / 255.0, g: ((c >> 16) & 255) as f32 / 255.0, b: ((c >> 8) & 255) as f32 / 255.0, a: (c & 255) as f32 / 255.0 }
        .into()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    System,
    Light,
    Dark,
    Oled,
}

impl Choice {
    pub fn next(self) -> Choice {
        match self {
            Choice::System => Choice::Light,
            Choice::Light => Choice::Dark,
            Choice::Dark => Choice::Oled,
            Choice::Oled => Choice::System,
        }
    }
    pub fn glyph(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "sun",
            Self::Dark => "moon",
            Self::Oled => "oled",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Choice::System => "System",
            Choice::Light => "Light",
            Choice::Dark => "Dark",
            Choice::Oled => "OLED",
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Choice::System => "system",
            Choice::Light => "light",
            Choice::Dark => "dark",
            Choice::Oled => "oled",
        }
    }
    pub fn from_key(s: &str) -> Choice {
        match s {
            "light" => Choice::Light,
            "dark" => Choice::Dark,
            "oled" => Choice::Oled,
            _ => Choice::System,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Light,
    Dark,
    Oled,
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub kind: Kind,
    pub glass: bool,
    /// The window: the tint over the material, or the solid colour.
    pub bg: Hsla,
    pub text: Hsla,
    pub text2: Hsla,
    pub text3: Hsla,
    /// What can't be used now (a greyed menu item or button): Sky's own level, not dimmed text.
    pub disabled: Hsla,
    pub accent_fg: Hsla,
    pub btn: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub stroke: Hsla,
    pub stroke2: Hsla,
    /// The floating bars and cards (opaque: what is under them is a page, and its text showing
    /// through made the numbers hard to read).
    pub pill: Hsla,
    pub chosen: Hsla,
    pub shadow1: Hsla,
    pub shadow2: Hsla,
    pub page_shadow: Hsla,
    pub page_edge: Hsla,
    pub drop: Hsla,
    pub err: Hsla,
    pub thumb: Hsla,
    /// What carries no words: the hover tile, outlines, switches (`lit`), its edge, and the
    /// colour of an icon on it.
    pub lit: Hsla,
    pub lit_edge: Hsla,
    pub lit_ink: Hsla,
    /// What ends, closes or removes (the red hover tile).
    pub danger: Hsla,
    pub danger_edge: Hsla,
    pub danger_ink: Hsla,
    /// Under white words: the primary button, Settings' chosen tab (`fill`); a red button.
    pub fill: Hsla,
    pub fill_text: Hsla,
    /// (no filled red button in Skyleaf yet: a destructive question uses red words, section 14)
    #[allow(dead_code)]
    pub danger_fill: Hsla,
    /// Attention (amber): something to look at that has not failed (none in Skyleaf yet).
    #[allow(dead_code)]
    pub warn: Hsla,
    /// How much of `lit` a fill takes (a light theme needs less for the same weight).
    pub lit_scale: f32,
    /// The 2 px ring round what the keyboard is on.
    pub focus_ring: Hsla,
    /// The layers on glass: a card, its stroke, a control (Sky's `glass.<material>`).
    pub glass_card: Hsla,
    pub glass_stroke: Hsla,
    pub glass_control: Hsla,
    /// A toggle's outline when off, and the colour of an off toggle's knob.
    pub border_strong: Hsla,
    pub ok: Hsla,
}

/// The glowing tile under what the pointer is on (Sky design D21, Skyshot's `draw::hover_tile`),
/// or the quieter one under what is in use: a fill, a 1 px edge and rings of glow, given to an
/// element's style (as its background and shadows) and its icon's colour.
#[derive(Clone, Copy)]
pub struct Tile {
    fill: Hsla,
    pub(crate) edge: Hsla,
    /// (stroke width, colour) of each ring of glow round the edge, outermost first.
    glow: [(f32, Hsla); 3],
    rings: usize,
    pub ink: Hsla,
}

impl Tile {
    /// The tile as the element's background and shadows (the edge and glow are shadows with no
    /// offset, so the element's size and place do not change).
    pub fn on<S: gpui::Styled>(self, s: S) -> S {
        let mut shadows = Vec::with_capacity(self.rings + 1);
        for &(width, color) in &self.glow[..self.rings] {
            // (a stroke `width` wide on the edge reaches width / 2 outside it; drawn soft)
            shadows.push(gpui::BoxShadow {
                color,
                offset: gpui::point(gpui::px(0.), gpui::px(0.)),
                blur_radius: gpui::px(width / 2.0),
                spread_radius: gpui::px(width / 4.0),
            });
        }
        // (the 1 px edge is not drawn: GPUI's shadow fills under the whole tile, so as a shadow
        // it would double the fill instead of edging it; the glow gives the tile its rim)
        let _ = self.edge;
        s.bg(self.fill).shadow(shadows)
    }
}

/// The group every button with a hover tile carries, so the icon in it takes the tile's ink
/// (GPUI's group hover looks for the nearest enclosing group of the name).
pub const TILE_GROUP: &str = "sky-tile";

thread_local! {
    static INK: std::cell::Cell<Hsla> = std::cell::Cell::new(gpui::white());
}

/// The colour an icon takes on a hover tile in the theme being drawn (set at each render).
pub fn tile_ink() -> Hsla {
    INK.with(|i| i.get())
}

impl Theme {
    /// Makes this the theme icons on hover tiles are drawn for (call at the start of a render).
    pub fn use_for_icons(&self) {
        INK.with(|i| i.set(self.lit_ink));
    }

    /// The hover tile: `strong` for a single button, softer for a whole row; red (`danger`) for
    /// what ends, closes or removes.
    pub fn hover_tile(&self, danger: bool, strong: bool) -> Tile {
        use tokens::hover_tile as h;
        let (lit, edge, ink) = if danger { (self.danger, self.danger_edge, self.danger_ink) } else { (self.lit, self.lit_edge, self.lit_ink) };
        let (fill, edge_a, glow): (f32, f32, &[[f32; 2]]) =
            if strong { (h::single::FILL_ALPHA, h::single::EDGE_ALPHA, &h::single::GLOW) } else { (h::row::FILL_ALPHA, h::row::EDGE_ALPHA, &h::row::GLOW) };
        let mut rings = [(0.0, lit); 3];
        for (i, g) in glow.iter().take(3).enumerate() {
            rings[i] = (g[0], alpha(lit, g[1] / 255.0));
        }
        Tile { fill: alpha(lit, fill * self.lit_scale / 255.0), edge: alpha(edge, edge_a / 255.0), glow: rings, rings: glow.len().min(3), ink }
    }

    /// The tile under what is in use (the chosen tool, the page shown): the same blue, quieter,
    /// no glow.
    pub fn in_use_tile(&self) -> Tile {
        use tokens::hover_tile::in_use as u;
        Tile {
            fill: alpha(self.lit, u::FILL_ALPHA * self.lit_scale / 255.0),
            edge: alpha(self.lit_edge, u::EDGE_ALPHA / 255.0),
            glow: [(0.0, self.lit); 3],
            rings: 0,
            ink: self.text,
        }
    }
}

fn c(hex: u32) -> Hsla {
    Rgba { r: ((hex >> 16) & 255) as f32 / 255.0, g: ((hex >> 8) & 255) as f32 / 255.0, b: (hex & 255) as f32 / 255.0, a: 1.0 }
        .into()
}

fn ca(r: u8, g: u8, b: u8, a: f32) -> Hsla {
    Rgba { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a }.into()
}

fn alpha(mut h: Hsla, a: f32) -> Hsla {
    h.a = a;
    h
}

pub fn kind_for(choice: Choice, system_light: bool) -> Kind {
    match choice {
        Choice::Light => Kind::Light,
        Choice::Dark => Kind::Dark,
        Choice::Oled => Kind::Oled,
        Choice::System => if system_light { Kind::Light } else { Kind::Dark },
    }
}

pub fn theme(kind: Kind, glass: bool) -> Theme {
    use tokens::{DARK, GLASS_DARK, GLASS_LIGHT, GLASS_OLED, LIGHT, OLED};
    let (p, g) = match kind {
        Kind::Light => (LIGHT, GLASS_LIGHT),
        Kind::Dark => (DARK, GLASS_DARK),
        Kind::Oled => (OLED, GLASS_OLED),
    };
    let text = t(p.text);
    // Shared values from the tokens; Skyleaf's own (not in the tokens, or not yet moved to them)
    // follow per theme.
    let mut th = Theme {
        kind,
        glass,
        bg: if glass { t(g.tint) } else { t(p.bg) },
        text,
        // (Sky's text levels, never text dimmed by alpha: DESIGN.md section 3)
        text2: t(p.muted),
        text3: t(p.muted2),
        disabled: t(p.disabled),
        accent_fg: t(p.accent_fg),
        btn: t(p.btn),
        hover: t(g.hover),
        pressed: ca(255, 255, 255, 0.05),
        stroke: t(g.stroke),
        stroke2: t(g.stroke2),
        pill: t(p.surface),
        chosen: ca(255, 255, 255, 0.11),
        shadow1: ca(0, 0, 0, 0.30),
        shadow2: ca(0, 0, 0, 0.35),
        page_shadow: ca(0, 0, 0, 0.45),
        page_edge: ca(255, 255, 255, 0.06),
        drop: ca(74, 144, 255, 0.16),
        err: t(p.err_text),
        thumb: ca(255, 255, 255, 0.45),
        lit: t(p.lit),
        lit_edge: t(p.lit_edge),
        lit_ink: t(p.lit_ink),
        danger: t(p.danger),
        danger_edge: t(p.danger_edge),
        danger_ink: t(p.danger_ink),
        fill: t(p.fill),
        fill_text: t(p.fill_text),
        danger_fill: t(p.danger_fill),
        warn: t(p.warn),
        lit_scale: if kind == Kind::Light { tokens::hover_tile::FILL_SCALE_LIGHT } else { 1.0 },
        focus_ring: t(p.focus_ring),
        glass_card: t(g.card),
        glass_stroke: t(g.stroke),
        glass_control: t(g.control),
        border_strong: t(p.border_strong),
        ok: t(p.ok),
    };
    match kind {
        Kind::Light => {
            th.hover = ca(0, 0, 0, 0.05);
            th.pressed = ca(0, 0, 0, 0.08);
            th.stroke2 = ca(0, 0, 0, 0.11);
            if glass {
                th.pill = c(0xf6f7fa);
            }
            th.chosen = t(p.surface);
            th.shadow1 = ca(0, 0, 0, 0.07);
            th.shadow2 = ca(20, 30, 60, 0.13);
            th.page_shadow = ca(0, 0, 0, 0.16);
            th.page_edge = ca(0, 0, 0, 0.08);
            th.drop = ca(15, 92, 200, 0.10);
            th.thumb = ca(0, 0, 0, 0.42);
        }
        Kind::Dark => {
            th.stroke = ca(255, 255, 255, 0.07);
            if glass {
                th.pill = c(0x24272e);
            }
        }
        Kind::Oled => {
            th.hover = ca(255, 255, 255, 0.09);
            th.pressed = ca(255, 255, 255, 0.06);
            th.stroke2 = ca(255, 255, 255, 0.14);
            th.chosen = ca(255, 255, 255, 0.12);
            th.shadow1 = ca(0, 0, 0, 0.5);
            th.shadow2 = ca(0, 0, 0, 0.6);
            th.page_shadow = ca(0, 0, 0, 0.0);
            th.page_edge = ca(255, 255, 255, 0.0);
            th.drop = ca(10, 132, 255, 0.18);
            th.thumb = ca(255, 255, 255, 0.5);
        }
    }
    th
}

impl Theme {
    /// Keep the edges of adjacent options visible even on white paper.
    /// The light glass control layer alone is nearly white on a white card.
    pub fn control_track(&self) -> Hsla {
        if self.kind == Kind::Light { t(tokens::LIGHT.tile) } else { self.glass_control }
    }

    pub fn dark(&self) -> bool {
        self.kind != Kind::Light
    }
}

/// Fonts: Windows 11's own UI font, and Cascadia for numbers (as in Skyfold).
pub const UI_FONT: &str = tokens::font::TEXT[0];
pub const DISPLAY_FONT: &str = tokens::font::DISPLAY[0];
pub const NUM_FONT: &str = tokens::font::MONO[0];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_the_version_this_code_expects() {
        assert_eq!(tokens::VERSION, TOKENS_VERSION, "design/sky-tokens.json changed: check the theme against it");
    }
}
