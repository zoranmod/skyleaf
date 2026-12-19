//! Draws Skyleaf's app icon into resources/skyleaf.ico and resources/icon-256.png from the Sky
//! family's master, design/logos/skyleaf.svg (a bare glyph with Skyleaf's own green gradient,
//! DESIGN.md section 13: the leaf with a vein that opens towards the stem).
//!
//!     cargo run --example make_icon
//!
//! Each size is drawn from the 64 x 64 master on its own pixel grid (16 to 256 px, as section 13
//! lists); a strip of the small sizes, enlarged, is written beside it to check them by eye.

fn render(svg: &str, size: u32) -> resvg::tiny_skia::Pixmap {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default()).expect("svg");
    // Thin veins must not land on a single pixel or disappear at 16/20 px.
    // Integrate colour and coverage together so the transparent cut has no
    // dark or pale fringe against either light or dark Windows backgrounds.
    const GRID: u32 = 4;
    let hi = size * GRID;
    let mut samples = resvg::tiny_skia::Pixmap::new(hi, hi).unwrap();
    let k = hi as f32 / tree.size().width();
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(k, k), &mut samples.as_mut());
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).unwrap();
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0u32; 4];
            for row in y * GRID..(y + 1) * GRID {
                let start = ((row * hi + x * GRID) * 4) as usize;
                for pixel in samples.data()[start..start + GRID as usize * 4].as_chunks::<4>().0 {
                    for (channel, v) in sum.iter_mut().zip(pixel) {
                        *channel += u32::from(*v);
                    }
                }
            }
            let count = GRID * GRID;
            let offset = ((y * size + x) * 4) as usize;
            pixmap.data_mut()[offset..offset + 4].copy_from_slice(&sum.map(|v| ((v + count / 2) / count) as u8));
        }
    }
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
                if p.alpha() > 0 {
                    // (over the grey, as it would be drawn)
                    let a = p.alpha() as u32;
                    let bg = [128u32, 132, 140];
                    let c = p.demultiply();
                    let mix = |v: u8, b: u32| ((v as u32 * a + b * (255 - a)) / 255) as u8;
                    out.pixels_mut()[((gap + y) * width + left + x) as usize] =
                        resvg::tiny_skia::ColorU8::from_rgba(mix(c.red(), bg[0]), mix(c.green(), bg[1]), mix(c.blue(), bg[2]), 255).premultiply();
                }
            }
        }
        left += m.width() * zoom + gap;
    }
    out.encode_png().unwrap()
}

fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let svg = std::fs::read_to_string(root.join("design/logos/skyleaf.svg")).expect("design/logos/skyleaf.svg");
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 128, 256];
    let maps: Vec<resvg::tiny_skia::Pixmap> = sizes.iter().map(|&s| render(&svg, s)).collect();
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
    let dir = root.join("resources");
    std::fs::write(dir.join("skyleaf.ico"), ico).unwrap();
    std::fs::write(dir.join("icon-256.png"), &pngs[sizes.len() - 1]).unwrap();
    // for a look at the small sizes: the temp folder, or the folder named in SKYLEAF_ICON_PREVIEW
    let preview =
        std::env::var_os("SKYLEAF_ICON_PREVIEW").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let small: Vec<&resvg::tiny_skia::Pixmap> = maps.iter().filter(|m| m.width() <= 48).collect();
    std::fs::write(preview.join("skyleaf-icon-strip.png"), strip(&small, 8)).unwrap();
    println!("resources/skyleaf.ico ({} sizes)", sizes.len());
}
