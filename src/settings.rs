//! The few things Skyleaf remembers: the theme, the window's size and the last zoom, in
//! %APPDATA%\Skyleaf\settings.txt (plain "key=value" lines).

use std::path::PathBuf;

use crate::layout::{MAX_ZOOM, MIN_ZOOM};
use crate::theme::Choice;

/// How the next document opens: as the last one was left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    /// Fit the window's width (the first-run default).
    Width,
    /// One whole page in view.
    Page,
    /// A fixed size; 1.0 is 100 %.
    Fixed(f32),
}

impl Zoom {
    fn key(self) -> String {
        match self {
            Zoom::Width => "width".into(),
            Zoom::Page => "page".into(),
            Zoom::Fixed(z) => format!("{z:.4}"),
        }
    }

    fn from_key(s: &str) -> Zoom {
        match s {
            "page" => Zoom::Page,
            _ => match s.parse::<f32>() {
                Ok(z) if z.is_finite() => Zoom::Fixed(z.clamp(MIN_ZOOM, MAX_ZOOM)),
                _ => Zoom::Width,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub theme: Choice,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
    pub zoom: Zoom,
    /// Pages drawn dark.
    pub night: bool,
    /// Recent files in the empty window.
    pub recent: bool,
    /// Open the page thumbnails when the pointer approaches the left edge.
    pub thumbnails: bool,
    /// The sidebar (pages beside the document, pushing it aside) is open.
    pub sidebar: bool,
    /// The mouse wheel speeds up while it keeps turning.
    pub fast_wheel: bool,
    /// New windows open in clean view (only the pages).
    pub clean_start: bool,
    /// A pinned window fades while the pointer is elsewhere.
    pub ghost: bool,
    /// Look for a new version once a day.
    pub updates: bool,
    /// The window size is one the user chose (resized it); until then Skyleaf picks one from
    /// the screen.
    pub sized: bool,
    /// When that was last done (seconds since 1970).
    pub update_checked: u64,
    /// A version the user chose to skip (not offered by the daily check).
    pub update_skip: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { theme: Choice::System, width: 980.0, height: 1000.0, maximized: false, zoom: Zoom::Width, night: false, recent: true, thumbnails: true, sidebar: true, fast_wheel: true, clean_start: false, ghost: true, updates: true, sized: false, update_checked: 0, update_skip: String::new() }
    }
}

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Skyleaf").join("settings.txt"))
}

impl Settings {
    pub fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            match k.trim() {
                "theme" => s.theme = Choice::from_key(v),
                "width" => s.width = v.parse().unwrap_or(s.width),
                "height" => s.height = v.parse().unwrap_or(s.height),
                "maximized" => s.maximized = v == "1",
                "zoom" => s.zoom = Zoom::from_key(v),
                "night" => s.night = v == "1",
                "recent" => s.recent = v != "0",
                "thumbnails" => s.thumbnails = v != "0",
                "sidebar" => s.sidebar = v != "0",
                "updates" => s.updates = v != "0",
                "sized" => s.sized = v == "1",
                "fast_wheel" => s.fast_wheel = v != "0",
                "clean_start" => s.clean_start = v == "1",
                "ghost" => s.ghost = v != "0",
                "update_checked" => s.update_checked = v.parse().unwrap_or(0),
                "update_skip" => s.update_skip = v.chars().filter(|c| c.is_ascii_digit() || *c == '.').take(24).collect(),
                _ => {}
            }
        }
        let d = Settings::default();
        s.width = if s.width.is_finite() { s.width.clamp(360.0, 10000.0) } else { d.width };
        s.height = if s.height.is_finite() { s.height.clamp(300.0, 10000.0) } else { d.height };
        s
    }

    pub fn text(&self) -> String {
        format!(
            "theme={}\nwidth={:.0}\nheight={:.0}\nmaximized={}\nzoom={}\nnight={}\nrecent={}\nthumbnails={}\nsidebar={}\nfast_wheel={}\nclean_start={}\nghost={}\nupdates={}\nsized={}\nupdate_checked={}\nupdate_skip={}\n",
            self.theme.key(),
            self.width,
            self.height,
            self.maximized as u8,
            self.zoom.key(),
            self.night as u8,
            self.recent as u8,
            self.thumbnails as u8,
            self.sidebar as u8,
            self.fast_wheel as u8,
            self.clean_start as u8,
            self.ghost as u8,
            self.updates as u8,
            self.sized as u8,
            self.update_checked,
            self.update_skip
        )
    }

    pub fn load() -> Settings {
        file().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| Settings::parse(&t)).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(f) = file() else { return };
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = f.with_extension(format!("txt.{}", std::process::id()));
        if std::fs::write(&tmp, self.text()).is_err() || std::fs::rename(&tmp, &f).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_a_number_sizes_fall_back() {
        let s = Settings::parse("width=NaN
height=inf
");
        assert_eq!((s.width, s.height), (Settings::default().width, Settings::default().height));
    }

    #[test]
    fn round_trip_and_bad_values() {
        for zoom in [Zoom::Width, Zoom::Page, Zoom::Fixed(1.0), Zoom::Fixed(1.25)] {
            let s = Settings { theme: Choice::Oled, width: 1200.0, height: 900.0, maximized: true, zoom, night: true, recent: false, thumbnails: false, sidebar: false, fast_wheel: false, clean_start: true, ghost: false, updates: false, sized: true, update_checked: 1_790_000_000, update_skip: "0.8.0".into() };
            assert_eq!(Settings::parse(&s.text()), s);
        }
        let t = Settings::parse("theme=purple\nwidth=abc\nheight=5\nnoise\nzoom=huge\n");
        assert_eq!(t.theme, Choice::System);
        assert!(t.thumbnails);
        assert_eq!(t.width, 980.0);
        assert_eq!(t.height, 300.0);
        assert_eq!(t.zoom, Zoom::Width);
        // files from 0.1/0.2 have no zoom line: fit width, as before
        assert_eq!(Settings::parse("theme=dark\n").zoom, Zoom::Width);
        assert_eq!(Settings::parse("zoom=99").zoom, Zoom::Fixed(MAX_ZOOM));
    }
}
