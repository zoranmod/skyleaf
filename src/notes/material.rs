//! The glass of a note: what lies behind it, blurred and tinted once after a move, a resize or a
//! change of the window behind it. Never followed while nothing happens.
use super::*;
use crate::dib::Dib;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};

/// How often a note on thin glass looks at the edge of what is round it (ms). A film or a page
/// that turns white behind it changes without any word from Windows.
pub(super) const LOOK: u32 = 1500;

impl Note {
    /// A look at four thin lines just outside the note. Only where the glass is thin enough for it
    /// to matter, and only to take the glass again when the light has really changed.
    pub(super) fn watch(&self) {
        let look = self.appearance.get();
        let thin = f32::from(self.alpha.get()) / 100. < 0.95;
        let shown = unsafe { IsWindowVisible(self.hwnd.get()).as_bool() && !IsIconic(self.hwnd.get()).as_bool() };
        if !look.glass || !thin || !shown || !self.selected.get() {
            unsafe {
                let _ = KillTimer(Some(self.hwnd.get()), WATCH);
            }
            return;
        }
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.hwnd.get(), &mut r) };
        let Some(now) = crate::glass::light_around((r.left, r.top, r.right - r.left, r.bottom - r.top)) else { return };
        if self.around.replace(Some(now)).is_some_and(|before| (before - now).abs() > 14.) {
            self.refresh_paper();
        }
    }

    pub(super) fn refresh_paper(&self) {
        // A solid editor never needs a full-window background bitmap. Delay
        // sampling until the first transparency request, also on a tab change.
        if self.alpha.get() == 100 {
            self.paper.take();
            self.least.set(0.);
            self.rails().glass_floor(0);
            self.redraw_all();
            return;
        }
        let look = self.appearance.get();
        let r = self.bounds();
        let (w, h) = (r.right, r.bottom);
        let fits = w >= 4 && h >= 4 && i64::from(w) * i64::from(h) <= 9_000_000;
        let sheet = if look.glass && fits {
            let shown = unsafe { IsWindowVisible(self.hwnd.get()) }.as_bool();
            crate::glass::sheet(self.hwnd.get(), look.kind, shown)
        } else {
            None
        };
        // Never rely on unseen desktop colours to make text legible.
        let floor = sheet.as_ref().map_or(1., |s| s.least);
        self.around.set(None);
        unsafe {
            SetTimer(Some(self.hwnd.get()), WATCH, LOOK, None);
        }
        self.paper.replace(sheet.and_then(|s| {
            let mut paper = stretch(&s.pixels, s.size, (w, h))?;
            finish(&mut paper, look.kind, self.px(8).max(1) as usize);
            Some(paper)
        }));
        self.least.set(if self.paper.borrow().is_some() { floor } else { 1. });
        self.rails().glass_floor((self.least.get() * 100.).ceil() as u8);
        self.redraw_all();
    }
}

/// Looks at the glass again when another window comes to the front or has been moved: what is
/// behind a note may have changed. Windows tells; nothing is polled.
pub(super) struct Behind([HWINEVENTHOOK; 2]);

impl Behind {
    pub(super) fn watch() -> Self {
        unsafe extern "system" fn changed(_: HWINEVENTHOOK, _: u32, h: HWND, _: i32, _: i32, _: u32, _: u32) {
            for n in all() {
                if n.hwnd.get() != h && n.selected.get() && n.appearance.get().glass {
                    unsafe {
                        if IsWindowVisible(n.hwnd.get()).as_bool() && !IsIconic(n.hwnd.get()).as_bool() {
                            SetTimer(Some(n.hwnd.get()), REFRESH_GLASS, 300, None);
                        }
                    }
                }
            }
        }
        Self([EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MOVESIZEEND].map(|e| unsafe {
            SetWinEventHook(e, e, None, Some(changed), 0, 0, WINEVENT_OUTOFCONTEXT)
        }))
    }
}

impl Drop for Behind {
    fn drop(&mut self) {
        for hook in self.0 {
            unsafe {
                let _ = UnhookWinEvent(hook);
            }
        }
    }
}

pub(crate) fn materialize(b: &crate::glass::Backdrop, w: i32, h: i32) -> Option<Dib> {
    let size = b.image.size(0);
    stretch(b.image.as_bytes(0)?, (size.width.0, size.height.0), (w, h))
}

fn stretch(data: &[u8], (bw, bh): (i32, i32), (w, h): (i32, i32)) -> Option<Dib> {
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: bw,
            biHeight: -bh,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let surface = Dib::new(w, h)?;
    unsafe {
        SetStretchBltMode(surface.dc, HALFTONE);
        let _ = SetBrushOrgEx(surface.dc, 0, 0, None);
        let bits = Some(data.as_ptr().cast());
        if StretchDIBits(surface.dc, 0, 0, w, h, 0, 0, bw, bh, bits, &info, DIB_RGB_COLORS, SRCCOPY) <= 0 {
            return None;
        }
        let _ = GdiFlush();
    }
    Some(surface)
}

/// A hairline, brightest near the upper left. Let DWM finish the actual
/// corner: a square line clipped by a rounded window leaves bright barbs.
/// One physical pixel at every scale, with the falloff in logical units.
fn reflection(x: usize, y: usize, w: usize, h: usize, taper: usize, kind: Kind) -> f32 {
    let (top, side) = match kind {
        Kind::Dark => (36., 14.),
        Kind::Light => (25., 11.),
        Kind::Oled => (18., 0.),
    };
    let fade = |at: usize, len: usize| at.min(len - 1 - at).min(taper) as f32 / taper as f32;
    if y == 0 {
        fade(x, w) * top * (1. - 0.45 * x as f32 / w as f32)
    } else if y + 1 == h {
        -4. * fade(x, w)
    } else if x == 0 || x + 1 == w {
        let strength = if x == 0 { side } else { side * 0.65 };
        fade(y, h) * strength * (1. - y as f32 / h as f32)
    } else {
        0.
    }
}

/// This finish is baked once when taking the glass, never on a keystroke.
fn finish(paper: &mut Dib, kind: Kind, taper: usize) {
    let (w, h) = (paper.size.0 as usize, paper.size.1 as usize);
    let grain = match kind {
        Kind::Dark => 2.6,
        Kind::Light => 1.8,
        Kind::Oled => 0.,
    };
    for (y, row) in paper.pixels().chunks_exact_mut(w).enumerate() {
        for (x, pixel) in row.iter_mut().enumerate() {
            let noise = (crate::glass::grain((y * w + x) as u32) - 0.5) * grain;
            let add = noise + reflection(x, y, w, h, taper, kind);
            let part = |shift: u32| (((*pixel >> shift & 255) as f32 + add).round().clamp(0., 255.) as u32) << shift;
            *pixel = part(0) | part(8) | part(16);
        }
    }
}

/// Sample at pixel centres. Two overlapping GDI rounded rectangles have
/// different outlines on odd sizes and leave spikes around the handle.
fn thumb_pixel(x: f32, y: f32, radius: f32, stroke: f32, edge: u32) -> u32 {
    let distance = (x * x + y * y).sqrt();
    let outer = (radius + 0.5 - distance).clamp(0., 1.);
    let inner = (radius - stroke + 0.5 - distance).clamp(0., 1.);
    let component = |shift: u32| ((edge >> shift & 255) as f32 * (outer - inner) + 255. * inner).round() as u32;
    ((outer * 255.).round() as u32) << 24 | component(24) << 16 | component(16) << 8 | component(8)
}

pub(crate) fn thumb(dc: HDC, x: i32, y: i32, radius: i32, stroke: i32, edge: u32) {
    let d = radius * 2;
    let Some(mut layer) = Dib::new(d, d) else {
        return;
    };
    let pixels = layer.pixels();
    let r = radius as f32;
    for j in 0..d {
        for i in 0..d {
            pixels[(j * d + i) as usize] = thumb_pixel(i as f32 + 0.5 - r, j as f32 + 0.5 - r, r, stroke as f32, edge);
        }
    }
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    unsafe {
        let _ = GdiAlphaBlend(dc, x - radius, y - radius, d, d, layer.dc, 0, 0, d, d, blend);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reflection_tapers_into_the_native_corners_at_every_scale() {
        for taper in [8, 12, 16] {
            for kind in [Kind::Light, Kind::Dark, Kind::Oled] {
                let light = |x, y| reflection(x, y, 320, 240, taper, kind);
                for (x, y) in [(0, 0), (319, 0), (0, 239), (319, 239), (48, 1), (1, 64)] {
                    assert_eq!(light(x, y), 0.);
                }
                assert!(light(8, 0) > light(1, 0));
                assert!(light(32, 0) > light(280, 0));
                assert!(light(32, 239) < 0.);
            }
        }
    }

    #[test]
    fn slider_handle_is_round_at_fractional_scales() {
        for r in [7, 9, 11, 12, 14, 21] {
            let pixel = |x, y| thumb_pixel(x, y, r as f32, 1., 0x8a93a0ff);
            assert_eq!(pixel(0.5, 0.5), 0xffffffff);
            assert_eq!(pixel(r as f32 - 0.5, r as f32 - 0.5), 0);
            for x in 0..r {
                let d = x as f32 + 0.5;
                let mut prev = 255;
                for y in 0..r {
                    let h = y as f32 + 0.5;
                    let p = pixel(d, h);
                    assert_eq!(p, pixel(-h, d));
                    assert!(p >> 24 <= prev);
                    prev = p >> 24;
                }
            }
        }
    }
}
