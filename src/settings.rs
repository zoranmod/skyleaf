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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefaultZoom { Page, Width, Last }

impl DefaultZoom {
    fn key(self) -> &'static str {
        match self { Self::Page => "page", Self::Width => "width", Self::Last => "last" }
    }
}

pub fn stepped(value: i32, min: u8, max: u8) -> u8 {
    let value = value.clamp(min.into(), max.into());
    ((value + 2) / 5 * 5) as u8
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sidebar {
    pub enabled: bool,
    pub edge: bool,
}

impl Sidebar {
    pub fn selection(self) -> usize {
        if self.enabled { usize::from(!self.edge) } else { 2 }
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
    pub pdf_side: Sidebar,
    pub image_side: Sidebar,
    pub new_windows: bool,
    pub image_windows: bool,
    pub clean_toolbar: bool,
    pub default_zoom: DefaultZoom,
    pub pin_opacity: u8,
    pub ui_size: u8,
    /// The mouse wheel speeds up while it keeps turning.
    pub fast_wheel: bool,
    /// Independent opening defaults. Ctrl+Shift+F only changes the current view.
    pub clean_images: bool,
    pub clean_pdfs: bool,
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
    saved: Saved,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { theme: Choice::System, width: 980.0, height: 1000.0, maximized: false, zoom: Zoom::Width, night: false, recent: true, pdf_side: Sidebar { enabled: true, edge: true }, image_side: Sidebar { enabled: true, edge: true }, new_windows: true, image_windows: true, clean_toolbar: false, default_zoom: DefaultZoom::Page, pin_opacity: 90, ui_size: 100, fast_wheel: true, clean_images: false, clean_pdfs: false, ghost: true, updates: true, sized: false, update_checked: 0, update_skip: String::new(), saved: Saved::default() }
    }
}

fn file() -> Option<PathBuf> {
    crate::profile::path("settings.txt")
}

/// What this window last read or wrote. Each window has its own settings, so that closing an
/// older one cannot undo preferences changed in another.
#[derive(Clone, Debug, Default)]
pub struct Saved(std::cell::RefCell<Option<String>>);

impl PartialEq for Saved {
    fn eq(&self, _: &Self) -> bool {
        true // (not a preference)
    }
}

fn merge_settings(previous: &str, local: &str, disk: &str) -> String {
    use std::collections::HashMap;
    fn fields(text: &str) -> HashMap<&str, &str> {
        text.lines().filter_map(|line| line.split_once('=')).map(|(k, v)| (k.trim(), v.trim())).collect()
    }
    let previous = fields(previous);
    let mut latest = fields(disk);
    let mut result = String::with_capacity(local.len());
    for (key, current) in local.lines().filter_map(|line| line.split_once('=')) {
        let other = latest.remove(key);
        let value = if previous.get(key) == Some(&current) { other.unwrap_or(current) } else { current };
        result.push_str(key);
        result.push('=');
        result.push_str(value);
        result.push('\n');
    }
    // A newer window might know additional preferences. Preserve them in disk order.
    for line in disk.lines().filter(|line| line.split_once('=').is_some_and(|(k, _)| latest.contains_key(k.trim()))) {
        result.push_str(line);
        result.push('\n');
    }
    result
}

impl Settings {
    pub fn separate_window(&self, path: &std::path::Path) -> bool {
        if crate::photo::is_photo(path) { self.image_windows } else { self.new_windows }
    }

    pub fn start_clean(&self, path: Option<&std::path::Path>) -> bool {
        match path {
            Some(p) if crate::photo::is_photo(p) => self.clean_images,
            Some(_) => self.clean_pdfs,
            None => self.clean_images && self.clean_pdfs,
        }
    }

    /// The IPC receiver may predate a different window's Settings panel.
    /// Refresh only on an open request or when showing the corresponding controls.
    /// Leave failed local writes intact and update the merge baseline with each
    /// adopted value, so toggling it back in this window can still be saved.
    pub fn refresh_opening(&mut self) {
        let Some(text) = file().and_then(|p| std::fs::read_to_string(p).ok()) else { return };
        let Some(last) = self.saved.0.borrow().clone() else { return };
        if last == text { return; }
        let mut previous = Settings::parse(&last);
        self.sync_opening(&mut previous, &Settings::parse(&text));
        self.saved.0.replace(Some(previous.text()));
    }

    fn sync_opening(&mut self, last: &mut Self, disk: &Self) {
        for (current, saved, value) in [
            (&mut self.pdf_side, &mut last.pdf_side, disk.pdf_side),
            (&mut self.image_side, &mut last.image_side, disk.image_side),
        ] {
            if *current == *saved { *current = value; *saved = value; }
        }
        for (current, saved, value) in [
            (&mut self.clean_images, &mut last.clean_images, disk.clean_images),
            (&mut self.clean_pdfs, &mut last.clean_pdfs, disk.clean_pdfs),
            (&mut self.image_windows, &mut last.image_windows, disk.image_windows),
            (&mut self.new_windows, &mut last.new_windows, disk.new_windows),
        ] {
            if *current == *saved { *current = value; *saved = value; }
        }
    }

    pub fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        let (mut legacy, mut images, mut pdfs) = (false, None, None);
        let (mut image_enabled, mut image_edge) = (None, None);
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
                "thumbnails" => s.pdf_side.enabled = v != "0",
                "image_thumbnails" => image_enabled = Some(v != "0"),
                "image_edge_thumbnails" => image_edge = Some(v != "0"),
                "image_windows" => s.image_windows = v != "0",
                "new_windows" => s.new_windows = v != "0",
                "clean_toolbar" => s.clean_toolbar = v == "1",
                "edge_thumbnails" => s.pdf_side.edge = v != "0",
                "default_zoom" => s.default_zoom = match v {
                    "width" => DefaultZoom::Width, "last" => DefaultZoom::Last, _ => DefaultZoom::Page,
                },
                "pin_opacity" => if let Ok(n) = v.parse() { s.pin_opacity = ((i32::clamp(n, 50, 90) + 5) / 10 * 10) as u8; },
                "ui_size" => if let Ok(n) = v.parse() { s.ui_size = stepped(n, 50, 150); },
                "updates" => s.updates = v != "0",
                "sized" => s.sized = v == "1",
                "fast_wheel" => s.fast_wheel = v != "0",
                "clean_start" => legacy = v == "1",
                "clean_images" => images = Some(v == "1"),
                "clean_pdfs" => pdfs = Some(v == "1"),
                "ghost" => s.ghost = v != "0",
                "update_checked" => s.update_checked = v.parse().unwrap_or(0),
                "update_skip" => s.update_skip = v.chars().filter(|c| c.is_ascii_digit() || *c == '.').take(24).collect(),
                _ => {}
            }
        }
        // An older window may preserve the legacy key at the end of the file.
        // Up to 0.13.1 the PDF keys applied to both types.
        s.image_side = Sidebar {
            enabled: image_enabled.unwrap_or(s.pdf_side.enabled),
            edge: image_edge.unwrap_or(s.pdf_side.edge),
        };
        s.clean_images = images.unwrap_or(legacy);
        s.clean_pdfs = pdfs.unwrap_or(legacy);
        let d = Settings::default();
        s.width = if s.width.is_finite() { s.width.clamp(360.0, 10000.0) } else { d.width };
        s.height = if s.height.is_finite() { s.height.clamp(300.0, 10000.0) } else { d.height };
        s
    }

    pub fn text(&self) -> String {
        format!(
            "theme={}\nwidth={:.0}\nheight={:.0}\nmaximized={}\nzoom={}\nnight={}\nrecent={}\nthumbnails={}\nedge_thumbnails={}\nimage_thumbnails={}\nimage_edge_thumbnails={}\nnew_windows={}\nimage_windows={}\nclean_toolbar={}\ndefault_zoom={}\npin_opacity={}\nui_size={}\nfast_wheel={}\nclean_images={}\nclean_pdfs={}\nghost={}\nupdates={}\nsized={}\nupdate_checked={}\nupdate_skip={}\n",
            self.theme.key(),
            self.width,
            self.height,
            self.maximized as u8,
            self.zoom.key(),
            self.night as u8,
            self.recent as u8,
            self.pdf_side.enabled as u8,
            self.pdf_side.edge as u8,
            self.image_side.enabled as u8,
            self.image_side.edge as u8,
            self.new_windows as u8,
            self.image_windows as u8,
            self.clean_toolbar as u8,
            self.default_zoom.key(),
            self.pin_opacity,
            self.ui_size,
            self.fast_wheel as u8,
            self.clean_images as u8,
            self.clean_pdfs as u8,
            self.ghost as u8,
            self.updates as u8,
            self.sized as u8,
            self.update_checked,
            self.update_skip
        )
    }

    pub fn load() -> Settings {
        let s = file().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| Settings::parse(&t)).unwrap_or_default();
        s.saved.0.replace(Some(s.text()));
        s
    }

    /// Writes the settings file (whole, through a temporary file). False when it couldn't be.
    pub fn save(&self) -> bool {
        let Some(f) = file() else { return false };
        let local = self.text();
        if self.saved.0.borrow().as_ref() == Some(&local) { return true; }
        if crate::profile::update(&f, |disk| {
            let merged = merge_settings(self.saved.0.borrow().as_deref().unwrap_or(""), &local, disk);
            (merged, ())
        }).is_err() {
            return false;
        }
        self.saved.0.replace(Some(local));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_view_is_independent_by_type_and_migrates_both_old_defaults() {
        use std::path::Path;
        for legacy in [false, true] {
            let old = format!("clean_start={}\n", legacy as u8);
            let s = Settings::parse(&old);
            assert_eq!((s.clean_images, s.clean_pdfs), (legacy, legacy));
            for images in [false, true] {
                for pdfs in [false, true] {
                    let prefs = Settings { clean_images: images, clean_pdfs: pdfs, ..s.clone() };
                    let s = Settings::parse(&(prefs.text() + &old));
                    assert_eq!(s.start_clean(None), images && pdfs);
                    assert_eq!(s.start_clean(Some(Path::new("Landscape.JPEG"))), images);
                    assert_eq!(s.start_clean(Some(Path::new("Page.PDF"))), pdfs);
                }
            }
            let a = Settings { clean_images: !legacy, ..s.clone() };
            let b = Settings { clean_pdfs: !legacy, ..s.clone() };
            let merged = Settings::parse(&merge_settings(&s.text(), &a.text(), &b.text()));
            assert_eq!((merged.clean_images, merged.clean_pdfs), (!legacy, !legacy));
        }
    }

    #[test]
    fn a_previous_window_sees_opening_preferences_and_can_change_them_back() {
        let mut last = Settings::default();
        let mut local = Settings { clean_pdfs: true, ..last.clone() }; // unsaved local switch
        let disk = Settings { clean_images: true, image_windows: false, new_windows: false, night: true, ..last.clone() };
        local.sync_opening(&mut last, &disk);
        assert!(local.clean_images && local.clean_pdfs);
        assert!(!local.image_windows && !local.new_windows && !local.night);
        local.clean_images = false;
        let saved = Settings::parse(&merge_settings(&last.text(), &local.text(), &disk.text()));
        assert!(saved.night && !saved.clean_images && saved.clean_pdfs);
    }

    #[test]
    fn image_and_pdf_window_preferences_are_independent() {
        use std::path::Path;
        for image in [false, true] {
            for pdf in [false, true] {
                let s = Settings { image_windows: image, new_windows: pdf, ..Settings::default() };
                let s = Settings::parse(&s.text());
                assert_eq!(s.separate_window(Path::new("photo.JPG")), image);
                assert_eq!(s.separate_window(Path::new("file.pdf")), pdf);
            }
        }
    }

    #[test]
    fn closing_another_window_preserves_new_preferences() {
        let old = Settings::default();
        let disk = Settings { new_windows: false, clean_toolbar: true, ..old.clone() };
        let local = Settings { night: true, ..old.clone() };
        assert_eq!(Settings::parse(&merge_settings(&old.text(), &local.text(), &disk.text())), Settings { night: true, ..disk });
    }

    #[test]
    fn merging_uses_keys_and_the_last_disk_value() {
        let merged = merge_settings("a=1\nb=2\n", "b=2\na=3\nc=4\n", "b=1\n b = 5\nfuture=blue\n");
        assert_eq!(merged, "b=5\na=3\nc=4\nfuture=blue\n");
    }

    #[test]
    fn not_a_number_sizes_fall_back() {
        let s = Settings::parse("width=NaN
height=inf
");
        assert_eq!((s.width, s.height), (Settings::default().width, Settings::default().height));
    }

    #[test]
    fn sidebar_preferences_migrate_and_round_trip_independently() {
        for enabled in [false, true] {
            for edge in [false, true] {
                let s = Settings::parse(&format!("thumbnails={}\nedge_thumbnails={}\n", enabled as u8, edge as u8));
                assert_eq!(s.pdf_side, Sidebar { enabled, edge });
                assert_eq!(s.image_side, s.pdf_side);
                for n in 0..3 {
                    let images = Sidebar { enabled: n != 2, edge: n == 0 };
                    let prefs = Settings { image_side: images, ..s.clone() };
                    let restored = Settings::parse(&prefs.text());
                    assert_eq!(restored.image_side.selection(), n);
                    assert_eq!(restored.pdf_side, s.pdf_side);
                }
            }
        }
    }

    #[test]
    fn separate_windows_keep_each_others_sidebar_changes() {
        let mut last = Settings::default();
        let mut a = last.clone();
        let mut b = last.clone();
        a.pdf_side.enabled = false;
        b.image_side.edge = false;
        let saved = Settings::parse(&merge_settings(&last.text(), &a.text(), &b.text()));
        a.sync_opening(&mut last, &saved);
        assert_eq!((a.pdf_side.selection(), a.image_side.selection()), (2, 1));
    }

    #[test]
    fn legacy_sidebar_and_out_of_range_values() {
        let s = Settings::parse("sidebar=1\npin_opacity=61\nui_size=500");
        assert!(!s.text().contains("sidebar="));
        assert_eq!((s.pin_opacity, s.ui_size), (60, 150));
        assert_eq!(s.default_zoom, DefaultZoom::Page);
        assert!(s.pdf_side.edge);
        assert_eq!(stepped(-1, 50, 90), 50);
        assert_eq!(stepped(98, 50, 150), 100);
        for opacity in [50, 60, 70, 80, 90] {
            for size in (50..=150).step_by(5) {
                let s = Settings { pin_opacity: opacity, ui_size: size, ..Settings::default() };
                assert_eq!(Settings::parse(&s.text()), s);
            }
        }
    }

    #[test]
    fn round_trip_and_bad_values() {
        for zoom in [Zoom::Width, Zoom::Page, Zoom::Fixed(1.0), Zoom::Fixed(1.25)] {
            let s = Settings { theme: Choice::Oled, width: 1200.0, height: 900.0, maximized: true, zoom, night: true, recent: false, pdf_side: Sidebar { enabled: false, edge: false }, image_side: Sidebar { enabled: false, edge: false }, new_windows: false, image_windows: false, clean_toolbar: true, default_zoom: DefaultZoom::Last, pin_opacity: 70, ui_size: 115, fast_wheel: false, clean_images: true, clean_pdfs: false, ghost: false, updates: false, sized: true, update_checked: 1_790_000_000, update_skip: "0.8.0".into(), saved: Saved::default() };
            assert_eq!(Settings::parse(&s.text()), s);
        }
        let t = Settings::parse("theme=purple\nwidth=abc\nheight=5\nnoise\nzoom=huge\n");
        assert_eq!(t.theme, Choice::System);
        assert!(t.pdf_side.enabled);
        assert_eq!(t.width, 980.0);
        assert_eq!(t.height, 300.0);
        assert_eq!(t.zoom, Zoom::Width);
        // files from 0.1/0.2 have no zoom line: fit width, as before
        assert_eq!(Settings::parse("theme=dark\n").zoom, Zoom::Width);
        assert_eq!(Settings::parse("zoom=99").zoom, Zoom::Fixed(MAX_ZOOM));
    }
}
