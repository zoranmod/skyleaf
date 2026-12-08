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
    icon("search", r#"<circle cx="9" cy="9" r="5"/><path d="M13 13l4 4"/>"#),
    icon("up", r#"<path d="M5 12.5l5-5 5 5"/>"#),
    icon("down", r#"<path d="M5 7.5l5 5 5-5"/>"#),
    icon("close", r#"<path d="M5.5 5.5l9 9M14.5 5.5l-9 9"/>"#),
    icon("minus", r#"<path d="M5 10h10"/>"#),
    icon("plus", r#"<path d="M10 5v10M5 10h10"/>"#),
    icon("theme", r#"<circle cx="10" cy="10" r="7"/><path d="M10 3a7 7 0 0 1 0 14z" fill="black" stroke="none"/>"#),
    icon("error", r#"<circle cx="10" cy="10" r="7.5"/><path d="M10 6v5M10 13.8v.2"/>"#),
    icon("split", r#"<rect x="2.5" y="4" width="15" height="12" rx="2"/><path d="M10 4v12"/>"#),
    icon("link", r#"<path d="M8.4 11.6l3.2-3.2"/><path d="M9.1 6.4l1.3-1.3a2.9 2.9 0 0 1 4.1 4.1l-1.3 1.3"/><path d="M10.9 13.6l-1.3 1.3a2.9 2.9 0 0 1-4.1-4.1l1.3-1.3"/>"#),
    icon("left", r#"<path d="M12.5 5l-5 5 5 5"/>"#),
    icon("right", r#"<path d="M7.5 5l5 5-5 5"/>"#),
    icon("check", r#"<path d="M4.5 10.5l3.5 3.5 7.5-8"/>"#),
    icon("more", r#"<circle cx="4.5" cy="10" r="1.25" fill="black" stroke="none"/><circle cx="10" cy="10" r="1.25" fill="black" stroke="none"/><circle cx="15.5" cy="10" r="1.25" fill="black" stroke="none"/>"#),
    // a push pin (pin on top), two pages one behind the other (fade), corners round a page (clean view)
    icon("pin", r#"<path d="M7.2 3h5.6l-.9 4.6 2.6 2.9H5.5l2.6-2.9z"/><path d="M10 10.5V17"/>"#),
    icon("fade", r#"<rect x="3" y="3" width="9.5" height="11" rx="1.6"/><rect x="7.5" y="6" width="9.5" height="11" rx="1.6" stroke-dasharray="1.6 2.2"/>"#),
    icon("clean", r#"<path d="M3 7V4.5A1.5 1.5 0 0 1 4.5 3H7M13 3h2.5A1.5 1.5 0 0 1 17 4.5V7M17 13v2.5a1.5 1.5 0 0 1-1.5 1.5H13M7 17H4.5A1.5 1.5 0 0 1 3 15.5V13"/><path d="M7.5 7.5h5M7.5 10h5M7.5 12.5h3"/>"#),
    // a window with a column on its left (the sidebar)
    icon("sidebar", r#"<rect x="2.5" y="4" width="15" height="12" rx="2"/><path d="M7.5 4v12"/>"#),
    icon("lock", r#"<rect x="4.5" y="8.5" width="11" height="8.5" rx="2"/><path d="M7 8.5V6.5a3 3 0 0 1 6 0v2"/>"#),
    // the Skyleaf mark: a page with a turned corner, and a small cloud on it (Skyfold's family);
    // examples/make_icon.rs draws the same shapes for the app icon
    icon("mark", r#"<path d="M6.1 2.5h5.4l4 4v9.4a1.6 1.6 0 0 1-1.6 1.6H6.1a1.6 1.6 0 0 1-1.6-1.6V4.1a1.6 1.6 0 0 1 1.6-1.6z"/><path d="M11.5 2.5v2.9a1.1 1.1 0 0 0 1.1 1.1h2.9"/><path d="M8.2 14h3.7a1.35 1.35 0 0 0 .15-2.69 1.95 1.95 0 0 0-3.7-.45 1.6 1.6 0 0 0-.15 3.14z"/>"#),
    // the same drawn large (the empty window), with a finer line: at 1.6 it would look heavy
    icon("mark-large", r#"<g stroke-width="1.1"><path d="M6.1 2.5h5.4l4 4v9.4a1.6 1.6 0 0 1-1.6 1.6H6.1a1.6 1.6 0 0 1-1.6-1.6V4.1a1.6 1.6 0 0 1 1.6-1.6z"/><path d="M11.5 2.5v2.9a1.1 1.1 0 0 0 1.1 1.1h2.9"/><path d="M8.2 14h3.7a1.35 1.35 0 0 0 .15-2.69 1.95 1.95 0 0 0-3.7-.45 1.6 1.6 0 0 0-.15 3.14z"/></g>"#),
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
