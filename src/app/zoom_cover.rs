//! A clean window's zoom, shown the way Skyshot shows a pinned picture's: what the window showed
//! when the zoom began, stretched to each new size in a layered window laid over it. Windows
//! moves, sizes and fills a layered window in one step (`UpdateLayeredWindow`), so the screen
//! never shows a window grown but not yet drawn (grey bands, a blank frame). The real window is
//! sized under the cover, and the cover goes once it has been drawn at its final size.

use std::time::{Duration, Instant};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BitBlt, CAPTUREBLT, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SW_SHOWNOACTIVATE, ShowWindow, ULW_OPAQUE,
    UpdateLayeredWindow, WINDOW_EX_STYLE, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

use super::paper_window::{client_rect, height, width};

unsafe extern "system" fn cover_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// The zoom counts as at rest this long after its last step.
const REST: Duration = Duration::from_millis(120);
/// Once the window has its final size, frames are drawn this long before the cover goes.
const DRAWN: Duration = Duration::from_millis(50);
/// The cover goes after this long whatever happens.
const MOST: Duration = Duration::from_millis(1500);

/// A 32-bit top-down bitmap Windows can draw with, and its pixels.
struct Dib {
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u32,
    size: (i32, i32),
}

impl Dib {
    fn new(w: i32, h: i32) -> Option<Self> {
        unsafe {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            if bits.is_null() {
                let _ = DeleteObject(bitmap.into());
                return None;
            }
            let dc = CreateCompatibleDC(None);
            SelectObject(dc, bitmap.into());
            Some(Self { dc, bitmap, bits: bits.cast(), size: (w, h) })
        }
    }

    fn pixels(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.size.0 * self.size.1) as usize) }
    }
}

impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}

/// Stretches `src` (sw x sh) into `dst` (dw x dh), bilinear, on all the processor's cores: a
/// few milliseconds for a screenful, where GDI's HALFTONE took twenty on the window's thread.
fn stretch(src: &[u32], (sw, sh): (i32, i32), dst: &mut [u32], (dw, dh): (i32, i32)) {
    // (for each column: the two source columns and the weight of the second, of 256)
    let axis = |from: i32, to: i32| -> Vec<(u32, u32, u32)> {
        let k = from as f32 / to as f32;
        (0..to)
            .map(|i| {
                let s = ((i as f32 + 0.5) * k - 0.5).clamp(0.0, (from - 1) as f32);
                let a = s.floor() as u32;
                let b = (a + 1).min(from as u32 - 1);
                (a, b, ((s - a as f32) * 256.0) as u32)
            })
            .collect()
    };
    let (cols, rows) = (axis(sw, dw), axis(sh, dh));
    let lerp = |a: u32, b: u32, f: u32| -> u32 {
        // red and blue, then green (and the unused top byte), two channels at a time
        let rb = (((a & 0xff00ff) * (256 - f) + (b & 0xff00ff) * f) >> 8) & 0xff00ff;
        let g = ((((a >> 8) & 0xff00ff) * (256 - f) + ((b >> 8) & 0xff00ff) * f) >> 8) & 0xff00ff;
        rb | (g << 8)
    };
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16);
    let band = (dh as usize).div_ceil(threads).max(1);
    std::thread::scope(|s| {
        for (n, chunk) in dst.chunks_mut(band * dw as usize).enumerate() {
            let (cols, rows) = (&cols, &rows);
            s.spawn(move || {
                for (r, line) in chunk.chunks_mut(dw as usize).enumerate() {
                    let (y0, y1, fy) = rows[n * band + r];
                    let (top, bottom) = (&src[(y0 * sw as u32) as usize..], &src[(y1 * sw as u32) as usize..]);
                    for (px, &(x0, x1, fx)) in line.iter_mut().zip(cols) {
                        let t = lerp(top[x0 as usize], top[x1 as usize], fx);
                        let b = lerp(bottom[x0 as usize], bottom[x1 as usize], fx);
                        *px = lerp(t, b, fy);
                    }
                }
            });
        }
    });
}

pub(in crate::app) struct ZoomCover {
    cover: HWND,
    /// What the window showed when the zoom began.
    snap: Vec<u32>,
    snap_size: (i32, i32),
    /// Where the window is going, and when it was last told to.
    pub(super) target: RECT,
    last: Instant,
    /// When the window was first seen at `target`.
    there: Option<Instant>,
}

impl ZoomCover {
    /// Takes what the window's client area `client` shows now. None if Windows will not.
    pub(super) fn start(owner: HWND, client: RECT) -> Option<Self> {
        let (w, h) = (width(client), height(client));
        if w <= 0 || h <= 0 {
            return None;
        }
        let mut shot = Dib::new(w, h)?;
        unsafe {
            let screen = GetDC(None);
            // (CAPTUREBLT: the window itself is layered while it is pinned)
            let took = BitBlt(shot.dc, 0, 0, w, h, Some(screen), client.left, client.top, SRCCOPY | CAPTUREBLT).is_ok();
            ReleaseDC(None, screen);
            if !took {
                return None;
            }
            let class = w!("SkyleafZoomCover");
            let instance = GetModuleHandleW(None).ok()?;
            let wc = WNDCLASSW { lpfnWndProc: Some(cover_proc), hInstance: instance.into(), lpszClassName: class, ..Default::default() };
            // (already there from an earlier zoom: fine)
            RegisterClassW(&wc);
            let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
            let cover = CreateWindowExW(
                WINDOW_EX_STYLE(style.0),
                class,
                w!(""),
                WS_POPUP,
                client.left,
                client.top,
                w,
                h,
                Some(owner),
                None,
                Some(instance.into()),
                None,
            )
            .ok()?;
            let snap = shot.pixels().to_vec();
            Some(Self { cover, snap, snap_size: (w, h), target: client, last: Instant::now(), there: None })
        }
    }

    /// Shows the picture stretched to `to` (screen pixels), at once. Call before the window is
    /// told to go there.
    pub(super) fn show(&mut self, to: RECT) {
        let (w, h) = (width(to), height(to));
        let began = Instant::now();
        let Some(mut frame) = (w > 0 && h > 0).then(|| Dib::new(w, h)).flatten() else { return };
        stretch(&self.snap, self.snap_size, frame.pixels(), (w, h));
        unsafe {
            let screen = GetDC(None);
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 0 };
            let _ = UpdateLayeredWindow(
                self.cover,
                Some(screen),
                Some(&POINT { x: to.left, y: to.top }),
                Some(&SIZE { cx: w, cy: h }),
                Some(frame.dc),
                Some(&POINT { x: 0, y: 0 }),
                COLORREF(0),
                Some(&blend),
                ULW_OPAQUE,
            );
            let _ = ShowWindow(self.cover, SW_SHOWNOACTIVATE);
            ReleaseDC(None, screen);
        }
        crate::trace::zoom(|| format!("cover {w}x{h} in {:.2} ms", began.elapsed().as_secs_f64() * 1000.0));
        self.target = to;
        self.last = Instant::now();
        self.there = None;
    }

    /// Whether the cover can go now: the zoom has rested, and the window has been at its final
    /// size long enough to have been drawn there.
    pub(super) fn done(&mut self, owner: HWND) -> bool {
        let now = Instant::now();
        if now - self.last > MOST {
            return true;
        }
        if now - self.last < REST {
            return false;
        }
        if client_rect(owner) != Some(self.target) {
            self.there = None;
            return false;
        }
        let there = *self.there.get_or_insert(now);
        if now - there < DRAWN {
            return false;
        }
        // (the window's last frame on the screen before the cover goes)
        let _ = unsafe { DwmFlush() };
        true
    }
}

impl Drop for ZoomCover {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.cover) };
    }
}

#[cfg(test)]
mod tests {
    use super::stretch;

    #[test]
    fn stretch_keeps_flat_colour_and_corners() {
        let src = vec![0x00336699u32; 4 * 3];
        let mut dst = vec![0u32; 9 * 7];
        stretch(&src, (4, 3), &mut dst, (9, 7));
        assert!(dst.iter().all(|&p| p == 0x00336699));
        // a two-pixel gradient: ends stay, the middle lies between
        let src = [0x00000000u32, 0x00fefefe];
        let mut dst = vec![0u32; 5];
        stretch(&src, (2, 1), &mut dst, (5, 1));
        assert_eq!(dst[0], 0);
        assert_eq!(dst[4], 0x00fefefe);
        assert!(dst[2] > 0x00505050 && dst[2] < 0x00b0b0b0);
    }
}
