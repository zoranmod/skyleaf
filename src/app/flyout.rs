//! The reader's owned, nonactivating thumbnail window.

use std::cell::Cell;
use std::num::NonZeroIsize;
use std::rc::{Rc, Weak};

use gpui::{DevicePixels, WeakEntity, WindowHandle, WindowKind, WindowOptions, WindowsOwnedPopup};
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMNCRP_DISABLED, DWMSBT_NONE, DWMWA_NCRENDERING_POLICY, DWMWA_SYSTEMBACKDROP_TYPE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GW_OWNER, GetClientRect, GetWindow, GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindowVisible,
    SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, SetWindowPos, WS_EX_NOREDIRECTIONBITMAP,
};

use super::placement::monitor_work;
use super::*;

const GAP: f32 = 8.0;

/// Prefer the same monitor. Never squeeze or partially cover a sheet to make it fit.
fn beside(paper: RECT, work: RECT, width: i32, gap: i32) -> Option<RECT> {
    let height = (paper.bottom - paper.top).min(work.bottom - work.top);
    if width < 1 || height < 1 || work.right - work.left < width {
        return None;
    }
    let left_edge = (paper.left - gap).min(work.right);
    let right_edge = (paper.right + gap).max(work.left);
    let left = if left_edge - width >= work.left {
        left_edge - width
    } else if right_edge + width <= work.right {
        right_edge
    } else {
        return None;
    };
    let top = paper.top.clamp(work.top, work.bottom - height);
    Some(RECT { left, top, right: left + width, bottom: top + height })
}

struct Placement {
    rect: RECT,
    scale: f32,
    right: bool,
}

fn popup_bounds(owner: HWND, window: &Window) -> Option<Placement> {
    if window.is_fullscreen() || window.is_maximized() {
        return None;
    }
    let scale = window.scale_factor();
    unsafe {
        if IsIconic(owner).as_bool() || !IsWindowVisible(owner).as_bool() {
            return None;
        }
        let mut client = RECT::default();
        let mut origin = POINT::default();
        GetClientRect(owner, &mut client).ok()?;
        ClientToScreen(owner, &mut origin).ok().ok()?;
        let paper = RECT { left: origin.x, top: origin.y, right: origin.x + client.right, bottom: origin.y + client.bottom };
        let main_monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
        let main_work = monitor_work(main_monitor)?;
        let gap = (GAP * scale).round() as i32;
        let place = |work, scale: f32| {
            let width = (thumbnail_strip::WIDTH * scale).round() as i32;
            let rect = beside(paper, work, width, gap)?;
            Some(Placement { rect, scale, right: rect.left >= paper.right })
        };
        if let Some(bounds) = place(main_work, scale) {
            return Some(bounds);
        }
        // A snapped window can have another monitor on either side. Measure the
        // strip at that monitor's DPI and keep the whole strip on one display.
        for x in [paper.left.min(main_work.left) - 1, paper.right.max(main_work.right)] {
            let other = MonitorFromPoint(POINT { x, y: origin.y + client.bottom / 2 }, MONITOR_DEFAULTTONULL);
            if other.is_invalid() || other == main_monitor { continue; }
            let (mut dpi_x, mut dpi_y) = (96, 96);
            if let Some(work) = monitor_work(other)
                && GetDpiForMonitor(other, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok()
                && let Some(bounds) = place(work, dpi_x as f32 / 96.0)
            {
                return Some(bounds);
            }
        }
        None
    }
}

pub(super) struct FlyoutSession {
    bounds: Cell<RECT>,
    right: Cell<bool>,
    opaque: bool,
    placed: Cell<RECT>,
    moving: Cell<bool>,
    hwnd: Cell<Option<HWND>>,
    window: Cell<Option<WindowHandle<Flyout>>>,
    page: Cell<usize>,
    progress: Cell<u8>,
    failed: Cell<bool>,
}

impl FlyoutSession {
    fn follow(self: &Rc<Self>, owner: HWND, bounds: RECT, cx: &App) {
        self.bounds.set(bounds);
        if self.hwnd.get().is_none() || self.placed.get() == bounds || self.moving.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        // Run outside GPUI's window/entity borrow. SetWindowPos can synchronously deliver
        // WM_SIZE and WM_MOVE, which need to update the popup's own GPUI window.
        cx.foreground_executor()
            .spawn(async move {
                let Some(state) = weak.upgrade() else { return };
                state.moving.set(false);
                let Some(hwnd) = state.hwnd.get() else { return };
                let r = state.bounds.get();
                unsafe {
                    if GetWindow(hwnd, GW_OWNER).ok() != Some(owner) {
                        return;
                    }
                    // WM_DPICHANGED can apply its suggested outer bounds inside the first move.
                    // Once GPUI has adopted the destination DPI, its exact client rectangle wins.
                    for _ in 0..2 {
                        if SetWindowPos(
                            hwnd,
                            None,
                            r.left,
                            r.top,
                            r.right - r.left,
                            r.bottom - r.top,
                            SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOZORDER,
                        )
                        .is_err()
                        {
                            break;
                        }
                        let mut actual = RECT::default();
                        if GetWindowRect(hwnd, &mut actual).is_err() {
                            break;
                        }
                        state.placed.set(actual);
                        if actual == r {
                            break;
                        }
                    }
                }
            })
            .detach();
    }
}

struct Flyout {
    reader: WeakEntity<Reader>,
    session: Weak<FlyoutSession>,
    _owner_release: gpui::Subscription,
}

impl Flyout {
    fn new(reader: &gpui::Entity<Reader>, state: &Rc<FlyoutSession>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        state.hwnd.set(backdrop::hwnd(window));
        if let Some(hwnd) = state.hwnd.get() {
            // Only the individual sheets cast shadows. DWM must not decorate the transparent
            // rectangle that hosts them, even on an acrylic or dark-themed desktop.
            unsafe {
                let policy = DWMNCRP_DISABLED;
                let _ = DwmSetWindowAttribute(hwnd, DWMWA_NCRENDERING_POLICY,
                    &policy as *const _ as *const _, std::mem::size_of_val(&policy) as u32);
                let backdrop = DWMSBT_NONE;
                let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE,
                    &backdrop as *const _ as *const _, std::mem::size_of_val(&backdrop) as u32);
            }
        }
        let owner_release = cx.observe_release_in(reader, window, |_, _, w, _| w.remove_window());
        cx.on_release(Self::closed).detach();
        Self { reader: reader.downgrade(), session: Rc::downgrade(state), _owner_release: owner_release }
    }

    fn closed(&mut self, cx: &mut App) {
        let Some(state) = self.session.upgrade() else { return };
        state.hwnd.set(None);
        let _ = self.reader.update(cx, |r, cx| {
            if r.flyout.as_ref().is_some_and(|s| Rc::ptr_eq(s, &state)) {
                r.flyout = None;
                r.hide_side();
                cx.notify();
            }
        });
    }
}

impl Render for Flyout {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let scale = window.scale_factor();
        let viewport = window.viewport_size();
        let hovered = window.is_window_hovered();
        let panel = self.reader.upgrade().and_then(|reader| {
            let session = self.session.upgrade()?;
            reader.update(cx, |r, cx| {
                if !r.sidebar_pref().enabled || !r.flyout.as_ref().is_some_and(|s| Rc::ptr_eq(s, &session)) {
                    return None;
                }
                // Window-level leave still fires when the pointer goes straight from a list row
                // onto the document, without crossing an empty pixel inside this window.
                if hovered != r.t.side.hovered {
                    r.side_hover(hovered, cx);
                }
                let theme = r.theme();
                theme.use_for_icons();
                let strip = r.thumbnail_strip(&theme, scale, (viewport.width.into(), viewport.height.into()), true, cx);
                let bg = if session.opaque { theme.bg } else { with_alpha(theme.pill, 0.96) };
                Some(div().relative().size_full().bg(bg)
                    .rounded(px(theme::tokens::radius::WINDOW)).border_1().border_color(theme.stroke2)
                    .opacity(r.t.side.t).child(strip).into_any_element())
            })
        });
        div().id("flyout").relative().size_full().font_family(UI_FONT).text_size(px(13.0)).children(panel)
    }
}

impl Reader {
    pub(super) fn flown_out(&self) -> bool {
        self.flyout.as_ref().is_some_and(|s| !s.failed.get())
    }

    pub(super) fn flyout_right(&self) -> bool {
        self.flyout.as_ref().is_some_and(|s| !s.failed.get() && s.right.get())
    }

    pub(super) fn outside_strip_fits(&self, window: &Window) -> bool {
        popup_bounds(HWND(self.hwnd as *mut _), window).is_some()
    }

    /// Left is always the discovery edge. If the strip opens on the right,
    /// admit that edge too. Never occlude a page in response to hover alone.
    pub(super) fn strip_edge(&self, window: &Window, x: f32) -> bool {
        let left = x >= self.left && x < self.left + 16.;
        let right = x >= self.win.0 - 16. && x < self.win.0;
        if !left && !right { return false; }
        if let Some(state) = &self.flyout {
            return !state.failed.get() && (left || state.right.get());
        }
        popup_bounds(HWND(self.hwnd as *mut _), window).is_some_and(|p| left || p.right)
    }

    pub(super) fn sync_flyout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let owner = HWND(self.hwnd as *mut _);
        let want = self.sidebar_pref().enabled && !self.sidebar_docked() && self.t.side.t > 0.0
            && (self.t.doc.is_some() || self.t.photo.is_some()) && !self.clean_controls_blocked();
        let Some(Placement { mut rect, scale, right }) = want.then(|| popup_bounds(owner, window)).flatten() else {
            if let Some(state) = self.flyout.take() {
                if self.t.side.hovered {
                    self.t.side.hovered = false;
                    if want && !self.t.side.held && self.t.side.target > 0.0 {
                        self.poke_side(cx);
                    }
                }
                if let Some(handle) = state.window.get() {
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, w, _| w.remove_window());
                    });
                }
            }
            return;
        };
        let available = rect.bottom - rect.top;
        let (top, height) = self.strip_vertical((rect.right - rect.left) as f32 / scale, available as f32 / scale);
        rect.top += (top * scale).round() as i32;
        rect.bottom = rect.top + (height * scale).round().clamp(1.0, available as f32) as i32;

        let page = self.t.photo.as_ref().map_or_else(|| self.current_page(), |p| p.index);
        let progress = (self.t.side.t * 255.0).round() as u8;
        if let Some(state) = &self.flyout {
            state.right.set(right);
            state.follow(owner, rect, cx);
            // GPUI tracks Reader notifications for thumbnail arrivals, theme and tab changes.
            // Animation frames on the main window do not notify the auxiliary window.
            let page_changed = state.page.replace(page) != page;
            let opacity_changed = state.progress.replace(progress) != progress;
            if (page_changed || opacity_changed) && let Some(handle) = state.window.get()
            {
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, w, _| w.refresh());
                });
            }
            return;
        }
        let state = Rc::new(FlyoutSession {
            bounds: Cell::new(rect),
            right: Cell::new(right),
            // Without DirectComposition the swap chain ignores alpha. Use a
            // solid themed panel outside the document rather than a black box.
            opaque: unsafe { GetWindowLongPtrW(owner, GWL_EXSTYLE) } & WS_EX_NOREDIRECTIONBITMAP.0 as isize == 0,
            placed: Cell::new(rect),
            moving: Cell::new(false),
            hwnd: Cell::new(None),
            window: Cell::new(None),
            page: Cell::new(page),
            progress: Cell::new(progress),
            failed: Cell::new(false),
        });
        let pending = Rc::downgrade(&state);
        self.flyout = Some(state);
        let parent = WindowHandle::<Reader>::new(window.window_handle().window_id());
        cx.defer(move |cx| {
            let (Some(state), Ok(reader)) = (pending.upgrade(), parent.entity(cx)) else { return };
            if !reader.read(cx).sidebar_pref().enabled || reader.read(cx).sidebar_docked() { return; }
            let Some(native_owner) = NonZeroIsize::new(owner.0 as isize) else { return };
            let r = state.bounds.get();
            let bounds = Bounds::new(
                point(DevicePixels(r.left), DevicePixels(r.top)),
                size(DevicePixels(r.right - r.left), DevicePixels(r.bottom - r.top)),
            );
            let options = WindowOptions {
                windows_owned_popup: Some(WindowsOwnedPopup { owner: native_owner, bounds }),
                kind: WindowKind::PopUp,
                focus: false,
                show: true,
                titlebar: None,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                window_background: if state.opaque {
                    gpui::WindowBackgroundAppearance::Opaque
                } else {
                    gpui::WindowBackgroundAppearance::Transparent
                },
                ..Default::default()
            };
            let result = cx.open_window(options, |w, cx| cx.new(|cx| Flyout::new(&reader, &state, w, cx)));
            match result {
                Ok(handle) => {
                    state.placed.set(r);
                    state.window.set(Some(handle));
                }
                Err(_) => {
                    // Keep the inline list usable until the panel is next opened.
                    state.failed.set(true);
                    reader.update(cx, |_, cx| cx.notify());
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_fit_includes_the_gap_and_left_wins_ties() {
        let work = RECT { left: -1000, top: 24, right: 0, bottom: 900 };
        let paper = RECT { left: -872, top: 24, right: -128, bottom: 800 };
        assert_eq!(beside(paper, work, 124, 4).unwrap().left, -1000);
        let shifted = RECT { left: -873, ..paper };
        assert_eq!(beside(shifted, work, 124, 4).unwrap().left, -124);
        assert!(beside(RECT { right: -127, ..shifted }, work, 124, 4).is_none());
        assert!(beside(work, work, 124, 4).is_none());
        assert!(beside(paper, work, 186, 6).is_none());
    }

    #[test]
    fn panel_uses_monitor_work_area_and_never_overlaps_the_paper() {
        let paper = RECT { left: 30, top: -80, right: 630, bottom: 740 };
        let right = RECT { left: 0, top: 0, right: 1600, bottom: 850 };
        let left = RECT { left: -1920, top: 0, right: 0, bottom: 700 };
        assert_eq!(beside(paper, right, 210, 10), Some(RECT { left: 640, top: 0, right: 850, bottom: 820 }));
        assert_eq!(beside(paper, left, 168, 10), Some(RECT { left: -168, top: 0, right: 0, bottom: 700 }));
        let moved = RECT { left: 400, top: 570, right: 1000, bottom: 1000 };
        assert_eq!(beside(moved, right, 210, 10), Some(RECT { left: 180, top: 420, right: 390, bottom: 850 }));
    }
}
