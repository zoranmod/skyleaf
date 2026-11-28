//! Draws Skyleaf's app icon (Skyfold's family: a dark rounded tile with a blue line mark) into
//! resources/skyleaf.ico and resources/icon-256.png.
//!
//!     cargo run --example make_icon
//!
//! Each size is drawn on its own, with the line made thicker at small sizes so it stays crisp.

const TOP: &str = "#1e293b";
const BOTTOM: &str = "#0b1220";
const LINE: &str = "#3b82f6";

/// The mark on the 20 × 20 grid of the app's icons (see src/icons.rs "mark").
const MARK: &str = r#"<path d="M5.2 2.5h6.3l4 4v10a1 1 0 0 1-1 1H5.2a1 1 0 0 1-1-1v-13a1 1 0 0 1 1-1z"/><path d="M11.5 2.5v3.2a.8.8 0 0 0 .8.8h3.2"/><path d="M7.4 14h5a1.6 1.6 0 0 0 .1-3.2 2.3 2.3 0 0 0-4.4-.5 1.85 1.85 0 0 0-.7 3.7z"/>"#;

fn svg(size: u32) -> String {
    let s = size as f32;
    let inset = 0.12 * s;
    let unit = (s - 2.0 * inset) / 20.0;
    // line width: 4.5 % of the tile, at least 1.25 px
    let line = (s * 0.045).max(1.25) / unit;
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{s}" height="{s}" viewBox="0 0 {s} {s}">
<defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{TOP}"/><stop offset="1" stop-color="{BOTTOM}"/></linearGradient></defs>
<rect width="{s}" height="{s}" rx="{r}" fill="url(#g)"/>
<g transform="translate({inset} {inset}) scale({unit})" fill="none" stroke="{LINE}" stroke-width="{line}" stroke-linecap="round" stroke-linejoin="round">{MARK}</g>
</svg>"##,
        r = s * 0.23
    )
}

fn render(size: u32) -> Vec<u8> {
    let tree = resvg::usvg::Tree::from_str(&svg(size), &resvg::usvg::Options::default()).expect("svg");
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).unwrap();
    resvg::render(&tree, resvg::tiny_skia::Transform::identity(), &mut pixmap.as_mut());
    pixmap.encode_png().unwrap()
}

fn main() {
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 96, 256];
    let pngs: Vec<Vec<u8>> = sizes.iter().map(|&s| render(s)).collect();
    // ICO: header, one directory entry per size, then the PNG images
    let mut ico = vec![0u8, 0, 1, 0];
    ico.extend((sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (s, png) in sizes.iter().zip(&pngs) {
        let b = if *s >= 256 { 0 } else { *s as u8 };
        ico.extend([b, b, 0, 0]);
        ico.extend(1u16.to_le_bytes());
        ico.extend(32u16.to_le_bytes());
        ico.extend((png.len() as u32).to_le_bytes());
        ico.extend(offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for png in &pngs {
        ico.extend(png);
    }
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("resources");
    std::fs::write(dir.join("skyleaf.ico"), ico).unwrap();
    std::fs::write(dir.join("icon-256.png"), &pngs[sizes.len() - 1]).unwrap();
    for (s, png) in sizes.iter().zip(&pngs) {
        if *s <= 32 {
            std::fs::write(std::env::temp_dir().join(format!("skyleaf-icon-{s}.png")), png).unwrap();
        }
    }
    println!("resources/skyleaf.ico ({} sizes)", sizes.len());
}
