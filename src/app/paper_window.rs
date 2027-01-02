//! Geometry is expressed in screen device pixels. Windows sizes the outer rectangle, while the
//! renderer fills the client rectangle. Keep the invisible resize borders out of the paper maths.

use std::{cell::Cell, rc::Rc, sync::OnceLock, time::{Duration, Instant}};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::core::{BOOL, s, w};

pub(super) fn width(r: RECT) -> i32 {
    r.right - r.left
}
pub(super) fn height(r: RECT) -> i32 {
    r.bottom - r.top
}

pub(in crate::app) fn client_rect(hwnd: HWND) -> Option<RECT> {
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

/// Windows 10 1903 added the shell's authoritative Snap query. Keep 1703 loadable:
/// its restore rectangle differs in size from the live window after Aero Snap.
pub(crate) fn arranged(hwnd: HWND) -> bool {
    type Query = unsafe extern "system" fn(HWND) -> BOOL;
    static QUERY: OnceLock<Option<Query>> = OnceLock::new();
    if let Some(query) = QUERY.get_or_init(|| unsafe {
        let user = GetModuleHandleW(w!("user32.dll")).ok()?;
        let proc = GetProcAddress(user, s!("IsWindowArranged"))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, Query>(proc))
    }) {
        return unsafe { query(hwnd) }.as_bool();
    }
    let mut r = RECT::default();
    let (Some(wp), Some(work)) = (placement(hwnd), super::work_area(hwnd)) else { return false };
    if unsafe { GetWindowRect(hwnd, &mut r) }.is_err() || wp.showCmd != SW_SHOWNORMAL.0 as u32 {
        return false;
    }
    // Workspace and screen coordinates can have different origins; their dimensions agree.
    // A free SetWindowPos changes the normal dimensions as well as the actual dimensions.
    let c = client_rect(hwnd).unwrap_or(r);
    legacy_snap_bounds(c, r, wp.rcNormalPosition, work)
}

fn legacy_snap_bounds(c: RECT, r: RECT, normal: RECT, work: RECT) -> bool {
    let aligned = [c.left.abs_diff(work.left), c.right.abs_diff(work.right),
        c.top.abs_diff(work.top), c.bottom.abs_diff(work.bottom)];
    (width(r).abs_diff(width(normal)) > 2 || height(r).abs_diff(height(normal)) > 2)
        && aligned.into_iter().filter(|&d| d <= 2).count() >= 2
}

fn shell_owns(hwnd: HWND) -> bool {
    unsafe { IsZoomed(hwnd) }.as_bool() || arranged(hwnd)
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
    pub min_height: i32,
    pub max_width: i32,
    /// Photos keep the entire image inside a floating window at its fit size.
    pub fit_height: bool,
}

impl Paper {
    pub(in crate::app) fn limits(self, work: RECT) -> (i32, i32) {
        let width_limit = self.max_width.max(self.min_width).min(width(work));
        let max = if self.fit_height {
            width_limit.min(((f64::from(height(work)) / self.ratio).round() as i32).max(self.min_width))
        } else { width_limit }.max(1);
        (self.min_width.clamp(1, max), max)
    }

    pub(super) fn height(self, w: i32, work: RECT) -> i32 {
        ((w as f64 * self.ratio).round() as i32).max(self.min_height).clamp(1, height(work).max(1))
    }

    /// Largest complete page on this monitor, in device pixels. Native photo
    /// dimensions are already orientation-correct and must not be DPI-scaled.
    pub(super) fn opening(self, work: RECT, native_width: Option<i32>, origin: Option<(i32, i32)>) -> RECT {
        let target = (f64::from(height(work)) / self.ratio).round() as i32;
        let (lo, hi) = self.limits(work);
        let w = target.min(native_width.unwrap_or(i32::MAX)).clamp(lo, hi);
        let h = self.height(w, work);
        let (x, y) = origin.unwrap_or((work.left + (width(work) - w) / 2, work.top + (height(work) - h) / 2));
        self.at(x, y, w, work)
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

    fn resize(self, start: RECT, delta: POINT, work: RECT, edge: u32) -> RECT {
        let (left, top, right, bottom) = crate::one_app::snap::edges(edge);
        let w0 = width(start).max(1);
        let h0 = height(start).max(1);
        let slope = f64::from(h0) / f64::from(w0);
        let dx = f64::from(delta.x) * if left { -1.0 } else { 1.0 };
        let dy = f64::from(delta.y) * if top { -1.0 } else { 1.0 };
        let change = if !(top || bottom) {
            dx
        } else if !(left || right) {
            dy / slope
        } else {
            // Closest point on the corner's aspect-ratio line. Switching to whichever
            // axis moved further can jump from growth to shrinkage in a single pixel.
            (dx + slope * dy) / (1.0 + slope * slope)
        };
        let want = (f64::from(w0) + change).round() as i32;
        self.resize_width(start, want, work, edge)
    }

    fn resize_width(self, start: RECT, want: i32, work: RECT, edge: u32) -> RECT {
        let (left, top, right, bottom) = crate::one_app::snap::edges(edge);
        let w0 = width(start).max(1);
        let h0 = height(start).max(1);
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
const CHECK_ZONE: u32 = PLACE + 1;
const SUBCLASS: usize = 0x534b50;

fn cursor() -> Option<POINT> {
    let mut pt = POINT::default();
    unsafe { GetCursorPos(&mut pt) }.ok()?;
    Some(pt)
}

fn handle_delta(start: RECT, proposed: RECT, edge: u32) -> POINT {
    let left = matches!(edge, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT);
    let top = matches!(edge, WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT);
    POINT {
        x: if left { proposed.left - start.left } else { proposed.right - start.right },
        y: if top { proposed.top - start.top } else { proposed.bottom - start.bottom },
    }
}

#[derive(Clone, Copy)]
pub(super) enum Command {
    Client(RECT),
    /// Explicit transition between the regular reader and paper, including leaving maximized.
    Animation(RECT),
    Restore(WINDOWPLACEMENT),
}

#[derive(Default)]
struct NativeState {
    attached: Cell<bool>,
    pending: Cell<Option<Command>>,
    applying: Cell<bool>,
    paper: Cell<Option<Paper>>,
    drag: Cell<Option<RECT>>,
    pointer_start: Cell<Option<POINT>>,
    resize_sample: Cell<Option<(i32, Instant)>>,
    drag_from_zone: Cell<bool>,
    interrupted: Cell<bool>,
    recheck_shape: Cell<bool>,
    shell: Cell<bool>,
    checking: Cell<bool>,
}

impl NativeState {
    fn positioning(&self) -> bool {
        // SetWindowPlacement can synchronously present a temporary restore rectangle before
        // maximizing. Its command has already been dequeued during both nested WM_SIZEs.
        self.applying.get() || self.pending.get().is_some()
    }

    fn observe_shell(&self, hwnd: HWND) {
        if unsafe { IsIconic(hwnd) }.as_bool() { return }
        let docked = shell_owns(hwnd);
        if self.shell.replace(docked) == docked { return }
        if docked && !self.applying.get() && self.paper.get().is_some() {
            self.pending.set(None);
            self.interrupted.set(true);
        }
        // Entering an identically-sized zone may have produced no WM_SIZE to redraw it.
        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
    }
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
            shell: Cell::new(shell_owns(hwnd)),
            ..Default::default()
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
    pub(in crate::app) fn resizing(&self) -> bool {
        self.state.resize_sample.get().is_some_and(|(_, at)| at.elapsed() < Duration::from_millis(100))
    }
    pub(super) fn shell_owns(&self) -> bool {
        self.state.shell.get()
    }
    pub(super) fn interrupted(&self) -> bool {
        self.state.interrupted.replace(false)
    }
    pub(super) fn positioning(&self) -> bool {
        self.state.positioning()
    }
    pub(super) fn paper(&self, p: Option<Paper>) {
        self.state.paper.set(p);
    }
    pub(super) fn shape_changed(&self) -> bool {
        self.state.recheck_shape.replace(false)
    }
    pub(in crate::app) fn cancel(&self) {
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
        CHECK_ZONE => {
            state.checking.set(false);
            state.observe_shell(hwnd);
            return LRESULT(0);
        }
        WM_WINDOWPOSCHANGED => {
            // Synchronize the first resize presentation when the flag is already observable.
            // Some shell paths publish arranged state after WM_WINDOWPOSCHANGED returns.
            if !state.applying.get() || state.shell.get() { state.observe_shell(hwnd); }
            if !state.applying.get() && !state.checking.replace(true)
                && unsafe { PostMessageW(Some(hwnd), CHECK_ZONE, WPARAM(0), LPARAM(0)) }.is_err()
            {
                state.checking.set(false);
            }
        }
        PLACE => {
            let was_applying = state.applying.replace(true);
            match state.pending.take() {
                Some(Command::Client(_)) if unsafe { IsIconic(hwnd) }.as_bool() || shell_owns(hwnd) => {}
                Some(cmd @ (Command::Client(r) | Command::Animation(r))) => unsafe {
                    if matches!(cmd, Command::Client(_)) { state.recheck_shape.set(true); }
                    if matches!(cmd, Command::Animation(_)) && shell_owns(hwnd)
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
            state.applying.set(was_applying);
            return LRESULT(0);
        }
        WM_ENTERSIZEMOVE => {
            state.pending.set(None);
            state.drag.set(client_rect(hwnd));
            state.pointer_start.set(if unsafe { GetKeyState(VK_LBUTTON.0 as i32) } < 0 { cursor() } else { None });
            state.drag_from_zone.set(state.shell.get() || shell_owns(hwnd));
            state.interrupted.set(true);
        }
        WM_EXITSIZEMOVE => {
            state.drag.set(None);
            state.pointer_start.set(None);
            state.resize_sample.set(None);
            state.drag_from_zone.set(false);
            state.recheck_shape.set(true);
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
        }
        WM_DPICHANGED | WM_DISPLAYCHANGE => state.recheck_shape.set(true),
        // A divider drag may clear the arranged flag before the native gesture ends.
        // Its starting rectangle is the shell zone and cannot anchor a paper resize.
        WM_SIZING if l.0 != 0 && !state.drag_from_zone.get() && !shell_owns(hwnd) => {
            if let (Some(p), Some(work), Some(f), Some(start)) =
                (state.paper.get(), super::work_area(hwnd), frame(hwnd), state.drag.get().or_else(|| client_rect(hwnd)))
            {
                let r = unsafe { &mut *(l.0 as *mut RECT) };
                let edge = w.0 as u32;
                // Mouse displacement is relative to the grab, independent of any earlier
                // constrained RECT. Keyboard sizing uses the native moving edge instead.
                let delta = state.pointer_start.get().and_then(|origin| {
                    cursor().map(|pt| POINT { x: pt.x - origin.x, y: pt.y - origin.y })
                }).unwrap_or_else(|| handle_delta(start, with_frame(*r, f, -1), edge));
                let mut client = p.resize(start, delta, work, edge);
                if let Some(width) = crate::one_app::snap::paper_width(hwnd, client, work, edge, p.ratio) {
                    client = p.resize_width(start, width, work, edge);
                }
                if state.drag.get().is_some() && state.resize_sample.get().map(|s| s.0) != Some(width(client)) {
                    state.resize_sample.set(Some((width(client), Instant::now())));
                }
                *r = with_frame(client, f, 1);
                return LRESULT(1);
            }
        }
        WM_GETMINMAXINFO if l.0 != 0 => {
            // The shell asks this *before* marking a window arranged. Applying the paper's
            // aspect here would exclude valid quarter/custom zones. WM_SIZING limits a free
            // manual drag separately, while Windows keeps its normal monitor tracking maxima.
            let result = unsafe { DefSubclassProc(hwnd, msg, w, l) };
            let info = unsafe { &mut *(l.0 as *mut MINMAXINFO) };
            info.ptMinTrackSize = POINT { x: 1, y: 1 };
            return result;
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

    const LANDSCAPE: Paper = Paper { ratio: 0.625, min_width: 120, min_height: 1, max_width: 4000, fit_height: false };
    const WORK: RECT = RECT { left: -1700, top: 40, right: -100, bottom: 1040 };
    const START: RECT = RECT { left: -1300, top: 200, right: -820, bottom: 500 };

    #[test]
    fn nested_restore_sizes_keep_the_reading_anchor_until_setwindowplacement_returns() {
        let state = NativeState::default();
        state.pending.set(Some(Command::Restore(WINDOWPLACEMENT {
            showCmd: SW_MAXIMIZE.0 as u32, rcNormalPosition: START, ..Default::default()
        })));
        assert!(state.positioning());
        state.applying.set(true);
        assert!(matches!(state.pending.take(), Some(Command::Restore(_))));
        // The restored and maximized WM_SIZEs both run synchronously inside this call.
        assert!(state.positioning());
        state.applying.set(false);
        assert!(!state.positioning());
    }

    #[test]
    fn opening_keeps_the_requested_corner_until_a_screen_edge() {
        let work = RECT { left: -1600, top: 40, right: 0, bottom: 940 };
        let photo = Paper { ratio: 0.5, min_width: 1, min_height: 1, max_width: 4000, fit_height: true };
        let anchor = Some((-1400, 190));
        for w in [400, 600, 800] {
            let r = photo.opening(work, Some(w), anchor);
            assert_eq!((r.left, r.top, width(r)), (-1400, 190, w));
        }
        let r = photo.opening(work, Some(600), Some((-100, 820)));
        assert_eq!((r.right, r.bottom), (0, 940));
    }

    #[test]
    fn tiny_and_panoramic_photos_keep_a_usable_window() {
        let photo = Paper { min_width: 390, min_height: 225, fit_height: true, ..LANDSCAPE };
        for ratio in [0.01, 0.75, 50.] {
            let paper = Paper { ratio, ..photo };
            let r = paper.opening(WORK, Some(16), None);
            assert_eq!(width(r), 390);
            assert!((225..=height(WORK)).contains(&height(r)));
        }
    }

    #[test]
    fn opening_fits_work_area_and_never_enlarges_photos() {
        let work = RECT { left: -1920, top: 40, right: 0, bottom: 1080 };
        let page = Paper { ratio: 1.6, min_width: 1, min_height: 1, max_width: 20000, fit_height: false };
        let r = page.opening(work, None, None);
        assert_eq!((r.left, r.top, width(r), height(r)), (-1285, 40, 650, 1040));
        let wide = Paper { ratio: 0.25, ..page }.opening(work, None, None);
        assert_eq!((wide.left, wide.top, width(wide), height(wide)), (-1920, 320, 1920, 480));
        let photo = Paper { ratio: 0.75, fit_height: true, ..page };
        let r = photo.opening(work, Some(800), None);
        assert_eq!((r.left, r.top, width(r), height(r)), (-1360, 260, 800, 600));
        let r = photo.opening(work, Some(4000), None);
        assert_eq!((width(r), height(r)), (1387, 1040));
    }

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
            let r = LANDSCAPE.resize(START, handle_delta(START, p, edge), WORK, edge);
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
        let r = tall.resize(start, handle_delta(start, drag, WMSZ_BOTTOM), WORK, WMSZ_BOTTOM);
        assert!((width(r) - width(start)).abs() <= 1);
        assert_eq!(height(r), height(WORK));
    }

    #[test]
    fn tall_photos_keep_both_edges_inside_the_monitor_at_the_height_limit() {
        let photo = Paper { ratio: 4.0, fit_height: true, ..LANDSCAPE };
        let r = photo.at(WORK.left, WORK.top, 2000, WORK);
        assert!(height(r) <= height(WORK));
        assert!((f64::from(width(r)) * photo.ratio - f64::from(height(r))).abs() <= 2.0);
        let enlarged = photo.resize(r, POINT { x: 500, y: 0 }, WORK, WMSZ_RIGHT);
        assert_eq!(enlarged, r);
    }

    #[test]
    fn corner_with_opposing_axes_cannot_flip_between_growing_and_shrinking() {
        for edge in [WMSZ_TOPLEFT, WMSZ_TOPRIGHT, WMSZ_BOTTOMLEFT, WMSZ_BOTTOMRIGHT] {
            let x = if matches!(edge, WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT) { -1 } else { 1 };
            let y = if matches!(edge, WMSZ_TOPLEFT | WMSZ_TOPRIGHT) { -1 } else { 1 };
            // Cross the old equal-magnitude threshold on each side of 64 × 40.
            let mut previous = None;
            for (dx, dy) in [(62, -39), (63, -39), (64, -40), (65, -41), (66, -41)] {
                let r = LANDSCAPE.resize(START, POINT { x: x * dx, y: y * dy }, WORK, edge);
                if let Some(last) = previous {
                    assert!((0..=1).contains(&(width(r) - last)));
                }
                previous = Some(width(r));
            }
        }
    }

    #[test]
    fn magnetic_width_keeps_the_paper_ratio_and_opposite_anchor() {
        let r = LANDSCAPE.resize_width(START, 496, WORK, WMSZ_TOPLEFT);
        assert_eq!((r.left, r.top), (-1316, 190));
        assert_eq!((r.right, r.bottom), (START.right, START.bottom));
        assert_eq!(height(r), LANDSCAPE.height(width(r), WORK));
        let r = LANDSCAPE.resize_width(START, 496, WORK, WMSZ_BOTTOM);
        assert_eq!(r.left + r.right, START.left + START.right);
        assert_eq!(r.top, START.top);
        assert_eq!(r.bottom, 510);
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

    #[test]
    fn legacy_snap_uses_the_restore_size_and_work_area_edges() {
        let quarter = RECT { left: -1699, top: 40, right: -970, bottom: 510 };
        assert!(legacy_snap_bounds(quarter, quarter, START, WORK));
        assert!(!legacy_snap_bounds(quarter, quarter, quarter, WORK)); // ordinary SetWindowPos
        let moved = RECT { left: 300, right: 780, top: 0, bottom: 300 };
        assert!(!legacy_snap_bounds(START, START, moved, WORK)); // only the origin changed
        let free = RECT { top: 40, bottom: 800, ..START };
        assert!(!legacy_snap_bounds(free, free, START, WORK)); // one edge touches
    }
}
