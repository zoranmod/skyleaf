//! Window opacity and pinning are independent. Never change Z-order to fade.
use super::*;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, HWND_NOTOPMOST, HWND_TOPMOST, LWA_ALPHA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, WS_EX_LAYERED, WS_EX_TOPMOST,
};

/// A fixed square and half-diameter radius keep the thumb circular at any DPI.
/// The surrounding track owns the larger pointer target, including the endpoints.
pub(super) fn slider_knob(x: f32, y: f32, t: &Theme) -> Div {
    const R: f32 = 8.;
    div()
        .absolute()
        .left(px(x - R))
        .top(px(y - R))
        .size(px(R * 2.))
        .rounded(px(R))
        .bg(gpui::white())
        .border_1()
        .border_color(t.border_strong)
}

impl Reader {
    pub(super) fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        let hwnd = HWND(self.hwnd as *mut _);
        if hwnd.0.is_null() { return; }
        let is_pinned = || unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as isize != 0 };
        let target = !is_pinned();
        let order = if target { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let result = unsafe { SetWindowPos(hwnd, Some(order), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        self.pinned = is_pinned();
        if result.is_err() || self.pinned != target {
            let state = if self.pinned { "Pinned on top" } else { "Unpinned" };
            self.show_toast(format!("{state}. Windows couldn’t change the pin. Try again."), cx);
        }
        self.reveal_chrome();
        cx.notify();
    }

    /// Restore an opaque reader's original style only if we added the layer.
    pub(super) fn set_alpha(&mut self, a: u8) {
        if a == self.alpha || self.hwnd == 0 {
            return;
        }
        let hwnd = HWND(self.hwnd as *mut _);
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if ex & WS_EX_LAYERED.0 as isize == 0 {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED.0 as isize);
                if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_LAYERED.0 as isize == 0 {
                    return;
                }
                self.owns_layer = true;
            }
            if SetLayeredWindowAttributes(hwnd, windows::Win32::Foundation::COLORREF(0), a, LWA_ALPHA).is_ok() {
                self.alpha = a;
            }
        }
    }

    pub(super) fn release_alpha(&mut self) {
        self.set_alpha(255);
        if self.owns_layer && self.hwnd != 0 {
            let hwnd = HWND(self.hwnd as *mut _);
            unsafe {
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED.0 as isize));
                if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_LAYERED.0 as isize == 0 {
                    self.owns_layer = false;
                    self.alpha = 255;
                }
            }
        }
    }
}
