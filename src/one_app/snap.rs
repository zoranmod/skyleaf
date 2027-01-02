//! Magnetism uses visible sheet edges, independent of each engine's native
//! non-client borders. One pass over the desktop at the start of a move only.
use super::*;

fn client(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    let mut p = POINT::default();
    unsafe {
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
            return None;
        }
        GetClientRect(h, &mut r).ok()?;
        if !ClientToScreen(h, &mut p).as_bool() {
            return None;
        }
    }
    Some(rect(p.x, p.y, r.right, r.bottom))
}

struct Gather {
    owner: HWND,
    found: Vec<RECT>,
}
unsafe extern "system" fn gather(h: HWND, l: LPARAM) -> windows::core::BOOL {
    unsafe {
        let g = &mut *(l.0 as *mut Gather);
        if h != g.owner
            && GetPropW(h, SHEET).0 == h.0
            && let Some(r) = client(h)
        {
            g.found.push(r);
        }
    }
    windows::core::BOOL(1)
}

impl State {
    pub(super) fn start_move(&self) {
        let mut g = Gather {
            owner: self.owner,
            found: Vec::new(),
        };
        unsafe {
            let _ = EnumWindows(Some(gather), LPARAM((&mut g as *mut Gather) as isize));
        }
        self.neighbours.replace(g.found);
    }
    pub(super) fn moving(&self, proposed: &mut RECT) {
        unsafe {
            if self.neighbours.borrow().is_empty()
                || IsZoomed(self.owner).as_bool()
                || GetKeyState(VK_SHIFT.0 as i32) < 0
            {
                return;
            }
            let mut native = RECT::default();
            if GetWindowRect(self.owner, &mut native).is_err() {
                return;
            }
            let Some(client) = client(self.owner) else { return };
            let p = RECT {
                left: proposed.left + client.left - native.left,
                top: proposed.top + client.top - native.top,
                right: proposed.right + client.right - native.right,
                bottom: proposed.bottom + client.bottom - native.bottom,
            };
            let gap = self.px(12);
            let (x, y) = offset(p, &self.neighbours.borrow(), gap);
            proposed.left += x;
            proposed.right += x;
            proposed.top += y;
            proposed.bottom += y;
        }
    }
}

fn offset(r: RECT, others: &[RECT], gap: i32) -> (i32, i32) {
    let (mut x, mut y) = (gap + 1, gap + 1);
    let improve = |current: &mut i32, deltas: [i32; 2]| {
        for d in deltas {
            if d.abs() < current.abs() {
                *current = d
            }
        }
    };
    for t in others {
        let side = [t.left - r.right, t.right - r.left];
        let end = [t.top - r.bottom, t.bottom - r.top];
        if r.bottom >= t.top - gap && r.top <= t.bottom + gap {
            improve(&mut x, side);
            if side.iter().any(|d| d.abs() <= gap) {
                improve(&mut y, [t.top - r.top, t.bottom - r.bottom]);
            }
        }
        if r.right >= t.left - gap && r.left <= t.right + gap {
            improve(&mut y, end);
            if end.iter().any(|d| d.abs() <= gap) {
                improve(&mut x, [t.left - r.left, t.right - r.right]);
            }
        }
    }
    let bounded = |d: i32| if d.abs() <= gap { d } else { 0 };
    (bounded(x), bounded(y))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catch_only_neighbours_and_align_visible_edges() {
        let peer = [rect(-800, 100, 400, 600)];
        assert_eq!(offset(rect(-393, 109, 600, 300), &peer, 12), (-7, -9));
        assert_eq!(offset(rect(-388, 302, 600, 300), &peer, 12), (-12, 0));
        assert_eq!(offset(rect(-387, 302, 600, 300), &peer, 12), (0, 0));
        assert_eq!(offset(rect(-395, 850, 600, 300), &peer, 12), (0, 0));
        assert_eq!(offset(rect(-805, 699, 600, 300), &peer, 12), (5, 1));
    }
}
