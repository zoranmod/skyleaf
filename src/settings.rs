//! The few things Skyleaf remembers: the theme and the window's size, in
//! %APPDATA%\Skyleaf\settings.txt (plain "key=value" lines).

use std::path::PathBuf;

use crate::theme::Choice;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub theme: Choice,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { theme: Choice::System, width: 980.0, height: 1000.0, maximized: false }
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
                _ => {}
            }
        }
        s.width = s.width.clamp(360.0, 10000.0);
        s.height = s.height.clamp(300.0, 10000.0);
        s
    }

    pub fn text(&self) -> String {
        format!(
            "theme={}\nwidth={:.0}\nheight={:.0}\nmaximized={}\n",
            self.theme.key(),
            self.width,
            self.height,
            self.maximized as u8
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
        let _ = std::fs::write(f, self.text());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_bad_values() {
        let s = Settings { theme: Choice::Oled, width: 1200.0, height: 900.0, maximized: true };
        assert_eq!(Settings::parse(&s.text()), s);
        let t = Settings::parse("theme=purple\nwidth=abc\nheight=5\nnoise\n");
        assert_eq!(t.theme, Choice::System);
        assert_eq!(t.width, 980.0);
        assert_eq!(t.height, 300.0);
    }
}
