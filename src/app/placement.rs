//! The last deliberate move is shared by all windows, also of other processes. Never
//! learn a position from document fitting, zoom animations or a closing window.
use super::clean::paper_window::{arranged, client_rect};
use std::cell::RefCell;
use std::collections::HashMap;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO, MonitorFromPoint, MONITOR_DEFAULTTONULL};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{IsIconic, IsZoomed, WM_EXITSIZEMOVE, WM_NCDESTROY};

type Origin = (i32, i32);

// Each window keeps its own corner: moving one can update the shared file without
// affecting another while it browses its folder.
thread_local! {
    static ORIGINS: RefCell<HashMap<isize, Origin>> = RefCell::default();
}

fn parse(s: &str) -> Option<Origin> {
    let (x, y) = s.trim().split_once(' ')?;
    let p: Origin = (x.parse().ok()?, y.parse().ok()?);
    (p.0.abs_diff(0) <= 1_000_000 && p.1.abs_diff(0) <= 1_000_000).then_some(p)
}

pub(super) fn load() -> Option<Origin> {
    crate::profile::path("window.txt")
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|s| parse(&s))
        .filter(|&(x, y)| !unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL) }.is_invalid())
}

pub(super) fn origin(hwnd: isize) -> Option<Origin> {
    ORIGINS.with(|o| o.borrow().get(&hwnd).copied())
}

/// Use the same monitor and scale for the opening size and native placement.
pub(super) fn work(origin: Option<Origin>) -> Option<((f32, f32, f32, f32), f32)> {
    let (x, y) = origin?;
    let monitor = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL) };
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() { return None; }
    let (mut dx, mut dy) = (0, 0);
    unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) }.ok()?;
    let s = dx as f32 / 96.;
    let r = info.rcWork;
    if s <= 0. || r.right <= r.left || r.bottom <= r.top { return None; }
    Some(((r.left as f32 / s, r.top as f32 / s, (r.right - r.left) as f32 / s, (r.bottom - r.top) as f32 / s), s))
}

/// Follows a window from the corner it opened at.
pub(super) fn watch(hwnd: HWND, origin: Option<Origin>) {
    if let Some(origin) = origin {
        ORIGINS.with(|o| o.borrow_mut().insert(hwnd.0 as isize, origin));
    }
    // No pointers or borrowed GPUI state. Windows removes the subclass with its HWND.
    unsafe { let _ = SetWindowSubclass(hwnd, Some(moved), 1, 0); }
}

unsafe extern "system" fn moved(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    if msg == WM_EXITSIZEMOVE && !unsafe { IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() }
        && !arranged(hwnd) && let Some(r) = client_rect(hwnd)
        && r.right > r.left && r.bottom > r.top {
        ORIGINS.with(|o| o.borrow_mut().insert(hwnd.0 as isize, (r.left, r.top)));
        if let Some(file) = crate::profile::path("window.txt") {
            let _ = crate::profile::update(&file, |_| (format!("{} {}\n", r.left, r.top), ()));
        }
    }
    if msg == WM_NCDESTROY {
        ORIGINS.with(|o| o.borrow_mut().remove(&(hwnd.0 as isize)));
    }
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_negative_monitors_and_ignores_invalid_positions() {
        assert_eq!(parse("-1880 0\r\n"), Some((-1880, 0)));
        for s in ["", "1", "1 2 3", "-2147483648 0", "1 2147483647"] {
            assert_eq!(parse(s), None);
        }
    }
}
