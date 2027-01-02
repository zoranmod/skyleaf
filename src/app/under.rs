//! What the panes show under the in-window signs, so that each group of
//! signs can lie on the softened colour of its own place.
use super::*;
use std::hash::{Hash, Hasher};

pub(super) struct Layer {
    /// Left, top, width and height in the pane's device pixels.
    pub rect: [f32; 4],
    pub turns: u8,
    pub image: Arc<RenderImage>,
}

pub(super) struct Region {
    /// The pane in the window's device pixels.
    pub frame: [f32; 4],
    pub ground: u32,
    pub paper: u32,
    pub pages: Vec<[f32; 4]>,
    pub layers: Vec<Layer>,
}

#[derive(Default)]
pub(super) struct Under {
    pub wanted: bool,
    /// The window's client size in device pixels. Nothing outside it is ever under a sign.
    pub client: (f32, f32),
    pub regions: Vec<Region>,
}

pub(super) fn rgb(c: Hsla) -> u32 {
    let c = c.to_rgb();
    let part = |v: f32| (v.clamp(0., 1.) * 255.).round() as u32;
    part(c.r) << 16 | part(c.g) << 8 | part(c.b)
}

fn within(r: [f32; 4], x: f32, y: f32) -> bool {
    x >= r[0] && y >= r[1] && x < r[0] + r[2] && y < r[1] + r[3]
}

impl Layer {
    fn color(&self, x: f32, y: f32, below: u32) -> Option<u32> {
        let [left, top, w, h] = self.rect;
        if !within(self.rect, x, y) {
            return None;
        }
        let (u, v) = ((x - left) / w, (y - top) / h);
        let (u, v) = match self.turns & 3 {
            0 => (u, v),
            1 => (v, 1. - u),
            2 => (1. - u, 1. - v),
            _ => (1. - v, u),
        };
        let size = self.image.size(0);
        let (iw, ih) = (size.width.0.max(1) as usize, size.height.0.max(1) as usize);
        let at = |f: f32, n: usize| ((f * n as f32) as usize).min(n - 1);
        let i = (at(v, ih) * iw + at(u, iw)) * 4;
        let px = self.image.as_bytes(0)?.get(i..i + 4)?;
        let a = u32::from(px[3]);
        // BGRA, over whatever the pane shows through a transparent picture.
        let part = |n: usize, shift: u32| (u32::from(px[n]) * a + (below >> shift & 255) * (255 - a) + 127) / 255;
        Some(part(2, 16) << 16 | part(1, 8) << 8 | part(0, 0))
    }
}

impl Under {
    pub fn begin(&mut self, wanted: bool, client: (f32, f32)) {
        self.wanted = wanted;
        self.client = client;
        self.regions.clear();
    }

    /// Changes whenever a plate could look different.
    pub fn key(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let floats = |v: &[f32; 4], h: &mut std::collections::hash_map::DefaultHasher| v.map(f32::to_bits).hash(h);
        for r in &self.regions {
            floats(&r.frame, &mut h);
            (r.ground, r.paper).hash(&mut h);
            for page in &r.pages {
                floats(page, &mut h);
            }
            for layer in &r.layers {
                floats(&layer.rect, &mut h);
                (layer.turns, Arc::as_ptr(&layer.image) as usize).hash(&mut h);
            }
        }
        h.finish()
    }

    pub fn color(&self, window: u32, x: i32, y: i32) -> u32 {
        // Past the window's edge the edge itself repeats.
        let (x, y) = ((x as f32 + 0.5).clamp(0.5, (self.client.0 - 0.5).max(0.5)), (y as f32 + 0.5).clamp(0.5, (self.client.1 - 0.5).max(0.5)));
        let Some(r) = self.regions.iter().find(|r| within(r.frame, x, y)) else {
            return window;
        };
        let (x, y) = (x - r.frame[0], y - r.frame[1]);
        let below = if r.pages.iter().any(|p| within(*p, x, y)) { r.paper } else { r.ground };
        r.layers.iter().rev().find_map(|layer| layer.color(x, y, below)).unwrap_or(below)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_takes_the_picture_then_the_paper_then_the_ground() {
        let mut pixels = image::RgbaImage::new(2, 1);
        pixels.put_pixel(0, 0, image::Rgba([30, 20, 10, 255]));
        pixels.put_pixel(1, 0, image::Rgba([0, 0, 0, 0]));
        let image = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(pixels)]));
        let layer = |turns| Layer { rect: [10., 10., 20., 20.], turns, image: image.clone() };
        let mut under = Under { client: (400., 300.), ..Default::default() };
        under.regions.push(Region {
            frame: [100., 50., 200., 200.],
            ground: 0x101112,
            paper: 0xffffff,
            pages: vec![[0., 0., 40., 300.]],
            layers: vec![layer(0)],
        });
        assert_eq!(under.color(0x777777, 5, 5), 0x777777);
        assert_eq!(under.color(0x777777, 112, 62), 0x0a141e);
        assert_eq!(under.color(0x777777, 128, 62), 0xffffff);
        assert_eq!(under.color(0x777777, 135, 62), 0xffffff);
        assert_eq!(under.color(0x777777, 160, 62), 0x101112);
        let before = under.key();
        under.regions[0].layers[0] = layer(2);
        assert_eq!(under.color(0x777777, 128, 62), 0x0a141e);
        assert_ne!(before, under.key());
    }

    #[test]
    fn beside_and_past_the_window_edge_the_edge_repeats() {
        let mut under = Under { client: (400., 300.), ..Default::default() };
        under.regions.push(Region { frame: [0., 0., 400., 300.], ground: 0x1e2127, paper: 0xffffff, pages: vec![[0., -40., 400., 900.]], layers: vec![] });
        for (x, y) in [(-30, -30), (200, -30), (430, -30), (-30, 150), (430, 150), (-30, 330), (200, 330), (430, 330), (0, 0), (399, 299)] {
            assert_eq!(under.color(0x1e2127, x, y), 0xffffff, "{x} {y}");
        }
    }
}
