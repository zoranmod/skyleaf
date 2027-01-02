//! The Sky family's drawn glass (DESIGN.md section 7, Skyshot's `src/glass.rs`) for Skyleaf's
//! floating panels: the screen under a panel, taken as it opens, at a quarter size, blurred,
//! calmed when large and tinted with the theme's glass colour, denser over a bright page. GPUI
//! draws it, scaled up, as the panel's background (the blur is smooth, so the GPU's scaling of
//! the quarter-size picture is all the detail it needs).

use std::sync::Arc;

use gpui::RenderImage;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CAPTUREBLT, ClientToScreen, GetDC, ReleaseDC, SRCCOPY,
};

use crate::dib::Dib;
use crate::theme::{Kind, tokens, tokens::glass::drawn as recipe};

/// A panel's backdrop: the picture (a quarter of the panel's size, already tinted) and the size
/// in logical pixels of the rectangle it was taken of.
#[derive(Clone)]
pub struct Backdrop {
    pub image: Arc<RenderImage>,
    pub size: (f32, f32),
    /// Where it was taken (logical px in the window's client area), to tell a moved panel.
    pub at: (f32, f32),
    /// The theme it was tinted for (a theme change takes it again).
    pub kind: Kind,
}

/// Takes the backdrop of the rectangle (x, y, w, h) of `hwnd`'s client area, in logical pixels
/// at `scale`, for a panel of the theme `kind`. None where Windows gives no picture: the panel
/// is then solid (`surface`), as DESIGN.md asks.
pub fn take(hwnd: HWND, (x, y, w, h): (f32, f32, f32, f32), scale: f32, kind: Kind) -> Option<Backdrop> {
    let (dw, dh) = ((w * scale).round() as i32, (h * scale).round() as i32);
    let mut origin = POINT { x: (x * scale).round() as i32, y: (y * scale).round() as i32 };
    if !unsafe { ClientToScreen(hwnd, &mut origin) }.as_bool() {
        return None;
    }
    let mut b = take_screen((origin.x, origin.y, dw, dh), scale, kind)?;
    b.at = (x, y);
    Some(b)
}

/// The backdrop of the screen rectangle (x, y, w, h) in device pixels, for a window or panel of
/// that size at `scale` (its `at` is the rectangle's origin in logical pixels).
pub fn take_screen((x, y, dw, dh): (i32, i32, i32, i32), scale: f32, kind: Kind) -> Option<Backdrop> {
    if !scale.is_finite() || scale <= 0.0 { return None; }
    let mut shot = grab(x, y, dw, dh)?;
    let (w, h) = (dw as f32 / scale, dh as f32 / scale);
    // Read the selected bitmap directly instead of duplicating every screen pixel.
    let (bw, bh, data) = glass(shot.bytes()?, dw as usize, dh as usize, w.min(h), kind);
    let picture = image::RgbaImage::from_raw(bw as u32, bh as u32, data)?;
    Some(Backdrop { image: Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(picture)])), size: (w, h), at: (x as f32 / scale, y as f32 / scale), kind })
}

/// The backdrop behind a window that is on the screen (its client area), taken without the
/// window in it: it is left out of screen pictures for the moment the picture takes.
pub fn take_behind(hwnd: HWND, scale: f32, kind: Kind) -> Option<Backdrop> {
    without(hwnd, |area| take_screen(area, scale, kind))
}

/// The glass a note is written on, at a quarter of its size, and the least of it that keeps the
/// text readable over what is behind (0 to 1). `shown` leaves the note itself out of the picture.
pub struct Sheet {
    pub size: (i32, i32),
    /// BGRA, opaque.
    pub pixels: Vec<u8>,
    pub least: f32,
}

pub fn sheet(hwnd: HWND, kind: Kind, shown: bool) -> Option<Sheet> {
    let take = |(x, y, w, h): (i32, i32, i32, i32)| {
        let mut shot = grab(x, y, w, h)?;
        // Until the note is really left out, Windows gives black in its place, all but its corners
        // and edge. It takes a few frames; a background that is black stays so and costs the wait.
        for _ in 0..6 {
            if !shown || !blank(shot.bytes()?) {
                break;
            }
            let _ = unsafe { windows::Win32::Graphics::Dwm::DwmFlush() };
            std::thread::sleep(std::time::Duration::from_millis(12));
            shot = grab(x, y, w, h)?;
        }
        let src = shot.bytes()?;
        let (w, h) = (w as usize, h as usize);
        let (bw, bh, mut pixels) = glass(src, w, h, 0., kind);
        calm_light(&mut pixels, bw, kind);
        let least = least_glass(src, w, h, &pixels, kind);
        Some(Sheet { size: (bw as i32, bh as i32), pixels, least })
    };
    if shown {
        return without(hwnd, take);
    }
    let mut r = windows::Win32::Foundation::RECT::default();
    let mut origin = POINT::default();
    unsafe {
        windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut r).ok()?;
        ClientToScreen(hwnd, &mut origin).as_bool().then_some(())?;
    }
    take((origin.x, origin.y, r.right, r.bottom))
}

/// Whether a picture (BGRA) is black but for a few pixels.
fn blank(pixels: &[u8]) -> bool {
    let all = pixels.as_chunks::<4>().0;
    let lit = all.iter().step_by(97).filter(|p| p[..3] != [0; 3]).count();
    lit * 20 <= all.len().div_ceil(97)
}

/// The mean brightness (0 to 255) of thin lines round a rectangle of the screen.
pub fn light_around((x, y, w, h): (i32, i32, i32, i32)) -> Option<f32> {
    const OFF: i32 = 6;
    let (mut sum, mut count) = (0f32, 0f32);
    for (x, y, w, h) in [(x, y - OFF - 4, w, 4), (x, y + h + OFF, w, 4), (x - OFF - 4, y, 4, h), (x + w + OFF, y, 4, h)] {
        // (a line past the edge of the screen shows nothing)
        let Some(mut shot) = grab(x, y, w, h) else { continue };
        let pixels = shot.bytes()?.as_chunks::<4>().0;
        if pixels.iter().all(|p| p[..3] == [0; 3]) {
            continue;
        }
        for p in pixels.iter().step_by(5) {
            sum += (p[0] as f32 + 2. * p[1] as f32 + p[2] as f32) / 4.;
            count += 1.;
        }
    }
    (count > 0.).then(|| sum / count)
}

fn without<T>(hwnd: HWND, take: impl FnOnce((i32, i32, i32, i32)) -> Option<T>) -> Option<T> {
    use windows::Win32::Graphics::Dwm::DwmFlush;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetWindowDisplayAffinity, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WINDOW_DISPLAY_AFFINITY,
    };
    struct Restore(HWND, WINDOW_DISPLAY_AFFINITY);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = unsafe { SetWindowDisplayAffinity(self.0, self.1) };
        }
    }
    let mut r = windows::Win32::Foundation::RECT::default();
    let mut origin = POINT::default();
    unsafe {
        GetClientRect(hwnd, &mut r).ok()?;
        if !ClientToScreen(hwnd, &mut origin).as_bool() {
            return None;
        }
        let mut previous = 0;
        GetWindowDisplayAffinity(hwnd, &mut previous).ok()?;
        SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).ok()?;
        let _restore = Restore(hwnd, WINDOW_DISPLAY_AFFINITY(previous));
        DwmFlush().ok()?;
        DwmFlush().ok()?;
        take((origin.x, origin.y, r.right, r.bottom))
    }
}

/// The screen's pixels in (x, y, w, h) (device pixels), BGRA.
fn grab(x: i32, y: i32, dw: i32, dh: i32) -> Option<Dib> {
    if dw < 4 || dh < 4 {
        return None;
    }
    let shot = Dib::new(dw, dh)?;
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        // CAPTUREBLT includes a pinned, layered window in the material.
        let took = BitBlt(shot.dc, 0, 0, dw, dh, Some(screen), x, y, SRCCOPY | CAPTUREBLT);
        ReleaseDC(None, screen);
        took.ok()?;
    }
    Some(shot)
}

/// The glass of a BGRA picture `w` by `h`: a quarter-size picture, BGRA, ready to show. `short`
/// is the panel's shorter side in units (a large one is calmed).
fn glass(src: &[u8], w: usize, h: usize, short: f32, kind: Kind) -> (usize, usize, Vec<u8>) {
    let down = recipe::DOWNSCALE as usize;
    let (bw, bh) = (w.div_ceil(down), h.div_ceil(down));
    // eight samples in each 4 x 4 block
    let mut a = vec![[0f32; 3]; bw * bh];
    for by in 0..bh {
        for bx in 0..bw {
            let mut acc = [0u32; 3];
            for (oy, ox) in [(0usize, 0usize), (0, 2), (2, 0), (2, 2), (1, 1), (3, 3), (1, 3), (3, 1)] {
                let px = (bx * down + ox).min(w - 1);
                let py = (by * down + oy).min(h - 1);
                let i = (py * w + px) * 4;
                acc = [acc[0] + src[i] as u32, acc[1] + src[i + 1] as u32, acc[2] + src[i + 2] as u32];
            }
            a[by * bw + bx] = [acc[0] as f32 / 8.0, acc[1] as f32 / 8.0, acc[2] as f32 / 8.0];
        }
    }
    // three box passes each way (close to a Gaussian), wider for a larger surface
    let r = (bw.min(bh) as i32 / 7).clamp(5, 22);
    let n = (2 * r + 1) as f32;
    let mut line = vec![[0f32; 3]; bw.max(bh)];
    for _ in 0..recipe::BLUR_PASSES as usize {
        for (len, stride, starts) in [(bw, 1usize, bh), (bh, bw, bw)] {
            for k in 0..starts {
                let base = if stride == 1 { k * bw } else { k };
                let at = |i: i32| a[base + (i.clamp(0, len as i32 - 1) as usize) * stride];
                let mut acc = [0f32; 3];
                for d in -r..=r {
                    let p = at(d);
                    acc = [acc[0] + p[0], acc[1] + p[1], acc[2] + p[2]];
                }
                for i in 0..len as i32 {
                    line[i as usize] = [acc[0] / n, acc[1] / n, acc[2] / n];
                    let (out, inn) = (at(i - r), at(i + r + 1));
                    acc = [acc[0] - out[0] + inn[0], acc[1] - out[1] + inn[1], acc[2] - out[2] + inn[2]];
                }
                for (i, v) in line.iter().take(len).enumerate() {
                    a[base + i * stride] = *v;
                }
            }
        }
    }
    // calming (a large surface shows what is behind as a hint), and how bright it is behind
    let keep = (1.0 - (short - recipe::CALM_FROM) / recipe::CALM_SPAN).clamp(recipe::CALM_MIN_KEEP, 1.0);
    let count = a.len().max(1) as f32;
    let avg = a.iter().fold([0f32; 3], |s, p| [s[0] + p[0], s[1] + p[1], s[2] + p[2]]).map(|v| v / count);
    let lum = a.iter().map(|p| (p[0] + 2.0 * p[1] + p[2]) / 4.0).sum::<f32>() / count;
    // the tint, denser over a bright backdrop (the light theme: over a dark one); OLED is black glass
    let (glass, tint) = match kind {
        Kind::Light => (tokens::GLASS_LIGHT.tint, tint_alpha(255.0 - lum)),
        Kind::Dark => (tokens::GLASS_DARK.tint, tint_alpha(lum)),
        Kind::Oled => {
            let [lo, hi] = recipe::OLED_TINT_ALPHA;
            (tokens::GLASS_OLED.tint, lo + (hi - lo) * lum / 255.0)
        }
    };
    let g = [((glass >> 8) & 255) as f32, ((glass >> 16) & 255) as f32, ((glass >> 24) & 255) as f32]; // BGR
    let t = tint / 255.0;
    // One broad reflection across the sheet. Keep whites neutral and OLED black.
    // Calculate the light once on the small texture, never in the frame loop.
    let dark = kind == Kind::Dark;
    let mut out = Vec::with_capacity(bw * bh * 4);
    for (i, p) in a.iter().enumerate() {
        // (rounded with a little noise, different for each pixel: no bands on a smooth backdrop)
        let noise = grain(i as u32);
        let gray = (p[0] + 2.0 * p[1] + p[2]) * 0.25;
        let light = if dark {
            let u = (i % bw) as f32 / bw as f32;
            let v = (i / bw) as f32 / bh as f32;
            0.065 * (1.0 - 0.56 * u - 0.84 * v).max(0.0).powi(2)
        } else { 0.0 };
        for c in 0..3 {
            let source = if dark { (p[c] + (p[c] - gray) * 0.28).clamp(0., 255.) } else { p[c] };
            let calmed = source * keep + avg[c] * (1.0 - keep);
            let base = calmed * (1.0 - t) + g[c] * t;
            let v = base + ([255., 235., 222.][c] - base) * light;
            out.push((v + noise).floor().clamp(0.0, 255.0) as u8);
        }
        out.push(255);
    }
    (bw, bh, out)
}

/// Keeps the glass itself dark enough for light text, or light enough for dark text, whatever
/// shines through it. Its colour stays.
fn calm_light(pixels: &mut [u8], width: usize, kind: Kind) {
    let rows = pixels.chunks_exact_mut(width * 4);
    let height = rows.len() as f32;
    for (y, row) in rows.enumerate() {
        for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let luma = (p[0] as f32 + 2. * p[1] as f32 + p[2] as f32) / 4.;
            let shift = match kind {
                // Meet the hairline of reflected light at the top of a note.
                // Dark glass has its own reflection in glass(). OLED stays black.
                Kind::Light => {
                    let light = 5. - 7. * y as f32 / height - 3. * x as f32 / width as f32;
                    (222. - luma).max(0.) * 0.75 + light
                }
                Kind::Dark | Kind::Oled if luma > 74. => (74. - luma) * 0.8,
                _ => continue,
            };
            for c in &mut p[..3] {
                *c = (*c as f32 + shift).round().clamp(0., 255.) as u8;
            }
        }
    }
}

/// How much glass the text needs: enough for a contrast of 4.5 over nearly all of what is behind,
/// and more where that is busy, as another page of text is.
fn least_glass(src: &[u8], w: usize, h: usize, glass: &[u8], kind: Kind) -> f32 {
    const BLOCK: usize = 16;
    let text = if kind == Kind::Light { tokens::LIGHT.text } else { tokens::DARK.text };
    let luma = |p: &[u8]| (p[0] as f32 + 2. * p[1] as f32 + p[2] as f32) / 4.;
    let ink = luma(&[(text >> 8) as u8, (text >> 16) as u8, (text >> 24) as u8]);
    let down = recipe::DOWNSCALE as usize;
    let stride = w.div_ceil(down);
    let linear = |v: f32| {
        let v = (v / 255.).clamp(0., 1.);
        if v <= 0.04 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    // Solve the old 4.5:1 luma test once for the limiting paper value, then
    // vote for the minimum opacity of each block with its *local* glass.
    // An average tint can hide a problem along a bright strip of a photograph.
    let light = kind == Kind::Light;
    let ratio = if light { 4.5 } else { 1. / 4.5 };
    let limit = (linear(ink) + 0.05) * ratio - 0.05;
    let threshold = (1.055 * limit.powf(1. / 2.4) - 0.055) * 255.;
    let readable = |v: f32| if light { v >= threshold } else { v <= threshold };
    let (mut steps, mut rough) = ([0usize; 21], 0.);
    for y in (0..h).step_by(BLOCK) {
        for x in (0..w).step_by(BLOCK) {
            let mut all = [0f32; 16];
            for (i, v) in all.iter_mut().enumerate() {
                let (px, py) = ((x + i % 4 * 4 + i / 4).min(w - 1), (y + i / 4 * 4 + i % 4).min(h - 1));
                *v = luma(&src[(py * w + px) * 4..]);
            }
            let mean = all.iter().sum::<f32>() / 16.;
            rough += all.iter().map(|v| (v - mean).abs()).sum::<f32>() / 16.;
            let row = (y + BLOCK / 2).min(h - 1) / down;
            let col = (x + BLOCK / 2).min(w - 1) / down;
            let paper = luma(&glass[4 * (row * stride + col)..]);
            let step = if readable(mean) {
                0
            } else if !readable(paper) {
                20
            } else {
                ((threshold - mean) * 20. / (paper - mean)).ceil().min(20.) as usize
            };
            steps[step] += 1;
        }
    }
    let n = steps.iter().sum::<usize>().max(1);
    let mut good = 0;
    let needed = steps.iter().position(|count| {
        good += count;
        good * 100 >= n * 97
    }).unwrap_or(20) as f32 / 20.;
    // On a second page of text halve the sharp detail that still shows through.
    let busy = ((rough / n as f32 - 7.) / 30.).clamp(0., 1.) * 0.90;
    needed.max(busy)
}

/// White noise, 0 to 1. Neighbours must not resemble each other: this picture is shown four times
/// as large, where any pattern along a row turns into visible streaks.
pub(crate) fn grain(i: u32) -> f32 {
    let mut h = i ^ (i >> 16);
    h = h.wrapping_mul(0x85eb_ca6b);
    h = (h ^ (h >> 13)).wrapping_mul(0xc2b2_ae35);
    ((h ^ (h >> 16)) >> 24) as f32 / 255.0
}

/// A window or panel's tint density over a backdrop this bright (0 to 255).
fn tint_alpha(bright: f32) -> f32 {
    let base = recipe::tint_alpha::PANEL;
    (base + (recipe::TINT_ALPHA_BRIGHT_MAX - base) * bright / 255.0).min(recipe::TINT_ALPHA_CAP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_not_yet_left_out_is_told_from_a_dark_background() {
        let mut shot = vec![0u8; 400 * 300 * 4];
        assert!(blank(&shot));
        // its edge and corners are already the background
        for x in 0..400 {
            shot[x * 4] = 90;
        }
        assert!(blank(&shot));
        // a dark window behind, one step from black
        shot.fill(1);
        assert!(!blank(&shot));
        // black below, a light strip above
        shot.fill(0);
        shot[..400 * 30 * 4].fill(200);
        assert!(!blank(&shot));
    }

    #[test]
    fn grain_has_no_pattern_along_a_row() {
        let n = 20_000;
        let a: Vec<f32> = (0..n).map(|i| grain(i) - 0.5).collect();
        let of = |lag: usize| a.iter().zip(&a[lag..]).map(|(x, y)| x * y).sum::<f32>();
        let all = of(0);
        for lag in 1..40 {
            assert!((of(lag) / all).abs() < 0.05, "{lag}: {}", of(lag) / all);
        }
    }

    #[test]
    fn text_gets_more_glass_only_over_what_would_hide_it() {
        let of = |kind, f: &dyn Fn(usize, usize) -> u8| {
            let (w, h) = (160, 128);
            let src: Vec<u8> = (0..w * h).flat_map(|i| [f(i % w, i / w), f(i % w, i / w), f(i % w, i / w), 255]).collect();
            let (bw, _, mut paper) = glass(&src, w, h, 0., kind);
            calm_light(&mut paper, bw, kind);
            least_glass(&src, w, h, &paper, kind)
        };
        assert_eq!(of(Kind::Dark, &|_, _| 30), 0.);
        assert_eq!(of(Kind::Light, &|_, _| 235), 0.);
        assert!(of(Kind::Dark, &|_, _| 255) > 0.5);
        assert!(of(Kind::Light, &|_, _| 20) > 0.5);
        // dark lines on a dark ground: no light to hide white letters, but many edges
        assert!(of(Kind::Dark, &|x, _| if x / 3 % 2 == 0 { 0 } else { 110 }) > 0.4);
    }

    #[test]
    fn a_bright_strip_needs_its_own_tint_and_busy_paper_stays_quiet() {
        let (w, h) = (161usize, 127usize);
        let mut src = vec![25u8; w * h * 4];
        let (bw, _, mut paper) = glass(&src, w, h, 0., Kind::Dark);
        for row in src.chunks_exact_mut(w * 4) {
            row[..32 * 4].fill(255);
        }
        let uniform = least_glass(&src, w, h, &paper, Kind::Dark);
        for row in paper.chunks_exact_mut(bw * 4) {
            row[..8 * 4].fill(74);
        }
        assert!(least_glass(&src, w, h, &paper, Kind::Dark) > uniform);
        for (i, p) in src.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            p.fill(if (i % w) % 2 == 0 { 0 } else { 198 });
        }
        assert!(least_glass(&src, w, h, &paper, Kind::Dark) >= 0.89);
    }

    #[test]
    fn light_notes_have_a_soft_reflection_without_tinting_oled() {
        let mut white = [240; 16 * 16 * 4];
        calm_light(&mut white, 16, Kind::Light);
        assert_eq!(white[0], 245);
        assert!(white[white.len() - 4] <= 236);
        let mut black = [0; 16 * 16 * 4];
        calm_light(&mut black, 16, Kind::Oled);
        assert!(black.iter().all(|&c| c == 0));
    }

    #[test]
    fn highlight_is_directional_and_oled_stays_neutral() {
        let src = vec![35u8; 96 * 80 * 4];
        let (_, _, dark) = glass(&src, 96, 80, 80., Kind::Dark);
        let (_, _, oled) = glass(&src, 96, 80, 80., Kind::Oled);
        assert!(dark[0] > dark[dark.len()-4]+8);
        assert!(oled[0].abs_diff(oled[oled.len()-4]) <= 1);
        assert!(dark.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 255));
    }

    #[test]
    fn glass_is_a_quarter_size_and_tinted_denser_over_white() {
        let white = vec![255u8; 80 * 60 * 4];
        let (bw, bh, data) = glass(&white, 80, 60, 60.0, Kind::Dark);
        assert_eq!((bw, bh), (20, 15));
        assert_eq!(data.len(), 20 * 15 * 4);
        // over white the dark tint is at its densest: well below white, not black
        let v = data[0] as u32;
        assert!((40..=120).contains(&v), "{v}");
        let black = vec![0u8; 80 * 60 * 4];
        let (_, _, dark) = glass(&black, 80, 60, 60.0, Kind::Dark);
        assert!(dark[0] < data[0]);
    }
}
