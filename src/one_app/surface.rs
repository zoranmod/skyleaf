//! Draw once into Notes' existing two mattes. GPUI needs straight BGRA, so
//! recover coverage on two small temporary mattes only when the signs change.
use super::*;
use gpui::RenderImage;
use std::sync::Arc;

impl Rails {
    pub fn note_alpha(&self) -> (u32, bool) {
        (self.0.opacity.get().into(), self.0.footer.get())
    }

    /// The caret blinks directly on the window, after the two text mattes
    /// have been composited. It goes with the text in the rows of commands
    /// and is back immediately on typing.
    pub fn covers_caret(&self, caret: RECT) -> bool {
        let Some((rows, _, _)) = self.visible() else { return false };
        caret.top < rows[0].bottom || (self.0.footer.get() && caret.bottom > rows[1].top)
    }

    pub fn draw_note(&self, dc: HDC, area: RECT, now: Instant) {
        let s = &self.0;
        if s.opacity.get() == 0 {
            return;
        }
        let Some(rows) = s.layout() else {
            return;
        };
        for (i, r) in rows.into_iter().enumerate() {
            if (i == 1 && !s.footer.get()) || area.top >= r.bottom || area.bottom <= r.top {
                continue;
            }
            unsafe {
                let saved = SaveDC(dc);
                if saved == 0 {
                    continue;
                }
                IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
                let _ = SetViewportOrgEx(dc, r.left, r.top, None);
                s.draw(i == 0, dc, r.right - r.left, r.bottom - r.top, now);
                let _ = RestoreDC(dc, saved);
            }
        }
    }

    pub fn visible(&self) -> Option<([RECT; 2], u64, f32)> {
        let s = &self.0;
        let opacity = s.opacity.get();
        if opacity == 0 {
            return None;
        }
        Some((s.layout()?, s.revision.get(), opacity as f32 / 255.))
    }

    /// The moving underline, hover, keyboard focus and opacity affect the
    /// signs only. Keep the sampled glass on the GPU until its geometry changes.
    pub fn plate_key(&self, rows: [RECT; 2]) -> u64 {
        use std::hash::{Hash, Hasher};
        let s = &self.0;
        let mut key = std::collections::hash_map::DefaultHasher::new();
        (s.dpi(), s.kind.get() == Kind::Oled).hash(&mut key);
        for (i, r) in rows.into_iter().enumerate() {
            if i == 1 && !s.footer.get() {
                break;
            }
            (r.left, r.top, r.right, r.bottom).hash(&mut key);
            let h = r.bottom - r.top;
            let items = s.targets(i == 0, r.right - r.left, h);
            for plate in paint::plates(&items, h) {
                plate.map(|p| (p.left, p.right)).hash(&mut key);
            }
        }
        key.finish()
    }

    /// Takes what lies under each group of signs. `under` answers with the colour
    /// (0xRRGGBB) of the content at a client pixel. The result changes only when
    /// a plate would look different, so a page can scroll under even paper for free.
    pub fn sample(&self, rows: [RECT; 2], ground: u32, under: &dyn Fn(i32, i32) -> u32) -> [(u64, u64); 2] {
        let s = &self.0;
        let step = s.px(6);
        let mut marks = [(0, 0); 2];
        for (n, r) in rows.into_iter().enumerate() {
            let head = n == 0;
            let mut mark = std::collections::hash_map::DefaultHasher::new();
            let mut inks = std::collections::hash_map::DefaultHasher::new();
            if !head && !s.footer.get() {
                s.backs[n].borrow_mut().clear();
                continue;
            }
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let items = s.targets(head, w, h);
            let backs = paint::plates(&items, h).map(|plate| {
                let back = frost::Back::take(plate?, (r.left, r.top), step, ground, under);
                back.mark(&mut mark);
                back.inks(&mut inks);
                Some(back)
            });
            s.backs[n].replace(backs.into());
            marks[n] = (std::hash::Hasher::finish(&mark), std::hash::Hasher::finish(&inks));
        }
        marks
    }

    /// The plates of a row as sampled last, under the signs of `image`.
    pub fn plates(&self, head: bool, r: RECT) -> Option<Arc<RenderImage>> {
        let s = &self.0;
        let backs = s.backs[usize::from(!head)].borrow();
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w <= 0 || h <= 0 || backs.iter().all(Option::is_none) {
            return None;
        }
        let mut pixels = vec![0u8; (w * h) as usize * 4];
        let oled = s.kind.get() == Kind::Oled;
        let corner = s.px(8).min(h / 2);
        for back in backs.iter().flatten() {
            back.write(&mut pixels, w, corner, frost::ink(back.dark, oled).text, if back.dark { 0.16 } else { 0.1 });
        }
        let rgba = image::RgbaImage::from_raw(w as u32, h as u32, pixels)?;
        Some(Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(rgba)])))
    }

    pub fn image(&self, head: bool, r: RECT) -> Option<Arc<RenderImage>> {
        if !head && !self.0.footer.get() {
            return None;
        }
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let now = Instant::now();
        let mut black = Dib::new(w, h)?;
        let mut white = Dib::new(w, h)?;
        black.pixels().fill(0);
        white.pixels().fill(0xffffff);
        for dc in [black.dc, white.dc] {
            self.0.draw(head, dc, w, h, now);
        }
        if !unsafe { GdiFlush() }.as_bool() {
            return None;
        }
        let mut pixels = Vec::with_capacity(black.view().len() * 4);
        for (&b, &a) in black.view().iter().zip(white.view()) {
            pixels.extend_from_slice(straight(b, a).as_slice());
        }
        let rgba = image::RgbaImage::from_raw(w as u32, h as u32, pixels)?;
        Some(Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(rgba)])))
    }
}

fn straight(black: u32, white: u32) -> [u8; 4] {
    let b = black.to_le_bytes();
    let w = white.to_le_bytes();
    let a = 255 - (0..3).map(|i| w[i].saturating_sub(b[i]) as u32).sum::<u32>() / 3;
    if a == 0 {
        return [0; 4];
    }
    let channel = |i: usize| ((b[i] as u32 * 255 + a / 2) / a).min(255) as u8;
    [channel(0), channel(1), channel(2), a as u8]
}

#[cfg(test)]
mod tests {
    #[test]
    fn matte_removes_the_background_without_dimming_the_ink() {
        assert_eq!(super::straight(0, 0xffffff), [0; 4]);
        assert_eq!(super::straight(0x2466c9, 0x2466c9), [201, 102, 36, 255]);
        assert_eq!(super::straight(0x800000, 0xff7f7f), [0, 0, 255, 128]);
    }
}
