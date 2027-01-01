//! Notes and the reader share the same small set of embedded vector paths.
//! Cache a bounded set of tinted bitmaps on the note UI thread, never the
//! background under a button. Native glyphs are a fallback for low resources.
use super::*;
use crate::dib::Dib;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    name: &'static str,
    side: i32,
    color: u32,
    dark: bool,
}

thread_local! {
    static GLYPHS: RefCell<Vec<(Key, Rc<Dib>)>> = const { RefCell::new(Vec::new()) };
}

fn name(id: usize, pinned: bool) -> Option<&'static str> {
    Some(match id {
        NEW | BIGGER => "plus",
        SMALLER => "minus",
        OPEN => "open",
        DRAFTS => "history",
        RESTORE_NOTES | tray::FIRST_NOTE.. => "document",
        SAVE => "save",
        FIND => "search",
        MINIMIZE => "minimize",
        CLEAN => "clean",
        CLOSE | CLOSE_TAB | DISMISS => "close",
        THEME_FIRST..=THEME_LAST => theme::CHOICES[id - THEME_FIRST].glyph(),
        MORE => "more",
        VOICE | SPEAK => "mic",
        LANGUAGES => "gear",
        PIN if pinned => "unpin",
        PIN => "pin",
        OPACITY => "fade",
        NEXT => "down",
        PREV => "up",
        NEXT_TAB => "right",
        DETACH => "launch",
        REMINDER => "daily",
        TASK => "check",
        RESET => "actual",
        _ => return None,
    })
}

fn rasterize(key: Key) -> Option<Dib> {
    use resvg::{tiny_skia, usvg};
    if !(4..=128).contains(&key.side) {
        return None;
    }
    let side = key.side as u32;
    let svg = crate::icons::svg(key.name)?;
    let tree = usvg::Tree::from_data(svg.as_bytes(), &usvg::Options::default()).ok()?;
    let mut mask = tiny_skia::Pixmap::new(side, side)?;
    let scale = side as f32 / tree.size().width();
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut mask.as_mut());
    let mut layer = Dib::new(key.side, key.side)?;
    let data = mask.pixels();
    let stride = side as usize;
    // A glint follows the lower edge and a shadow follows the upper cut.
    // All channels are premultiplied for GdiAlphaBlend.
    for (i, pixel) in layer.pixels().iter_mut().enumerate() {
        let alpha = data[i].alpha() as u32;
        let upper = if i >= stride { data[i - stride].alpha() as u32 } else { 0 };
        let lower = data.get(i + stride).map_or(0, |p| p.alpha() as u32);
        let clear = 255 - alpha;
        let glint = upper * clear * (if key.dark { 22 } else { 80 }) / 65025;
        let shade = lower * clear * (if key.dark { 70 } else { 23 }) / 65025;
        let channel = |shift: u32| ((key.color >> shift & 255) * alpha + 127) / 255 + glint;
        *pixel = (alpha + shade + glint) << 24 | channel(24) << 16 | channel(16) << 8 | channel(8);
    }
    Some(layer)
}

fn cached(key: Key) -> Option<Rc<Dib>> {
    GLYPHS.with(|cache| {
        if let Some((_, dib)) = cache.borrow().iter().find(|(k, _)| *k == key) {
            return Some(dib.clone());
        }
        let bitmap = Rc::new(rasterize(key)?);
        let mut entries = cache.borrow_mut();
        if entries.len() >= 48 {
            entries.remove(0);
        }
        entries.push((key, bitmap.clone()));
        Some(bitmap)
    })
}

pub(super) fn draw(dc: HDC, rect: RECT, id: usize, color: u32, side: i32, dark: bool, pinned: bool) -> bool {
    let Some(name) = name(id, pinned) else { return false };
    let Some(bitmap) = cached(Key { name, side, color, dark }) else { return false };
    let x = (rect.left + rect.right - side) / 2;
    let y = (rect.top + rect.bottom - side) / 2;
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    unsafe { GdiAlphaBlend(dc, x, y, side, side, bitmap.dc, 0, 0, side, side, blend).as_bool() }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn controls_have_visible_masks_and_do_not_paint_a_frame() {
        for id in [NEW, OPEN, SAVE, VOICE, MORE, PIN, FIND, CLEAN, CLOSE, OPACITY, DETACH, DRAFTS, REMINDER] {
            for side in [18, 30] {
                let mut bitmap =
                    rasterize(Key { name: name(id, false).unwrap(), side, color: 0xffffffff, dark: true }).unwrap();
                let pixels = bitmap.pixels();
                assert!(pixels.iter().any(|&p| p >> 24 > 128));
                assert_eq!(pixels[0], 0);
                assert_eq!(pixels[pixels.len() - 1], 0);
            }
        }
    }
}
