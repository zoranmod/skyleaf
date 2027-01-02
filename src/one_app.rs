//! A single native hit map for the two renderers. Nothing here creates a
//! window, changes the owner geometry or reserves layout space on reveal.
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

mod frost;
mod input;
pub(crate) use input::landing;
mod layout;
mod paint;
pub(crate) mod snap;
use layout::placement;
pub use layout::{heights, margin};
pub use paint::glass_allowed;

pub const TOP: i32 = 30;
pub const FOOT: i32 = 30;
const BUTTON: i32 = 28;
const GLYPH: i32 = 18;
const SLIDER: i32 = 136;
const GAP: i32 = 8;
pub(crate) const TAB_MS: u32 = 140;
const SHOW_MS: u32 = 120;
const HIDE_MS: u32 = 200;
const HOLD_MS: u32 = 3500;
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
    /// A click on the open top of a note, which neither moved it nor met a command.
    Text {
        x: i32,
        y: i32,
    },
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
    footer: Cell<bool>,
    revision: Cell<u64>,
    last: Cell<Option<POINT>>,
    sizing: Cell<bool>,
    active: Cell<bool>,
    shown: Cell<bool>,
    popup: Cell<bool>,
    title: RefCell<String>,
    title_width: Cell<Option<(i32, u8, i32)>>,
    glide: Cell<Option<(Instant, paint::Indicator)>>,
    tabs: RefCell<Vec<String>>,
    current: Cell<usize>,
    viewer: Cell<bool>,
    position: RefCell<String>,
    pdf: Cell<bool>,
    zoom: Cell<Option<i32>>,
    size: Cell<u8>,
    kind: Cell<Kind>,
    pinned: Cell<bool>,
    value: Cell<u8>,
    glass_floor: Cell<u8>,
    show_value: Cell<bool>,
    glass_allowed: Cell<bool>,
    hot: Cell<Option<Target>>,
    hover: Cell<Option<(Instant, Option<Target>, u32)>>,
    down: Cell<Option<Target>>,
    press: Cell<POINT>,
    dragging: Cell<bool>,
    moving_title: Cell<Option<POINT>>,
    /// The press that comes next only brought the window to the front.
    woken: Cell<bool>,
    old_glass: Cell<Option<u8>>,
    focus: Cell<Option<Target>>,
    opacity: Cell<u8>,
    fade: Cell<Option<(Instant, u8, u8)>>,
    wheel: Cell<i32>,
    snap: snap::Snap,
    backs: [RefCell<Vec<Option<frost::Back>>>; 2],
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
    LIVE.with_borrow(|v| v.iter().filter_map(Weak::upgrade).find(|s| s.owner == h))
}

impl Rails {
    pub fn new(hwnd: isize) -> Self {
        let owner = HWND(hwnd as *mut _);
        let (tx, rx) = flume::bounded(1);
        let state = Rc::new(State {
            owner,
            footer: Cell::new(true),
            revision: Cell::default(),
            last: Cell::default(),
            sizing: Cell::default(),
            active: Cell::new(false),
            shown: Cell::new(false),
            title: RefCell::default(),
            title_width: Cell::default(),
            glide: Cell::default(),
            position: RefCell::default(),
            popup: Cell::default(),
            tabs: RefCell::default(),
            current: Cell::default(),
            viewer: Cell::default(),
            pdf: Cell::default(),
            zoom: Cell::default(),
            size: Cell::new(100),
            kind: Cell::new(Kind::Dark),
            hover: Cell::default(),
            press: Cell::default(),
            dragging: Cell::default(),
            moving_title: Cell::default(),
            woken: Cell::default(),
            old_glass: Cell::default(),
            wheel: Cell::default(),
            snap: snap::Snap::default(),
            backs: Default::default(),
            pinned: Cell::default(),
            value: Cell::new(100),
            glass_floor: Cell::new(MIN_GLASS),
            show_value: Cell::default(),
            glass_allowed: Cell::new(glass_allowed()),
            hot: Cell::default(),
            down: Cell::default(),
            focus: Cell::default(),
            opacity: Cell::new(0),
            fade: Cell::default(),
            queue: RefCell::default(),
            tx,
            rx,
        });
        LIVE.with_borrow_mut(|v| v.push(Rc::downgrade(&state)));
        if unsafe { SetWindowSubclass(owner, Some(track), ID, 0) }.as_bool() {
            snap::mark(owner);
            crate::ipc::moves::mark(owner);
            if unsafe { IsWindowVisible(owner).as_bool() } {
                crate::ipc::sheets::activated(owner);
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
    /// An empty viewer tab keeps the controls but has no zoom or page commands.
    pub fn viewer(&self, position: &str, page_editable: bool, zoom: Option<i32>) {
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
        if s.current.get() != idx || *s.tabs.borrow() != names {
            // Start precisely where the last glide got to, even on rapid Ctrl+Tab.
            // Renaming a file and marking an edit dirty must not restart the clock.
            if s.current.get() != idx || s.tabs.borrow().len() != names.len() {
                s.start_glide();
            }
            s.current.set(idx);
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
            s.title_width.take();
        }
        if changed || repaint || resize {
            s.invalidate();
        }
    }

    pub fn footer(&self, enabled: bool) {
        if self.0.footer.replace(enabled) != enabled {
            self.0.invalidate();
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
        let [r, _] = s.screen_rows()?;
        let (_, button) = s
            .targets(true, r.right - r.left, r.bottom - r.top)
            .into_iter()
            .find(|(id, _)| *id == More)?;
        Some(POINT {
            x: r.left + button.right,
            y: r.bottom,
        })
    }
    // Transfer only the underline geometry. The active editor, focus, hover
    // and any text-derived caption stay in their original process.
    pub(crate) fn departure(&self) -> Option<[i32; 2]> {
        let s = &self.0;
        if !s.interactive() { return None; }
        let [r, _] = s.layout()?;
        let i = s.indicator(&s.targets(true, r.right - r.left, r.bottom - r.top), Instant::now());
        Some([i.x, i.width])
    }

    pub(crate) fn arrive(&self, row: Option<[i32; 2]>) {
        let s = &self.0;
        s.dismiss(true);
        let Some([x, width]) = row else { return };
        s.shown.set(true);
        s.fade.set(None);
        if motion_enabled() {
            s.glide.set(Some((Instant::now(), paint::Indicator { x, width })));
            s.timer(HOVER, 15);
        }
        s.invalidate();
        s.alpha(255);
        s.timer(HIDE, HOLD_MS);
    }

    pub fn show(&self) {
        self.0.show();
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
        snap::unmark(self.owner);
        crate::ipc::moves::unmark(self.owner);
        LIVE.with_borrow_mut(|v| v.retain(|r| r.strong_count() != 0 && !std::ptr::eq(r.as_ptr(), self)));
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
    fn layout(&self) -> Option<[RECT; 2]> {
        let mut r = RECT::default();
        unsafe {
            GetClientRect(self.owner, &mut r).ok()?;
        }
        placement(r, self.metrics())
    }
    fn screen_rows(&self) -> Option<[RECT; 2]> {
        placement(self.bounds()?, self.metrics())
    }
    fn invalidate(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
        if self.shown.get() {
            self.repaint()
        }
    }
    fn repaint(&self) {
        if self.viewer.get() {
            let _ = self.tx.try_send(());
        } else if let Some(rows) = self.layout() {
            for r in rows {
                unsafe {
                    let _ = InvalidateRect(Some(self.owner), Some(&r), false);
                }
            }
        }
    }
    fn timer(&self, id: usize, delay: u32) {
        if !self.shown.get() {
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

    fn show(&self) {
        if !self.active.get() || self.sizing.get() {
            return;
        }
        self.stop(WAIT);
        if !self.shown.get() {
            if self.layout().is_none() {
                return;
            }
            self.shown.set(true);
            self.invalidate();
            self.animate(255);
        } else if !self.interactive() {
            self.animate(255);
        }
        self.timer(HIDE, HOLD_MS)
    }
    fn interactive(&self) -> bool {
        self.shown.get() && self.fade.get().is_none_or(|(_, _, to)| to != 0)
    }
    fn interrupt(&self) {
        if self.interactive() {
            self.dismiss(false);
        }
    }
    fn dismiss(&self, immediate: bool) {
        if !self.shown.get() {
            return;
        }
        self.stop(WAIT);
        self.stop(HIDE);
        self.stop(HOVER);
        self.focus.take();
        self.show_value.set(false);
        self.hot.take();
        self.hover.take();
        self.glide.take();
        self.cancel_press();
        if immediate {
            self.alpha(0)
        } else if self.interactive() {
            self.animate(0)
        }
    }
    fn alpha(&self, a: u8) {
        self.opacity.set(a);
        if a == 0 {
            self.shown.set(false);
            self.fade.set(None);
            self.stop(FADE);
        }
        self.repaint();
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
        match id {
            HOVER => {
                if self
                    .hover
                    .get()
                    .is_none_or(|(start, _, ms)| start.elapsed().as_millis() >= ms as u128)
                {
                    self.hover.take();
                }
                if self
                    .glide
                    .get()
                    .is_some_and(|(t, _)| t.elapsed().as_millis() >= TAB_MS as u128)
                {
                    self.glide.take();
                }
                if self.hover.get().is_none() && self.glide.get().is_none() {
                    self.stop(HOVER);
                }
                self.invalidate();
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
            WAIT | HIDE => {
                self.stop(id);
                if !self.popup.get()
                    && self.focus.get().is_none()
                    && self.down.get().is_none()
                    && (id == WAIT || self.hot.get().is_none())
                {
                    // Releasing mouse capture can deliver a LEAVE before the
                    // indicator reaches the new tab. Do not freeze a cached
                    // underline halfway across the strip during the fade.
                    if id == WAIT && self.glide.get().is_some_and(|(start, _)| {
                        start.elapsed().as_millis() < TAB_MS as u128
                    }) {
                        self.timer(WAIT, TAB_MS);
                    } else {
                        self.dismiss(false)
                    }
                }
            }
            _ => {}
        }
    }
}

pub(crate) fn motion_enabled() -> bool {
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

mod pointer;
use pointer::track;
mod surface;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_engines_use_the_notes_stops() {
        assert_eq!(FIT_LABEL, "Fit window to content");
        for (key, hint) in [(PIN_KEY, "Ctrl+Shift+T"), (GLASS_KEY, "Ctrl+Shift+O")] {
            assert_eq!(key, hint.to_ascii_lowercase().replace('+', "-"));
        }
        assert_eq!([100, 75, 50, 25, 30, 10].map(next_glass), [75, 50, 25, 100, 25, 100]);
        assert_eq!((TOP, FOOT, BUTTON, GLYPH, GAP, SLIDER), (30, 30, 28, 18, 8, 136));
        assert_eq!((SHOW_MS, HOLD_MS, HIDE_MS), (120, 3500, 200));
        assert_eq!((tokens::LIGHT.lit, tokens::DARK.lit), (0x4a90ffff, 0x4a90ffff));
    }
}
