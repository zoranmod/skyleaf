//! Geometry is expressed in screen device pixels. Windows sizes the outer rectangle, while the
//! renderer fills the client rectangle. Keep the invisible resize borders out of the paper maths.

use std::{cell::Cell, rc::Rc};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

pub(super) fn width(r: RECT) -> i32 {
    r.right - r.left
}
pub(super) fn height(r: RECT) -> i32 {
    r.bottom - r.top
}

pub(super) fn client_rect(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    let mut o = POINT::default();
    unsafe { GetClientRect(hwnd, &mut r) }.ok()?;
    unsafe { ClientToScreen(hwnd, &mut o) }.ok().ok()?;
    Some(RECT { left: o.x, top: o.y, right: o.x + r.right, bottom: o.y + r.bottom })
}

pub(super) fn placement(hwnd: HWND) -> Option<WINDOWPLACEMENT> {
    let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    unsafe { GetWindowPlacement(hwnd, &mut p) }.ok()?;
    Some(p)
}

fn frame(hwnd: HWND) -> Option<RECT> {
    let c = client_rect(hwnd)?;
    let mut w = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut w) }.ok()?;
    Some(RECT { left: c.left - w.left, top: c.top - w.top, right: w.right - c.right, bottom: w.bottom - c.bottom })
}

fn with_frame(r: RECT, f: RECT, factor: i32) -> RECT {
    RECT {
        left: r.left - f.left * factor,
        top: r.top - f.top * factor,
        right: r.right + f.right * factor,
        bottom: r.bottom + f.bottom * factor,
    }
}

#[derive(Clone, Copy)]
pub(super) struct Paper {
    /// Uncropped page height divided by width. A page taller than the work area scrolls inside.
    pub ratio: f64,
    pub min_width: i32,
    pub max_width: i32,
}

impl Paper {
    fn limits(self, work: RECT) -> (i32, i32) {
        let max = self.max_width.min(width(work)).max(1);
        (self.min_width.clamp(1, max), max)
    }

    pub(super) fn height(self, w: i32, work: RECT) -> i32 {
        ((w as f64 * self.ratio).round() as i32).clamp(1, height(work).max(1))
    }

    /// Keep the desired page origin when possible and otherwise reveal its on-screen portion.
    pub(super) fn at(self, x: i32, y: i32, w: i32, work: RECT) -> RECT {
        let (min, max) = self.limits(work);
        let w = w.clamp(min, max);
        let h = self.height(w, work);
        let x = x.clamp(work.left, work.right - w);
        let y = y.clamp(work.top, work.bottom - h);
        RECT { left: x, top: y, right: x + w, bottom: y + h }
    }

    fn resize(self, start: RECT, proposed: RECT, work: RECT, edge: u32) -> RECT {
        let left = matches!(edge, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT);
        let right = matches!(edge, WMSZ_RIGHT | WMSZ_TOPRIGHT | WMSZ_BOTTOMRIGHT);
        let top = matches!(edge, WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT);
        let bottom = matches!(edge, WMSZ_BOTTOM | WMSZ_BOTTOMLEFT | WMSZ_BOTTOMRIGHT);
        let w0 = width(start).max(1);
        let h0 = height(start).max(1);
        let w_by_y = (w0 as f64 * height(proposed).max(1) as f64 / h0 as f64).round() as i32;
        let w_by_x = width(proposed).max(1);
        let by_y = !(left || right) || ((top || bottom) && (w_by_y - w0).abs() > (w_by_x - w0).abs());
        let want = if by_y { w_by_y } else { w_by_x };
        let available_w = if left {
            start.right - work.left
        } else if right {
            work.right - start.left
        } else {
            width(work)
        };
        let available_h = if top {
            start.bottom - work.top
        } else if bottom {
            work.bottom - start.top
        } else {
            height(work)
        };
        let (min, mut max) = self.limits(work);
        max = max.min(available_w.max(1));
        // A tall page may grow beyond a full-height viewport. Where only part of the work area
        // is available at an anchored corner, stop at that edge instead of moving its opposite.
        if available_h < height(work) {
            max = max.min((available_h.max(1) as f64 / self.ratio).round() as i32).max(1);
        }
        let w = want.clamp(min.min(max), max);
        let h = self.height(w, work);
        let x = if left {
            start.right - w
        } else if right {
            start.left
        } else {
            start.left + (w0 - w) / 2
        };
        let y = if top {
            start.bottom - h
        } else if bottom {
            start.top
        } else {
            start.top + (h0 - h) / 2
        };
        // Work-area clamping can translate only the axis with no fixed edge.
        let x = x.clamp(work.left, work.right - w);
        let y = y.clamp(work.top, work.bottom - h);
        RECT { left: x, top: y, right: x + w, bottom: y + h }
    }
}

const PLACE: u32 = WM_APP + 0x34c;
const SUBCLASS: usize = 0x534b50;

#[derive(Clone, Copy)]
pub(super) enum Command {
    Client(RECT),
    Restore(WINDOWPLACEMENT),
}

struct NativeState {
    attached: Cell<bool>,
    pending: Cell<Option<Command>>,
    applying: Cell<bool>,
    paper: Cell<Option<Paper>>,
    drag: Cell<Option<RECT>>,
    interrupted: Cell<bool>,
    new_work_area: Cell<bool>,
}

/// Only installed for the lifetime of a paper-shaped window. The subclass owns one Rc until
/// removal or WM_NCDESTROY, so a delayed message can never mutate a recycled window handle.
pub(in crate::app) struct PaperWindow {
    hwnd: HWND,
    state: Rc<NativeState>,
}

impl PaperWindow {
    pub(super) fn attach(hwnd: HWND) -> Option<Self> {
        let state = Rc::new(NativeState {
            attached: Cell::new(true),
            pending: Cell::new(None),
            applying: Cell::new(false),
            paper: Cell::new(None),
            drag: Cell::new(None),
            interrupted: Cell::new(false),
            new_work_area: Cell::new(false),
        });
        let raw = Rc::into_raw(state.clone());
        if !unsafe { SetWindowSubclass(hwnd, Some(paper_proc), SUBCLASS, raw as usize) }.as_bool() {
            unsafe { drop(Rc::from_raw(raw)) };
            return None;
        }
        Some(Self { hwnd, state })
    }

    pub(super) fn moving(&self) -> bool {
        self.state.drag.get().is_some()
    }
    pub(super) fn interrupted(&self) -> bool {
        self.state.interrupted.replace(false)
    }
    pub(super) fn pending(&self) -> bool {
        self.state.pending.get().is_some()
    }
    pub(super) fn paper(&self, p: Option<Paper>) {
        self.state.paper.set(p);
    }
    pub(super) fn work_area_changed(&self) -> bool {
        self.state.new_work_area.replace(false)
    }
    pub(super) fn cancel(&self) {
        self.state.pending.set(None);
        self.state.interrupted.set(false);
    }

    pub(super) fn post(&self, cmd: Command) {
        if !self.state.attached.get() || self.moving() {
            return;
        }
        if self.state.pending.replace(Some(cmd)).is_none()
            && unsafe { PostMessageW(Some(self.hwnd), PLACE, WPARAM(0), LPARAM(0)) }.is_err()
        {
            self.state.pending.set(None);
        }
    }
}

impl Drop for PaperWindow {
    fn drop(&mut self) {
        if self.state.attached.get() && unsafe { RemoveWindowSubclass(self.hwnd, Some(paper_proc), SUBCLASS) }.as_bool() {
            self.state.attached.set(false);
            unsafe { drop(Rc::from_raw(Rc::as_ptr(&self.state))) };
        }
    }
}

unsafe extern "system" fn paper_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, data: usize) -> LRESULT {
    let raw = data as *const NativeState;
    // A nested WM_SIZE may release the last Reader reference while this WndProc is running.
    unsafe { Rc::increment_strong_count(raw) };
    let state = unsafe { Rc::from_raw(raw) };
    match msg {
        PLACE => {
            state.applying.set(true);
            match state.pending.take() {
                Some(Command::Client(r)) => unsafe {
                    if IsZoomed(hwnd).as_bool()
                        && let Some(mut wp) = placement(hwnd)
                    {
                        // Restore straight into the first animation frame. SW_RESTORE would
                        // first present the unrelated last normal window rectangle.
                        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                        if GetMonitorInfoW(mon, &mut m).as_bool() {
                            let (dx, dy) = (m.rcMonitor.left - m.rcWork.left, m.rcMonitor.top - m.rcWork.top);
                            wp.rcNormalPosition =
                                RECT { left: r.left + dx, right: r.right + dx, top: r.top + dy, bottom: r.bottom + dy };
                            wp.showCmd = SW_SHOWNOACTIVATE.0 as u32;
                            let _ = SetWindowPlacement(hwnd, &wp);
                        }
                    }
                    if let Some(f) = frame(hwnd) {
                        let r = with_frame(r, f, 1);
                        let _ = SetWindowPos(hwnd, None, r.left, r.top, width(r), height(r), SWP_NOACTIVATE | SWP_NOZORDER);
                    }
                },
                Some(Command::Restore(p)) => unsafe {
                    let _ = SetWindowPlacement(hwnd, &p);
                },
                None => {}
            }
            state.applying.set(false);
            return LRESULT(0);
        }
        WM_ENTERSIZEMOVE => {
            state.pending.set(None);
            state.drag.set(client_rect(hwnd));
            state.interrupted.set(true);
        }
        WM_EXITSIZEMOVE => {
            state.drag.set(None);
            state.new_work_area.set(true);
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => state.new_work_area.set(true),
        WM_SIZING if l.0 != 0 => {
            if let (Some(p), Some(work), Some(f), Some(start)) =
                (state.paper.get(), super::work_area(hwnd), frame(hwnd), state.drag.get().or_else(|| client_rect(hwnd)))
            {
                let r = unsafe { &mut *(l.0 as *mut RECT) };
                *r = with_frame(p.resize(start, with_frame(*r, f, -1), work, w.0 as u32), f, 1);
                return LRESULT(1);
            }
        }
        WM_GETMINMAXINFO if l.0 != 0 => {
            if state.applying.get() || state.paper.get().is_none() {
                // Intermediate animation frames need not have the final aspect or attain
                // the normal reader's minimum width yet, particularly when leaving fit-page.
                let result = unsafe { DefSubclassProc(hwnd, msg, w, l) };
                let info = unsafe { &mut *(l.0 as *mut MINMAXINFO) };
                info.ptMinTrackSize = POINT { x: 1, y: 1 };
                return result;
            }
            if let (Some(p), Some(work), Some(f)) = (state.paper.get(), super::work_area(hwnd), frame(hwnd)) {
                let result = unsafe { DefSubclassProc(hwnd, msg, w, l) };
                let info = unsafe { &mut *(l.0 as *mut MINMAXINFO) };
                let (min, max) = p.limits(work);
                info.ptMinTrackSize = POINT { x: min + f.left + f.right, y: p.height(min, work) + f.top + f.bottom };
                info.ptMaxTrackSize = POINT { x: max + f.left + f.right, y: p.height(max, work) + f.top + f.bottom };
                return result;
            }
        }
        WM_NCDESTROY if state.attached.replace(false) => unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(paper_proc), SUBCLASS);
            drop(Rc::from_raw(raw));
        },
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LANDSCAPE: Paper = Paper { ratio: 0.625, min_width: 120, max_width: 4000 };
    const WORK: RECT = RECT { left: -1700, top: 40, right: -100, bottom: 1040 };
    const START: RECT = RECT { left: -1300, top: 200, right: -820, bottom: 500 };

    #[test]
    fn all_eight_handles_preserve_paper_and_the_opposite_edge() {
        for edge in WMSZ_LEFT..=WMSZ_BOTTOMRIGHT {
            let mut p = START;
            let left = matches!(edge, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT);
            let right = matches!(edge, WMSZ_RIGHT | WMSZ_TOPRIGHT | WMSZ_BOTTOMRIGHT);
            let top = matches!(edge, WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT);
            let bottom = matches!(edge, WMSZ_BOTTOM | WMSZ_BOTTOMLEFT | WMSZ_BOTTOMRIGHT);
            if left {
                p.left -= 76;
            }
            if right {
                p.right += 76;
            }
            if top {
                p.top -= 51;
            }
            if bottom {
                p.bottom += 51;
            }
            let r = LANDSCAPE.resize(START, p, WORK, edge);
            assert!(width(r) > width(START));
            assert_eq!(height(r), LANDSCAPE.height(width(r), WORK));
            if left {
                assert_eq!(r.right, START.right);
            }
            if right {
                assert_eq!(r.left, START.left);
            }
            if top {
                assert_eq!(r.bottom, START.bottom);
            }
            if bottom {
                assert_eq!(r.top, START.top);
            }
        }
    }

    #[test]
    fn tall_pages_keep_the_visible_height_and_vertical_drag_starts_continuously() {
        let tall = Paper { ratio: 4.0, ..LANDSCAPE };
        let start = tall.at(-1400, 70, 700, WORK);
        assert_eq!((start.top, start.bottom), (WORK.top, WORK.bottom));
        let drag = RECT { bottom: start.bottom - 1, ..start };
        let r = tall.resize(start, drag, WORK, WMSZ_BOTTOM);
        assert!((width(r) - width(start)).abs() <= 1);
        assert_eq!(height(r), height(WORK));
    }

    #[test]
    fn limits_work_area_and_native_insets() {
        let f = RECT { left: 9, top: 1, right: 9, bottom: 9 };
        assert_eq!(with_frame(with_frame(START, f, 1), f, -1), START);
        let r = LANDSCAPE.at(-2000, -500, i32::MAX, WORK);
        assert_eq!(r, WORK);
        let r = LANDSCAPE.at(-500, 1000, 1, WORK);
        assert_eq!(width(r), LANDSCAPE.min_width);
        assert!(r.bottom <= WORK.bottom && r.right <= WORK.right);
    }
}
