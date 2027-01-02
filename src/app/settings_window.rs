//! Hit-test the point Windows asked about, even before the first mouse move.
//! GPUI knows each control's actual bounds after layout, scrolling and clipping.
//! All remaining client pixels belong to the native caption, including the logo.
use super::*;
use crate::one_app::snap;
use gpui::DevicePixels;
use std::cell::RefCell;
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::ScreenToClient,
    UI::{
        HiDpi::GetDpiForWindow,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const SUBCLASS: usize = 0x534c53;
#[derive(Default)]
struct Panel {
    controls: RefCell<Vec<Bounds<DevicePixels>>>,
    snap: snap::Snap,
}

thread_local! {
    // Never reach back into a borrowed GPUI entity during a Windows callback.
    static WINDOWS: RefCell<HashMap<isize, Rc<Panel>>> = RefCell::default();
}

pub(super) struct Surface(Rc<Panel>);

impl Surface {
    pub(super) fn install(window: &Window) -> Self {
        let panel = Rc::new(Panel::default());
        if let Some(hwnd) = backdrop::hwnd(window)
            && unsafe { SetWindowSubclass(hwnd, Some(caption), SUBCLASS, 0) }.as_bool()
        {
            snap::mark(hwnd);
            WINDOWS.with_borrow_mut(|map| map.insert(hwnd.0 as isize, panel.clone()));
        }
        Self(panel)
    }

    pub(super) fn begin(&self) {
        self.0.controls.borrow_mut().clear();
    }

    pub(super) fn control(&self, d: Stateful<Div>) -> Stateful<Div> {
        let panel = self.0.clone();
        d.child(canvas(move |bounds, w, _| {
            let clip = w.content_mask().bounds;
            if bounds.intersects(&clip) {
                panel.controls.borrow_mut().push(bounds.intersect(&clip).to_device_pixels(w.scale_factor()));
            }
        }, |_, _, _, _| {}).absolute().inset_0())
    }
}

fn hit(p: POINT, r: RECT, edge: i32, controls: &[Bounds<DevicePixels>]) -> u32 {
    let (x, y) = (p.x, p.y);
    if edge > 0 {
        let (left, right) = (x < edge, x >= r.right - edge);
        if y < edge {
            return if left { HTTOPLEFT } else if right { HTTOPRIGHT } else { HTTOP };
        }
        if y >= r.bottom - edge {
            return if left { HTBOTTOMLEFT } else if right { HTBOTTOMRIGHT } else { HTBOTTOM };
        }
        if left { return HTLEFT; }
        if right { return HTRIGHT; }
    }
    if controls.iter().any(|b| b.contains(&point(DevicePixels(x), DevicePixels(y)))) { HTCLIENT } else { HTCAPTION }
}

unsafe extern "system" fn caption(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            let mut r = RECT::default();
            let mut p = POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
            if unsafe { ScreenToClient(hwnd, &mut p).as_bool() && GetClientRect(hwnd, &mut r).is_ok() }
                && (0..r.right).contains(&p.x) && (0..r.bottom).contains(&p.y)
            {
                let edge = if unsafe { IsZoomed(hwnd) }.as_bool() { 0 } else {
                    ((unsafe { GetDpiForWindow(hwnd) } * 5 + 48) / 96) as i32
                };
                if let Some(code) = WINDOWS.with_borrow(|map| {
                    map.get(&(hwnd.0 as isize)).map(|panel| hit(p, r, edge, &panel.controls.borrow()))
                }) {
                    return LRESULT(code as isize);
                }
            }
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK
            if w.0 as u32 == HTCAPTION || (HTLEFT..=HTBOTTOMRIGHT).contains(&(w.0 as u32)) =>
        {
            // Enter the system move/size loop directly, outside a GPUI mouse callback.
            return unsafe { DefWindowProcW(hwnd, msg, w, l) };
        }
        WM_ENTERSIZEMOVE | WM_EXITSIZEMOVE | WM_MOVING | WM_SIZING | WM_GETMINMAXINFO => {
            if let Some(panel) = WINDOWS.with_borrow(|map| map.get(&(hwnd.0 as isize)).cloned()) {
                match msg {
                    WM_ENTERSIZEMOVE => panel.snap.start(hwnd),
                    WM_EXITSIZEMOVE => panel.snap.end(),
                    _ => return unsafe { panel.snap.adjust(hwnd, msg, w, l) },
                }
            }
        }
        WM_NCDESTROY => {
            snap::unmark(hwnd);
            WINDOWS.with_borrow_mut(|map| map.remove(&(hwnd.0 as isize)));
            unsafe { let _ = RemoveWindowSubclass(hwnd, Some(caption), SUBCLASS); }
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_body_and_gaps_move_but_controls_and_edges_keep_their_jobs() {
        let r = RECT { right: 1200, bottom: 900, ..Default::default() };
        let b = Bounds::new(point(px(500.), px(100.)), size(px(100.), px(30.))).to_device_pixels(1.5);
        let at = |x, y| hit(POINT { x, y }, r, 8, &[b]);
        assert_eq!(at(48, 48), HTCAPTION);
        assert_eq!(at(600, 600), HTCAPTION);
        assert_eq!(at(749, 160), HTCAPTION);
        assert_eq!(at(760, 160), HTCLIENT);
        assert_eq!(at(4, 4), HTTOPLEFT);
        assert_eq!(at(1199, 840), HTRIGHT);
        assert_eq!(at(500, 898), HTBOTTOM);
        assert_eq!(hit(POINT { x: 2, y: 2 }, r, 0, &[b]), HTCAPTION);
    }
}
