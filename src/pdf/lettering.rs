//! A FreeText appearance without an embedded font or a dependency on the PDF's resources.
//! GDI shapes the whole line in a private memory DC. Only numbers and path operators ever
//! go into the appearance stream. The actual Unicode text goes into /Contents.
use std::fmt::Write;
use windows::Win32::Foundation::{POINT, SIZE};
use windows::Win32::Graphics::Gdi::*;
use windows::core::{HSTRING, PCWSTR};

const EM: i32 = 1024;
const LINE: i32 = 1382;
const DRAW_ERROR: &str = "Windows couldn't draw this text. Try a different character.";
const MISSING: &str = "This font can't display one of these characters. Replace it and try again.";
const TOO_LONG: &str = "This text is too long. Split it into shorter notes.";

struct Surface(HDC, HFONT);

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            // Releasing the private DC deselects the font, including on every error path.
            let _ = DeleteDC(self.0);
            let _ = DeleteObject(self.1.into());
        }
    }
}

pub(super) struct Outline {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub path: String,
}

/// In Inter, as on screen; a text with a letter it doesn't have (Arabic, Hebrew) in Segoe UI.
pub(super) fn outline(text: &str, size: u8) -> Result<Outline, &'static str> {
    crate::typeface::lend_to_gdi();
    match outline_in(crate::typeface::TEXT, text, size) {
        Err(MISSING) => outline_in("Segoe UI", text, size),
        done => done,
    }
}

fn outline_in(face: &str, text: &str, size: u8) -> Result<Outline, &'static str> {
    let family = HSTRING::from(face);
    let surface = unsafe {
        Surface(CreateCompatibleDC(None), CreateFontW(
            -EM, 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_TT_ONLY_PRECIS,
            CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, &family,
        ))
    };
    let dc = surface.0;
    let mut width = 0;
    let mut height = 0;
    let mut metrics = TEXTMETRICW::default();
    let (mut points, mut kinds);
    unsafe {
        if dc.is_invalid() || surface.1.is_invalid() || SelectObject(dc, surface.1.into()).is_invalid()
            || SetBkMode(dc, TRANSPARENT) == 0 || !GetTextMetricsW(dc, &mut metrics).as_bool() || !BeginPath(dc).as_bool() {
            return Err(DRAW_ERROR);
        }
        // (in the middle of its line, as the field on the page draws it)
        let lead = (LINE - metrics.tmHeight) / 2;
        for line in text.split('\n') {
            let units: Vec<_> = line.encode_utf16().collect();
            if !units.is_empty() {
                let mut glyphs = vec![0u16; units.len()];
                let count = GetGlyphIndicesW(dc, PCWSTR(units.as_ptr()), units.len() as i32, glyphs.as_mut_ptr(), GGI_MARK_NONEXISTING_GLYPHS);
                if count != units.len() as u32 || glyphs.contains(&0xffff) {
                    return Err(MISSING);
                }
                let mut extent = SIZE::default();
                if !GetTextExtentPoint32W(dc, &units, &mut extent).as_bool()
                    || !TextOutW(dc, 0, height + lead, &units).as_bool() {
                    return Err(DRAW_ERROR);
                }
                width = width.max(extent.cx);
            }
            height += LINE;
        }
        if !EndPath(dc).as_bool() { return Err(DRAW_ERROR); }
        let n = GetPath(dc, None, None, 0);
        if n <= 0 { return Err(DRAW_ERROR); }
        if n > 100_000 { return Err(TOO_LONG); }
        points = vec![POINT::default(); n as usize];
        kinds = vec![0u8; n as usize];
        if GetPath(dc, Some(points.as_mut_ptr()), Some(kinds.as_mut_ptr()), n) != n {
            return Err(DRAW_ERROR);
        }
    }
    // Keep accents and overhanging glyphs inside the appearance's clipping rectangle.
    let (mut left, mut top) = (0, 0);
    for pt in &points {
        left = left.min(pt.x);
        top = top.min(pt.y);
        width = width.max(pt.x);
        height = height.max(pt.y);
    }
    let mut path = String::new();
    let mut i = 0;
    while i < points.len() {
        let (op, n) = match kinds[i] as u32 & !PT_CLOSEFIGURE {
            PT_MOVETO => ('m', 1),
            PT_LINETO => ('l', 1),
            PT_BEZIERTO if i + 3 <= points.len() => ('c', 3),
            _ => return Err(DRAW_ERROR),
        };
        for p in &points[i..i + n] {
            let _ = write!(path, "{} {} ", p.x - left, p.y - top);
        }
        i += n;
        path.push(op);
        if kinds[i - 1] as u32 & PT_CLOSEFIGURE != 0 { path.push_str(" h"); }
        path.push('\n');
    }
    let scale = size as f32 / EM as f32;
    Ok(Outline { width: (width - left) as f32 * scale, height: (height - top) as f32 * scale, scale, path })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_inter_lacks_are_drawn_in_segoe() {
        assert!(matches!(outline_in(crate::typeface::TEXT, "שלום", 14), Err(MISSING)));
        assert!(outline("שלום", 14).is_ok());
        assert!(outline_in(crate::typeface::TEXT, "Čaj, žuto, đak, Чај 2 × 3 – “da”…", 14).is_ok());
    }
}
