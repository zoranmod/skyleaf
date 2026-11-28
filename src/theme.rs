//! Skyfold's palettes (Light, Dark and the nearly black OLED) as Skyleaf's colours, over Windows'
//! acrylic ("glass") or solid when Windows' transparency effects are off.

use gpui::{Hsla, Rgba};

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
    pub accent_fg: Hsla,
    pub btn: Hsla,
    pub btn_hover: Hsla,
    pub btn_pressed: Hsla,
    pub btn_text: Hsla,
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
    match kind {
        Kind::Light => {
            let text = c(0x1a1c21);
            Theme {
                kind,
                glass,
                bg: if glass { ca(243, 244, 247, 185.0 / 255.0) } else { c(0xf3f4f7) },
                text,
                text2: alpha(text, 0.72),
                text3: alpha(text, 0.52),
                accent_fg: c(0x0f5cc8),
                btn: c(0x0f5cc8),
                btn_hover: c(0x1667d9),
                btn_pressed: c(0x0b4fae),
                btn_text: c(0xffffff),
                hover: ca(0, 0, 0, 0.05),
                pressed: ca(0, 0, 0, 0.08),
                stroke: ca(0, 0, 0, 0.06),
                stroke2: ca(0, 0, 0, 0.11),
                pill: if glass { c(0xf6f7fa) } else { c(0xffffff) },
                chosen: c(0xffffff),
                shadow1: ca(0, 0, 0, 0.07),
                shadow2: ca(20, 30, 60, 0.13),
                page_shadow: ca(0, 0, 0, 0.16),
                page_edge: ca(0, 0, 0, 0.08),
                drop: ca(15, 92, 200, 0.10),
                err: c(0xb0283a),
                thumb: ca(0, 0, 0, 0.42),
            }
        }
        Kind::Dark => {
            let text = c(0xf3f5f8);
            Theme {
                kind,
                glass,
                bg: if glass { ca(30, 33, 39, 185.0 / 255.0) } else { c(0x1f2228) },
                text,
                text2: alpha(text, 0.74),
                text3: alpha(text, 0.52),
                accent_fg: c(0x97c0ff),
                btn: c(0x4a90ff),
                btn_hover: c(0x5c9bff),
                btn_pressed: c(0x3f82ea),
                btn_text: c(0x06142b),
                hover: ca(255, 255, 255, 0.08),
                pressed: ca(255, 255, 255, 0.05),
                stroke: ca(255, 255, 255, 0.07),
                stroke2: ca(255, 255, 255, 0.12),
                pill: if glass { c(0x24272e) } else { c(0x2a2e35) },
                chosen: ca(255, 255, 255, 0.11),
                shadow1: ca(0, 0, 0, 0.30),
                shadow2: ca(0, 0, 0, 0.35),
                page_shadow: ca(0, 0, 0, 0.45),
                page_edge: ca(255, 255, 255, 0.06),
                drop: ca(74, 144, 255, 0.16),
                err: c(0xff9ba4),
                thumb: ca(255, 255, 255, 0.45),
            }
        }
        Kind::Oled => {
            let text = c(0xffffff);
            Theme {
                kind,
                glass,
                bg: if glass { ca(0, 0, 0, 220.0 / 255.0) } else { c(0x000000) },
                text,
                text2: alpha(text, 0.74),
                text3: alpha(text, 0.52),
                accent_fg: c(0x80c3ff),
                btn: c(0x0a84ff),
                btn_hover: c(0x409cff),
                btn_pressed: c(0x087efa),
                btn_text: c(0x000000),
                hover: ca(255, 255, 255, 0.09),
                pressed: ca(255, 255, 255, 0.06),
                stroke: ca(255, 255, 255, 0.08),
                stroke2: ca(255, 255, 255, 0.14),
                pill: c(0x1c1c1e),
                chosen: ca(255, 255, 255, 0.12),
                shadow1: ca(0, 0, 0, 0.5),
                shadow2: ca(0, 0, 0, 0.6),
                page_shadow: ca(0, 0, 0, 0.0),
                page_edge: ca(255, 255, 255, 0.0),
                drop: ca(10, 132, 255, 0.18),
                err: c(0xff9190),
                thumb: ca(255, 255, 255, 0.5),
            }
        }
    }
}

impl Theme {
    pub fn dark(&self) -> bool {
        self.kind != Kind::Light
    }
}

/// Fonts: Windows 11's own UI font, and Cascadia for numbers (as in Skyfold).
pub const UI_FONT: &str = "Segoe UI Variable Text";
pub const DISPLAY_FONT: &str = "Segoe UI Variable Display";
pub const NUM_FONT: &str = "Cascadia Mono";
pub const CAPTION_FONT: &str = "Segoe Fluent Icons";
