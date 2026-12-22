//! The reader window: a title bar with Windows' caption buttons, the document (one canvas that
//! draws pages and their tiles at the screen's exact pixels), the floating size bar and a thin
//! scroll bar. All state lives here; PDF work happens on the PDF thread (pdf.rs).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{ScrollStrategy, UniformListScrollHandle, img, uniform_list};
use gpui::{
    AnyElement, App, Bounds, BoxShadow, ClickEvent, Context, Corners, CursorStyle, Div, Entity, ExternalPaths,
    FocusHandle, FontWeight, Hsla, KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, RenderImage,
    ScrollDelta, ScrollWheelEvent, SharedString, Stateful, Window, WindowBounds, WindowControlArea, actions, canvas,
    div, linear_color_stop, linear_gradient, point, px, size, svg,
};

use crate::layout::{self, Anchor, Layout};
use crate::input::{self, TextInput};
use crate::positions::Positions;
use crate::select::{Caret, Layer, Selection, Target};
use crate::pdf::{DocInfo, Msg, NIGHT, OpenError, OutlineItem, PrintJob, TileKey, TileReq, Worker};
use crate::settings::{Settings, Zoom};
use crate::theme::{self, DISPLAY_FONT, NUM_FONT, Theme, UI_FONT};
use crate::{backdrop, dialog, icons, print, trace};

actions!(
    skyleaf,
    [
        Open, Print, AddText, ZoomIn, ZoomOut, ZoomReset, ActualSize, FitPage, PageDown, PageUp, LineDown, LineUp, LineLeft,
        LineRight, Top, Bottom, CycleTheme, CloseWindow, Find, FindNext, FindPrev, CloseFind, CopyText, SelectAllText,
        GoToPage, NextTab, PrevTab, CloseTab, ToggleSplit, ToggleSync, RotateRight, RotateLeft, ToggleNight, Save, SaveAs,
        FormCopy, FormCut, FormPaste, FormSelectAll, FormUndo, FormRedo, PrintGo, PrintPrev, PrintNext, PrintFirst,
        PrintLast, ToggleClean, TogglePin, ToggleSidebar, OpenSettings, MenuNext, MenuPrev,
        MenuFirst, MenuLast, MenuRun, OpenMore, TabNext, TabPrev, DialogRun, DialogUp, DialogDown
    ]
);

mod card;
mod find;
use find::Finder;
mod forms_ui;
mod text_tool;
mod menus;
mod welcome;
mod clean;
mod placement;
mod flyout;
mod thumbnail_strip;
mod sidebar;
mod print_dialog;
mod photo_files;
mod photos;
mod photo_actions;
mod photo_save;
use photo_files::PhotoTab;
mod updates;
mod settings_ui;
use forms_ui::AskSave;
use welcome::RecentFile;
use print_dialog::PrintDialog;
use updates::UpdateCard;

pub fn bind_keys(cx: &mut App) {
    // "Reader": anywhere in the window. "Doc": only while the document has the keyboard, so
    // typing in the search box (Space, arrows, Home, End) edits the text instead of scrolling.
    let (r, d, p) = (Some("Reader"), Some("Doc"), Some("PrintDialog"));
    // "Form": instead of "Doc" while a form field has the keyboard; "SaveCard": the save question
    let (f, sc) = (Some("Form"), Some("SaveCard"));
    cx.bind_keys([
        KeyBinding::new("ctrl-o", Open, r),
        KeyBinding::new("ctrl-t", AddText, r),
        KeyBinding::new("enter", DialogRun, Some("PdfText")),
        KeyBinding::new("tab", TabNext, Some("PdfText")),
        KeyBinding::new("shift-tab", TabPrev, Some("PdfText")),
        KeyBinding::new("ctrl-s", Save, Some("PdfText")),
        KeyBinding::new("f12", SaveAs, Some("PdfText")),
        KeyBinding::new("ctrl-w", CloseTab, Some("PdfText")),
        KeyBinding::new("ctrl-f4", CloseTab, Some("PdfText")),
        KeyBinding::new("ctrl-p", Print, r),
        KeyBinding::new("ctrl-,", OpenSettings, r),
        // the menus: F10 opens More with the keyboard in it (as Windows' menu bars), then arrows
        KeyBinding::new("f10", OpenMore, r),
        KeyBinding::new("down", MenuNext, Some("Menu")),
        KeyBinding::new("tab", MenuNext, Some("Menu")),
        KeyBinding::new("up", MenuPrev, Some("Menu")),
        KeyBinding::new("shift-tab", MenuPrev, Some("Menu")),
        KeyBinding::new("home", MenuFirst, Some("Menu")),
        KeyBinding::new("end", MenuLast, Some("Menu")),
        KeyBinding::new("enter", MenuRun, Some("Menu")),
        KeyBinding::new("space", MenuRun, Some("Menu")),
        // Tab through a dialog's field and buttons (the field passes it on), Enter on a button;
        // Space is taken in the dialogs' key handlers, so fields still type spaces (section 6)
        KeyBinding::new("tab", TabNext, Some(crate::input::CONTEXT)),
        KeyBinding::new("shift-tab", TabPrev, Some(crate::input::CONTEXT)),
        KeyBinding::new("tab", TabNext, Some("PwCard")),
        KeyBinding::new("shift-tab", TabPrev, Some("PwCard")),
        KeyBinding::new("enter", DialogRun, Some("PwCard")),
        KeyBinding::new("tab", TabNext, p),
        KeyBinding::new("shift-tab", TabPrev, p),
        KeyBinding::new("up", DialogUp, p),
        KeyBinding::new("down", DialogDown, p),
        KeyBinding::new("ctrl-c", CopyText, Some("Photo")),
        KeyBinding::new("ctrl-insert", CopyText, Some("Photo")),
        // (the recycle card: Enter takes the highlighted, safe choice; Delete again moves the photo)
        KeyBinding::new("enter", CloseFind, Some("RecycleCard")),
        KeyBinding::new("ctrl-f", Find, r),
        KeyBinding::new("f3", FindNext, r),
        KeyBinding::new("shift-f3", FindPrev, r),
        KeyBinding::new("escape", CloseFind, r),
        // A modal card owns the keyboard. Reader actions must not act on
        // the document underneath it, even when a search box has focus.
        KeyBinding::new("escape", CloseFind, Some("ReaderDialog")),
        KeyBinding::new("ctrl-w", CloseFind, Some("ReaderDialog")),
        KeyBinding::new("ctrl-f4", CloseFind, Some("ReaderDialog")),
        KeyBinding::new("ctrl-p", Print, p),
        KeyBinding::new("ctrl-s", Save, sc),
        KeyBinding::new("f12", SaveAs, sc),
        KeyBinding::new("ctrl-g", GoToPage, r),
        KeyBinding::new("ctrl-=", ZoomIn, r),
        KeyBinding::new("ctrl-+", ZoomIn, r),
        KeyBinding::new("ctrl-shift-=", ZoomIn, r),
        KeyBinding::new("ctrl--", ZoomOut, r),
        // (as macOS Preview: Ctrl+0 actual size, Ctrl+9 the whole page; 1 and 2 as before)
        KeyBinding::new("ctrl-0", ActualSize, r),
        KeyBinding::new("ctrl-9", FitPage, r),
        KeyBinding::new("ctrl-1", ActualSize, r),
        KeyBinding::new("ctrl-2", FitPage, r),
        KeyBinding::new("ctrl-w", CloseTab, r),
        KeyBinding::new("ctrl-f4", CloseTab, r),
        KeyBinding::new("ctrl-tab", NextTab, r),
        KeyBinding::new("ctrl-\\", ToggleSplit, r),
        KeyBinding::new("ctrl-shift-s", ToggleSplit, r),
        KeyBinding::new("ctrl-shift-f", ToggleClean, r),
        KeyBinding::new("f9", ToggleSidebar, r),
        KeyBinding::new("ctrl-shift-t", TogglePin, r),
        KeyBinding::new("ctrl-shift-l", ToggleSync, r),
        KeyBinding::new("ctrl-shift-tab", PrevTab, r),
        KeyBinding::new("ctrl-r", RotateRight, r),
        KeyBinding::new("ctrl-i", ToggleNight, r),
        // (in the menu "Ctrl+I" reads much like "Ctrl+l": both work)
        KeyBinding::new("ctrl-l", ToggleNight, r),
        KeyBinding::new("ctrl-s", Save, r),
        KeyBinding::new("f12", SaveAs, r),
        KeyBinding::new("ctrl-c", FormCopy, f),
        KeyBinding::new("ctrl-insert", FormCopy, f),
        KeyBinding::new("ctrl-x", FormCut, f),
        KeyBinding::new("shift-delete", FormCut, f),
        KeyBinding::new("ctrl-v", FormPaste, f),
        KeyBinding::new("shift-insert", FormPaste, f),
        KeyBinding::new("ctrl-a", FormSelectAll, f),
        KeyBinding::new("ctrl-z", FormUndo, f),
        KeyBinding::new("ctrl-y", FormRedo, f),
        KeyBinding::new("ctrl-shift-z", FormRedo, f),
        KeyBinding::new("ctrl-shift-r", RotateLeft, r),
        KeyBinding::new("pagedown", PageDown, d),
        KeyBinding::new("space", PageDown, d),
        KeyBinding::new("pageup", PageUp, d),
        KeyBinding::new("shift-space", PageUp, d),
        KeyBinding::new("down", LineDown, d),
        KeyBinding::new("up", LineUp, d),
        KeyBinding::new("left", LineLeft, d),
        KeyBinding::new("right", LineRight, d),
        KeyBinding::new("home", Top, d),
        KeyBinding::new("ctrl-home", Top, d),
        KeyBinding::new("end", Bottom, d),
        KeyBinding::new("ctrl-end", Bottom, d),
        KeyBinding::new("enter", FindNext, d),
        KeyBinding::new("shift-enter", FindPrev, d),
        KeyBinding::new("ctrl-c", CopyText, d),
        KeyBinding::new("ctrl-insert", CopyText, d),
        KeyBinding::new("ctrl-a", SelectAllText, d),
        // the print dialog (Esc is the window's own, above; Enter in the page field is Submit)
        KeyBinding::new("enter", PrintGo, p),
        KeyBinding::new("pageup", PrintPrev, p),
        KeyBinding::new("left", PrintPrev, p),
        KeyBinding::new("pagedown", PrintNext, p),
        KeyBinding::new("right", PrintNext, p),
        KeyBinding::new("home", PrintFirst, p),
        KeyBinding::new("end", PrintLast, p),
    ]);
    input::bind_keys(cx);
}

/// The title bar: compact, as Windows 11 draws its own (a multiple of 4, so that it is a whole
/// number of device pixels at 125, 150 and 175 % too and pages stay on the pixel grid).
pub const TITLE_H: f32 = 36.0;
/// A mouse wheel's "line" (Windows sends three per notch: about 100 px a notch, as in Edge).
const LINE: f32 = 33.0;
/// Wheel notches closer together than this make one run (it speeds up while it lasts).
const WHEEL_RUN: Duration = Duration::from_millis(220);

/// How much one notch of the wheel zooms a photo or the pages (with Ctrl): a tenth, at once.
const WHEEL_STEP: f32 = 1.1;

/// The lines Windows scrolls for one notch of the wheel (a wheel event's lines are the notches
/// turned times this).
fn wheel_lines() -> f32 {
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETWHEELSCROLLLINES, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let mut lines = 0u32;
    let _ = unsafe { SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, Some(&mut lines as *mut u32 as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    if lines == 0 { 3.0 } else { lines as f32 }
}

/// How much one wheel notch scrolls, `n` notches into a run: as usual for the first three, then
/// a little more with each, up to six times as much.
fn wheel_boost(n: u32) -> f32 {
    if n <= 3 { 1.0 } else { (1.0 + (n - 3) as f32 * 0.3).min(6.0) }
}
/// Rendered tiles kept (CPU copy; the GPU holds the same again): about three screens' worth,
/// within these bounds. Tiles on screen are never dropped.
const TILE_BUDGET_MIN: usize = 24 << 20;
const TILE_BUDGET_MAX: usize = 96 << 20;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Fit {
    Width,
    Page,
    Free,
}

struct Tile {
    image: Arc<RenderImage>,
    bytes: usize,
    used: u64,
    /// Its pixels are with the GPU: it has been painted, or handed over ahead of its turn.
    warm: bool,
}

/// Tiles handed to the GPU in a frame ahead of being shown (a zoom's new tiles come in
/// together: handing them all over in that one frame would make it a long one).
const WARM_PER_FRAME: usize = 2;

#[derive(Clone, Copy)]
enum Drag {
    Pan { mouse: (f32, f32), scroll: (f64, f64) },
    Thumb { grab: f32 },
    /// Selecting text: the selection's focus follows the pointer.
    Select,
    /// Moving the line between two documents side by side.
    Divider,
    /// Pressed in a form field (selecting its text, or about to click it).
    Field { page: u32 },
}

/// Two tabs side by side: the live one (keyboard, side panel) and `other`.
#[derive(Clone, Copy)]
struct Split {
    other: usize,
    /// Whether the live tab is the left one.
    live_left: bool,
    /// The left pane's share of the width.
    ratio: f32,
    /// Scrolling one scrolls the other, page for page.
    sync: bool,
    /// For sync: which pair it was measured for, the other's lead in pages, and where the live one was.
    sync_at: Option<((usize, usize, u64, u64), f64, f64)>,
}

/// A point on a page as fractions (0..1 from its top left): from the page as stored to as shown
/// turned `q` quarters clockwise, and back.
fn rot_point(q: u8, (x, y): (f32, f32)) -> (f32, f32) {
    match q & 3 {
        1 => (1.0 - y, x),
        2 => (1.0 - x, 1.0 - y),
        3 => (y, 1.0 - x),
        _ => (x, y),
    }
}

fn unrot_point(q: u8, (u, v): (f32, f32)) -> (f32, f32) {
    match q & 3 {
        1 => (v, 1.0 - u),
        2 => (1.0 - u, 1.0 - v),
        3 => (1.0 - v, u),
        _ => (u, v),
    }
}

/// A rectangle [x0, y0, x1, y1] (fractions of the page as stored) as shown turned `q` quarters.
fn rot_rect(q: u8, r: [f32; 4]) -> [f32; 4] {
    let (a, b) = (rot_point(q, (r[0], r[1])), rot_point(q, (r[2], r[3])));
    [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
}

/// A PDF's zoom gliding to a new size: `GLIDE` long whatever the step, moving evenly in what is
/// in view (so in 1 / zoom), the anchored point keeping its place. The pages are drawn from
/// the tiles there are, scaled; the tiles of where it lands are asked for when it starts.
struct PageGlide {
    doc: u64,
    /// Where it is, in 1 / zoom, and how fast that moves (per second; kept when a new step turns it).
    now: f64,
    vel: f64,
    to: f32,
    anchor: Anchor,
    /// How it ends: free at `to`, or in a fit (whose zoom `to` is).
    fit: Fit,
    clock: photos::GlideClock,
    view: (f32, f32),
    /// Where it lands: the layout at `to` and the scroll there.
    rest: Option<(Rc<Layout>, (f64, f64))>,
}

/// Sharp tiles are held back at most this long after a zoom (then they show as they come).
const TILES_HOLD: Duration = Duration::from_millis(400);
/// The wheel's or a touchpad's zooming counts as over this long after its last move (its tiles
/// are asked for then), as Skyshot's pins.
const PINCH_REST: Duration = Duration::from_millis(120);
/// A window being sized (a fit following it) counts as at rest this long after its last change.
const RESIZE_REST: Duration = Duration::from_millis(120);

/// The tiles of a page to have ready at a scroll: column, row, the tile's rectangle in the page
/// and whether it is on screen (the others: a quarter of a view to each side, half a view above
/// and below).
fn page_tiles(p: layout::PageBox, (sx, sy): (i32, i32), (vwi, vhi): (i32, i32), is_visible: bool) -> impl Iterator<Item = (i32, i32, (i32, i32, i32, i32), bool)> {
    let ahead = vhi / 2;
    let g = layout::grid(p.w, p.h);
    let cols = |from: i32, to: i32, size: i32, n: i32| ((from / size).clamp(0, n), (to / size + 1).clamp(0, n));
    let (tx0, tx1) = cols(sx - vwi / 4 - p.x, sx + vwi + vwi / 4 - p.x, g.tw.max(1), g.nx);
    let (ty0, ty1) = cols(sy - ahead - p.y, sy + vhi + ahead - p.y, g.th.max(1), g.ny);
    (ty0..ty1).flat_map(move |ty| {
        (tx0..tx1).filter_map(move |tx| {
            let (x, y, w, h) = g.rect(p.w, p.h, tx, ty);
            let (ax, ay) = (p.x + x, p.y + y);
            // only tiles across from the view (deep zoom: not the whole width)
            if ax + w < sx - vwi / 4 || ax > sx + vwi + vwi / 4 {
                return None;
            }
            let on_screen = is_visible && ax + w > sx && ax < sx + vwi && ay + h > sy && ay < sy + vhi;
            if !on_screen && !(ay + h > sy - ahead && ay < sy + vhi + ahead) {
                return None;
            }
            Some((tx, ty, (x, y, w, h), on_screen))
        })
    })
}

/// The line between two panes (hit area; drawn as a hairline).
const DIVIDER_W: f32 = 7.0;

/// A position in a document as page index + fraction of that page (with the gap below it).
fn page_pos(l: &Layout, y: f64) -> f64 {
    if l.pages.is_empty() {
        return 0.0;
    }
    let i = l.page_at(y as i32).min(l.pages.len() - 1);
    let p = l.pages[i];
    let next = l.pages.get(i + 1).map_or(p.y + p.h, |n| n.y);
    i as f64 + ((y - p.y as f64) / (next - p.y).max(1) as f64).clamp(0.0, 1.0)
}

/// The scroll position for `page_pos`.
fn page_y(l: &Layout, pos: f64) -> f64 {
    if l.pages.is_empty() {
        return 0.0;
    }
    let i = (pos.floor().max(0.0) as usize).min(l.pages.len() - 1);
    let p = l.pages[i];
    let next = l.pages.get(i + 1).map_or(p.y + p.h, |n| n.y);
    p.y as f64 + (pos - i as f64).clamp(0.0, 1.0) * (next - p.y) as f64
}

/// What is under the pointer over the document (decides the pointer's shape).
#[derive(Clone, Debug, Default, PartialEq)]
enum Hover {
    #[default]
    None,
    Text,
    Link(Option<String>),
    /// A form field (its kind; 0: read-only).
    Field(u8),
}

/// The side panel: small pages (and the outline, if the PDF has one) that slide in from the left
/// while you move through the document and slide away when you stop.
struct Side {
    /// How far it is in (0 hidden … 1 shown) and where it is heading.
    t: f32,
    target: f32,
    last_step: Option<Instant>,
    /// The last approach to the left edge (scrolling leaves the panel alone); it hides
    /// HIDE_AFTER later.
    poked: Instant,
    hovered: bool,
    /// In clean view F9 keeps the floating strip visible until pressed again.
    held: bool,
    contents: bool,
    pages: UniformListScrollHandle,
    /// Variable-height rows, allocated only when the clean thumbnail strip is first drawn.
    sheets: Option<thumbnail_strip::SheetList>,
    toc: UniformListScrollHandle,
    followed: Option<(usize, bool)>,
    thumbs: HashMap<u32, Thumb>,
    wanted: Vec<ThumbnailRequest>,
    failed: HashMap<ThumbnailRequest, u8>,
    outline: Option<Arc<Vec<OutlineItem>>>,
    outline_asked: bool,
}

struct Thumb {
    w: i32,
    h: i32,
    look: u8,
    image: Arc<RenderImage>,
    used: u64,
}

type ThumbnailRequest = (u64, u32, i32, i32, u8);

impl Side {
    fn thumbnail_requests(&mut self, mut missing: Vec<ThumbnailRequest>) -> Option<Vec<ThumbnailRequest>> {
        if !self.failed.is_empty() {
            // Allow another attempt if the sheet comes into view later.
            self.failed.retain(|key, _| missing.contains(key));
            missing.retain(|key| self.failed.get(key).is_none_or(|&n| n < 2));
        }
        if missing == self.wanted { return None; }
        self.wanted.clone_from(&missing);
        Some(missing)
    }

    fn thumbnail_failed(&mut self, key: ThumbnailRequest) {
        if self.wanted.contains(&key) {
            *self.failed.entry(key).or_default() += 1;
            self.wanted.retain(|&k| k != key);
        }
    }

    fn new() -> Side {
        Side {
            t: 0.0,
            target: 0.0,
            last_step: None,
            poked: Instant::now(),
            hovered: false,
            held: false,
            contents: false,
            pages: UniformListScrollHandle::new(),
            sheets: None,
            toc: UniformListScrollHandle::new(),
            followed: None,
            thumbs: HashMap::new(),
            wanted: vec![],
            failed: HashMap::new(),
            outline: None,
            outline_asked: false,
        }
    }
}

/// Whether the main window is see-through (Windows' acrylic). It is flat in the theme's `bg`,
/// as Preview's calm background behind a page (the owner's choice for Sky design 0.5,
/// DESIGN-NOTES.md); the drawn glass is for floating panels.
const MAIN_GLASS: bool = false;

const SIDE_W: f32 = 168.0;
/// One small page in the panel: the box it fits in, and the row it takes.
const THUMB_BOX: (f32, f32) = (112.0, 140.0);
const THUMB_ROW: f32 = 172.0;
const TOC_ROW: f32 = 30.0;
/// The panel slides away this long after the last scroll (unless the pointer is on it).
const HIDE_AFTER: Duration = Duration::from_millis(1400);
const MAX_THUMBS: usize = 160;

/// The password prompt: for which file, and whether the last try was wrong.
struct PasswordPrompt {
    path: PathBuf,
    wrong: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct LayoutKey {
    doc: u64,
    zoom: u32,
    scale: u32,
    view_w: i32,
    rot: u8,
    /// Clean view's layout: no margins.
    tight: bool,
}

struct PaintTile {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    image: Arc<RenderImage>,
}

/// Map the edges of a cached tile to the resized page. Neighbours share the same rounded edge.
fn preview_rect(k: &TileKey, p: layout::PageBox) -> [i32; 4] {
    let (w, h) = (k.page_w as i32, k.page_h as i32);
    let (x, y, tw, th) = layout::grid(w, h).rect(w, h, k.tx, k.ty);
    let edge = |n: i32, from: i32, to: i32| ((i64::from(n) * i64::from(to) + i64::from(from / 2)) / i64::from(from)) as i32;
    [edge(x, w, p.w), edge(y, h, p.h), edge(x + tw, w, p.w), edge(y + th, h, p.h)]
}

/// A closer intermediate zoom may contain only the first tile. Keep the version that covers
/// the most visible paper until the new sharp tiles arrive. Of two that cover as much: the
/// nearest in size, or with `sharpest` the larger (a zoom's new tiles, once they are all there).
fn paper_preview_size(keys: &[TileKey], p: layout::PageBox, view: [i32; 4], sharpest: bool) -> Option<((u32, u32), bool)> {
    let mut coverage = HashMap::new();
    for k in keys {
        let size = (k.page_w, k.page_h);
        if size == (p.w as u32, p.h as u32) { continue }
        let [x0, y0, x1, y1] = preview_rect(k, p);
        let w = (x1.min(view[2]) - x0.max(view[0])).max(0);
        let h = (y1.min(view[3]) - y0.max(view[1])).max(0);
        *coverage.entry(size).or_insert(0i64) += i64::from(w) * i64::from(h);
    }
    coverage.into_iter().filter(|(_, area)| *area > 0)
        .max_by_key(|&((w, _), area)| (area, std::cmp::Reverse(if sharpest { 0 } else { w.abs_diff(p.w as u32) }), w))
        .map(|(size, area)| {
            let w = (view[2].min(p.w) - view[0].max(0)).max(0);
            let h = (view[3].min(p.h) - view[1].max(0)).max(0);
            (size, area == i64::from(w) * i64::from(h))
        })
}

struct PaintPage {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    under: Vec<PaintTile>,
    tiles: Vec<PaintTile>,
    /// Search hits on this page: x, y, w, h (device pixels, view-relative) and whether current.
    /// Highlights: x, y, w, h (device pixels, view-relative) and kind (0 hit, 1 current hit,
    /// 2 selected text).
    marks: Vec<(f32, f32, f32, f32, u8)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VisibleTiles { Complete, Pending, Partial }

impl VisibleTiles {
    fn missing(&mut self, retry: bool) {
        if retry {
            *self = Self::Pending;
        } else if *self == Self::Complete {
            *self = Self::Partial;
        }
    }
}

/// The scroll bar's geometry in logical pixels (top of thumb, thumb height, track height).
#[derive(Clone, Copy)]
struct Bar {
    top: f32,
    len: f32,
    track: f32,
}

/// Everything about one open document (one tab): what it is, where it is scrolled to and how
/// big, its search, selection and side panel.
struct TabState {
    /// The view turned this many quarters clockwise (not saved into the file; printing ignores it).
    rot: u8,
    /// A form field was changed since the file was opened or saved; being saved now.
    dirty: bool,
    /// Form edits sent and not yet handled by the PDF thread.
    inflight: u32,
    saving: bool,
    /// The form field with the keyboard: page, kind, where (fractions of the page as stored).
    form_focus: Option<(u32, u8, [f32; 4])>,
    /// The document shown (its id), and the one being opened.
    doc_id: u64,
    opening_id: u64,
    doc: Option<DocInfo>,
    photo: Option<PhotoTab>,
    opening: Option<PathBuf>,
    error: Option<(OpenError, PathBuf)>,
    fit: Fit,
    zoom: f32,
    scroll: (f64, f64),
    target: Option<(f64, f64)>,
    last_step: Option<Instant>,
    layout: Option<(LayoutKey, Rc<Layout>)>,
    anchor: Option<Anchor>,
    bar: Option<Bar>,
    first_page_shown: bool,
    find: Finder,
    layers: HashMap<u32, Arc<Layer>>,
    layers_asked: HashSet<u32>,
    selection: Option<Selection>,
    page_edit: bool,
    password: Option<PasswordPrompt>,
    restore: Option<(usize, f64)>,
    side: Side,
}

impl TabState {
    fn new(fit: Fit, zoom: f32, opening_id: u64, opening: Option<PathBuf>) -> TabState {
        TabState {
            rot: 0,
            dirty: false,
            inflight: 0,
            saving: false,
            form_focus: None,
            doc_id: 0,
            opening_id: opening_id,
            doc: None,
            photo: None,
            opening: opening,
            error: None,
            fit: fit,
            zoom: zoom,
            scroll: (0.0, 0.0),
            target: None,
            last_step: None,
            layout: None,
            anchor: None,
            bar: None,
            first_page_shown: false,
            find: Finder::default(),
            layers: HashMap::new(),
            layers_asked: HashSet::new(),
            selection: None,
            page_edit: false,
            password: None,
            restore: None,
            side: Side::new(),
        }
    }
}

pub struct Reader {
    print_only: bool,
    /// The window's size when it opened (a different one at closing was the user's).
    opened_size: (f32, f32),
    /// The print window was brought up normal and in front (once).
    print_shown: bool,
    /// The window has not yet been fitted to the first document's page (once, until sized by the user).
    size_to_doc: bool,
    /// The window opened small (the start screen, or a password to ask for): its first document
    /// takes the screen's height.
    compact: bool,
    /// The corner it opened at (where a window was last put), and when it was last in front.
    first_origin: Option<(i32, i32)>,
    last_active: Instant,
    /// The fitted window's real size, on its way back from the thread that sized it.
    fitted: Option<flume::Receiver<(i32, i32)>>,
    focus: FocusHandle,
    worker: Worker,
    photo_worker: Option<crate::photo::Worker>,
    recycle_prompt: Option<(u64, PathBuf)>,
    /// Tiles dropped this frame (the PDF thread is told, so it renders them again when asked).
    forgotten: Vec<TileKey>,
    tiles: HashMap<TileKey, Tile>,
    tile_bytes: usize,
    to_drop: Vec<Arc<RenderImage>>,
    frame: u64,
    wanted: Vec<TileKey>,
    settings: Settings,
    system_light: bool,
    glass: bool,
    applied: Option<(bool, bool)>,
    title_dirty: bool,
    drag: Option<Drag>,
    view: (f32, f32),
    scale: f32,
    toast: Option<SharedString>,
    /// The toast is an error (D23: red with the warning sign; it stays until clicked).
    toast_error: bool,
    toast_id: u64,
    rotation_hint: Option<u64>,
    /// The grip and the scrollbar at the pointer, and the document whose scroll line is lingering.
    clean: bool,
    grip: bool,
    bar_near: Option<usize>,
    bar_until: Option<(u64, Instant)>,
    /// The scroll bar under the pointer (its thumb widens, Sky design section 6).
    bar_hover: Option<usize>,
    /// Counts the scroll bar's showings (each fade is its own animation).
    bar_gen: usize,
    bar_timer: Option<gpui::Task<()>>,
    side_timer: Option<gpui::Task<()>>,
    /// The sidebar column's slide (0 closed, 1 open) and its last step.
    sidebar_open: [bool; 2], // PDF, image
    sidebar_t: f32,
    sidebar_step: Option<Instant>,
    /// Pinned above other windows; the window's see-through amount (255 solid); the pointer
    /// watch running.
    pinned: bool,
    alpha: u8,
    owns_layer: bool,
    watching: bool,
    /// Exists only while the pages panel wants a separate native window.
    flyout: Option<Rc<flyout::FlyoutSession>>,
    /// Clean view's way in and out: the window wrapping round the paper (or letting go), the
    /// page held in place meanwhile, and how far the pages are drawn off their place for it.
    clean_anim: Option<clean::CleanAnim>,
    /// A photo's zoom gliding from one size to the next (the tab in front's).
    zoom_glide: Option<photos::ZoomGlide>,
    /// A PDF's zoom gliding from one size to the next (the tab in front's).
    page_glide: Option<PageGlide>,
    /// After a PDF's zoom changed: until then its sharp tiles are held back while some in view
    /// are still to come (the pages change as a whole, not tile by tile) ...
    tiles_hold: Option<Instant>,
    /// ... and until then no tiles are asked for at all (a touchpad is zooming, or the window
    /// is being sized: the pages there are scaled until it rests).
    tiles_wait: Option<Instant>,
    /// The view's size in the last frame (to see it being sized).
    tiles_view: (f32, f32),
    /// Tiles to hand to the GPU with this frame without drawing them (see `WARM_PER_FRAME`).
    warm: Vec<Arc<RenderImage>>,
    /// What the last frame's painting did with the whole photo's texture.
    painted: Rc<std::cell::Cell<photos::Painted>>,
    /// When the wheel last turned by less than a notch (a touchpad, or a wheel that turns freely).
    wheel_fine: Option<Instant>,
    paper_window: Option<clean::PaperWindow>,
    /// A clean window's zoom under way: its picture stretched in a layered window over it.
    zoom_cover: Option<clean::ZoomCover>,
    /// The drawn glass of the floating panels open now, taken as each opened (by panel), and
    /// which panels the frame being drawn shows (the others' are let go).
    backdrops: std::cell::RefCell<HashMap<&'static str, crate::glass::Backdrop>>,
    backdrops_shown: std::cell::RefCell<Vec<&'static str>>,
    /// Glass let go of (a panel closed, moved or changed theme): freed from the GPU next frame.
    backdrops_retired: std::cell::RefCell<Vec<Arc<RenderImage>>>,
    /// Settings, while it is open.
    settings_window: Option<gpui::WindowHandle<settings_ui::SettingsWindow>>,
    presented_file: Option<u64>,
    opening_paper: Option<clean::OpeningPaper>,
    presentation_held: bool,
    paper_unavailable: bool,
    clean_shape: Option<(u64, u8, usize, u32)>,
    clean_zone: bool,
    clean_float_width: f32,
    clean_undocking: bool,
    synchronized_resize: bool,
    /// Extra paper above/below the first/last sheet when entering at a monitor boundary.
    /// It is consumed monotonically as the reader scrolls away from that boundary.
    clean_padding: (i32, i32),
    clean_work_height: i32,
    /// Where the window was before clean view, and how the document was fitted.
    before_clean: Option<clean::Before>,
    /// The last wheel notch: when, which way (down), and how many in this run.
    wheel_run: Option<(Instant, bool, u32)>,
    printing: bool,
    /// The document a PDF print job is printing from (its tab can't close until the job ends).
    printing_doc: Option<u64>,
    asking: bool,
    /// The last press on the page: when, where and how many in a row (double, triple click).
    clicks: Option<(Instant, (f32, f32), u32)>,
    find_input: Entity<TextInput>,
    find_theme: Option<theme::Kind>,
    /// A link pressed and not yet released (followed on release if the pointer stayed put).
    press: Option<(Target, (f32, f32))>,
    hover: Hover,
    menu: Option<(f32, f32)>,
    page_input: Entity<TextInput>,
    pw_input: Entity<TextInput>,
    focus_pw: bool,
    /// The password card's buttons by keyboard: what holds it, and Cancel (1) or Open (2).
    pw_focus: FocusHandle,
    pw_key: Option<u8>,
    /// Skyleaf's print dialog, while it is open; its keyboard focus, and its page-range field.
    print: Option<PrintDialog>,
    /// Tiles a form redrew under: drawn again (shown until then).
    stale: HashSet<TileKey>,
    /// Tiles the PDF thread couldn't draw, and how often (asked for again once).
    failed: HashMap<TileKey, u8>,
    /// The "Save your changes?" card; the window closes once it's answered for every tab.
    ask_save: Option<AskSave>,
    note: Option<text_tool::Editor>,
    close_window_pending: bool,
    close_later: Option<forms_ui::CloseLater>,
    /// The update card (checking, a new version, downloading), its answers' number, and whether
    /// the new version starts once the window has closed.
    update: Option<UpdateCard>,
    update_seq: u64,
    restart_after_close: bool,
    /// The files open when the update finished installing, in tab order: the new version opens
    /// them (taken before the close asks about changes, which closes tabs one by one).
    restart_paths: Vec<PathBuf>,
    /// The update's files are being swapped: the window can't close and the card can't cancel.
    installing_update: bool,
    update_focus: FocusHandle,
    focus_update: bool,
    pending_opens: Vec<PathBuf>,
    save_focus: FocusHandle,
    focus_save: bool,
    /// Files that already said "This PDF has fields you can fill in" (once each).
    fill_toasted: HashSet<String>,
    /// The More menu, and when a click outside closed it (so the button doesn't reopen it).
    more: bool,
    more_closed: Option<Instant>,
    /// The list of tabs that don't fit in the title bar.
    tab_menu: bool,
    /// The find bar moved to the left, off a hit at the top of the document.
    find_left: bool,
    /// Which of the find, page, password and page-range fields has the keyboard.
    field_on: [bool; 4],
    /// The open menu's keyboard: what holds it, and the item it is on.
    menu_focus: FocusHandle,
    menu_key: Option<usize>,
    menu_scroll: gpui::ScrollHandle,
    /// The recent files in the empty window.
    recent: Vec<RecentFile>,
    start_key: Option<welcome::StartItem>,
    recent_dirty: bool,
    recent_loading: bool,
    /// The window (owner of Windows' dialogs).
    hwnd: isize,
    print_focus: FocusHandle,
    focus_print: bool,
    range_input: Entity<TextInput>,
    /// Give the page the keyboard on the next frame (a tab was switched).
    focus_doc: bool,
    positions: Positions,
    /// The tab shown (live), and all tabs in order (the live one's slot holds a placeholder).
    t: TabState,
    tabs: Vec<TabState>,
    cur: usize,
    /// Ids for documents and searches, unique across tabs.
    next_id: u64,
    search_seq: u64,
    /// Set while a message is handled for a tab that isn't shown (no focus, no worker search).
    background: bool,
    /// Two tabs side by side.
    split: Option<Split>,
    /// The live pane's left edge in the window, and both panes as (x, width): [left, right].
    left: f32,
    panes: [(f32, f32); 2],
    /// The whole page area (both panes).
    win: (f32, f32),
}

struct Opening {
    path: Option<PathBuf>,
    settings: Settings,
    print_paths: Option<Vec<PathBuf>>,
    positions: Positions,
    first_pdf: Option<Msg>,
    sized: bool,
    compact: bool,
    origin: Option<(i32, i32)>,
}

impl Reader {
    fn new(window: &mut Window, cx: &mut Context<Self>, worker: Worker, first_photo: Option<crate::photo::Worker>, opening: Opening) -> Self {
        let Opening { path, settings, print_paths, positions, first_pdf, sized, compact, origin } = opening;
        let print_only = print_paths.is_some();
        let clean_start = !print_only && settings.start_clean(path.as_deref());
        let focus = cx.focus_handle();
        window.focus(&focus);

        // results from the PDF thread, a batch at a time
        let rx = worker.rx.clone();
        cx.spawn(async move |this, cx| {
            while let Ok(first) = rx.recv_async().await {
                let mut batch = vec![first];
                while let Ok(m) = rx.try_recv() {
                    batch.push(m);
                }
                let alive = this.update(cx, |r, cx| {
                    for m in batch {
                        r.on_msg(m, cx);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        cx.observe_window_appearance(window, |this, _, cx| {
            this.system_light = backdrop::system_light();
            this.applied = None;
            cx.notify();
        })
        .detach();
        // Moving without a resize can change which side has room for a popup.
        cx.observe_window_bounds(window, |this, _, cx| {
            if this.flyout.is_some() || (this.t.side.t > 0.0 && !this.sidebar_docked()) {
                cx.notify();
            }
        }).detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.last_active = Instant::now();
            }
            if window.is_window_active() && this.t.photo.is_some() && this.t.opening.is_none()
                && let Some(worker) = &this.photo_worker {
                worker.refresh_folder(this.t.doc_id);
            }
            let glass = MAIN_GLASS && backdrop::glass_supported();
            if glass != this.glass {
                this.glass = glass;
                this.applied = None;
                cx.notify();
            }
        })
        .detach();
        let this = cx.entity().downgrade();
        if !print_only { Self::start_update_timer(cx); }
        window.on_window_should_close(cx, move |window, cx| match this.upgrade() {
            Some(this) => this.update(cx, |r, cx| r.request_close_window(window, cx)),
            None => true,
        });

        let find_input = cx.new(|cx| TextInput::new("Find in document", cx));
        cx.subscribe(&find_input, |this, input, _: &input::Changed, cx| {
            let q = input.read(cx).content.to_string();
            if q != this.t.find.query {
                this.t.find.query = q;
                this.restart_search(cx);
            }
        })
        .detach();

        let (fit, zoom) = Self::opening_zoom(settings.default_zoom, settings.zoom);
        let page_input = cx.new(|cx| TextInput::new("", cx));
        let range_input = cx.new(|cx| TextInput::new("e.g. 1-3, 5", cx));
        cx.subscribe(&range_input, |this, input, _: &input::Changed, cx| {
            let text = input.read(cx).content.to_string();
            this.print_range_changed(&text, cx);
        })
        .detach();
        let pw_input = cx.new(|cx| {
            let mut i = TextInput::new("Password", cx);
            i.masked = true;
            i
        });

        let opening = path.clone();
        let initial = window.viewport_size();
        let mut reader = Reader {
            print_only,
            opened_size: (initial.width.into(), initial.height.into()),
            print_shown: false,
            size_to_doc: !print_only && !sized,
            compact,
            first_origin: origin,
            last_active: Instant::now(),
            fitted: None,
            focus,
            worker,
            photo_worker: None,
            recycle_prompt: None,
            forgotten: vec![],
            tiles: HashMap::new(),
            tile_bytes: 0,
            to_drop: vec![],
            frame: 0,
            wanted: vec![],
            settings,
            system_light: backdrop::system_light(),
            glass: MAIN_GLASS && backdrop::glass_supported(),
            applied: None,
            title_dirty: true,
            drag: None,
            view: (0.0, 0.0),
            scale: 1.0,
            toast: None,
            toast_error: false,
            toast_id: 0,
            rotation_hint: None,
            wheel_run: None,
            clean_anim: None,
            zoom_glide: None,
            page_glide: None,
            tiles_hold: None,
            tiles_wait: None,
            tiles_view: (0.0, 0.0),
            warm: vec![],
            painted: Default::default(),
            wheel_fine: None,
            paper_window: None,
            zoom_cover: None,
            backdrops: Default::default(),
            backdrops_shown: Default::default(),
            backdrops_retired: Default::default(),
            settings_window: None,
            presented_file: None,
            opening_paper: None,
            presentation_held: clean_start && opening.is_some(),
            paper_unavailable: false,
            clean_shape: None,
            clean_zone: false,
            clean_float_width: 0.0,
            clean_undocking: false,
            synchronized_resize: false,
            clean_padding: (0, 0),
            clean_work_height: 0,
            before_clean: None,
            clean: clean_start,
            grip: false,
            bar_near: None,
            bar_until: None,
            bar_hover: None,
            bar_gen: 0,
            bar_timer: None,
            side_timer: None,
            sidebar_open: [false; 2],
            sidebar_t: 0.0,
            sidebar_step: None,
            pinned: false,
            alpha: 255,
            owns_layer: false,
            watching: false,
            flyout: None,
            printing: false,
            printing_doc: None,
            asking: false,
            clicks: None,
            find_input,
            find_theme: None,
            press: None,
            hover: Hover::None,
            menu: None,
            page_input,
            pw_input,
            focus_pw: false,
            pw_focus: cx.focus_handle(),
            pw_key: None,
            print: None,
            stale: HashSet::new(),
            failed: HashMap::new(),
            ask_save: None,
            note: None,
            close_window_pending: false,
            close_later: None,
            update: None,
            update_seq: 0,
            restart_after_close: false,
            restart_paths: vec![],
            installing_update: false,
            update_focus: cx.focus_handle(),
            focus_update: false,
            pending_opens: vec![],
            save_focus: cx.focus_handle(),
            focus_save: false,
            fill_toasted: HashSet::new(),
            more: false,
            more_closed: None,
            tab_menu: false,
            find_left: false,
            field_on: [false; 4],
            menu_focus: cx.focus_handle(),
            menu_key: None,
            menu_scroll: gpui::ScrollHandle::new(),
            recent: vec![],
            start_key: None,
            recent_dirty: true,
            recent_loading: false,
            hwnd: 0,
            print_focus: cx.focus_handle(),
            focus_print: false,
            range_input,
            focus_doc: false,
            positions,
            t: TabState::new(fit, zoom, if path.is_some() { 1 } else { 0 }, opening),
            tabs: vec![TabState::new(Fit::Width, 1.0, 0, None)],
            cur: 0,
            next_id: 2,
            search_seq: 0,
            background: false,
            split: None,
            left: 0.0,
            panes: [(0.0, 1.0), (1.0, 0.0)],
            win: (1.0, 1.0),
        };
        if let (Some(worker), Some(path)) = (first_photo, path) {
            reader.t.photo = Some(photo_files::PhotoTab::new(path));
            // The preview often finished while DirectX was starting. Give the
            // first render that result without waiting for the folder scan.
            if let Ok(first) = worker.rx.try_recv() {
                reader.photo_message(first);
            }
            reader.attach_photo_worker(worker, cx);
        } else if !print_only && let Some(first) = first_pdf.or_else(|| reader.worker.rx.try_recv().ok()) {
            reader.on_msg(first, cx);
        }
        if let Some(paths) = print_paths { reader.open_print_paths(paths, cx); }
        reader
    }

    /// How this tab's pages are drawn now (see pdf::TileKey::look).
    fn look(&self) -> u8 {
        let mut look = self.t.rot & 3;
        if self.settings.night {
            look |= self.night_variant() << 2;
        }
        look
    }

    /// Night pages' colours for the theme: 1 Light, 2 Dark, 3 OLED (see pdf::NIGHT).
    fn night_variant(&self) -> u8 {
        match self.theme().kind {
            theme::Kind::Light => 1,
            theme::Kind::Dark => 2,
            theme::Kind::Oled => 3,
        }
    }

    /// The paper under the pages: white, or the night paper.
    fn paper_color(&self) -> Hsla {
        if !self.settings.night {
            return gpui::white();
        }
        let (paper, _) = NIGHT[(self.night_variant() - 1) as usize];
        gpui::Rgba { r: paper[0] as f32 / 255.0, g: paper[1] as f32 / 255.0, b: paper[2] as f32 / 255.0, a: 1.0 }.into()
    }

    /// Turns the view a quarter (clockwise `by` = 1, back -1); the place read stays in view.
    fn rotate(&mut self, by: i8, cx: &mut Context<Self>) {
        if self.t.photo.is_some() { self.photo_rotate(by, cx); return }
        if self.t.doc.is_none() {
            return;
        }
        self.finish_page_glide();
        self.t.rot = ((self.t.rot as i8 + by).rem_euclid(4)) as u8;
        self.t.selection = None;
        self.drop_thumbs();
        cx.notify();
    }

    fn drop_thumbs(&mut self) {
        for (_, th) in self.t.side.thumbs.drain() {
            self.to_drop.push(th.image);
        }
        self.t.side.wanted.clear();
        self.t.side.failed.clear();
    }

    fn theme(&self) -> Theme {
        theme::theme(theme::kind_for(self.settings.theme, self.system_light), self.glass)
    }

    /// The drawn glass behind the floating panel `id` at (x, y, w, h) (logical px in the
    /// window): taken from the screen the first frame the panel is drawn (the screen still shows
    /// what is under it then), and again if it moved. None: the panel is solid.
    pub(crate) fn panel_glass(&self, id: &'static str, rect: (f32, f32, f32, f32), t: &Theme) -> Option<crate::glass::Backdrop> {
        self.backdrops_shown.borrow_mut().push(id);
        // (Windows' transparency effects off: the panel is solid, DESIGN section 7)
        if self.hwnd == 0 || self.background || !backdrop::transparency_on() {
            return None;
        }
        let mut kept = self.backdrops.borrow_mut();
        let fresh = |b: &crate::glass::Backdrop| (b.at.0 - rect.0).abs() < 0.5 && (b.at.1 - rect.1).abs() < 0.5 && (b.size.0 - rect.2).abs() < 0.5 && b.size.1 >= rect.3 - 0.5 && b.kind == t.kind;
        if let Some(b) = kept.get(id).filter(|b| fresh(b)) {
            return Some(b.clone());
        }
        let b = crate::glass::take(windows::Win32::Foundation::HWND(self.hwnd as *mut _), rect, self.scale, t.kind)?;
        if let Some(old) = kept.insert(id, b.clone()) {
            self.backdrops_retired.borrow_mut().push(old.image);
        }
        Some(b)
    }

    /// Lets go of the glass of panels the last frame did not show (call at the start of a frame).
    fn forget_closed_panels(&self) {
        let shown = std::mem::take(&mut *self.backdrops_shown.borrow_mut());
        let mut retired = self.backdrops_retired.borrow_mut();
        self.backdrops.borrow_mut().retain(|id, b| {
            let keep = shown.contains(id);
            if !keep {
                retired.push(b.image.clone());
            }
            keep
        });
    }

    /// The zoom to remember: a fit mode, or the size it was set to.
    fn opening_zoom(default: crate::settings::DefaultZoom, last: Zoom) -> (Fit, f32) {
        use crate::settings::DefaultZoom;
        match default {
            DefaultZoom::Page => (Fit::Page, 1.0),
            DefaultZoom::Width => (Fit::Width, 1.0),
            DefaultZoom::Last => match last {
                Zoom::Page => (Fit::Page, 1.0),
                Zoom::Width => (Fit::Width, 1.0),
                Zoom::Fixed(z) => (Fit::Free, z),
            },
        }
    }

    fn zoom_setting(&self) -> Zoom {
        if self.t.photo.is_some() { return self.settings.zoom }
        if let Some(zoom) = self.clean_saved_zoom() { return zoom }
        match self.t.fit {
            Fit::Width => Zoom::Width,
            Fit::Page => Zoom::Page,
            Fit::Free => Zoom::Fixed(self.t.zoom),
        }
    }

    fn save_window(&mut self, window: &Window) {
        self.fit_reported();
        // (in clean view: the window as it was before it; maximized: the size it goes back to)
        let (w, h, maximized) = self.clean_saved_bounds().unwrap_or_else(|| {
            let (b, maximized) = match window.window_bounds() {
                WindowBounds::Windowed(b) => (b, false),
                WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (b, true),
            };
            (b.size.width.into(), b.size.height.into(), maximized)
        });
        // (a size other than the one it opened at is the user's)
        if (w - self.opened_size.0).abs() > 4.0 || (h - self.opened_size.1).abs() > 4.0 {
            self.settings.sized = true;
        }
        if self.settings.sized {
            self.settings.width = w;
            self.settings.height = h;
        }
        self.settings.maximized = maximized;
        self.settings.zoom = self.zoom_setting();
        self.settings.save();
        for i in 0..self.tabs.len() {
            if i != self.cur {
                self.with_tab(i, |r| r.remember_position());
            }
        }
        // Put the visible document first in Recents on the next launch.
        self.remember_position();
        self.positions.save();
    }

    /// Notes where the open document is shown (the page at the top of the view, and how far
    /// down it), so it reopens there.
    fn remember_position(&mut self) {
        if let Some(photo) = &self.t.photo {
            if photo.image.is_some() && photo.reloading.is_none() {
                self.positions.set_photo(&photo.path, self.t.rot, photo.stamp);
            }
            return;
        }
        let (Some(doc), Some((_, l))) = (&self.t.doc, &self.t.layout) else { return };
        let (vw, _) = self.view_dev();
        if let Some(a) = Anchor::at(l, self.t.scroll, vw / 2.0, (self.margin_top() * self.scale) as f64) {
            self.positions.set(&doc.path, a.page as u32, a.fy.clamp(0.0, 1.0) as f32, self.t.rot);
        }
    }

    // ---- documents -------------------------------------------------------------------------

    /// Opens a file in a tab here, or in a window of its own (then true), as Settings say.
    pub fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) -> bool {
        self.refresh_opening();
        let occupied = self.t.doc.is_some() || self.t.photo.is_some() || self.t.opening.is_some() || self.t.password.is_some();
        if occupied && self.settings.separate_window(&path) {
            let from = cx.weak_entity();
            // (once this window's own update is over)
            cx.defer(move |cx| open_window(Some(path), Some(from), cx));
            return true;
        }
        self.open_tab(path, cx);
        false
    }

    fn modal_open(&self) -> bool {
        self.print.is_some() || self.ask_save.is_some() || self.recycle_prompt.is_some() || self.update.is_some() || self.note.is_some()
    }

    fn open_tab(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.start_key = None;
        // Explorer and a file drop can arrive independently of keyboard focus.
        // A tab switch would close a print preview or even cancel a batch job.
        if self.modal_open() || self.asking {
            self.pending_opens.push(path);
            return;
        }
        if matches!(self.close_later, Some(forms_ui::CloseLater::Window(_))) || self.close_window_pending {
            self.close_later = None;
            self.close_window_pending = false;
            self.restart_cancelled(cx);
        }
        let key = path.to_string_lossy().to_lowercase();
        let same = |t: &TabState| {
            t.opening.as_ref()
                .or(t.doc.as_ref().map(|d| &d.path))
                .or(t.photo.as_ref().filter(|p| p.error.is_none()).map(|p| &p.path))
                .or(t.password.as_ref().map(|p| &p.path))
                .is_some_and(|p| p.to_string_lossy().to_lowercase() == key)
        };
        if same(&self.t) {
            return;
        }
        if let Some(i) = (0..self.tabs.len()).find(|&i| i != self.cur && same(&self.tabs[i])) {
            self.switch_to(i, cx);
            return;
        }
        // (an empty tab, or one whose file couldn't be opened, takes the file; one asking for a
        // password keeps asking)
        if self.t.doc.is_some() || self.t.photo.as_ref().is_some_and(|p| p.error.is_none()) || self.t.opening.is_some() || self.t.password.is_some() {
            self.new_tab(cx);
        }
        self.t.password = None;
        // Also handle Open, recent files, drops and Explorer forwarding into a running
        // reader. A deliberate side-by-side comparison keeps its shared normal frame.
        if self.split.is_none() && self.clean != self.settings.start_clean(Some(&path)) {
            self.toggle_clean(cx);
        }
        self.open_with(path, None, cx);
    }

    // ---- tabs --------------------------------------------------------------------------------

    /// Runs `f` with tab `i` as the live tab (for a tab not shown), then puts things back.
    fn with_tab<R>(&mut self, i: usize, f: impl FnOnce(&mut Self) -> R) -> R {
        if i == self.cur {
            return f(self);
        }
        std::mem::swap(&mut self.t, &mut self.tabs[i]);
        let was = std::mem::replace(&mut self.background, true);
        let r = f(self);
        self.background = was;
        std::mem::swap(&mut self.t, &mut self.tabs[i]);
        r
    }

    /// Shows tab `i`.
    fn switch_to(&mut self, i: usize, cx: &mut Context<Self>) {
        if i == self.cur || i >= self.tabs.len() || self.ask_save.is_some() || self.note.is_some() {
            return;
        }
        self.remember_position();
        // (a glide lands, and the GPU's copy of a photo is only kept for the tab in front)
        self.finish_glide();
        self.finish_page_glide();
        self.release_whole(self.split.is_some_and(|s| s.other == i));
        let old = self.cur;
        std::mem::swap(&mut self.t, &mut self.tabs[self.cur]);
        std::mem::swap(&mut self.t, &mut self.tabs[i]);
        self.cur = i;
        // side by side: the other pane's tab becomes the live one (the panes stay where they are);
        // any other tab takes the live pane's place
        if let Some(s) = &mut self.split {
            if s.other == i {
                s.other = old;
                s.live_left = !s.live_left;
            }
        }
        self.after_switch(cx);
    }

    /// A press or wheel in pane `side` (0 left, 1 right) makes it the live one first.
    fn focus_pane(&mut self, side: usize, cx: &mut Context<Self>) {
        let Some(s) = self.split else { return };
        let live = if s.live_left { 0 } else { 1 };
        if side != live {
            self.switch_to(s.other, cx);
            (self.left, self.view.0) = self.panes[side];
        }
    }

    fn toggle_split(&mut self, cx: &mut Context<Self>) {
        if self.clean {
            self.toggle_clean(cx);
            return;
        }
        if let Some(split) = self.split.take() {
            self.with_tab(split.other, |r| r.release_whole(false));
        } else if self.tabs.len() >= 2 {
            let other = if self.cur + 1 < self.tabs.len() { self.cur + 1 } else { self.cur - 1 };
            self.split = Some(Split { other, live_left: other > self.cur, ratio: 0.5, sync: false, sync_at: None });
        } else {
            self.show_toast("Open a second PDF to see two side by side".into(), cx);
        }
        cx.notify();
    }

    fn toggle_sync(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.split {
            s.sync = !s.sync;
            s.sync_at = None;
            let text = if s.sync { "Scrolling together" } else { "Scrolling apart" };
            self.show_toast(text.into(), cx);
        }
        cx.notify();
    }

    /// Side by side with sync on: the other document follows the live one, page for page, keeping
    /// the lead it had when they were linked.
    fn sync_scroll(&mut self, s: Split) {
        if !s.sync {
            return;
        }
        let Some((_, l)) = &self.t.layout else { return };
        let live = page_pos(l, self.t.scroll.1);
        let o = &mut self.tabs[s.other];
        let Some((_, ol)) = o.layout.clone() else { return };
        let key = (self.cur, s.other, self.t.doc_id, o.doc_id);
        let Some(split) = self.split.as_mut() else { return };
        match split.sync_at {
            Some((k, lead, last)) if k == key => {
                if (live - last).abs() > 1e-9 {
                    o.scroll.1 = page_y(&ol, live + lead);
                    o.target = None;
                    split.sync_at = Some((k, lead, live));
                }
            }
            _ => split.sync_at = Some((key, page_pos(&ol, o.scroll.1) - live, live)),
        }
    }

    /// The window's shared parts follow the tab now shown.
    fn after_switch(&mut self, cx: &mut Context<Self>) {
        self.zoom_cover = None;
        if self.opening_paper.take().is_some() && let Some(native) = &self.paper_window {
            native.cancel();
        }
        self.recycle_prompt = None;
        self.close_print(cx);
        self.close_menus();
        self.recent_dirty = true;
        self.title_dirty = true;
        self.press = None;
        self.hover = Hover::None;
        self.drag = None;
        self.t.page_edit = false;
        let q = self.t.find.query.clone();
        self.find_input.update(cx, |i, cx| i.set_text(&q, cx));
        self.pw_input.update(cx, |i, cx| i.set_text("", cx));
        self.focus_pw = self.t.password.is_some();
        self.focus_doc = !self.focus_pw;
        if self.settings.pdf_side.enabled {
            self.worker.thumbs(vec![]);
        }
        self.t.side.wanted.clear();
        self.hide_side();
        self.zoom_glide = None;
        self.page_glide = None;
        self.tiles_hold = None;
        self.tiles_wait = None;
        self.painted.take();
        self.want_whole();
        if self.t.side.outline.is_none() {
            self.t.side.outline_asked = false;
        }
        let f = &self.t.find;
        if f.open && f.progress.1 == 0 && !f.query.is_empty() {
            self.restart_search(cx);
        }
        cx.notify();
    }

    /// A new empty tab after the current one, shown.
    fn new_tab(&mut self, cx: &mut Context<Self>) {
        let (fit, zoom) = Self::opening_zoom(self.settings.default_zoom, self.zoom_setting());
        if let Some(s) = &mut self.split {
            if s.other > self.cur {
                s.other += 1;
            }
        }
        self.tabs.insert(self.cur + 1, TabState::new(fit, zoom, 0, None));
        self.switch_to(self.cur + 1, cx);
    }

    /// Closes tab `i` (its document and what was drawn for it). The last tab leaves the window
    /// empty, ready for another file.
    fn close_tab(&mut self, i: usize, cx: &mut Context<Self>) {
        if i >= self.tabs.len() {
            return;
        }
        // a tab side by side closes the split (the one left fills the window)
        let mut prefer = None;
        if let Some(s) = self.split {
            if i == s.other || i == self.cur {
                self.split = None;
                if i == self.cur {
                    prefer = Some(s.other);
                }
            }
        }
        if i != self.cur {
            self.with_tab(i, |r| r.remember_position());
            self.with_tab(i, |r| r.drop_photo());
            let ids = (self.tabs[i].doc_id, self.tabs[i].opening_id);
            let gone = self.tabs.remove(i);
            for (_, th) in gone.side.thumbs {
                self.to_drop.push(th.image);
            }
            if i < self.cur {
                self.cur -= 1;
            }
            if let Some(s) = &mut self.split {
                if s.other > i {
                    s.other -= 1;
                }
            }
            self.forget_doc(ids.0, ids.1);
            cx.notify();
            return;
        }
        self.remember_position();
        self.positions.save();
        let ids = (self.t.doc_id, self.t.opening_id);
        self.drop_photo();
        if self.tabs.len() == 1 {
            let (fit, zoom) = (self.t.fit, self.t.zoom);
            for (_, th) in self.t.side.thumbs.drain() {
                self.to_drop.push(th.image);
            }
            self.t = TabState::new(fit, zoom, 0, None);
            self.forget_doc(ids.0, ids.1);
            self.after_switch(cx);
            return;
        }
        for (_, th) in self.t.side.thumbs.drain() {
            self.to_drop.push(th.image);
        }
        let next = prefer.unwrap_or(if i + 1 < self.tabs.len() { i + 1 } else { i - 1 });
        std::mem::swap(&mut self.t, &mut self.tabs[next]);
        // (the closed tab's state, now in the slot of the tab shown, goes: that slot is a placeholder)
        self.tabs[next] = TabState::new(Fit::Width, 1.0, 0, None);
        self.tabs.remove(i);
        self.cur = if next > i { next - 1 } else { next };
        self.forget_doc(ids.0, ids.1);
        self.after_switch(cx);
    }

    /// Closes a document on the PDF thread and drops its tiles.
    fn forget_doc(&mut self, doc_id: u64, opening_id: u64) {
        for id in [doc_id, if opening_id != doc_id { opening_id } else { 0 }] {
            if id != 0 {
                self.worker.close(id);
                self.stale.retain(|k| k.doc != id);
                // (its tiles' failures go with it: the map doesn't grow with each file opened)
                self.failed.retain(|k, _| k.doc != id);
                let keys: Vec<TileKey> = self.tiles.keys().filter(|k| k.doc == id).copied().collect();
                for k in keys {
                    if let Some(t) = self.tiles.remove(&k) {
                        self.tile_bytes -= t.bytes;
                        self.to_drop.push(t.image);
                    }
                }
            }
        }
    }

    /// Whether document `id` belongs to an open tab.
    fn has_doc(&self, id: u64) -> bool {
        id != 0 && (self.t.doc_id == id || self.tabs.iter().enumerate().any(|(i, t)| i != self.cur && t.doc_id == id))
    }

    /// The tab a message belongs to: by document id (or the id being opened).
    fn tab_of(&self, id: u64, opening: bool) -> Option<usize> {
        let m = |t: &TabState| if opening { t.opening_id == id } else { t.doc_id == id };
        if m(&self.t) {
            return Some(self.cur);
        }
        (0..self.tabs.len()).find(|&i| i != self.cur && m(&self.tabs[i]))
    }

    fn tab_name(t: &TabState) -> String {
        if let Some(p) = &t.photo {
            return p.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        }
        match (&t.doc, &t.opening) {
            (Some(d), _) => d.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            (None, Some(p)) => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            // (waiting for its password, or it couldn't be opened: still named after its file)
            _ => match (&t.password, &t.error) {
                (Some(pw), _) => pw.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                (None, Some((_, p))) => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                _ => "New tab".into(),
            },
        }
    }

    fn open_with(&mut self, path: PathBuf, password: Option<String>, cx: &mut Context<Self>) {
        self.remember_position();
        self.recent_dirty = true;
        if self.positions.pending() { self.positions.save(); } else { self.positions.refresh(); }
        self.next_id += 1;
        if self.t.photo.as_ref().is_some_and(|p| p.error.is_some()) {
            // A failed photo can be replaced in-place. Retire its folder and
            // worker subscription even when the next item is also a photo.
            self.drop_photo();
        } else if self.t.opening_id != self.t.doc_id && let Some(worker) = &self.photo_worker {
            worker.close(self.t.opening_id);
        }
        self.t.opening_id = self.next_id;
        if crate::photo::is_photo(&path) {
            if self.t.photo.is_none() { self.settings.zoom = self.zoom_setting(); }
            let (w, h) = self.view_dev();
            self.start_photo(path, (w.max(1.) as u32, h.max(1.) as u32), cx);
            return;
        }
        // Remember the PDF zoom before dropping the photo's independent view.
        self.finish_page_glide();
        let last = self.zoom_setting();
        if self.t.photo.is_some() {
            self.drop_photo();
        }
        if !self.clean {
            (self.t.fit, self.t.zoom) = Self::opening_zoom(self.settings.default_zoom, last);
        }
        self.worker.open(self.t.opening_id, path.clone(), password);
        self.t.opening = Some(path);
        self.t.error = None;
        cx.notify();
    }

    fn on_msg(&mut self, msg: Msg, cx: &mut Context<Self>) {
        let form_completion = match &msg {
            Msg::FormDone { doc } => Some((*doc, true)),
            Msg::Saved { doc, result, .. } => Some((*doc, result.is_ok())),
            Msg::NoteDone { doc, result, .. } => Some((*doc, result.is_ok())),
            _ => None,
        };
        let route = match &msg {
            Msg::Opened { doc, .. } | Msg::OpenFailed { doc, .. } => Some(self.tab_of(*doc, true)),
            Msg::Layer { doc, .. } | Msg::Thumb { doc, .. } | Msg::ThumbFailed { doc, .. } | Msg::Outline { doc, .. } => Some(self.tab_of(*doc, false)),
            Msg::NoteDone { doc, .. } | Msg::FormChanged { doc } | Msg::FormFocus { doc, .. } | Msg::Saved { doc, .. } | Msg::FormDone { doc } => Some(self.tab_of(*doc, false)),
            Msg::Found { id, .. } | Msg::Searched { id, .. } | Msg::HitRects { id, .. } => Some(
                if self.t.find.id == *id { Some(self.cur) } else { (0..self.tabs.len()).find(|&i| i != self.cur && self.tabs[i].find.id == *id) },
            ),
            _ => None,
        };
        match route {
            Some(Some(i)) if i != self.cur => self.with_tab(i, |r| r.on_msg_live(msg, cx)),
            Some(None) => match msg {
                Msg::Thumb { image, .. } => self.to_drop.push(image),
                Msg::Opened { doc, .. } => self.worker.close(doc),
                _ => {}
            },
            _ => self.on_msg_live(msg, cx),
        }
        if let Some((doc, success)) = form_completion {
            self.resume_form_close(doc, success, cx);
        }
    }

    fn on_msg_live(&mut self, msg: Msg, cx: &mut Context<Self>) {
        match msg {
            Msg::Opened { doc, info } if doc == self.t.opening_id => {
                trace::mark("window has document");
                if self.t.doc_id != 0 && self.t.doc_id != doc {
                    let old = self.t.doc_id;
                    self.forget_doc(old, 0);
                }
                self.t.doc_id = doc;
                self.t.doc = Some(info);
                self.t.opening = None;
                self.t.error = None;
                // (fit and zoom stay as they are: a new document opens as the last one was left)
                self.t.scroll = (0.0, 0.0);
                self.t.target = None;
                self.t.layout = None;
                self.t.anchor = None;
                self.title_dirty = true;
                self.t.first_page_shown = false;
                self.t.layers.clear();
                self.t.layers_asked.clear();
                self.t.selection = None;
                if !self.background {
                    self.wanted.clear();
                    self.press = None;
                    self.hover = Hover::None;
                    self.menu = None;
                    self.page_glide = None;
                    self.tiles_hold = None;
                    self.tiles_wait = None;
                }
                self.t.page_edit = false;
                self.t.password = None;
                if let Some(d) = &self.t.doc {
                    self.t.restore = self.positions.get(&d.path).map(|(p, f)| (p as usize, f as f64));
                    self.t.rot = self.positions.rot(&d.path);
                    let key = d.path.to_string_lossy().to_lowercase();
                    let text = match (d.forms, d.can_fill) {
                        (1, true) => Some("This PDF has fields you can fill in"),
                        (2, _) => Some("This kind of form (XFA) can't be filled in here"),
                        _ => None,
                    };
                    if let Some(text) = text.filter(|_| !self.background && self.fill_toasted.insert(key)) {
                        self.show_toast(text.into(), cx);
                    }
                }
                self.t.dirty = false;
                self.t.form_focus = None;
                self.fit_window_to_doc();
                self.restart_search(cx);
                for (_, th) in self.t.side.thumbs.drain() {
                    self.to_drop.push(th.image);
                }
                self.t.side = Side::new();
            }
            Msg::OpenFailed { doc, path, error } if doc == self.t.opening_id => {
                if self.t.doc_id != 0 && self.t.doc_id != doc {
                    let old = self.t.doc_id;
                    self.forget_doc(old, 0);
                }
                self.t.doc_id = doc;
                self.t.doc = None;
                self.t.opening = None;
                self.t.selection = None;
                if error == OpenError::Password && trace::bench_file().is_none() {
                    // ask for the password (again, if one was just tried)
                    let wrong = self.t.password.as_ref().is_some_and(|p| p.path == path);
                    if !wrong && !self.background {
                        self.pw_input.update(cx, |i, cx| i.set_text("", cx));
                    }
                    self.t.password = Some(PasswordPrompt { path, wrong });
                    self.focus_pw = !self.background;
                    self.t.error = None;
                } else {
                    self.t.password = None;
                    self.t.error = Some((error, path));
                }
                self.t.layout = None;
                self.title_dirty = true;
                if trace::bench_file().is_some() {
                    trace::mark("open failed");
                    trace::flush();
                    cx.quit();
                }
            }
            Msg::Tile { key, image, bytes } if self.has_doc(key.doc) => {
                if self.tiles.is_empty() {
                    trace::mark("first tile");
                }
                self.stale.remove(&key);
                self.failed.remove(&key);
                if let Some(old) = self.tiles.insert(key, Tile { image, bytes, used: self.frame, warm: false }) {
                    self.tile_bytes -= old.bytes;
                    self.to_drop.push(old.image);
                }
                self.tile_bytes += bytes;
            }
            Msg::Tile { image, .. } => self.to_drop.push(image),
            Msg::Thumb { doc, page, w, h, look, image } if self.sidebar_pref().enabled && doc == self.t.doc_id => {
                self.t.side.failed.remove(&(doc, page, w, h, look));
                if let Some(old) = self.t.side.thumbs.insert(page, Thumb { w, h, look, image, used: self.frame }) {
                    self.to_drop.push(old.image);
                }
            }
            Msg::Thumb { image, .. } => self.to_drop.push(image),
            Msg::ThumbFailed { doc, page, w, h, look } => {
                self.t.side.thumbnail_failed((doc, page, w, h, look));
            }
            Msg::Outline { doc, items } if doc == self.t.doc_id => self.t.side.outline = Some(items),
            Msg::Layer { doc, page, layer } if doc == self.t.doc_id => {
                if self.t.layers_asked.remove(&page) {
                    self.t.layers.insert(page, layer);
                }
            }
            Msg::Copied { doc, text } if self.has_doc(doc) => {
                if text.is_empty() {
                    self.show_toast("There's no text to copy here (the page may be a scan)".into(), cx);
                } else if crate::clipboard::wide(self.hwnd, &text) {
                    self.show_toast("Copied".into(), cx);
                } else {
                    self.show_error(crate::clipboard::ERROR.into(), cx);
                }
            }
            Msg::CopyFailed { doc } if self.has_doc(doc) => self.show_error(crate::clipboard::ERROR.into(), cx),
            Msg::Found { id, page, hits } if id == self.t.find.id => self.t.find.found(page, hits),
            Msg::Searched { id, done, total } if id == self.t.find.id => self.t.find.progress = (done, total),
            Msg::HitRects { id, page, rects } if id == self.t.find.id => self.t.find.measured(page, rects),
            Msg::Preview { req, image } => self.got_preview(req, image),
            Msg::FormDirty { doc, rects, edit } => self.got_form_dirty(doc, rects, edit),
            Msg::FormChanged { .. } => {
                if !self.t.dirty {
                    self.t.dirty = true;
                    self.title_dirty = true;
                }
            }
            Msg::FormFocus { focus, .. } => self.got_form_focus(focus, cx),
            Msg::FormCopied { text } => {
                if !crate::clipboard::text(self.hwnd, &text) {
                    self.show_error(crate::clipboard::ERROR.into(), cx);
                }
            }
            Msg::NoteDone { page, result, .. } => self.got_note(page, result, cx),
            Msg::FormDone { .. } => self.t.inflight = self.t.inflight.saturating_sub(1),
            Msg::TileFailed { key } if self.has_doc(key.doc) => {
                let count = self.failed.entry(key).or_default();
                *count = count.saturating_add(1);
                // (the PDF thread took it off its list: the next frame sends the list again)
                self.wanted.clear();
            }
            Msg::PreviewFailed { req } => self.preview_failed(req),
            Msg::Saved { path, result, .. } => self.got_saved(path, result, cx),
            Msg::Printed { result } => {
                self.printing = false;
                self.printing_doc = None;
                let text = match result {
                    Ok(1) => "Sent 1 page to the printer".to_string(),
                    Ok(n) => format!("Sent {n} pages to the printer"),
                    Err(e) => {
                        self.show_error(e, cx);
                        String::new()
                    }
                };
                if !text.is_empty() {
                    self.show_toast(text, cx);
                }
            }
            _ => {}
        }
    }

    // ---- text, links, go to page, password ----------------------------------------------------

    /// The page under a window position and the point on it as fractions (0..1). With `clamp`,
    /// a point beside or between pages counts for the nearest page (and is kept on it).
    fn page_point(&self, x: f32, y: f32, clamp: bool) -> Option<(usize, f32, f32)> {
        let (_, l) = self.t.layout.as_ref()?;
        if l.pages.is_empty() {
            return None;
        }
        let dx = (x - self.left) as f64 * self.scale as f64 + self.t.scroll.0;
        let dy = (y - self.top_h()) as f64 * self.scale as f64 + self.t.scroll.1;
        let mut i = l.page_at(dy as i32);
        if clamp && i + 1 < l.pages.len() {
            // in the gap below a page: the nearer of the two
            let (a, b) = (l.pages[i], l.pages[i + 1]);
            if dy > (a.y + a.h) as f64 && dy - ((a.y + a.h) as f64) > (b.y as f64 - dy) {
                i += 1;
            }
        }
        let p = l.pages[i];
        let fx = ((dx - p.x as f64) / p.w as f64) as f32;
        let fy = ((dy - p.y as f64) / p.h as f64) as f32;
        let q = self.t.rot;
        if clamp {
            let (x, y) = unrot_point(q, (fx.clamp(-0.01, 1.01), fy.clamp(-0.01, 1.01)));
            return Some((i, x, y));
        }
        let (x, y) = unrot_point(q, (fx, fy));
        (fx >= 0.0 && fx <= 1.0 && fy >= 0.0 && fy <= 1.0).then_some((i, x, y))
    }

    /// Keep the full visible range, including when many tiny pages fit on the screen.
    /// Retire queued work and its UI tracking together, so a return trip can request it again.
    fn request_layers(&mut self, visible: std::ops::Range<usize>) {
        let nearby = visible.start.saturating_sub(8)..visible.end.saturating_add(8);
        let before = self.t.layers_asked.len();
        let keep = |page: u32| nearby.contains(&(page as usize));
        if self.t.layers.len() > visible.len() + 16 {
            self.t.layers.retain(|&p, _| keep(p));
        }
        self.t.layers_asked.retain(|&p| keep(p));
        let pruned = self.t.find.trim(&nearby);
        if pruned || self.t.layers_asked.len() != before {
            self.worker.retain_page_work(self.t.doc_id, nearby, self.t.find.current.map(|(p, _)| p));
        }
        for p in visible {
            let p = p as u32;
            if !self.t.layers.contains_key(&p) && self.t.layers_asked.insert(p) {
                self.worker.layer(self.t.doc_id, p);
            }
        }
    }

    fn on_doc_right(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.clean_open_pending() { return }
        window.focus(&self.focus);
        if self.t.doc.is_some() || self.t.photo.is_some() {
            self.menu = Some((ev.position.x.into(), ev.position.y.into()));
            self.more = false;
            self.tab_menu = false;
            self.focus_menu(false, window);
            // GPUI otherwise re-focuses the pane after this right-click,
            // sending arrows, Home and Enter to the file behind the menu.
            window.prevent_default();
            cx.notify();
        }
    }

    fn follow(&mut self, target: Target, cx: &mut Context<Self>) {
        match target {
            Target::Page { page, y } => {
                self.finish_page_glide();
                let Some((_, l)) = &self.t.layout else { return };
                let Some(p) = l.pages.get(page as usize).copied() else { return };
                let top = (self.margin_top() * self.scale) as f64;
                // (turned a quarter, "how far down" no longer is: the page's top)
                let y = match (y, self.t.rot) {
                    (Some(f), 0) => p.y as f64 + f as f64 * p.h as f64 - top,
                    (Some(f), 2) => p.y as f64 + (1.0 - f) as f64 * p.h as f64 - top,
                    _ => p.y as f64 - top,
                };
                let x = self.t.target.unwrap_or(self.t.scroll).0;
                self.scroll_to((x, y), true, cx);
            }
            Target::Uri(uri) => {
                if crate::select::safe_uri(&uri) {
                    cx.open_url(uri.trim());
                } else {
                    self.show_toast("Skyleaf only opens web and e-mail links".into(), cx);
                }
            }
        }
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if self.t.doc.as_ref().is_some_and(|d| !d.can_copy) {
            self.show_toast("This PDF doesn't allow copying its text".into(), cx);
            return;
        }
        if let Some(sel) = self.t.selection.filter(|s| !s.is_empty()) {
            let (a, b) = sel.ordered();
            self.worker.copy(self.t.doc_id, a, b);
        }
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = &self.t.doc else { return };
        let last = doc.pages.len().saturating_sub(1) as u32;
        self.t.selection = Some(Selection { anchor: Caret { page: 0, pos: 0 }, focus: Caret { page: last, pos: u32::MAX } });
        cx.notify();
    }

    fn start_page_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.t.doc.is_none() || self.clean_controls_blocked() {
            return;
        }
        self.close_menus();
        self.t.page_edit = true;
        let n = (self.current_page() + 1).to_string();
        self.page_input.update(cx, |i, cx| i.set_text(&n, cx));
        let handle = gpui::Focusable::focus_handle(self.page_input.read(cx), cx);
        window.focus(&handle);
        cx.notify();
    }

    fn end_page_edit(&mut self, go: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.t.page_edit {
            return;
        }
        self.t.page_edit = false;
        if go {
            let text = self.page_input.read(cx).content.to_string();
            let digits: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
            if let (Ok(n), Some(doc)) = (digits.parse::<usize>(), &self.t.doc) {
                let page = n.clamp(1, doc.pages.len()) - 1;
                self.go_to_page(page, cx);
            }
        }
        window.focus(&self.focus);
        cx.notify();
    }

    fn submit_password(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = &self.t.password else { return };
        let pw = self.pw_input.read(cx).content.to_string();
        if pw.is_empty() {
            return;
        }
        let path = prompt.path.clone();
        self.pw_input.update(cx, |i, cx| i.set_text("", cx));
        self.open_with(path, Some(pw), cx);
    }

    fn cancel_password(&mut self, cx: &mut Context<Self>) {
        self.pw_input.update(cx, |i, cx| i.set_text("", cx));
        if self.t.opening.take().is_some() {
            // (a late answer for it finds no tab and is closed)
            let id = std::mem::take(&mut self.t.opening_id);
            self.worker.close(id);
        }
        if let Some(p) = self.t.password.take() {
            self.t.error = Some((OpenError::Password, p.path));
            cx.notify();
        }
    }

    /// Enter in a text field: go to the page typed, open with the password, or find the next hit.
    fn on_submit(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.note.is_some() {
            self.note_enter(back, window, cx);
        } else if self.print.is_some() {
            self.print_range_done(window, cx);
        } else if self.t.page_edit {
            self.end_page_edit(true, window, cx);
        } else if self.t.password.is_some() {
            self.submit_password(cx);
        } else if self.t.find.open {
            self.find_step(if back { -1 } else { 1 }, window, cx);
        }
    }

    /// Esc: closes the innermost thing open.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.note.is_some() {
            self.cancel_note(cx);
        } else if self.recycle_prompt.take().is_some() {
            self.focus_doc = true;
            cx.notify();
        } else if self.ask_save.is_some() {
            self.ask_save_answer(forms_ui::SaveChoice::Cancel, window, cx);
        } else if self.print.is_some() {
            self.print_escape(cx);
        } else if self.update.is_some() {
            self.close_update(cx);
        } else if self.menu_open() {
            self.close_menus();
            cx.notify();
        } else if self.t.form_focus.is_some() {
            self.form_leave(cx);
        } else if self.t.page_edit {
            self.end_page_edit(false, window, cx);
        } else if self.t.password.is_some() {
            self.cancel_password(cx);
        } else if self.t.find.open {
            self.close_find(window, cx);
        } else if self.t.selection.take().is_some() {
            cx.notify();
        } else if self.clean {
            self.toggle_clean(cx);
        }
    }

    /// A paper-sized window may be smaller than a dialog. Let the whole card scroll,
    /// keeping its normal layout and focus target inside the viewport.
    fn fit_clean_card(&self, id: &'static str, width: f32, card: Stateful<Div>) -> AnyElement {
        if !self.clean || (width >= 400.0 && self.win.1 >= 320.0) {
            return card.into_any_element();
        }
        self.scroll_card(id, width, 400.0, None, card)
    }

    /// The buttons are at the bottom. Keyboard navigation can bring them
    /// back into view even in a short landscape window.
    fn scroll_card(&self, id: &'static str, width: f32, max_w: f32, scroll: Option<&gpui::ScrollHandle>, card: Stateful<Div>) -> AnyElement {
        let height = (self.win.1 - self.top_h() - 8.0).max(1.0);
        if scroll.is_some() && width >= max_w + 32.0 && height >= 520.0 {
            return card.into_any_element();
        }
        div().id(id).occlude()
            .w(px((width - 8.0).clamp(1.0, max_w)))
            .max_h(px(height))
            .overflow_y_scroll()
            .when_some(scroll, |d, s| d.track_scroll(s))
            .child(card.block_mouse_except_scroll().w_full().p(px(if width < 200.0 { 6.0 } else { 12.0 })))
            .into_any_element()
    }

    /// Tab in the password card: the field, Cancel, Open, round (`by` 1 forward, 2 back).
    fn pw_tab(&mut self, by: u8, window: &mut Window, cx: &mut Context<Self>) {
        let field = gpui::Focusable::focus_handle(self.pw_input.read(cx), cx);
        let at = if field.is_focused(window) { 0 } else { self.pw_key.unwrap_or(0) };
        let next = (at + by) % 3;
        if next == 0 {
            self.pw_key = None;
            window.focus(&field);
        } else {
            self.pw_key = Some(next);
            window.focus(&self.pw_focus);
        }
        cx.notify();
    }

    fn password_card(&self, t: &Theme, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let prompt = self.t.password.as_ref()?;
        let name = prompt.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let narrow = self.clean && self.view.0 < 225.0;
        Some(
            div().absolute().inset_0().flex().items_center().justify_center().pb(px(self.top_h())).child(self.fit_clean_card("password-scroll", self.view.0,
                div()
                    .id("password")
                    .occlude()
                    .track_focus(&self.pw_focus)
                    .key_context("PwCard")
                    .on_action(cx.listener(|r, _: &TabNext, w, cx| r.pw_tab(1, w, cx)))
                    .on_action(cx.listener(|r, _: &TabPrev, w, cx| r.pw_tab(2, w, cx)))
                    .on_action(cx.listener(|r, _: &DialogRun, _, cx| match r.pw_key {
                        Some(1) => r.cancel_password(cx),
                        Some(2) => r.submit_password(cx),
                        _ => {}
                    }))
                    .on_mouse_down(MouseButton::Left, cx.listener(|r, _, _, _| r.pw_key = None))
                    // (Space on a button; not bound as a key, so the field still types spaces)
                    .on_key_down(cx.listener(|r, ev: &gpui::KeyDownEvent, _, cx| {
                        if ev.keystroke.key == "space" && r.pw_key.is_some() {
                            match r.pw_key {
                                Some(1) => r.cancel_password(cx),
                                _ => r.submit_password(cx),
                            }
                            cx.stop_propagation();
                        }
                    }))
                    .w(px(400.0))
                    .p(px(24.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .rounded(px(crate::theme::tokens::radius::WINDOW))
                    .bg(t.pill)
                    .border_1()
                    .border_color(t.stroke2)
                    .shadow(vec![BoxShadow { color: t.shadow2, offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.) }])
                    .child(div().flex().items_center().gap(px(8.0))
                        .child(icon("lock", 20.0, t.accent_fg))
                        .child(div().when(narrow, |d| d.flex_1().min_w_0()).font_family(DISPLAY_FONT).text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("This PDF is protected")))
                    .child(div().text_size(px(13.0)).line_height(px(20.0)).text_color(t.text2).child(format!("Enter the password to open {name}.")))
                    .child(
                        div()
                            .mt(px(8.0))
                            .h(px(32.0))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .rounded(px(crate::theme::tokens::radius::CONTROL))
                            .relative()
                            .bg(with_alpha(t.text, 0.05))
                            .border_1()
                            .border_color(if prompt.wrong { t.err } else { t.stroke2 })
                            .text_size(px(13.0))
                            .line_height(px(20.0))
                            .text_color(t.text)
                            .child(self.pw_input.clone())
                            .child(field_line(self.field_on[2] && !prompt.wrong, &t)),
                    )
                    .when(prompt.wrong, |d| d.child(error_line(t, "That password didn't work. Try again.", 12.0)))
                    .child(
                        div()
                            .mt(px(12.0))
                            .flex()
                            .justify_end()
                            .when(narrow, |r| r.flex_col())
                            .gap(px(8.0))
                            .child(key_ring(self.ghost("pw-cancel", t, 80.0, 32.0, true, false, "Esc".into(),
                                |c| div().px(px(12.0)).text_size(px(13.0)).text_color(c).child("Cancel").into_any_element(), cx,
                                |this, _, cx| this.cancel_password(cx)).when(narrow, |b| b.min_w_0()), self.pw_key == Some(1), crate::theme::tokens::radius::CONTROL, t))
                            .child(key_ring(
                                primary_look(
                                    div()
                                        .id("pw-open")
                                        .h(px(32.0))
                                        .px(px(20.0))
                                        .flex()
                                        .items_center()
                                        .when(narrow, |b| b.px(px(4.0)).justify_center()),
                                    t,
                                )
                                    .child("Open")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.submit_password(cx))),
                                self.pw_key == Some(2),
                                crate::theme::tokens::radius::CONTROL,
                                t,
                            )),
                    ),
            )),
        )
    }

    // ---- side panel ------------------------------------------------------------------------

    fn hide_side(&mut self) {
        self.side_timer = None;
        if let Some(p) = &mut self.t.photo && p.thumbs.cancel() && let Some(w) = &self.photo_worker {
            w.thumbnails(self.t.doc_id, Vec::new(), 0);
        }
        let side = &mut self.t.side;
        side.target = 0.0;
        side.t = 0.0;
        side.hovered = false;
        side.held = false;
        side.last_step = None;
    }

    fn sidebar_pref(&self) -> crate::settings::Sidebar {
        if self.t.photo.is_some() { self.settings.image_side } else { self.settings.pdf_side }
    }

    fn sidebar_open(&self) -> bool {
        self.sidebar_open[usize::from(self.t.photo.is_some())]
    }

    fn refresh_opening(&mut self) {
        let before = [self.settings.pdf_side, self.settings.image_side];
        self.settings.refresh_opening();
        for (images, old) in [false, true].into_iter().zip(before) {
            self.sidebar_changed(images, old);
        }
    }

    fn set_sidebar_pref(&mut self, images: bool, new: crate::settings::Sidebar) {
        let current = if images { &mut self.settings.image_side } else { &mut self.settings.pdf_side };
        let old = std::mem::replace(current, new);
        self.sidebar_changed(images, old);
    }

    fn sidebar_changed(&mut self, images: bool, old: crate::settings::Sidebar) {
        let new = if images { self.settings.image_side } else { self.settings.pdf_side };
        if old == new { return; }
        if !new.enabled {
            self.sidebar_open[usize::from(images)] = false;
        }
        if self.t.photo.is_some() == images && (!new.enabled || (!new.edge && !self.sidebar_docked())) {
            self.hide_side();
        }
        if !new.enabled {
            if !images { self.worker.thumbs(vec![]); }
            for i in 0..self.tabs.len() {
                self.with_tab(i, |r| {
                    if r.t.photo.is_some() != images { return; }
                    r.drop_thumbs();
                    if let Some(p) = &mut r.t.photo {
                        if p.thumbs.cancel() && let Some(w) = &r.photo_worker {
                            w.thumbnails(r.t.doc_id, Vec::new(), 0);
                        }
                        p.thumbs.clear(&mut r.to_drop);
                    }
                    r.t.side.sheets = None;
                });
            }
        }
    }

    /// Brings the side panel in (or keeps it) and starts the countdown to hiding it.
    fn poke_side(&mut self, cx: &mut Context<Self>) {
        if !self.sidebar_pref().enabled { return; }
        if let Some(photo) = &self.t.photo {
            if photo.folder.len() < 2 { return }
        } else {
            let Some(doc) = &self.t.doc else { return };
            if !self.t.side.outline_asked {
                self.t.side.outline_asked = true;
                self.worker.outline(self.t.doc_id);
            }
            if doc.pages.len() < 2 && self.t.side.outline.as_ref().is_none_or(|o| o.is_empty()) { return }
        }
        self.t.side.poked = Instant::now();
        if self.t.side.target < 1.0 {
            self.t.side.target = 1.0;
            cx.notify();
        }
        if self.side_timer.is_none() && !self.t.side.hovered && !self.t.side.held {
            self.side_timer = Some(cx.spawn(async move |this, cx| {
                let mut wait = HIDE_AFTER;
                loop {
                    cx.background_executor().timer(wait).await;
                    let next = this.update(cx, |r, cx| {
                        let remaining = HIDE_AFTER.saturating_sub(r.t.side.poked.elapsed());
                        if !remaining.is_zero() {
                            return Some(remaining);
                        }
                        if r.drag.is_some() {
                            return Some(Duration::from_millis(250));
                        }
                        r.t.side.target = 0.0;
                        r.side_timer = None;
                        cx.notify();
                        None
                    });
                    let Ok(Some(next)) = next else { break };
                    wait = next;
                }
            }));
        }
    }

    fn side_hover(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if !self.sidebar_pref().enabled { return }
        self.t.side.hovered = hovered;
        if hovered {
            self.side_timer = None;
            self.t.side.target = 1.0;
        } else {
            self.poke_side(cx);
        }
        cx.notify();
    }

    /// Moves the panel toward where it is heading: in with ease-out over ~0.2 s, away a little
    /// slower. Costs nothing while it rests.
    fn step_side(&mut self, window: &mut Window) {
        let s = &mut self.t.side;
        if s.t == s.target {
            s.last_step = None;
            return;
        }
        let now = Instant::now();
        let dt = s.last_step.map(|l| (now - l).as_secs_f32()).unwrap_or(1.0 / 60.0).clamp(0.001, 0.05);
        s.last_step = Some(now);
        let (show, hide) = if self.clean { (0.17, 0.16) } else { (0.20, 0.26) };
        s.t = if s.target > s.t { (s.t + dt / show).min(s.target) } else { (s.t - dt / hide).max(s.target) };
        window.request_animation_frame();
    }

    /// The size a page is drawn at in the panel (logical pixels).
    fn thumb_size(&self, page: usize) -> (f32, f32) {
        let (w, h) = self.t.doc.as_ref().and_then(|d| d.pages.get(page).copied()).unwrap_or((612.0, 792.0));
        let (w, h) = if self.t.rot % 2 == 1 { (h, w) } else { (w, h) };
        let k = (THUMB_BOX.0 / w).min(THUMB_BOX.1 / h);
        ((w * k).round().max(8.0), (h * k).round().max(8.0))
    }

    fn thumbnail_image(&mut self, page: usize, dimensions: (i32, i32), look: u8, missing: &mut Vec<ThumbnailRequest>) -> Option<Arc<RenderImage>> {
        let (w, h) = dimensions;
        match self.t.side.thumbs.get_mut(&(page as u32)) {
            Some(th) if th.w == w && th.h == h && th.look == look => {
                th.used = self.frame;
                Some(th.image.clone())
            }
            _ => {
                missing.push((self.t.doc_id, page as u32, w, h, look));
                None
            }
        }
    }

    fn request_thumbnails(&mut self, missing: Vec<ThumbnailRequest>) {
        if let Some(list) = self.t.side.thumbnail_requests(missing) {
            self.worker.thumbs(list);
        }
    }

    /// The rows the panel's page list shows: asks for the small pages it lacks.
    fn thumb_rows(&mut self, range: std::ops::Range<usize>, t: &Theme, scale: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let current = self.current_page();
        let look = self.look();
        let paper = self.paper_color();
        let mut missing = vec![];
        let rows: Vec<AnyElement> = range
            .clone()
            .map(|i| {
                let (w, h) = self.thumb_size(i);
                let (dw, dh) = ((w * scale).round() as i32, (h * scale).round() as i32);
                let image = self.thumbnail_image(i, (dw, dh), look, &mut missing);
                let here = i == current;
                let stroke = t.stroke2;
                div()
                    .id(("thumb", i))
                    .h(px(THUMB_ROW))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .group(ROW_GROUP)
                    .child(page_plate(t, here, w, h, paper, stroke, image, i + 1))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.go_to_page(i, cx)))
                    .into_any_element()
            })
            .collect();
        // a few rows beyond the view too, so scrolling the list shows pages at once
        let n = self.t.doc.as_ref().map(|d| d.pages.len()).unwrap_or(0);
        for i in range.end..(range.end + 3).min(n) {
            let (w, h) = self.thumb_size(i);
            let (dw, dh) = ((w * scale).round() as i32, (h * scale).round() as i32);
            if !self.t.side.thumbs.get(&(i as u32)).is_some_and(|th| th.w == dw && th.h == dh && th.look == look) {
                missing.push((self.t.doc_id, i as u32, dw, dh, look));
            }
        }
        self.request_thumbnails(missing);
        rows
    }

    /// The outline entry the reader is in: the last one starting at or before the current page.
    fn current_section(&self) -> Option<usize> {
        let items = self.t.side.outline.as_ref()?;
        let page = self.current_page() as u32;
        items.iter().rposition(|it| matches!(it.target, Some(Target::Page { page: p, .. }) if p <= page))
    }

    fn toc_rows(&mut self, range: std::ops::Range<usize>, t: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(items) = self.t.side.outline.clone() else { return vec![] };
        let here = self.current_section();
        range
            .filter_map(|i| items.get(i).map(|it| (i, it.clone())))
            .map(|(i, it)| {
                let current = here == Some(i);
                let tile = t.hover_tile(false, false);
                let target = it.target.clone();
                div()
                    .id(("toc", i))
                    .h(px(TOC_ROW))
                    .w_full()
                    .flex()
                    .items_center()
                    .pl(px(10.0 + it.depth as f32 * 12.0))
                    .pr(px(8.0))
                    .rounded(px(crate::theme::tokens::radius::CONTROL))
                    .text_size(px(12.5))
                    .text_color(if current { t.text } else { t.text2 })
                    .when(current, |d| t.in_use_tile().on(d).font_weight(FontWeight::SEMIBOLD))
                    .when(!current, move |d| d.hover(move |s| tile.on(s)))
                    .child(div().min_w_0().truncate().child(it.title.clone()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(tg) = target.clone() {
                            this.follow(tg, cx);
                        }
                    }))
                    .into_any_element()
            })
            .collect()
    }

    fn side_panel(&mut self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        if self.clean {
            return self.clean_thumbnail_strip(t, self.scale, self.view, false, cx);
        }
        if self.t.photo.is_some() {
            let w = thumbnail_strip::WIDTH.min(self.view.0).max(1.0);
            let (top, height) = self.strip_vertical(w, self.view.1);
            let bd = self.panel_glass("photos", (self.left, self.top_h() + top, w, height), t);
            let strip = self.clean_thumbnail_strip(t, self.scale, (w, height), true, cx);
            return glass_box(bd.as_ref(), t, theme::tokens::radius::WINDOW, self.scale)
                .id("photo-panel").absolute().left_0().top(px(top)).w(px(w)).h(px(height))
                .opacity(self.t.side.t)
                .on_hover(cx.listener(|r, hover: &bool, _, cx| r.side_hover(*hover, cx)))
                .child(strip).into_any_element();
        }
        let scale = self.scale;
        let e = 1.0 - (1.0 - self.t.side.t).powi(3); // ease-out
        let x = 12.0 - (1.0 - e) * (SIDE_W + 24.0);
        let pages = self.t.doc.as_ref().map(|d| d.pages.len()).unwrap_or(0);
        let has_toc = self.t.side.outline.as_ref().is_some_and(|o| !o.is_empty());
        let contents = self.t.side.contents && has_toc;
        let toc_len = self.t.side.outline.as_ref().map(|o| o.len()).unwrap_or(0);
        // keep the current page (or section) in the middle of the list while reading
        let current = self.current_page();
        if !self.t.side.hovered && self.t.side.followed != Some((current, contents)) {
            self.t.side.followed = Some((current, contents));
            if contents {
                if let Some(s) = self.current_section() {
                    self.t.side.toc.scroll_to_item(s, ScrollStrategy::Center);
                }
            } else {
                self.t.side.pages.scroll_to_item(current, ScrollStrategy::Center);
            }
        }
        // (a segmented choice: the chosen segment white on `fill`, D22; the other lit by the hover tile)
        let tab = |id: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>| {
            let (tile, fill) = (t.hover_tile(false, true), t.fill);
            div()
                .id(id)
                .flex_1()
                .h(px(26.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(crate::theme::tokens::radius::CONTROL))
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if on { t.fill_text } else { t.text2 })
                .when(on, move |d| d.bg(fill))
                .when(!on, move |d| d.hover(move |s| tile.on(s)))
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.t.side.contents = id == "tab-toc";
                    this.t.side.followed = None;
                    cx.notify();
                }))
        };
        let theme = t.clone();
        let theme2 = t.clone();
        let bottom = if self.view.0 >= 2.0 * (SIDE_W + 24.0) + 380.0 { 12.0 } else { 72.0 };
        // (on the family's drawn glass, D13: taken where it comes to rest, once, as it starts to
        // slide in; it slides with the panel)
        let bd = self.panel_glass("side", (self.left + 12.0, self.top_h() + 12.0, SIDE_W, (self.view.1 - 12.0 - bottom).max(1.0)), t);
        glass_box(bd.as_ref(), t, crate::theme::tokens::radius::WINDOW, self.scale)
            .id("side")
            .occlude()
            .absolute()
            // as far from the bottom as from the top; above the size bar only where they'd meet
            .top(px(12.0))
            .bottom(px(bottom))
            .left(px(x))
            .w(px(SIDE_W))
            .opacity(e)
            .flex()
            .flex_col()
            .p(px(6.0))
            .gap(px(4.0))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| this.side_hover(*hovered, cx)))
            .when(has_toc, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(px(2.0))
                        .p(px(2.0))
                        .rounded(px(crate::theme::tokens::radius::CARD))
                        .bg(t.hover)
                        .child(tab("tab-pages", "Pages", !contents, cx))
                        .child(tab("tab-toc", "Contents", contents, cx)),
                )
            })
            .child(
                div().flex_1().min_h_0().child(if contents {
                    uniform_list("toc", toc_len, cx.processor(move |this, range, _, cx| this.toc_rows(range, &theme2, cx)))
                        .track_scroll(self.t.side.toc.clone())
                        .size_full()
                        .into_any_element()
                } else {
                    uniform_list("pages", pages, cx.processor(move |this, range, _, cx| this.thumb_rows(range, &theme, scale, cx)))
                        .track_scroll(self.t.side.pages.clone())
                        .size_full()
                        .into_any_element()
                }),
            )
            .into_any_element()
    }

    /// Frees small pages beyond MAX_THUMBS, the least recently shown first.
    fn evict_thumbs(&mut self, window: &mut Window, cx: &mut App) {
        if self.t.side.thumbs.len() <= MAX_THUMBS {
            return;
        }
        let mut old: Vec<(u64, u32)> = self.t.side.thumbs.iter().map(|(p, th)| (th.used, *p)).collect();
        old.sort_unstable();
        for (_, p) in old.into_iter().take(self.t.side.thumbs.len() - MAX_THUMBS) {
            if let Some(th) = self.t.side.thumbs.remove(&p) {
                if self.flown_out() {
                    cx.drop_image(th.image, Some(window));
                } else {
                    let _ = window.drop_image(th.image);
                }
            }
        }
    }

    /// Something went wrong: said in red with the warning sign, wrapped, and kept until it is
    /// clicked away (or another note replaces it), so a path in it can be read and copied.
    pub(super) fn show_error(&mut self, text: String, cx: &mut Context<Self>) {
        self.rotation_hint = None;
        self.toast = Some(text.into());
        self.toast_error = true;
        self.toast_id += 1;
        cx.notify();
    }

    fn show_toast(&mut self, text: String, cx: &mut Context<Self>) {
        self.note_for(text, Duration::from_secs(4), cx);
    }

    fn note_for(&mut self, text: String, time: Duration, cx: &mut Context<Self>) {
        self.rotation_hint = None;
        self.toast = Some(text.into());
        self.toast_error = false;
        self.toast_id += 1;
        let id = self.toast_id;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            let _ = this.update(cx, |r, cx| {
                if r.toast_id == id {
                    r.toast = None;
                    r.rotation_hint = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn ask_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking {
            return;
        }
        let Some(hwnd) = backdrop::hwnd(window) else { return };
        self.close_menus();
        let owner = hwnd.0 as isize;
        self.asking = true;
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(dialog::open_file(owner));
        });
        cx.spawn(async move |this, cx| {
            let chosen = rx.recv_async().await.ok().flatten();
            let _ = this.update(cx, |r, cx| {
                r.asking = false;
                cx.notify(); // drain any Explorer requests, even on Cancel
                if let Some(p) = chosen {
                    r.open(p, cx);
                }
            });
        })
        .detach();
    }

    fn ask_print(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form_leave(cx);
        if self.t.doc.is_none() && self.t.photo.as_ref().is_none_or(|p| p.image.is_none()) { return }
        if self.printing || self.asking || (self.t.photo.is_some() && !self.photo_ready()) {
            return;
        }
        if self.t.doc.as_ref().is_some_and(|d| !d.can_print) {
            self.show_toast("This PDF doesn't allow printing".into(), cx);
            return;
        }
        let _ = window;
        if self.print.is_some() {
            self.close_print(cx);
        } else {
            self.open_print(cx);
        }
    }

    fn view_dev(&self) -> (f64, f64) {
        ((self.view.0 * self.scale).round() as f64, (self.view.1 * self.scale).round() as f64)
    }

    fn current_page(&self) -> usize {
        match &self.t.layout {
            Some((_, l)) => l.shown(self.t.scroll.1, f64::from(self.margin_top() * self.scale), self.view_dev().1),
            None => 0,
        }
    }

    fn scroll_limit(&self, l: &Layout, vh: f64) -> f64 {
        if self.clean && self.t.photo.is_none() && !self.clean_zone && self.clean_work_height > 0 {
            l.paper_scroll_limit(self.clean_work_height)
        } else {
            l.max_scroll(0, vh as i32).1
        }
    }

    fn clamp(&self, s: (f64, f64)) -> (f64, f64) {
        let Some((_, l)) = &self.t.layout else { return (0.0, 0.0) };
        let (vw, vh) = self.view_dev();
        let mx = (f64::from(l.width) - vw).max(0.0);
        let my = self.scroll_limit(l, vh);
        let (top, bottom) = if self.clean { self.clean_padding } else { (0, 0) };
        (s.0.clamp(0.0, mx), s.1.clamp(-f64::from(top), my + f64::from(bottom)))
    }

    /// Scroll by (dx, dy) device pixels; `smooth` glides there (wheel notches, keys).
    fn scroll_by(&mut self, dx: f64, dy: f64, smooth: bool, cx: &mut Context<Self>) {
        // (a zoom still gliding lands first: the scroll is from where the pages will be)
        self.finish_page_glide();
        let from = if smooth { self.t.target.unwrap_or(self.t.scroll) } else { self.t.scroll };
        self.scroll_to((from.0 + dx, from.1 + dy), smooth, cx);
    }

    fn scroll_to(&mut self, to: (f64, f64), smooth: bool, cx: &mut Context<Self>) {
        let to = self.clamp(to);
        if !smooth && to != self.t.scroll {
            self.show_clean_scroll(Instant::now(), cx);
        }
        if smooth {
            self.t.target = Some(to);
        } else {
            self.t.target = None;
            self.t.scroll = to;
        }
        cx.notify();
    }

    /// A step of zoom (keys, buttons, a notch of the wheel with Ctrl): the pages glide there,
    /// the point `at` (or the middle) keeping its place.
    fn zoom_to(&mut self, zoom: f32, at: Option<(f64, f64)>, cx: &mut Context<Self>) {
        if self.t.photo.is_some() { self.photo_zoom(zoom, at, cx); return }
        if self.clean && self.zoom_paper(Some(zoom), cx) { return }
        let Some(anchor) = self.zoom_anchor(at) else { return };
        self.glide_page(zoom.clamp(layout::MIN_ZOOM, self.zoom_cap()), anchor, Fit::Free, cx);
    }

    /// A touchpad's zooming (or a wheel that turns freely) with Ctrl: the pages follow at once,
    /// scaled as they are; they are drawn anew once the fingers have rested.
    fn zoom_by(&mut self, factor: f32, at: (f64, f64), cx: &mut Context<Self>) {
        if self.clean && self.zoom_paper(Some(self.t.zoom * factor), cx) { return }
        let Some(anchor) = self.zoom_anchor(Some(at)) else { return };
        self.page_glide = None;
        self.t.anchor = Some(anchor);
        self.t.zoom = (self.t.zoom * factor).clamp(layout::MIN_ZOOM, self.zoom_cap());
        self.t.fit = Fit::Free;
        let now = Instant::now();
        self.tiles_wait = Some(now + PINCH_REST);
        self.tiles_hold = Some(now + PINCH_REST + TILES_HOLD);
        cx.notify();
    }

    /// The point a zoom keeps in place: under `at` (or the middle of the view). A glide turned
    /// about the same place keeps to its point, so a run of steps does not creep.
    fn zoom_anchor(&mut self, at: Option<(f64, f64)>) -> Option<Anchor> {
        let (_, l) = self.t.layout.as_ref()?;
        let (vw, vh) = self.view_dev();
        let (ax, ay) = at.unwrap_or((vw / 2.0, vh / 2.0));
        let base = self.t.target.take().unwrap_or(self.t.scroll);
        self.t.scroll = base;
        let kept = self.page_glide.as_ref().map(|g| g.anchor).filter(|a| (a.view_x - ax).abs() < 1.0 && (a.view_y - ay).abs() < 1.0);
        kept.or_else(|| Anchor::at(l, base, ax, ay))
    }

    /// The largest zoom this document's length allows.
    fn zoom_cap(&self) -> f32 {
        let turned = self.t.rot % 2 == 1;
        self.t.doc.as_ref().map_or(layout::MAX_ZOOM, |doc| {
            layout::max_zoom_for(if turned { doc.wide_sum } else { doc.tall }, doc.pages.len(), self.scale)
        })
    }

    /// The zoom a fit comes to in this view, for the page shown (or the one being gone to).
    fn fit_zoom_of(&self, fit: Fit) -> Option<f32> {
        let doc = self.t.doc.as_ref()?;
        let shown = match (&self.t.layout, self.t.target) {
            (Some((_, l)), Some(t)) => l.shown(t.1, f64::from(self.margin_top() * self.scale), self.view_dev().1),
            _ => self.current_page(),
        };
        let turned = self.t.rot % 2 == 1;
        let page = *doc.pages.get(shown.min(doc.pages.len().checked_sub(1)?))?;
        let page = if turned { (page.1, page.0) } else { page };
        let (vw, vh) = self.view;
        let zoom = match fit {
            Fit::Width => layout::fit_width(&[(if turned { doc.tallest } else { doc.widest }, 1.0)], vw),
            Fit::Page => layout::fit_page(page, vw, vh),
            Fit::Free => self.t.zoom,
        };
        Some(zoom.min(self.zoom_cap()))
    }

    fn set_fit(&mut self, fit: Fit, cx: &mut Context<Self>) {
        if self.t.photo.is_some() { self.photo_fit(cx); return }
        if self.clean && self.zoom_paper(if fit == Fit::Page { None } else { Some(self.t.zoom) }, cx) { return }
        // keep the page in view, its top at the top of the window
        let anchor = self.t.layout.is_some().then(|| Anchor {
            page: self.current_page(),
            fx: 0.5,
            fy: 0.0,
            view_x: self.view_dev().0 / 2.0,
            view_y: (self.margin_top() * self.scale) as f64,
        });
        self.t.target = None;
        match (anchor, self.fit_zoom_of(fit)) {
            (Some(anchor), Some(zoom)) if !self.clean => self.glide_page(zoom, anchor, fit, cx),
            _ => {
                self.page_glide = None;
                self.t.anchor = anchor;
                self.t.fit = fit;
                cx.notify();
            }
        }
    }

    /// Starts (or turns) a PDF's glide to `zoom`, ending in `fit`. One already running goes on
    /// from where it is: several steps in a row are one movement.
    fn glide_page(&mut self, zoom: f32, anchor: Anchor, fit: Fit, cx: &mut Context<Self>) {
        let from = self.t.zoom;
        self.t.target = None;
        trace::zoom(|| format!("pages glide to {zoom:.5} from {from:.5}"));
        if self.clean || (zoom / from.max(0.0001) - 1.0).abs() < 0.001 {
            // (there already: only the fit, and the page's place, may change; and no glide
            // in clean view)
            self.page_glide = None;
            self.t.zoom = zoom;
            self.t.fit = fit;
            self.t.anchor = Some(anchor);
        } else {
            // (one running goes on at its speed)
            let (vel, clock) = match self.page_glide.take() {
                Some(g) if g.doc == self.t.doc_id && g.view == self.view => (g.vel, g.clock),
                _ => (0.0, photos::GlideClock::new()),
            };
            self.page_glide = Some(PageGlide {
                doc: self.t.doc_id,
                now: 1.0 / f64::from(from.max(0.0001)),
                vel,
                to: zoom,
                anchor,
                fit,
                clock,
                view: self.view,
                rest: None,
            });
            self.t.fit = Fit::Free;
            self.tiles_wait = None;
            self.tiles_hold = Some(Instant::now() + Duration::from_secs_f32(photos::GLIDE) + TILES_HOLD);
        }
        cx.notify();
    }

    /// Ends a PDF's glide at once, where it was going (something else moves the pages now).
    fn finish_page_glide(&mut self) {
        let Some(g) = self.page_glide.take() else { return };
        self.t.zoom = g.to;
        self.t.fit = g.fit;
        self.t.target = None;
        match g.rest {
            // (the layout it lands in is there already: what follows starts from its scroll)
            Some((rest, scroll)) if g.doc == self.t.doc_id && g.view == self.view => {
                let key = LayoutKey {
                    doc: g.doc,
                    zoom: g.to.to_bits(),
                    scale: self.scale.to_bits(),
                    view_w: self.view_dev().0 as i32,
                    rot: self.t.rot,
                    tight: false,
                };
                self.t.layout = Some((key, rest));
                self.t.scroll = scroll;
                self.t.anchor = None;
            }
            _ => self.t.anchor = Some(g.anchor),
        }
    }

    /// Moves a PDF's gliding zoom on by this frame (the layout that follows places the pages).
    /// Whether one did.
    fn step_page_glide(&mut self, window: &mut Window) -> bool {
        let Some(g) = self.page_glide.as_mut() else { return false };
        if g.doc != self.t.doc_id || self.clean || self.clean_anim.is_some() {
            self.page_glide = None;
            return false;
        }
        // (the window changed under it: it lands at once, and a fit is worked out for the new size)
        let b = 1.0 / f64::from(g.to.max(0.0001));
        let last = g.view != self.view || {
            let (e, v) = photos::spring(g.now - b, g.vel, g.clock.tick());
            g.now = b + e;
            g.vel = v;
            // (how far off and how fast, in screen pixels across the view)
            let px = f64::from(self.view.0 * self.scale) / b;
            photos::at_rest(e * px, v * px)
        };
        self.t.anchor = Some(g.anchor);
        self.t.target = None;
        if last {
            trace::zoom(|| format!("pages glide ends {:.5}", g.to));
            self.t.zoom = g.to;
            self.t.fit = g.fit;
            self.page_glide = None;
            return true;
        }
        self.t.zoom = (1.0 / g.now) as f32;
        self.t.fit = Fit::Free;
        trace::zoom(|| format!("pages glide zoom {:.5}", self.t.zoom));
        window.request_animation_frame();
        true
    }

    /// The tiles to have ready for a layout at a scroll (see `page_tiles`), nearest the middle
    /// of the view first: those not here yet and those to draw again. Those here count as used.
    fn tile_wishes(&mut self, l: &Layout, scroll: (f64, f64), look: u8) -> Vec<(i64, TileReq)> {
        let (vw, vh) = self.view_dev();
        let (sx, sy) = (scroll.0.floor() as i32, scroll.1.floor() as i32);
        let (vwi, vhi) = (vw as i32, vh as i32);
        let ahead = vhi / 2;
        let visible = l.visible(sy, sy + vhi);
        let (cx_, cy_) = (sx + vwi / 2, sy + vhi / 2);
        let mut want = vec![];
        for i in l.visible(sy - ahead, sy + vhi + ahead) {
            let p = l.pages[i];
            for (tx, ty, (x, y, w, h), on_screen) in page_tiles(p, (sx, sy), (vwi, vhi), visible.contains(&i)) {
                let key = TileKey { doc: self.t.doc_id, page: i as u32, page_w: p.w as u32, page_h: p.h as u32, tx, ty, look };
                let dist = ((p.x + x + w / 2 - cx_) as i64).abs() + ((p.y + y + h / 2 - cy_) as i64).abs();
                let prio = if on_screen { dist } else { 1_000_000_000 + dist };
                match self.tiles.get_mut(&key) {
                    Some(t) => {
                        t.used = self.frame;
                        if on_screen && !t.warm && self.warm.len() < WARM_PER_FRAME {
                            t.warm = true;
                            self.warm.push(t.image.clone());
                        }
                        if self.stale.contains(&key) && self.failed.get(&key).is_none_or(|&n| n < 2) {
                            want.push((prio, TileReq { key, x, y, w, h }));
                        }
                    }
                    None if self.failed.get(&key).is_none_or(|&n| n < 2) => want.push((prio, TileReq { key, x, y, w, h })),
                    None => {}
                }
            }
        }
        want
    }

    fn page_step(&mut self, dir: i32, cx: &mut Context<Self>) {
        if self.t.photo.is_some() { self.photo_step(dir, cx); return }
        self.finish_page_glide();
        let (_, vh) = self.view_dev();
        let (x, y) = self.t.target.unwrap_or(self.t.scroll);
        let margin = f64::from(self.margin_top() * self.scale);
        // (whole pages: from top to top, or each step would cut them a little further on)
        let (room, each) = if self.clean && !self.clean_zone && self.clean_work_height > 0 {
            (f64::from(self.clean_work_height), true)
        } else if !self.clean && self.t.fit == Fit::Page {
            (f64::INFINITY, true)
        } else {
            (vh, false)
        };
        match self.t.layout.as_ref().and_then(|(_, l)| l.page_stop(y, margin, room, dir, each)) {
            Some(y) => self.scroll_to((x, y), true, cx),
            None => self.scroll_by(0.0, dir as f64 * (vh * 0.9).max(1.0), true, cx),
        }
    }

    fn go_to_page(&mut self, page: usize, cx: &mut Context<Self>) {
        self.finish_page_glide();
        let Some((_, l)) = &self.t.layout else { return };
        let Some(p) = l.pages.get(page) else { return };
        let y = p.y as f64 - (self.margin_top() * self.scale) as f64;
        let x = self.t.target.unwrap_or(self.t.scroll).0;
        self.scroll_to((x, y), true, cx);
    }

    fn sideways(&mut self, dir: i32, cx: &mut Context<Self>) {
        if self.t.photo.is_some() { self.photo_step(dir, cx); return }
        // (the page shown, not the widest in the document: a wide sheet further on doesn't count)
        let page = self.current_page();
        let wide = self.t.layout.as_ref().and_then(|(_, l)| l.pages.get(page)).is_some_and(|p| f64::from(p.w) > self.view_dev().0);
        if wide {
            self.scroll_by(dir as f64 * (LINE * 2.0 * self.scale) as f64, 0.0, true, cx);
        } else {
            let p = self.current_page() as i64 + dir as i64;
            if p >= 0 {
                self.go_to_page(p as usize, cx);
            }
        }
    }

    /// A wheel event as notches turned (away from the hand: positive), and whether it is fine:
    /// from a touchpad or a wheel that turns freely. Those send small parts of a notch many
    /// times a second, where a mouse's wheel clicks whole ones.
    fn wheel_notches(&mut self, ev: &ScrollWheelEvent) -> Option<(f32, bool)> {
        let lines = match ev.delta {
            ScrollDelta::Lines(l) => l.y,
            ScrollDelta::Pixels(p) => f32::from(p.y) / LINE,
        };
        let notches = lines / wheel_lines();
        if notches == 0.0 || !notches.is_finite() {
            return None;
        }
        let whole = (notches - notches.round()).abs() < 0.02;
        let now = Instant::now();
        // (a whole notch among a touchpad's small turns is still the touchpad)
        let fine = !whole || self.wheel_fine.is_some_and(|at| now - at < WHEEL_RUN);
        if !whole {
            self.wheel_fine = Some(now);
        }
        Some((notches, fine))
    }

    fn on_wheel(&mut self, ev: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.clean_open_pending() { return }
        if self.t.photo.is_some() {
            let Some((notches, _)) = self.wheel_notches(ev) else { return };
            // The wheel (a notch, or a touchpad's part of one) zooms at once, a tenth a notch,
            // as Skyshot's pins do: no glide, so the photo never lags behind the hand.
            let factor = WHEEL_STEP.powf(notches);
            let at = self.photo_pointer(ev.position);
            self.photo_zoom_by(factor, at, cx);
            return;
        }
        if self.t.doc.is_none() {
            return;
        }
        let d = ev.delta.pixel_delta(px(LINE));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        let turn = self.wheel_notches(ev);
        if ev.modifiers.control {
            if let Some((notches, _)) = turn {
                // (at once, a tenth a notch, as for photos: the pages stretched until the wheel rests)
                let factor = WHEEL_STEP.powf(notches);
                let at = (
                    ((f32::from(ev.position.x) - self.left) * self.scale) as f64,
                    ((f32::from(ev.position.y) - self.top_h()) * self.scale) as f64,
                );
                self.zoom_by(factor, at, cx);
            }
            return;
        }
        // a mouse's notches glide and go faster when kept turning; a touchpad (it sends small
        // parts of a notch, many a second) is followed as it is
        let smooth = !turn.is_some_and(|(_, fine)| fine);
        let mut dy = dy;
        if smooth && dy != 0.0 {
            let now = Instant::now();
            let n = match self.wheel_run {
                Some((at, down, n)) if now - at <= WHEEL_RUN && down == (dy < 0.0) => n + 1,
                _ => 1,
            };
            self.wheel_run = Some((now, dy < 0.0, n));
            if self.settings.fast_wheel {
                dy *= wheel_boost(n);
            }
        }
        self.scroll_by(-(dx * self.scale) as f64, -(dy * self.scale) as f64, smooth, cx);
    }

    fn on_doc_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.clean_open_pending() { return }
        window.focus(&self.focus);
        // Alt + drag anywhere moves the window (the way to move one in clean view without the grip)
        if ev.modifiers.alt {
            self.start_window_move();
            return;
        }
        self.menu = None;
        if self.t.photo.is_some() {
            if ev.click_count == 2 {
                self.drag = None;
                // (by where the zoom is going: a second double click during the glide turns back)
                let actual = self.zoom_glide.is_some() || self.t.fit == Fit::Free;
                if actual && (self.zoom_goal() - 1.0).abs() < 0.001 { self.photo_fit(cx); }
                else { self.photo_zoom(1.0, Some(self.photo_pointer(ev.position)), cx); }
            } else if (self.clean && !ev.modifiers.shift && !window.is_maximized())
                || (!self.clean && self.photo_fits_view() && !window.is_maximized()) {
                // Shift-drag pans a zoomed image when a clean window owns the plain drag.
                self.start_window_move();
            } else {
                // (a glide lands at once: the drag starts from where the photo was going)
                self.finish_glide();
                self.drag = Some(Drag::Pan { mouse: (ev.position.x.into(), ev.position.y.into()), scroll: self.t.scroll });
                self.t.target = None;
                cx.notify();
            }
            return;
        }
        if self.t.doc.is_none() {
            return;
        }
        // (a glide lands at once: the press is on the pages where they were going)
        self.finish_page_glide();
        let pos: (f32, f32) = (ev.position.x.into(), ev.position.y.into());
        // count presses in a row by Windows' double-click time and distance
        let now = Instant::now();
        let limit = Duration::from_millis(unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() } as u64);
        let count = match self.clicks {
            Some((t, at, n)) if now - t <= limit && (pos.0 - at.0).abs() <= 4.0 && (pos.1 - at.1).abs() <= 4.0 => n + 1,
            _ => 1,
        };
        self.clicks = Some((now, pos, count));
        if count <= 2 && !ev.modifiers.shift && self.note_under(pos).is_some() {
            // The first click of a double-click must not follow a link under the text.
            window.prevent_default();
            self.press = None;
            if count == 2 { self.begin_note(Some(pos), window, cx); }
            return;
        }
        let hit = self.page_point(pos.0, pos.1, false);
        if hit.is_none() && count == 1 && !ev.modifiers.shift && !window.is_maximized() {
            // the grey round the pages: holding it moves the window (as a photo's)
            self.form_leave(cx);
            self.t.selection = None;
            self.start_window_move();
            return;
        }
        let layer = hit.and_then(|(p, _, _)| self.t.layers.get(&(p as u32)).cloned());
        if let (Some((page, fx, fy)), Some((fp, 4, rect))) = (hit, self.t.form_focus) {
            if page as u32 == fp {
                let field = crate::select::Field { rect, kind: 4, read_only: false };
                if self.form_press(fp, fx, fy, field, &ev.modifiers, cx) {
                    return;
                }
            }
        }
        if let (Some((page, fx, fy)), Some(layer)) = (hit, &layer) {
            if let Some(field) = layer.field_at(fx, fy) {
                if self.form_press(page as u32, fx, fy, field, &ev.modifiers, cx) {
                    return;
                }
            }
        }
        self.form_leave(cx);
        if let (Some((page, fx, fy)), Some(layer)) = (hit, layer) {
            let page = page as u32;
            if let Some(link) = layer.link_at(fx, fy).filter(|_| count == 1 && !ev.modifiers.shift) {
                // a link: followed on release, unless the page is dragged
                self.press = Some((link.target.clone(), pos));
            } else if let Some(i) = layer.char_at(fx, fy) {
                let (a, b) = match count {
                    2 => layer.word_at(i),
                    n if n >= 3 => layer.line_at(i),
                    _ => {
                        let c = Caret { page, pos: layer.caret_near(fx, fy) };
                        match self.t.selection.filter(|_| ev.modifiers.shift) {
                            Some(s) => self.t.selection = Some(Selection { anchor: s.anchor, focus: c }),
                            None => self.t.selection = Some(Selection { anchor: c, focus: c }),
                        }
                        self.drag = Some(Drag::Select);
                        self.t.target = None;
                        cx.notify();
                        return;
                    }
                };
                self.t.selection = Some(Selection { anchor: Caret { page, pos: a }, focus: Caret { page, pos: b } });
                cx.notify();
                return;
            }
        }
        if self.press.is_none() && !ev.modifiers.shift {
            self.t.selection = None;
        }
        self.drag = Some(Drag::Pan { mouse: pos, scroll: self.t.scroll });
        self.t.target = None;
        cx.notify();
    }

    fn on_up(&mut self, ev: &gpui::MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let pos: (f32, f32) = (ev.position.x.into(), ev.position.y.into());
        if let Some(Drag::Field { page }) = self.drag {
            self.form_pointer(page, pos.0, pos.1, true);
            self.drag = None;
            cx.notify();
            return;
        }
        if let Some((target, at)) = self.press.take() {
            if (pos.0 - at.0).abs() < 4.0 && (pos.1 - at.1).abs() < 4.0 {
                self.drag = None;
                self.follow(target, cx);
                cx.notify();
                return;
            }
        }
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    /// Without a button held: what's under the pointer (text, a link) for its shape.
    fn update_hover(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        let hover = self.hover_at(x, y);
        if hover != self.hover {
            self.hover = hover;
            cx.notify();
        }
    }

    fn hover_at(&self, x: f32, y: f32) -> Hover {
        let mut hover = Hover::None;
        let inside = x >= self.left && x < self.left + self.view.0;
        if inside && self.t.doc.is_some() && y > self.top_h() && self.menu.is_none() && self.t.password.is_none() {
            if let Some((p, fx, fy)) = self.page_point(x, y, false) {
                if let Some(layer) = self.t.layers.get(&(p as u32)) {
                    let fillable = self.t.doc.as_ref().is_some_and(|d| d.forms == 1 && d.can_fill);
                    if let Some(field) = layer.field_at(fx, fy).filter(|_| fillable) {
                        hover = Hover::Field(if field.read_only { 0 } else { field.kind });
                    } else if let Some(link) = layer.link_at(fx, fy) {
                        hover = Hover::Link(match &link.target {
                            Target::Uri(u) => Some(u.clone()),
                            Target::Page { page, .. } => Some(format!("Page {}", page + 1)),
                        });
                    } else if layer.char_at(fx, fy).is_some() {
                        hover = Hover::Text;
                    }
                }
            }
        }
        hover
    }

    fn on_bar_down(&mut self, ev: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        // (the press is the bar's: the page under it would take it for a pan and drop the thumb)
        cx.stop_propagation();
        self.finish_page_glide();
        let (Some(bar), Some((_, l))) = (self.t.bar, &self.t.layout) else { return };
        let y = f32::from(ev.position.y) - self.top_h();
        if y >= bar.top && y <= bar.top + bar.len {
            self.drag = Some(Drag::Thumb { grab: y - bar.top });
        } else {
            // jump so that the thumb's middle comes under the pointer
            let (_, vh) = self.view_dev();
            let max = self.scroll_limit(l, vh);
            let f = ((y - bar.len / 2.0 - BAR_PAD) / (bar.track - bar.len).max(1.0)).clamp(0.0, 1.0) as f64;
            self.drag = Some(Drag::Thumb { grab: bar.len / 2.0 });
            let x = self.t.scroll.0;
            self.scroll_to((x, f * max), false, cx);
        }
        cx.notify();
    }

    fn on_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let pos: (f32, f32) = (ev.position.x.into(), ev.position.y.into());
        if self.print.is_some() {
            return;
        }
        let Some(drag) = self.drag else {
            self.update_hover(pos.0, pos.1, cx);
            if self.sidebar_pref().enabled && self.sidebar_pref().edge && !self.sidebar_docked()
                && self.sidebar_t == 0.0 && !self.more && self.menu.is_none() && !self.tab_menu
                && pos.1 > self.top_h() && !self.clean_controls_blocked()
                && ((pos.0 >= self.left && pos.0 < self.left + 16.0)
                    || (pos.0 >= self.win.0 - 16.0 && pos.0 < self.win.0
                        && self.sidebar_fed() && self.right_edge_opens_strip(window))) {
                self.poke_side(cx);
            }
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            self.press = None;
            cx.notify();
            return;
        }
        if let Some((_, at)) = &self.press {
            if (pos.0 - at.0).abs() >= 4.0 || (pos.1 - at.1).abs() >= 4.0 {
                self.press = None;
            }
        }
        match drag {
            Drag::Field { page } => self.form_pointer(page, pos.0, pos.1, false),
            Drag::Divider => {
                // (the panes share what the sidebar's column leaves)
                let column = self.sidebar_width();
                let w = (self.win.0 - column - DIVIDER_W).max(1.0);
                if let Some(s) = &mut self.split {
                    s.ratio = ((pos.0 - column - DIVIDER_W / 2.0) / w).clamp(0.2, 0.8);
                }
                cx.notify();
            }
            Drag::Select => {
                // past the top or bottom edge: scroll along
                let edge = 28.0;
                let bottom = self.top_h() + self.view.1;
                if pos.1 < self.top_h() + edge {
                    self.scroll_by(0.0, -((self.top_h() + edge - pos.1) * self.scale) as f64, false, cx);
                } else if pos.1 > bottom - edge {
                    self.scroll_by(0.0, ((pos.1 - (bottom - edge)) * self.scale) as f64, false, cx);
                }
                if let Some((p, fx, fy)) = self.page_point(pos.0, pos.1, true) {
                    if let (Some(layer), Some(sel)) = (self.t.layers.get(&(p as u32)), self.t.selection.as_mut()) {
                        sel.focus = Caret { page: p as u32, pos: layer.caret_near(fx, fy) };
                    }
                }
                cx.notify();
            }
            Drag::Pan { mouse, scroll } => {
                let dx = (f32::from(ev.position.x) - mouse.0) * self.scale;
                let dy = (f32::from(ev.position.y) - mouse.1) * self.scale;
                self.scroll_to((scroll.0 - dx as f64, scroll.1 - dy as f64), false, cx);
            }
            Drag::Thumb { grab } => {
                let (Some(bar), Some((_, l))) = (self.t.bar, &self.t.layout) else { return };
                let (_, vh) = self.view_dev();
                let max = self.scroll_limit(l, vh);
                let y = f32::from(ev.position.y) - self.top_h() - grab - BAR_PAD;
                let f = (y / (bar.track - bar.len).max(1.0)).clamp(0.0, 1.0) as f64;
                let x = self.t.scroll.0;
                self.scroll_to((x, f * max), false, cx);
            }
        }
    }

    fn cycle_theme(&mut self, cx: &mut Context<Self>) {
        self.settings.theme = self.settings.theme.next();
        self.system_light = backdrop::system_light();
        self.applied = None;
        self.settings.zoom = self.zoom_setting();
        self.settings.save();
        let name = self.settings.theme.name();
        self.show_toast(format!("Theme: {name}"), cx);
    }

    // ---- each frame --------------------------------------------------------------------------

    /// Glides the scroll position toward its target (frame-rate independent).
    fn step_animation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.t.target else {
            self.t.last_step = None;
            return;
        };
        let now = Instant::now();
        if t != self.t.scroll {
            self.show_clean_scroll(now, cx);
        }
        let dt = self.t.last_step.map(|l| (now - l).as_secs_f64()).unwrap_or(1.0 / 60.0).clamp(0.001, 0.05);
        self.t.last_step = Some(now);
        let k = 1.0 - (-dt * 18.0).exp();
        let (dx, dy) = (t.0 - self.t.scroll.0, t.1 - self.t.scroll.1);
        if dx.abs() < 0.5 && dy.abs() < 0.5 {
            self.t.scroll = t;
            self.t.target = None;
            self.t.last_step = None;
        } else {
            self.t.scroll = (self.t.scroll.0 + dx * k, self.t.scroll.1 + dy * k);
            window.request_animation_frame();
        }
    }

    /// Lays the document out for this frame, works out which tiles are needed, asks the PDF
    /// thread for the missing ones and returns what to paint.
    fn prepare(&mut self, window: &mut Window, want_all: &mut Vec<(i64, TileReq)>) -> (Vec<PaintPage>, Option<Bar>, VisibleTiles) {
        if !self.background {
            self.step_zoom_cover(window);
        }
        if self.t.photo.is_some() {
            if !self.background {
                self.step_zoom_glide(window);
            }
            self.prepare_photo(window);
            let ready = self.t.photo.as_ref().is_some_and(|p| p.image.is_some()) && self.t.layout.is_some()
                && (!self.clean || self.paper_window.is_some() || self.paper_unavailable);
            return (vec![], None, if ready { VisibleTiles::Complete } else { VisibleTiles::Pending });
        }
        let live = !self.background;
        let glided = live && self.step_page_glide(window);
        let sized = live && std::mem::replace(&mut self.tiles_view, self.view) != self.view;
        let Some(doc) = &self.t.doc else {
            return (vec![], None, VisibleTiles::Pending);
        };
        let scale = self.scale;
        let (vw, vh) = self.view_dev();
        let current = self.current_page();
        let turned = self.t.rot % 2 == 1;
        let look = self.look();
        let tight = self.clean && self.paper_window.is_some() && !self.background;
        let resizing = tight && self.paper_window.as_ref().is_some_and(|paper| paper.resizing());
        let paper_width = if tight { self.clean_width((vw as i32).max(1)) } else { 0 };
        let page = doc.pages[current.min(doc.pages.len() - 1)];
        let page = if turned { (page.1, page.0) } else { page };
        self.t.zoom = if tight {
            paper_width as f32 / (page.0 * layout::PT_TO_PX * scale)
        } else if let Some(zoom) = self.exit_zoom() {
            zoom
        } else {
            self.fit_zoom_of(self.t.fit).unwrap_or(self.t.zoom)
        };
        // The window can change width on every animation frame while every sheet remains
        // exactly its original size. The screen anchor supplies that frame's translation.
        let mut key = LayoutKey { doc: self.t.doc_id, zoom: if tight { paper_width as u32 } else { self.t.zoom.to_bits() },
            scale: scale.to_bits(), view_w: if tight { paper_width } else { vw as i32 }, rot: self.t.rot, tight };
        // the pages one under another at a zoom (turned, if the view is)
        let column = |zoom: f32| {
            let widest = if turned { doc.tallest } else { doc.widest };
            Rc::new(layout::column(&doc.pages, turned, widest, zoom, scale, vw as i32))
        };
        // Fit page on sheets of different sizes: the page shown has just become another. Where a
        // glide is going decides, so the zoom changes once and the glide still arrives.
        let mut refit = None;
        if let Some((k, old)) = &self.t.layout && !tight && !glided && self.t.fit == Fit::Page
            && self.t.anchor.is_none() && self.clean_anim.is_none()
            && *k != key && (LayoutKey { zoom: key.zoom, ..*k }) == key
        {
            let new = column(self.t.zoom);
            let place = |y: f64| old.refit(&new, y, f64::from(layout::TOP * scale), (vw, vh));
            let goal = self.t.target.map(|t| place(t.1));
            refit = match goal {
                Some(goal) => goal.map(|y| (place(self.t.scroll.1).unwrap_or(y), Some(y))),
                None => place(self.t.scroll.1).map(|y| (y, None)),
            };
            if refit.is_none() {
                self.t.zoom = f32::from_bits(k.zoom);
                key = *k;
            }
        }
        if self.t.layout.as_ref().map(|(k, _)| *k) != Some(key) {
            let new = if tight { Rc::new(layout::paper_layout(&doc.pages, turned, paper_width, scale)) } else { column(self.t.zoom) };
            // A fit following the window (it or the sidebar being sized): the pages are scaled as
            // they are until that rests, rather than drawn anew at every size on the way.
            let follows = |k: &LayoutKey| k.doc == key.doc && k.zoom != key.zoom && k.rot == key.rot && k.scale == key.scale && !k.tight;
            if sized && !glided && !tight && self.clean_anim.is_none() && self.t.fit != Fit::Free
                && self.t.layout.as_ref().is_some_and(|(k, _)| follows(k))
            {
                let now = Instant::now();
                self.tiles_wait = Some(now + RESIZE_REST);
                self.tiles_hold = Some(now + RESIZE_REST + TILES_HOLD);
            }
            if let Some((y, goal)) = refit {
                let x = f64::from((new.width - vw as i32).max(0) / 2);
                self.t.scroll = (x, y);
                self.t.target = goal.map(|y| (x, y));
            } else if let Some((old_key, old)) = &self.t.layout {
                if let Some(a) = self.t.anchor.take().or_else(|| {
                    if old_key.doc != key.doc || self.t.scroll.1 < 1.0 {
                        None
                    } else {
                        Anchor::at(old, self.t.scroll, vw / 2.0, 0.0)
                    }
                }) {
                    self.t.scroll = a.scroll_in(&new);
                    self.t.target = None;
                }
            }
            if self.t.layout.is_none() {
                if let Some((page, f)) = self.t.restore.take() {
                    if let Some(p) = new.pages.get(page) {
                        self.t.scroll.1 = p.y as f64 + f * p.h as f64 - (self.margin_top() * scale) as f64;
                        self.t.target = None;
                    }
                }
            }
            if !tight && self.t.fit == Fit::Page && self.clean_anim.is_none() {
                // Mixed sheets share a document centre. Fit-page may put the current sheet
                // far inside a wider, rotated neighbour's horizontal extent.
                self.t.scroll.0 = f64::from((new.width - vw as i32).max(0) / 2);
            }
            self.t.layout = Some((key, new));
        }
        self.t.anchor = None;
        if let Some(s) = self.t.layout.as_ref().and_then(|(_, l)| self.transition_scroll(l)) {
            self.t.scroll = s;
            self.t.target = None;
        } else {
            self.t.scroll = self.clamp(self.t.scroll);
            if self.clean && self.clean_padding != (0, 0) {
                let max_y = self.scroll_limit(&self.t.layout.as_ref().unwrap().1, vh);
                self.clean_padding.0 = self.clean_padding.0.min((-self.t.scroll.1).ceil().max(0.0) as i32);
                self.clean_padding.1 = self.clean_padding.1.min((self.t.scroll.1 - max_y).ceil().max(0.0) as i32);
            }
        }
        if let Some(t) = self.t.target {
            self.t.target = Some(self.clamp(t));
        }
        let l = self.t.layout.as_ref().unwrap().1.clone();
        // The regular layout supplies the saved window/reading position on clean startup.
        // Only the following, final paper layout should ask PDFium to rasterize tiles.
        if self.clean_open_pending() && self.paper_window.is_none() && !self.paper_unavailable && !self.background {
            return (vec![], None, VisibleTiles::Pending);
        }

        // While a glide runs the tiles to draw are those of where it lands: the layout there,
        // and where the anchored point puts the scroll in it.
        if live && let Some(g) = self.page_glide.as_mut() && g.rest.is_none() {
            let rest = column(g.to);
            let (mx, my) = rest.max_scroll(vw as i32, vh as i32);
            let s = g.anchor.scroll_in(&rest);
            let x = if g.fit == Fit::Page { f64::from((rest.width - vw as i32).max(0) / 2) } else { s.0.clamp(0.0, mx) };
            g.rest = Some((rest, (x, s.1.clamp(0.0, my))));
        }
        let now = Instant::now();
        let gliding = live && self.page_glide.is_some();
        let waiting = live && !gliding && self.tiles_wait.is_some_and(|until| now < until);
        let holding = live && self.tiles_hold.is_some_and(|until| now < until);
        if live && !waiting {
            self.tiles_wait = None;
        }

        let (sx, sy) = (self.t.scroll.0.floor() as i32, self.t.scroll.1.floor() as i32);
        let (vwi, vhi) = (vw as i32, vh as i32);
        let visible = l.visible(sy, sy + vhi);
        self.find_frame(&l, visible.clone(), window);
        self.request_layers(visible.clone());
        let ahead = vhi / 2;
        let near = l.visible(sy - ahead, sy + vhi + ahead);
        let (cx_, cy_) = (sx + vwi / 2, sy + vhi / 2);

        // tiles we have, by page (to draw something while a page's sharp tiles are coming): made
        // only when one is needed, not on every frame
        let mut by_page: Option<HashMap<u32, Vec<TileKey>>> = None;

        let mut pages = vec![];
        let mut want: Vec<(i64, TileReq)> = vec![];
        let mut visible_tiles = VisibleTiles::Complete;
        // (a page's sharp tiles were held back this frame)
        let mut held_back = false;
        for i in near.clone() {
            let p = l.pages[i];
            let is_visible = visible.contains(&i);
            if resizing && !is_visible { continue }
            let page_wants = want.len();
            let mut tiles = vec![];
            let mut shown = vec![];
            let mut missing = false;
            // (some of its sharp tiles are here but not yet with the GPU)
            let mut cold = false;
            for (tx, ty, (x, y, w, h), on_screen) in page_tiles(p, (sx, sy), (vwi, vhi), is_visible) {
                let (ax, ay) = (p.x + x, p.y + y);
                let key = TileKey {
                    doc: self.t.doc_id,
                    page: i as u32,
                    page_w: p.w as u32,
                    page_h: p.h as u32,
                    tx,
                    ty,
                    look,
                };
                if let Some(t) = self.tiles.get_mut(&key) {
                    t.used = self.frame;
                    if on_screen {
                        tiles.push(PaintTile {
                            x: (ax - sx) as f32,
                            y: (ay - sy) as f32,
                            w: w as f32,
                            h: h as f32,
                            image: t.image.clone(),
                        });
                        shown.push(key);
                        cold |= !t.warm;
                    }
                    if self.stale.contains(&key) && self.failed.get(&key).is_none_or(|&n| n < 2) {
                        let dist = ((ax + w / 2 - cx_) as i64).abs() + ((ay + h / 2 - cy_) as i64).abs();
                        want.push((if on_screen { dist } else { 1_000_000_000 + dist }, TileReq { key, x, y, w, h }));
                    }
                } else {
                    let retry = self.failed.get(&key).is_none_or(|&n| n < 2);
                    if on_screen {
                        missing = true;
                        visible_tiles.missing(retry);
                    }
                    let dist = ((ax + w / 2 - cx_) as i64).abs() + ((ay + h / 2 - cy_) as i64).abs();
                    let prio = if on_screen { dist } else { 1_000_000_000 + dist };
                    if retry {
                        want.push((prio, TileReq { key, x, y, w, h }));
                    }
                }
            }
            if !is_visible {
                continue;
            }
            let mut under = vec![];
            // (its sharp tiles are kept back this frame: another size is shown alone)
            let mut kept = false;
            if missing || (holding && cold && !tight) {
                // another size of this page, stretched into place until the sharp one comes
                let by_page = by_page.get_or_insert_with(|| {
                    let mut m: HashMap<u32, Vec<TileKey>> = HashMap::new();
                    for k in self.tiles.keys() {
                        if k.doc == self.t.doc_id && k.look == look && visible.contains(&(k.page as usize)) {
                            m.entry(k.page).or_default().push(*k);
                        }
                    }
                    m
                });
                if let Some(keys) = by_page.get(&(i as u32)) {
                    let in_view = [sx - p.x, sy - p.y, sx + vwi - p.x, sy + vhi - p.y];
                    // (the size, and whether only its tiles the GPU has are drawn)
                    let best = if tight {
                        paper_preview_size(keys, p, in_view, false)
                            .map(|(size, covers_view)| {
                                if resizing && covers_view {
                                    // Scale cached PDF tiles into this frame's exact paper bounds.
                                    // A pause or release requests sharp tiles at the settled size.
                                    want.truncate(page_wants);
                                    window.request_animation_frame();
                                }
                                (size, false)
                            })
                    } else {
                        // The size that covers most of the page in view (of those, the sharpest).
                        // Just after a zoom, while it covers all of it, it is shown alone: the
                        // sharp tiles come in together once the last is here, not one by one.
                        // First of the tiles the GPU has: one never drawn goes there in the
                        // frame that draws it, and several of them make that frame a long one.
                        let with_gpu: Vec<TileKey> = keys.iter().copied().filter(|k| self.tiles.get(k).is_some_and(|t| t.warm)).collect();
                        match paper_preview_size(&with_gpu, p, in_view, true) {
                            Some((size, true)) => {
                                kept = holding;
                                Some((size, true))
                            }
                            // (they do not cover it: of all there is, while a sharp tile is missing)
                            _ if missing => paper_preview_size(keys, p, in_view, true).map(|(size, covers_view)| {
                                kept = holding && covers_view;
                                (size, false)
                            }),
                            _ => None,
                        }
                    };
                    if kept {
                        tiles.clear();
                        held_back = true;
                    }
                    if let Some(((bw, bh), with_gpu)) = best {
                        for k in keys.iter().filter(|k| k.page_w == bw && k.page_h == bh) {
                            let [x0, y0, x1, y1] = preview_rect(k, p);
                            if let Some(t) = self.tiles.get_mut(k).filter(|t| t.warm || !with_gpu) {
                                t.used = self.frame;
                                t.warm = true;
                                under.push(PaintTile {
                                    x: (p.x - sx + x0) as f32,
                                    y: (p.y - sy + y0) as f32,
                                    w: (x1 - x0) as f32,
                                    h: (y1 - y0) as f32,
                                    image: t.image.clone(),
                                });
                            }
                        }
                    }
                }
            }
            // (drawn, the sharp tiles go to the GPU with this frame; kept back, a couple a frame)
            for key in shown {
                if let Some(t) = self.tiles.get_mut(&key) && !t.warm && (!kept || self.warm.len() < WARM_PER_FRAME) {
                    t.warm = true;
                    if kept {
                        self.warm.push(t.image.clone());
                    }
                }
            }
            let mut marks = vec![];
            // At high zoom a long selection or a common search term can extend
            // far beyond this pane. Do not enqueue invisible quads for GPUI.
            let mut mark = |bounds, pad: f32, kind| {
                let r = rot_rect(self.t.rot, bounds);
                let x = (p.x - sx) as f32 + r[0] * p.w as f32 - pad;
                let y = (p.y - sy) as f32 + r[1] * p.h as f32 - pad;
                let w = (r[2] - r[0]) * p.w as f32 + 2.0 * pad;
                let h = (r[3] - r[1]) * p.h as f32 + 2.0 * pad;
                if x < vw as f32 && y < vh as f32 && x + w > 0. && y + h > 0. {
                    marks.push((x, y, w, h, kind));
                }
            };
            if let Some(rects) = self.t.find.rects.get(&(i as u32)) {
                for (n, hit) in rects.iter().enumerate() {
                    let current = self.t.find.current == Some((i as u32, n));
                    for &r in hit {
                        mark(r, 1.5 * scale, current as u8);
                    }
                }
            }
            if let (Some(sel), Some(layer)) = (self.t.selection, self.t.layers.get(&(i as u32))) {
                let (a, b) = sel.on_page(i as u32, layer.chars.len() as u32);
                for r in layer.rects(a, b) {
                    mark(r, 0., 2);
                }
            }
            pages.push(PaintPage { x: p.x - sx, y: p.y - sy, w: p.w, h: p.h, under, tiles, marks });
        }

        if live {
            if visible_tiles == VisibleTiles::Complete && !held_back {
                self.tiles_hold = None;
            }
            // (moving or waiting, no size on the way is drawn: only where the glide lands)
            if gliding || waiting {
                want.clear();
            }
            if let Some((rest, scroll)) = self.page_glide.as_ref().and_then(|g| g.rest.clone()) {
                want = self.tile_wishes(&rest, scroll, look);
            }
            if waiting || (holding && (held_back || visible_tiles != VisibleTiles::Complete)) {
                window.request_animation_frame();
            }
        }
        want_all.extend(want);

        let max = self.scroll_limit(&l, vh);
        let bar = if max > 0.0 {
            let track = self.view.1 - 2.0 * BAR_PAD;
            let len = (track * (vh / (vh + max)) as f32).max(32.0).min(track);
            let top = BAR_PAD + ((self.t.scroll.1 / max).clamp(0.0, 1.0) as f32) * (track - len);
            Some(Bar { top, len, track })
        } else {
            None
        };
        (pages, bar, visible_tiles)
    }

    /// Update the worker after preparing both panes. Resend even an unchanged
    /// list if a requested tile was just evicted from the duplicate filter.
    fn finish_frame(&mut self, mut want: Vec<(i64, TileReq)>, window: &mut Window) {
        want.sort_by_key(|(p, _)| *p);
        let l = self.t.layout.as_ref().map(|(_, l)| l.clone());
        self.evict(l.as_deref(), window);
        let changed = self.wanted.len() != want.len() || self.wanted.iter().zip(&want).any(|(k, (_, r))| *k != r.key)
            || self.forgotten.iter().any(|k| self.wanted.contains(k));
        let requests = changed.then(|| {
            self.wanted.clear();
            self.wanted.extend(want.iter().map(|(_, r)| r.key));
            want.into_iter().map(|(_, r)| r).collect()
        });
        self.worker.tiles(requests, std::mem::take(&mut self.forgotten));
    }

    /// Retire other sizes unless still being used as stand-ins, then trim by age.
    fn evict(&mut self, l: Option<&Layout>, window: &mut Window) {
        let frame = self.frame;
        let look = self.look();
        if !self.failed.is_empty() && let Some(layout) = l {
            self.failed.retain(|k, _| k.doc != self.t.doc_id || (k.look == look &&
                layout.pages.get(k.page as usize).is_some_and(|p| p.w as u32 == k.page_w && p.h as u32 == k.page_h)));
        }
        let stale: Vec<TileKey> = self
            .tiles
            .iter()
            .filter(|(k, t)| {
                t.used != frame
                    && (!self.has_doc(k.doc)
                        || (k.doc == self.t.doc_id && k.look != look)
                        || (k.doc == self.t.doc_id
                            && l.is_some_and(|l| {
                                l.pages.get(k.page as usize).is_none_or(|p| p.w as u32 != k.page_w || p.h as u32 != k.page_h)
                            })))
            })
            .map(|(k, _)| *k)
            .collect();
        for k in stale {
            self.remove_tile(&k, window);
        }
        // about three screens of pages (what's on screen, what's coming, what was just passed)
        let (vw, vh) = ((self.win.0 * self.scale) as f64, (self.win.1 * self.scale) as f64);
        let budget = ((3.0 * vw * vh * 4.0) as usize).clamp(TILE_BUDGET_MIN, TILE_BUDGET_MAX);
        if self.tile_bytes > budget {
            let mut old: Vec<(u64, TileKey)> =
                self.tiles.iter().filter(|(_, t)| t.used != frame).map(|(k, t)| (t.used, *k)).collect();
            old.sort_by_key(|(u, _)| *u);
            for (_, k) in old {
                if self.tile_bytes <= budget {
                    break;
                }
                self.remove_tile(&k, window);
            }
        }
    }

    fn remove_tile(&mut self, k: &TileKey, window: &mut Window) {
        self.stale.remove(k);
        if let Some(t) = self.tiles.remove(k) {
            self.tile_bytes -= t.bytes;
            let _ = window.drop_image(t.image);
            self.forgotten.push(*k);
        }
    }

}

const BAR_PAD: f32 = 4.0;

// ---- drawing -------------------------------------------------------------------------------

/// "Skyleaf 0.3.2 · 29 Nov 2026": the version and the day it was built.
/// Symmetric rails keep the document at the window centre, independent of
/// how many commands are enabled. Reserve the native caption hit areas first.
struct TitleFit {
    button: f32,
    caption: f32,
    rail: f32,
    theme: bool,
    tabs: std::ops::Range<usize>,
    more: bool,
    plus: bool,
}

impl TitleFit {
    fn new(width: f32, size: f32, count: usize, current: usize, tools: usize) -> Self {
        let n = count.max(1);
        let button = (theme::tokens::size::ICON_BUTTON * size).round().clamp(24.0, ((width - 120.0) / 13.0).floor().max(24.0));
        let caption = if width < 560.0 { theme::tokens::size::TITLE_BAR_HEIGHT } else { theme::tokens::size::CAPTION_BUTTON_WIDTH };
        let step = button + 2.0;
        let left = 8.0 + tools as f32 * step;
        let right = 8.0 + 3.0 * caption + step;
        let theme = width >= 2.0 * (right + step).max(left) + 144.0;
        let rail = left.max(right + if theme { step } else { 0.0 });
        let room = (width - rail * 2.0 - 8.0).max(0.0);
        let more = n > 1 && room < n as f32 * 66.0;
        let shown = if more { (((room - step) / 66.0) as usize).clamp(1, n - 1) } else { n };
        let first = current.saturating_sub(shown / 2).min(n - shown);
        Self { button, caption, rail, theme, tabs: first..first + shown, more,
            // The Open button is always present. Reserve the second shortcut for roomy strips.
            plus: n > 1 && room >= n as f32 * 186.0 + step }
    }
}

#[cfg(test)]
mod chrome_tests {
    use super::*;

    #[test]
    fn opening_zoom_is_independent_of_the_previous_fit() {
        use crate::settings::DefaultZoom;
        for z in [Zoom::Page, Zoom::Width, Zoom::Fixed(1.25)] {
            assert_eq!(Reader::opening_zoom(DefaultZoom::Page, z), (Fit::Page, 1.0));
            assert_eq!(Reader::opening_zoom(DefaultZoom::Width, z), (Fit::Width, 1.0));
        }
        assert_eq!(Reader::opening_zoom(DefaultZoom::Last, Zoom::Fixed(1.25)), (Fit::Free, 1.25));
        assert_eq!(Reader::opening_zoom(DefaultZoom::Last, Zoom::Page), (Fit::Page, 1.0));
    }

    #[test]
    fn keep_names_before_showing_a_second_open_button() {
        let regular = TitleFit::new(786.0, 1.0, 2, 0, 5);
        assert!(!regular.plus && !regular.more);
        assert!(TitleFit::new(1200.0, 1.0, 2, 0, 5).plus);
    }

    #[test]
    fn keep_current_tab_and_click_targets_at_every_size() {
        for width in [420., 460., 560., 720., 1200.] {
            for size in [0.5, 1., 1.5] {
                for count in [1, 2, 9, 50] {
                    let f = TitleFit::new(width, size, count, count - 1, 6);
                    assert!(f.button >= 24.0 && f.tabs.contains(&(count - 1)));
                    assert!(2.0 * f.rail + 64.0 + if f.more { f.button } else { 0.0 } <= width);
                    assert_eq!(f.more, f.tabs.len() < count);
                }
            }
        }
    }
}

/// A small, non-interactive position indicator for short menus and Settings.
/// The scroll handle has the measured viewport and content extent at paint time.
fn overflow_thumb(scroll: &gpui::ScrollHandle, tint: Hsla) -> impl IntoElement {
    let scroll = scroll.clone();
    canvas(|_, _, _| (), move |bounds, _, window, _| {
        let h = f32::from(bounds.size.height);
        let extra = f32::from(scroll.max_offset().height);
        if h < 8. || extra < 1. { return; }
        let thumb = (h * h / (h + extra)).clamp(8., h);
        let travel = (-f32::from(scroll.offset().y) / extra).clamp(0., 1.);
        let y = bounds.origin.y + px(((h - thumb) * travel).round());
        let rect = Bounds::new(point(bounds.origin.x, y), size(bounds.size.width, px(thumb)));
        window.paint_quad(gpui::fill(rect, tint).corner_radii(px(theme::tokens::radius::SCROLL_THUMB)));
    })
    .absolute().top(px(6.)).bottom(px(6.)).right(px(1.)).w(px(3.))
}

fn version_label() -> String {
    format!("Skyleaf {} · {}", env!("CARGO_PKG_VERSION"), env!("SKYLEAF_BUILD_DATE"))
}

fn with_alpha(mut c: Hsla, a: f32) -> Hsla {
    c.a = a;
    c
}

fn lighter(mut c: Hsla, by: f32) -> Hsla {
    c.l = (c.l + by).min(1.0);
    c
}

/// `c` with `a` (0 to 1) of white over it.
fn whiten(c: Hsla, a: f32) -> Hsla {
    let mut r: gpui::Rgba = c.into();
    r.r += (1.0 - r.r) * a;
    r.g += (1.0 - r.g) * a;
    r.b += (1.0 - r.b) * a;
    r.into()
}

/// The primary button's look (Sky design D22): white words, 12 px semibold, on `fill` with a
/// slight top light and a darker bottom edge; under the pointer a little whiter, with the glow.
pub(crate) fn primary_look(d: Stateful<Div>, t: &Theme) -> Stateful<Div> {
    let fill = t.fill;
    let tile = t.hover_tile(false, true);
    let lit = whiten(fill, crate::theme::tokens::hover_tile::PRIMARY_HOVER_WHITE_ALPHA / 255.0);
    d.rounded(px(crate::theme::tokens::radius::CONTROL))
        .bg(linear_gradient(180., linear_color_stop(whiten(fill, 0.06), 0.), linear_color_stop(fill, 1.)))
        .border_1()
        .border_color(lighter(fill, -0.10))
        .text_color(t.fill_text)
        .text_size(px(crate::theme::tokens::type_::button::SIZE))
        .font_weight(FontWeight::SEMIBOLD)
        .hover(move |s| tile.on(s).bg(linear_gradient(180., linear_color_stop(whiten(lit, 0.06), 0.), linear_color_stop(lit, 1.))))
        .active(move |s| s.bg(lighter(fill, -0.04)))
}

/// A floating panel on the family's drawn glass (Sky design section 7): the backdrop under the
/// content, clipped to the panel's corners, a one-pixel hairline and the soft shadow of what
/// floats; solid `surface` where there is no backdrop. The caller places the returned box
/// (absolute, left, top, width, max height) and puts the content (scrolling if need be) inside.
pub(crate) fn glass_box(bd: Option<&crate::glass::Backdrop>, t: &Theme, radius: f32, scale: f32) -> Div {
    let hairline = if t.dark() { with_alpha(gpui::white(), 30.0 / 255.0) } else { with_alpha(gpui::black(), 30.0 / 255.0) };
    // (the hairline and the contact line are one physical pixel, as Skyshot's, at any scale)
    let one = 1.0 / scale.max(1.0);
    let d = div()
        .relative()
        .rounded(px(radius))
        .overflow_hidden()
        .border(px(one))
        .border_color(hairline)
        .shadow(vec![
            BoxShadow { color: with_alpha(gpui::black(), if t.dark() { 0.36 } else { 0.16 }), offset: point(px(0.), px(8.)), blur_radius: px(28.), spread_radius: px(0.) },
            BoxShadow { color: with_alpha(gpui::black(), 70.0 / 255.0 * if t.dark() { 1.0 } else { 0.4 }), offset: point(px(0.), px(0.)), blur_radius: px(0.5 * one), spread_radius: px(one) },
        ]);
    match bd {
        Some(b) => d.child(img(b.image.clone()).absolute().top(px(-one)).left(px(-one)).w(px(b.size.0)).h(px(b.size.1))),
        None => d.bg(t.pill),
    }
}

/// The group a row with a hover tile carries (the tile is drawn on a part of the row).
pub(crate) const ROW_GROUP: &str = "sky-row";

/// A page's thumbnail and its number on one plate (Preview's shape): the page shown has the
/// quiet in-use tile under both, 6 px beyond the thumbnail, and the row under the pointer the
/// hover tile (Sky design D21).
#[allow(clippy::too_many_arguments)]
pub(crate) fn page_plate(t: &Theme, here: bool, w: f32, h: f32, paper: Hsla, stroke: Hsla, image: Option<Arc<RenderImage>>, number: usize) -> Div {
    let tile = t.hover_tile(false, false);
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(4.0))
        .px(px(6.0))
        .pt(px(6.0))
        .pb(px(3.0))
        .rounded(px(crate::theme::tokens::radius::CARD))
        .when(here, |d| t.in_use_tile().on(d))
        .when(!here, |d| d.group_hover(ROW_GROUP, move |s| tile.on(s)))
        .child(
            div()
                .w(px(w))
                .h(px(h))
                .flex_none()
                .bg(paper)
                .rounded(px(crate::theme::tokens::radius::MENU_ITEM))
                .overflow_hidden()
                .when(!here, |d| d.border_1().border_color(stroke))
                .when_some(image, |d, im| d.child(img(im).size_full())),
        )
        .child(
            div()
                .font_family(NUM_FONT)
                .text_size(px(11.0))
                .text_color(if here { t.text } else { t.text3 })
                .child(number.to_string()),
        )
}

/// Something that went wrong (Sky design D23): the warning sign and the words in red, wrapped
/// onto more lines rather than cut off.
pub(crate) fn error_line(t: &Theme, text: impl Into<SharedString>, size: f32) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(6.0))
        .text_size(px(size))
        .line_height(px(size + 6.0))
        .text_color(t.err)
        .child(div().flex_none().h(px(size + 6.0)).flex().items_center().child(icon("warn", size + 2.0, t.err)))
        .child(div().flex_1().min_w_0().whitespace_normal().child(text.into()))
}

/// Skyleaf's logo in colour (Sky design section 13): the family's leaf with Skyleaf's green
/// gradient, from design/logos/skyleaf.svg, drawn by GPUI from the SVG at any size.
pub(crate) fn logo(size: f32) -> impl IntoElement {
    // Embedded SVGs go through GPUI's RGBA-to-BGRA conversion. Raw SVG
    // Image bytes skip it and swap red and blue on Windows.
    img(crate::icons::LOGO).size(px(size)).flex_none()
}

/// Sky's keyboard focus (section 6): a 2 px ring just outside what the keyboard is on, laid
/// over it (a shadow would fill under it); only when the keyboard put it there.
fn key_ring<E: Styled + ParentElement + gpui::prelude::FluentBuilder>(e: E, on: bool, radius: f32, t: &Theme) -> E {
    let ring = t.focus_ring;
    e.when(on, move |e| {
        // GPUI is relative by default. Forcing a position here moves
        // explicitly placed controls (Settings Done and Close) on Tab.
        e.child(
            div().absolute().top(px(-3.0)).left(px(-3.0)).right(px(-3.0)).bottom(px(-3.0))
                .rounded(px(radius + 3.0)).border_2().border_color(ring),
        )
    })
}

/// The 2 px `lit` underline of a field the keyboard is in (Sky design section 5), inside its
/// bottom edge; the field is `relative`.
fn field_line(on: bool, t: &Theme) -> Div {
    div().absolute().left(px(3.0)).right(px(3.0)).bottom_0().h(px(2.0)).rounded(px(1.0)).when(on, |d| d.bg(t.lit))
}

fn caption_sign(name: &str, close: bool, t: &Theme, active: bool) -> impl IntoElement {
    use theme::tokens::size::{CAPTION_BUTTON_TILE, CAPTION_BUTTON_TILE_RADIUS};
    let tile = t.hover_tile(close, true);
    let rest = if active { t.text2 } else { with_alpha(t.text2, t.text2.a * 0.45) };
    div().size(px(CAPTION_BUTTON_TILE)).rounded(px(CAPTION_BUTTON_TILE_RADIUS))
        .flex().items_center().justify_center()
        .border_1().border_color(gpui::transparent_black())
        .group_hover(theme::TILE_GROUP, move |s| tile.on(s).border_color(tile.edge))
        .child(icon_on(name, 16.0, rest, tile.ink))
}

fn icon(name: &str, size_px: f32, color: Hsla) -> impl IntoElement {
    // (on a button's hover tile it takes the tile's ink: deep blue on Light, white on the dark themes)
    icon_on(name, size_px, color, crate::theme::tile_ink())
}

/// An icon that takes `ink` on the hover tile of the button it is in (a red tile's ink, say).
fn icon_on(name: &str, size_px: f32, color: Hsla, ink: Hsla) -> impl IntoElement {
    svg().path(icons::path(name)).size(px(size_px)).flex_none().text_color(color)
        .group_hover(crate::theme::TILE_GROUP, move |s| s.text_color(ink))
}

struct Tip {
    text: SharedString,
    theme: Theme,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        div()
            .font_family(UI_FONT)
            .text_size(px(12.0))
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(crate::theme::tokens::radius::CONTROL))
            .bg(t.pill)
            .border_1()
            .border_color(t.stroke2)
            .text_color(t.text)
            .shadow(vec![BoxShadow { color: t.shadow2, offset: point(px(0.), px(4.)), blur_radius: px(12.), spread_radius: px(0.) }])
            .child(self.text.clone())
    }
}

fn tip(text: impl Into<SharedString>, theme: &Theme) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let text = text.into();
    let theme = theme.clone();
    move |_, cx| cx.new(|_| Tip { text: text.clone(), theme: theme.clone() }).into()
}

impl Reader {
    /// A quiet button (title bar, size bar): hover and press fills, the icon or text in the
    /// quieter text colour, brighter under the pointer.
    #[allow(clippy::too_many_arguments)]
    fn ghost(
        &self,
        id: &'static str,
        t: &Theme,
        w: f32,
        h: f32,
        enabled: bool,
        chosen: bool,
        tooltip: String,
        content: impl FnOnce(Hsla) -> AnyElement,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Reader, &mut Window, &mut Context<Reader>) + 'static,
    ) -> Stateful<Div> {
        self.ghost_tile(id, t, w, h, enabled, chosen, false, tooltip, content, cx, on)
    }

    /// A ghost button that closes something: the red hover tile (D21), as the tabs' ×.
    #[allow(clippy::too_many_arguments)]
    fn ghost_close(
        &self,
        id: &'static str,
        t: &Theme,
        w: f32,
        h: f32,
        tooltip: String,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Reader, &mut Window, &mut Context<Reader>) + 'static,
    ) -> Stateful<Div> {
        let tile = t.hover_tile(true, true);
        self.ghost_tile(id, t, w, h, true, false, true, tooltip, move |c| icon_on("close", 14.0, c, tile.ink).into_any_element(), cx, on)
    }

    #[allow(clippy::too_many_arguments)]
    fn ghost_tile(
        &self,
        id: &'static str,
        t: &Theme,
        w: f32,
        h: f32,
        enabled: bool,
        chosen: bool,
        danger: bool,
        tooltip: String,
        content: impl FnOnce(Hsla) -> AnyElement,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Reader, &mut Window, &mut Context<Reader>) + 'static,
    ) -> Stateful<Div> {
        let color = if !enabled {
            t.disabled
        } else if chosen {
            t.text
        } else {
            t.text2
        };
        div()
            .id(id)
            .h(px(h))
            .min_w(px(w))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(px(crate::theme::tokens::radius::CONTROL))
            .group(crate::theme::TILE_GROUP)
            // what is in use: the quiet blue tile; under the pointer: the glowing one (D21)
            .when(chosen, |d| t.in_use_tile().on(d))
            .when(enabled, |d| {
                let tile = t.hover_tile(danger, true);
                d.hover(move |s| tile.on(s).text_color(tile.ink))
            })
            .text_color(color)
            .child(content(color))
            .when(!self.menu_open(), |d| d.tooltip(tip(tooltip, t)))
            .when(enabled, |d| d.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| on(this, window, cx))))
    }

    fn primary_button(&self, id: &'static str, label: &'static str, t: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        primary_look(div().id(id).h(px(32.0)).px(px(16.0)).flex().items_center().justify_center(), t)
            .child(label)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.ask_open(window, cx)))
    }

    fn ui_scale(&self) -> f32 { self.settings.ui_size as f32 / 100.0 }

    fn title_height(ui_size: u8) -> f32 {
        TITLE_H.max((theme::tokens::size::ICON_BUTTON * (ui_size as f32 / 100.)).round() + 4.0)
    }

    fn normal_title_h(&self) -> f32 { Self::title_height(self.settings.ui_size) }

    fn title_fit(&self) -> TitleFit {
        let tools = 3 + usize::from(self.tabs.len() >= 2) + usize::from(self.split.is_some()) + usize::from(self.sidebar_wanted());
        TitleFit::new(self.win.0, self.ui_scale(), self.tabs.len(), self.cur, tools)
    }

    fn title_bar(&self, t: &Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fit = self.title_fit();
        let b = fit.button;
        let interactive = !self.print_only && !self.modal_open();
        let glyph = (16.0 * self.ui_scale()).round().clamp(10.0, b - 6.0);
        let has_doc = self.t.doc.is_some();
        let max_glyph = if window.is_maximized() { "restore" } else { "maximize" };
        let caption = |id: &'static str, name: &'static str, area: WindowControlArea, close: bool| {
            // Keep native hit testing across the entire button, including the quiet space around the tile.
            div().id(id).w(px(fit.caption)).h(px(theme::tokens::size::TITLE_BAR_HEIGHT)).flex_none()
                .flex().items_center().justify_center().group(theme::TILE_GROUP)
                .window_control_area(area)
                .child(caption_sign(name, close, t, window.is_window_active()))
        };
        let drag = || div().h_full().flex_1().min_w_0().window_control_area(WindowControlArea::Drag);
        let title = if self.print_only { "Print with Skyleaf".to_string() }
            else if self.t.doc.is_none() && self.t.photo.is_none() && self.t.opening.is_none()
                && self.t.password.is_none() && self.t.error.is_none() { "Skyleaf".to_string() }
            else { Self::tab_name(&self.t) };
        div().h(px(self.normal_title_h())).w_full().flex().flex_none().items_center()
            .child(div().flex().items_center().h_full().flex_none().w(px(fit.rail)).pl(px(6.0)).gap(px(2.0))
                .when(!self.print_only, |d| d
                    .when(self.tabs.len() >= 2, |d| {
                        d.child(self.ghost("split", t, b, b, interactive, self.split.is_some(),
                            "Two side by side (Ctrl+Shift+S)".into(),
                            |c| icon("split", glyph, c).into_any_element(), cx, |this, _, cx| this.toggle_split(cx)))
                    })
                    .when(self.split.is_some(), |d| {
                        let on = self.split.is_some_and(|s| s.sync);
                        d.child(self.ghost("sync", t, b, b, interactive, on,
                            if on { "Sync scroll: on (Ctrl+Shift+L)" } else { "Sync scroll: scroll both together (Ctrl+Shift+L)" }.into(),
                            |c| icon("link", glyph, c).into_any_element(), cx, |this, _, cx| this.toggle_sync(cx)))
                    })
                    .when(self.sidebar_wanted(), |d| {
                        d.child(self.ghost("sidebar", t, b, b, interactive, self.sidebar_open(),
                            if self.sidebar_open() { "Hide sidebar (F9)" } else { "Show sidebar (F9)" }.into(),
                            |c| icon("sidebar", glyph, c).into_any_element(), cx, |this, _, cx| this.toggle_sidebar(cx)))
                    })
                    .when(self.t.photo.is_some(), |d| d.child(self.ghost("turn", t, b, b,
                        interactive && self.photo_ready(), false, "Rotate right (Ctrl+R)".into(),
                        |c| icon("rotate-right", glyph, c).into_any_element(), cx, |this, _, cx| this.rotate(1, cx))))
                    .when(has_doc, |d| d.child(self.ghost("find", t, b, b, interactive, self.t.find.open, "Find (Ctrl+F)".into(),
                        |c| icon("search", glyph, c).into_any_element(), cx, |this, w, cx| {
                            if this.t.find.open { this.close_find(w, cx) } else { this.open_find(w, cx) }
                        })))
                    .child(self.ghost("open", t, b, b, interactive, false, "Open a file (Ctrl+O)".into(),
                        |c| icon("open", glyph, c).into_any_element(), cx, |this, w, cx| this.ask_open(w, cx)))
                    .when(has_doc || self.t.photo.is_some(), |d| d.child(self.ghost("print", t, b, b, (interactive || self.print.is_some()) && !self.printing && (self.t.doc.as_ref().is_some_and(|d| d.can_print) || self.photo_ready()), self.print.is_some(),
                        if self.print.is_some() { "Close print (Esc)" } else if self.t.doc.as_ref().is_some_and(|d| !d.can_print) { "This PDF doesn't allow printing" } else { "Print (Ctrl+P)" }.into(),
                        |c| icon("print", glyph, c).into_any_element(), cx, |this, w, cx| this.ask_print(w, cx))))
                ).child(drag()))
            .when(self.tabs.len() < 2 || !interactive, |d| d.child(
                div().h_full().min_w_0().flex_1().flex().items_center().justify_center().gap(px(6.0))
                    .window_control_area(WindowControlArea::Drag)
                    .when(self.t.dirty, |d| d.child(div().size(px(7.0)).rounded_full().bg(t.accent_fg)))
                    .child(div().min_w_0().truncate().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text).child(title))))
            .when(self.tabs.len() >= 2 && interactive, |d| d.child(self.tab_strip(t, &fit, cx)))
            .child(div().flex().h_full().items_center().w(px(fit.rail)).flex_none().child(drag())
                .when(!self.print_only, |d| d.child(div().flex().items_center().gap(px(2.0)).mr(px(6.0))
                    .child(self.ghost("more", t, b, b, interactive, self.more, "More (F10)".into(),
                        |c| icon("more", glyph, c).into_any_element(), cx, |this, w, cx| {
                            let just_closed = this.more_closed.is_some_and(|c| c.elapsed() < Duration::from_millis(200));
                            this.more = !this.more && !just_closed;
                            this.menu = None;
                            this.tab_menu = false;
                            if this.more {
                                this.focus_menu(false, w);
                            }
                            cx.notify();
                        }))
                    .when(fit.theme, |d| {
                        d.child(self.ghost("theme", t, b, b, interactive, false,
                            format!("{} theme · Switch to {}", self.settings.theme.name(), self.settings.theme.next().name()),
                            |c| icon(self.settings.theme.glyph(), glyph, c).into_any_element(), cx, |this, _, cx| this.cycle_theme(cx)))
                    })
                ))
                .child(caption("min", "minimize", WindowControlArea::Min, false))
                .child(caption("max", max_glyph, WindowControlArea::Max, false))
                .child(caption("close", "close", WindowControlArea::Close, true)))
            .into_any_element()
    }

    fn tab_strip(&self, t: &Theme, fit: &TitleFit, cx: &mut Context<Self>) -> impl IntoElement {
        let n = self.tabs.len();
        let extra = if fit.more || fit.plus { fit.button + 2.0 } else { 0.0 };
        let width = ((self.win.0 - fit.rail * 2.0 - 8.0 - extra) / fit.tabs.len() as f32 - 2.0).clamp(64.0, 184.0);
        let tab = |i: usize, cx: &mut Context<Self>| {
            let state = if i == self.cur { &self.t } else { &self.tabs[i] };
            let name = Self::tab_name(state);
            let active = i == self.cur;
            let beside = self.split.is_some_and(|s| s.other == i);
            let busy = state.opening.is_some();
            let (chosen, text, text2, accent) = (t.chosen, t.text, t.text2, t.accent_fg);
            // (the chosen document tab stays quiet, as a browser's; Settings' tabs are the filled ones)
            let (tile, close_tile) = (t.hover_tile(false, false), t.hover_tile(true, true));
            let group: SharedString = format!("tab{i}").into();
            // Reserve both insets, the close target and gaps before GPUI measures the text.
            let mark = state.dirty || width >= 104.0;
            let label_width = width - 8.0 - 24.0 - 4.0 - if mark { 14.0 + 4.0 } else { 0.0 };
            div()
                .id(("tab", i))
                .group(group.clone())
                .h(px(28.0))
                .w(px(width))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.0))
                .pl(px(6.0))
                .pr(px(2.0))
                .rounded(px(crate::theme::tokens::radius::CONTROL))
                .when(active, move |d| {
                    d.bg(chosen).shadow(vec![BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(2.), spread_radius: px(0.) }])
                })
                .when(beside, move |d| d.bg(with_alpha(chosen, chosen.a * 0.45)))
                .when(!active, move |d| d.hover(move |s| tile.on(s)))
                .when(!state.dirty && mark, |d| d.child(logo(14.0)))
                // a document with unsaved changes: a dot instead of the leaf
                .when(state.dirty, |d| {
                    d.child(
                        div().size(px(14.0)).flex_none().flex().items_center().justify_center().child(
                            div().size(px(7.0)).rounded_full().bg(if active { accent } else { with_alpha(text2, 0.6) }),
                        ),
                    )
                })
                .child(
                    div()
                        .w(px(label_width))
                        .truncate()
                        .text_size(px(12.0))
                        .text_color(if active || beside { text } else { text2 })
                        .when(busy, |d| d.opacity(0.6))
                        .child(name.clone()),
                )
                .child(
                    div()
                        .id(("tab-close", i))
                        .size(px(24.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(crate::theme::tokens::radius::CONTROL))
                        .when(!active, |d| d.invisible().group_hover(group.clone(), |s| s.visible()))
                        // (closing: the red tile, D21)
                        .group(crate::theme::TILE_GROUP)
                        .hover(move |s| close_tile.on(s))
                        .child(icon_on("close", 12.0, text2, close_tile.ink))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.request_close_tab(i, cx);
                        })),
                )
                .tooltip(tip(name, t))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.switch_to(i, cx)))
                .on_mouse_up(MouseButton::Middle, cx.listener(move |this, _, _, cx| this.request_close_tab(i, cx)))
        };
        let hidden = n - fit.tabs.len();
        let tabs: Vec<_> = fit.tabs.clone().map(|i| tab(i, cx)).collect();
        div()
            .h_full()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .child(div().h_full().flex_1().min_w_0().window_control_area(WindowControlArea::Drag))
            // (clipped: a tab never runs under the buttons beside it)
            .child(div().flex().flex_shrink().min_w_0().overflow_x_hidden().items_center().gap(px(2.0)).children(tabs))
            .when(fit.more, |d| {
                d.child(self.ghost("all-tabs", t, fit.button, fit.button, true, self.tab_menu, format!("All tabs ({hidden} more)"),
                    |c| icon("down", 16.0, c).into_any_element(), cx, |this, w, cx| {
                        let just_closed = this.more_closed.is_some_and(|c| c.elapsed() < Duration::from_millis(200));
                        this.tab_menu = !this.tab_menu && !just_closed;
                        this.more = false;
                        this.menu = None;
                        if this.tab_menu {
                            this.focus_menu(false, w);
                        }
                        cx.notify();
                    }))
            })
            .when(fit.plus, |d| {
                d.child(self.ghost("new-tab", t, fit.button, fit.button, true, false, "Open a file (Ctrl+O)".into(),
                    |c| icon("plus", 16.0, c).into_any_element(), cx, |this, w, cx| this.ask_open(w, cx)))
            })
            .child(div().h_full().flex_1().min_w_0().window_control_area(WindowControlArea::Drag))
    }

    fn page_editor(&self, t: &Theme, pages: usize, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("page-edit")
            .pl(px(6.0))
            .pr(px(10.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .when(self.clean, |d| {
                d.occlude().h(px(34.0)).pl(px(10.0)).rounded(px(crate::theme::tokens::radius::CARD)).bg(t.pill)
                    .border_1().border_color(t.stroke2)
                    .child(div().text_size(px(12.0)).text_color(t.text2).child("Page"))
            })
            .on_mouse_down_out(cx.listener(|this, _, w, cx| this.end_page_edit(false, w, cx)))
            .child(
                div()
                    .relative()
                    .w(px(48.0))
                    .h(px(32.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .rounded(px(crate::theme::tokens::radius::CONTROL))
                    .bg(with_alpha(t.text, 0.06))
                    .border_1()
                    .border_color(t.stroke2)
                    .font_family(NUM_FONT)
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(t.text)
                    .child(self.page_input.clone())
                    .child(field_line(self.field_on[1], t)),
            )
            .child(div().font_family(NUM_FONT).text_size(px(12.0)).text_color(t.text2).child(format!("/ {pages}")))
    }

    fn size_bar(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let pct = (self.t.zoom * 100.0).round() as i32;
        let photo = self.t.photo.as_ref();
        let pages = photo.map_or_else(|| self.t.doc.as_ref().map_or(0, |d| d.pages.len()), |p| p.folder.len());
        let page = photo.map_or_else(|| self.current_page() + 1, |p| p.index + 1);
        let room = self.view.0 / if photo.is_some() { 256.0 } else { 306.0 };
        let scale = self.ui_scale().min(room).max(0.75);
        let button = (theme::tokens::size::ICON_BUTTON * scale).round();
        let sep = || div().w(px(1.0)).h(px(16.0 * scale)).mx(px(4.0)).flex_none().bg(t.stroke2);
        let num = |s: String, c: Hsla| div().font_family(NUM_FONT).text_size(px(12.0 * scale.max(0.85))).text_color(c).child(s).into_any_element();
        let sign = |name: &'static str| move |c: Hsla| icon(name, 16.0 * scale, c).into_any_element();
        div()
            .id("sizebar")
            .occlude()
            .flex()
            .items_center()
            .p(px(4.0))
            .gap(px(2.0))
            .rounded(px(crate::theme::tokens::radius::WINDOW))
            .bg(t.pill)
            .border_1()
            .border_color(t.stroke2)
            .shadow(vec![
                BoxShadow { color: t.shadow2, offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.) },
                BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) },
            ])
            .when(photo.is_none(), |d| d.child(self.ghost("fitw", t, button, button, true, self.t.fit == Fit::Width, "Fit width".into(),
                |c| icon("fit-width", 16.0 * scale, c).into_any_element(), cx, |this, _, cx| this.set_fit(Fit::Width, cx))))
            .child(self.ghost("fitp", t, button, button, true, self.t.fit == Fit::Page,
                if photo.is_some() { "Fit photo (Ctrl+9)" } else { "Fit page (Ctrl+9)" }.into(),
                |c| icon("fit-page", 16.0 * scale, c).into_any_element(), cx, |this, _, cx| this.set_fit(Fit::Page, cx)))
            .child(sep())
            .child(self.ghost("smaller", t, button, button, self.next_stop(-1).is_some(), false, "Smaller (Ctrl −)".into(),
                sign("minus"), cx, |this, _, cx| this.zoom_step(-1, cx)))
            .child(self.ghost("percent", t, 52.0 * scale, button, true, false, format!("Actual size is 100% (Ctrl+0); now {pct}%"),
                move |c| num(format!("{pct}%"), c), cx, |this, _, cx| this.zoom_to(1.0, None, cx)))
            .child(self.ghost("larger", t, button, button, self.next_stop(1).is_some(), false, "Larger (Ctrl +)".into(),
                sign("plus"), cx, |this, _, cx| this.zoom_step(1, cx)))
            .child(sep())
            .child(if photo.is_some() {
                div().px(px(8.)).child(num(format!("{page} / {pages}"), t.text2)).into_any_element()
            } else if self.t.page_edit {
                self.page_editor(t, pages, cx).into_any_element()
            } else {
                self.ghost("page", t, 64.0 * scale, button, true, false, "Go to page (Ctrl+G)".into(),
                    move |c| div().px(px(8.0)).child(num(format!("{page} / {pages}"), c)).into_any_element(), cx,
                    |this, w, cx| this.start_page_edit(w, cx))
                    .into_any_element()
            })
    }

    fn error_card(&self, t: &Theme, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (err, path) = self.t.error.as_ref()?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        // (an error: the warning sign and its title in red, D23; a locked PDF is not an error)
        let failed = *err != OpenError::Password;
        let glyph = if failed { "warn" } else { "lock" };
        Some(
            div().absolute().inset_0().flex().items_center().justify_center().pb(px(self.top_h())).child(self.fit_clean_card("error-scroll", self.view.0,
                div()
                    .id("error")
                    .occlude()
                    .w(px(420.0))
                    .p(px(24.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .rounded(px(crate::theme::tokens::radius::WINDOW))
                    .bg(t.pill)
                    .border_1()
                    .border_color(t.stroke2)
                    .shadow(vec![BoxShadow { color: t.shadow2, offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.) }])
                    .child(div().flex().items_center().gap(px(8.0))
                        .child(icon(glyph, 20.0, if failed { t.err } else { t.accent_fg }))
                        .child(div().flex_1().min_w_0().whitespace_normal().font_family(DISPLAY_FONT).text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).text_color(if failed { t.err } else { t.text }).child(err.title())))
                    .child(div().text_size(px(13.0)).line_height(px(20.0)).text_color(t.text2).child(err.detail()))
                    .child(div().text_size(px(12.0)).text_color(t.text3).truncate().child(name))
                    .child(div().mt(px(12.0)).flex().justify_end().child(self.primary_button("open-other", "Open a file", t, cx)
                        .when(self.clean && self.view.0 < 180.0, |b| b.px(px(4.0)).h_auto().min_h(px(32.0))))),
            )),
        )
    }
}

impl Render for Reader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        t.use_for_icons();
        // which field has the keyboard (its underline, Sky design section 5)
        for (i, input) in [&self.find_input, &self.page_input, &self.pw_input, &self.range_input].into_iter().enumerate() {
            self.field_on[i] = gpui::Focusable::focus_handle(input.read(cx), cx).is_focused(window);
        }
        self.forget_closed_panels();
        // (the glass let go of in the last frame leaves the GPU's atlas with this frame's drops)
        let retired = std::mem::take(&mut *self.backdrops_retired.borrow_mut());
        self.to_drop.extend(retired);
        if self.applied != Some((t.dark(), t.glass)) {
            backdrop::apply(window, t.dark(), t.glass);
            self.applied = Some((t.dark(), t.glass));
        }
        if self.print_only {
            self.hwnd = backdrop::hwnd(window).map_or(0, |h| h.0 as isize);
            // Explorer starts the print window minimized: once, it comes up normal and in front
            // (from a thread of its own: shown from inside GPUI's handling, the new size is lost)
            if !self.print_shown && self.hwnd != 0 {
                self.print_shown = true;
                let h = self.hwnd;
                std::thread::spawn(move || unsafe {
                    use windows::Win32::UI::WindowsAndMessaging::{IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow};
                    let hwnd = windows::Win32::Foundation::HWND(h as *mut _);
                    if IsIconic(hwnd).as_bool() {
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(hwnd);
                });
            }
            self.scale = window.scale_factor();
            let vp = window.viewport_size();
            // (under Skyleaf's own title bar, as the reader's)
            self.win = (vp.width.into(), (f32::from(vp.height) - self.normal_title_h()).max(1.0));
            self.view = self.win;
            if self.focus_print {
                self.focus_print = false;
                window.focus(&self.print_focus);
            }
            for image in self.to_drop.drain(..) { let _ = window.drop_image(image); }
            return div().id("print-window").key_context("Reader").relative().size_full()
                .font_family(UI_FONT).text_size(px(13.)).text_color(t.text).bg(t.bg)
                .on_action(cx.listener(|r, _: &CloseFind, _, cx| r.print_escape(cx)))
                .on_action(cx.listener(|r, _: &CloseTab, _, cx| r.close_print(cx)))
                .on_action(cx.listener(|r, _: &CloseWindow, _, cx| r.close_print(cx)))
                .on_action(cx.listener(|r, _: &input::Submit, w, cx| r.on_submit(false, w, cx)))
                .child(self.title_bar(&t, window, cx))
                .children(self.print_overlay(&t, window, cx));
        }
        if self.title_dirty {
            self.title_dirty = false;
            let title = match &self.t.doc {
                Some(d) => {
                    let name = d.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let star = if self.t.dirty { "*" } else { "" };
                    match &d.title {
                        Some(doc_title) if !doc_title.is_empty() => format!("{star}{name} – {doc_title} – Skyleaf"),
                        _ => format!("{star}{name} – Skyleaf"),
                    }
                }
                None if self.t.photo.is_some() => format!("{} – Skyleaf", Self::tab_name(&self.t)),
                None => "Skyleaf".into(),
            };
            window.set_window_title(&title);
        }
        if self.find_theme != Some(t.kind) {
            self.find_theme = Some(t.kind);
            // (the hint in a field is `muted`: on a field's tint `muted2` fell under AA)
            let colors = [t.text, t.text2, t.accent_fg, with_alpha(t.btn, 0.32)];
            for input in [&self.find_input, &self.page_input, &self.pw_input, &self.range_input] {
                input.update(cx, |i, cx| {
                    i.colors = colors;
                    cx.notify();
                });
            }
        }
        // A failed restart releases the modal and returns focus to the document.
        // Consume its queued files and focus requests in this same render.
        if self.close_window_pending && self.ask_save.is_none() {
            self.close_window_pending = false;
            if self.request_close_window(window, cx) {
                window.remove_window();
            }
        }
        if self.focus_doc {
            self.focus_doc = false;
            window.focus(&self.focus);
        }
        // a menu closed (Esc, a click outside): the page has the keyboard again
        if !self.menu_open() && self.menu_focus.is_focused(window) {
            self.menu_key = None;
            window.focus(&self.focus);
        }
        if self.hwnd == 0 && let Some(hwnd) = backdrop::hwnd(window) {
            self.hwnd = hwnd.0 as isize;
            placement::watch(hwnd, self.first_origin);
        }
        if self.focus_save {
            self.focus_save = false;
            window.focus(&self.save_focus);
        }
        if self.focus_update && self.ask_save.is_none() && self.print.is_none() {
            self.focus_update = false;
            window.focus(&self.update_focus);
        }
        if !self.pending_opens.is_empty() && !self.modal_open() && !self.asking {
            // The window/tab preference was already applied before the request was queued.
            for p in std::mem::take(&mut self.pending_opens) {
                self.open_tab(p, cx);
            }
        }
        if self.recent_dirty && self.settings.recent && self.t.doc.is_none()
            && self.t.photo.is_none() && self.t.opening.is_none()
            && self.t.password.is_none() && self.t.error.is_none()
        {
            self.load_recent(cx);
        }
        if self.focus_print {
            self.focus_print = false;
            window.focus(&self.print_focus);
        }
        if self.focus_pw {
            self.focus_pw = false;
            let handle = gpui::Focusable::focus_handle(self.pw_input.read(cx), cx);
            window.focus(&handle);
        }
        let vp = window.viewport_size();
        self.scale = window.scale_factor();
        let top_this_frame = self.top_h();
        let (ww, wh) = (f32::from(vp.width), (f32::from(vp.height) - top_this_frame).max(1.0));
        self.win = (ww, wh);
        self.fit_reported();
        // (a document that arrived before the window was there is fitted now)
        self.fit_window_to_doc();
        // (the sidebar's column takes its width from the left; the panes share the rest)
        let sb = self.sidebar_width();
        let ww = (ww - sb).max(1.0);
        if self.split.is_some_and(|s| s.other >= self.tabs.len() || s.other == self.cur) {
            self.split = None;
        }
        let split = self.split;
        // the panes as (x, width), left and right; the live one has the keyboard and side panel
        let live_side = split.map_or(0, |s| if s.live_left { 0 } else { 1 });
        self.panes = match split {
            Some(s) => {
                let lw = ((ww - DIVIDER_W) * s.ratio).round().max(1.0);
                [(sb, lw), (sb + lw + DIVIDER_W, (ww - lw - DIVIDER_W).max(1.0))]
            }
            None => [(sb, ww), (sb + ww, 0.0)],
        };
        (self.left, self.view.0) = self.panes[live_side];
        self.view.1 = wh;

        self.frame += 1;
        // (with SKYLEAF_ZOOM_TRACE: every frame's time, to see a zoom's frames come evenly)
        trace::zoom(|| format!("frame {}", self.frame));
        let shared_images = self.flyout.is_some();
        for img in self.to_drop.drain(..) {
            if shared_images {
                cx.drop_image(img, Some(window));
            } else {
                let _ = window.drop_image(img);
            }
        }
        if self.clean_anim.is_some() { self.step_clean_window(window); }
        if self.clean && self.paper_window.is_some() { self.update_clean_zone(); }
        let opening_file = self.clean_open_pending();
        if opening_file {
            self.project_opening_paper();
        }
        self.step_animation(window, cx);
        if self.sidebar_pref().enabled {
            self.step_side(window);
        }
        self.step_sidebar(window);
        if self.flyout.is_some() || (self.t.side.t > 0.0 && !self.sidebar_docked()) {
            self.sync_flyout(window, cx);
        }
        // (the shift for this frame is worked out from where the pages land in it)
        if (self.clean || (self.pinned && self.settings.ghost)) && !self.watching {
            self.watch_pointer(cx);
        }
        let mut want = vec![];
        let (pages, bar, visible_tiles) = self.prepare(window, &mut want);
        self.evict_thumbs(window, cx);
        // the page may have moved under a still pointer (wheel, keys, a link followed)
        if self.drag.is_none() && self.print.is_none() {
            let m = window.mouse_position();
            self.hover = self.hover_at(m.x.into(), m.y.into());
        }
        self.t.bar = bar;
        if self.clean || self.clean_anim.is_some() {
            self.clean_after_layout(window);
        }
        self.present_opening_paper(opening_file, visible_tiles, window, cx);
        if !self.t.first_page_shown && !self.presentation_held && visible_tiles == VisibleTiles::Complete
            && (!pages.is_empty() || self.t.photo.is_some()) {
            self.t.first_page_shown = true;
            trace::mark(if self.t.photo.is_some() { "first photo drawn" } else { "first page drawn" });
            if trace::bench_file().is_some() {
                window.on_next_frame(|_, cx| {
                    trace::mark("next frame");
                    trace::flush();
                    if std::env::var_os("SKYLEAF_BENCH_STAY").is_none() { cx.quit(); }
                });
                window.request_animation_frame();
            }
        }
        if self.synchronized_resize != self.paper_window.is_some() {
            self.synchronized_resize = self.paper_window.is_some();
            window.set_synchronized_resize(self.synchronized_resize, cx);
        }
        let live = self.pane(&t, pages, bar, live_side, true, cx);
        let other = split.map(|s| {
            self.sync_scroll(s);
            let saved = (self.left, self.view);
            (self.left, self.view.0) = self.panes[1 - live_side];
            let el = self.with_tab(s.other, |r| {
                r.step_animation(window, cx);
                let (pages, bar, _) = r.prepare(window, &mut want);
                r.t.bar = bar;
                r.pane(&t, pages, bar, 1 - live_side, false, cx)
            });
            (self.left, self.view) = saved;
            el
        });
        self.finish_frame(want, window);
        // (the trace's notes are written out between zooms, never in a moving frame)
        if self.zoom_glide.is_none() && self.page_glide.is_none() {
            trace::zoom_flush();
        }

        let dragging_pan = matches!(self.drag, Some(Drag::Pan { .. }));
        let dragging_line = matches!(self.drag, Some(Drag::Divider));
        let has_doc = self.t.doc.is_some();
        let divider = split.map(|_| {
            let (line, hover) = (t.stroke2, t.hover);
            div()
                .id("divider")
                .w(px(DIVIDER_W))
                .h_full()
                .flex_none()
                .flex()
                .justify_center()
                .cursor(CursorStyle::ResizeLeftRight)
                .hover(move |s| s.bg(hover))
                .when(dragging_line, move |d| d.bg(hover))
                .child(div().w(px(1.0)).h_full().bg(line))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.drag = Some(Drag::Divider);
                    cx.notify();
                }))
        });
        let mut panes = div().flex_1().min_h_0().w_full().flex().flex_row();
        if sb > 0.0 {
            panes = panes.child(self.sidebar_column(&t, sb, cx));
        }
        match (other, divider) {
            (Some(other), Some(divider)) => {
                panes = if live_side == 0 { panes.child(live).child(divider).child(other) } else { panes.child(other).child(divider).child(live) };
            }
            _ => panes = panes.child(live),
        }

        let title = if !self.clean {
            Some(self.title_bar(&t, window, cx).into_any_element())
        } else if top_this_frame > 0.0 {
            // The first document frame supplies the normal anchor for Start in clean view.
            Some(div().h(px(top_this_frame)).flex_none().into_any_element())
        } else { None };
        let modal = self.modal_open();
        let root = div().id("root").key_context(if modal { "ReaderDialog" } else { "Reader" })
            .on_action(cx.listener(|this, _: &Open, w, cx| this.ask_open(w, cx)))
            .on_action(cx.listener(|this, _: &CloseWindow, w, cx| {
                if this.request_close_window(w, cx) { w.remove_window(); }
            }))
            .on_action(cx.listener(|this, _: &CloseTab, w, cx| {
                if this.tabs.len() > 1 {
                    this.request_close_tab(this.cur, cx);
                } else if this.request_close_window(w, cx) { w.remove_window(); }
            }))
            .on_action(cx.listener(|this, _: &NextTab, _, cx| {
                this.switch_to((this.cur + 1) % this.tabs.len(), cx);
            }))
            .on_action(cx.listener(|this, _: &PrevTab, _, cx| {
                let n = this.tabs.len();
                this.switch_to((this.cur + n - 1) % n, cx);
            }))
            .on_action(cx.listener(|this, _: &LineLeft, _, cx| this.sideways(-1, cx)))
            .on_action(cx.listener(|this, _: &LineRight, _, cx| this.sideways(1, cx)))
            .on_action(cx.listener(|this, _: &Top, _, cx| this.doc_bound(false, cx)))
            .on_action(cx.listener(|this, _: &Bottom, _, cx| this.doc_bound(true, cx)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                if paths.paths().len() > 1 { this.refresh_opening(); }
                for p in paths.paths() {
                    if paths.paths().len() == 1 { this.open(p.clone(), cx); }
                    else { this.open_tab(p.clone(), cx); }
                }
                if !paths.paths().is_empty() { window.activate_window(); }
            }));
        if self.presentation_held {
            // Keep window/tab commands and picture-folder navigation live while the compositor
            // shows the previous file. The new file's form handler and hit targets wait.
            return root.size_full().child(div().size_full().track_focus(&self.focus)
                .when(self.t.photo.is_some(), |d| d.key_context("Doc")));
        }
        root
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg)
            .font_family(UI_FONT)
            .text_color(t.text)
            .text_size(px(13.0))
            .when(dragging_pan, |d| d.cursor(CursorStyle::ClosedHand))
            .when(dragging_line, |d| d.cursor(CursorStyle::ResizeLeftRight))
            .on_action(cx.listener(|this, _: &Print, w, cx| this.ask_print(w, cx)))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.zoom_step(1, cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| this.zoom_step(-1, cx)))
            .on_action(cx.listener(|this, _: &ZoomReset, _, cx| this.set_fit(Fit::Width, cx)))
            .on_action(cx.listener(|this, _: &ActualSize, _, cx| this.zoom_to(1.0, None, cx)))
            .on_action(cx.listener(|this, _: &FitPage, _, cx| this.set_fit(Fit::Page, cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.page_step(1, cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.page_step(-1, cx)))
            .on_action(cx.listener(|this, _: &LineDown, _, cx| { let s = this.scale; this.scroll_by(0.0, (LINE * 1.5 * s) as f64, true, cx) }))
            .on_action(cx.listener(|this, _: &LineUp, _, cx| { let s = this.scale; this.scroll_by(0.0, -(LINE * 1.5 * s) as f64, true, cx) }))
            .on_action(cx.listener(|this, _: &CycleTheme, _, cx| this.cycle_theme(cx)))
            .on_action(cx.listener(|this, _: &AddText, w, cx| this.begin_note(None, w, cx)))
            .on_action(cx.listener(|this, _: &Save, w, cx| this.save(false, w, cx)))
            .on_action(cx.listener(|this, _: &SaveAs, w, cx| this.save(true, w, cx)))
            .on_action(cx.listener(|this, _: &FormCopy, _, cx| this.form_command(crate::pdf::FormEvent::Copy, cx)))
            .on_action(cx.listener(|this, _: &FormCut, _, cx| this.form_command(crate::pdf::FormEvent::Cut { owner: this.hwnd }, cx)))
            .on_action(cx.listener(|this, _: &FormPaste, _, cx| this.form_paste(cx)))
            .on_action(cx.listener(|this, _: &FormSelectAll, _, cx| this.form_command(crate::pdf::FormEvent::SelectAll, cx)))
            .on_action(cx.listener(|this, _: &FormUndo, _, cx| this.form_command(crate::pdf::FormEvent::Undo, cx)))
            .on_action(cx.listener(|this, _: &FormRedo, _, cx| this.form_command(crate::pdf::FormEvent::Redo, cx)))
            .on_action(cx.listener(|this, _: &ToggleSplit, _, cx| this.toggle_split(cx)))
            .on_action(cx.listener(|this, _: &RotateRight, _, cx| this.rotate(1, cx)))
            .on_action(cx.listener(|this, _: &RotateLeft, _, cx| this.rotate(-1, cx)))
            .on_action(cx.listener(|this, _: &ToggleNight, _, cx| this.toggle_setting(settings_ui::Key::Night, cx)))
            .on_action(cx.listener(|this, _: &ToggleClean, _, cx| this.toggle_clean(cx)))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(cx.listener(|this, _: &TogglePin, _, cx| this.toggle_pin(cx)))
            .on_action(cx.listener(|this, _: &OpenSettings, w, cx| this.open_settings(w, cx)))
            .on_action(cx.listener(|this, _: &OpenMore, w, cx| {
                if this.clean_controls_blocked() || this.print_only {
                    return;
                }
                this.menu = None;
                this.tab_menu = false;
                this.more = true;
                this.focus_menu(true, w);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleSync, _, cx| this.toggle_sync(cx)))
            .on_action(cx.listener(|this, _: &Find, w, cx| if this.t.doc.is_some() { this.open_find(w, cx) }))
            .on_action(cx.listener(|this, _: &FindNext, w, cx| if this.t.doc.is_some() { this.find_step(1, w, cx) }))
            .on_action(cx.listener(|this, _: &FindPrev, w, cx| if this.t.doc.is_some() { this.find_step(-1, w, cx) }))
            .on_action(cx.listener(|this, _: &CloseFind, w, cx| this.dismiss(w, cx)))
            .on_action(cx.listener(|this, _: &CopyText, _, cx| {
                if this.t.photo.is_some() { this.copy_photo(cx) } else { this.copy_selection(cx) }
            }))
            .on_action(cx.listener(|this, _: &SelectAllText, _, cx| this.select_all(cx)))
            .on_action(cx.listener(|this, _: &GoToPage, w, cx| this.start_page_edit(w, cx)))
            .on_action(cx.listener(|this, _: &input::Submit, w, cx| this.on_submit(false, w, cx)))
            .on_action(cx.listener(|this, _: &input::SubmitBack, w, cx| this.on_submit(true, w, cx)))
            .on_mouse_move(cx.listener(Self::on_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_up))
            .when(self.clean || matches!(self.drag, Some(Drag::Thumb { .. })), |d| {
                d.on_mouse_up_out(MouseButton::Left, cx.listener(|r, ev, w, cx| {
                    if matches!(r.drag, Some(Drag::Thumb { .. })) {
                        r.on_up(ev, w, cx);
                    }
                }))
            })
            .children(title)
            .child(panes)
            .when(self.clean && (self.clean_home() || self.grip || self.more) && !self.clean_controls_blocked()
                && (!self.t.find.open || self.grip_button_rows() == 0 || self.win.1 >= self.grip_bottom() + 88.0), |d| d.child(self.clean_grip(&t, cx)))
            .when(self.t.find.open && has_doc, |d| d.child(self.find_bar(&t, cx)))
            .when(self.menu.is_some() || (self.more && !self.clean_controls_blocked()) || (self.tab_menu && !self.clean && !modal),
                |d| d.child(self.popup_menu(&t, cx)))
            .children(self.print_overlay(&t, window, cx))
            .children(self.note_overlay(&t, window, cx))
            .children(self.update_overlay(&t, cx))
            .children(self.ask_save_overlay(&t, cx))
            .children(self.recycle_overlay(&t, cx))
    }
}

impl Reader {
    /// One document's area: its pages, scroll bar and size bar. The live pane also has the
    /// keyboard, the side panel, the password card and the pointer's notes; a press or wheel in
    /// the other pane makes it the live one first.
    fn pane(&mut self, t: &Theme, pages: Vec<PaintPage>, bar: Option<Bar>, side: usize, live: bool, cx: &mut Context<Self>) -> AnyElement {
        let page_shadow = t.page_shadow;
        let clean = self.clean;
        let photo = self.t.photo.is_some();
        let photo_paint = if photo { self.photo_paint() } else { None };
        let photo_matte = with_alpha(t.bg, 1.0);
        // While the normal window shrinks, paint the continuous paper only inside its
        // animated bounds. Once settled, the pane itself supplies the paper background.
        let transition_paper = if !photo && clean && self.clean_anim.is_some() {
            self.t.layout.as_ref().map(|(_, l)| {
                let (vw, vh) = self.view_dev();
                let x = -(self.t.scroll.0.floor() as i32);
                let y = -(self.t.scroll.1.floor() as i32);
                let left = x.max(0);
                let right = (x + l.width).min(vw as i32);
                let top = (y - self.clean_padding.0).max(0);
                let bottom = (y + l.height + self.clean_padding.1).min(vh as i32);
                (left, top, right - left, bottom - top)
            })
        } else { None };
        let show_bar = self.bar_shown(side, live);
        // (night pages on a dark theme: an edge, so a dark page doesn't melt into the window)
        let page_edge = if self.settings.night && t.kind != theme::Kind::Light { t.stroke2 } else { t.page_edge };
        let scale = self.scale;
        let paper = self.paper_color();
        // text typed into a form field comes through an input handler, as for any text box
        let input = (live && self.t.form_focus.is_some()).then(|| (self.focus.clone(), cx.entity()));
        let pointer_reader = live.then(|| cx.entity().downgrade());
        let warm = if live { std::mem::take(&mut self.warm) } else { vec![] };
        let doc_view = canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window: &mut Window, app: &mut App| {
                if let Some(reader) = pointer_reader {
                    // Observe the whole window. The grip, page controls and thumb each have an
                    // occluding hitbox, and the pointer can leave the client during a thumb drag.
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, w, cx| {
                        if phase == gpui::DispatchPhase::Capture {
                            let _ = reader.update(cx, |r, cx| {
                                if matches!(r.drag, Some(Drag::Thumb { .. })) || (photo && matches!(r.drag, Some(Drag::Pan { .. }))) {
                                    r.on_move(ev, w, cx);
                                    cx.stop_propagation();
                                } else if r.drag.is_none() {
                                    r.clean_pointer(ev.position.x.into(), ev.position.y.into(), cx);
                                }
                            });
                        }
                    });
                }
                if let Some((focus, entity)) = &input {
                    window.handle_input(focus, gpui::ElementInputHandler::new(bounds, entity.clone()), app);
                }
                let o = bounds.origin;
                let r = |x: f32, y: f32, w: f32, h: f32| {
                    Bounds::new(point(o.x + px(x / scale), o.y + px(y / scale)), size(px(w / scale), px(h / scale)))
                };
                // (handed to the GPU, not drawn: nothing shows through an empty mask)
                if !warm.is_empty() {
                    let (n, t0) = (warm.len(), Instant::now());
                    window.with_content_mask(Some(gpui::ContentMask { bounds: Bounds::default() }), |window| {
                        for image in warm {
                            let _ = window.paint_image(Bounds::new(o, size(px(1.), px(1.))), Corners::default(), image, 0, false);
                        }
                    });
                    trace::zoom(|| format!("tiles to the GPU ahead: {n} in {:.2} ms", t0.elapsed().as_secs_f64() * 1e3));
                }
                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                    if let Some(photo) = photo_paint {
                        photo.draw(r, photo_matte, window);
                        return;
                    }
                    if let Some((x, y, w, h)) = transition_paper && w > 0 && h > 0 {
                        window.paint_quad(gpui::fill(r(x as f32, y as f32, w as f32, h as f32), paper));
                    }
                    let t0 = Instant::now();
                    for p in &pages {
                        let rect = r(p.x as f32, p.y as f32, p.w as f32, p.h as f32);
                        if !clean && page_shadow.a > 0.0 {
                            window.paint_shadows(
                                rect,
                                Corners::default(),
                                &[
                                    BoxShadow { color: with_alpha(page_shadow, page_shadow.a * 0.7), offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) },
                                    BoxShadow { color: with_alpha(page_shadow, page_shadow.a * 0.5), offset: point(px(0.), px(4.)), blur_radius: px(14.), spread_radius: px(0.) },
                                ],
                            );
                        }
                        if !clean { window.paint_quad(gpui::fill(rect, paper)); }
                        for tl in p.under.iter().chain(p.tiles.iter()) {
                            let _ = window.paint_image(r(tl.x, tl.y, tl.w, tl.h), Corners::default(), tl.image.clone(), 0, false);
                        }
                        for &(x, y, w, h, kind) in &p.marks {
                            let b = r(x, y, w, h);
                            let q = match kind {
                                1 => gpui::fill(b, gpui::rgba(0xff8a0070)).border_widths(px(1.5)).border_color(gpui::rgba(0xe25c00ff)).corner_radii(px(2.5)),
                                2 => gpui::fill(b, gpui::rgba(0x0078d74a)),
                                _ => gpui::fill(b, gpui::rgba(0xffc40052)).corner_radii(px(2.5)),
                            };
                            window.paint_quad(q);
                        }
                        if !clean && page_edge.a > 0.0 {
                            window.paint_quad(gpui::outline(rect, page_edge, gpui::BorderStyle::Solid));
                        }
                    }
                    // (a long one: tiles went to the GPU as they were first drawn)
                    let took = t0.elapsed().as_secs_f64() * 1e3;
                    if took > 1.0 {
                        trace::zoom(|| format!("pages painted in {took:.2} ms"));
                    }
                });
            },
        )
        .size_full();

        let dragging_pan = matches!(self.drag, Some(Drag::Pan { .. }));
        let drop_bg = t.drop;
        // Without the gutter the thumb is over the document, including white paper in dark mode.
        // (the family's thumb: `border_strong`, `muted` under the pointer, section 6)
        let (thumb, thumb_hot) = if self.clean {
            let c = with_alpha(if paper.l > 0.5 { gpui::black() } else { gpui::white() }, 0.56);
            (c, with_alpha(c, 0.76))
        } else {
            (t.border_strong, t.text2)
        };
        let bar_hot = self.bar_hover == Some(side) || matches!(self.drag, Some(Drag::Thumb { .. }));
        // the bar's last moment after scrolling: it fades (one animation, started once)
        let bar_fade = if self.bar_near != Some(side) && !bar_hot {
            self.bar_until.map(|(_, until)| until.saturating_duration_since(Instant::now())).filter(|r| *r <= clean::BAR_FADE)
        } else {
            None
        };
        let has_doc = self.t.doc.is_some();
        let welcome = !has_doc && !photo && self.t.opening.is_none() && self.t.error.is_none() && self.t.password.is_none();
        let size_bar = (has_doc || photo) && (!self.clean || (live && self.t.page_edit));
        let note_bottom = if size_bar { 64.0 } else { 20.0 };
        let turn_action = self.rotation_hint == Some(self.t.doc_id) && self.photo_save_ready();
        let saving_photo = live && photo && self.t.saving;
        let note = if saving_photo {
            Some(SharedString::from("Saving…"))
        } else {
            self.toast.clone().filter(|_| live && (self.rotation_hint.is_none() || turn_action))
        };
        let width = self.view.0;
        let single = self.split.is_none();

        div()
            .id(("pane", side))
            .relative()
            .when(photo, |d| d.bg(photo_matte))
            .when(clean && self.clean_anim.is_none() && has_doc, |d| d.bg(paper))
            .h_full()
            .when(single, |d| d.flex_1().w_full())
            .when(!single, |d| d.w(px(width)).flex_none())
            .overflow_hidden()
            // (focus lives here, not on the root: a focusable root would claim every click, title
            // bar included, and Windows could no longer move or maximize)
            .when(live, |d| {
                d.track_focus(&self.focus)
                    .key_context(if welcome { "Welcome" } else if photo { "Doc Photo" } else if self.t.form_focus.is_some() { "Form" } else { "Doc" })
                    .when(photo, |d| d.on_key_down(cx.listener(Self::on_photo_delete)))
                    .when(welcome, |d| d.on_key_down(cx.listener(Self::on_start_key)))
                    .when(!photo && !welcome, |d| d.on_key_down(cx.listener(Self::on_form_key)))
            })
            .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(drop_bg))
            .capture_any_mouse_down(cx.listener(move |this, _: &MouseDownEvent, _, cx| this.focus_pane(side, cx)))
            .on_scroll_wheel(cx.listener(move |this, ev: &ScrollWheelEvent, w, cx| {
                this.focus_pane(side, cx);
                this.on_wheel(ev, w, cx)
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_doc_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_doc_right))
            .when(live && !dragging_pan, |d| match (&self.drag, &self.hover) {
                (Some(Drag::Select), _) | (None, Hover::Text) => d.cursor(CursorStyle::IBeam),
                (None, Hover::Link(_)) => d.cursor(CursorStyle::PointingHand),
                (None, Hover::Field(k)) if forms_ui::is_text(*k) => d.cursor(CursorStyle::IBeam),
                (None, Hover::Field(k)) if *k != 0 => d.cursor(CursorStyle::PointingHand),
                (Some(Drag::Field { .. }), _) => d.cursor(CursorStyle::IBeam),
                _ => d,
            })
            .child(doc_view)
            .when(photo && live && self.drag.is_none() && self.menu.is_none() && !self.clean_controls_blocked(), |d| d.children(self.photo_arrows(t, cx)))
            .when_some(bar.filter(|_| has_doc && show_bar), |d, bar| {
                d.child(
                    div()
                        .id("scrollbar")
                        .occlude()
                        .group("sb")
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(px(crate::theme::tokens::size::SCROLLBAR_WIDTH))
                        .on_hover(cx.listener(move |r, hover: &bool, _, cx| {
                            let now = if *hover { Some(side) } else { None };
                            if r.bar_hover != now && (*hover || r.bar_hover == Some(side)) {
                                r.bar_hover = now;
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |r, ev, w, cx| {
                            r.focus_pane(side, cx);
                            r.on_bar_down(ev, w, cx);
                        }))
                        // (the bar hides the window under it from the pointer: dragging the thumb
                        // straight down the bar is followed here)
                        .on_mouse_move(cx.listener(Self::on_move))
                        .on_mouse_up(MouseButton::Left, cx.listener(Self::on_up))
                        .child({
                            // 3 px, 6 under the pointer (a hover style can't change a size in
                            // GPUI: the pointer is followed instead)
                            let w = if bar_hot { 6.0 } else if self.clean { 4.0 } else { 3.0 };
                            let thumb_el = div()
                                .absolute()
                                .right(px(2.0))
                                .top(px(bar.top))
                                .h(px(bar.len))
                                .w(px(w))
                                .when(self.clean, |d| {
                                    let outline = if paper.l > 0.5 { gpui::white() } else { gpui::black() };
                                    d.border_1().border_color(with_alpha(outline, 0.56))
                                })
                                .rounded(px(crate::theme::tokens::radius::SCROLL_THUMB))
                                .bg(if bar_hot { thumb_hot } else { thumb });
                            match bar_fade {
                                Some(left) => {
                                    let from = (left.as_secs_f32() / clean::BAR_FADE.as_secs_f32()).clamp(0.0, 1.0);
                                    gpui::AnimationExt::with_animation(
                                            thumb_el,
                                            ("scroll-fade", self.bar_gen),
                                            gpui::Animation::new(left.max(Duration::from_millis(1))),
                                            move |d, p| d.opacity(from * (1.0 - p)),
                                        )
                                        .into_any_element()
                                }
                                None => thumb_el.into_any_element(),
                            }
                        }),
                )
            })
            .when(live && (has_doc || photo) && self.sidebar_pref().enabled && self.t.side.t > 0.0 && !self.flown_out() && !self.sidebar_docked(), |d| d.child(self.side_panel(t, cx)))
            .when(size_bar, |d| {
                // (the pane without the keyboard: a quieter size bar)
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(px(16.0))
                        .flex()
                        .justify_center()
                        .when(!live, |d| d.opacity(0.62))
                        .child(if self.clean {
                            let pages = self.t.doc.as_ref().map_or(0, |doc| doc.pages.len());
                            self.page_editor(t, pages, cx).into_any_element()
                        } else {
                            self.size_bar(t, cx).into_any_element()
                        }),
                )
            })
            .when(welcome, |d| {
                d.child(self.empty_state(t, cx))
            })
            .children(self.photo_error(t, cx))
            .children(self.error_card(t, cx))
            .when(live, |d| d.children(self.password_card(t, cx)))
            .when_some(match &self.hover { Hover::Link(u) if live && self.drag.is_none() && self.toast.is_none() => u.clone(), _ => None }, |d, url| {
                d.child(
                    div()
                        .absolute()
                        .left(px(12.0))
                        .bottom(px(note_bottom))
                        .max_w(px((self.view.0 - 24.0).clamp(1.0, 520.0)))
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(crate::theme::tokens::radius::CONTROL))
                        .bg(t.pill)
                        .border_1()
                        .border_color(t.stroke2)
                        .text_size(px(12.0))
                        .text_color(t.text2)
                        .truncate()
                        .child(url),
                )
            })
            .when_some(note, |d, text| {
                d.child(
                    div().absolute().left_0().right_0().bottom(px(note_bottom)).flex().justify_center().child(
                        div()
                            .id("toast")
                            .occlude()
                            .when(turn_action, |d| d.p(px(4.)))
                            .when(!turn_action, |d| d.px(px(12.)).py(px(8.)))
                            .rounded(px(crate::theme::tokens::radius::CARD))
                            .bg(t.pill)
                            .border_1()
                            .border_color(t.stroke2)
                            .text_size(px(13.0))
                            .text_color(t.text)
                            .shadow(vec![
                                BoxShadow { color: t.shadow2, offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.) },
                                BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) },
                            ])
                            .when(turn_action, |d| d.child(self.rotation_button(text.clone(), t, cx)))
                            .when(!turn_action && (!self.toast_error || saving_photo), |d| {
                                d.max_w(px((self.view.0 - 16.).max(1.))).whitespace_normal().child(text.clone())
                            })
                            // (an error: wrapped, never cut; Copy puts it on the clipboard, a click
                            // anywhere else on it closes it)
                            .when(self.toast_error && !saving_photo, |d| {
                                let copy = text.clone();
                                d.max_w(px((self.view.0 - 24.0).clamp(1.0, 520.0)))
                                    .flex()
                                    .items_start()
                                    .gap(px(12.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|r, _: &ClickEvent, _, cx| {
                                        r.toast = None;
                                        r.toast_error = false;
                                        cx.notify();
                                    }))
                                    .child(error_line(&t, text.clone(), 13.0).flex_1().min_w_0())
                                    .child(
                                        div()
                                            .id("toast-copy")
                                            .flex_none()
                                            .text_color(t.accent_fg)
                                            .underline()
                                            .child("Copy")
                                            .on_click(cx.listener(move |r, _: &ClickEvent, _, cx| {
                                                cx.stop_propagation();
                                                if crate::clipboard::text(r.hwnd, &copy) {
                                                    r.show_toast("Copied".into(), cx);
                                                }
                                            })),
                                    )
                            }),
                    ),
                )
            })
            .into_any_element()
    }
}

// ---- several windows in one Skyleaf --------------------------------------------------------
//
// Starting the graphics driver takes most of a start (about 0.2 s) and of the memory. A file
// opened while Skyleaf runs is therefore handed to it and gets a window there.

thread_local! {
    /// Windows on their way (their file's size is being read): Skyleaf stays for them.
    static COMING: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How long a new window waits for its file's dimensions, to open at the right size at once.
const SIZE_WAIT: Duration = Duration::from_millis(120);

fn readers(cx: &App) -> Vec<gpui::WindowHandle<Reader>> {
    cx.windows().iter().filter_map(|w| w.downcast::<Reader>()).collect()
}

/// The reader window used last.
fn front(cx: &App) -> Option<gpui::WindowHandle<Reader>> {
    readers(cx).into_iter().max_by_key(|w| w.read(cx).ok().map(|r| r.last_active))
}

/// Files handed over by another Skyleaf (opened from Explorer while this one runs) open in a
/// window or a tab here, as Settings say, and it comes to the front.
pub fn listen(inbox: flume::Receiver<crate::ipc::Request>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while let Ok(request) = inbox.recv_async().await {
            if cx.update(|cx| take_request(request, cx)).is_err() {
                break;
            }
        }
    })
    .detach();
}

pub fn take_request(path: crate::ipc::Request, cx: &mut App) {
    let Some(window) = front(cx) else {
        open_window(path, None, cx);
        return;
    };
    let _ = window.update(cx, |r, window, cx| {
        if !path.is_some_and(|p| r.open(p, cx)) {
            window.activate_window();
        }
        cx.notify();
    });
}

/// Whether Skyleaf has nothing left to show: no window, and none coming.
pub fn finished(cx: &App) -> bool {
    cx.windows().is_empty() && COMING.get() == 0
}

/// A window of its own for `path` in this process. If Windows refuses it, the file opens in a
/// tab of `from`.
fn open_window(path: Option<PathBuf>, from: Option<gpui::WeakEntity<Reader>>, cx: &mut App) {
    COMING.set(COMING.get() + 1);
    let settings = Settings::load();
    let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)).unwrap_or_default();
    let photo = path.as_deref().is_some_and(crate::photo::is_photo);
    let worker = Worker::start(exe_dir, photo);
    if let Some(p) = path.as_ref().filter(|_| !photo) {
        worker.open(1, p.clone(), None);
    }
    let first_photo = path.as_deref().filter(|_| photo).map(|p| Reader::first_photo(p, &settings));
    cx.spawn(async move |cx| {
        let until = Instant::now() + SIZE_WAIT;
        while path.is_some() && Instant::now() < until
            && first_photo.as_ref().map_or(worker.rx.is_empty(), |p| p.first_size().is_none())
        {
            cx.background_executor().timer(Duration::from_millis(3)).await;
        }
        let _ = cx.update(|cx| {
            COMING.set(COMING.get().saturating_sub(1));
            match new_window(cx, worker, first_photo, path.clone(), settings, None) {
                Some(window) => {
                    let _ = window.update(cx, |_, w, _| w.activate_window());
                }
                None => {
                    let shown = from.zip(path).and_then(|(r, p)| r.update(cx, |r, cx| {
                        r.show_toast("Couldn't open a new window. Opening a tab instead.".into(), cx);
                        r.open_tab(p, cx);
                    }).ok());
                    if shown.is_none() && finished(cx) {
                        cx.quit();
                    }
                }
            }
        });
    })
    .detach();
}

/// The rest of the files given at start, in tabs of their own.
pub fn open_more(window: gpui::WindowHandle<Reader>, paths: Vec<PathBuf>, cx: &mut App) {
    if paths.is_empty() {
        return;
    }
    let _ = window.update(cx, |r, _, cx| {
        for p in paths {
            r.open_tab(p, cx);
        }
    });
}

/// The main screen's work area (above the taskbar), in logical px: x, y, width, height.
pub(crate) fn work_area() -> Option<(f32, f32, f32, f32)> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::HiDpi::GetDpiForSystem;
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let mut r = RECT::default();
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut RECT as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.ok()?;
    let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    (w > 0.0 && h > 0.0).then(|| (r.left as f32 / scale, r.top as f32 / scale, w / scale, h / scale))
}

/// The start screen's window (logical px): room for its recent files.
const START: (f32, f32) = (920.0, 720.0);

pub fn new_window(cx: &mut App, worker: Worker, first_photo: Option<crate::photo::Worker>, path: Option<PathBuf>, settings: Settings, print_paths: Option<Vec<PathBuf>>) -> Option<gpui::WindowHandle<Reader>> {
    use gpui::{TitlebarOptions, WindowOptions};
    let print_only = print_paths.is_some();
    // WIC knows the dimensions before it decodes the preview. PDFium will
    // usually have sent the first page sizes by now too. Never wait for either.
    let positions = if print_only { Positions::default() } else { Positions::load() };
    let mut settings = settings;
    let client_origin = if print_only { None } else { placement::load() };
    let monitor = placement::work(client_origin);
    let work = monitor.map(|m| m.0).or_else(work_area);
    let mut first_pdf = None;
    let mut sized = false;
    let mut short = false;
    let mut compact = false;
    let start_clean = !print_only && settings.start_clean(path.as_deref());
    if !print_only && let Some((_, _, ww, wh)) = work {
        let h = wh.round().max(320.0);
        settings.width = (h * 0.82).round().clamp(420.0, (ww * 0.9).max(420.0));
        settings.height = h;
        if !start_clean && let Some(path) = path.as_ref() {
            let mut turn = positions.rot(path);
            let content = if let Some(photos) = &first_photo {
                photos.first_size().map(|(size, stamp)| {
                    turn = positions.photo_rot(path, stamp);
                    sidebar::Content::Image(size)
                })
            } else {
                first_pdf = worker.rx.try_recv().ok();
                match &first_pdf {
                    Some(Msg::Opened { doc: 1, info }) => info.pages.first().copied().map(sidebar::Content::Page),
                    _ => None,
                }
            };
            let scale = monitor.map_or_else(|| unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() } as f32 / 96., |m| m.1);
            if let Some(size) = content.and_then(|c| c.opening_size(h, scale, turn, Reader::title_height(settings.ui_size), 0.)) {
                settings.width = size.width.min(ww * 0.92).max(420.);
                settings.height = size.short_height.unwrap_or(h);
                short = size.short_height.is_some();
                sized = true;
            }
        }
        // nothing to show yet but a few lines: not a window of the screen's whole height
        if path.is_none() || matches!(first_pdf, Some(Msg::OpenFailed { .. })) {
            (settings.width, settings.height) = (START.0.min(ww * 0.92), START.1.min(h));
            (short, compact) = (true, true);
        }
    }
    let size_ = if print_only { size(px(860.), px(620.)) } else { size(px(settings.width), px(settings.height)) };
    let bounds = match work {
        Some((wx, wy, ww, _)) if !print_only => Bounds::new(point(px(wx + ((ww - settings.width) / 2.0).max(0.0)), px(wy)), size_),
        _ => Bounds::centered(None, size_, cx),
    };
    // (it opens as a window, never maximized: a maximized window showed pages full-screen and
    // enlarged; the user maximizes it when they want to)
    let wait_for_content = start_clean && path.is_some();
    let opening = Opening { path, settings, print_paths, positions, first_pdf, sized, compact, origin: client_origin };
    let handle = cx
        .open_window(
            WindowOptions {
                windows_wait_for_content: wait_for_content,
                windows_work_area_fit: (!print_only).then_some(gpui::WindowsWorkAreaFit { client_origin, full_height: !short, max_width: 0.92 }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some(if print_only { "Print with Skyleaf" } else { "Skyleaf" }.into()), appears_transparent: true, ..Default::default() }),
                window_min_size: Some(size(px(420.0), px(320.0))),
                app_id: Some("Skyleaf".into()),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Reader::new(window, cx, worker, first_photo, opening)),
        )
        .ok()?;
    Some(handle)
}

#[cfg(test)]
mod tests {
    #[test]
    fn failed_thumbnail_retries_once_and_recovers_when_scrolled_back() {
        let mut side = Side::new();
        let item = (7, 2, 128, 140, 0);
        assert_eq!(side.thumbnail_requests(vec![item]), Some(vec![item]));
        assert_eq!(side.thumbnail_requests(vec![item]), None);
        side.thumbnail_failed(item);
        assert_eq!(side.thumbnail_requests(vec![item]), Some(vec![item]));
        side.thumbnail_failed(item);
        assert_eq!(side.thumbnail_requests(vec![item]), None);
        side.thumbnail_requests(vec![]);
        assert_eq!(side.thumbnail_requests(vec![item]), Some(vec![item]));
    }

    #[test]
    fn a_tall_clean_sheet_keeps_distant_tile_rows_distinct() {
        let page = layout::paper_layout(&[(0.125, 14_400.)], false, 1024, 1.).pages[0];
        let grid = layout::grid(page.w, page.h);
        let row = 65_536;
        assert!(row < grid.ny);
        let first = TileKey { doc: 1, page: 0, page_w: page.w as u32, page_h: page.h as u32, tx: 0, ty: 0, look: 0 };
        let lower = TileKey { ty: row, ..first };
        assert_ne!(first, lower);
        assert_eq!(preview_rect(&lower, page)[1], grid.rect(page.w, page.h, 0, row).1);
    }
    #[test]
    fn clean_open_can_present_after_tile_retries_are_exhausted() {
        use super::VisibleTiles;
        let mut visible = VisibleTiles::Complete;
        visible.missing(false);
        assert_eq!(visible, VisibleTiles::Partial);
        visible.missing(true);
        assert_eq!(visible, VisibleTiles::Pending);
        visible.missing(false);
        assert_eq!(visible, VisibleTiles::Pending);
    }
    use super::*;

    #[test]
    fn wheel_speeds_up_gently() {
        assert_eq!((wheel_boost(1), wheel_boost(3)), (1.0, 1.0));
        assert!(wheel_boost(4) > 1.0 && wheel_boost(10) > wheel_boost(5));
        assert_eq!(wheel_boost(100), 6.0);
    }

    #[test]
    fn turning_points_and_rects() {
        for q in 0..4u8 {
            for pt in [(0.1, 0.2), (0.9, 0.05), (0.5, 0.5)] {
                let back = unrot_point(q, rot_point(q, pt));
                assert!((back.0 - pt.0).abs() < 1e-6 && (back.1 - pt.1).abs() < 1e-6);
            }
        }
        // a quarter clockwise: the top left corner goes to the top right
        assert_eq!(rot_point(1, (0.0, 0.0)), (1.0, 0.0));
        assert_eq!(rot_rect(1, [0.1, 0.2, 0.3, 0.4]), [0.6, 0.1, 0.8, 0.3]);
        assert_eq!(rot_rect(2, [0.0, 0.0, 0.5, 0.25]), [0.5, 0.75, 1.0, 1.0]);
    }

    #[test]
    fn a_partial_resize_preview_does_not_erase_the_other_half_of_the_sheet() {
        let page = layout::PageBox { x: 0, y: 0, w: 1201, h: 900 };
        let full = TileKey { doc: 1, page: 0, page_w: 960, page_h: 720, tx: 0, ty: 0, look: 0 };
        let left = TileKey { page_w: 1100, page_h: 825, ..full };
        let right = TileKey { tx: 1, ..left };
        let entire = [0, 0, page.w, page.h];
        assert_eq!(paper_preview_size(&[full, left], page, entire, false), Some(((960, 720), true)));
        assert_eq!(paper_preview_size(&[left], page, entire, false), Some(((1100, 825), false)));
        let split = preview_rect(&left, page)[2];
        assert_eq!(split, preview_rect(&right, page)[0]);
        assert_eq!(preview_rect(&right, page)[2], page.w);
        assert_eq!(paper_preview_size(&[full, left], page, [0, 0, split, page.h], false), Some(((1100, 825), true)));
        assert_eq!(paper_preview_size(&[full, left, right], page, entire, false), Some(((1100, 825), true)));
        // a zoom's stand-in: what covers the view, and of those the sharpest
        let small = TileKey { page_w: 700, page_h: 525, ..full };
        assert_eq!(paper_preview_size(&[small, full, left], page, entire, true), Some(((960, 720), true)));
        assert_eq!(paper_preview_size(&[small, left], page, entire, true), Some(((700, 525), true)));
    }

    #[test]
    fn night_pages_turn_lightness_over() {
        // white paper, black ink, pure red (BGRA)
        let mut px = vec![255, 255, 255, 255, 0, 0, 0, 255, 0, 0, 255, 255];
        crate::pdf::night(&mut px, 2);
        let (paper, ink) = NIGHT[1];
        assert_eq!(&px[0..3], &[paper[2], paper[1], paper[0]], "white paper → the night paper (BGR)");
        assert_eq!(&px[4..7], &[ink[2], ink[1], ink[0]], "black ink → the night ink");
        assert!(px[10] > px[8] && px[10] > px[9], "red stays red");
        let mut white = vec![255, 255, 255, 255];
        crate::pdf::night(&mut white, 3);
        assert_eq!(&white[0..3], &[0, 0, 0]);
    }

    #[test]
    fn page_positions_round_trip() {
        // a short page among letter pages, at two zooms (as two documents side by side would be)
        let pts = [(612.0, 792.0), (612.0, 792.0), (300.0, 400.0), (612.0, 792.0)];
        for zoom in [0.5f32, 1.3] {
            let l = layout::layout(&pts, zoom, 1.5, 900);
            for pos in [0.0, 0.25, 1.0, 1.5, 2.9, 3.0, 3.4] {
                let y = page_y(&l, pos);
                assert!((page_pos(&l, y) - pos).abs() < 0.01, "zoom {zoom} pos {pos}: y {y} -> {}", page_pos(&l, y));
            }
            // above the first page and past the end stay in range
            assert_eq!(page_pos(&l, -50.0), 0.0);
            assert!(page_pos(&l, l.height as f64 * 2.0) <= 4.0);
            assert!(page_y(&l, 99.0) <= l.height as f64);
        }
        // the same place in both layouts: page 2's middle lines up whatever the zoom
        let (a, b) = (layout::layout(&pts, 0.5, 1.0, 600), layout::layout(&pts, 1.3, 1.0, 600));
        let pb = page_pos(&b, page_y(&b, page_pos(&a, page_y(&a, 2.5))));
        assert!((pb - 2.5).abs() < 0.01);
        assert_eq!(page_pos(&layout::layout(&[], 1.0, 1.0, 600), 10.0), 0.0);
    }
}
