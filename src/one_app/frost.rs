//! A group of signs over a page or photo lies on that content's own colour,
//! softened. On paper the plate is paper and on a night photo it is night, so
//! no theme-coloured label is stuck on the document.
use super::*;
use crate::notes::chrome::covered;

const TENT: [f32; 7] = [1., 2., 3., 4., 3., 2., 1.];
const REACH: i32 = 3;
/// Relative luminance that keeps 4.5:1 for both inks of `ink`. The nearer
/// the two limits, the less a mid-tone picture is changed.
const DARK_MAX: f32 = 0.115;
const LIGHT_MIN: f32 = 0.4;
/// Where white and near-black ink read equally well.
const MIDDLE: f32 = 0.18;
/// A wider spread of luminance than this is a hard meeting of two things,
/// such as a dark picture on white paper. A sky or a night stays a gradient.
const HARD: f32 = 0.3;

/// The theme's inks for a plate. The quiet ink is firmer than on a plain
/// window, because the ground under it is not the theme's own.
pub(super) fn ink(dark: bool, oled: bool) -> tokens::Palette {
    match (dark, oled) {
        (true, true) => tokens::Palette { muted: 0xdde1e7ff, ..tokens::OLED },
        (true, false) => tokens::Palette { muted: 0xdde1e7ff, ..tokens::DARK },
        (false, _) => tokens::Palette { muted: 0x343b46ff, ..tokens::LIGHT },
    }
}

pub(super) struct Back {
    plate: RECT,
    step: i32,
    cols: i32,
    rgb: Vec<[f32; 3]>,
    pub dark: bool,
    /// One even colour underneath: the signs need hardly any edge, as on a note.
    flat: bool,
}

fn luma(c: [f32; 3]) -> f32 {
    let linear = |v: f32| {
        let v = v / 255.;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2])
}

/// Keep the hue of what is underneath, move only its lightness into range.
fn readable(c: [f32; 3], dark: bool) -> [f32; 3] {
    let y = luma(c);
    if dark && y > DARK_MAX {
        let (mut low, mut high) = (0f32, 1f32);
        for _ in 0..10 {
            let k = (low + high) / 2.;
            if luma(c.map(|v| v * k)) > DARK_MAX { high = k } else { low = k }
        }
        c.map(|v| v * low)
    } else if !dark && y < LIGHT_MIN {
        let (mut low, mut high) = (0f32, 1f32);
        for _ in 0..10 {
            let t = (low + high) / 2.;
            if luma(c.map(|v| v + (255. - v) * t)) < LIGHT_MIN { low = t } else { high = t }
        }
        c.map(|v| v + (255. - v) * high)
    } else {
        c
    }
}

impl Back {
    /// `sample` answers with 0xRRGGBB for a client pixel. `origin` is the row's corner.
    /// `ground` is the window's own colour beside a page.
    pub fn take(plate: RECT, origin: (i32, i32), step: i32, ground: u32, sample: &dyn Fn(i32, i32) -> u32) -> Self {
        let step = step.max(2);
        let cols = (plate.right - plate.left + step - 1) / step + 1;
        let rows = (plate.bottom - plate.top + step - 1) / step + 1;
        let (wide, tall) = (cols + 2 * REACH, rows + 2 * REACH);
        let q = step / 4;
        let mut raw = Vec::with_capacity((wide * tall) as usize);
        for j in 0..tall {
            for i in 0..wide {
                let x = origin.0 + plate.left + (i - REACH) * step;
                let y = origin.1 + plate.top + (j - REACH) * step;
                let mut sum = [0f32; 3];
                for (dx, dy) in [(-q, -q), (q, -q), (-q, q), (q, q)] {
                    let c = sample(x + dx, y + dy);
                    for (n, shift) in [16, 8, 0].into_iter().enumerate() {
                        sum[n] += (c >> shift & 255) as f32;
                    }
                }
                raw.push(sum.map(|v| v / 4.));
            }
        }
        let tent = |line: &dyn Fn(usize) -> [f32; 3]| {
            let mut sum = [0f32; 3];
            for (k, weight) in TENT.iter().enumerate() {
                let c = line(k);
                for n in 0..3 {
                    sum[n] += c[n] * weight;
                }
            }
            sum.map(|v| v / 16.)
        };
        let mut across = Vec::with_capacity((cols * tall) as usize);
        for j in 0..tall {
            for i in 0..cols {
                across.push(tent(&|k| raw[(j * wide + i) as usize + k]));
            }
        }
        let mut rgb = Vec::with_capacity((cols * rows) as usize);
        for j in 0..rows {
            for i in 0..cols {
                rgb.push(tent(&|k| across[((j + k as i32) * cols + i) as usize]));
            }
        }
        let lumas: Vec<f32> = rgb.iter().map(|c| luma(*c)).collect();
        let (darkest, lightest) = lumas.iter().fold((1f32, 0f32), |(a, b), y| (a.min(*y), b.max(*y)));
        if lightest - darkest > HARD {
            // Two unlike things meet under the plate. It takes one of them whole, never half and
            // half: the window's ground where it reaches beside the page, otherwise the larger part.
            // (seen along the middle, so a narrow strip above a photo does not count)
            let middle = origin.1 + (plate.top + plate.bottom) / 2;
            let beside = (0..cols).any(|i| sample(origin.0 + (plate.left + i * step).min(plate.right - 1), middle) == ground);
            let tone = if beside {
                [16, 8, 0].map(|shift| (ground >> shift & 255) as f32)
            } else {
                // From the plain samples, so paper stays paper.
                let half = (darkest + lightest) / 2.;
                let mut parts = [([0f32; 3], 0f32); 2];
                for j in 0..rows {
                    for i in 0..cols {
                        let c = raw[((j + REACH) * wide + i + REACH) as usize];
                        let part = &mut parts[usize::from(luma(c) >= half)];
                        part.0 = std::array::from_fn(|n| part.0[n] + c[n]);
                        part.1 += 1.;
                    }
                }
                let (sum, n) = if parts[1].1 >= parts[0].1 { parts[1] } else { parts[0] };
                sum.map(|v| v / n)
            };
            rgb.fill(tone);
        }
        let mean = rgb.iter().map(|c| luma(*c)).sum::<f32>() / rgb.len() as f32;
        let dark = mean < MIDDLE;
        for c in &mut rgb {
            *c = readable(*c, dark);
        }
        Self {
            plate,
            step,
            cols,
            rgb,
            dark,
            flat: lightest - darkest < 0.02,
        }
    }

    /// Equal for two plates that would be drawn alike.
    pub fn mark(&self, h: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        (self.plate.left, self.plate.top, self.plate.right, self.plate.bottom, self.flat).hash(h);
        for c in &self.rgb {
            c.map(|v| v.round() as u8).hash(h);
        }
    }

    fn at(&self, x: f32, y: f32) -> [f32; 3] {
        let (fx, fy) = (x / self.step as f32, y / self.step as f32);
        let (i, j) = (fx as usize, fy as usize);
        let (u, v) = (fx - i as f32, fy - j as f32);
        let cols = self.cols as usize;
        let node = |i: usize, j: usize| self.rgb[(j * cols + i).min(self.rgb.len() - 1)];
        let (a, b, c, d) = (node(i, j), node(i + 1, j), node(i, j + 1), node(i + 1, j + 1));
        std::array::from_fn(|n| (a[n] * (1. - u) + b[n] * u) * (1. - v) + (c[n] * (1. - u) + d[n] * u) * v)
    }

    /// The softened content as straight BGRA into a row `width` pixels wide,
    /// with a one-pixel rim of `edge` (0xRRGGBBAA) at `strength`.
    pub fn write(&self, row: &mut [u8], width: i32, radius: i32, edge: u32, strength: f32) {
        let (w, h) = (self.plate.right - self.plate.left, self.plate.bottom - self.plate.top);
        let (wf, hf, r) = (w as f32, h as f32, radius as f32);
        let rim = [8, 16, 24].map(|shift| (edge >> shift & 255) as f32);
        // On one even ground the signs stand bare, as on a note.
        let strength = if self.flat { 0. } else { strength };
        for j in 0..h {
            let start = ((self.plate.top + j) * width + self.plate.left) as usize * 4;
            let Some(line) = row.get_mut(start..start + w as usize * 4) else { return };
            for (i, px) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (x, y) = (i as f32 + 0.5, j as f32 + 0.5);
                let c = self.at(x - 0.5, y - 0.5);
                // Well inside, every pixel is whole and has no rim.
                let (a, t) = if x > 1.5 && y > 1.5 && x < wf - 1.5 && y < hf - 1.5 && ((x > r && x < wf - r) || (y > r && y < hf - r)) {
                    (1., 0.)
                } else {
                    let a = covered(x, y, wf, hf, r.max(0.5));
                    if a <= 0. {
                        continue;
                    }
                    let inner = if x < 1. || y < 1. || x > wf - 1. || y > hf - 1. {
                        0.
                    } else {
                        covered(x - 1., y - 1., wf - 2., hf - 2., (r - 1.).max(0.5))
                    };
                    (a, ((a - inner) / a).clamp(0., 1.) * strength)
                };
                for n in 0..3 {
                    let v = c[2 - n];
                    px[n] = (v + (rim[n] - v) * t).round().clamp(0., 255.) as u8;
                }
                px[3] = (a * 255.) as u8;
            }
        }
    }

    /// Changes when a sign on the plate needs the other ink.
    pub fn inks(&self, h: &mut impl std::hash::Hasher) {
        use std::hash::Hash;
        self.dark.hash(h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
        let linear = |c: [f32; 3]| {
            let f = |v: f32| {
                let v = v / 255.;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2])
        };
        let (x, y) = (linear(a), linear(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }
    fn parts(c: u32) -> [f32; 3] {
        [24, 16, 8].map(|s| (c >> s & 255) as f32)
    }

    #[test]
    fn any_content_keeps_text_and_signs_readable() {
        let plate = rect(0, 0, 120, 30);
        for level in (0..=255).step_by(5) {
            for tint in [[1., 1., 1.], [1., 0.4, 0.2], [0.2, 0.5, 1.], [0.3, 1., 0.3]] {
                let c = tint.map(|t: f32| (level as f32 * t) as u32);
                let back = Back::take(plate, (0, 0), 6, 0x123456, &|_, _| c[0] << 16 | c[1] << 8 | c[2]);
                let ink = ink(back.dark, false);
                for x in [0., 60., 119.] {
                    let under = back.at(x, 15.);
                    assert!(contrast(under, parts(ink.text)) >= 4.5, "{c:?} text");
                    assert!(contrast(under, parts(ink.muted)) >= 4.5, "{c:?} sign");
                }
            }
        }
    }

    #[test]
    fn flat_content_is_returned_unchanged_and_an_edge_is_softened() {
        let plate = rect(10, 0, 90, 30);
        let paper = Back::take(plate, (0, 0), 6, 0x123456, &|_, _| 0xffffff);
        assert!(!paper.dark && paper.flat && paper.at(40., 12.).iter().all(|v| (v - 255.).abs() < 0.01));
        let night = Back::take(plate, (0, 0), 6, 0x123456, &|_, _| 0x1e2127);
        assert!(night.dark && (night.at(3., 29.)[2] - 39.).abs() < 0.01);
        let sky = Back::take(plate, (0, 0), 6, 0x123456, &|x, _| if x < 50 { 0xa0c0e0 } else { 0xc0d8f4 });
        let (a, b, c) = (sky.at(0., 15.)[0], sky.at(40., 15.)[0], sky.at(80., 15.)[0]);
        assert!(a <= b + 0.01 && b <= c + 0.01 && a < c && !sky.flat);
        // A dark picture meeting white paper: the larger part, evenly.
        let paper = Back::take(plate, (0, 0), 6, 0x123456, &|x, _| if x < 22 { 0x102030 } else { 0xffffff });
        assert!(!paper.dark && !paper.flat);
        assert!(paper.at(80., 15.).iter().all(|v| *v > 245.) && paper.at(0., 15.)[2] > 245.);
        // Half beside the page: one plate in the window's colour, with one ink.
        let half = Back::take(plate, (0, 0), 6, 0x1e2127, &|x, _| if x < 40 { 0x1e2127 } else { 0xffffff });
        assert!(half.dark && (half.at(0., 15.)[2] - 39.).abs() < 0.01 && (half.at(79., 15.)[2] - 39.).abs() < 0.01);
        // A strip of ground above a photo leaves the plate to the photo.
        let strip = Back::take(plate, (0, 0), 6, 0xffffff, &|_, y| if y < 5 { 0xffffff } else { 0x102030 });
        assert!(strip.dark);
        let picture = Back::take(plate, (0, 0), 6, 0x123456, &|x, _| if x < 70 { 0x102030 } else { 0xffffff });
        assert!(picture.dark && [0., 30., 79.].iter().all(|x| picture.at(*x, 15.)[2] < 70.));
    }
}
