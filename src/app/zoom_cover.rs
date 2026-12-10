//! A clean window's zoom, shown the way Skyshot shows a pinned picture's: what the window showed
//! when the zoom began, stretched to each new size in a layered window laid over it. Windows
//! moves, sizes and fills a layered window in one step (`UpdateLayeredWindow`), so the screen
//! never shows a window grown but not yet drawn (grey bands, a blank frame). The real window is
//! sized under the cover, and the cover goes once it has been drawn at its final size.

use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_OVER, BLENDFUNCTION, BitBlt, CAPTUREBLT, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
    GetDC, HALFTONE, HBITMAP, HDC, HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject, SetBrushOrgEx, SetStretchBltMode,
    StretchBlt,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SW_SHOWNOACTIVATE, ShowWindow, ULW_OPAQUE,
    UpdateLayeredWindow, WINDOW_EX_STYLE, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

use super::paper_window::{client_rect, height, width};

unsafe extern "system" fn cover_proc(hwnd: HWND, msg: u32, w: windows::Win32::Foundation::WPARAM, l: windows::Win32::Foundation::LPARAM) -> windows::Win32::Foundation::LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// The zoom counts as at rest this long after its last step.
const REST: Duration = Duration::from_millis(120);
/// Once the window has its final size, frames are drawn this long before the cover goes.
const DRAWN: Duration = Duration::from_millis(50);
/// The cover goes after this long whatever happens.
const MOST: Duration = Duration::from_millis(1500);

pub(in crate::app) struct ZoomCover {
    cover: HWND,
    /// What the window showed when the zoom began.
    snap: HDC,
    snap_bitmap: HBITMAP,
    snap_was: HGDIOBJ,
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
        unsafe {
            let screen = GetDC(None);
            let snap = CreateCompatibleDC(Some(screen));
            let snap_bitmap = CreateCompatibleBitmap(screen, w, h);
            let snap_was = SelectObject(snap, snap_bitmap.into());
            // (CAPTUREBLT: the window itself is layered while it is pinned)
            let took = BitBlt(snap, 0, 0, w, h, Some(screen), client.left, client.top, SRCCOPY | CAPTUREBLT).is_ok();
            ReleaseDC(None, screen);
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
            );
            let cover = match cover {
                Ok(c) if took => c,
                Ok(c) => {
                    let _ = DestroyWindow(c);
                    SelectObject(snap, snap_was);
                    let _ = DeleteObject(snap_bitmap.into());
                    let _ = DeleteDC(snap);
                    return None;
                }
                Err(_) => {
                    SelectObject(snap, snap_was);
                    let _ = DeleteObject(snap_bitmap.into());
                    let _ = DeleteDC(snap);
                    return None;
                }
            };
            Some(Self { cover, snap, snap_bitmap, snap_was, snap_size: (w, h), target: client, last: Instant::now(), there: None })
        }
    }

    /// Shows the picture stretched to `to` (screen pixels), at once. Call before the window is
    /// told to go there.
    pub(super) fn show(&mut self, to: RECT) {
        let (w, h) = (width(to), height(to));
        if w <= 0 || h <= 0 {
            return;
        }
        unsafe {
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let bitmap = CreateCompatibleBitmap(screen, w, h);
            let was = SelectObject(dc, bitmap.into());
            SetStretchBltMode(dc, HALFTONE);
            let _ = SetBrushOrgEx(dc, 0, 0, None);
            let _ = StretchBlt(dc, 0, 0, w, h, Some(self.snap), 0, 0, self.snap_size.0, self.snap_size.1, SRCCOPY);
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 0 };
            let _ = UpdateLayeredWindow(
                self.cover,
                Some(screen),
                Some(&POINT { x: to.left, y: to.top }),
                Some(&SIZE { cx: w, cy: h }),
                Some(dc),
                Some(&POINT { x: 0, y: 0 }),
                windows::Win32::Foundation::COLORREF(0),
                Some(&blend),
                ULW_OPAQUE,
            );
            let _ = ShowWindow(self.cover, SW_SHOWNOACTIVATE);
            SelectObject(dc, was);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
            ReleaseDC(None, screen);
        }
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
        unsafe {
            let _ = DestroyWindow(self.cover);
            SelectObject(self.snap, self.snap_was);
            let _ = DeleteObject(self.snap_bitmap.into());
            let _ = DeleteDC(self.snap);
        }
    }
}
