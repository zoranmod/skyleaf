//! Draws Skyleaf's app icon (Skyfold's family: a dark rounded tile with a blue line mark) into
//! resources/skyleaf.ico and resources/icon-256.png.
//!
//!     cargo run --example make_icon
//!
//! Each size is drawn on its own, on that size's pixel grid: the page's outer edges sit on whole
//! pixels and the line is a whole (or half) number of pixels wide, so small sizes stay crisp. Up to
//! 24 px the cloud is a solid shape (a 1 px outline of it would be mush) and the line is lighter.

const TOP: &str = "#1e293b";
const BOTTOM: &str = "#0b1220";
const LINE: &str = "#3b82f6";
/// The line at 16–24 px: one pixel wide, so a step lighter to carry the same weight.
const LINE_SMALL: &str = "#60a5fa";

/// The cloud on the 20 × 20 grid of the app's icons (see src/icons.rs "mark"); its middle is at
/// (CLOUD_X, CLOUD_Y).
const CLOUD: &str = "M8.2 14h3.7a1.35 1.35 0 0 0 .15-2.69 1.95 1.95 0 0 0-3.7-.45 1.6 1.6 0 0 0-.15 3.14z";
const CLOUD_X: f32 = 9.96;
const CLOUD_Y: f32 = 11.85;

/// The nearest whole number with the same parity as `like` (so the shape centres on whole pixels).
fn same_parity(v: f32, like: u32) -> f32 {
    let r = v.round() as i64;
    if (r - like as i64) % 2 == 0 {
        r as f32
    } else if v >= r as f32 {
        (r + 1) as f32
    } else {
        (r - 1) as f32
    }
}

fn svg(size: u32) -> String {
    let s = size as f32;
    let small = size <= 24;
    // line width: about 4.5 % of the tile, in half pixels, at least 1 px
    let w = ((s * 0.045 * 2.0).round() / 2.0).max(1.0);
    // the page's outer box, in whole pixels, centred
    let h_out = same_parity(s * if small { 0.66 } else { 0.62 }, size);
    let w_out = same_parity((h_out - w) * 11.0 / 15.0 + w, size);
    let (x0, y0) = ((s - w_out) / 2.0 + w / 2.0, (s - h_out) / 2.0 + w / 2.0);
    let (x1, y1) = (s - x0, s - y0);
    let u = (x1 - x0) / 11.0; // one unit of the 20 × 20 grid
    let fold = if small { (4.0 * u).round() } else { 4.0 * u };
    let r = if small { 1.0 } else { 1.6 * u };
    let fr = if small { 0.0 } else { 1.1 * u };
    let line = if small { LINE_SMALL } else { LINE };
    let page = format!(
        "M{} {y0}H{}L{x1} {}V{}A{r} {r} 0 0 1 {} {y1}H{}A{r} {r} 0 0 1 {x0} {}V{}A{r} {r} 0 0 1 {} {y0}Z",
        x0 + r,
        x1 - fold,
        y0 + fold,
        y1 - r,
        x1 - r,
        x0 + r,
        y1 - r,
        y0 + r,
        x0 + r
    );
    let corner = format!("M{} {y0}V{}A{fr} {fr} 0 0 0 {} {}H{x1}", x1 - fold, y0 + fold - fr, x1 - fold + fr, y0 + fold);
    // the cloud, in the middle of the page below the turned corner
    let k = if small { u * 1.18 } else { u };
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + fold + y1) / 2.0);
    let cloud_paint = if small {
        format!(r#"fill="{line}" stroke="{line}" stroke-width="{}""#, 0.6 / k)
    } else {
        format!(r#"fill="none" stroke="{line}" stroke-width="{}""#, w / k)
    };
    let hl = (s / 170.0).max(1.0); // the tile's inner edge: a hairline, lighter at the top
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{s}" height="{s}" viewBox="0 0 {s} {s}">
<defs>
<linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{TOP}"/><stop offset="1" stop-color="{BOTTOM}"/></linearGradient>
<linearGradient id="e" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity="0.20"/><stop offset="0.5" stop-color="#fff" stop-opacity="0.06"/><stop offset="1" stop-color="#fff" stop-opacity="0.03"/></linearGradient>
</defs>
<rect width="{s}" height="{s}" rx="{rt}" fill="url(#g)"/>
<rect x="{hh}" y="{hh}" width="{hs}" height="{hs}" rx="{hr}" fill="none" stroke="url(#e)" stroke-width="{hl}"/>
<g fill="none" stroke="{line}" stroke-width="{w}" stroke-linecap="round" stroke-linejoin="round"><path d="{page}"/><path d="{corner}"/></g>
<path transform="translate({tx} {ty}) scale({k})" d="{CLOUD}" {cloud_paint} stroke-linecap="round" stroke-linejoin="round"/>
</svg>"##,
        rt = s * 0.23,
        hh = hl / 2.0,
        hs = s - hl,
        hr = s * 0.23 - hl / 2.0,
        tx = cx - CLOUD_X * k,
        ty = cy - CLOUD_Y * k,
    )
}

fn render(size: u32) -> resvg::tiny_skia::Pixmap {
    let tree = resvg::usvg::Tree::from_str(&svg(size), &resvg::usvg::Options::default()).expect("svg");
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).unwrap();
    resvg::render(&tree, resvg::tiny_skia::Transform::identity(), &mut pixmap.as_mut());
    pixmap
}

/// The small sizes side by side, each pixel drawn `zoom` times as large (to check them by eye).
fn strip(maps: &[&resvg::tiny_skia::Pixmap], zoom: u32) -> Vec<u8> {
    let gap = 16;
    let width: u32 = maps.iter().map(|m| m.width() * zoom + gap).sum::<u32>() + gap;
    let height = maps.iter().map(|m| m.height()).max().unwrap() * zoom + 2 * gap;
    let mut out = resvg::tiny_skia::Pixmap::new(width, height).unwrap();
    out.fill(resvg::tiny_skia::Color::from_rgba8(128, 132, 140, 255));
    let mut left = gap;
    for m in maps {
        for y in 0..m.height() * zoom {
            for x in 0..m.width() * zoom {
                let p = m.pixel(x / zoom, y / zoom).unwrap();
                if p.alpha() == 255 {
                    out.pixels_mut()[((gap + y) * width + left + x) as usize] = p;
                }
            }
        }
        left += m.width() * zoom + gap;
    }
    out.encode_png().unwrap()
}

fn main() {
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 96, 256];
    let maps: Vec<resvg::tiny_skia::Pixmap> = sizes.iter().map(|&s| render(s)).collect();
    let pngs: Vec<Vec<u8>> = maps.iter().map(|m| m.encode_png().unwrap()).collect();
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
    // for a look at the small sizes: the temp folder, or the folder named in SKYLEAF_ICON_PREVIEW
    let preview =
        std::env::var_os("SKYLEAF_ICON_PREVIEW").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let small: Vec<&resvg::tiny_skia::Pixmap> = maps.iter().filter(|m| m.width() <= 48).collect();
    std::fs::write(preview.join("skyleaf-icon-strip.png"), strip(&small, 8)).unwrap();
    println!("resources/skyleaf.ico ({} sizes)", sizes.len());
}
