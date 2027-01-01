//! Skyfold's line icons: drawn on a 20 × 20 grid with 1.6 px round strokes, kept in the exe and
//! drawn by GPUI at the screen's real resolution (sharp at any DPI); coloured per use.

use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};

const fn icon(name: &'static str, body: &'static str) -> (&'static str, &'static str) {
    (name, body)
}

const ICONS: &[(&str, &str)] = &[
    icon("open", r#"<path d="M2.5 6.2a2 2 0 0 1 2-2h3.3l1.8 1.8h5.9a2 2 0 0 1 2 2v6.8a2 2 0 0 1-2 2h-11a2 2 0 0 1-2-2z"/>"#),
    icon("add-text", r#"<path d="M3 6V3.5h11V6M8.5 3.5v12M5.5 15.5h6M15.5 10v6m-3-3h6"/>"#),
    icon("print", r#"<path d="M6 7V3.5h8V7"/><path d="M6 14H4.5A1.5 1.5 0 0 1 3 12.5v-4A1.5 1.5 0 0 1 4.5 7h11A1.5 1.5 0 0 1 17 8.5v4a1.5 1.5 0 0 1-1.5 1.5H14"/><path d="M6.5 11.5h7v5h-7z"/>"#),
    icon("fit-width", r#"<rect x="2.5" y="4" width="15" height="12" rx="2"/><path d="M6 10h8M8 8l-2 2 2 2M12 8l2 2-2 2"/>"#),
    icon("fit-page", r#"<path d="M3 6.5V4.5a1.5 1.5 0 0 1 1.5-1.5h2M13.5 3h2A1.5 1.5 0 0 1 17 4.5v2M17 13.5v2a1.5 1.5 0 0 1-1.5 1.5h-2M6.5 17h-2A1.5 1.5 0 0 1 3 15.5v-2"/><rect x="7" y="6" width="6" height="8" rx="1"/>"#),
    icon("search", r#"<circle cx="9" cy="9" r="5"/><path d="M13 13l4 4"/>"#),
    icon("up", r#"<path d="M5 12.5l5-5 5 5"/>"#),
    icon("down", r#"<path d="M5 7.5l5 5 5-5"/>"#),
    icon("keyboard", r#"<rect x="2" y="4" width="16" height="12" rx="2"/><path d="M5.5 8h.2m2.8 0h.2m2.8 0h.2m2.8 0h.2M6.5 12h7"/>"#),
    icon("minimize", r#"<path d="M4 10h12"/>"#),
    icon("maximize", r#"<rect x="4" y="4" width="12" height="12" rx="2"/>"#),
    icon("restore", r#"<rect x="3" y="7" width="10" height="10" rx="1.7"/><path d="M7 5a2 2 0 0 1 2-2h6a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2"/>"#),
    icon("close", r#"<path d="M5.5 5.5l9 9M14.5 5.5l-9 9"/>"#),
    icon("minus", r#"<path d="M5 10h10"/>"#),
    icon("plus", r#"<path d="M10 5v10M5 10h10"/>"#),
    // Theme in the title bar follows the selection. Appearance uses a painter's palette.
    icon("theme", r#"<path d="M10 2.5a7.5 7.5 0 1 0 0 15c1.4 0 1.8-.9 1.2-2-1-1.8.1-3 1.7-3h1.9c1.7 0 2.7-1.3 2.7-3C17.5 5.5 14.1 2.5 10 2.5z"/><path d="M6 9v.2m2-3.1v.2m3.5-.6v.2M14.1 8v.2" stroke-width="2"/>"#),
    icon("system", r#"<rect x="2" y="3.5" width="16" height="11.5" rx="2"/><path d="M7 17.5h6M10 15v2.5M4.5 11.5h11"/>"#),
    icon("sun", r#"<circle cx="10" cy="10" r="3.6"/><path d="M10 1.7v1.7m0 13.2v1.7M1.7 10h1.7m13.2 0h1.7M4.1 4.1l1.2 1.2m9.4 9.4 1.2 1.2M4.1 15.9l1.2-1.2m9.4-9.4 1.2-1.2"/>"#),
    icon("moon", r#"<path d="M8 2.8A7.5 7.5 0 1 0 17.2 12 7.1 7.1 0 0 1 8 2.8zM14.5 2.8v4.4m-2.2-2.2h4.4"/>"#),
    icon("oled", r#"<circle cx="10" cy="10" r="7.4"/><path d="M9 6v6m-3-3h6m.5 2.5v3M11 13h3"/>"#),
    icon("photo", r#"<rect x="2.5" y="3.5" width="15" height="13" rx="2"/><path d="m3 14 4.1-4 3.4 3.2 2.8-2.7 4.2 4.2"/><circle cx="12.8" cy="7.2" r="1.1"/>"#),
    icon("document", r#"<path d="M10.8 2.3H5.9a1.5 1.5 0 0 0-1.5 1.5v12.4a1.5 1.5 0 0 0 1.5 1.5h8.2a1.5 1.5 0 0 0 1.5-1.5V7.1zM10.5 2.6v4.6h4.6M7.5 10.6h5m-5 3h3.2"/>"#),
    icon("history", r#"<path d="M3.3 8a7 7 0 1 1 1.1 6M2.8 4.3v4h4M10 6v4l2.8 1.6"/>"#),
    icon("toolbar", r#"<rect x="2.5" y="3.5" width="15" height="13" rx="2"/><path d="M3 8.5h14M5.5 6h.2M8.5 6h.2M14.2 6h.3"/>"#),
    icon("scroll", r#"<rect x="4.7" y="2" width="10.6" height="16" rx="5.3"/><path d="M10 5.5V9"/>"#),
    icon("opacity", r#"<path d="M10 2.1c-2.4 3.2-5.6 6.5-5.6 10a5.6 5.6 0 1 0 11.2 0C15.6 8.6 12.4 5.3 10 2.1zM7.4 12.5a2.6 2.6 0 0 0 2 2.2"/>"#),
    icon("size", r#"<path d="M2.5 6V4h10v2M7.5 4v12m-2 0h4m2.3-6V8.5h6V10m-3-1.5V16m-1.6 0h3.2"/>"#),
    icon("rotate-right", r#"<path d="M16.8 7.7A7 7 0 1 0 17 12m-.1-8.8v4.6h-4.6"/>"#),
    icon("rotate-left", r#"<path d="M3.2 7.7A7 7 0 1 1 3 12m.1-8.8v4.6h4.6"/>"#),
    icon("save", r#"<path d="M4.5 2.8h8.7l4 4v8.7c0 1-.7 1.7-1.7 1.7h-11c-1 0-1.7-.7-1.7-1.7v-11c0-1 .7-1.7 1.7-1.7zM6 3v5h7V3M6 17v-5h8v5"/>"#),
    icon("launch", r#"<path d="M11.5 3h5.6v5.6M17 3 9 11M7.5 4H4.7C3.8 4 3 4.8 3 5.7v9.6c0 .9.8 1.7 1.7 1.7h9.6c.9 0 1.7-.8 1.7-1.7v-2.8"/>"#),
    icon("update", r#"<path d="M3.3 8a7 7 0 0 1 12.6-2l1.3 2m0-4.4V8h-4.4M16.7 12a7 7 0 0 1-12.6 2l-1.3-2m0 4.4V12h4.4"/>"#),
    icon("daily", r#"<rect x="2.8" y="4" width="14.4" height="13.2" rx="2"/><path d="M6.6 2v4m6.8-4v4M3 8.4h14m-10.2 4 2.2 2 3.9-3.8"/>"#),
    icon("copy", r#"<rect x="7" y="7" width="10" height="10" rx="1.8"/><path d="M4.5 13H4a1.5 1.5 0 0 1-1.5-1.5V4A1.5 1.5 0 0 1 4 2.5h7.5A1.5 1.5 0 0 1 13 4v.5"/>"#),
    icon("trash", r#"<path d="M2.8 5.4h14.4M7 5v-.9A1.6 1.6 0 0 1 8.6 2.5h2.8A1.6 1.6 0 0 1 13 4.1V5M4.7 5.7l.8 10a1.7 1.7 0 0 0 1.7 1.7h5.6a1.7 1.7 0 0 0 1.7-1.7l.8-10M8.4 9v5m3.2-5v5"/>"#),
    icon("code", r#"<path d="M6 5.5 2 10l4 4.5M14 5.5l4 4.5-4 4.5M11.5 3 8.5 17"/>"#),
    icon("license", r#"<circle cx="10" cy="7.5" r="5.3"/><path d="M6.7 12 6 17.8l4-2.2 4 2.2-.7-5.8M8.2 7.4l1.4 1.4L12 6.4"/>"#),
    icon("log", r#"<path d="M3 5h.3M3 10h.3M3 15h.3M7 5h10M7 10h10M7 15h7"/>"#),
    icon("actual", r#"<circle cx="8.7" cy="8.7" r="6"/><path d="m13 13 4.4 4.4M7.3 7l1.9-1.2v5.6"/>"#),
    icon("select", r#"<rect x="2.8" y="2.8" width="14.4" height="14.4" rx="1.8" stroke-dasharray="2.3 3.1"/><path d="M6.5 10.2 9 12.6l4.5-5.1"/>"#),
    icon("error", r#"<circle cx="10" cy="10" r="7.5"/><path d="M10 6v5M10 13.8v.2"/>"#),
    // Settings' tabs: a gear (General), an open book (Reading), "i" in a ring (About)
    icon("gear", r#"<circle cx="10" cy="10" r="2.6"/><path d="M10 2.8v2M10 15.2v2M2.8 10h2M15.2 10h2M4.9 4.9l1.4 1.4M13.7 13.7l1.4 1.4M4.9 15.1l1.4-1.4M13.7 6.3l1.4-1.4"/><circle cx="10" cy="10" r="5.2"/>"#),
    icon("book", r#"<path d="M10 5.5C8.6 4.4 6.6 4 3.5 4v11c3.1 0 5.1.4 6.5 1.5 1.4-1.1 3.4-1.5 6.5-1.5V4c-3.1 0-5.1.4-6.5 1.5z"/><path d="M10 5.5v11"/>"#),
    icon("info", r#"<circle cx="10" cy="10" r="7.5"/><path d="M10 9v5M10 6.2v.1"/>"#),
    // the warning sign: every error, in red (Sky design D23)
    icon("warn", r#"<path d="M8.6 3.9a1.6 1.6 0 0 1 2.8 0l6 10.6a1.6 1.6 0 0 1-1.4 2.4H4a1.6 1.6 0 0 1-1.4-2.4z"/><path d="M10 7.8v3.6M10 14v.1"/>"#),
    icon("split", r#"<rect x="2.5" y="4" width="15" height="12" rx="2"/><path d="M10 4v12"/>"#),
    icon("link", r#"<path d="M8.4 11.6l3.2-3.2"/><path d="M9.1 6.4l1.3-1.3a2.9 2.9 0 0 1 4.1 4.1l-1.3 1.3"/><path d="M10.9 13.6l-1.3 1.3a2.9 2.9 0 0 1-4.1-4.1l1.3-1.3"/>"#),
    icon("left", r#"<path d="M12.5 5l-5 5 5 5"/>"#),
    icon("right", r#"<path d="M7.5 5l5 5-5 5"/>"#),
    icon("find", r#"<path d="M3 5h9M3 9h5M3 13h4"/><circle cx="12.4" cy="11.9" r="3.4"/><path d="M15 14.5l2.6 2.6"/>"#),
    icon("text-size", r#"<path d="M2.5 15.5 6.6 5h.5l4.1 10.5M3.9 12h5.9M12.2 15.5l2.6-6.6h.4l2.6 6.6M13.1 13.2h3.8"/>"#),
    icon("box", r#"<rect x="3.2" y="3.2" width="13.6" height="13.6" rx="3.6"/>"#),
    icon("box-full", r#"<rect x="2.5" y="2.5" width="15" height="15" rx="4.2" fill="black" stroke="none"/>"#),
    icon("pin-on", r#"<path d="M7.2 3h5.6l-.9 4.6 2.6 2.9H5.5l2.6-2.9z" fill="black"/><path d="M10 10.5V17"/>"#),
    icon("check", r#"<path d="M4.5 10.5l3.5 3.5 7.5-8"/>"#),
    icon("more", r#"<circle cx="4.5" cy="10" r="1.25" fill="black" stroke="none"/><circle cx="10" cy="10" r="1.25" fill="black" stroke="none"/><circle cx="15.5" cy="10" r="1.25" fill="black" stroke="none"/>"#),
    // a push pin (pin on top), two pages one behind the other (fade), corners round a page (clean view)
    icon("unpin", r#"<path d="M3 3l14 14M7.5 3h5.3l-.9 4.6 2.6 2.9M7.1 8.7l-1.6 1.8h5M10 10.5V17"/>"#),
    icon("mic", r#"<rect x="7" y="2" width="6" height="10.5" rx="3"/><path d="M4 9.5a6 6 0 0 0 12 0M10 15.5V18M7.6 18h4.8"/>"#),
    icon("pin", r#"<path d="M7.2 3h5.6l-.9 4.6 2.6 2.9H5.5l2.6-2.9z"/><path d="M10 10.5V17"/>"#),
    icon("fade", r#"<circle cx="10" cy="10" r="7"/><path d="M10 3a7 7 0 0 0 0 14Z" fill="black" stroke="none"/>"#),
    icon("clean", r#"<path d="M3 7V4.5A1.5 1.5 0 0 1 4.5 3H7M13 3h2.5A1.5 1.5 0 0 1 17 4.5V7M17 13v2.5a1.5 1.5 0 0 1-1.5 1.5H13M7 17H4.5A1.5 1.5 0 0 1 3 15.5V13"/><path d="M7.5 7.5h5M7.5 10h5M7.5 12.5h3"/>"#),
    // a window with a column on its left (the sidebar)
    icon("sidebar", r#"<rect x="2.5" y="4" width="15" height="12" rx="2"/><path d="M7.5 4v12"/>"#),
    icon("lock", r#"<rect x="4.5" y="8.5" width="11" height="8.5" rx="2"/><path d="M7 8.5V6.5a3 3 0 0 1 6 0v2"/>"#),
];

pub fn svg(name: &str) -> Option<String> {
    // A second cached mask around a floating glyph keeps it legible on mixed imagery.
    // Filled ellipsis dots have no stroke. Expand their silhouette explicitly.
    let rim_more = name == "rim-more";
    let (name, stroke) = name.strip_prefix("rim-").map_or((name, "1.6"), |n| (n, "3.9"));
    let body = ICONS.iter().find(|(n, _)| *n == name)?.1;
    let dots;
    let body = if rim_more {
        dots = body.replace("r=\"1.25\"", "r=\"2.35\"");
        dots.as_str()
    } else { body };
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20" fill="none" stroke="black" stroke-width="{stroke}" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#
    ))
}

pub const LOGO: &str = "icons/skyleaf.svg";

/// Serves "icons/<name>.svg" to GPUI.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == LOGO {
            return Ok(Some(Cow::Borrowed(include_bytes!("../design/logos/skyleaf.svg"))));
        }
        let name = path.trim_start_matches("icons/").trim_end_matches(".svg");
        Ok(svg(name).map(|s| Cow::Owned(s.into_bytes())))
    }

    fn list(&self, _path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS.iter().map(|(n, _)| SharedString::from(format!("icons/{n}.svg"))).chain(std::iter::once(LOGO.into())).collect())
    }
}

pub fn path(name: &str) -> SharedString {
    SharedString::from(format!("icons/{name}.svg"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn assets_render_with_the_viewer_svg_features() {
        use gpui::AssetSource;
        for path in super::Assets.list("icons").unwrap() {
            let data = super::Assets.load(&path).unwrap().unwrap();
            let svg = std::str::from_utf8(&data).unwrap();
            assert!(!svg.contains("<text") && !svg.contains("<image"), "unsupported SVG content in {path}");
            let tree = resvg::usvg::Tree::from_data(&data, &Default::default()).unwrap();
            let mut map = resvg::tiny_skia::Pixmap::new(32, 32).unwrap();
            let scale = 32.0 / tree.size().width();
            resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut map.as_mut());
            assert!(map.pixels().iter().any(|px| px.alpha() > 0), "empty icon {path}");
        }
    }

    #[test]
    fn every_icon_is_an_svg() {
        for (name, _) in super::ICONS {
            let s = super::svg(name).unwrap();
            assert!(super::svg(&format!("rim-{name}")).unwrap().contains("stroke-width=\"3.9\""));
            assert!(s.starts_with("<svg") && s.ends_with("</svg>"));
        }
        assert!(super::svg("nope").is_none());
    }
}
