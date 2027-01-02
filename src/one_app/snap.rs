//! Hold only a snapshot of visible Skyleaf sheets for the duration of a native
//! move/size loop. Match *client* edges with zero gap on both screens and peers.
//! Windows still owns capture, Snap Layouts, the Aero Snap preview and placement.
use super::*;
use windows::Win32::{
    Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
    UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
};

fn client(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    let mut p = POINT::default();
    unsafe {
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
            return None;
        }
        GetClientRect(h, &mut r).ok()?;
        ClientToScreen(h, &mut p).ok().ok()?;
    }
    Some(rect(p.x, p.y, r.right, r.bottom))
}

#[derive(Default)]
pub(crate) struct Snap {
    neighbours: RefCell<Vec<RECT>>,
    minimum: Cell<POINT>,
    from_zone: Cell<bool>,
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
            // WS_VISIBLE alone includes windows on other virtual desktops.
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size_of::<u32>() as u32);
            if cloaked == 0 {
                g.found.push(r);
            }
        }
    }
    windows::core::BOOL(1)
}

pub(crate) fn mark(hwnd: HWND) {
    unsafe {
        let _ = SetPropW(hwnd, SHEET, Some(HANDLE(hwnd.0)));
    }
}

pub(crate) fn unmark(hwnd: HWND) {
    unsafe {
        let _ = RemovePropW(hwnd, SHEET);
    }
}

impl Snap {
    pub(crate) fn start(&self, owner: HWND) {
        self.from_zone
            .set(crate::app::arranged(owner) || unsafe { IsZoomed(owner) }.as_bool());
        let mut g = Gather {
            owner,
            found: Vec::new(),
        };
        unsafe {
            let _ = EnumWindows(Some(gather), LPARAM((&raw mut g) as isize));
        }
        self.neighbours.replace(g.found);
    }

    pub(crate) fn end(&self) {
        self.neighbours.take();
        self.from_zone.set(false);
    }

    // Pass the original subclass arguments exactly once. In particular a note
    // must see WM_SIZING for its manual-size history. PaperWindow may already
    // have constrained and snapped the drag, depending on subclass order.
    pub(crate) unsafe fn adjust(&self, owner: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        let result = unsafe { DefSubclassProc(owner, msg, w, l) };
        if l.0 == 0 {
            return result;
        }
        if msg == WM_GETMINMAXINFO {
            self.minimum
                .set(unsafe { (*(l.0 as *const MINMAXINFO)).ptMinTrackSize });
            return result;
        }
        let edge = match msg {
            WM_SIZING if result.0 == 0 && !self.from_zone.get() => w.0 as u32,
            WM_MOVING => 0,
            _ => return result,
        };
        if !enabled(owner) {
            return result;
        }
        let mut native = RECT::default();
        if unsafe { GetWindowRect(owner, &mut native) }.is_err() {
            return result;
        }
        let Some(c) = client(owner) else { return result };
        let mut r = unsafe { *(l.0 as *const RECT) };
        let p = RECT {
            left: r.left + c.left - native.left,
            top: r.top + c.top - native.top,
            right: r.right + c.right - native.right,
            bottom: r.bottom + c.bottom - native.bottom,
        };
        // Use the proposed rectangle. On a monitor crossing the HWND may
        // still be on the old monitor, even one with a different DPI.
        let monitor = unsafe { MonitorFromRect(&p, MONITOR_DEFAULTTONEAREST) };
        let mut m = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !unsafe { GetMonitorInfoW(monitor, &mut m) }.as_bool() {
            return result;
        }
        let (mut dpi, mut y) = (0, 0);
        if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut y) }.is_err() {
            dpi = unsafe { GetDpiForWindow(owner) };
        }
        let delta = offset(p, &self.neighbours.borrow(), m.rcWork, edge, radius(dpi));
        apply(&mut r, edge, delta, self.minimum.get());
        unsafe {
            *(l.0 as *mut RECT) = r;
        }
        LRESULT(1)
    }
}

fn enabled(owner: HWND) -> bool {
    unsafe { GetKeyState(VK_SHIFT.0 as i32) >= 0 && !IsZoomed(owner).as_bool() }
}

fn radius(dpi: u32) -> i32 {
    units(dpi.clamp(96, 768) as i32, 12)
}

// A paper window has one free dimension. Offer a width for its existing
// anchored resize calculation, never stretch the result along a second axis.
pub(crate) fn paper_width(owner: HWND, r: RECT, work: RECT, edge: u32, ratio: f64) -> Option<i32> {
    if !enabled(owner) {
        return None;
    }
    let state = lookup(owner)?;
    let distance = radius(unsafe { GetDpiForWindow(owner) });
    let delta = offset(r, &state.snap.neighbours.borrow(), work, edge, distance);
    projected_width(r, edge, ratio, delta)
}

fn projected_width(r: RECT, edge: u32, ratio: f64, (x, y): (Option<i32>, Option<i32>)) -> Option<i32> {
    let w = r.right - r.left;
    let h = r.bottom - r.top;
    let (left, top, _, _) = edges(edge);
    let horizontal = x.map(|d| if left { w - d } else { w + d });
    // The bottom of a full-height scrolling page is not an aspect-ratio
    // handle. Snapping it backwards could otherwise take hundreds of pixels.
    let vertical = y.filter(|_| (w as f64 * ratio).round() as i32 == h).map(|d| {
        // Several widths can round to the same height on a wide panorama.
        // A vertical edge that is already aligned must not change the width.
        if d == 0 {
            return w;
        }
        let target = if top { h - d } else { h + d };
        (target as f64 / ratio).round() as i32
    });
    horizontal
        .into_iter()
        .chain(vertical)
        .min_by_key(|v| v.abs_diff(w))
        .filter(|v| *v != w)
}

// The Win32 WMSZ* masks, in RECT order. Zero is a move.
pub(crate) fn edges(edge: u32) -> (bool, bool, bool, bool) {
    (
        matches!(edge, 0 | WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT),
        matches!(edge, 0 | WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT),
        matches!(edge, 0 | WMSZ_RIGHT | WMSZ_TOPRIGHT | WMSZ_BOTTOMRIGHT),
        matches!(edge, 0 | WMSZ_BOTTOM | WMSZ_BOTTOMLEFT | WMSZ_BOTTOMRIGHT),
    )
}

fn apply(r: &mut RECT, edge: u32, (x, y): (Option<i32>, Option<i32>), min: POINT) {
    let (left, top, right, bottom) = edges(edge);
    let (x, y) = (x.unwrap_or(0), y.unwrap_or(0));
    let l = r.left + if left { x } else { 0 };
    let t = r.top + if top { y } else { 0 };
    let b = r.bottom + if bottom { y } else { 0 };
    let end = r.right + if right { x } else { 0 };
    if edge == 0 || end - l >= min.x.max(1) {
        r.left = l;
        r.right = end;
    }
    if edge == 0 || b - t >= min.y.max(1) {
        r.top = t;
        r.bottom = b;
    }
}

// Edge 0 means a move: both ends translate by one delta. For a resize
// the fixed side must not compete (e.g. two top-aligned notes growing down).
fn offset(r: RECT, others: &[RECT], work: RECT, edge: u32, limit: i32) -> (Option<i32>, Option<i32>) {
    let (left, top, right, bottom) = edges(edge);
    let (mut x, mut y) = (None, None);
    let improve = |best: &mut Option<i32>, active: bool, d: i32| {
        if active && d.abs() <= limit && best.is_none_or(|b| d.abs() < b.abs()) {
            *best = Some(d);
        }
    };
    improve(&mut x, left, work.left - r.left);
    improve(&mut x, right, work.right - r.right);
    improve(&mut y, top, work.top - r.top);
    improve(&mut y, bottom, work.bottom - r.bottom);
    for t in others {
        let horizontal = (t.right - r.left, t.left - r.right);
        let vertical = (t.bottom - r.top, t.top - r.bottom);
        if r.bottom >= t.top - limit && r.top <= t.bottom + limit {
            improve(&mut x, left, horizontal.0);
            improve(&mut x, right, horizontal.1);
            if horizontal.0.abs().min(horizontal.1.abs()) <= limit {
                improve(&mut y, top, t.top - r.top);
                improve(&mut y, bottom, t.bottom - r.bottom);
            }
        }
        if r.right >= t.left - limit && r.left <= t.right + limit {
            improve(&mut y, top, vertical.0);
            improve(&mut y, bottom, vertical.1);
            if vertical.0.abs().min(vertical.1.abs()) <= limit {
                improve(&mut x, left, t.left - r.left);
                improve(&mut x, right, t.right - r.right);
            }
        }
    }
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: RECT = RECT {
        left: -1920,
        top: -900,
        right: 0,
        bottom: 800,
    };

    fn drag(mut r: RECT, others: &[RECT], edge: u32, dpi: u32) -> RECT {
        let delta = offset(r, others, WORK, edge, radius(dpi));
        apply(&mut r, edge, delta, POINT::default());
        r
    }

    #[test]
    fn moving_snaps_only_to_near_neighbours_and_releases() {
        let peer = [rect(-800, 100, 400, 600)];
        let move_to = |x, y| drag(rect(x, y, 600, 300), &peer, 0, 96);
        assert_eq!(move_to(-393, 109), rect(-400, 100, 600, 300));
        assert_eq!(move_to(-388, 302), rect(-400, 302, 600, 300));
        assert_eq!(move_to(-387, 302), rect(-387, 302, 600, 300));
        assert_eq!(move_to(-395, 850), rect(-395, 850, 600, 300));
        assert_eq!(move_to(-805, 699), rect(-800, 700, 600, 300));
    }

    #[test]
    fn all_four_work_corners_without_peers_across_dpi() {
        for (dpi, band) in [(96, 12), (120, 15), (144, 18), (192, 24)] {
            for (x, dx) in [(WORK.left, band), (WORK.right - 510, -band)] {
                for (y, dy) in [(WORK.top, band), (WORK.bottom - 330, -band)] {
                    let proposed = rect(x + dx, y + dy, 510, 330);
                    assert_eq!(drag(proposed, &[], 0, dpi), rect(x, y, 510, 330));
                    let escaped = rect(x + dx + dx.signum(), y + dy + dy.signum(), 510, 330);
                    assert_eq!(drag(escaped, &[], 0, dpi), escaped);
                }
            }
        }
    }

    #[test]
    fn sizing_moves_only_the_grabbed_edges() {
        let r = RECT {
            left: -1913,
            top: -892,
            right: -6,
            bottom: 795,
        };
        for (edge, expected) in [
            (WMSZ_LEFT, RECT { left: WORK.left, ..r }),
            (WMSZ_RIGHT, RECT { right: WORK.right, ..r }),
            (WMSZ_TOP, RECT { top: WORK.top, ..r }),
            (
                WMSZ_BOTTOM,
                RECT {
                    bottom: WORK.bottom,
                    ..r
                },
            ),
            (
                WMSZ_TOPLEFT,
                RECT {
                    left: WORK.left,
                    top: WORK.top,
                    ..r
                },
            ),
            (
                WMSZ_TOPRIGHT,
                RECT {
                    right: WORK.right,
                    top: WORK.top,
                    ..r
                },
            ),
            (
                WMSZ_BOTTOMLEFT,
                RECT {
                    left: WORK.left,
                    bottom: WORK.bottom,
                    ..r
                },
            ),
            (
                WMSZ_BOTTOMRIGHT,
                RECT {
                    right: WORK.right,
                    bottom: WORK.bottom,
                    ..r
                },
            ),
        ] {
            assert_eq!(drag(r, &[], edge, 96), expected);
        }
    }

    #[test]
    fn aligned_opposite_edge_does_not_mask_side_by_side_or_stacked_sizing() {
        let peer = [rect(-1100, -300, 440, 400)];
        let side = rect(-660, -300, 370, 391);
        assert_eq!(drag(side, &peer, WMSZ_BOTTOM, 96), RECT { bottom: 100, ..side });
        let below = rect(-1100, 100, 452, 350);
        assert_eq!(drag(below, &peer, WMSZ_RIGHT, 96), RECT { right: -660, ..below });
        let corner = rect(-645, 111, 370, 300);
        assert_eq!(
            drag(corner, &peer, WMSZ_TOPLEFT, 144),
            RECT {
                left: -660,
                top: 100,
                ..corner
            }
        );
        assert_eq!(drag(corner, &peer, WMSZ_TOPLEFT, 96), corner);
    }

    #[test]
    fn native_insets_and_minimum_track_size_survive_a_corner_drag() {
        let mut native = rect(-842, 90, 542, 620);
        let visible = rect(-832, 90, 522, 610);
        let peers = [rect(-300, 90, 200, 598)];
        let delta = offset(visible, &peers, WORK, WMSZ_BOTTOMRIGHT, radius(96));
        assert_eq!(delta, (Some(10), Some(-12)));
        apply(&mut native, WMSZ_BOTTOMRIGHT, delta, POINT { x: 530, y: 615 });
        assert_eq!(native.right - 10, peers[0].left);
        assert_eq!(native.bottom, 710);
    }

    #[test]
    fn aspect_projection_chooses_one_target_and_ignores_a_capped_page() {
        let r = rect(-1400, -400, 480, 300);
        assert_eq!(projected_width(r, WMSZ_TOP, 0.625, (None, Some(-10))), Some(496));
        assert_eq!(projected_width(r, WMSZ_TOPLEFT, 0.625, (Some(5), Some(-10))), Some(475));
        assert_eq!(projected_width(r, WMSZ_BOTTOM, 1.4, (None, Some(7))), None);
        let wide = rect(-1400, -400, 1124, 112);
        assert_eq!(projected_width(wide, WMSZ_BOTTOM, 0.1, (None, Some(0))), None);
        assert_eq!(
            projected_width(r, WMSZ_BOTTOMRIGHT, 1.4, (Some(-5), Some(0))),
            Some(475)
        );
    }
}
