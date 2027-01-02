//! Native caption and resize handling must work before the first pointer
//! movement. Only actionable, visible controls take clicks from the caption.
use super::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;

fn point(l: LPARAM) -> POINT {
    POINT {
        x: l.0 as i16 as i32,
        y: (l.0 >> 16) as i16 as i32,
    }
}
fn track_leave(h: HWND, nc: bool) {
    let mut t = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: if nc { TME_LEAVE | TME_NONCLIENT } else { TME_LEAVE },
        hwndTrack: h,
        ..Default::default()
    };
    unsafe {
        let _ = TrackMouseEvent(&mut t);
    }
}

impl Rails {
    pub(crate) fn over_button(&self, point: POINT) -> bool {
        matches!(self.0.locate(point), Some((_, _, _, Some(_))))
    }

    pub fn editor_motion(&self, child: HWND, l: LPARAM, w: WPARAM) {
        if w.0 & 3 != 0 {
            return;
        }
        let mut p = point(l);
        unsafe {
            let _ = MapWindowPoints(Some(child), Some(self.0.owner), std::slice::from_mut(&mut p));
        }
        self.0.motion(child, p, false);
        self.0.highlight(None);
    }
    pub fn leave(&self) {
        self.0.leave();
    }
}

impl State {
    fn motion(&self, h: HWND, p: POINT, nc: bool) {
        if !self.active.get() || self.sizing.get() || self.popup.get() {
            return;
        }
        track_leave(h, nc);
        self.stop(WAIT);
        // A paint after typing can produce another move at the old coordinate.
        if self.last.replace(Some(p)) != Some(p) || self.interactive() {
            self.show();
        }
    }
    fn leave(&self) {
        self.last.take();
        if self.interactive() && self.down.get().is_none() {
            self.highlight(None);
            // Moving from caption to client or RichEdit also fires LEAVE.
            self.timer(WAIT, 80);
        }
    }
    fn locate(&self, p: POINT) -> Option<(bool, RECT, POINT, Option<Target>)> {
        if !self.interactive() {
            return None;
        }
        let [a, b] = self.layout()?;
        let head = match self.down.get() {
            Some(id) => matches!(id, Leaf | Tab(_) | CloseTab(_) | TabList | New | More | Min | Max | Close),
            None if inside(a, p) => true,
            None if self.footer.get() && inside(b, p) => false,
            _ => return None,
        };
        let row = if head { a } else { b };
        let local = POINT {
            x: p.x - row.left,
            y: p.y - row.top,
        };
        let r = rect(0, 0, row.right - row.left, row.bottom - row.top);
        Some((head, r, local, self.hit(head, r, local)))
    }
    fn zone(&self, p: POINT) -> Option<u32> {
        let mut r = RECT::default();
        unsafe {
            GetClientRect(self.owner, &mut r).ok()?;
        }
        if !inside(r, p) {
            return None;
        }
        let edge = if unsafe { IsZoomed(self.owner) }.as_bool() {
            0
        } else {
            self.px(5)
        };
        if let Some(hit) = resize(r, p, edge) {
            return Some(hit);
        }
        if let Some((_, _, _, Some(id))) = self.locate(p) {
            match id {
                Max => return Some(HTMAXBUTTON),
                Title | Position => {}
                _ => return Some(HTCLIENT),
            }
        }
        if p.y < self.px(margin(self.size.get())) {
            return Some(HTCAPTION);
        }
        None
    }
}

fn resize(r: RECT, p: POINT, edge: i32) -> Option<u32> {
    let x = if p.x < edge {
        -1
    } else if p.x >= r.right - edge {
        1
    } else {
        0
    };
    let y = if p.y < edge {
        -1
    } else if p.y >= r.bottom - edge {
        1
    } else {
        0
    };
    Some(match (x, y) {
        (-1, -1) => HTTOPLEFT,
        (1, -1) => HTTOPRIGHT,
        (-1, 1) => HTBOTTOMLEFT,
        (1, 1) => HTBOTTOMRIGHT,
        (-1, _) => HTLEFT,
        (1, _) => HTRIGHT,
        (_, -1) => HTTOP,
        (_, 1) => HTBOTTOM,
        _ => return None,
    })
}

pub(super) unsafe extern "system" fn track(h: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    unsafe {
        if msg==WM_COPYDATA {
            return crate::ipc::sheets::accept_sheet(h,w,l);
        }
        if msg==WM_ACTIVATE && w.0&65535!=0 {
            crate::ipc::sheets::activated(h);
        } else if msg==WM_NCDESTROY {
            crate::ipc::sheets::unmark(h);
        }
        if !matches!(
            msg,
            WM_NCHITTEST
                | WM_MOUSEMOVE
                | WM_NCMOUSEMOVE
                | WM_MOUSELEAVE
                | WM_NCMOUSELEAVE
                | WM_LBUTTONDOWN
                | WM_LBUTTONDBLCLK
                | WM_LBUTTONUP
                | WM_NCLBUTTONDOWN
                | WM_NCLBUTTONDBLCLK
                | WM_NCLBUTTONUP
                | WM_RBUTTONDOWN
                | WM_RBUTTONUP
                | WM_MBUTTONUP
                | WM_MOUSEWHEEL
                | WM_MOUSEHWHEEL
                | WM_CHAR
                | WM_IME_STARTCOMPOSITION
                | WM_SHOWWINDOW
                | WM_ACTIVATE
                | WM_NCDESTROY
                | WM_TIMER
                | WM_ENTERSIZEMOVE
                | WM_EXITSIZEMOVE
                | WM_MOVING
                | WM_SIZING
                | WM_GETMINMAXINFO
                | WM_SETTINGCHANGE
                | WM_MOUSEACTIVATE
                | WM_CAPTURECHANGED
                | WM_CANCELMODE
        ) || (msg == WM_TIMER && !matches!(w.0, WAIT | HIDE | FADE | HOVER))
        {
            return DefSubclassProc(h, msg, w, l);
        }
        let Some(s) = lookup(h) else {
            return DefSubclassProc(h, msg, w, l);
        };
        if s.active.get() {
            let mut p = point(l);
            let nc = matches!(
                msg,
                WM_NCMOUSEMOVE | WM_NCLBUTTONDOWN | WM_NCLBUTTONUP | WM_NCLBUTTONDBLCLK
            );
            if nc || matches!(msg, WM_NCHITTEST | WM_MOUSEWHEEL) {
                let _ = ScreenToClient(h, &mut p);
            }
            match msg {
                WM_NCHITTEST => {
                    if let Some(hit) = s.zone(p) {
                        return LRESULT(hit as isize);
                    }
                }
                // GPUI would otherwise offer an edge press to the photo/pan handler.
                WM_NCLBUTTONDOWN if (HTLEFT..=HTBOTTOMRIGHT).contains(&(w.0 as u32)) => {
                    return DefWindowProcW(h, msg, w, l);
                }
                WM_NCLBUTTONDBLCLK if w.0 == HTCAPTION as usize => {
                    s.moving_title.take();
                    s.activate(Max);
                    return LRESULT(0);
                }
                WM_NCLBUTTONDOWN if w.0 == HTCAPTION as usize => {
                    let title = matches!(s.locate(p), Some((true, _, _, Some(Title))));
                    s.moving_title.set(title.then_some(point(l)));
                    let place = |r: &mut RECT| GetWindowRect(h, r).is_ok();
                    let (mut before, mut after) = (RECT::default(), RECT::default());
                    let known = place(&mut before) && !s.woken.take();
                    let result = DefWindowProcW(h, msg, w, l);
                    s.moving_title.take();
                    let still = known && IsWindow(Some(h)).as_bool() && place(&mut after) && before == after;
                    if still && !title && !s.viewer.get() && GetAsyncKeyState(VK_LBUTTON.0 as i32) >= 0 {
                        s.send(Command::Text { x: p.x, y: p.y });
                    }
                    return result;
                }
                WM_NCMOUSEMOVE if (HTLEFT..=HTBOTTOMRIGHT).contains(&(w.0 as u32)) => s.leave(),
                WM_MOUSEMOVE | WM_NCMOUSEMOVE if nc || w.0 & 3 == 0 || s.down.get().is_some() => {
                    s.motion(h, p, nc);
                    if let Some((head, r, local, _)) = s.locate(p) {
                        s.pointer(head, msg, local, r, p);
                        if s.down.get().is_some() {
                            return LRESULT(0);
                        }
                    } else if s.interactive() {
                        s.highlight(None);
                    }
                    if nc && w.0 == HTMAXBUTTON as usize {
                        return DefWindowProcW(h, msg, w, l);
                    }
                }
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_NCLBUTTONDOWN | WM_NCLBUTTONUP | WM_MBUTTONUP
                | WM_RBUTTONUP
                    if !nc || w.0 == HTMAXBUTTON as usize =>
                {
                    if let Some((head, r, local, id)) = s.locate(p)
                        && (s.down.get().is_some() || !matches!(id, None | Some(Title | Position)))
                    {
                        s.pointer(head, msg, local, r, p);
                        return LRESULT(0);
                    }
                    if msg == WM_LBUTTONDOWN {
                        s.woken.take();
                        s.interrupt();
                    }
                }
                WM_MOUSEWHEEL if s.tabs.borrow().len() > 1 && matches!(s.locate(p), Some((true, ..))) => {
                    s.wheel_tab((w.0 >> 16) as i16 as i32);
                    return LRESULT(0);
                }
                WM_MOUSELEAVE | WM_NCMOUSELEAVE => s.leave(),
                WM_RBUTTONDOWN if s.locate(p).is_some() => return LRESULT(0),
                WM_RBUTTONDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL | WM_CHAR | WM_IME_STARTCOMPOSITION => s.interrupt(),
                _ => {}
            }
        }
        match msg {
            WM_MOUSEACTIVATE => s.woken.set(GetForegroundWindow() != h),
            WM_CAPTURECHANGED | WM_CANCELMODE => s.cancel_press(),
            WM_SETTINGCHANGE => {
                let enabled = glass_allowed();
                if s.glass_allowed.replace(enabled) != enabled {
                    if s.down.get() == Some(Glass) {
                        s.cancel_press();
                    }
                    if s.focus.get() == Some(Glass) {
                        s.focus.set(Some(Pin));
                    }
                    if s.viewer.get() {
                        let _ = s.tx.try_send(());
                    }
                }
                s.invalidate();
            }
            WM_SHOWWINDOW if w.0 == 0 => s.dismiss(true),
            WM_ACTIVATE if w.0 & 65535 == 0 => s.dismiss(true),
            WM_TIMER => {
                s.tick(w.0);
                return LRESULT(0);
            }
            WM_ENTERSIZEMOVE => {
                s.sizing.set(true);
                s.dismiss(true);
                s.snap.start(h);
            }
            WM_EXITSIZEMOVE => {
                s.sizing.set(false);
                s.snap.end();
                s.moved_title();
            }
            WM_MOVING | WM_SIZING | WM_GETMINMAXINFO => return s.snap.adjust(h, msg, w, l),
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(h, Some(track), ID);
                s.destroy();
            }
            _ => {}
        }
        DefSubclassProc(h, msg, w, l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resize_never_steals_the_title_or_a_maximized_corner() {
        let r = rect(0, 0, 540, 320);
        let hit = |x, y, e| resize(r, POINT { x, y }, e);
        assert_eq!(hit(2, 2, 5), Some(HTTOPLEFT));
        assert_eq!(hit(2, 2, 0), None);
        assert_eq!(hit(25, 5, 5), None);
        assert_eq!(hit(535, 319, 5), Some(HTBOTTOMRIGHT));
        assert_eq!(point(LPARAM(-1)), POINT { x: -1, y: -1 });
    }
}
