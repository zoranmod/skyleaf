//! The reader window: a title bar with Windows' caption buttons, the document (one canvas that
//! draws pages and their tiles at the screen's exact pixels), the floating size bar and a thin
//! scroll bar. All state lives here; PDF work happens on the PDF thread (pdf.rs).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Bound;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, BoxShadow, ClickEvent, Context, Corners, CursorStyle, Div, Entity, ExternalPaths,
    FocusHandle, FontWeight, Hsla, KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, RenderImage,
    ScrollDelta, ScrollWheelEvent, SharedString, Stateful, Window, WindowBounds, WindowControlArea, actions, canvas,
    div, linear_color_stop, linear_gradient, point, px, size, svg,
};

use crate::layout::{self, Anchor, Layout};
use crate::input::{self, TextInput};
use crate::pdf::{DocInfo, Msg, OpenError, PrintJob, RectsJob, SearchJob, TileKey, TileReq, Worker};
use crate::settings::{Settings, Zoom};
use crate::theme::{self, CAPTION_FONT, DISPLAY_FONT, NUM_FONT, Theme, UI_FONT};
use crate::{backdrop, dialog, icons, print, search, trace};

actions!(
    skyleaf,
    [
        Open, Print, ZoomIn, ZoomOut, ZoomReset, ActualSize, FitPage, PageDown, PageUp, LineDown, LineUp, LineLeft,
        LineRight, Top, Bottom, CycleTheme, CloseWindow, Find, FindNext, FindPrev, CloseFind
    ]
);

pub fn bind_keys(cx: &mut App) {
    // "Reader": anywhere in the window. "Doc": only while the document has the keyboard, so
    // typing in the search box (Space, arrows, Home, End) edits the text instead of scrolling.
    let (r, d) = (Some("Reader"), Some("Doc"));
    cx.bind_keys([
        KeyBinding::new("ctrl-o", Open, r),
        KeyBinding::new("ctrl-p", Print, r),
        KeyBinding::new("ctrl-f", Find, r),
        KeyBinding::new("f3", FindNext, r),
        KeyBinding::new("shift-f3", FindPrev, r),
        KeyBinding::new("escape", CloseFind, r),
        KeyBinding::new("enter", FindNext, Some(input::CONTEXT)),
        KeyBinding::new("shift-enter", FindPrev, Some(input::CONTEXT)),
        KeyBinding::new("ctrl-=", ZoomIn, r),
        KeyBinding::new("ctrl-+", ZoomIn, r),
        KeyBinding::new("ctrl-shift-=", ZoomIn, r),
        KeyBinding::new("ctrl--", ZoomOut, r),
        KeyBinding::new("ctrl-0", ZoomReset, r),
        KeyBinding::new("ctrl-1", ActualSize, r),
        KeyBinding::new("ctrl-2", FitPage, r),
        KeyBinding::new("ctrl-w", CloseWindow, r),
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
    ]);
    input::bind_keys(cx);
}

/// Text search: the query, the hits found so far (page → (first char, char count)), which one
/// is current, and where the hits on the pages shown lie.
#[derive(Default)]
struct Finder {
    open: bool,
    query: String,
    id: u64,
    hits: BTreeMap<u32, Vec<(u32, u32)>>,
    total: usize,
    progress: (usize, usize),
    current: Option<(u32, usize)>,
    rects: HashMap<u32, Vec<Vec<[f32; 4]>>>,
    asked: HashSet<u32>,
    reveal: bool,
}

impl Finder {
    fn searching(&self) -> bool {
        self.progress.0 < self.progress.1
    }

    /// 1-based position of the current hit among all hits found.
    fn ordinal(&self) -> usize {
        match self.current {
            Some((p, i)) => self.hits.range(..p).map(|(_, v)| v.len()).sum::<usize>() + i + 1,
            None => 0,
        }
    }

    fn step(&mut self, dir: i32) {
        let Some((p, i)) = self.current.or_else(|| self.hits.keys().next().map(|&p| (p, 0))) else { return };
        let here = self.hits.get(&p).map(|v| v.len()).unwrap_or(0);
        self.current = if dir > 0 {
            if i + 1 < here {
                Some((p, i + 1))
            } else {
                self.hits
                    .range((Bound::Excluded(p), Bound::Unbounded))
                    .next()
                    .or_else(|| self.hits.iter().next())
                    .map(|(&q, _)| (q, 0))
            }
        } else if i > 0 {
            Some((p, i - 1))
        } else {
            self.hits.range(..p).next_back().or_else(|| self.hits.iter().next_back()).map(|(&q, v)| (q, v.len() - 1))
        };
        self.reveal = true;
    }
}

/// The title bar: compact, as Windows 11 draws its own (a multiple of 4, so that it is a whole
/// number of device pixels at 125, 150 and 175 % too and pages stay on the pixel grid).
pub const TITLE_H: f32 = 36.0;
/// A mouse wheel's "line" (Windows sends three per notch: about 100 px a notch, as in Edge).
const LINE: f32 = 33.0;
/// Rendered tiles kept beyond what is on screen (CPU copy; the GPU holds the same again).
const TILE_BUDGET: usize = 64 << 20;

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
}

#[derive(Clone, Copy)]
enum Drag {
    Pan { mouse: (f32, f32), scroll: (f64, f64) },
    Thumb { grab: f32 },
}

#[derive(Clone, Copy, PartialEq)]
struct LayoutKey {
    doc: u64,
    zoom: u32,
    scale: u32,
    view_w: i32,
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
    /// Search hits on this page: x, y, w, h (device pixels, view-relative) and whether current.
    marks: Vec<(f32, f32, f32, f32, bool)>,
}

/// The scroll bar's geometry in logical pixels (top of thumb, thumb height, track height).
#[derive(Clone, Copy)]
struct Bar {
    top: f32,
    len: f32,
    track: f32,
}

pub struct Reader {
    focus: FocusHandle,
    worker: Worker,
    doc_id: u64,
    doc: Option<DocInfo>,
    opening: Option<PathBuf>,
    error: Option<(OpenError, PathBuf)>,
    fit: Fit,
    zoom: f32,
    scroll: (f64, f64),
    target: Option<(f64, f64)>,
    last_step: Option<Instant>,
    layout: Option<(LayoutKey, Rc<Layout>)>,
    anchor: Option<Anchor>,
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
    bar: Option<Bar>,
    toast: Option<SharedString>,
    toast_id: u64,
    printing: bool,
    asking: bool,
    first_page_shown: bool,
    find: Finder,
    find_input: Entity<TextInput>,
    find_theme: Option<theme::Kind>,
}

impl Reader {
    pub fn new(window: &mut Window, cx: &mut Context<Self>, worker: Worker, path: Option<PathBuf>, settings: Settings) -> Self {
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
        cx.observe_window_activation(window, |this, _, cx| {
            let glass = backdrop::glass_supported();
            if glass != this.glass {
                this.glass = glass;
                this.applied = None;
                cx.notify();
            }
        })
        .detach();
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            if let Some(this) = this.upgrade() {
                this.update(cx, |r, _| r.save_window(window));
            }
            true
        });

        let find_input = cx.new(|cx| TextInput::new("Find in document", cx));
        cx.subscribe(&find_input, |this, input, _: &input::Changed, cx| {
            let q = input.read(cx).content.to_string();
            if q != this.find.query {
                this.find.query = q;
                this.restart_search(cx);
            }
        })
        .detach();

        // the zoom the last document was left at
        let (fit, zoom) = match settings.zoom {
            Zoom::Width => (Fit::Width, 1.0),
            Zoom::Page => (Fit::Page, 1.0),
            Zoom::Fixed(z) => (Fit::Free, z),
        };
        let opening = path.clone();
        Reader {
            focus,
            worker,
            doc_id: if path.is_some() { 1 } else { 0 },
            doc: None,
            opening,
            error: None,
            fit,
            zoom,
            scroll: (0.0, 0.0),
            target: None,
            last_step: None,
            layout: None,
            anchor: None,
            tiles: HashMap::new(),
            tile_bytes: 0,
            to_drop: vec![],
            frame: 0,
            wanted: vec![],
            settings,
            system_light: backdrop::system_light(),
            glass: backdrop::glass_supported(),
            applied: None,
            title_dirty: true,
            drag: None,
            view: (0.0, 0.0),
            scale: 1.0,
            bar: None,
            toast: None,
            toast_id: 0,
            printing: false,
            asking: false,
            first_page_shown: false,
            find: Finder::default(),
            find_input,
            find_theme: None,
        }
    }

    fn theme(&self) -> Theme {
        theme::theme(theme::kind_for(self.settings.theme, self.system_light), self.glass)
    }

    /// The zoom to remember: a fit mode, or the size it was set to.
    fn zoom_setting(&self) -> Zoom {
        match self.fit {
            Fit::Width => Zoom::Width,
            Fit::Page => Zoom::Page,
            Fit::Free => Zoom::Fixed(self.zoom),
        }
    }

    fn save_window(&mut self, window: &Window) {
        match window.window_bounds() {
            WindowBounds::Windowed(b) => {
                self.settings.width = b.size.width.into();
                self.settings.height = b.size.height.into();
                self.settings.maximized = false;
            }
            WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => {
                self.settings.width = b.size.width.into();
                self.settings.height = b.size.height.into();
                self.settings.maximized = true;
            }
        }
        self.settings.zoom = self.zoom_setting();
        self.settings.save();
    }

    // ---- documents -------------------------------------------------------------------------

    pub fn open(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.doc_id += 1;
        self.worker.open(self.doc_id, path.clone());
        self.opening = Some(path);
        self.error = None;
        cx.notify();
    }

    fn on_msg(&mut self, msg: Msg, cx: &mut Context<Self>) {
        match msg {
            Msg::Opened { doc, info } if doc == self.doc_id => {
                trace::mark("window has document");
                self.doc = Some(info);
                self.opening = None;
                self.error = None;
                // (fit and zoom stay as they are: a new document opens as the last one was left)
                self.scroll = (0.0, 0.0);
                self.target = None;
                self.layout = None;
                self.anchor = None;
                self.wanted.clear();
                self.title_dirty = true;
                self.first_page_shown = false;
                self.restart_search(cx);
            }
            Msg::OpenFailed { doc, path, error } if doc == self.doc_id => {
                self.doc = None;
                self.opening = None;
                self.error = Some((error, path));
                self.layout = None;
                self.title_dirty = true;
                if trace::bench_file().is_some() {
                    trace::mark("open failed");
                    trace::flush();
                    cx.quit();
                }
            }
            Msg::Tile { key, image, bytes } if key.doc == self.doc_id => {
                if self.tiles.is_empty() {
                    trace::mark("first tile");
                }
                if let Some(old) = self.tiles.insert(key, Tile { image, bytes, used: self.frame }) {
                    self.tile_bytes -= old.bytes;
                    self.to_drop.push(old.image);
                }
                self.tile_bytes += bytes;
            }
            Msg::Tile { image, .. } => self.to_drop.push(image),
            Msg::Found { id, page, hits } if id == self.find.id => {
                self.find.total += hits.len();
                self.find.hits.insert(page, hits);
                if self.find.current.is_none() {
                    self.find.current = Some((page, 0));
                    self.find.reveal = true;
                }
            }
            Msg::Searched { id, done, total } if id == self.find.id => self.find.progress = (done, total),
            Msg::HitRects { id, page, rects } if id == self.find.id => {
                self.find.rects.insert(page, rects);
            }
            Msg::Printed { result } => {
                self.printing = false;
                let text = match result {
                    Ok(1) => "Sent 1 page to the printer".to_string(),
                    Ok(n) => format!("Sent {n} pages to the printer"),
                    Err(e) => e,
                };
                self.show_toast(text, cx);
            }
            _ => {}
        }
    }

    // ---- search ----------------------------------------------------------------------------

    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = true;
        self.find_input.update(cx, |i, cx| i.select_all_text(cx));
        let handle = gpui::Focusable::focus_handle(self.find_input.read(cx), cx);
        window.focus(&handle);
        if !self.find.query.is_empty() && self.find.hits.is_empty() {
            self.restart_search(cx);
        }
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.open {
            return;
        }
        self.find.open = false;
        self.find.id += 1;
        self.worker.search(self.find.id, None);
        let query = std::mem::take(&mut self.find.query);
        self.find = Finder { id: self.find.id, query, ..Finder::default() };
        self.find.hits.clear();
        window.focus(&self.focus);
        cx.notify();
    }

    /// Starts the search again for the current query (it changed, or another document opened),
    /// from the page on screen on.
    fn restart_search(&mut self, cx: &mut Context<Self>) {
        let id = self.find.id + 1;
        let query = std::mem::take(&mut self.find.query);
        let open = self.find.open;
        self.find = Finder { id, query, open, ..Finder::default() };
        let folded = search::fold_query(&self.find.query);
        match &self.doc {
            Some(doc) if open && !folded.is_empty() => {
                let n = doc.pages.len() as u32;
                let start = (self.current_page() as u32).min(n.saturating_sub(1));
                let order: Vec<u32> = (start..n).chain(0..start).collect();
                self.find.progress = (0, order.len());
                self.worker.search(id, Some(SearchJob { id, doc: self.doc_id, query: folded, order, next: 0 }));
            }
            _ => self.worker.search(id, None),
        }
        cx.notify();
    }

    fn find_step(&mut self, dir: i32, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.open {
            self.open_find(window, cx);
            return;
        }
        self.find.step(dir);
        cx.notify();
    }

    /// Asks for the hit rectangles of `pages` that have hits, and brings the current hit into
    /// view when it changed. Called while preparing a frame.
    fn find_frame(&mut self, l: &Layout, visible: std::ops::Range<usize>, window: &mut Window) {
        if self.find.hits.is_empty() {
            return;
        }
        let mut ask: Vec<u32> = visible.map(|p| p as u32).filter(|p| self.find.hits.contains_key(p)).collect();
        if let Some((p, _)) = self.find.current {
            ask.push(p);
        }
        for p in ask {
            if !self.find.rects.contains_key(&p) && self.find.asked.insert(p) {
                let hits = self.find.hits[&p].clone();
                self.worker.rects(RectsJob { id: self.find.id, doc: self.doc_id, page: p, hits });
            }
        }
        let Some((p, i)) = self.find.current.filter(|_| self.find.reveal) else { return };
        let Some(page) = l.pages.get(p as usize).copied() else { return };
        let (vw, vh) = self.view_dev();
        let margin = (48.0 * self.scale) as f64;
        let bottom = (layout::BOTTOM * self.scale) as f64;
        let base = self.target.unwrap_or(self.scroll);
        let to = match self.find.rects.get(&p).and_then(|r| r.get(i)).filter(|r| !r.is_empty()) {
            Some(rs) => {
                let x0 = rs.iter().map(|r| r[0]).fold(1.0f32, f32::min) as f64 * page.w as f64 + page.x as f64;
                let x1 = rs.iter().map(|r| r[2]).fold(0.0f32, f32::max) as f64 * page.w as f64 + page.x as f64;
                let y0 = rs.iter().map(|r| r[1]).fold(1.0f32, f32::min) as f64 * page.h as f64 + page.y as f64;
                let y1 = rs.iter().map(|r| r[3]).fold(0.0f32, f32::max) as f64 * page.h as f64 + page.y as f64;
                self.find.reveal = false;
                let y_ok = y0 >= base.1 + margin && y1 <= base.1 + vh - bottom;
                let x_ok = x0 >= base.0 + margin / 2.0 && x1 <= base.0 + vw - margin / 2.0;
                if y_ok && x_ok {
                    return;
                }
                let y = if y_ok { base.1 } else { y0 - vh * 0.3 };
                let x = if x_ok { base.0 } else { x0 - vw * 0.3 };
                (x, y)
            }
            // not measured yet: go to its page now; the exact spot follows when it's known
            None => {
                let top = page.y as f64;
                if top + page.h as f64 > base.1 && top < base.1 + vh {
                    return;
                }
                (base.0, top - (layout::TOP * self.scale) as f64)
            }
        };
        self.target = Some(self.clamp(to));
        window.request_animation_frame();
    }

    fn find_bar(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let f = &self.find;
        let (count, count_color) = if f.query.trim().is_empty() {
            (String::new(), t.text3)
        } else if f.total == 0 {
            (if f.searching() { "…".into() } else { "No results".into() }, if f.searching() { t.text3 } else { t.err })
        } else {
            (format!("{} / {}{}", f.ordinal(), f.total, if f.searching() { "+" } else { "" }), t.text2)
        };
        let has = f.total > 0;
        div()
            .id("findbar")
            .occlude()
            .absolute()
            .top(px(TITLE_H + 8.0))
            .right(px(24.0))
            .w(px(360.0))
            .h(px(36.0))
            .flex()
            .items_center()
            .gap(px(2.0))
            .pl(px(10.0))
            .pr(px(4.0))
            .rounded(px(10.0))
            .bg(t.pill)
            .border_1()
            .border_color(t.stroke2)
            .shadow(vec![
                BoxShadow { color: t.shadow2, offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.) },
                BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) },
            ])
            .child(icon("search", 16.0, t.text3))
            .child(
                div()
                    .ml(px(6.0))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(t.text)
                    .child(self.find_input.clone()),
            )
            .child(div().px(px(6.0)).flex_none().font_family(NUM_FONT).text_size(px(12.0)).text_color(count_color).child(count))
            .child(div().w(px(1.0)).h(px(16.0)).mx(px(2.0)).flex_none().bg(t.stroke2))
            .child(self.ghost("find-prev", t, 28.0, 28.0, has, false, "Previous (Shift+Enter)".into(),
                |c| icon("up", 16.0, c).into_any_element(), cx, |this, w, cx| this.find_step(-1, w, cx)))
            .child(self.ghost("find-next", t, 28.0, 28.0, has, false, "Next (Enter)".into(),
                |c| icon("down", 16.0, c).into_any_element(), cx, |this, w, cx| this.find_step(1, w, cx)))
            .child(self.ghost("find-close", t, 28.0, 28.0, true, false, "Close (Esc)".into(),
                |c| icon("close", 16.0, c).into_any_element(), cx, |this, w, cx| this.close_find(w, cx)))
    }

    fn show_toast(&mut self, text: String, cx: &mut Context<Self>) {
        self.toast = Some(text.into());
        self.toast_id += 1;
        let id = self.toast_id;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = this.update(cx, |r, cx| {
                if r.toast_id == id {
                    r.toast = None;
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
        let owner = hwnd.0 as isize;
        self.asking = true;
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(dialog::open_pdf(owner));
        });
        cx.spawn(async move |this, cx| {
            let chosen = rx.recv_async().await.ok().flatten();
            let _ = this.update(cx, |r, cx| {
                r.asking = false;
                if let Some(p) = chosen {
                    r.open(p, cx);
                }
            });
        })
        .detach();
    }

    fn ask_print(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = &self.doc else { return };
        if self.printing || self.asking {
            return;
        }
        let Some(hwnd) = backdrop::hwnd(window) else { return };
        let owner = hwnd.0 as isize;
        let count = doc.pages.len() as u32;
        let current = self.current_page() as u32;
        let name = doc.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "PDF".into());
        let doc_id = self.doc_id;
        self.asking = true;
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(print::ask(owner, count, current));
        });
        cx.spawn(async move |this, cx| {
            let chosen = rx.recv_async().await.ok().flatten();
            let _ = this.update(cx, |r, cx| {
                r.asking = false;
                if let Some(c) = chosen {
                    if r.doc_id == doc_id {
                        let n = c.pages.len();
                        r.worker.print(PrintJob { doc: doc_id, dc: c.dc, pages: c.pages, name });
                        r.printing = true;
                        r.show_toast(format!("Printing {n} page{}…", if n == 1 { "" } else { "s" }), cx);
                    }
                }
            });
        })
        .detach();
    }

    // ---- moving around ---------------------------------------------------------------------

    fn view_dev(&self) -> (f64, f64) {
        ((self.view.0 * self.scale).round() as f64, (self.view.1 * self.scale).round() as f64)
    }

    fn current_page(&self) -> usize {
        match &self.layout {
            Some((_, l)) => l.page_at((self.scroll.1 + self.view_dev().1 / 2.0) as i32),
            None => 0,
        }
    }

    fn clamp(&self, s: (f64, f64)) -> (f64, f64) {
        let Some((_, l)) = &self.layout else { return (0.0, 0.0) };
        let (vw, vh) = self.view_dev();
        let (mx, my) = l.max_scroll(vw as i32, vh as i32);
        (s.0.clamp(0.0, mx), s.1.clamp(0.0, my))
    }

    /// Scroll by (dx, dy) device pixels; `smooth` glides there (wheel notches, keys).
    fn scroll_by(&mut self, dx: f64, dy: f64, smooth: bool, cx: &mut Context<Self>) {
        let from = if smooth { self.target.unwrap_or(self.scroll) } else { self.scroll };
        self.scroll_to((from.0 + dx, from.1 + dy), smooth, cx);
    }

    fn scroll_to(&mut self, to: (f64, f64), smooth: bool, cx: &mut Context<Self>) {
        let to = self.clamp(to);
        if smooth {
            self.target = Some(to);
        } else {
            self.target = None;
            self.scroll = to;
        }
        cx.notify();
    }

    fn zoom_to(&mut self, zoom: f32, at: Option<(f64, f64)>, cx: &mut Context<Self>) {
        let Some((_, l)) = &self.layout else { return };
        let (vw, vh) = self.view_dev();
        let (ax, ay) = at.unwrap_or((vw / 2.0, vh / 2.0));
        let base = self.target.take().unwrap_or(self.scroll);
        self.scroll = base;
        self.anchor = Anchor::at(l, base, ax, ay);
        self.zoom = zoom.clamp(layout::MIN_ZOOM, layout::MAX_ZOOM);
        self.fit = Fit::Free;
        cx.notify();
    }

    fn set_fit(&mut self, fit: Fit, cx: &mut Context<Self>) {
        if let Some((_, l)) = &self.layout {
            // keep the page in view, its top at the top of the window
            let page = self.current_page();
            let (vw, _) = self.view_dev();
            self.anchor = Some(Anchor {
                page,
                fx: 0.5,
                fy: 0.0,
                view_x: vw / 2.0,
                view_y: (layout::TOP * self.scale) as f64,
            });
            let _ = l;
        }
        self.target = None;
        self.fit = fit;
        cx.notify();
    }

    fn page_step(&mut self, dir: i32, cx: &mut Context<Self>) {
        let (_, vh) = self.view_dev();
        self.scroll_by(0.0, dir as f64 * (vh * 0.9).max(1.0), true, cx);
    }

    fn go_to_page(&mut self, page: usize, cx: &mut Context<Self>) {
        let Some((_, l)) = &self.layout else { return };
        let Some(p) = l.pages.get(page) else { return };
        let y = p.y as f64 - (layout::TOP * self.scale) as f64;
        let x = self.target.unwrap_or(self.scroll).0;
        self.scroll_to((x, y), true, cx);
    }

    fn sideways(&mut self, dir: i32, cx: &mut Context<Self>) {
        let wide = self.layout.as_ref().is_some_and(|(_, l)| l.width as f64 > self.view_dev().0);
        if wide {
            self.scroll_by(dir as f64 * (LINE * 2.0 * self.scale) as f64, 0.0, true, cx);
        } else {
            let p = self.current_page() as i64 + dir as i64;
            if p >= 0 {
                self.go_to_page(p as usize, cx);
            }
        }
    }

    fn on_wheel(&mut self, ev: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.doc.is_none() {
            return;
        }
        let d = ev.delta.pixel_delta(px(LINE));
        let (dx, dy) = (f32::from(d.x), f32::from(d.y));
        if ev.modifiers.control {
            if dy != 0.0 {
                let factor = 1.1f32.powf(dy / 100.0);
                let at = (
                    (f32::from(ev.position.x) * self.scale) as f64,
                    ((f32::from(ev.position.y) - TITLE_H) * self.scale) as f64,
                );
                self.zoom_to(self.zoom * factor, Some(at), cx);
            }
            return;
        }
        let smooth = matches!(ev.delta, ScrollDelta::Lines(_));
        self.scroll_by(-(dx * self.scale) as f64, -(dy * self.scale) as f64, smooth, cx);
    }

    fn on_doc_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        if self.doc.is_some() {
            self.drag = Some(Drag::Pan { mouse: (ev.position.x.into(), ev.position.y.into()), scroll: self.scroll });
            self.target = None;
            cx.notify();
        }
    }

    fn on_bar_down(&mut self, ev: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (Some(bar), Some((_, l))) = (self.bar, &self.layout) else { return };
        let y = f32::from(ev.position.y) - TITLE_H;
        if y >= bar.top && y <= bar.top + bar.len {
            self.drag = Some(Drag::Thumb { grab: y - bar.top });
        } else {
            // jump so that the thumb's middle comes under the pointer
            let (_, vh) = self.view_dev();
            let max = (l.height as f64 - vh).max(0.0);
            let f = ((y - bar.len / 2.0 - BAR_PAD) / (bar.track - bar.len)).clamp(0.0, 1.0) as f64;
            self.drag = Some(Drag::Thumb { grab: bar.len / 2.0 });
            let x = self.scroll.0;
            self.scroll_to((x, f * max), false, cx);
        }
        cx.notify();
    }

    fn on_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag else { return };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            cx.notify();
            return;
        }
        match drag {
            Drag::Pan { mouse, scroll } => {
                let dx = (f32::from(ev.position.x) - mouse.0) * self.scale;
                let dy = (f32::from(ev.position.y) - mouse.1) * self.scale;
                self.scroll_to((scroll.0 - dx as f64, scroll.1 - dy as f64), false, cx);
            }
            Drag::Thumb { grab } => {
                let (Some(bar), Some((_, l))) = (self.bar, &self.layout) else { return };
                let (_, vh) = self.view_dev();
                let max = (l.height as f64 - vh).max(0.0);
                let y = f32::from(ev.position.y) - TITLE_H - grab - BAR_PAD;
                let f = (y / (bar.track - bar.len).max(1.0)).clamp(0.0, 1.0) as f64;
                let x = self.scroll.0;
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
    fn step_animation(&mut self, window: &mut Window) {
        let Some(t) = self.target else {
            self.last_step = None;
            return;
        };
        let now = Instant::now();
        let dt = self.last_step.map(|l| (now - l).as_secs_f64()).unwrap_or(1.0 / 60.0).clamp(0.001, 0.05);
        self.last_step = Some(now);
        let k = 1.0 - (-dt * 18.0).exp();
        let (dx, dy) = (t.0 - self.scroll.0, t.1 - self.scroll.1);
        if dx.abs() < 0.5 && dy.abs() < 0.5 {
            self.scroll = t;
            self.target = None;
            self.last_step = None;
        } else {
            self.scroll = (self.scroll.0 + dx * k, self.scroll.1 + dy * k);
            window.request_animation_frame();
        }
    }

    /// Lays the document out for this frame, works out which tiles are needed, asks the PDF
    /// thread for the missing ones and returns what to paint.
    fn prepare(&mut self, window: &mut Window) -> (Vec<PaintPage>, Option<Bar>) {
        self.frame += 1;
        for img in self.to_drop.drain(..) {
            let _ = window.drop_image(img);
        }
        let Some(doc) = &self.doc else {
            self.evict_all(window);
            return (vec![], None);
        };
        let (vw_l, vh_l) = self.view;
        let scale = self.scale;
        let (vw, vh) = self.view_dev();
        let current = self.layout.as_ref().map(|(_, l)| l.page_at((self.scroll.1 + vh / 2.0) as i32)).unwrap_or(0);
        self.zoom = match self.fit {
            Fit::Width => layout::fit_width(&doc.pages, vw_l),
            Fit::Page => layout::fit_page(doc.pages[current.min(doc.pages.len() - 1)], vw_l, vh_l),
            Fit::Free => self.zoom,
        };
        let key = LayoutKey { doc: self.doc_id, zoom: self.zoom.to_bits(), scale: scale.to_bits(), view_w: vw as i32 };
        if self.layout.as_ref().map(|(k, _)| *k) != Some(key) {
            let new = Rc::new(layout::layout(&doc.pages, self.zoom, scale, vw as i32));
            if let Some((old_key, old)) = &self.layout {
                let anchor = self.anchor.take().or_else(|| {
                    if old_key.doc != key.doc || self.scroll.1 < 1.0 {
                        None
                    } else {
                        Anchor::at(old, self.scroll, vw / 2.0, 0.0)
                    }
                });
                if let Some(a) = anchor {
                    self.scroll = a.scroll_in(&new);
                    self.target = None;
                }
            }
            self.layout = Some((key, new));
        }
        self.anchor = None;
        self.scroll = self.clamp(self.scroll);
        if let Some(t) = self.target {
            self.target = Some(self.clamp(t));
        }
        let l = self.layout.as_ref().unwrap().1.clone();

        let (sx, sy) = (self.scroll.0.floor() as i32, self.scroll.1.floor() as i32);
        let (vwi, vhi) = (vw as i32, vh as i32);
        let visible = l.visible(sy, sy + vhi);
        self.find_frame(&l, visible.clone(), window);
        let ahead = vhi / 2;
        let near = l.visible(sy - ahead, sy + vhi + ahead);
        let (cx_, cy_) = (sx + vwi / 2, sy + vhi / 2);

        // tiles we have, by page (to draw something while a page's sharp tiles are coming)
        let mut by_page: HashMap<u32, Vec<TileKey>> = HashMap::new();
        for k in self.tiles.keys() {
            if visible.contains(&(k.page as usize)) {
                by_page.entry(k.page).or_default().push(*k);
            }
        }

        let mut pages = vec![];
        let mut want: Vec<(i64, TileReq)> = vec![];
        let mut all_visible_ready = true;
        for i in near.clone() {
            let p = l.pages[i];
            let is_visible = visible.contains(&i);
            let g = layout::grid(p.w, p.h);
            let mut tiles = vec![];
            let mut missing = false;
            for ty in 0..g.ny {
                for tx in 0..g.nx {
                    let (x, y, w, h) = g.rect(p.w, p.h, tx, ty);
                    let (ax, ay) = (p.x + x, p.y + y);
                    // only tiles across from the view (deep zoom: not the whole width)
                    if ax + w < sx - vwi / 4 || ax > sx + vwi + vwi / 4 {
                        continue;
                    }
                    let on_screen = is_visible && ax + w > sx && ax < sx + vwi && ay + h > sy && ay < sy + vhi;
                    if !on_screen && !(ay + h > sy - ahead && ay < sy + vhi + ahead) {
                        continue;
                    }
                    let key = TileKey {
                        doc: self.doc_id,
                        page: i as u32,
                        page_w: p.w as u32,
                        page_h: p.h as u32,
                        tx: tx as u16,
                        ty: ty as u16,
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
                        }
                    } else {
                        if on_screen {
                            missing = true;
                        }
                        let dist = ((ax + w / 2 - cx_) as i64).abs() + ((ay + h / 2 - cy_) as i64).abs();
                        let prio = if on_screen { dist } else { 1_000_000_000 + dist };
                        want.push((prio, TileReq { key, x, y, w, h }));
                    }
                }
            }
            if !is_visible {
                continue;
            }
            let mut under = vec![];
            if missing {
                all_visible_ready = false;
                // the nearest other size of this page, stretched into place until the sharp one comes
                if let Some(keys) = by_page.get(&(i as u32)) {
                    let best = keys
                        .iter()
                        .filter(|k| k.page_w != p.w as u32 || k.page_h != p.h as u32)
                        .min_by_key(|k| (k.page_w as i64 - p.w as i64).abs())
                        .map(|k| (k.page_w, k.page_h));
                    if let Some((bw, bh)) = best {
                        let og = layout::grid(bw as i32, bh as i32);
                        let f = p.w as f32 / bw as f32;
                        let fy = p.h as f32 / bh as f32;
                        for k in keys.iter().filter(|k| k.page_w == bw && k.page_h == bh) {
                            let (x, y, w, h) = og.rect(bw as i32, bh as i32, k.tx as i32, k.ty as i32);
                            if let Some(t) = self.tiles.get_mut(k) {
                                t.used = self.frame;
                                under.push(PaintTile {
                                    x: (p.x - sx) as f32 + x as f32 * f,
                                    y: (p.y - sy) as f32 + y as f32 * fy,
                                    w: w as f32 * f,
                                    h: h as f32 * fy,
                                    image: t.image.clone(),
                                });
                            }
                        }
                    }
                }
            }
            let mut marks = vec![];
            if let Some(rects) = self.find.rects.get(&(i as u32)) {
                for (n, hit) in rects.iter().enumerate() {
                    let current = self.find.current == Some((i as u32, n));
                    for r in hit {
                        let pad = 1.5 * scale;
                        marks.push((
                            (p.x - sx) as f32 + r[0] * p.w as f32 - pad,
                            (p.y - sy) as f32 + r[1] * p.h as f32 - pad,
                            (r[2] - r[0]) * p.w as f32 + 2.0 * pad,
                            (r[3] - r[1]) * p.h as f32 + 2.0 * pad,
                            current,
                        ));
                    }
                }
            }
            pages.push(PaintPage { x: p.x - sx, y: p.y - sy, w: p.w, h: p.h, under, tiles, marks });
        }

        want.sort_by_key(|(p, _)| *p);
        let keys: Vec<TileKey> = want.iter().map(|(_, r)| r.key).collect();
        if keys != self.wanted {
            self.wanted = keys;
            self.worker.want(want.into_iter().map(|(_, r)| r).collect());
        }

        if all_visible_ready && !visible.is_empty() && !self.first_page_shown {
            self.first_page_shown = true;
            trace::mark("first page drawn");
            if trace::bench_file().is_some() {
                window.on_next_frame(|_, cx| {
                    trace::mark("next frame");
                    trace::flush();
                    if std::env::var_os("SKYLEAF_BENCH_STAY").is_none() {
                        cx.quit();
                    }
                });
                window.request_animation_frame();
            }
        }

        self.evict(&l, window);

        let bar = if l.height > vhi {
            let track = vh_l - 2.0 * BAR_PAD;
            let len = (track * (vh / l.height as f64) as f32).max(32.0).min(track);
            let max = (l.height - vhi).max(1) as f64;
            let top = BAR_PAD + ((self.scroll.1 / max) as f32) * (track - len);
            Some(Bar { top, len, track })
        } else {
            None
        };
        (pages, bar)
    }

    /// Frees tiles: at once those of a size no page has now (unless just drawn as a stand-in),
    /// then the least recently used beyond the budget.
    fn evict(&mut self, l: &Layout, window: &mut Window) {
        let frame = self.frame;
        let stale: Vec<TileKey> = self
            .tiles
            .iter()
            .filter(|(k, t)| {
                t.used != frame
                    && (k.doc != self.doc_id
                        || l.pages.get(k.page as usize).is_none_or(|p| p.w as u32 != k.page_w || p.h as u32 != k.page_h))
            })
            .map(|(k, _)| *k)
            .collect();
        for k in stale {
            self.remove_tile(&k, window);
        }
        if self.tile_bytes > TILE_BUDGET {
            let mut old: Vec<(u64, TileKey)> =
                self.tiles.iter().filter(|(_, t)| t.used != frame).map(|(k, t)| (t.used, *k)).collect();
            old.sort_by_key(|(u, _)| *u);
            for (_, k) in old {
                if self.tile_bytes <= TILE_BUDGET {
                    break;
                }
                self.remove_tile(&k, window);
            }
        }
    }

    fn remove_tile(&mut self, k: &TileKey, window: &mut Window) {
        if let Some(t) = self.tiles.remove(k) {
            self.tile_bytes -= t.bytes;
            let _ = window.drop_image(t.image);
        }
    }

    fn evict_all(&mut self, window: &mut Window) {
        for (_, t) in self.tiles.drain() {
            let _ = window.drop_image(t.image);
        }
        self.tile_bytes = 0;
    }
}

const BAR_PAD: f32 = 4.0;

// ---- drawing -------------------------------------------------------------------------------

fn with_alpha(mut c: Hsla, a: f32) -> Hsla {
    c.a = a;
    c
}

fn lighter(mut c: Hsla, by: f32) -> Hsla {
    c.l = (c.l + by).min(1.0);
    c
}

fn icon(name: &str, size_px: f32, color: Hsla) -> impl IntoElement {
    svg().path(icons::path(name)).size(px(size_px)).flex_none().text_color(color)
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
            .rounded(px(6.0))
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
        let color = if !enabled {
            with_alpha(t.text, 0.3)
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
            .rounded(px(6.0))
            .when(chosen, |d| {
                d.bg(t.chosen).shadow(vec![BoxShadow {
                    color: t.shadow1,
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(2.),
                    spread_radius: px(0.),
                }])
            })
            .when(enabled && !chosen, |d| {
                let (hover, pressed, text) = (t.hover, t.pressed, t.text);
                d.hover(move |s| s.bg(hover).text_color(text)).active(move |s| s.bg(pressed))
            })
            .text_color(color)
            .child(content(color))
            .tooltip(tip(tooltip, t))
            .when(enabled, |d| d.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| on(this, window, cx))))
    }

    fn primary_button(&self, id: &'static str, label: &'static str, t: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let (btn, hover, pressed) = (t.btn, t.btn_hover, t.btn_pressed);
        div()
            .id(id)
            .h(px(32.0))
            .px(px(16.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .bg(linear_gradient(180., linear_color_stop(lighter(btn, 0.05), 0.), linear_color_stop(btn, 1.)))
            .border_1()
            .border_color(with_alpha(lighter(btn, -0.12), 0.9))
            .text_color(t.btn_text)
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .shadow(vec![BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(2.), spread_radius: px(0.) }])
            .hover(move |s| s.bg(linear_gradient(180., linear_color_stop(lighter(hover, 0.05), 0.), linear_color_stop(hover, 1.))))
            .active(move |s| s.bg(pressed))
            .child(label)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.ask_open(window, cx)))
    }

    fn title_bar(&self, t: &Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title: SharedString = match (&self.doc, &self.opening) {
            (Some(d), _) => d.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().into(),
            (None, Some(p)) => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default().into(),
            _ => "Skyleaf".into(),
        };
        let has_doc = self.doc.is_some();
        let max_glyph = if window.is_maximized() { "\u{E923}" } else { "\u{E922}" };
        let caption = |id: &'static str, glyph: &'static str, area: WindowControlArea, close: bool| {
            let (hover, pressed, text) = (t.hover, t.pressed, t.text);
            div()
                .id(id)
                .w(px(46.0))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .font_family(CAPTION_FONT)
                .text_size(px(10.0))
                .text_color(t.text2)
                .window_control_area(area)
                .when(!close, move |d| d.hover(move |s| s.bg(hover).text_color(text)).active(move |s| s.bg(pressed)))
                .when(close, |d| {
                    d.hover(|s| s.bg(gpui::rgb(0xc42b1c)).text_color(gpui::white()))
                        .active(|s| s.bg(gpui::rgb(0xb3271a)).text_color(gpui::white()))
                })
                .child(glyph)
        };
        div()
            .h(px(TITLE_H))
            .w_full()
            .flex()
            .flex_none()
            .items_center()
            .child(
                div()
                    .h_full()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .pl(px(12.0))
                    .pr(px(8.0))
                    .window_control_area(WindowControlArea::Drag)
                    .child(icon("mark", 16.0, t.accent_fg))
                    .child(div().text_size(px(12.0)).text_color(t.text2).truncate().child(title)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.0))
                    .child(self.ghost("find", t, 32.0, 28.0, has_doc, self.find.open, "Find (Ctrl+F)".into(),
                        |c| icon("search", 16.0, c).into_any_element(), cx, |this, w, cx| {
                            if this.find.open { this.close_find(w, cx) } else { this.open_find(w, cx) }
                        }))
                    .child(self.ghost("open", t, 32.0, 28.0, true, false, "Open a PDF (Ctrl+O)".into(),
                        |c| icon("open", 16.0, c).into_any_element(), cx, |this, w, cx| this.ask_open(w, cx)))
                    .child(self.ghost("print", t, 32.0, 28.0, has_doc && !self.printing, false, "Print (Ctrl+P)".into(),
                        |c| icon("print", 16.0, c).into_any_element(), cx, |this, w, cx| this.ask_print(w, cx)))
                    .child(self.ghost("theme", t, 32.0, 28.0, true, false,
                        format!("Theme: {} (click for the next)", self.settings.theme.name()),
                        |c| icon("theme", 16.0, c).into_any_element(), cx, |this, _, cx| this.cycle_theme(cx))),
            )
            // a hairline between the app's buttons and Windows' own
            .child(
                div()
                    .w(px(17.0))
                    .h_full()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .window_control_area(WindowControlArea::Drag)
                    .child(div().w(px(1.0)).h(px(16.0)).bg(t.stroke2)),
            )
            .child(caption("min", "\u{E921}", WindowControlArea::Min, false))
            .child(caption("max", max_glyph, WindowControlArea::Max, false))
            .child(caption("close", "\u{E8BB}", WindowControlArea::Close, true))
    }

    fn size_bar(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let pct = (self.zoom * 100.0).round() as i32;
        let pages = self.doc.as_ref().map(|d| d.pages.len()).unwrap_or(0);
        let page = self.current_page() + 1;
        let sep = || div().w(px(1.0)).h(px(16.0)).mx(px(4.0)).flex_none().bg(t.stroke2);
        let num = |s: String, c: Hsla| div().font_family(NUM_FONT).text_size(px(12.0)).text_color(c).child(s).into_any_element();
        let sign = |name: &'static str| move |c: Hsla| icon(name, 16.0, c).into_any_element();
        div()
            .id("sizebar")
            .occlude()
            .flex()
            .items_center()
            .p(px(4.0))
            .gap(px(2.0))
            .rounded(px(10.0))
            .bg(t.pill)
            .border_1()
            .border_color(t.stroke2)
            .shadow(vec![
                BoxShadow { color: t.shadow2, offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.) },
                BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) },
            ])
            .child(self.ghost("fitw", t, 32.0, 28.0, true, self.fit == Fit::Width, "Fit width (Ctrl+0)".into(),
                |c| icon("fit-width", 16.0, c).into_any_element(), cx, |this, _, cx| this.set_fit(Fit::Width, cx)))
            .child(self.ghost("fitp", t, 32.0, 28.0, true, self.fit == Fit::Page, "Fit page (Ctrl+2)".into(),
                |c| icon("fit-page", 16.0, c).into_any_element(), cx, |this, _, cx| this.set_fit(Fit::Page, cx)))
            .child(sep())
            .child(self.ghost("smaller", t, 28.0, 28.0, self.zoom > layout::MIN_ZOOM + 0.001, false, "Smaller (Ctrl −)".into(),
                sign("minus"), cx, |this, _, cx| { let z = layout::step(this.zoom, -1); this.zoom_to(z, None, cx) }))
            .child(self.ghost("percent", t, 52.0, 28.0, true, false, format!("Actual size is 100% (Ctrl+1); now {pct}%"),
                move |c| num(format!("{pct}%"), c), cx, |this, _, cx| this.zoom_to(1.0, None, cx)))
            .child(self.ghost("larger", t, 28.0, 28.0, self.zoom < layout::MAX_ZOOM - 0.001, false, "Larger (Ctrl +)".into(),
                sign("plus"), cx, |this, _, cx| { let z = layout::step(this.zoom, 1); this.zoom_to(z, None, cx) }))
            .child(sep())
            .child(div().pl(px(8.0)).pr(px(10.0)).child(num(format!("{page} / {pages}"), t.text2)))
    }

    fn empty_state(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .pb(px(TITLE_H))
            .child(icon("mark-large", 64.0, t.accent_fg))
            .child(div().mt(px(12.0)).font_family(DISPLAY_FONT).text_size(px(22.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("Skyleaf"))
            .child(div().mt(px(4.0)).text_size(px(13.0)).text_color(t.text2).child("A small, fast PDF reader."))
            .child(div().mt(px(24.0)).child(self.primary_button("open-big", "Open a PDF", t, cx)))
            .child(div().mt(px(12.0)).text_size(px(12.0)).text_color(t.text3).child("or drop one here  ·  Ctrl+O"))
    }

    fn error_card(&self, t: &Theme, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (err, path) = self.error.as_ref()?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let glyph = if *err == OpenError::Password { "lock" } else { "error" };
        Some(
            div().absolute().inset_0().flex().items_center().justify_center().pb(px(TITLE_H)).child(
                div()
                    .id("error")
                    .occlude()
                    .w(px(420.0))
                    .p(px(24.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .rounded(px(8.0))
                    .bg(t.pill)
                    .border_1()
                    .border_color(t.stroke2)
                    .shadow(vec![BoxShadow { color: t.shadow2, offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.) }])
                    .child(div().flex().items_center().gap(px(8.0))
                        .child(icon(glyph, 20.0, t.err))
                        .child(div().font_family(DISPLAY_FONT).text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(err.title())))
                    .child(div().text_size(px(13.0)).line_height(px(20.0)).text_color(t.text2).child(err.detail()))
                    .child(div().text_size(px(12.0)).text_color(t.text3).truncate().child(name))
                    .child(div().mt(px(12.0)).flex().justify_end().child(self.primary_button("open-other", "Open another PDF", t, cx))),
            ),
        )
    }
}

impl Render for Reader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        if self.applied != Some((t.dark(), t.glass)) {
            backdrop::apply(window, t.dark(), t.glass);
            self.applied = Some((t.dark(), t.glass));
        }
        if self.title_dirty {
            self.title_dirty = false;
            let title = match &self.doc {
                Some(d) => {
                    let name = d.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    match &d.title {
                        Some(doc_title) if !doc_title.is_empty() => format!("{name} – {doc_title} – Skyleaf"),
                        _ => format!("{name} – Skyleaf"),
                    }
                }
                None => "Skyleaf".into(),
            };
            window.set_window_title(&title);
        }
        if self.find_theme != Some(t.kind) {
            self.find_theme = Some(t.kind);
            let colors = [t.text, t.text3, t.accent_fg, with_alpha(t.btn, 0.32)];
            self.find_input.update(cx, |i, cx| {
                i.colors = colors;
                cx.notify();
            });
        }
        let vp = window.viewport_size();
        self.scale = window.scale_factor();
        self.view = (f32::from(vp.width), (f32::from(vp.height) - TITLE_H).max(1.0));
        self.step_animation(window);
        let (pages, bar) = self.prepare(window);
        self.bar = bar;

        let page_shadow = t.page_shadow;
        let page_edge = t.page_edge;
        let scale = self.scale;
        let doc_view = canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
                let o = bounds.origin;
                let r = |x: f32, y: f32, w: f32, h: f32| {
                    Bounds::new(point(o.x + px(x / scale), o.y + px(y / scale)), size(px(w / scale), px(h / scale)))
                };
                window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                    for p in &pages {
                        let rect = r(p.x as f32, p.y as f32, p.w as f32, p.h as f32);
                        if page_shadow.a > 0.0 {
                            window.paint_shadows(
                                rect,
                                Corners::default(),
                                &[
                                    BoxShadow { color: with_alpha(page_shadow, page_shadow.a * 0.7), offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) },
                                    BoxShadow { color: with_alpha(page_shadow, page_shadow.a * 0.5), offset: point(px(0.), px(4.)), blur_radius: px(14.), spread_radius: px(0.) },
                                ],
                            );
                        }
                        window.paint_quad(gpui::fill(rect, gpui::white()));
                        for tl in p.under.iter().chain(p.tiles.iter()) {
                            let _ = window.paint_image(r(tl.x, tl.y, tl.w, tl.h), Corners::default(), tl.image.clone(), 0, false);
                        }
                        for &(x, y, w, h, current) in &p.marks {
                            let b = r(x, y, w, h);
                            let q = if current {
                                gpui::fill(b, gpui::rgba(0xff8a0070)).border_widths(px(1.5)).border_color(gpui::rgba(0xe25c00ff))
                            } else {
                                gpui::fill(b, gpui::rgba(0xffc40052))
                            };
                            window.paint_quad(q.corner_radii(px(2.5)));
                        }
                        if page_edge.a > 0.0 {
                            window.paint_quad(gpui::outline(rect, page_edge, gpui::BorderStyle::Solid));
                        }
                    }
                });
            },
        )
        .size_full();

        let dragging_pan = matches!(self.drag, Some(Drag::Pan { .. }));
        let drop_bg = t.drop;
        let thumb = t.thumb;
        let has_doc = self.doc.is_some();

        div()
            .id("root")
            .key_context("Reader")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg)
            .font_family(UI_FONT)
            .text_color(t.text)
            .text_size(px(13.0))
            .when(dragging_pan, |d| d.cursor(CursorStyle::ClosedHand))
            .on_action(cx.listener(|this, _: &Open, w, cx| this.ask_open(w, cx)))
            .on_action(cx.listener(|this, _: &Print, w, cx| this.ask_print(w, cx)))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| { let z = layout::step(this.zoom, 1); this.zoom_to(z, None, cx) }))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| { let z = layout::step(this.zoom, -1); this.zoom_to(z, None, cx) }))
            .on_action(cx.listener(|this, _: &ZoomReset, _, cx| this.set_fit(Fit::Width, cx)))
            .on_action(cx.listener(|this, _: &ActualSize, _, cx| this.zoom_to(1.0, None, cx)))
            .on_action(cx.listener(|this, _: &FitPage, _, cx| this.set_fit(Fit::Page, cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.page_step(1, cx)))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.page_step(-1, cx)))
            .on_action(cx.listener(|this, _: &LineDown, _, cx| { let s = this.scale; this.scroll_by(0.0, (LINE * 1.5 * s) as f64, true, cx) }))
            .on_action(cx.listener(|this, _: &LineUp, _, cx| { let s = this.scale; this.scroll_by(0.0, -(LINE * 1.5 * s) as f64, true, cx) }))
            .on_action(cx.listener(|this, _: &LineLeft, _, cx| this.sideways(-1, cx)))
            .on_action(cx.listener(|this, _: &LineRight, _, cx| this.sideways(1, cx)))
            .on_action(cx.listener(|this, _: &Top, _, cx| { let x = this.scroll.0; this.scroll_to((x, 0.0), true, cx) }))
            .on_action(cx.listener(|this, _: &Bottom, _, cx| { let x = this.scroll.0; this.scroll_to((x, f64::MAX), true, cx) }))
            .on_action(cx.listener(|this, _: &CycleTheme, _, cx| this.cycle_theme(cx)))
            .on_action(cx.listener(|this, _: &CloseWindow, w, _| { this.save_window(w); w.remove_window() }))
            .on_action(cx.listener(|this, _: &Find, w, cx| if this.doc.is_some() { this.open_find(w, cx) }))
            .on_action(cx.listener(|this, _: &FindNext, w, cx| if this.doc.is_some() { this.find_step(1, w, cx) }))
            .on_action(cx.listener(|this, _: &FindPrev, w, cx| if this.doc.is_some() { this.find_step(-1, w, cx) }))
            .on_action(cx.listener(|this, _: &CloseFind, w, cx| this.close_find(w, cx)))
            .on_mouse_move(cx.listener(Self::on_move))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| { if this.drag.take().is_some() { cx.notify() } }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                if let Some(p) = paths.paths().first() {
                    this.open(p.clone(), cx);
                    window.activate_window();
                }
            }))
            .child(self.title_bar(&t, window, cx))
            .child(
                div()
                    .id("doc")
                    // (focus lives here, not on the root: a focusable root would claim every
                    // click, title bar included, and Windows could no longer move or maximize)
                    .track_focus(&self.focus)
                    .key_context("Doc")
                    .relative()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(drop_bg))
                    .on_scroll_wheel(cx.listener(Self::on_wheel))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_doc_down))
                    .child(doc_view)
                    .when_some(bar.filter(|_| has_doc), |d, bar| {
                        d.child(
                            div()
                                .id("scrollbar")
                                .occlude()
                                .group("sb")
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .right_0()
                                .w(px(14.0))
                                .on_mouse_down(MouseButton::Left, cx.listener(Self::on_bar_down))
                                .child(
                                    div()
                                        .absolute()
                                        .right(px(3.0))
                                        .top(px(bar.top))
                                        .h(px(bar.len))
                                        .w(px(3.0))
                                        .rounded(px(3.0))
                                        .bg(thumb)
                                        .group_hover("sb", |s| s.w(px(6.0)).bg(with_alpha(thumb, (thumb.a + 0.2).min(1.0)))),
                                ),
                        )
                    })
                    .when(has_doc, |d| {
                        d.child(div().absolute().left_0().right_0().bottom(px(16.0)).flex().justify_center().child(self.size_bar(&t, cx)))
                    })
                    .when(!has_doc && self.opening.is_none() && self.error.is_none(), |d| d.child(self.empty_state(&t, cx)))
                    .children(self.error_card(&t, cx))
                    .when_some(self.toast.clone(), |d, text| {
                        d.child(
                            div().absolute().left_0().right_0().bottom(px(if has_doc { 64.0 } else { 20.0 })).flex().justify_center().child(
                                div()
                                    .id("toast")
                                    .occlude()
                                    .px(px(12.0))
                                    .py(px(8.0))
                                    .rounded(px(8.0))
                                    .bg(t.pill)
                                    .border_1()
                                    .border_color(t.stroke2)
                                    .text_size(px(13.0))
                                    .text_color(t.text)
                                    .shadow(vec![
                                        BoxShadow { color: t.shadow2, offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.) },
                                        BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) },
                                    ])
                                    .child(text),
                            ),
                        )
                    }),
            )
            .when(self.find.open && has_doc, |d| d.child(self.find_bar(&t, cx)))
    }
}

pub fn new_window(cx: &mut App, worker: Worker, path: Option<PathBuf>, settings: Settings) -> Option<Entity<Reader>> {
    use gpui::{TitlebarOptions, WindowOptions};
    let size_ = size(px(settings.width), px(settings.height));
    let bounds = Bounds::centered(None, size_, cx);
    let maximized = settings.maximized;
    let handle = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(if maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) }),
                titlebar: Some(TitlebarOptions { title: Some("Skyleaf".into()), appears_transparent: true, ..Default::default() }),
                window_min_size: Some(size(px(420.0), px(320.0))),
                app_id: Some("Skyleaf".into()),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Reader::new(window, cx, worker, path, settings)),
        )
        .ok()?;
    handle.update(cx, |_, _, cx| cx.entity()).ok()
}
