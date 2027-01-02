//! Skyleaf's own print dialog (instead of Windows' generic one): printer, pages, copies, colour,
//! and a preview of each sheet as it will print. It covers the document area below the title
//! bar; the card is laid out from the window's size, so the preview and the printer list know
//! where they are without measuring. Printers are asked on threads of their own (a network
//! printer can take a moment); every answer checks it is still the one wanted.

use super::*;
use crate::pdf::PreviewReq;
use crate::printers::{Paper, Printer, Setup};
use crate::print::batch::{self, Layout as PhotoLayout, Plan, Source};
use std::sync::atomic::{AtomicBool,Ordering};

/// Left, top, width and height in the window.
type Place = (f32, f32, f32, f32);
/// The sheet, and the page on it with what to draw for it.
type ShownSheet = (Place, Option<(Place, PreviewReq)>);
type OnSegment = Rc<dyn Fn(&mut Reader, usize, &mut Window, &mut Context<Reader>)>;

pub(super) enum Printers {
    Loading,
    Ready(Vec<Printer>),
    Failed,
}

/// What the chosen printer said about itself.
pub(super) struct Caps {
    setup: Setup,
    paper: Paper,
    color_device: bool,
    summary: String,
}

pub(super) enum CapsState {
    Loading,
    Ready(Caps),
    Failed,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum PagesMode {
    All,
    Current,
    Custom,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Range {
    Ok(Vec<u32>),
    /// Empty, or still being typed ("1-", "2,"): nothing to print yet, no error.
    Incomplete,
    Format,
    Beyond,
    TooMany,
}

struct Selection {
    files: Option<Arc<Vec<Source>>>,
    count: usize,
    photos: bool,
    layout: PhotoLayout,
    crop: bool,
    plan: Option<Arc<Plan>>,
    key: Option<(Paper, PhotoLayout, bool, u32, u8)>,
    revision: u64,
    loading_preview: bool,
    source_error: Option<String>,
    layout_error: Option<String>,
    cancel: Arc<AtomicBool>,
    spooling: bool,
}

/// Numbers for the dialog's questions to printers, unique across every dialog opened (a late
/// answer to a closed one can't be taken for the new one's).
fn next_seq() -> u64 {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub(super) struct PrintDialog {
    /// This dialog (a print it started only goes ahead while it is the one open).
    dialog: u64,
    pub(super) doc_id: u64,
    opened: Instant,
    printers: Printers,
    chosen: usize,
    caps: CapsState,
    seq: u64,
    mode: PagesMode,
    current: u32,
    count: u32,
    range: Range,
    /// "Type the pages to print" (only after Enter on an empty field).
    empty_error: bool,
    copies: u32,
    color: bool,
    /// Sheet orientation: 0 each page its own way, 1 portrait, 2 landscape.
    orient: u8,
    shown: usize,
    asked: Option<PreviewReq>,
    preview: Option<(PreviewReq, Arc<RenderImage>)>,
    pub(super) list_open: bool,
    /// The preview asked for that couldn't be drawn.
    failed: Option<PreviewReq>,
    list_closed: Option<Instant>,
    /// The driver's dialog is open, or the printer is being reached to print.
    busy: bool,
    batch: Option<Selection>,
    submit_error: Option<String>,
    wheel: f32,
    /// The preview enlarged (1 = the whole sheet), moved by (x, y) logical px, and a drag of it
    /// under way (where the pointer and the offset were when it started).
    zoom: f32,
    pan: (f32, f32),
    pan_drag: Option<((f32, f32), (f32, f32))>,
    /// The control the keyboard is on (Tab), shown by the focus ring.
    key: Option<Stop>,
}

/// The print dialog's controls in Tab order (section 6: everything by keyboard).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Stop {
    Picker,
    Paper,
    AddPrinter,
    Pages,
    Grid,
    Cm,
    Crop,
    Range,
    Copies,
    Color,
    Orient,
    Cancel,
    Go,
}

/// Where things are, in the overlay's coordinates (the document area below the title bar).
struct Geo {
    wide: bool,
    compact: bool,
    card: (f32, f32, f32, f32),
    well: (f32, f32),
    picker: (f32, f32, f32, f32),
}

const COL_W: f32 = 352.0;
const LABEL_W: f32 = 76.0;

/// In portrait windows a preview above the controls can still leave the
/// options and the final Print button reachable.
fn inline_preview(height: f32, wide: bool, compact: bool, batch: bool) -> f32 {
    if wide || compact || (!batch && height < 510.) { return 0.; }
    (height * 0.36).clamp(145., 220.).min((height - 188.).max(0.))
}

/// "1-3, 5" as 0-based pages in the order typed (see the spec in the tests below).
pub(super) fn parse_range(text: &str, count: u32) -> Range {
    let t = text.trim();
    if t.is_empty() || t.ends_with([',', ';', '-', '–', '—']) {
        return Range::Incomplete;
    }
    if t.chars().any(|c| !(c.is_ascii_digit() || " ,;-–—".contains(c))) {
        return Range::Format;
    }
    // dashes as '-', no spaces around them, then items between commas, semicolons or spaces
    let normal = t.replace(['–', '—'], "-");
    let mut norm = String::with_capacity(normal.len());
    let mut space = false;
    for c in normal.chars() {
        if c == ' ' {
            space = true;
            continue;
        }
        if space && c != '-' && !norm.ends_with('-') {
            norm.push(' ');
        }
        norm.push(c);
        space = false;
    }
    let mut out = vec![];
    for item in norm.split([',', ';', ' ']).filter(|s| !s.is_empty()) {
        let (a, b) = match item.split_once('-') {
            Some((a, b)) => match (a.parse::<u32>(), b.parse::<u32>()) {
                (Ok(a), Ok(b)) => (a, b),
                _ => return Range::Format,
            },
            None => match item.parse::<u32>() {
                Ok(n) => (n, n),
                Err(_) => return Range::Format,
            },
        };
        if a == 0 || b == 0 || a > count || b > count {
            return Range::Beyond;
        }
        if usize::try_from(a.abs_diff(b)).unwrap_or(usize::MAX).saturating_add(1) > 1_000_000usize.saturating_sub(out.len()) {
            return Range::TooMany;
        }
        out.extend((a.min(b)..=a.max(b)).map(|p| p - 1));
    }
    if out.is_empty() { Range::Incomplete } else { Range::Ok(out) }
}

/// The printer's summary with the orientation of the sheet shown ("A4 · Landscape").
fn oriented_summary(s: &str, landscape: bool) -> String {
    let (from, to) = if landscape { (" · Portrait", " · Landscape") } else { (" · Landscape", " · Portrait") };
    s.replacen(from, to, 1)
}

fn summary(setup: &Setup, paper: &Paper) -> String {
    let (form, two_sided) = setup.form();
    let orient = if i64::from(paper.size.0) * i64::from(paper.dpi.1) > i64::from(paper.size.1) * i64::from(paper.dpi.0) {
        "Landscape"
    } else {
        "Portrait"
    };
    let mut s = if form.is_empty() {
        format!(
            "{:.0} × {:.0} mm · {orient}",
            25.4 * f64::from(paper.size.0) / f64::from(paper.dpi.0),
            25.4 * f64::from(paper.size.1) / f64::from(paper.dpi.1)
        )
    } else {
        format!("{form} · {orient}")
    };
    if two_sided {
        s.push_str(" · Two-sided");
    }
    s
}

/// Asks a printer what it is (on a thread: it may take a moment).
fn caps_of(setup: Setup) -> Option<Caps> {
    let paper = setup.paper()?;
    let color_device = setup.color_device();
    let summary = summary(&setup, &paper);
    Some(Caps { setup, paper, color_device, summary })
}

impl PrintDialog {
    /// The orientation chosen for every sheet (None: Auto, each its own way).
    fn orient_choice(&self) -> Option<bool> {
        match self.orient {
            1 => Some(false),
            2 => Some(true),
            _ => None,
        }
    }

    fn page_count(&self) -> usize {
        match (&self.mode, &self.range) {
            (PagesMode::All, _) => self.count as usize,
            (PagesMode::Current, _) => usize::from(self.count > 0),
            (PagesMode::Custom, Range::Ok(v)) => v.len(),
            _ => 0,
        }
    }
    fn page_at(&self, n: usize) -> Option<u32> {
        match (&self.mode, &self.range) {
            (PagesMode::All, _) if n < self.count as usize => Some(n as u32),
            (PagesMode::Current, _) if n == 0 && self.count > 0 => Some(self.current),
            (PagesMode::Custom, Range::Ok(v)) => v.get(n).copied(),
            _ => None,
        }
    }
    fn replan(&mut self) {
        let Some(paper) = self.caps().map(|c| c.paper) else { return };
        let Some(b) = &mut self.batch else { return };
        let Some(files) = &b.files else { return };
        let key = (paper, b.layout, b.crop, self.copies, self.orient);
        if b.key == Some(key) {
            return;
        }
        b.key = Some(key);
        b.revision = next_seq();
        self.asked = None;
        self.failed = None;
        self.submit_error = None;
        b.layout_error = None;
        let orient = match self.orient { 1 => Some(false), 2 => Some(true), _ => None };
        b.plan = match Plan::new(files.clone(), paper, b.layout, b.crop, self.copies) {
            Ok(mut plan) => {
                plan.orient = orient;
                Some(Arc::new(plan))
            }
            Err(e) => {
                b.layout_error = Some(e);
                None
            }
        };
        self.count = b.plan.as_ref().map_or(0, |p| p.sheets as u32);
        self.shown = self.shown.min(self.count.saturating_sub(1) as usize);
    }
    fn pages(&self) -> Vec<u32> {
        match (&self.mode, &self.range) {
            (PagesMode::All, _) => (0..self.count).collect(),
            (PagesMode::Current, _) => vec![self.current],
            (PagesMode::Custom, Range::Ok(v)) => v.clone(),
            _ => vec![],
        }
    }

    fn caps(&self) -> Option<&Caps> {
        match &self.caps {
            CapsState::Ready(c) => Some(c),
            _ => None,
        }
    }

    fn color_on(&self) -> bool {
        self.color && self.caps().is_some_and(|c| c.color_device)
    }

    fn can_print(&self) -> bool {
        self.caps().is_some() && self.page_count()!=0 && !self.busy
    }
}

impl Reader {
    /// Ctrl+P, the print button: the dialog for the document shown.
    pub(super) fn open_print(&mut self, cx: &mut Context<Self>) {
        if let Some(photo) = &self.t.photo {
            let Some(stamp) = photo.stamp else {
                self.show_error("This photo could not be verified. Reopen it before printing.".into(), cx);
                return;
            };
            self.open_selection(vec![photo.path.clone()], self.t.rot, Some(stamp), cx);
            return;
        }
        let count = if let Some(doc) = &self.t.doc {
            doc.pages.len() as u32
        } else { return };
        let current = (self.current_page() as u32).min(count.saturating_sub(1));
        self.begin_print(count,current,None,cx);
    }

    pub(super) fn open_print_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.open_selection(paths, 0, None, cx);
    }

    fn open_selection(&mut self, paths: Vec<PathBuf>, turns: u8, displayed: Option<crate::forms::FileStamp>, cx: &mut Context<Self>) {
        let count = paths.len();
        let pdf = paths.iter().any(|p| !crate::photo::is_photo(p));
        let photos = paths.iter().any(|p| crate::photo::is_photo(p));
        let batch = Selection {
            files: None,
            count,
            photos,
            layout: PhotoLayout::Full,
            crop: false,
            plan: None,
            key: None,
            revision: next_seq(),
            loading_preview: false,
            source_error: None,
            layout_error: None,
            cancel: Arc::new(AtomicBool::new(false)),
            spooling: false,
        };
        self.begin_print(0, 0, Some(batch), cx);
        let dialog = self.print.as_ref().unwrap().dialog;
        let rx = self.worker.print_work(pdf, move |api, turn| batch::inspect(api, turn, paths, turns, displayed));
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv_async()
                .await
                .unwrap_or_else(|_| Err("The print worker stopped.".into()));
            let _ = this.update(cx, |r, cx| {
                if let Some(d) = r.print.as_mut().filter(|d| d.dialog == dialog)
                    && let Some(b) = &mut d.batch
                {
                    match result {
                        Ok(v) => b.files = Some(v),
                        Err(e) => b.source_error = Some(e),
                    }
                    d.replan();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn begin_print(&mut self,count:u32,current:u32,batch:Option<Selection>,cx:&mut Context<Self>) {
        self.range_input.update(cx, |i, cx| i.set_text(&(current + 1).to_string(), cx));
        self.print = Some(PrintDialog {
            doc_id: self.t.doc_id,
            opened: Instant::now(),
            printers: Printers::Loading,
            chosen: 0,
            caps: CapsState::Loading,
            seq: 0,
            dialog: next_seq(),
            mode: PagesMode::All,
            current,
            count,
            range: parse_range(&(current + 1).to_string(), count),
            empty_error: false,
            copies: 1,
            color: true,
            orient: 0,
            shown: 0,
            asked: None,
            preview: None,
            list_open: false,
            failed: None,
            list_closed: None,
            busy: false,
            batch,
            submit_error: None,
            wheel: 0.0,
            zoom: 1.0,
            pan: (0.0, 0.0),
            pan_drag: None,
            key: None,
        });
        self.close_menus();
        self.focus_print = true;
        let (tx, rx) = flume::bounded(1);
        let dialog=self.print.as_ref().unwrap().dialog;
        std::thread::spawn(move || {
            let _ = tx.send(crate::printers::list());
        });
        cx.spawn(async move |this, cx| {
            let list = rx.recv_async().await.ok();
            let _ = this.update(cx, |r, cx| {
                let Some(d) = r.print.as_mut().filter(|d|d.dialog==dialog) else { return };
                d.printers = match list {
                    Some(l) if !l.is_empty() => Printers::Ready(l),
                    Some(_) => Printers::Ready(vec![]),
                    None => Printers::Failed,
                };
                r.choose_printer(0, cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn close_print(&mut self, cx: &mut Context<Self>) {
        if let Some(b)=self.print.as_ref().and_then(|d|d.batch.as_ref()).filter(|b|b.spooling) {
            b.cancel.store(true,Ordering::Release);cx.notify();return;
        }
        if let Some(d) = self.print.take() {
            if let Some((_, img)) = d.preview {
                self.to_drop.push(img);
            }
            // (closed without printing: a form's copy for the preview goes; a job keeps its own)
            if self.printing_doc != Some(d.doc_id) {
                self.worker.release_preview(d.doc_id);
            }
            self.focus_doc = true;
            if self.print_only {cx.quit();}
            cx.notify();
        }
    }

    /// Esc: the printer list if it is open, else the dialog.
    pub(super) fn print_escape(&mut self, cx: &mut Context<Self>) {
        match &mut self.print {
            Some(d) if d.list_open => d.list_open = false,
            Some(_) => self.close_print(cx),
            None => {}
        }
        cx.notify();
    }

    fn choose_printer(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(d) = &mut self.print else { return };
        d.list_open = false;
        let Some(name) = (match &d.printers {
            Printers::Ready(list) => list.get(i).map(|p| p.name.clone()),
            _ => None,
        }) else {
            d.caps = CapsState::Failed;
            cx.notify();
            return;
        };
        d.chosen = i;
        d.caps = CapsState::Loading;
        d.seq = next_seq();
        let seq = d.seq;
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(Setup::load(&name).and_then(caps_of));
        });
        cx.spawn(async move |this, cx| {
            let caps = rx.recv_async().await.ok().flatten();
            let _ = this.update(cx, |r, cx| {
                let Some(d) = &mut r.print else { return };
                if d.seq == seq {
                    if let Some(c)=&caps { d.color=c.setup.preferred_color(); }
                    d.caps = caps.map_or(CapsState::Failed, CapsState::Ready);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// The driver's own settings (paper, quality, two-sided), on its thread.
    fn printer_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = backdrop::hwnd(window).map(|h| h.0 as isize) else { return };
        let Some(d) = &mut self.print else { return };
        let Some(setup) = d.caps().map(|c| c.setup.clone()) else { return };
        let color=d.color_on();
        if d.busy {
            return;
        }
        d.busy = true;
        d.seq = next_seq();
        let seq = d.seq;
        self.asking = true;
        self.release_alpha();
        cx.notify();
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(setup.edit(owner,color).and_then(caps_of));
        });
        cx.spawn(async move |this, cx| {
            let caps = rx.recv_async().await.ok().flatten();
            let _ = this.update(cx, |r, cx| {
                r.asking = false;
                cx.notify();
                let Some(d) = &mut r.print else { return };
                if d.seq == seq {
                    d.busy = false;
                    if let Some(c) = caps {
                        d.color=c.setup.preferred_color();
                        d.caps = CapsState::Ready(c);
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn print_range_changed(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.print {
            d.range = parse_range(text, d.count);
            d.empty_error = false;
            d.shown = 0;
            cx.notify();
        }
    }

    fn set_pages_mode(&mut self, mode: PagesMode, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &mut self.print else { return };
        let before = d.page_at(d.shown);
        d.mode = mode;
        d.shown = match (before,mode,&d.range) {
            (Some(n),PagesMode::All,_)=>n as usize,
            (Some(n),PagesMode::Custom,Range::Ok(v))=>v.iter().position(|&p|p==n).unwrap_or(0),
            _=>0,
        };
        if mode == PagesMode::Custom {
            let handle = gpui::Focusable::focus_handle(self.range_input.read(cx), cx);
            window.focus(&handle);
            self.range_input.update(cx, |i, cx| i.select_all_text(cx));
        }
        cx.notify();
    }

    /// The controls Tab goes through now, in order.
    fn print_stops(&self) -> Vec<Stop> {
        let Some(d) = &self.print else { return vec![] };
        let none = matches!(d.printers, Printers::Failed) || matches!(&d.printers, Printers::Ready(l) if l.is_empty());
        let mut v = vec![];
        if matches!(&d.printers, Printers::Ready(l) if !l.is_empty()) && !d.busy {
            v.push(Stop::Picker);
        }
        if none {
            v.push(Stop::AddPrinter);
        } else if !matches!(d.printers, Printers::Loading) && d.caps().is_some() && !d.busy {
            v.push(Stop::Paper);
        }
        match &d.batch {
            None => v.push(Stop::Pages),
            Some(b) if b.photos => v.extend([Stop::Grid, Stop::Cm, Stop::Crop]),
            Some(_) => {}
        }
        if d.batch.is_none() && d.mode == PagesMode::Custom {
            v.push(Stop::Range);
        }
        v.push(Stop::Copies);
        if d.caps().is_some_and(|c| c.color_device) {
            v.push(Stop::Color);
        }
        v.extend([Stop::Orient, Stop::Cancel]);
        if d.can_print() && !self.printing {
            v.push(Stop::Go);
        }
        v
    }

    /// Tab (1) or Shift+Tab (-1) in the print dialog: the next control; the page range is a
    /// field and takes the keyboard itself.
    pub(super) fn print_tab(&mut self, by: i32, window: &mut Window, cx: &mut Context<Self>) {
        let stops = self.print_stops();
        let range = gpui::Focusable::focus_handle(self.range_input.read(cx), cx);
        let Some(d) = &mut self.print else { return };
        if stops.is_empty() {
            return;
        }
        d.list_open = false;
        let at = if range.is_focused(window) { Some(Stop::Range) } else { d.key };
        let n = stops.len() as i32;
        let i = match at.and_then(|s| stops.iter().position(|x| *x == s)) {
            Some(i) => (i as i32 + by).rem_euclid(n),
            None if by > 0 => 0,
            None => n - 1,
        } as usize;
        d.key = Some(stops[i]);
        if stops[i] == Stop::Range {
            window.focus(&range);
            self.range_input.update(cx, |i, cx| i.select_all_text(cx));
        } else {
            window.focus(&self.print_focus);
        }
        cx.notify();
    }

    /// A row of choices the keyboard is on: which one is chosen, of how many.
    fn print_choice(&self, stop: Stop) -> Option<(Option<usize>, usize)> {
        let d = self.print.as_ref()?;
        let layout = d.batch.as_ref().map(|b| PhotoLayout::ALL.iter().position(|l| *l == b.layout).unwrap_or(0));
        Some(match stop {
            Stop::Pages => (Some(d.mode as usize), 3),
            Stop::Color => (Some(usize::from(!d.color)), 2),
            Stop::Orient => (Some(d.orient as usize), 3),
            Stop::Grid => (layout.filter(|&l| l < 4), 4),
            Stop::Cm => (layout.and_then(|l| l.checked_sub(4)), 3),
            Stop::Crop => (Some(usize::from(d.batch.as_ref()?.crop)), 2),
            _ => return None,
        })
    }

    /// Chooses `i` in a row of choices (as a click on it does).
    fn print_choose(&mut self, stop: Stop, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        match stop {
            Stop::Pages => self.set_pages_mode([PagesMode::All, PagesMode::Current, PagesMode::Custom][i], window, cx),
            Stop::Color => {
                if let Some(d) = &mut self.print {
                    d.color = i == 0;
                }
            }
            Stop::Orient => {
                if let Some(d) = &mut self.print {
                    d.orient = i as u8;
                    d.asked = None;
                    d.zoom = 1.0;
                    d.pan = (0.0, 0.0);
                    d.replan();
                }
            }
            Stop::Grid | Stop::Cm | Stop::Crop => {
                if let Some(b) = self.print.as_mut().and_then(|d| d.batch.as_mut()).filter(|b| !b.spooling) {
                    match stop {
                        Stop::Grid => b.layout = PhotoLayout::ALL[i],
                        Stop::Cm => b.layout = PhotoLayout::ALL[4 + i],
                        _ => b.crop = i == 1,
                    }
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// An arrow in the print dialog: the choice, the copies or the printer the keyboard is on;
    /// else Left and Right turn the preview's pages (`page`), Up and Down do nothing.
    pub(super) fn print_arrow(&mut self, by: i32, page: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &self.print else { return };
        let busy = d.busy;
        match d.key {
            Some(Stop::Copies) if !busy => {
                // (Up is more, as Left is fewer)
                let by = if page { by } else { -by };
                if let Some(d) = &mut self.print {
                    d.copies = (d.copies as i32 + by).clamp(1, 99) as u32;
                }
                cx.notify();
            }
            Some(Stop::Picker) if !busy => {
                if let Printers::Ready(l) = &d.printers
                    && !l.is_empty()
                {
                    let i = (d.chosen as i32 + by).rem_euclid(l.len() as i32) as usize;
                    self.choose_printer(i, cx);
                }
            }
            Some(stop) if !busy && self.print_choice(stop).is_some() => {
                let (at, n) = self.print_choice(stop).unwrap();
                let i = match at {
                    Some(i) => (i as i32 + by).clamp(0, n as i32 - 1) as usize,
                    None => 0,
                };
                if Some(i) != at {
                    self.print_choose(stop, i, window, cx);
                }
            }
            _ if page => self.print_step(by as i64, cx),
            _ => {}
        }
    }

    /// Enter (`enter`) or Space on the control the keyboard is on; Enter anywhere else prints.
    pub(super) fn print_key_run(&mut self, enter: bool, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.print.as_ref().and_then(|d| d.key);
        match key {
            Some(Stop::Cancel) => self.close_print(cx),
            Some(Stop::Picker) => {
                if let Some(d) = &mut self.print {
                    d.list_open = !d.list_open;
                }
                cx.notify();
            }
            Some(Stop::Paper) => self.printer_settings(window, cx),
            Some(Stop::AddPrinter) => cx.open_url("ms-settings:printers"),
            Some(Stop::Go) => self.print_go(window, cx),
            _ if enter => self.print_go(window, cx),
            _ => {}
        }
    }

    pub(super) fn print_step(&mut self, by: i64, cx: &mut Context<Self>) {
        let Some(d) = &mut self.print else { return };
        let n = d.page_count() as i64;
        if n > 0 {
            d.shown = (d.shown as i64).saturating_add(by).clamp(0, n - 1) as usize;
            d.zoom = 1.0;
            d.pan = (0.0, 0.0);
            cx.notify();
        }
    }

    /// The preview a step larger (1) or smaller (-1): whole sheet, 150, 200, 300, 400, 600 %.
    pub(super) fn print_zoom(&mut self, by: i32, cx: &mut Context<Self>) {
        const STEPS: [f32; 6] = [1.0, 1.5, 2.0, 3.0, 4.0, 6.0];
        let Some(d) = &mut self.print else { return };
        let i = STEPS.iter().position(|&s| s >= d.zoom - 0.01).unwrap_or(0) as i32;
        let next = STEPS[(i + by).clamp(0, STEPS.len() as i32 - 1) as usize];
        // (the middle of the well stays where it is)
        let k = next / d.zoom;
        d.pan = if next <= 1.0 { (0.0, 0.0) } else { (d.pan.0 * k, d.pan.1 * k) };
        d.zoom = next;
        cx.notify();
    }

    /// Enter in the page range: the range is checked and the field let go (Enter in a field
    /// never prints by itself; Enter again, or the Print button, does).
    pub(super) fn print_range_done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &mut self.print else { return };
        d.replan();
        if d.mode == PagesMode::Custom && d.range == Range::Incomplete {
            d.empty_error = true;
        } else {
            window.focus(&self.print_focus);
        }
        cx.notify();
    }

    /// Print: reaches the printer on a thread, then hands the job to the PDF thread.
    pub(super) fn print_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &mut self.print else { return };
        d.replan();
        if d.list_open {
            return;
        }
        if d.mode == PagesMode::Custom && d.range == Range::Incomplete {
            d.empty_error = true;
            let handle = gpui::Focusable::focus_handle(self.range_input.read(cx), cx);
            window.focus(&handle);
            cx.notify();
            return;
        }
        if !d.can_print() || self.printing {
            return;
        }
        if d.batch.is_some() {self.print_selection(cx);return;}
        let Some(caps) = d.caps() else { return };
        let setup = caps.setup.clone();
        let job_orient = d.orient_choice();
        let printer = setup.name.clone();
        let color = d.color_on();
        if d.page_count().saturating_mul(d.copies as usize)>1_000_000 {
            d.submit_error=Some("Choose at most one million printed pages per job.".into());cx.notify();return;
        }
        let once = d.pages();
        let printed = once.len() * d.copies as usize;
        let pages = crate::print::sides(&once, d.copies, setup.two_sided());
        let (doc_id, dialog) = (d.doc_id, d.dialog);
        d.busy = true;
        let name = Self::tab_name(&self.t);
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            // Transfer an owning job, never a bare HDC. Cancellation, a
            // closed window or a dropped receiver all run PrintJob::drop.
            let job = setup.dc(color).ok_or_else(|| Some(format!("Couldn't reach {printer}"))).and_then(|dc| {
                let mut job = PrintJob {
                    doc: doc_id, dc, pages, name, next: 0, printed: 0,
                    started: false, frozen: false, finished: false, gray: !color,
                    setup: Some(setup), orient: job_orient,
                };
                crate::print::start(&mut job, None).map(|()| job)
            });
            let _ = tx.send(job);
        });
        cx.spawn(async move |this, cx| {
            let job = rx.recv_async().await.unwrap_or(Err(None));
            let _ = this.update(cx, |r, cx| {
                let open = r.print.as_ref().is_some_and(|d| d.dialog == dialog && d.doc_id == doc_id) && r.t.doc_id == doc_id;
                match job {
                    Ok(job) if open => {
                        let n = printed;
                        r.worker.print(job);
                        r.printing = true;
                        r.printing_doc = Some(doc_id);
                        r.close_print(cx);
                        r.show_toast(format!("Printing {n} page{}…", if n == 1 { "" } else { "s" }), cx);
                    }
                    Ok(job) => drop(job),
                    Err(problem) => {
                        if let Some(d) = r.print.as_mut().filter(|d|d.dialog==dialog) {
                            d.busy = false;
                            d.submit_error = problem;
                        }
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn print_selection(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &mut self.print else { return };
        let Some(setup) = d.caps().map(|c| c.setup.clone()) else {
            return;
        };
        let color = d.color_on();
        let Some(b) = &mut d.batch else { return };
        let Some(plan) = b.plan.clone() else { return };
        let id = d.dialog;
        let cancel = b.cancel.clone();
        cancel.store(false, Ordering::Release);
        b.spooling = true;
        d.busy = true;
        d.submit_error = None;
        self.printing = true;
        let rx = self.worker.print_work(plan.needs_pdf(), move |api, turn| {
            batch::spool(api, turn, &plan, &setup, color, None, &cancel)
        });
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv_async()
                .await
                .unwrap_or_else(|_| Err("The print worker stopped.".into()));
            let _ = this.update(cx, |r, cx| {
                r.printing = false;
                if let Some(d) = r.print.as_mut().filter(|d| d.dialog == id)
                    && let Some(b) = &mut d.batch
                {
                    d.busy = false;
                    b.spooling = false;
                    if b.cancel.load(Ordering::Acquire) {
                        r.close_print(cx);
                    } else {
                        match result {
                            Ok(n) => {
                                r.close_print(cx);
                                if !r.print_only {
                                    r.show_toast(format!("Sent {n} sheet{} to the printer", if n == 1 { "" } else { "s" }), cx);
                                }
                            }
                            Err(e) => d.submit_error = Some(e),
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The page couldn't be drawn: the sheet says so (and it isn't asked for again).
    pub(super) fn preview_failed(&mut self, req: PreviewReq) {
        if let Some(d) = &mut self.print
            && d.asked == Some(req)
        {
            d.failed = Some(req);
        }
    }

    pub(super) fn got_preview(&mut self, req: PreviewReq, image: Arc<RenderImage>) {
        match &mut self.print {
            Some(d) if d.asked == Some(req) => {
                if let Some((_, old)) = d.preview.replace((req, image)) {
                    self.to_drop.push(old);
                }
            }
            _ => self.to_drop.push(image),
        }
    }

    fn print_geo(&self) -> Option<Geo> {
        let d = self.print.as_ref()?;
        let (ww, wh) = self.win;
        let wide = ww >= 640.0 && wh >= 384.0;
        let compact = ww < 312.0 || wh < 210.0;
        let color_row = d.caps().is_some_and(|c| c.color_device);
        let custom = d.mode == PagesMode::Custom;
        let error = custom && (matches!(d.range, Range::Format | Range::Beyond | Range::TooMany) || d.empty_error);
        let content: f32 = 24.0 + 14.0 + 32.0 + 4.0 + 20.0 + 8.0 + 32.0 + if custom { 6.0 + 32.0 } else { 0.0 }
            + if error { 2.0 + 16.0 } else { 0.0 } + 8.0 + 32.0 + if color_row { 8.0 + 32.0 } else { 0.0 } + 8.0 + 32.0 + 16.0 + 32.0;
        let (cw, ch) = if wide {
            let target_h: f32 = if d.batch.is_some() { 520. } else { 440. };
            let ch = (wh - 32.).min(target_h);
            let aspect = self.shown_paper().map_or(210. / 297., |p| (p.size.0 as f32 / p.dpi.0 as f32) / (p.size.1 as f32 / p.dpi.1 as f32));
            let well_w = (ch - 112.) * aspect + 40.;
            let cw = (well_w + COL_W + 48.).max(700.).min(ww - 32.);
            (cw.round(), ch.round())
        } else {
            let extra = if d.batch.is_some() || wh >= 540. { 250. } else { 0. };
            ((ww - 16.).clamp(1., COL_W + 32.), (content + 32. + extra).min(wh - 16.).max(1.))
        };
        let (cx_, cy_) = (((ww - cw) / 2.0).round(), ((wh - ch) / 2.0).round());
        let preview = inline_preview(ch, wide, compact, d.batch.is_some());
        let well = if wide { (cw - COL_W - 48., ch - 32.) } else { (cw - 32., preview) };
        let col_x = if wide { cx_ + 16.0 + well.0 + 16.0 } else { cx_ + 16.0 };
        let preview_above = if preview > 0. { preview + 8. } else { 0. };
        let picker = (col_x + LABEL_W, cy_ + 16.0 + 24.0 + 14.0 + preview_above, (if wide { COL_W } else { cw - 32.0 }) - LABEL_W, 32.0);
        Some(Geo { wide, compact, card: (cx_, cy_, cw, ch), well, picker })
    }

    /// The sheet the shown page goes on: the printer's, turned the page's way (a landscape page
    /// or photo on a landscape sheet).
    fn shown_paper(&self) -> Option<Paper> {
        let d = self.print.as_ref()?;
        let paper = d.caps()?.paper;
        let Some(page) = d.page_at(d.shown) else { return Some(paper) };
        if let Some(b) = &d.batch {
            return Some(b.plan.as_ref().map_or(paper, |p| p.paper_for(page as usize)));
        }
        let pt = self.t.doc.as_ref().and_then(|doc| doc.pages.get(page as usize).copied());
        Some(match d.orient_choice() {
            Some(o) => paper.oriented(o),
            None => pt.map_or(paper, |pt| paper.oriented(pt.0 > pt.1)),
        })
    }

    /// The sheet and the page on it, in the well (logical px, snapped to device pixels), and
    /// what to render for it.
    fn sheet(&self, well: (f32, f32)) -> Option<ShownSheet> {
        let d = self.print.as_ref()?;
        let s = self.scale;
        let snap = |v: f32| (v * s).round() / s;
        let paper = self.shown_paper();
        let aspect = paper.map_or(210.0 / 297.0, |p| (p.size.0 as f32 / p.dpi.0 as f32) / (p.size.1 as f32 / p.dpi.1 as f32));
        let (aw, ah) = (well.0 - 40.0, well.1 - 20.0 - 60.0);
        if aw < 40.0 || ah < 40.0 {
            return None;
        }
        let (pw, ph) = if aw / ah > aspect { (ah * aspect, ah) } else { (aw, aw / aspect) };
        let (px_, py_) = ((well.0 - pw) / 2.0, 20.0 + (ah - ph) / 2.0);
        // (enlarged: around the well's middle, moved by the pan)
        let (z, (ox, oy)) = (d.zoom.max(1.0), d.pan);
        let (mx, my) = (well.0 / 2.0, 20.0 + ah / 2.0);
        let sheet = (snap(mx + (px_ - mx) * z + ox), snap(my + (py_ - my) * z + oy), snap(pw * z), snap(ph * z));
        let Some(paper) = paper else { return Some((sheet, None)) };
        let Some(page) = d.page_at(d.shown) else { return Some((sheet, None)) };
        if let Some(b)=&d.batch {
            b.plan.as_ref()?;
            let k=s.min(3200. / sheet.2.max(sheet.3));
            let req=PreviewReq{doc:b.revision,page,w:(sheet.2*k).round().max(1.) as i32,h:(sheet.3*k).round().max(1.) as i32,rotate:0,gray:!d.color_on()};
            return Some((sheet,Some((sheet,req))));
        }
        let pt = self.t.doc.as_ref()?.pages.get(page as usize).copied()?;
        let (x, y, w, h, rotate) = print::place(pt, (paper.printable.2, paper.printable.3), paper.dpi);
        // (each axis its own scale: a printer's x and y resolutions can differ)
        let (kx, ky) = (sheet.2 / paper.size.0 as f32, sheet.3 / paper.size.1 as f32);
        let r = (
            snap(sheet.0 + (paper.printable.0 + x) as f32 * kx),
            snap(sheet.1 + (paper.printable.1 + y) as f32 * ky),
            snap(w as f32 * kx),
            snap(h as f32 * ky),
        );
        let (mut dw, mut dh) = ((r.2 * s).round().max(1.0), (r.3 * s).round().max(1.0));
        let long = dw.max(dh);
        if long > 3200.0 {
            dw = (dw * 3200.0 / long).round().max(1.0);
            dh = (dh * 3200.0 / long).round().max(1.0);
        }
        let req = PreviewReq { doc: d.doc_id, page, w: dw as i32, h: dh as i32, rotate, gray: !d.color_on() };
        Some((sheet, Some((r, req))))
    }

    /// The overlay, when the dialog is open.
    pub(super) fn print_overlay(&mut self, t: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.print.as_mut()?.replan();
        let geo = self.print_geo()?;
        let d = self.print.as_ref()?;
        // fade and rise in (120 ms, ease-out)
        let p = (d.opened.elapsed().as_secs_f32() / 0.12).min(1.0);
        let e = 1.0 - (1.0 - p).powi(3);
        if p < 1.0 {
            window.request_animation_frame();
        }
        let scrim = match t.kind {
            theme::Kind::Light => 0.28,
            theme::Kind::Dark => 0.45,
            theme::Kind::Oled => 0.60,
        };

        // the preview: ask for the page as it will print, if not asked yet
        let well = geo.well;
        let inline = !geo.wide && well.1 > 0.;
        let sheet = if geo.wide || inline { self.sheet(well) } else { None };
        if let Some((_, Some((_, req)))) = &sheet {
            let req = *req;
            self.request_print_preview(req, cx);
        }
        let d = self.print.as_ref()?;

        let card = div()
            .id("print-card")
            .occlude()
            .track_focus(&self.print_focus)
            .key_context("PrintDialog")
            .absolute()
            .left(px(geo.card.0))
            .top(px(geo.card.1 + (1.0 - e) * 6.0))
            .w(px(geo.card.2))
            .h(px(geo.card.3))
            .opacity(e)
            .p(px(if geo.compact { 6.0 } else { 16.0 }))
            .flex()
            .gap(px(16.0))
            .when(inline,|c|c.flex_col().gap(px(8.)))
            .rounded(px(crate::theme::tokens::radius::WINDOW))
            .bg(t.pill)
            .border_1()
            .border_color(t.stroke2)
            .shadow(vec![
                BoxShadow { color: t.shadow2, offset: point(px(0.), px(12.)), blur_radius: px(40.), spread_radius: px(0.) },
                BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) },
            ])
            .on_action(cx.listener(|this, _: &PrintGo, w, cx| this.print_key_run(true, w, cx)))
            .on_action(cx.listener(|this, _: &DialogRun, w, cx| this.print_key_run(false, w, cx)))
            .on_action(cx.listener(|this, _: &PrintPrev, w, cx| this.print_arrow(-1, true, w, cx)))
            .on_action(cx.listener(|this, _: &PrintNext, w, cx| this.print_arrow(1, true, w, cx)))
            .on_action(cx.listener(|this, _: &DialogUp, w, cx| this.print_arrow(-1, false, w, cx)))
            .on_action(cx.listener(|this, _: &DialogDown, w, cx| this.print_arrow(1, false, w, cx)))
            .on_action(cx.listener(|this, _: &TabNext, w, cx| this.print_tab(1, w, cx)))
            .on_action(cx.listener(|this, _: &TabPrev, w, cx| this.print_tab(-1, w, cx)))
            // (Space on a control; not bound as a key, so the page range still types spaces)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, w, cx| {
                if ev.keystroke.key == "space" && this.print.as_ref().and_then(|d| d.key).is_some_and(|k| k != Stop::Range) {
                    this.print_key_run(false, w, cx);
                    cx.stop_propagation();
                }
            }))
            // (the pointer takes over from the keyboard)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| {
                if let Some(d) = &mut this.print {
                    d.key = None;
                }
            }))
            .on_action(cx.listener(|this, _: &PrintFirst, _, cx| this.print_step(i64::MIN, cx)))
            .on_action(cx.listener(|this, _: &PrintLast, _, cx| this.print_step(i64::MAX, cx)))
            .when(geo.wide || inline, |c| c.child(self.print_well(t, well, sheet, cx)))
            .child(self.print_settings(t, &geo, cx))
            .when(!geo.compact && !self.print_only, |c| c.child(
                self.ghost_close("print-close", t, 32., 32., "Close (Esc)".into(), cx,
                    |r, _, cx| r.close_print(cx)).absolute().top(px(4.)).right(px(4.))
            ));

        let list = d.list_open.then(|| self.printer_list(t, &geo, cx));
        Some(
            div()
                .id("print-overlay")
                .occlude()
                .absolute()
                .top(px(self.top_h()))
                .left_0()
                .right_0()
                .bottom_0()
                .bg(with_alpha(gpui::black(), scrim * e))
                .child(card)
                .children(list)
                .into_any_element(),
        )
    }

    fn request_print_preview(&mut self, req: PreviewReq, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.print else { return };
        if dialog.asked == Some(req) || dialog.batch.as_ref().is_some_and(|b| b.loading_preview) {
            return;
        }
        dialog.asked = Some(req);
        let Some(batch) = &mut dialog.batch else {
            self.worker.preview(req);
            return;
        };
        let Some(plan) = batch.plan.clone() else { return };
        let id = dialog.dialog;
        batch.loading_preview = true;
        let (w, h) = (req.w as u32, req.h as u32);
        let result = self.worker.print_work(plan.needs_pdf(), move |api, _| {
            let bytes = batch::preview(api, &plan, req.page as usize, w, h, req.gray)?;
            let pixels = image::RgbaImage::from_raw(w, h, bytes).ok_or("Invalid print preview.")?;
            Ok(Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(pixels)])))
        });
        cx.spawn(async move |this, cx| {
            let image = result.recv_async().await.ok().and_then(Result::ok);
            let _ = this.update(cx, |reader, cx| {
                let Some(batch) = reader
                    .print
                    .as_mut()
                    .filter(|d| d.dialog == id)
                    .and_then(|d| d.batch.as_mut())
                else {
                    return;
                };
                batch.loading_preview = false;
                if let Some(image) = image {
                    reader.got_preview(req, image);
                } else {
                    reader.preview_failed(req);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn print_well(&self, t: &Theme, well: (f32, f32), sheet: Option<ShownSheet>, cx: &mut Context<Self>) -> impl IntoElement {
        let d = self.print.as_ref().unwrap();
        let fill = match t.kind {
            theme::Kind::Light => with_alpha(t.text, 0.05),
            theme::Kind::Dark => with_alpha(gpui::black(), 0.28),
            theme::Kind::Oled => gpui::black(),
        };
        let n = d.page_count();
        let image = match (&sheet, &d.preview) {
            (Some((_, Some((r, req)))), Some((have, img))) if have.doc==req.doc && have.page == req.page && have.rotate == req.rotate && have.gray == req.gray => Some((*r, img.clone())),
            _ => None,
        };
        let (page_shadow, page_edge) = (t.page_shadow, t.page_edge);
        let paper = sheet.map(|s| s.0);
        let drawing = canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window: &mut Window, _: &mut App| {
                let Some((x, y, w, h)) = paper else { return };
                let o = bounds.origin;
                let rect = Bounds::new(point(o.x + px(x), o.y + px(y)), size(px(w), px(h)));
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
                if let Some(((ix, iy, iw, ih), img)) = &image {
                    let b = Bounds::new(point(o.x + px(*ix), o.y + px(*iy)), size(px(*iw), px(*ih)));
                    let _ = window.paint_image(b, Corners::default(), img.clone(), 0, false);
                }
                if page_edge.a > 0.0 {
                    window.paint_quad(gpui::outline(rect, page_edge, gpui::BorderStyle::Solid));
                }
            },
        )
        .size_full();

        let counter = if n == 0 {
            "No pages".to_string()
        } else {
            format!("{} / {n}", d.shown + 1)
        };
        let control = if well.0 < 275. { 24. } else { 32. };
        let doc_page = d.page_at(d.shown).filter(|_| d.mode != PagesMode::All && well.0 >= 340.).map(|p| format!(" · p. {}", p + 1));
        let nav = div()
            .id("print-nav")
            .occlude()
            .flex()
            .items_center()
            .px(px(4.0)).gap(px(2.0))
            .when(d.zoom > 1., |p| p.rounded(px(crate::theme::tokens::radius::CONTROL)).bg(t.pill))
            .when(n > 1, |p| {
                p.child(self.ghost("print-prev", t, control, 32.0, d.shown > 0, false, "Previous page (Page Up)".into(),
                    |c| icon("left", 16.0, c).into_any_element(), cx, |this, _, cx| this.print_step(-1, cx)))
            })
            .child(
                div()
                    .min_w(px(48.)).max_w(px((well.0 - 4. * control - 74.).max(48.))).overflow_hidden()
                    .h(px(28.0))
                    .when(n <= 1, |c| c.px(px(12.0)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.0))
                    .text_color(t.text2)
                    .child(super::with_figures(counter, t.text2, FontWeight::NORMAL))
                    .children(doc_page.map(|s| super::with_figures(s, t.text3, FontWeight::NORMAL))),
            )
            .when(n > 1, |p| {
                p.child(self.ghost("print-next", t, control, 32.0, d.shown + 1 < n, false, "Next page (Page Down)".into(),
                    |c| icon("right", 16.0, c).into_any_element(), cx, |this, _, cx| this.print_step(1, cx)))
            })
            .when(n > 0, |p| {
                let z = d.zoom;
                p.child(div().w(px(1.0)).h(px(16.0)).mx(px(4.0)).bg(t.stroke2))
                    .child(self.ghost("print-zoom-out", t, control, 32.0, z > 1.0, false, "Smaller (Ctrl + wheel)".into(),
                        |c| icon("minus", 14.0, c).into_any_element(), cx, |this, _, cx| this.print_zoom(-1, cx)))
                    .child(div().min_w(px(40.0)).flex().justify_center().font_family(NUM_FONT).text_size(px(12.0)).text_color(t.text2)
                        .child(format!("{:.0}%", z * 100.0)))
                    .child(self.ghost("print-zoom-in", t, control, 32.0, z < 6.0, false, "Larger (Ctrl + wheel; drag to move)".into(),
                        |c| icon("plus", 14.0, c).into_any_element(), cx, |this, _, cx| this.print_zoom(1, cx)))
            });

        div()
            .id("print-well")
            .relative()
            .w(px(well.0))
            .h(px(well.1))
            .flex_none()
            .rounded(px(crate::theme::tokens::radius::CONTROL))
            .bg(fill)
            .overflow_hidden()
            .on_scroll_wheel(cx.listener(|this, ev: &ScrollWheelEvent, _, cx| {
                let dy = f32::from(ev.delta.pixel_delta(px(LINE)).y);
                let dx = f32::from(ev.delta.pixel_delta(px(LINE)).x);
                if ev.modifiers.control {
                    if dy != 0.0 {
                        this.print_zoom(if dy > 0.0 { 1 } else { -1 }, cx);
                    }
                    return;
                }
                let Some(d) = &mut this.print else { return };
                if d.zoom > 1.0 {
                    // enlarged: the wheel moves the sheet
                    d.pan = (d.pan.0 + dx, d.pan.1 + dy);
                    cx.notify();
                    return;
                }
                let lines = matches!(ev.delta, ScrollDelta::Lines(_));
                d.wheel += dy;
                let notch = if lines { 1.0 } else { 40.0 };
                if d.wheel.abs() >= notch {
                    let by = if d.wheel < 0.0 { 1 } else { -1 };
                    d.wheel = 0.0;
                    this.print_step(by, cx);
                }
            }))
            .when(d.zoom > 1.0, |w| w.cursor(if d.pan_drag.is_some() { CursorStyle::ClosedHand } else { CursorStyle::OpenHand }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                let Some(d) = &mut this.print else { return };
                if ev.click_count >= 2 {
                    d.zoom = 1.0;
                    d.pan = (0.0, 0.0);
                    d.pan_drag = None;
                } else if d.zoom > 1.0 {
                    d.pan_drag = Some(((ev.position.x.into(), ev.position.y.into()), d.pan));
                }
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let Some(d) = &mut this.print else { return };
                let Some((from, pan)) = d.pan_drag else { return };
                if ev.pressed_button != Some(MouseButton::Left) {
                    d.pan_drag = None;
                    cx.notify();
                    return;
                }
                let (x, y): (f32, f32) = (ev.position.x.into(), ev.position.y.into());
                d.pan = (pan.0 + x - from.0, pan.1 + y - from.1);
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &gpui::MouseUpEvent, _, cx| {
                if let Some(d) = &mut this.print {
                    d.pan_drag = None;
                    cx.notify();
                }
            }))
            .child(drawing)
            .when_some(d.batch.as_ref().and_then(|b|b.plan.as_ref()).and_then(|p|p.low_ppi(d.shown)),|w,ppi|w.child(
                div().absolute().top(px(6.)).left(px(6.)).px(px(7.)).py(px(3.)).rounded(px(5.)).bg(t.pill)
                    .text_size(px(11.)).child(super::with_figures(format!("Low resolution · {ppi} ppi"), t.text2, FontWeight::NORMAL))))
            .when(matches!(d.printers, Printers::Failed) || matches!(&d.printers, Printers::Ready(l) if l.is_empty()), |w| {
                w.child(div().absolute().inset_0().flex().items_center().justify_center()
                    .child(div().px(px(10.)).py(px(6.)).bg(t.pill).rounded(px(6.)).text_size(px(12.))
                        .text_color(t.text2).child("Choose a printer to preview")))
            })
            .when(d.failed.is_some() && d.failed == d.asked, |w| {
                w.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.0))
                        .text_color(with_alpha(gpui::rgb(0x1a1c21).into(), 0.52))
                        .child("Preview unavailable"),
                )
            })
            .child(div().absolute().left_0().right_0().bottom(px(12.0)).flex().justify_center().child(nav))
    }

    fn print_settings(&self, t: &Theme, geo: &Geo, cx: &mut Context<Self>) -> impl IntoElement {
        let d = self.print.as_ref().unwrap();
        // (the control the keyboard is on gets the focus ring, section 6)
        let on = |stop: Stop| d.key == Some(stop);
        let stacked = geo.compact && geo.card.2 < 292.0;
        let tiny = stacked && geo.card.2 < 158.0;
        let label = |s: &'static str| div().flex_none().when(!stacked, |d| d.w(px(LABEL_W))).text_size(px(12.0)).text_color(t.text2).child(s);
        let row = || div().flex().flex_none().when(stacked, |r| r.flex_col().gap(px(3.0))).when(!stacked, |r| r.h(px(32.0)).items_center());
        let segmented = |id: &'static str, labels: &[&'static str], selected: usize, cx: &mut Context<Self>, on: OnSegment| {
            // As in Settings: one quiet track, the chosen part raised. Blue is left to Print.
            let tile = t.hover_tile(false, true);
            let (fill, fill_text) = (if t.dark() { with_alpha(t.text, 0.13) } else { gpui::white() }, t.text);
            div()
                .when(stacked, |s| s.w_full().flex_none())
                .when(!stacked, |s| s.flex_1())
                .when(!tiny, |s| s.h(px(32.0)))
                .p(px(2.0))
                .flex()
                .when(tiny, |s| s.flex_col())
                .gap(px(2.0))
                .rounded(px(crate::theme::tokens::radius::CARD))
                .bg(with_alpha(t.text, 0.06))
                .children(labels.iter().enumerate().map(|(i, l)| {
                    let on_ = i == selected;
                    let f = on.clone();
                    div()
                        .id((id, i))
                        .when(!tiny, |s| s.flex_1())
                        .when(tiny, |s| s.w_full().flex_none())
                        .h(px(28.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(crate::theme::tokens::radius::CONTROL))
                        .text_size(px(12.0))
                        .when(on_, |s| s.font_weight(FontWeight::SEMIBOLD))
                        .text_color(if on_ { fill_text } else { t.text2 })
                        .when(on_, move |s| s.bg(fill))
                        .when(!on_, move |s| s.hover(move |s| tile.on(s)))
                        .child(*l)
                        .when(!d.busy, |s| s.on_click(cx.listener(move |this, _: &ClickEvent, w, cx| f(this, i, w, cx))))
                }))
        };

        // the printer picker
        let (picker_text, picker_color, pickable) = match &d.printers {
            Printers::Loading => ("Finding printers…".to_string(), t.text3, false),
            Printers::Failed => ("Couldn't list printers".to_string(), t.text2, false),
            Printers::Ready(l) if l.is_empty() => ("No printers installed".to_string(), t.text2, false),
            Printers::Ready(l) => (l.get(d.chosen).map(|p| p.name.clone()).unwrap_or_default(), t.text, !d.busy),
        };
        let row_tile = t.hover_tile(false, false);
        let picker = div()
            .id("print-picker")
            .when(stacked, |p| p.w_full().flex_none().px(px(4.0)).gap(px(3.0)))
            .when(!stacked, |p| p.flex_1().pl(px(10.0)).pr(px(8.0)).gap(px(8.0)))
            .min_w_0()
            .h(px(32.0))
            .flex()
            .items_center()
            .rounded(px(crate::theme::tokens::radius::CONTROL))
            .bg(with_alpha(t.text, 0.05))
            .border_1()
            .border_color(if d.list_open { t.accent_fg } else { t.stroke2 })
            .when(pickable, move |p| p.hover(move |s| row_tile.on(s)))
            .when(!tiny && !matches!(d.printers, Printers::Loading), |p| p.child(icon("print", 16.0, t.text3)))
            .child(div().flex_1().min_w_0().truncate().text_size(px(13.0)).text_color(picker_color).child(picker_text.clone()))
            .when(pickable, |p| p.child(icon("down", 14.0, t.text3)).tooltip(tip(picker_text, t)))
            .when(pickable, |p| {
                p.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    let Some(d) = &mut this.print else { return };
                    // (a press that just closed the list by clicking outside it doesn't reopen it)
                    let just_closed = d.list_closed.is_some_and(|c| c.elapsed() < Duration::from_millis(200));
                    d.list_open = !d.list_open && !just_closed;
                    cx.notify();
                }))
            });

        // the paper, and the driver's settings
        let none = matches!(d.printers, Printers::Failed) || matches!(&d.printers, Printers::Ready(l) if l.is_empty());
        let (summary, summary_color) = match (&d.printers, &d.caps) {
            (Printers::Loading, _) => (String::new(), t.text3),
            _ if none => (String::new(), t.text3),
            (_, CapsState::Loading) => ("Checking printer…".to_string(), t.text3),
            (_, CapsState::Failed) => ("This printer isn't responding".to_string(), t.err),
            (_, CapsState::Ready(c)) => (oriented_summary(&c.summary, self.shown_paper().is_some_and(|p| p.landscape())), t.text3),
        };
        let failed = matches!(d.caps, CapsState::Failed) && !none && !matches!(d.printers, Printers::Loading);
        let link_on = d.caps().is_some() && !d.busy;
        let accent = t.accent_fg;
        let link = |id: &'static str, text: &'static str, tooltip: &'static str, enabled: bool| {
            div()
                .id(id)
                .flex_none()
                .when(!stacked, |l| l.ml(px(8.0)))
                .text_size(px(12.0))
                .text_color(if enabled { accent } else { t.disabled })
                .when(enabled, move |l| l.cursor(CursorStyle::PointingHand).hover(move |s| s.underline()).active(|s| s.opacity(0.75)))
                .child(text)
                .tooltip(tip(tooltip, t))
        };
        let summary_row = div()
            .when(stacked, |r| r.flex_col().items_start())
            .when(!stacked, |r| r.h(px(20.0)).pl(px(LABEL_W)).items_center())
            .mt(px(4.0))
            .flex()
            .justify_between()
            .child(if failed {
                // (an error: the warning sign, red, wrapped, D23)
                super::error_line(t, summary, 12.0).when(stacked, |s| s.w_full()).when(!stacked, |s| s.flex_1().min_w_0())
            } else {
                div().when(stacked, |s| s.w_full()).when(!stacked, |s| s.flex_1().min_w_0().truncate()).text_size(px(12.0)).text_color(summary_color).child(summary)
            })
            .when(none, |r| {
                r.child(super::key_ring(link("print-add", "Add a printer…", "Opens Windows Settings", true).on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                    cx.open_url("ms-settings:printers");
                })), on(Stop::AddPrinter), 4.0, t))
            })
            .when(!none && !matches!(d.printers, Printers::Loading), |r| {
                r.child(super::key_ring(link("driver-properties", "Paper & quality…", "Open this printer's paper, quality and two-sided settings", link_on).when(link_on, |l| {
                    l.on_click(cx.listener(|this, _: &ClickEvent, w, cx| this.printer_settings(w, cx)))
                }), on(Stop::Paper), 4.0, t))
            });

        // pages
        let mode = d.mode;
        let pages_row = row().mt(px(8.0)).child(label("Pages")).child(super::key_ring(segmented(
            "print-pages",
            &["All", "Current", "Custom"],
            match mode {
                PagesMode::All => 0,
                PagesMode::Current => 1,
                PagesMode::Custom => 2,
            },
            cx,
            Rc::new(|this, i, w, cx| this.set_pages_mode([PagesMode::All, PagesMode::Current, PagesMode::Custom][i], w, cx)),
        ), on(Stop::Pages), crate::theme::tokens::radius::CARD, t));
        let error = match (&d.range, d.empty_error) {
            (Range::TooMany, _) => Some("Choose at most one million pages per job.".into()),
            (Range::Format, _) => Some("Use page numbers and ranges, like 1-3, 5".to_string()),
            (Range::Beyond, _) if d.count == 1 => Some("There is only one page".to_string()),
            (Range::Beyond, _) => Some(format!("This PDF has pages 1 to {}", d.count)),
            (_, true) => Some("Type the pages to print".to_string()),
            _ => None,
        };
        let field = (mode == PagesMode::Custom).then(|| {
            div()
                .mt(px(6.0))
                .when(!stacked, |f| f.pl(px(LABEL_W)))
                .flex()
                .flex_col()
                .child(
                    div()
                        .h(px(32.0))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .rounded(px(crate::theme::tokens::radius::CONTROL))
                        .relative()
                        .bg(with_alpha(t.text, 0.05))
                        .border_1()
                        .border_color(if error.is_some() { t.err } else { t.stroke2 })
                        .text_size(px(13.0))
                        .line_height(px(20.0))
                        .text_color(t.text)
                        .child(div().flex_1().min_w_0().font_family(NUM_FONT).child(self.range_input.clone()))
                        .child(super::field_line(self.field_on[3] && error.is_none(), t))
                        .child(div().flex_none().font_family(NUM_FONT).text_size(px(12.0)).text_color(t.text3).child(format!("of {}", d.count))),
                )
                // (wrapped, never cut off: D23)
                .children(error.clone().map(|e| super::error_line(t, e, 12.0).mt(px(2.0))))
        });

        // copies
        let copies = d.copies;
        let stepper = div()
            .id("print-copies")
            .w(px(104.0))
            .max_w_full()
            .h(px(32.0))
            .p(px(2.0))
            .flex()
            .items_center()
            .rounded(px(crate::theme::tokens::radius::CONTROL))
            .bg(with_alpha(t.text, 0.05))
            .border_1()
            .border_color(t.stroke2)
            .on_scroll_wheel(cx.listener(|this, ev: &ScrollWheelEvent, _, cx| {
                let dy = f32::from(ev.delta.pixel_delta(px(LINE)).y);
                if let Some(d) = this.print.as_mut().filter(|d| !d.busy) {
                    d.copies = if dy > 0.0 { (d.copies + 1).min(99) } else if dy < 0.0 { d.copies.saturating_sub(1).max(1) } else { d.copies };
                    cx.notify();
                }
            }))
            .child(self.ghost("print-fewer", t, 28.0, 28.0, !d.busy && copies > 1, false, "Fewer copies".into(),
                |c| icon("minus", 14.0, c).into_any_element(), cx, |this, _, cx| {
                    if let Some(d) = &mut this.print { d.copies = d.copies.saturating_sub(1).max(1); cx.notify(); }
                }))
            .child(div().flex_1().flex().justify_center().font_family(NUM_FONT).text_size(px(13.0)).text_color(t.text).child(copies.to_string()))
            .child(self.ghost("print-more", t, 28.0, 28.0, !d.busy && copies < 99, false, "More copies".into(),
                |c| icon("plus", 14.0, c).into_any_element(), cx, |this, _, cx| {
                    if let Some(d) = &mut this.print { d.copies = (d.copies + 1).min(99); cx.notify(); }
                }));
        let copies_row = row().mt(px(8.0)).child(label("Copies")).child(super::key_ring(stepper, on(Stop::Copies), crate::theme::tokens::radius::CONTROL, t));

        // colour (colour printers only)
        let color_row = d.caps().filter(|c| c.color_device).map(|_| {
            row().mt(px(8.0)).child(label("Print in")).child(super::key_ring(segmented(
                "print-color",
                &["Color", "Black & white"],
                if d.color { 0 } else { 1 },
                cx,
                Rc::new(|this, i, _, cx| {
                    if let Some(d) = &mut this.print {
                        d.color = i == 0;
                        cx.notify();
                    }
                }),
            ), on(Stop::Color), crate::theme::tokens::radius::CARD, t))
        });

        // orientation: each sheet its own way (Auto), or all portrait / landscape
        let orient_row = row().mt(px(8.0)).child(label("Orientation")).child(super::key_ring(segmented(
            "print-orient",
            &["Auto", "Portrait", "Landscape"],
            d.orient as usize,
            cx,
            Rc::new(|this, i, _, cx| {
                if let Some(d) = &mut this.print {
                    d.orient = i as u8;
                    d.asked = None;
                    d.zoom = 1.0;
                    d.pan = (0.0, 0.0);
                    d.replan();
                    cx.notify();
                }
            }),
        ), on(Stop::Orient), crate::theme::tokens::radius::CARD, t));

        // footer
        let n = d.page_count();
        let count = match (n,if d.batch.is_some(){1}else{copies}) {
            (0, _) => String::new(),
            (1, 1) => "1 page".into(),
            (n, 1) => format!("{n} pages"),
            (1, c) => format!("1 page × {c}"),
            (n, c) => format!("{n} pages × {c}"),
        };
        let enabled = d.can_print() && !self.printing;
        let print_btn = div()
            .id("print-go")
            .h(px(32.0))
            .min_w(px(88.0))
            .px(px(20.0))
            .when(stacked, |b| b.min_w_0().px(px(4.0)))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(crate::theme::tokens::radius::CONTROL))
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .when(enabled, |b| {
                super::primary_look(b, t)
                    .tooltip(tip("Print (Enter)", t))
                    .on_click(cx.listener(|this, _: &ClickEvent, w, cx| this.print_go(w, cx)))
            })
            .when(!enabled, |b| b.bg(with_alpha(t.text, 0.08)).text_color(t.disabled))
            .child("Print");
        let footer = div()
            .flex()
            .when(!stacked, |r| r.h(px(32.0)).items_center())
            .when(stacked, |r| r.flex_col())
            .gap(px(8.0))
            .child(div().when(stacked, |d| d.w_full()).when(!stacked, |d| d.flex_1().min_w_0().truncate()).text_size(px(12.0)).child(super::with_figures(count, t.text3, FontWeight::NORMAL)))
            .child(super::key_ring(self.ghost("print-cancel", t, 80.0, 32.0, true, false, "Esc".into(),
                |c| div().px(px(12.0)).text_size(px(13.0)).text_color(c).child("Cancel").into_any_element(), cx,
                |this, _, cx| this.close_print(cx)).when(stacked, |b| b.min_w_0()), on(Stop::Cancel), crate::theme::tokens::radius::CONTROL, t))
            .child(super::key_ring(print_btn, on(Stop::Go), crate::theme::tokens::radius::CONTROL, t));

        let layout = d.batch.as_ref().filter(|b| b.photos).map(|b| {
            let selected = PhotoLayout::ALL.iter().position(|l| *l == b.layout).unwrap_or(0);
            let choose = |offset: usize| {
                Rc::new(move |r: &mut Reader, i: usize, _: &mut Window, cx: &mut Context<Reader>| {
                    if let Some(b) = r.print.as_mut().and_then(|d| d.batch.as_mut()).filter(|b| !b.spooling) {
                        b.layout = PhotoLayout::ALL[offset + i];
                        cx.notify();
                    }
                }) as Rc<dyn Fn(&mut Reader, usize, &mut Window, &mut Context<Reader>)>
            };
            div()
                .flex()
                .flex_col()
                .flex_none()
                .child(row().mt(px(8.)).child(label("Layout")).child(super::key_ring(segmented(
                    "photo-grid",
                    &["Full page", "2-up", "4-up", "9-up"],
                    selected,
                    cx,
                    choose(0),
                ), on(Stop::Grid), crate::theme::tokens::radius::CARD, t)))
                .child(row().mt(px(4.)).child(label("Size (cm)")).child(super::key_ring(segmented(
                    "photo-cm",
                    &["10 × 15", "13 × 18", "20 × 25"],
                    selected.checked_sub(4).unwrap_or(usize::MAX),
                    cx,
                    choose(4),
                ), on(Stop::Cm), crate::theme::tokens::radius::CARD, t)))
                .child(row().mt(px(8.)).child(label("Framing")).child(super::key_ring(segmented(
                    "photo-crop",
                    &["Fit whole", "Crop to fill"],
                    usize::from(b.crop),
                    cx,
                    Rc::new(|r, i, _, cx| {
                        if let Some(b) = r.print.as_mut().and_then(|d| d.batch.as_mut()).filter(|b| !b.spooling) {
                            b.crop = i == 1;
                            cx.notify();
                        }
                    }),
                ), on(Stop::Crop), crate::theme::tokens::radius::CARD, t)))
        });
        let note = d
            .submit_error
            .as_ref()
            .or_else(|| d.batch.as_ref()?.source_error.as_ref())
            .or_else(|| d.batch.as_ref()?.layout_error.as_ref());
        let selection = d.batch.as_ref().map(|b| {
            if b.spooling {
                if b.cancel.load(Ordering::Acquire) {
                    "Cancelling…".to_owned()
                } else {
                    "Printing…".to_owned()
                }
            } else if b.files.is_none() && b.source_error.is_none() {
                "Reading selected files…".to_owned()
            } else {
                format!("{} selected file{}", b.count, if b.count == 1 { "" } else { "s" })
            }
        });

        div()
            .id("print-settings")
            .when(geo.wide, |c| c.w(px(COL_W)).flex_none())
            .when(!geo.wide, |c| c.flex_1().min_w_0())
            .when(geo.compact, |c| c.overflow_y_scroll())
            .h_full()
            .when(!geo.wide && geo.well.1 > 0., |s| s.h_auto().flex_1().min_h_0())
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(24.0))
                    .when(geo.compact, |h| h.flex_none())
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon("print", 20.0, t.accent_fg))
                    .child(div().font_family(DISPLAY_FONT).text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("Print")),
            )
            .child(
                div()
                    .id("print-body")
                    .when(geo.compact, |b| b.flex_none())
                    .when(!geo.compact, |b| b.flex_1().min_h_0().overflow_y_scroll())
                    .mt(px(14.0))
                    .flex()
                    .flex_col()
                    .child(row().child(label("Printer")).child(super::key_ring(picker, on(Stop::Picker), crate::theme::tokens::radius::CONTROL, t)))
                    .child(summary_row)
                    .when(d.batch.is_none(),|v|v.child(pages_row))
                    .when_some(selection,|v,s|v.child(div().mt(px(6.)).text_size(px(12.)).text_color(t.text2).child(s)))
                    .children(layout)
                    .children(field)
                    .child(copies_row)
                    .when_some(geo.compact.then(|| d.batch.as_ref()?.plan.as_ref()?.low_ppi(d.shown)).flatten(), |v, ppi| {
                        v.child(div().mt(px(5.)).text_size(px(11.)).child(super::with_figures(format!("Low resolution · {ppi} ppi"), t.text2, FontWeight::NORMAL)))
                    })
                    .children(color_row)
                    .child(orient_row)
                    .when_some(note,|v,s|v.child(super::error_line(t, s.clone(), 12.0).mt(px(7.)))),
            )
            .child(div().mt(px(16.0)).when(geo.compact, |r| r.flex_none()).child(footer))
    }

    /// The installed printers, under the picker (or above it if there's no room below).
    fn printer_list(&self, t: &Theme, geo: &Geo, cx: &mut Context<Self>) -> impl IntoElement {
        let d = self.print.as_ref().unwrap();
        let list: Vec<Printer> = match &d.printers {
            Printers::Ready(l) => l.clone(),
            _ => vec![],
        };
        let h = ((list.len().min(6) as f32) * 32.0 + 8.0 + 2.0).min((self.win.1 - 16.0).max(1.0));
        let (px_, py_, pw, ph) = geo.picker;
        let width = (self.win.0 - 16.0).clamp(1.0, 280.0);
        let x = if geo.compact { (self.win.0 - width) / 2.0 } else { (px_ + pw - width).max(8.0) };
        let below = py_ + ph + 4.0;
        let y = if geo.compact { (self.win.1 - h) / 2.0 } else if below + h <= self.win.1 - 8.0 { below } else { (py_ - 4.0 - h).max(8.0) };
        let tile = t.hover_tile(false, false);
        div()
            .id("print-list")
            .occlude()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(width))
            .max_h(px(h))
            .overflow_y_scroll()
            .p(px(4.0))
            .rounded(px(crate::theme::tokens::radius::MENU))
            .bg(t.pill)
            .border_1()
            .border_color(t.stroke2)
            .shadow(vec![
                BoxShadow { color: t.shadow2, offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.) },
                BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) },
            ])
            .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                if let Some(d) = &mut this.print {
                    d.list_open = false;
                    d.list_closed = Some(Instant::now());
                    cx.notify();
                }
            }))
            .children(list.into_iter().enumerate().map(|(i, p)| {
                let selected = i == d.chosen;
                div()
                    .id(("print-printer", i))
                    .h(px(32.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(crate::theme::tokens::radius::MENU_ITEM))
                    .group(crate::theme::TILE_GROUP)
                    .hover(move |s| tile.on(s))
                    .when(width >= 180.0, |r| r.child(icon("print", 16.0, if selected { t.accent_fg } else { t.text3 })))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(13.0)).text_color(t.text).child(p.name.clone()))
                    .when(p.default && width >= 180.0, |r| r.child(div().flex_none().text_size(px(11.0)).text_color(t.text3).child("Default")))
                    .child(div().w(px(16.0)).flex_none().when(selected, |c| c.child(icon("check", 16.0, t.accent_fg))))
                    .tooltip(tip(p.name.clone(), t))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.choose_printer(i, cx)))
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portrait_preview_leaves_room_for_print_options() {
        assert_eq!(super::inline_preview(440., true, false, false), 0.);
        assert_eq!(super::inline_preview(480., false, false, false), 0.);
        assert_eq!(super::inline_preview(150., false, true, true), 0.);
        assert_eq!(super::inline_preview(640., false, false, false), 220.);
        assert!(super::inline_preview(350., false, false, true) <= 162.);
    }

    #[test]
    fn page_ranges_as_typed() {
        assert_eq!(parse_range("1-3, 5", 10), Range::Ok(vec![0, 1, 2, 4]));
        assert_eq!(parse_range("5 - 3", 10), Range::Ok(vec![2, 3, 4]));
        assert_eq!(parse_range("2 4;6", 10), Range::Ok(vec![1, 3, 5]));
        assert_eq!(parse_range("3,3", 10), Range::Ok(vec![2, 2]));
        assert_eq!(parse_range("1–2", 10), Range::Ok(vec![0, 1]));
        assert_eq!(parse_range("", 10), Range::Incomplete);
        assert_eq!(parse_range("1-", 10), Range::Incomplete);
        assert_eq!(parse_range("2,", 10), Range::Incomplete);
        assert_eq!(parse_range("a", 10), Range::Format);
        assert_eq!(parse_range("1-2-3", 10), Range::Format);
        assert_eq!(parse_range("0", 10), Range::Beyond);
        assert_eq!(parse_range("11", 10), Range::Beyond);
        assert_eq!(parse_range("1-4294967295", u32::MAX), Range::TooMany);
        assert_eq!(parse_range(&format!("1-{}2", " ".repeat(100_000)), 2), Range::Ok(vec![0, 1]));
    }
}
