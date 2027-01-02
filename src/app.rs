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
        Open, NewNote, FindNote, Print, AddText, ZoomIn, ZoomOut, ActualSize, FitPage, PageDown, PageUp, LineDown, LineUp, LineLeft,
        LineRight, Top, Bottom, Find, FindNext, FindPrev, CloseFind, CopyText, SelectAllText,
        GoToPage, NextTab, PrevTab, CloseTab, ToggleSplit, ToggleSync, RotateRight, RotateLeft, ToggleNight, Save, SaveAs,
        FormCopy, FormCut, FormPaste, FormSelectAll, FormUndo, FormRedo, PrintGo, PrintPrev, PrintNext, PrintFirst,
        PrintLast, ToggleClean, TogglePin, ToggleSidebar, OpenSettings, MenuNext, MenuPrev,
        MenuFirst, MenuLast, MenuRun, OpenMore, TabNext, TabPrev, DialogRun, DialogUp, DialogDown
    ]
);

actions!(skyleaf, [StepGlass, FocusGlass, DetachTab]);

pub(crate) fn launch_settings(pinned: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::process::Command::new(exe).arg("--settings").args(pinned.then_some("--pinned")).spawn()
        .map(drop).map_err(|e| format!("Couldn’t open Settings.\n\n{e}"))
}

mod card;
mod chrome;
use crate::notes::viewer_tray as tray;
pub(crate) use clean::paper_window::arranged;
mod clean;
mod doc_cards;
mod find;
mod flyout;
mod forms_ui;
mod instances;
mod mixed_tabs;
pub use mixed_tabs::paired_reader;
mod keys;
mod menus;
mod opacity;
mod messages;
mod page_text;
mod pane;
mod photo_actions;
mod photo_files;
mod photo_save;
mod photos;
mod placement;
mod pointer;
mod print_dialog;
mod settings_ui;
mod side_panel;
mod sidebar;
mod size_bar;
mod tabs;
mod text_tool;
mod thumbnail_strip;
mod tiles;
mod title_bar;
mod transition;
mod under;
mod updates;
mod view;
mod welcome;
mod widgets;

pub use instances::{finished, listen, listen_theme, new_window, open_more, take_request};
pub use keys::bind_keys;
use find::Finder;
use forms_ui::AskSave;
use instances::{open_window, other_windows, readers, work_area};
use photo_files::PhotoTab;
use print_dialog::PrintDialog;
use updates::UpdateCard;
use welcome::RecentFile;
use widgets::*;

/// A mouse wheel's "line" (Windows sends three per notch: about 100 px a notch, as in Edge).
const LINE: f32 = 33.0;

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

#[derive(Clone, Copy)]
enum Drag {
    /// (what the pages have followed so far: their zoom can change on the way)
    Pan { mouse: (f32, f32) },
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
    sync_at: Option<Together>,
}

/// Two documents scrolled together.
#[derive(Clone, Copy)]
struct Together {
    /// The tabs and documents this was measured for.
    pair: (usize, usize, u64, u64),
    /// How far the other is ahead, in pages.
    lead: f64,
    /// Where the live one was.
    at: f64,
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

/// The line between two panes (hit area; drawn as a hairline).
const DIVIDER_W: f32 = 7.0;

fn file_name(p: &std::path::Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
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

struct PaintPage {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    under: Vec<PaintTile>,
    tiles: Vec<PaintTile>,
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
    token: usize,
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
    // A dragged tab restores the same point at the centre of its first real viewport.
    arrival: Option<(usize, f64, f64)>,
    side: Side,
}

impl TabState {
    fn new(fit: Fit, zoom: f32, opening_id: u64, opening: Option<PathBuf>) -> TabState {
        TabState {
            token: mixed_tabs::token(),
            rot: 0,
            dirty: false,
            inflight: 0,
            saving: false,
            form_focus: None,
            doc_id: 0,
            opening_id,
            doc: None,
            photo: None,
            opening,
            error: None,
            fit,
            zoom,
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
            arrival: None,
            side: Side::new(),
        }
    }
}

pub struct Reader {
    pair: Option<Box<mixed_tabs::Pair>>,
    sheet: gpui::WindowHandle<Reader>,
    print_only: bool,
    /// The window's size when it opened (one sized by hand meanwhile isn't fitted to its document).
    opened_size: (f32, f32),
    /// The print window was brought up normal and in front (once).
    print_shown: bool,
    /// The window has not yet been fitted to the first document's page (once, until sized by the user).
    size_to_doc: bool,
    /// The corner it opened at (where a window was last put), and when it was last in front.
    first_origin: Option<(i32, i32)>,
    last_active: Instant,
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
    /// The frame Windows was last told to draw: dark or light.
    applied: Option<bool>,
    title_dirty: bool,
    drag: Option<Drag>,
    view: (f32, f32),
    scale: f32,
    toast: Option<SharedString>,
    /// The toast is an error (D23: red with the warning sign; it stays until clicked).
    toast_error: bool,
    toast_id: u64,
    rotation_hint: Option<u64>,
    /// Fit the native frame to the sheet. Commands are independent of geometry.
    clean: bool,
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
    chrome: chrome::Chrome,
    alpha: u8,
    owns_layer: bool,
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
    first_placement: Option<clean::PaperWindow>,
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
    find_above: bool,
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
    origin: Option<(i32, i32)>,
}

impl Drop for Reader {
    fn drop(&mut self) {
        tray::forget(self.hwnd);
    }
}

impl Reader {
    fn new(window: &mut Window, cx: &mut Context<Self>, worker: Worker, first_photo: Option<crate::photo::Worker>, opening: Opening) -> Self {
        let Opening { path, settings, print_paths, positions, first_pdf, sized, origin } = opening;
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
                if this.settings_window.is_some() { cx.notify(); }
            } else if !this.print_only {
                // (Windows can end Skyleaf without closing its windows, when it restarts)
                this.save_places();
            }
            if window.is_window_active() && this.t.photo.is_some() && this.t.opening.is_none()
                && let Some(worker) = &this.photo_worker {
                worker.refresh_folder(this.t.doc_id);
            }
        })
        .detach();
        let this = cx.entity().downgrade();
        if !print_only { Self::start_update_timer(cx); }
        window.on_window_should_close(cx, move |_, cx| match this.upgrade() {
            Some(this) => this.update(cx, |r, cx| r.request_close_window(cx)),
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
            pair: None,
            sheet: gpui::WindowHandle::new(window.window_handle().window_id()),
            print_only,
            opened_size: (initial.width.into(), initial.height.into()),
            print_shown: false,
            size_to_doc: !print_only && !sized,
            first_origin: origin,
            last_active: Instant::now(),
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
            first_placement: None,
            zoom_cover: None,
            backdrops: Default::default(),
            backdrops_shown: Default::default(),
            backdrops_retired: Default::default(),
            settings_window: None,
            presented_file: None,
            opening_paper: None,
            presentation_held: !print_only && opening.is_some(),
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
            chrome: chrome::Chrome::new(),
            alpha: 255,
            owns_layer: false,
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
            find_above: false,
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
        theme::theme(theme::kind_for(self.settings.theme, self.system_light))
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

    /// The zoom a document opens at: the one chosen in Settings, or the last one used.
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

    /// Writes the preferences and passes them on to the other windows. False when the file
    /// couldn't be written.
    fn save_settings(&mut self, cx: &mut Context<Self>) -> bool {
        self.settings.zoom = self.zoom_setting();
        let saved = self.settings.save();
        if saved {
            let me = cx.entity_id();
            cx.defer(move |cx| {
                for window in readers(cx) {
                    let _ = window.update(cx, |r, _, cx| if cx.entity_id() != me { r.refresh_settings(cx) });
                }
            });
        }
        saved
    }

    /// Takes over preferences changed in another window, and shows them.
    fn refresh_settings(&mut self, cx: &mut Context<Self>) {
        let old = self.settings.clone();
        self.settings.refresh();
        if self.settings == old {
            return;
        }
        for (images, side) in [(false, old.pdf_side), (true, old.image_side)] {
            self.sidebar_changed(images, side);
        }
        if self.settings.theme != old.theme {
            self.system_light = backdrop::system_light();
            self.applied = None;
        }
        self.recent_dirty |= self.settings.recent != old.recent;
        cx.notify();
    }

    /// Remembers where each document is read and at what zoom.
    fn save_places(&mut self) {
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

    fn new_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu_open() {
            self.close_menus();
            window.focus(&self.focus);
        }
        self.offer(crate::mixed::Pick::Blank, cx);
    }

    fn note_request(&mut self, verb: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.clean_controls_blocked() || self.print_only { return; }
        if self.menu_open() {
            self.close_menus();
            window.focus(&self.focus);
            cx.notify();
        }
        let result = std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg(verb).spawn());
        if let Err(error) = result {
            self.show_error(format!("Couldn’t open Notes.\n\n{error}"), cx);
        }
    }

    /// Opens a file in a tab here, or in a window of its own (then true), as Settings say.
    pub fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) -> bool {
        if self.pair.is_some() || crate::notes::is_text(&path) {
            self.open_tab(path, cx);
            return true;
        }
        self.refresh_settings(cx);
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
        // Keep this after the modal guard and before changing any tab state.
        // A multi-file drop and a deferred open both pass through here.
        if crate::notes::is_text(&path) {
            self.offer(crate::mixed::Pick::Open(vec![path]), cx);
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
        // Opening preferences apply to the first file in a window. A new tab
        // inherits the existing window even if file types have different defaults.
        if self.pair.is_none() && self.tabs.len() == 1 && self.split.is_none() && self.clean != self.settings.start_clean(Some(&path)) {
            self.toggle_clean(cx);
        }
        self.open_with(path, None, cx);
    }

    // ---- tabs --------------------------------------------------------------------------------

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

    // ---- text, links, go to page, password ----------------------------------------------------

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
        } else {
            if let Some(rails) = self.chrome.rails.as_mut() { rails.hide(); }
        }
    }

    // ---- side panel ------------------------------------------------------------------------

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
        self.release_alpha();
        cx.notify();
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

    fn ask_print(&mut self, cx: &mut Context<Self>) {
        self.form_leave(cx);
        if self.t.doc.is_none() && self.t.photo.as_ref().is_none_or(|p| p.image.is_none()) { return }
        if self.printing || self.asking || (self.t.photo.is_some() && !self.photo_ready()) {
            return;
        }
        if self.t.doc.as_ref().is_some_and(|d| !d.can_print) {
            self.show_toast("This PDF doesn't allow printing".into(), cx);
            return;
        }
        if self.print.is_some() {
            self.close_print(cx);
        } else {
            self.open_print(cx);
        }
    }

    // ---- each frame --------------------------------------------------------------------------
}

const BAR_PAD: f32 = 4.0;

// ---- drawing -------------------------------------------------------------------------------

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
        if self.applied != Some(t.dark()) {
            backdrop::apply(window, t.dark());
            self.applied = Some(t.dark());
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
                .on_action(cx.listener(|r, _: &input::Submit, w, cx| r.on_submit(false, w, cx)))
                .child(self.title_bar(&t, window, cx))
                .children(self.print_overlay(&t, window, cx));
        }
        let unsaved = self.note.is_some() || (0..self.tabs.len()).any(|i| self.tab_has_changes(i));
        placement::set_unsaved(self.hwnd, unsaved);
        if self.title_dirty {
            self.title_dirty = false;
            let title = match &self.t.doc {
                Some(d) => {
                    let name = file_name(&d.path);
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
            if self.request_close_window(cx) {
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
            let paths = std::mem::take(&mut self.pending_opens);
            if !self.mixed_drop(&paths, cx) {
                for p in paths { self.open_tab(p, cx); }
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
        self.process_rails(window, cx);
        let top_this_frame = self.top_h();
        let (ww, wh) = (f32::from(vp.width), (f32::from(vp.height) - top_this_frame).max(1.0));
        self.win = (ww, wh);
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
        self.to_drop.retain(|img| {
            if self.chrome.fade.retains(img) { return true }
            if shared_images {
                cx.drop_image(img.clone(), Some(window));
            } else {
                let _ = window.drop_image(img.clone());
            }
            false
        });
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
        let signs = self.chrome.rails.as_ref().is_some_and(|r| r.visible().is_some());
        self.tab_frame(visible_tiles, window);
        if self.pair.is_some() {
            self.mixed_present(self.t.opening.is_some() || visible_tiles == VisibleTiles::Pending, window);
        }
        // Reuse the small list of resident image references for the next
        // tab change. No full-size secondary bitmap or desktop capture.
        let remember = self.split.is_none() && self.document_sheet() && !self.presentation_held;
        self.chrome.under.begin(signs || remember, (f32::from(vp.width) * self.scale, f32::from(vp.height) * self.scale));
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

        self.update_rails(&t);
        let title = (top_this_frame > 0.0).then(|| self.title_bar(&t, window, cx).into_any_element());
        let modal = self.modal_open();
        let root = div().id("root").key_context(if modal { "ReaderDialog" } else { "Reader" })
            .on_action(cx.listener(|this, _: &Open, w, cx| this.ask_open(w, cx)))
            .on_action(cx.listener(|this, _: &NewNote, w, cx| this.new_note(w, cx)))
            .on_action(cx.listener(|this, _: &FindNote, w, cx| this.note_request(crate::ipc::FIND_NOTE, w, cx)))
            .on_action(cx.listener(|this, _: &CloseTab, w, cx| {
                if this.tabs.len() > 1 || this.document_sheet() {
                    this.request_close_tab(this.cur, cx);
                } else if this.request_close_window(cx) { w.remove_window(); }
            }))
            .on_action(cx.listener(|this, _: &DetachTab, _, cx| this.detach_current(cx)))
            .on_action(cx.listener(|this, _: &NextTab, _, cx| {
                if !this.mixed_step(false, cx) { this.switch_to((this.cur + 1) % this.tabs.len(), cx); }
            }))
            .on_action(cx.listener(|this, _: &PrevTab, _, cx| {
                let n = this.tabs.len();
                if !this.mixed_step(true, cx) { this.switch_to((this.cur + n - 1) % n, cx); }
            }))
            .on_action(cx.listener(|this, _: &LineLeft, _, cx| this.sideways(-1, cx)))
            .on_action(cx.listener(|this, _: &LineRight, _, cx| this.sideways(1, cx)))
            .on_action(cx.listener(|this, _: &Top, _, cx| this.doc_bound(false, cx)))
            .on_action(cx.listener(|this, _: &Bottom, _, cx| this.doc_bound(true, cx)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                if paths.paths().len() > 1 { this.refresh_settings(cx); }
                if this.mixed_drop(paths.paths(), cx) { return; }
                for p in paths.paths() {
                    this.open_tab(p.clone(), cx);
                }
                if paths.paths().iter().any(|p| !crate::notes::is_text(p)) { window.activate_window(); }
            }));
        if self.presentation_held {
            // Keep window/tab commands and picture-folder navigation live while the compositor
            // shows the previous file. The new file's form handler and hit targets wait.
            return root.size_full().child(div().size_full().track_focus(&self.focus)
                .when(self.t.photo.is_some(), |d| d.key_context("Doc")));
        }
        let root = root
            .on_action(cx.listener(|r, _: &StepGlass, _, cx| r.step_glass(cx)))
            .on_action(cx.listener(|r, _: &FocusGlass, _, _| r.reveal_chrome()));
        let ground = t.bg;
        root
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(ground)
            .font_family(UI_FONT)
            .text_color(t.text)
            .text_size(px(13.0))
            .when(dragging_pan, |d| d.cursor(CursorStyle::ClosedHand))
            .when(dragging_line, |d| d.cursor(CursorStyle::ResizeLeftRight))
            .on_action(cx.listener(|this, _: &Print, _, cx| this.ask_print(cx)))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.zoom_step(1, cx)))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| this.zoom_step(-1, cx)))
            .on_action(cx.listener(|this, _: &ActualSize, _, cx| this.zoom_to(1.0, None, cx)))
            .on_action(cx.listener(|this, _: &FitPage, _, cx| this.set_fit(Fit::Page, cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.page_step(1, cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.page_step(-1, cx)))
            .on_action(cx.listener(|this, _: &LineDown, _, cx| { let s = this.scale; this.scroll_by(0.0, (LINE * 1.5 * s) as f64, true, cx) }))
            .on_action(cx.listener(|this, _: &LineUp, _, cx| { let s = this.scale; this.scroll_by(0.0, -(LINE * 1.5 * s) as f64, true, cx) }))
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
                this.focus_menu(true, w, cx);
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
            .when(matches!(self.drag, Some(Drag::Thumb { .. })), |d| {
                d.on_mouse_up_out(MouseButton::Left, cx.listener(|r, ev, w, cx| {
                    if matches!(r.drag, Some(Drag::Thumb { .. })) {
                        r.on_up(ev, w, cx);
                    }
                }))
            })
            .children(title)
            .child(panes)
            .children(self.chrome.fade.overlay(self.scale, ground))
            .children(self.arrival(ground, window))
            .children(self.tools(ground, window))
            .when(self.t.find.open && has_doc, |d| d.child(self.find_bar(&t, cx)))
            .when(self.menu.is_some() || (self.more && !self.clean_controls_blocked()) || (self.tab_menu && !modal),
                |d| d.child(self.popup_menu(&t, cx)))
            .children(self.print_overlay(&t, window, cx))
            .children(self.note_overlay(&t, window, cx))
            .children(self.update_overlay(&t, cx))
            .children(self.ask_save_overlay(&t, cx))
            .children(self.recycle_overlay(&t, cx))
    }
}

// ---- several windows in one Skyleaf --------------------------------------------------------
//
// Starting the graphics driver takes most of a start (about 0.2 s) and of the memory. A file
// opened while Skyleaf runs is therefore handed to it and gets a window there.

#[cfg(test)]
mod tests {
    use super::*;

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
}
