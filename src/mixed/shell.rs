//! Only the original frame participates in the shell. Never own, parent or
//! synchronously message the other process. All state lives on the UI thread.
use super::*;
use std::{cell::RefCell, collections::HashMap};
use windows::{
    Win32::{
        Foundation::{HANDLE, LPARAM, LRESULT, WPARAM},
        Graphics::Dwm::*,
        UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
    },
    core::{PCWSTR, w},
};
const ID: usize = 0x54b4;
const PARK: PCWSTR = w!("Skyleaf.Parked.1");
const SYNC: u32 = WM_APP + 0x497;
const RETURN: u32 = SYNC + 1;
const ACT: u32 = SYNC + 2;
const SHOW: u32 = ACT + 1;
const HIDE: u32 = SHOW + 1;
const LEFT: u32 = HIDE + 1;
struct State {
    guest: bool,
    pid: u32,
    peer: isize,
    title: Option<Vec<u16>>,
    /// When the guest last gave up the front.
    left: Option<std::time::Instant>,
}
thread_local! {static WINDOWS:RefCell<HashMap<isize,State>>=RefCell::default();}
pub struct Seat(isize);

pub fn parked(h: HWND) -> bool {
    unsafe { !GetPropW(h, PARK).is_invalid() }
}
fn style(h: HWND, guest: bool) {
    unsafe {
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        let bits = if guest {
            WS_EX_TOOLWINDOW
        } else {
            WS_EX_APPWINDOW
        };
        let _ = SetWindowLongW(
            h,
            GWL_EXSTYLE,
            ((ex & !(WS_EX_TOOLWINDOW | WS_EX_APPWINDOW).0) | bits.0) as i32,
        );
        let _ = SetWindowPos(
            h,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}
impl Seat {
    pub fn attach(h: HWND, pid: u32, guest: bool) -> Option<Self> {
        if !ours(h) || !unsafe { SetWindowSubclass(h, Some(proc), ID, 0) }.as_bool() {
            return None;
        }
        WINDOWS.with_borrow_mut(|map| {
            map.insert(
                h.0 as isize,
                State {
                    guest,
                    pid,
                    peer: 0,
                    title: None,
                    left: None,
                },
            )
        });
        if guest {
            style(h, true)
        }
        Some(Self(h.0 as isize))
    }
}
impl Drop for Seat {
    fn drop(&mut self) {
        let raw = self.0;
        let h = HWND(raw as _);
        let Some(guest) = WINDOWS.with_borrow(|m| m.get(&raw).map(|s| s.guest)) else {
            return;
        };
        unsafe {
            if !guest {
                restore(h)
            }
            let _ = RemoveWindowSubclass(h, Some(proc), ID);
            WINDOWS.with_borrow_mut(|m| m.remove(&raw));
            if guest {
                // A surviving guest needs to re-register as an application.
                let visible = IsWindowVisible(h).as_bool();
                let iconic = IsIconic(h).as_bool();
                let _still = Still::new(h);
                if visible {
                    let _ = ShowWindow(h, SW_HIDE);
                }
                style(h, false);
                if visible {
                    let _ = ShowWindow(
                        h,
                        if iconic {
                            SW_SHOWMINNOACTIVE
                        } else {
                            SW_SHOWNA
                        },
                    );
                }
            }
        }
    }
}
pub fn bind(h: HWND, raw: isize) {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(HWND(raw as _), Some(&mut pid));
    }
    WINDOWS.with_borrow_mut(|m| {
        if let Some(state) = m.get_mut(&(h.0 as isize))
            && pid == state.pid
        {
            state.peer = raw
        }
    });
}
fn other(h: HWND) -> Option<(HWND, bool, u32)> {
    let (raw, guest, pid) =
        WINDOWS.with_borrow(|map| map.get(&(h.0 as isize)).map(|s| (s.peer, s.guest, s.pid)))?;
    let to = HWND(raw as _);
    let mut actual = 0;
    unsafe {
        GetWindowThreadProcessId(to, Some(&mut actual));
    }
    (actual == pid).then_some((to, guest, pid))
}
/// Whether the button of a group that was in front was pressed, which puts it away. The taskbar
/// takes the front itself before it activates the owner of the button.
fn put_away(h: HWND) -> bool {
    let just = WINDOWS.with_borrow_mut(|m| m.get_mut(&(h.0 as isize)).and_then(|s| s.left.take()))
        .is_some_and(|t| t.elapsed().as_millis() < 700);
    let mut p = POINT::default();
    let mut name = [0u16; 40];
    just && unsafe {
        let _ = GetCursorPos(&mut p);
        let n = GetClassNameW(GetAncestor(WindowFromPoint(p), GA_ROOT), &mut name).max(0) as usize;
        let name = String::from_utf16_lossy(&name[..n]);
        name == "Shell_TrayWnd" || name == "Shell_SecondaryTrayWnd"
    }
}
fn attr(h: HWND, id: DWMWINDOWATTRIBUTE, on: bool) -> bool {
    let value = i32::from(on);
    unsafe { DwmSetWindowAttribute(h, id, (&raw const value).cast(), 4).is_ok() }
}
fn caption(h: HWND) -> Vec<u16> {
    let mut line = vec![0u16; 1024];
    let n = unsafe { GetWindowTextW(h, &mut line) };
    line.truncate(n.max(0) as usize + 1);
    line
}
fn preview(h: HWND, on: bool) {
    for a in [
        DWMWA_DISALLOW_PEEK,
        DWMWA_EXCLUDED_FROM_PEEK,
        DWMWA_HAS_ICONIC_BITMAP,
        DWMWA_FORCE_ICONIC_REPRESENTATION,
    ] {
        attr(h, a, on);
    }
    unsafe {
        let _ = DwmInvalidateIconicBitmaps(h);
    }
}
fn sync(h: HWND, g: HWND) {
    // GetWindowText on a foreign top-level reads the system caption cache.
    let text = caption(g);
    unsafe {
        if text.len() > 1 && caption(h) != text {
            // Skip our WM_SETTEXT branch for the borrowed caption.
            DefWindowProcW(h, WM_SETTEXT, WPARAM(0), LPARAM(text.as_ptr() as isize));
        }
    }
}
pub fn park(h: HWND, raw: isize) -> bool {
    bind(h, raw);
    let Some((g, false, _)) = other(h) else {
        return false;
    };
    let title = caption(h);
    unsafe {
        if SetPropW(h, PARK, Some(HANDLE(h.0))).is_err() {
            return false;
        }
        if !attr(h, DWMWA_CLOAK, true) {
            let _ = RemovePropW(h, PARK);
            return false;
        }
    }
    WINDOWS.with_borrow_mut(|m| {
        if let Some(s) = m.get_mut(&(h.0 as isize)) {
            s.title = Some(title)
        }
    });
    preview(h, true);
    sync(h, g);
    true
}
fn restore(h: HWND) {
    if !parked(h) {
        return;
    }
    let title =
        WINDOWS.with_borrow_mut(|m| m.get_mut(&(h.0 as isize)).and_then(|s| s.title.take()));
    unsafe {
        let _ = RemovePropW(h, PARK);
        if let Some(title) = title {
            let _ = SetWindowTextW(h, PCWSTR(title.as_ptr()));
        }
    }
    preview(h, false);
    attr(h, DWMWA_CLOAK, false);
}
// GPUI calls Frame::show on a background worker. Restore on our own UI thread.
pub fn reveal(h: HWND) {
    if parked(h) {
        unsafe {
            SendMessageW(h, RETURN, None, None);
        }
    }
}
fn icon(h: HWND, l: LPARAM) {
    let w = ((l.0 >> 16) & 0xffff).min(240) as i32;
    let d = (l.0 & 0xffff).min(144) as i32;
    let Some(mut dib) = crate::dib::Dib::new(w, d) else {
        return;
    };
    dib.pixels().fill(0xff202630);
    unsafe {
        let ico = HICON(GetClassLongPtrW(h, GCLP_HICON) as _);
        let side = (w.min(d) * 2 / 3).clamp(1, 64);
        let _ = DrawIconEx(
            dib.dc,
            (w - side) / 2,
            (d - side) / 2,
            ico,
            side,
            side,
            0,
            None,
            DI_NORMAL,
        );
        let _ = dib.bytes();
        for px in dib.pixels() {
            *px |= 0xff000000;
        }
        let _ = DwmSetIconicThumbnail(h, dib.handle(), 0);
    }
}
unsafe extern "system" fn proc(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_GETMINMAXINFO
            && l.0 != 0
            && WINDOWS.with_borrow(|m| m.get(&(h.0 as isize)).is_some_and(|s| s.guest))
        {
            // Tool windows otherwise maximize over the taskbar. Keep the
            // native invisible borders but use the monitor work rectangle.
            use windows::Win32::Graphics::Gdi::*;
            let result = DefSubclassProc(h, msg, w, l);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as _,
                ..Default::default()
            };
            if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info).as_bool()
            {
                let m = &mut *(l.0 as *mut MINMAXINFO);
                let (a, b) = (info.rcWork, info.rcMonitor);
                m.ptMaxSize.x += (a.right - a.left) - (b.right - b.left);
                m.ptMaxSize.y += (a.bottom - a.top) - (b.bottom - b.top);
                m.ptMaxPosition.x = a.left - b.left + (a.right - a.left - m.ptMaxSize.x) / 2;
                m.ptMaxPosition.y = a.top - b.top + (a.bottom - a.top - m.ptMaxSize.y) / 2;
            }
            return result;
        }
        if msg == WM_NCDESTROY {
            WINDOWS.with_borrow_mut(|m| m.remove(&(h.0 as isize)));
            let _ = RemoveWindowSubclass(h, Some(proc), ID);
        } else if msg == RETURN {
            restore(h);
            return LRESULT(0);
        } else if matches!(
            msg,
            WM_ACTIVATE
                | WM_SETTEXT
                | WM_CLOSE
                | WM_SYSCOMMAND
                | WM_SHOWWINDOW
                | WM_SIZE
                | SYNC
                | ACT
                | SHOW
                | HIDE
                | LEFT
                | WM_DWMSENDICONICTHUMBNAIL
        ) && let Some((to, guest, pid)) = other(h)
        {
            let post = |m, a| {
                let _ = PostMessageW(Some(to), m, WPARAM(a), LPARAM(h.0 as isize));
            };
            if guest {
                if msg == ACT && l.0 == to.0 as isize {
                    if w.0 == 1 {
                        let _ = ShowWindow(h, SW_MINIMIZE);
                    } else {
                        if IsIconic(h).as_bool() {
                            let _ = ShowWindow(h, SW_RESTORE);
                        }
                        let _ = SetForegroundWindow(h);
                    }
                    return LRESULT(0);
                }
                if msg == WM_SETTEXT {
                    post(SYNC, 0)
                }
                if msg == WM_ACTIVATE && w.0 & 0xffff == 0 {
                    post(LEFT, 0)
                }
                if msg == WM_SHOWWINDOW {
                    post(if w.0 != 0 { SHOW } else { HIDE }, 0)
                }
            } else if parked(h) {
                match msg {
                    WM_SETTEXT => {
                        let ret = DefSubclassProc(h, msg, w, l);
                        let updated = caption(h);
                        WINDOWS.with_borrow_mut(|m| {
                            if let Some(s) = m.get_mut(&(h.0 as isize)) {
                                s.title = Some(updated)
                            }
                        });
                        sync(h, to);
                        return ret;
                    }
                    WM_DWMSENDICONICTHUMBNAIL => {
                        icon(h, l);
                        return LRESULT(0);
                    }
                    SYNC if l.0 == to.0 as isize => {
                        sync(h, to);
                        return LRESULT(0);
                    }
                    HIDE | SHOW if l.0 == to.0 as isize => {
                        if IsWindowVisible(to).as_bool() != IsWindowVisible(h).as_bool() {
                            let _still = Still::new(h);
                            let _ = ShowWindow(
                                h,
                                if IsWindowVisible(to).as_bool() {
                                    SW_SHOWNA
                                } else {
                                    SW_HIDE
                                },
                            );
                        }
                        return LRESULT(0);
                    }
                    LEFT if l.0 == to.0 as isize => {
                        WINDOWS.with_borrow_mut(|m| {
                            if let Some(s) = m.get_mut(&(h.0 as isize)) {
                                s.left = Some(std::time::Instant::now())
                            }
                        });
                        return LRESULT(0);
                    }
                    WM_CLOSE => {
                        post(WM_CLOSE, 0);
                        return LRESULT(0);
                    }
                    WM_SYSCOMMAND
                        if w.0 & 0xfff0 == SC_RESTORE as usize && IsIconic(to).as_bool() =>
                    {
                        let _ = AllowSetForegroundWindow(pid);
                        post(ACT, 0);
                        return LRESULT(0);
                    }
                    WM_SYSCOMMAND if w.0 & 0xfff0 == SC_MINIMIZE as usize => {
                        post(ACT, 1);
                        return LRESULT(0);
                    }
                    WM_ACTIVATE if w.0 & 0xffff != 0 => {
                        let _ = AllowSetForegroundWindow(pid);
                        post(
                            ACT,
                            usize::from(!IsIconic(to).as_bool() && (l.0 == to.0 as isize || put_away(h))),
                        );
                        return LRESULT(0);
                    }
                    _ => {}
                }
            }
        }
        DefSubclassProc(h, msg, w, l)
    }
}
