//! The faces Skyleaf is written in. Inter travels inside the exe and is only lent to this process:
//! nothing is installed in Windows. Cascadia Mono, for numbers, comes with Windows 11.
use std::sync::Once;
use windows::Win32::Graphics::Gdi::AddFontMemResourceEx;

pub const TEXT: &str = "Inter";
/// GDI knows a family by four styles at most, so the semibold has a name of its own there.
pub const TEXT_SEMIBOLD: &str = "Inter SemiBold";

static REGULAR: &[u8] = include_bytes!("../resources/fonts/Inter-Regular.ttf");
static SEMIBOLD: &[u8] = include_bytes!("../resources/fonts/Inter-SemiBold.ttf");

/// For GPUI, which draws with DirectWrite.
pub fn files() -> Vec<std::borrow::Cow<'static, [u8]>> {
    vec![REGULAR.into(), SEMIBOLD.into()]
}

/// For GDI: the notes, and the text added to a PDF. Once in a process is enough.
pub fn lend_to_gdi() {
    static DONE: Once = Once::new();
    DONE.call_once(|| {
        for file in [REGULAR, SEMIBOLD] {
            let count = 0;
            unsafe { AddFontMemResourceEx(file.as_ptr().cast(), file.len() as u32, None, &count) };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Gdi::*;
    use windows::core::HSTRING;

    /// Windows quietly takes another face when it doesn't know a name.
    #[test]
    fn gdi_finds_both_faces_by_name() {
        lend_to_gdi();
        for name in [TEXT, TEXT_SEMIBOLD] {
            unsafe {
                let dc = CreateCompatibleDC(None);
                let font = CreateFontW(-16, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, 0, &HSTRING::from(name));
                SelectObject(dc, font.into());
                let mut face = [0u16; 64];
                let len = GetTextFaceW(dc, Some(&mut face)) as usize;
                assert_eq!(String::from_utf16_lossy(&face[..len]).trim_end_matches('\0'), name);
                let _ = DeleteDC(dc);
                let _ = DeleteObject(font.into());
            }
        }
    }
}
