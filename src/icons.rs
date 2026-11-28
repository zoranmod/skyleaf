//! Skyfold's line icons: drawn on a 20 × 20 grid with 1.6 px round strokes, kept in the exe and
//! drawn by GPUI at the screen's real resolution (sharp at any DPI); coloured per use.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

const fn icon(name: &'static str, body: &'static str) -> (&'static str, &'static str) {
    (name, body)
}

const ICONS: &[(&str, &str)] = &[
    icon("open", r#"<path d="M2.5 6.2a2 2 0 0 1 2-2h3.3l1.8 1.8h5.9a2 2 0 0 1 2 2v6.8a2 2 0 0 1-2 2h-11a2 2 0 0 1-2-2z"/>"#),
    icon("print", r#"<path d="M6 7V3.5h8V7"/><path d="M6 14H4.5A1.5 1.5 0 0 1 3 12.5v-4A1.5 1.5 0 0 1 4.5 7h11A1.5 1.5 0 0 1 17 8.5v4a1.5 1.5 0 0 1-1.5 1.5H14"/><path d="M6.5 11.5h7v5h-7z"/>"#),
    icon("fit-width", r#"<rect x="2.5" y="4" width="15" height="12" rx="2"/><path d="M6 10h8M8 8l-2 2 2 2M12 8l2 2-2 2"/>"#),
    icon("fit-page", r#"<path d="M3 6.5V4.5a1.5 1.5 0 0 1 1.5-1.5h2M13.5 3h2A1.5 1.5 0 0 1 17 4.5v2M17 13.5v2a1.5 1.5 0 0 1-1.5 1.5h-2M6.5 17h-2A1.5 1.5 0 0 1 3 15.5v-2"/><rect x="7" y="6" width="6" height="8" rx="1"/>"#),
    icon("minus", r#"<path d="M5 10h10"/>"#),
    icon("plus", r#"<path d="M10 5v10M5 10h10"/>"#),
    icon("theme", r#"<circle cx="10" cy="10" r="7"/><path d="M10 3a7 7 0 0 1 0 14z" fill="black" stroke="none"/>"#),
    icon("error", r#"<circle cx="10" cy="10" r="7.5"/><path d="M10 6v5M10 13.8v.2"/>"#),
    icon("lock", r#"<rect x="4.5" y="8.5" width="11" height="8.5" rx="2"/><path d="M7 8.5V6.5a3 3 0 0 1 6 0v2"/>"#),
    // the Skyleaf mark: a page with a turned corner, and a small cloud on it (Skyfold's family)
    icon("mark", r#"<path d="M5.2 2.5h6.3l4 4v10a1 1 0 0 1-1 1H5.2a1 1 0 0 1-1-1v-13a1 1 0 0 1 1-1z"/><path d="M11.5 2.5v3.2a.8.8 0 0 0 .8.8h3.2"/><path d="M7.4 14h5a1.6 1.6 0 0 0 .1-3.2 2.3 2.3 0 0 0-4.4-.5 1.85 1.85 0 0 0-.7 3.7z"/>"#),
];

pub fn svg(name: &str) -> Option<String> {
    let body = ICONS.iter().find(|(n, _)| *n == name)?.1;
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20" fill="none" stroke="black" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
    ))
}

/// Serves "icons/<name>.svg" to GPUI.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let name = path.trim_start_matches("icons/").trim_end_matches(".svg");
        Ok(svg(name).map(|s| Cow::Owned(s.into_bytes())))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS.iter().map(|(n, _)| SharedString::from(format!("icons/{n}.svg"))).collect())
    }
}

pub fn path(name: &str) -> SharedString {
    SharedString::from(format!("icons/{name}.svg"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_icon_is_an_svg() {
        for (name, _) in super::ICONS {
            let s = super::svg(name).unwrap();
            assert!(s.starts_with("<svg") && s.ends_with("</svg>"));
        }
        assert!(super::svg("nope").is_none());
    }
}
