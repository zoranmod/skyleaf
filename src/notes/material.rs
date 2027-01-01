//! A note uses the reader's blurred glass. The native text control paints its
//! glyphs over a stationary surface. Re-sample only after a move or resize.
use super::*;
use crate::dib::Dib;

impl Note {
    pub(super) fn refresh_paper(&self) {
        if !self.glass {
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
                crate::glass::take_behind(self.hwnd, scale, self.kind)
            } else {
                crate::glass::take(
                    self.hwnd,
                    (0., 0., r.right as f32 / scale, r.bottom as f32 / scale),
                    scale,
                    self.kind,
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
        chrome::fill(dc, r, self.palette.surface);
    }
}

fn materialize(b: &crate::glass::Backdrop, w: i32, h: i32) -> Option<Dib> {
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

/// Premultiplied overlay, so the light and the shadow follow the colours of
/// the material under the buttons. The highlight is one device pixel wide.
pub(super) fn plate(dc: HDC, rect: RECT, radius: i32, margin: i32, dark: bool) -> bool {
    let w = rect.right - rect.left + margin * 2;
    let h = rect.bottom - rect.top + margin * 2;
    let Some(mut layer) = Dib::new(w, h) else {
        return false;
    };
    let r = radius as f32;
    let small = margin == 0;
    let (hw, hh) = (w as f32 / 2., h as f32 / 2.);
    let pixels = layer.pixels();
    for y in 0..h {
        let v = (y as f32 + 0.5) / h as f32;
        let dy = ((y as f32 + 0.5 - hh).abs() - hh + margin as f32 + r).max(0.);
        for x in 0..w {
            let dx = ((x as f32 + 0.5 - hw).abs() - hw + margin as f32 + r).max(0.);
            let dist = (dx * dx + dy * dy).sqrt() - r;
            let inside = (0.5 - dist).clamp(0., 1.);
            let rim = (1.0 - (dist + 0.5).abs()).max(0.);
            let falloff = 1. - v;
            let strength = if small {
                0.08
            } else if dark {
                0.63
            } else {
                0.79
            };
            let edge = if dark { 0.14 + 0.32 * falloff } else { 0.18 };
            let sheen = if small { 0.035 } else { 0.09 * falloff * falloff };
            let highlight = (rim * edge + sheen) * inside;
            let tint = strength * inside * (1. - highlight);
            let shadow = if small {
                0.
            } else {
                (1. - inside) * (1. - dist.max(0.) / margin as f32).max(0.).powi(2) * (0.04 + v * 0.15)
            };
            let ink = if dark { [21., 25., 35.] } else { [246., 249., 255.] };
            let glint = if dark { [212., 229., 255.] } else { [100., 129., 163.] };
            let base = if small { glint } else { ink };
            let channel = |i: usize| (base[i] * tint + glint[i] * highlight + 0.5) as u32;
            let alpha = ((highlight + tint + shadow).min(1.) * 255. + 0.5) as u32;
            pixels[(y * w + x) as usize] = alpha << 24 | channel(0) << 16 | channel(1) << 8 | channel(2);
        }
    }
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    unsafe { GdiAlphaBlend(dc, rect.left - margin, rect.top - margin, w, h, layer.dc, 0, 0, w, h, blend).as_bool() }
}
