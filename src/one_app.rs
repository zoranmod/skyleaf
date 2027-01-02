//! Shared window controls for the GPUI viewer and native Notes. The content HWND is the only source of saved geometry. The
//! two transient owned windows never become the active window, enter the editor's
//! layout, or participate in the owner's per-pixel/whole-window opacity.
use crate::{
    dib::Dib,
    notes::{
        chrome::{Font, fill, label, ring, veil},
        glyph, material,
    },
    theme::{Kind, tokens},
};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::{Rc, Weak},
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::*,
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

mod input;
mod layout;
mod paint;
mod snap;
pub use layout::heights;
use layout::placement;
pub use paint::glass_allowed;

pub const TOP: i32 = 36;
pub const FOOT: i32 = 48;
const BUTTON: i32 = 32;
const GLYPH: i32 = 18;
const SLIDER: i32 = 136;
const GAP: i32 = 8;
const SHOW_MS: u32 = 120;
const HIDE_MS: u32 = 200;
const HOLD_MS: u32 = 1200;
const DWELL: u32 = 350;
pub const MIN_GLASS: u8 = 10;
pub const PIN_KEY: &str = "ctrl-shift-t";
pub const GLASS_KEY: &str = "ctrl-shift-o";
pub const FIT_LABEL: &str = "Fit window to content";
pub const WAKE: u32 = WM_APP + 0x3b2;
const WAIT: usize = 0x53ae;
const HIDE: usize = WAIT + 1;
const FADE: usize = WAIT + 2;
const ID: usize = WAIT + 3;
const HOVER: usize = WAIT + 4;
const FROST: usize = WAIT + 5;
const SHEET: windows::core::PCWSTR = w!("Skyleaf.Sheet.1");

pub fn next_glass(v: u8) -> u8 {
    [100, 75, 50, 25].into_iter().find(|&n| n < v).unwrap_or(100)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Command {
    New,
    Pin,
    Glass(u8),
    More,
    Tab(usize),
    CloseTab(usize),
    MoveTab {
        from: usize,
        owner: isize,
        to: usize,
        x: i32,
        y: i32,
    },
    Page,
    PhotoPrev,
    PhotoNext,
    Fit,
    ZoomOut,
    Actual,
    ZoomIn,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Target {
    Leaf,
    Title,
    Tab(usize),
    CloseTab(usize),
    TabList,
    More,
    Min,
    Max,
    Close,
    PhotoPrev,
    Position,
    Page,
    PhotoNext,
    New,
    Pin,
    Glass,
    Fit,
    ZoomOut,
    Actual,
    ZoomIn,
}
use Target::*;

fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}
fn inside(r: RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
fn units(dpi: i32, n: i32) -> i32 {
    (n * dpi + 48) / 96
}

pub struct Rails(Rc<State>);
struct State {
    owner: HWND,
    windows: Cell<[HWND; 2]>,
    rows: Cell<Option<[RECT; 2]>>,
    backgrounds: RefCell<[Option<Rc<Dib>>; 2]>,
    active: Cell<bool>,
    shown: Cell<bool>,
    explicit: Cell<bool>,
    popup: Cell<bool>,
    title: RefCell<String>,
    tabs: RefCell<Vec<String>>,
    current: Cell<usize>,
    viewer: Cell<bool>,
    position: RefCell<String>,
    pdf: Cell<bool>,
    zoom: Cell<i32>,
    size: Cell<u8>,
    kind: Cell<Kind>,
    pinned: Cell<bool>,
    value: Cell<u8>,
    glass_floor: Cell<u8>,
    show_value: Cell<bool>,
    glass_allowed: Cell<bool>,
    recent_input: Cell<Option<Instant>>,
    hot: Cell<Option<Target>>,
    hover: Cell<Option<(Instant, Option<Target>, u32)>>,
    down: Cell<Option<Target>>,
    press: Cell<POINT>,
    dragging: Cell<bool>,
    moving_title: Cell<Option<POINT>>,
    old_glass: Cell<Option<u8>>,
    focus: Cell<Option<Target>>,
    anchor: Cell<Option<POINT>>,
    opacity: Cell<u8>,
    fade: Cell<Option<(Instant, u8, u8)>>,
    wheel: Cell<i32>,
    neighbours: RefCell<Vec<RECT>>,
    queue: RefCell<VecDeque<Command>>,
    tx: flume::Sender<()>,
    rx: flume::Receiver<()>,
}
// All callbacks stay on the creating GUI thread. No raw state pointer in a
// subclass or GWLP_USERDATA. Release the registry borrow before any Win32 call.
thread_local! { static LIVE:RefCell<Vec<Weak<State>>> = const { RefCell::new(Vec::new()) }; }
fn lookup(h: HWND) -> Option<Rc<State>> {
    if h.0.is_null() {
        return None;
    }
    LIVE.with_borrow(|v| {
        v.iter()
            .filter_map(Weak::upgrade)
            .find(|s| s.owner == h || s.windows.get().contains(&h))
    })
}

impl Rails {
    pub fn new(hwnd: isize) -> Self {
        let owner = HWND(hwnd as *mut _);
        let (tx, rx) = flume::bounded(1);
        let state = Rc::new(State {
            owner,
            windows: Cell::default(),
            active: Cell::new(false),
            shown: Cell::new(false),
            explicit: Cell::new(false),
            title: RefCell::default(),
            position: RefCell::default(),
            rows: Cell::default(),
            backgrounds: RefCell::default(),
            popup: Cell::default(),
            tabs: RefCell::default(),
            current: Cell::default(),
            viewer: Cell::default(),
            pdf: Cell::default(),
            zoom: Cell::new(100),
            size: Cell::new(100),
            kind: Cell::new(Kind::Dark),
            hover: Cell::default(),
            press: Cell::default(),
            dragging: Cell::default(),
            moving_title: Cell::default(),
            old_glass: Cell::default(),
            wheel: Cell::default(),
            neighbours: RefCell::default(),
            pinned: Cell::default(),
            value: Cell::new(100),
            glass_floor: Cell::new(MIN_GLASS),
            show_value: Cell::default(),
            glass_allowed: Cell::new(glass_allowed()),
            recent_input: Cell::default(),
            hot: Cell::default(),
            down: Cell::default(),
            focus: Cell::default(),
            anchor: Cell::default(),
            opacity: Cell::new(0),
            fade: Cell::default(),
            queue: RefCell::default(),
            tx,
            rx,
        });
        LIVE.with_borrow_mut(|v| v.push(Rc::downgrade(&state)));
        unsafe {
            if SetWindowSubclass(owner, Some(track), ID, 0).as_bool() {
                let _ = SetPropW(owner, SHEET, Some(HANDLE(owner.0)));
            }
        }
        Self(state)
    }
    pub fn subscribe(&mut self) -> flume::Receiver<()> {
        self.0.rx.clone()
    }
    pub fn take(&self) -> Option<Command> {
        self.0.queue.borrow_mut().pop_front()
    }

    /// The native editor never sets a viewer position. Row layout and cross-window
    /// drops use this distinction rather than matching window captions.
    pub fn viewer(&self, position: &str, page_editable: bool, zoom: i32) {
        let s = &self.0;
        let changed = !s.viewer.replace(true)
            | (s.pdf.replace(page_editable) != page_editable)
            | (s.zoom.replace(zoom) != zoom)
            | (*s.position.borrow() != position);
        if changed {
            s.position.replace(position.into());
            s.invalidate();
        }
    }
    pub fn tabs(&self, names: Vec<String>, current: usize) {
        let s = &self.0;
        let idx = current.min(names.len().saturating_sub(1));
        if s.current.replace(idx) != idx || *s.tabs.borrow() != names {
            s.tabs.replace(names);
            if matches!(s.down.get(), Some(Tab(_) | CloseTab(_))) {
                s.cancel_press();
            }
            s.invalidate();
        }
    }
    pub fn update(&self, title: &str, kind: Kind, pinned: bool, glass: u8, active: bool, ui_size: u8) {
        let s = &self.0;
        let resize = s.size.replace(ui_size) != ui_size;
        let repaint = s.kind.replace(kind) != kind;
        let mut changed = (s.pinned.replace(pinned) != pinned) | (*s.title.borrow() != title);
        if s.old_glass.get().is_none() && s.value.replace(glass) != glass {
            changed = true;
            if s.shown.get() {
                s.show_value.set(true);
            }
        }
        if s.active.replace(active) && !active {
            s.dismiss(true);
        }
        if changed {
            s.title.replace(title.into());
        }
        if s.shown.get() {
            if resize {
                s.realign();
            }
            if repaint {
                s.reset_glass();
            }
            if changed || repaint || resize {
                s.invalidate();
            }
        }
    }
    /// Cached Windows policy. Keyboard changes must honour the same setting
    /// as the pointer, without reading the registry on each frame.
    pub fn glass_allowed(&self) -> bool {
        self.0.glass_allowed.get() && self.0.glass_floor.get() < 100
    }
    /// Notes keeps a minimum background opacity to preserve contrast.
    pub fn glass_floor(&self, limit: u8) {
        let limit = limit.clamp(MIN_GLASS, 100);
        if self.0.glass_floor.replace(limit) != limit {
            self.0.invalidate();
        }
    }
    pub fn has_zoom(&self) -> bool {
        self.0.controls().iter().any(|(id, _)| *id == Actual)
    }
    pub fn has_page(&self) -> bool {
        self.0.controls().iter().any(|(id, _)| *id == Page)
    }
    pub fn focused(&self) -> bool {
        self.0.focus.get().is_some()
    }
    pub fn menu_anchor(&self) -> Option<POINT> {
        let s = &self.0;
        let [r, _] = s.rows.get().or_else(|| s.layout(true))?;
        let (_, button) = s
            .targets(true, r.right - r.left, r.bottom - r.top)
            .into_iter()
            .find(|(id, _)| *id == More)?;
        Some(POINT {
            x: r.left + button.right,
            y: r.bottom,
        })
    }
    pub fn show(&self) {
        self.0.show(true);
    }
    pub fn hide(&self) {
        self.0.interrupt();
    }
    pub fn key(&self, k: &str, shift: bool) -> bool {
        let s = &self.0;
        if k == "f6" {
            if self.focused() {
                self.hide()
            } else {
                self.show();
                if s.shown.get() {
                    s.focus.set(Some(More));
                    s.invalidate();
                }
            }
            return true;
        }
        if !s.shown.get() {
            return false;
        }
        if matches!(k, "escape" | "esc") {
            // A passive reveal (hover, pin, opacity) must not swallow Esc
            // from the active search, selection or form behind it.
            let owns_key = self.focused() || s.down.get().is_some();
            self.hide();
            return owns_key;
        }
        let Some(f) = s.focus.get() else { return false };
        let order = s.controls();
        if !order.iter().any(|(id, _)| *id == f) {
            s.focus.set(Some(More));
            s.invalidate();
            return true;
        }
        match k {
            "enter" | "space" | " " => s.activate(f),
            "home" | "end" | "left" | "right" if f == Glass => {
                s.set_glass(match k {
                    "home" => MIN_GLASS,
                    "end" => 100,
                    "left" => s.value.get().saturating_sub(5).max(MIN_GLASS),
                    _ => s.value.get().saturating_add(5).min(100),
                });
            }
            "tab" | "left" | "right" => {
                let i = order.iter().position(|(id, _)| *id == f).unwrap_or(0);
                let back = shift || k == "left";
                let next = (i + if back { order.len() - 1 } else { 1 }) % order.len();
                s.focus.set(Some(order[next].0));
                s.invalidate();
            }
            _ => {
                self.hide();
                return false;
            }
        }
        true
    }
}
impl Drop for Rails {
    fn drop(&mut self) {
        let s = &self.0;
        if lookup(s.owner).is_some_and(|old| Rc::ptr_eq(&old, s)) {
            unsafe {
                let _ = RemoveWindowSubclass(s.owner, Some(track), ID);
            }
            s.destroy();
        }
    }
}
impl State {
    fn destroy(&self) {
        self.dismiss(true);
        unsafe {
            let _ = RemovePropW(self.owner, SHEET);
        }
        LIVE.with_borrow_mut(|v| v.retain(|r| r.strong_count() != 0 && !std::ptr::eq(r.as_ptr(), self)));
        for h in self.windows.take() {
            if !h.0.is_null() {
                unsafe {
                    let _ = DestroyWindow(h);
                }
            }
        }
    }
    fn send(&self, c: Command) {
        let mut q = self.queue.borrow_mut();
        if matches!(c, Command::Glass(_)) && matches!(q.back(), Some(Command::Glass(_))) {
            q.pop_back();
        }
        q.push_back(c);
        drop(q);
        if self.viewer.get() {
            let _ = self.tx.try_send(());
        } else {
            unsafe {
                let _ = PostMessageW(Some(self.owner), WAKE, WPARAM(0), LPARAM(0));
            }
        }
    }
    fn dpi(&self) -> i32 {
        (unsafe { GetDpiForWindow(self.owner) } as i32).clamp(96, 768)
    }
    fn px(&self, n: i32) -> i32 {
        units(self.dpi(), n)
    }
    fn bounds(&self) -> Option<RECT> {
        let mut r = RECT::default();
        unsafe {
            if !IsWindowVisible(self.owner).as_bool() || IsIconic(self.owner).as_bool() {
                return None;
            }
            // GPUI's resize frame includes invisible DWM borders. Attach to the
            // visible sheet instead, just as on a borderless native note.
            GetClientRect(self.owner, &mut r).ok()?;
            let mut origin = POINT::default();
            if !ClientToScreen(self.owner, &mut origin).as_bool() {
                return None;
            }
            r = rect(origin.x, origin.y, r.right, r.bottom);
        }
        Some(r)
    }
    fn layout(&self, explicit: bool) -> Option<[RECT; 2]> {
        let r = self.bounds()?;
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            if !GetMonitorInfoW(MonitorFromWindow(self.owner, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() {
                return None;
            }
        }
        placement(r, info.rcWork, self.metrics(), explicit)
    }
    fn make(&self) -> bool {
        if !self.windows.get()[0].0.is_null() {
            return true;
        }
        unsafe {
            let Ok(module) = GetModuleHandleW(None) else {
                return false;
            };
            let class = WNDCLASSW {
                style: CS_DBLCLKS,
                hInstance: HINSTANCE(module.0),
                lpszClassName: w!("SkyleafRail"),
                lpfnWndProc: Some(panel),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                ..Default::default()
            };
            RegisterClassW(&class);
            let mut both = [HWND::default(); 2];
            for i in 0..2 {
                let Ok(h) = CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                    class.lpszClassName,
                    w!(""),
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    Some(self.owner),
                    None,
                    Some(class.hInstance),
                    None,
                ) else {
                    if i == 1 {
                        let _ = DestroyWindow(both[0]);
                    }
                    return false;
                };
                both[i] = h;
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), 0, LWA_ALPHA);
            }
            self.windows.set(both);
        }
        true
    }
    fn place(&self, rows: [RECT; 2]) {
        // One straight edge meets the sheet (or the other row), the free edge
        // gets rounded corners. SetWindowRgn takes ownership only on success.
        let previous = self.rows.replace(Some(rows));
        let above = self.bounds().is_some_and(|r| rows[1].bottom <= r.top);
        let below = self.bounds().is_some_and(|r| rows[0].top >= r.bottom);
        let radius = self.px(10);
        unsafe {
            for (i, (h, r)) in self.windows.get().into_iter().zip(rows).enumerate() {
                let (w, height) = (r.right - r.left, r.bottom - r.top);
                if previous.is_none_or(|old| old[i] != r) {
                    let top = if i == 0 && !below { 0 } else { -radius };
                    let bottom = height + if i == 1 && !above { 0 } else { radius };
                    let region = CreateRoundRectRgn(0, top, w + 1, bottom + 1, 2 * radius, 2 * radius);
                    if !region.is_invalid() && SetWindowRgn(h, Some(region), false) == 0 {
                        let _ = DeleteObject(region.into());
                    }
                    let _ = SetWindowPos(
                        h,
                        None,
                        r.left,
                        r.top,
                        w,
                        height,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER | SWP_NOZORDER,
                    );
                }
            }
        }
    }
    fn realign(&self) {
        if !self.shown.get() {
            return;
        }
        if let Some(rows) = self.layout(self.explicit.get()) {
            if self.rows.get() != Some(rows) {
                self.place(rows);
                self.timer(FROST, 160);
                self.invalidate();
            }
        } else {
            self.dismiss(true)
        }
    }
    fn invalidate(&self) {
        if self.shown.get() {
            for h in self.windows.get() {
                unsafe {
                    let _ = InvalidateRect(Some(h), None, false);
                }
            }
        }
    }
    fn timer(&self, id: usize, delay: u32) {
        if id != WAIT && !self.shown.get() {
            return;
        }
        unsafe {
            SetTimer(Some(self.owner), id, delay, None);
        }
    }
    fn stop(&self, id: usize) {
        unsafe {
            let _ = KillTimer(Some(self.owner), id);
        }
    }

    fn show(&self, explicit: bool) {
        if !self.active.get() {
            return;
        }
        self.anchor.set(None);
        self.recent_input.take();
        self.stop(WAIT);
        if explicit {
            self.explicit.set(true);
        }
        if !self.shown.get() {
            let Some(rows) = self.layout(explicit) else { return };
            if !self.make() {
                return;
            }
            self.explicit.set(explicit);
            self.sample_glass(rows, false);
            self.shown.set(true);
            self.place(rows);
            self.invalidate();
            self.animate(255);
        } else if self.fade.get().is_some_and(|(_, _, to)| to == 0) {
            self.animate(255)
        }
        self.timer(HIDE, HOLD_MS)
    }
    fn interrupt(&self) {
        if self.shown.get() || self.anchor.get().is_some() {
            // Windows can synthesize mouse moves below a fading window. An
            // explicit dismissal must win over those until the next dwell.
            self.recent_input.set(Some(Instant::now()));
            self.dismiss(false);
        }
    }
    fn dismissed(&self) -> bool {
        self.recent_input
            .get()
            .is_some_and(|t| t.elapsed().as_millis() < DWELL as u128)
    }
    fn dismiss(&self, immediate: bool) {
        if self.anchor.take().is_some() {
            self.stop(WAIT)
        }
        if !self.shown.get() {
            return;
        }
        self.stop(HIDE);
        self.stop(HOVER);
        self.stop(FROST);
        self.focus.take();
        self.show_value.set(false);
        self.hot.take();
        self.hover.take();
        self.cancel_press();
        if immediate {
            self.alpha(0)
        } else if self.fade.get().is_none_or(|(_, _, to)| to != 0) {
            self.animate(0)
        }
    }
    fn alpha(&self, a: u8) {
        self.opacity.set(a);
        if a == 0 {
            self.shown.set(false);
            self.fade.set(None);
            self.stop(FADE);
            self.rows.take();
            self.backgrounds.take();
        }
        for h in self.windows.get() {
            unsafe {
                let _ = SetLayeredWindowAttributes(h, COLORREF(0), a, LWA_ALPHA);
                if a == 0 {
                    let _ = ShowWindow(h, SW_HIDE);
                }
            }
        }
    }
    fn animate(&self, to: u8) {
        if !motion_enabled() || self.opacity.get() == to {
            self.fade.set(None);
            self.stop(FADE);
            self.alpha(to);
            return;
        }
        self.fade.set(Some((Instant::now(), self.opacity.get(), to)));
        self.timer(FADE, 15);
    }
    fn highlight(&self, target: Option<Target>) {
        let was = self.hot.replace(target);
        if target == was {
            return;
        }
        let ms = match (was, target) {
            (None, Some(_)) => 100,
            (_, None) => 120,
            _ => 140,
        };
        if motion_enabled() {
            self.hover.set(Some((Instant::now(), was, ms)));
            self.timer(HOVER, 15);
        }
        self.invalidate()
    }
    fn tick(&self, id: usize) {
        let mut p = POINT::default();
        match id {
            HOVER => {
                if self
                    .hover
                    .get()
                    .is_none_or(|(start, _, ms)| start.elapsed().as_millis() >= ms as u128)
                {
                    self.hover.take();
                    self.stop(HOVER);
                }
                self.invalidate();
            }
            FROST => {
                self.stop(FROST);
                if self.shown.get()
                    && let Some(rows) = self.rows.get()
                {
                    self.sample_glass(rows, true);
                    self.invalidate();
                }
            }
            FADE => {
                if let Some((start, a, b)) = self.fade.get() {
                    let ms = if b == 0 { HIDE_MS } else { SHOW_MS };
                    let t = (start.elapsed().as_secs_f32() * 1000. / ms as f32).min(1.);
                    if t >= 1. {
                        self.stop(FADE);
                        self.fade.set(None);
                        self.alpha(b)
                    } else {
                        self.alpha((a as f32 + (b as f32 - a as f32) * t).round().max(1.) as u8)
                    }
                }
            }
            WAIT => {
                self.stop(WAIT);
                if let Some(prev) = self.anchor.take()
                    && unsafe { GetCursorPos(&mut p) }.is_ok()
                    && (prev.x - p.x).abs().max((prev.y - p.y).abs()) <= self.px(4)
                    && self.edge(p)
                    && unsafe { WindowFromPoint(p) } == self.owner
                {
                    self.show(false)
                }
            }
            HIDE => {
                self.stop(HIDE);
                let hovering =
                    unsafe { GetCursorPos(&mut p).is_ok() && self.windows.get().contains(&WindowFromPoint(p)) };
                if self.popup.get() || self.focus.get().is_some() || self.down.get().is_some() || hovering {
                    return;
                }
                self.dismiss(false);
            }
            _ => {}
        }
    }
    fn edge(&self, p: POINT) -> bool {
        self.active.get()
            && self
                .bounds()
                .is_some_and(|r| inside(r, p) && (p.y - r.top).min(r.bottom - p.y) <= self.px(10))
            && unsafe {
                GetAsyncKeyState(VK_LBUTTON.0 as i32) >= 0
                    && GetAsyncKeyState(VK_RBUTTON.0 as i32) >= 0
                    && GetCapture().0.is_null()
            }
    }
    fn motion(&self) {
        if self.dismissed() {
            return;
        }
        let mut p = POINT::default();
        if unsafe { GetCursorPos(&mut p) }.is_err() || !self.edge(p) {
            if self.anchor.take().is_some() {
                self.stop(WAIT)
            }
        } else if self.shown.get() {
            self.timer(HIDE, HOLD_MS)
        } else if self
            .anchor
            .get()
            .is_none_or(|old| (old.x - p.x).abs().max((old.y - p.y).abs()) > self.px(4))
        {
            self.anchor.set(Some(p));
            self.timer(WAIT, DWELL)
        }
    }
}

fn motion_enabled() -> bool {
    let mut on = windows::core::BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut on as *mut windows::core::BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }

    on.as_bool()
}

unsafe extern "system" fn panel(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let Some(s) = lookup(h) else {
            return DefWindowProcW(h, msg, w, l);
        };
        let head = h == s.windows.get()[0];
        let mut r = RECT::default();
        let _ = GetClientRect(h, &mut r);
        let mut p = POINT {
            x: l.0 as i16 as i32,
            y: (l.0 >> 16) as i16 as i32,
        };
        match msg {
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT | WM_PRINTCLIENT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = if msg == WM_PAINT {
                    BeginPaint(h, &mut ps)
                } else {
                    HDC(w.0 as *mut _)
                };
                if !dc.is_invalid() {
                    s.draw(head, dc, r.right, r.bottom);
                }
                if msg == WM_PAINT {
                    let _ = EndPaint(h, &ps);
                }
                return LRESULT(0);
            }
            WM_NCHITTEST if head => {
                if ScreenToClient(h, &mut p).as_bool() && s.hit(true, r, p) == Some(Max) {
                    return LRESULT(HTMAXBUTTON as isize);
                }
                return LRESULT(HTCLIENT as isize);
            }
            WM_NCMOUSEMOVE | WM_NCLBUTTONDOWN | WM_NCLBUTTONUP if head => {
                if ScreenToClient(h, &mut p).as_bool() {
                    s.pointer(h, head, msg, p, r);
                }
                // Custom non-client buttons remain owned by the sheet.
                if msg != WM_NCMOUSEMOVE {
                    return LRESULT(0);
                }
            }
            WM_LBUTTONDBLCLK | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE | WM_MBUTTONUP | WM_RBUTTONUP => {
                s.pointer(h, head, msg, p, r);
                return LRESULT(0);
            }
            WM_MOUSEWHEEL if head => {
                s.wheel_tab((w.0 >> 16) as i16 as i32);
                return LRESULT(0);
            }
            windows::Win32::UI::Controls::WM_MOUSELEAVE | WM_NCMOUSELEAVE => {
                s.highlight(None);
                s.timer(HIDE, HOLD_MS);
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => s.cancel_press(),
            WM_CLOSE => return LRESULT(0),
            _ => {}
        }
        DefWindowProcW(h, msg, w, l)
    }
}

unsafe extern "system" fn track(h: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    // Do not walk the thread's list on paint, GPUI wakeups or unrelated timers.
    unsafe {
        if !matches!(
            msg,
            WM_MOUSEMOVE
                | WM_NCMOUSEMOVE
                | WM_LBUTTONDOWN
                | WM_NCLBUTTONDOWN
                | WM_RBUTTONDOWN
                | WM_MOUSEWHEEL
                | WM_MOUSEHWHEEL
                | WM_CHAR
                | WM_IME_STARTCOMPOSITION
                | WM_WINDOWPOSCHANGED
                | WM_SHOWWINDOW
                | WM_ACTIVATE
                | WM_NCDESTROY
                | WM_TIMER
                | WM_ENTERSIZEMOVE
                | WM_EXITSIZEMOVE
                | WM_MOVING
                | WM_SETTINGCHANGE
                | WM_CANCELMODE
        ) || (msg == WM_TIMER && !matches!(w.0, WAIT | HIDE | FADE | HOVER | FROST))
        {
            return DefSubclassProc(h, msg, w, l);
        }
        if let Some(s) = lookup(h) {
            match msg {
                WM_MOUSEMOVE | WM_NCMOUSEMOVE => s.motion(),
                WM_NCLBUTTONDOWN if w.0 == HTCAPTION as usize => s.timer(HIDE, HOLD_MS),
                WM_LBUTTONDOWN
                | WM_NCLBUTTONDOWN
                | WM_RBUTTONDOWN
                | WM_MOUSEWHEEL
                | WM_MOUSEHWHEEL
                | WM_CHAR
                | WM_IME_STARTCOMPOSITION => {
                    s.moving_title.take();
                    s.interrupt();
                }
                WM_CANCELMODE => {
                    s.moving_title.take();
                    s.cancel_press();
                }
                WM_WINDOWPOSCHANGED => s.realign(),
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
                    if s.shown.get() {
                        s.reset_glass();
                        s.invalidate();
                    }
                }
                WM_SHOWWINDOW if w.0 == 0 => s.dismiss(true),
                WM_ACTIVATE if w.0 & 65535 == 0 => s.dismiss(true),
                WM_TIMER => {
                    s.tick(w.0);
                    return LRESULT(0);
                }
                WM_ENTERSIZEMOVE => s.start_move(),
                WM_EXITSIZEMOVE => {
                    s.neighbours.take();
                    s.realign();
                    s.moved_title();
                }
                WM_MOVING if l.0 != 0 => s.moving(&mut *(l.0 as *mut RECT)),
                WM_NCDESTROY => {
                    let _ = RemoveWindowSubclass(h, Some(track), ID);
                    s.destroy();
                }
                _ => {}
            }
        }
        DefSubclassProc(h, msg, w, l)
    }
}

#[cfg(test)]
mod tests {
    use super::layout::Metrics;
    use super::*;
    #[test]
    fn both_engines_use_the_notes_stops() {
        assert_eq!(FIT_LABEL, "Fit window to content");
        for (key, hint) in [(PIN_KEY, "Ctrl+Shift+T"), (GLASS_KEY, "Ctrl+Shift+O")] {
            assert_eq!(key, hint.to_ascii_lowercase().replace('+', "-"));
        }
        assert_eq!([100, 75, 50, 25, 30, 10].map(next_glass), [75, 50, 25, 100, 25, 100]);
        assert_eq!((TOP, FOOT, BUTTON, GLYPH, GAP, SLIDER), (36, 48, 32, 18, 8, 136));
        assert_eq!((SHOW_MS, DWELL, HOLD_MS, HIDE_MS), (120, 350, 1200, 200));
        assert_eq!((tokens::LIGHT.lit, tokens::DARK.lit), (0x4a90ffff, 0x4a90ffff));
    }
    #[test]
    fn external_rows_stay_outside_the_sheet_or_wait_for_explicit_input() {
        for dpi in [96, 120, 144, 192] {
            let bounds = rect(-1920, 0, 1920, 1080);
            for sheet in [
                rect(-1800, 200, 950, 500),
                rect(-1800, 0, 950, 600),
                rect(-1800, 480, 950, 600),
                rect(-1920, 0, 600, 1080),
            ] {
                let pair = placement(sheet, bounds, Metrics { dpi, size: 100 }, false).unwrap();
                for p in pair {
                    assert!(
                        p.left >= bounds.left
                            && p.right <= bounds.right
                            && p.top >= bounds.top
                            && p.bottom <= bounds.bottom
                    );
                    assert!(
                        p.bottom <= sheet.top
                            || p.top >= sheet.bottom
                            || p.left >= sheet.right
                            || p.right <= sheet.left
                    )
                }
                assert!(pair[0].bottom <= pair[1].top);
            }
            assert!(placement(bounds, bounds, Metrics { dpi, size: 100 }, false).is_none());
            assert!(placement(bounds, bounds, Metrics { dpi, size: 100 }, true).is_some());
        }
    }
}
