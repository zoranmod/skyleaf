//! A clean window's zoom, shown the way Skyshot shows a pinned picture's: what the window showed
//! when the zoom began, stretched to each new size in a layered window laid over it. Windows
//! moves, sizes and fills a layered window in one step (`UpdateLayeredWindow`), so the screen
//! never shows a window grown but not yet drawn (grey bands, a blank frame). The real window is
//! sized under the cover, and the cover goes once it has been drawn at its final size.

use std::time::{Duration, Instant};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{AC_SRC_OVER, BLENDFUNCTION, GdiFlush};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PW_CLIENTONLY, PrintWindow};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GW_OWNER, GetWindow, PW_RENDERFULLCONTENT,
    RegisterClassW, SW_SHOWNOACTIVATE, ShowWindow, ULW_OPAQUE,
    UpdateLayeredWindow, WINDOW_EX_STYLE, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

use super::paper_window::{client_rect, height, width};
use crate::dib::Dib;

unsafe extern "system" fn cover_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// The zoom counts as at rest this long after its last step.
const REST: Duration = Duration::from_millis(120);
/// Once the window has its final size, frames are drawn this long before the cover goes.
const DRAWN: Duration = Duration::from_millis(50);
/// The cover goes after this long whatever happens.
const MOST: Duration = Duration::from_millis(1500);

/// Stretches `src` (sw x sh) into `dst` (dw x dh), bilinear, on all the processor's cores: a
/// few milliseconds for a screenful, where GDI's HALFTONE took twenty on the window's thread.
fn stretch(pool: Option<&gpui::BackgroundExecutor>, src: &[u32], (sw, sh): (i32, i32), dst: &mut [u32], (dw, dh): (i32, i32)) {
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
    let paint = |first: usize, chunk: &mut [u32]| {
        for (r, line) in chunk.chunks_exact_mut(dw as usize).enumerate() {
            let (y0, y1, fy) = rows[first + r];
            let (top, bottom) = (&src[y0 as usize * sw as usize..], &src[y1 as usize * sw as usize..]);
            for (px, &(x0, x1, fx)) in line.iter_mut().zip(&cols) {
                let t = lerp(top[x0 as usize], top[x1 as usize], fx);
                let b = lerp(bottom[x0 as usize], bottom[x1 as usize], fx);
                *px = lerp(t, b, fy);
            }
        }
    };
    // GPUI already owns a Windows worker pool. Avoid creating and joining
    // up to 16 OS threads on every wheel notch, especially for small photos.
    let workers = pool.map_or(1, |p| p.num_cpus().clamp(1, 16)).min(dst.len().div_ceil(128 * 1024));
    if let Some(pool) = pool.filter(|_| workers > 1) {
        let band = (dh as usize).div_ceil(workers);
        pool.block(pool.scoped(|scope| {
            for (n, chunk) in dst.chunks_mut(band * dw as usize).enumerate() {
                scope.spawn(async move { paint(n * band, chunk) });
            }
        }));
    } else {
        paint(0, dst);
    }
}

pub(in crate::app) struct ZoomCover {
    cover: HWND,
    owner: HWND,
    document: u64,
    rotation: u8,
    /// What the window showed when the zoom began.
    snap: Dib,
    /// Where the window is going, and when it was last told to.
    pub(super) target: RECT,
    last: Instant,
    /// When the window was first seen at `target`.
    there: Option<Instant>,
}

impl ZoomCover {
    /// Takes what the window's client area `client` shows now. None if Windows will not.
    pub(super) fn start(owner: HWND, client: RECT, document: u64, rotation: u8) -> Option<Self> {
        let (w, h) = (width(client), height(client));
        if w <= 0 || h <= 0 {
            return None;
        }
        let shot = Dib::new(w, h)?;
        unsafe {
            // Only the reader's client. A desktop BitBlt also copies windows
            // that happen to overlap the document, including other programs.
            let flags = PRINT_WINDOW_FLAGS(PW_CLIENTONLY.0 | PW_RENDERFULLCONTENT);
            if !PrintWindow(owner, shot.dc, flags).as_bool() || !GdiFlush().as_bool() {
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
            Some(Self { cover, owner, document, rotation, snap: shot, target: client, last: Instant::now(), there: None })
        }
    }

    /// Shows the picture stretched to `to` (screen pixels), at once. Call before the window is
    /// told to go there.
    pub(super) fn show(&mut self, to: RECT, pool: &gpui::BackgroundExecutor) -> bool {
        let (w, h) = (width(to), height(to));
        let began = Instant::now();
        let Some(mut frame) = Dib::new(w, h) else { return false };
        let source_size = self.snap.size;
        stretch(Some(pool), self.snap.pixels(), source_size, frame.pixels(), (w, h));
        unsafe {
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 0 };
            if UpdateLayeredWindow(
                self.cover,
                None,
                Some(&POINT { x: to.left, y: to.top }),
                Some(&SIZE { cx: w, cy: h }),
                Some(frame.dc),
                Some(&POINT { x: 0, y: 0 }),
                COLORREF(0),
                Some(&blend),
                ULW_OPAQUE,
            ).is_err() {
                return false;
            }
            let _ = ShowWindow(self.cover, SW_SHOWNOACTIVATE);
        }
        crate::trace::zoom(|| format!("cover {w}x{h} in {:.2} ms", began.elapsed().as_secs_f64() * 1000.0));
        self.target = to;
        self.last = Instant::now();
        self.there = None;
        true
    }

    /// Whether the cover can go now: the zoom has rested, and the window has been at its final
    /// size long enough to have been drawn there.
    pub(super) fn done(&mut self, document: u64, rotation: u8) -> bool {
        // A quick Right Arrow or Rotate must not keep the previous frame
        // on top while waiting for a size that no longer applies.
        if self.document != document || self.rotation != rotation {
            return true;
        }
        let now = Instant::now();
        if now - self.last > MOST {
            return true;
        }
        if now - self.last < REST {
            return false;
        }
        if client_rect(self.owner) != Some(self.target) {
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
        // Owner teardown also destroys owned windows. The HWND can be
        // invalid or reused before GPUI finally drops the view.
        unsafe {
            if GetWindow(self.cover, GW_OWNER).ok() == Some(self.owner) {
                let _ = DestroyWindow(self.cover);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::stretch;

    #[test]
    fn stretch_keeps_flat_colour_and_corners() {
        let src = vec![0x00336699u32; 4 * 3];
        let mut dst = vec![0u32; 9 * 7];
        stretch(None, &src, (4, 3), &mut dst, (9, 7));
        assert!(dst.iter().all(|&p| p == 0x00336699));
        // a two-pixel gradient: ends stay, the middle lies between
        let src = [0x00000000u32, 0x00fefefe];
        let mut dst = vec![0u32; 5];
        stretch(None, &src, (2, 1), &mut dst, (5, 1));
        assert_eq!(dst[0], 0);
        assert_eq!(dst[4], 0x00fefefe);
        assert!(dst[2] > 0x00505050 && dst[2] < 0x00b0b0b0);
    }
}
