//! A note uses the reader's blurred glass. The native text control paints its
//! glyphs over a stationary surface. Re-sample only after a move or resize.
use super::*;
use crate::dib::Dib;

impl Note {
    pub(super) fn refresh_paper(&self) {
        if !self.appearance.get().glass {
            return;
        }
        let r = self.bounds();
        let scale = unsafe { GetDpiForWindow(self.hwnd) } as f32 / 96.;
        let paper = if !self.clean.get()
            || scale <= 0.
            || r.right < 4
            || r.bottom < 4
            || i64::from(r.right) * i64::from(r.bottom) > 4_194_304
        {
            None
        } else {
            let b = if unsafe { IsWindowVisible(self.hwnd) }.as_bool() {
                crate::glass::take_behind(self.hwnd, scale, self.appearance.get().kind)
            } else {
                crate::glass::take(
                    self.hwnd,
                    (0., 0., r.right as f32 / scale, r.bottom as f32 / scale),
                    scale,
                    self.appearance.get().kind,
                )
            };
            b.and_then(|b| materialize(&b, r.right, r.bottom))
        };
        self.paper.replace(paper);
        self.redraw_all();
    }

    pub(super) fn paper_background(&self, dc: HDC, r: RECT) {
        if let Some(paper) = self.paper.borrow().as_ref() {
            let (w, h) = paper.size;
            let result = unsafe {
                if (w, h) == (r.right, r.bottom) {
                    BitBlt(dc, 0, 0, w, h, Some(paper.dc), 0, 0, SRCCOPY)
                } else {
                    StretchBlt(dc, 0, 0, r.right, r.bottom, Some(paper.dc), 0, 0, w, h, SRCCOPY).ok()
                }
            };
            if result.is_ok() {
                return;
            }
        }
        chrome::fill(dc, r, self.palette().surface);
    }
}

pub(super) fn materialize(b: &crate::glass::Backdrop, w: i32, h: i32) -> Option<Dib> {
    let data = b.image.as_bytes(0)?;
    let size = b.image.size(0);
    let (bw, bh) = (size.width.0, size.height.0);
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
        if StretchDIBits(
            surface.dc,
            0,
            0,
            w,
            h,
            0,
            0,
            bw,
            bh,
            Some(data.as_ptr().cast()),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        ) <= 0
        {
            return None;
        }
    }
    Some(surface)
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

pub(super) fn thumb(dc: HDC, x: i32, y: i32, radius: i32, stroke: i32, edge: u32) {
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
