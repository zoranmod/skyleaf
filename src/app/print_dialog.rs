//! Skyleaf's own print dialog (instead of Windows' generic one): printer, pages, copies, colour,
//! and a preview of each sheet as it will print. It covers the document area below the title
//! bar; the card is laid out from the window's size, so the preview and the printer list know
//! where they are without measuring. Printers are asked on threads of their own (a network
//! printer can take a moment); every answer checks it is still the one wanted.

use super::*;
use crate::pdf::PreviewReq;
use crate::printers::{Paper, Printer, Setup};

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
    shown: usize,
    asked: Option<PreviewReq>,
    preview: Option<(PreviewReq, Arc<RenderImage>)>,
    pub(super) list_open: bool,
    /// The preview asked for that couldn't be drawn.
    failed: Option<PreviewReq>,
    list_closed: Option<Instant>,
    /// The driver's dialog is open, or the printer is being reached to print.
    busy: bool,
    wheel: f32,
}

/// Where things are, in the overlay's coordinates (the document area below the title bar).
struct Geo {
    wide: bool,
    compact: bool,
    card: (f32, f32, f32, f32),
    well: (f32, f32),
    picker: (f32, f32, f32, f32),
}

const COL_W: f32 = 296.0;
const LABEL_W: f32 = 64.0;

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
    let mut norm = t.replace(['–', '—'], "-");
    while norm.contains(" -") || norm.contains("- ") {
        norm = norm.replace(" -", "-").replace("- ", "-");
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
        out.extend((a.min(b)..=a.max(b)).map(|p| p - 1));
    }
    if out.is_empty() { Range::Incomplete } else { Range::Ok(out) }
}

fn summary(setup: &Setup, paper: &Paper) -> String {
    let (form, two_sided) = setup.form();
    let orient = if paper.size.0 > paper.size.1 { "Landscape" } else { "Portrait" };
    let mut s = if form.is_empty() { orient.to_string() } else { format!("{form} · {orient}") };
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
        self.caps().is_some() && !self.pages().is_empty() && !self.busy
    }
}

impl Reader {
    /// Ctrl+P, the print button: the dialog for the document shown.
    pub(super) fn open_print(&mut self, cx: &mut Context<Self>) {
        let count = if self.t.photo.is_some() { 1 } else if let Some(doc) = &self.t.doc {
            doc.pages.len() as u32
        } else { return };
        let current = (self.current_page() as u32).min(count.saturating_sub(1));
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
            shown: 0,
            asked: None,
            preview: None,
            list_open: false,
            failed: None,
            list_closed: None,
            busy: false,
            wheel: 0.0,
        });
        self.menu = None;
        self.focus_print = true;
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(crate::printers::list());
        });
        cx.spawn(async move |this, cx| {
            let list = rx.recv_async().await.ok();
            let _ = this.update(cx, |r, cx| {
                let Some(d) = &mut r.print else { return };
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
        if let Some(d) = self.print.take() {
            if let Some((_, img)) = d.preview {
                self.to_drop.push(img);
            }
            self.focus_doc = true;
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
        if d.busy {
            return;
        }
        d.busy = true;
        d.seq = next_seq();
        let seq = d.seq;
        self.asking = true;
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(setup.edit(owner).and_then(caps_of));
        });
        cx.spawn(async move |this, cx| {
            let caps = rx.recv_async().await.ok().flatten();
            let _ = this.update(cx, |r, cx| {
                r.asking = false;
                let Some(d) = &mut r.print else { return };
                d.busy = false;
                if d.seq == seq {
                    if let Some(c) = caps {
                        d.caps = CapsState::Ready(c);
                    }
                }
                cx.notify();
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
        let before = d.pages().get(d.shown).copied();
        d.mode = mode;
        let pages = d.pages();
        d.shown = before.and_then(|p| pages.iter().position(|&q| q == p)).unwrap_or(0);
        if mode == PagesMode::Custom {
            let handle = gpui::Focusable::focus_handle(self.range_input.read(cx), cx);
            window.focus(&handle);
            self.range_input.update(cx, |i, cx| i.select_all_text(cx));
        }
        cx.notify();
    }

    pub(super) fn print_step(&mut self, by: i64, cx: &mut Context<Self>) {
        let Some(d) = &mut self.print else { return };
        let n = d.pages().len() as i64;
        if n > 0 {
            d.shown = (d.shown as i64 + by).clamp(0, n - 1) as usize;
            cx.notify();
        }
    }

    /// Print: reaches the printer on a thread, then hands the job to the PDF thread.
    pub(super) fn print_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &mut self.print else { return };
        if d.list_open {
            return;
        }
        if d.mode == PagesMode::Custom && d.range != Range::Format && d.range != Range::Beyond && d.pages().is_empty() {
            d.empty_error = true;
            let handle = gpui::Focusable::focus_handle(self.range_input.read(cx), cx);
            window.focus(&handle);
            cx.notify();
            return;
        }
        if !d.can_print() || self.printing {
            return;
        }
        let Some(caps) = d.caps() else { return };
        let setup = caps.setup.clone();
        let printer = setup.name.clone();
        let color = d.color_on();
        let once = d.pages();
        let pages: Vec<u32> = (0..d.copies).flat_map(|_| once.iter().copied()).collect();
        let (doc_id, dialog) = (d.doc_id, d.dialog);
        d.busy = true;
        let name = Self::tab_name(&self.t);
        let photo = self.t.photo.as_ref().map(|p| (p.path.clone(), p.size, self.t.rot));
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(setup.dc(color));
        });
        cx.spawn(async move |this, cx| {
            let dc = rx.recv_async().await.ok().flatten();
            let _ = this.update(cx, |r, cx| {
                let n = pages.len();
                // (a job not used deletes its device context when dropped)
                let job = dc.map(|dc| PrintJob { doc: doc_id, dc, pages, name, next: 0, printed: 0, started: false, finished: false, gray: !color });
                let open = r.print.as_ref().is_some_and(|d| d.dialog == dialog && d.doc_id == doc_id) && r.t.doc_id == doc_id;
                match job {
                    Some(job) if open => {
                        if let Some((path,size,rot)) = photo {
                            cx.spawn(async move |reader,cx| {
                                let result = cx.background_executor().spawn(async move { print::photo_job(&path,size,rot,job) }).await;
                                let _ = reader.update(cx, |r,cx| r.on_msg(Msg::Printed { result }, cx));
                            }).detach();
                        } else {
                            r.worker.print(job);
                        }
                        r.printing = true;
                        r.close_print(cx);
                        r.show_toast(format!("Printing {n} page{}…", if n == 1 { "" } else { "s" }), cx);
                    }
                    Some(job) => drop(job),
                    None => {
                        if let Some(d) = &mut r.print {
                            d.busy = false;
                        }
                        r.show_toast(format!("Couldn't reach {printer}"), cx);
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// The page couldn't be drawn: the sheet says so (and it isn't asked for again).
    pub(super) fn preview_failed(&mut self, req: PreviewReq) {
        if let Some(d) = &mut self.print {
            if d.asked == Some(req) {
                d.failed = Some(req);
            }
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
        let compact = self.clean && (ww < 312.0 || wh < 182.0);
        let color_row = d.caps().is_some_and(|c| c.color_device);
        let custom = d.mode == PagesMode::Custom;
        let error = custom && (matches!(d.range, Range::Format | Range::Beyond) || d.empty_error);
        let content: f32 = 24.0 + 14.0 + 32.0 + 4.0 + 20.0 + 8.0 + 32.0 + if custom { 6.0 + 32.0 } else { 0.0 }
            + if error { 2.0 + 16.0 } else { 0.0 } + 8.0 + 32.0 + if color_row { 8.0 + 32.0 } else { 0.0 } + 16.0 + 32.0;
        let (cw, ch) = if wide {
            // as tall as the window allows (up to 1000), as wide as the paper at that height needs
            // (the preview fills its well), never under the 720 × 480 it starts from
            let ch = if wh - 48.0 > 480.0 { (wh - 48.0).min(1000.0) } else { (wh - 32.0).min(480.0) };
            let p = d.caps().map(|c| c.paper);
            let aspect = p.map_or(210.0 / 297.0, |p| (p.size.0 as f32 / p.dpi.0 as f32) / (p.size.1 as f32 / p.dpi.1 as f32));
            let well_w = (ch - 32.0 - 20.0 - 60.0) * aspect + 40.0;
            let cw = (well_w + COL_W + 48.0).max(720.0).min(ww - if ww - 48.0 > 720.0 { 48.0 } else { 32.0 });
            (cw.round(), ch.round())
        } else {
            ((ww - 16.0).min(328.0), (content + 32.0).min(wh - 16.0))
        };
        let (cx_, cy_) = (((ww - cw) / 2.0).round(), ((wh - ch) / 2.0).round());
        let well = (cw - COL_W - 48.0, ch - 32.0);
        let col_x = if wide { cx_ + 16.0 + well.0 + 16.0 } else { cx_ + 16.0 };
        let picker = (col_x + LABEL_W, cy_ + 16.0 + 24.0 + 14.0, (if wide { COL_W } else { cw - 32.0 }) - LABEL_W, 32.0);
        Some(Geo { wide, compact, card: (cx_, cy_, cw, ch), well, picker })
    }

    /// The sheet and the page on it, in the well (logical px, snapped to device pixels), and
    /// what to render for it.
    fn sheet(&self, well: (f32, f32)) -> Option<((f32, f32, f32, f32), Option<((f32, f32, f32, f32), PreviewReq)>)> {
        let d = self.print.as_ref()?;
        let s = self.scale;
        let snap = |v: f32| (v * s).round() / s;
        let paper = d.caps().map(|c| c.paper);
        let aspect = paper.map_or(210.0 / 297.0, |p| (p.size.0 as f32 / p.dpi.0 as f32) / (p.size.1 as f32 / p.dpi.1 as f32));
        let (aw, ah) = (well.0 - 40.0, well.1 - 20.0 - 60.0);
        if aw < 40.0 || ah < 40.0 {
            return None;
        }
        let (pw, ph) = if aw / ah > aspect { (ah * aspect, ah) } else { (aw, aw / aspect) };
        let (px_, py_) = (snap((well.0 - pw) / 2.0), snap(20.0 + (ah - ph) / 2.0));
        let sheet = (px_, py_, snap(pw), snap(ph));
        let Some(paper) = paper else { return Some((sheet, None)) };
        let pages = d.pages();
        let Some(&page) = pages.get(d.shown) else { return Some((sheet, None)) };
        let pt = if let Some(p) = &self.t.photo { print::photo_points(p.size, self.t.rot) }
            else { self.t.doc.as_ref()?.pages.get(page as usize).copied()? };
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
        if long > 1600.0 {
            dw = (dw * 1600.0 / long).round().max(1.0);
            dh = (dh * 1600.0 / long).round().max(1.0);
        }
        let rotate = if self.t.photo.is_some() { (rotate + i32::from(self.t.rot)) % 4 } else { rotate };
        let req = PreviewReq { doc: d.doc_id, page, w: dw as i32, h: dh as i32, rotate, gray: !d.color_on() };
        Some((sheet, Some((r, req))))
    }

    /// The overlay, when the dialog is open.
    pub(super) fn print_overlay(&mut self, t: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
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
        let sheet = if geo.wide { self.sheet(geo.well) } else { None };
        if let Some((_, Some((_, req)))) = &sheet {
            let req = *req;
            if let Some(d) = &mut self.print {
                if d.asked != Some(req) {
                    d.asked = Some(req);
                    if let Some(p) = &self.t.photo {
                        let path = p.path.clone();
                        cx.spawn(async move |this,cx| {
                            let image = cx.background_executor().spawn(async move {
                                let (w,h,data) = print::photo_pixels(&path, req.rotate as u8, (req.w,req.h), req.gray).ok()?;
                                let pixels = image::RgbaImage::from_raw(w,h,data)?;
                                Some(Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(pixels)])))
                            }).await;
                            let _ = this.update(cx, |r,cx| {
                                if let Some(image) = image { r.got_preview(req,image); } else { r.preview_failed(req); }
                                cx.notify();
                            });
                        }).detach();
                    } else { self.worker.preview(req); }
                }
            }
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
            .rounded(px(8.0))
            .bg(t.pill)
            .border_1()
            .border_color(t.stroke2)
            .shadow(vec![
                BoxShadow { color: t.shadow2, offset: point(px(0.), px(12.)), blur_radius: px(40.), spread_radius: px(0.) },
                BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) },
            ])
            .on_action(cx.listener(|this, _: &PrintGo, w, cx| this.print_go(w, cx)))
            .on_action(cx.listener(|this, _: &PrintPrev, _, cx| this.print_step(-1, cx)))
            .on_action(cx.listener(|this, _: &PrintNext, _, cx| this.print_step(1, cx)))
            .on_action(cx.listener(|this, _: &PrintFirst, _, cx| this.print_step(-1_000_000, cx)))
            .on_action(cx.listener(|this, _: &PrintLast, _, cx| this.print_step(1_000_000, cx)))
            .when(geo.wide, |c| c.child(self.print_well(t, geo.well, sheet, cx)))
            .child(self.print_settings(t, &geo, cx));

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

    fn print_well(&self, t: &Theme, well: (f32, f32), sheet: Option<((f32, f32, f32, f32), Option<((f32, f32, f32, f32), PreviewReq)>)>, cx: &mut Context<Self>) -> impl IntoElement {
        let d = self.print.as_ref().unwrap();
        let fill = match t.kind {
            theme::Kind::Light => with_alpha(t.text, 0.05),
            theme::Kind::Dark => with_alpha(gpui::black(), 0.28),
            theme::Kind::Oled => gpui::black(),
        };
        let pages = d.pages();
        let image = match (&sheet, &d.preview) {
            (Some((_, Some((r, req)))), Some((have, img))) if have.page == req.page && have.rotate == req.rotate && have.gray == req.gray => Some((*r, img.clone())),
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

        let n = pages.len();
        let counter = if n == 0 {
            "No pages".to_string()
        } else {
            format!("Page {} of {n}", d.shown + 1)
        };
        let doc_page = pages.get(d.shown).filter(|_| d.mode != PagesMode::All).map(|p| format!(" · p. {}", p + 1));
        let nav = div()
            .id("print-nav")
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
            .when(n > 1, |p| {
                p.child(self.ghost("print-prev", t, 28.0, 28.0, d.shown > 0, false, "Previous page (Page Up)".into(),
                    |c| icon("left", 16.0, c).into_any_element(), cx, |this, _, cx| this.print_step(-1, cx)))
            })
            .child(
                div()
                    .min_w(px(104.0))
                    .h(px(28.0))
                    .when(n <= 1, |c| c.px(px(12.0)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.0))
                    .text_color(t.text2)
                    .child(counter)
                    .children(doc_page.map(|s| div().text_color(t.text3).child(s))),
            )
            .when(n > 1, |p| {
                p.child(self.ghost("print-next", t, 28.0, 28.0, d.shown + 1 < n, false, "Next page (Page Down)".into(),
                    |c| icon("right", 16.0, c).into_any_element(), cx, |this, _, cx| this.print_step(1, cx)))
            });

        div()
            .id("print-well")
            .relative()
            .w(px(well.0))
            .h(px(well.1))
            .flex_none()
            .rounded(px(6.0))
            .bg(fill)
            .overflow_hidden()
            .on_scroll_wheel(cx.listener(|this, ev: &ScrollWheelEvent, _, cx| {
                let dy = f32::from(ev.delta.pixel_delta(px(LINE)).y);
                let Some(d) = &mut this.print else { return };
                let lines = matches!(ev.delta, ScrollDelta::Lines(_));
                d.wheel += dy;
                let notch = if lines { 1.0 } else { 40.0 };
                if d.wheel.abs() >= notch {
                    let by = if d.wheel < 0.0 { 1 } else { -1 };
                    d.wheel = 0.0;
                    this.print_step(by, cx);
                }
            }))
            .child(drawing)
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
        let stacked = geo.compact && geo.card.2 < 292.0;
        let tiny = stacked && geo.card.2 < 158.0;
        let label = |s: &'static str| div().flex_none().when(!stacked, |d| d.w(px(LABEL_W))).text_size(px(12.0)).text_color(t.text2).child(s);
        let row = || div().flex().when(stacked, |r| r.flex_col().gap(px(3.0))).when(!stacked, |r| r.h(px(32.0)).items_center());
        let segmented = |id: &'static str, labels: &[&'static str], selected: usize, cx: &mut Context<Self>, on: Rc<dyn Fn(&mut Reader, usize, &mut Window, &mut Context<Reader>)>| {
            let (hover, pressed, chosen, shadow1) = (t.hover, t.pressed, t.chosen, t.shadow1);
            div()
                .when(stacked, |s| s.w_full().flex_none())
                .when(!stacked, |s| s.flex_1())
                .when(!tiny, |s| s.h(px(32.0)))
                .p(px(2.0))
                .flex()
                .when(tiny, |s| s.flex_col())
                .gap(px(2.0))
                .rounded(px(8.0))
                .bg(t.hover)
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
                        .rounded(px(6.0))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if on_ { t.text } else { t.text2 })
                        .when(on_, move |s| {
                            s.bg(chosen).shadow(vec![BoxShadow { color: shadow1, offset: point(px(0.), px(1.)), blur_radius: px(2.), spread_radius: px(0.) }])
                        })
                        .when(!on_, move |s| s.hover(move |s| s.bg(hover)).active(move |s| s.bg(pressed)))
                        .child(*l)
                        .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| f(this, i, w, cx)))
                }))
        };

        // the printer picker
        let (picker_text, picker_color, pickable) = match &d.printers {
            Printers::Loading => ("Finding printers…".to_string(), t.text3, false),
            Printers::Failed => ("Couldn't list printers".to_string(), t.text2, false),
            Printers::Ready(l) if l.is_empty() => ("No printers installed".to_string(), t.text2, false),
            Printers::Ready(l) => (l.get(d.chosen).map(|p| p.name.clone()).unwrap_or_default(), t.text, !d.busy),
        };
        let (hover, pressed) = (with_alpha(t.text, 0.08), with_alpha(t.text, 0.04));
        let picker = div()
            .id("print-picker")
            .when(stacked, |p| p.w_full().flex_none().px(px(4.0)).gap(px(3.0)))
            .when(!stacked, |p| p.flex_1().pl(px(10.0)).pr(px(8.0)).gap(px(8.0)))
            .min_w_0()
            .h(px(32.0))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .bg(with_alpha(t.text, 0.05))
            .border_1()
            .border_color(if d.list_open { t.accent_fg } else { t.stroke2 })
            .when(pickable, move |p| p.hover(move |s| s.bg(hover)).active(move |s| s.bg(pressed)))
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
            (_, CapsState::Ready(c)) => (c.summary.clone(), t.text3),
        };
        let link_on = d.caps().is_some() && !d.busy;
        let accent = t.accent_fg;
        let link = |id: &'static str, text: &'static str, tooltip: &'static str, enabled: bool| {
            div()
                .id(id)
                .flex_none()
                .when(!stacked, |l| l.ml(px(8.0)))
                .text_size(px(12.0))
                .text_color(if enabled { accent } else { with_alpha(t.text, 0.3) })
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
            .child(div().when(stacked, |s| s.w_full()).when(!stacked, |s| s.flex_1().min_w_0().truncate()).text_size(px(12.0)).text_color(summary_color).child(summary))
            .when(none, |r| {
                r.child(link("print-add", "Add a printer…", "Opens Windows Settings", true).on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                    cx.open_url("ms-settings:printers");
                })))
            })
            .when(!none && !matches!(d.printers, Printers::Loading), |r| {
                r.child(link("print-settings", "Printer settings…", "Paper, quality and two-sided printing", link_on).when(link_on, |l| {
                    l.on_click(cx.listener(|this, _: &ClickEvent, w, cx| this.printer_settings(w, cx)))
                }))
            });

        // pages
        let mode = d.mode;
        let pages_row = row().mt(px(8.0)).child(label("Pages")).child(segmented(
            "print-pages",
            &["All", "Current", "Custom"],
            match mode {
                PagesMode::All => 0,
                PagesMode::Current => 1,
                PagesMode::Custom => 2,
            },
            cx,
            Rc::new(|this, i, w, cx| this.set_pages_mode([PagesMode::All, PagesMode::Current, PagesMode::Custom][i], w, cx)),
        ));
        let error = match (&d.range, d.empty_error) {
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
                        .rounded(px(6.0))
                        .bg(with_alpha(t.text, 0.05))
                        .border_1()
                        .border_color(if error.is_some() { t.err } else { t.accent_fg })
                        .text_size(px(13.0))
                        .line_height(px(20.0))
                        .text_color(t.text)
                        .child(div().flex_1().min_w_0().child(self.range_input.clone()))
                        .child(div().flex_none().font_family(NUM_FONT).text_size(px(12.0)).text_color(t.text3).child(format!("of {}", d.count))),
                )
                .children(error.clone().map(|e| div().mt(px(2.0)).when(!stacked, |d| d.h(px(16.0))).text_size(px(12.0)).text_color(t.err).child(e)))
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
            .rounded(px(6.0))
            .bg(with_alpha(t.text, 0.05))
            .border_1()
            .border_color(t.stroke2)
            .on_scroll_wheel(cx.listener(|this, ev: &ScrollWheelEvent, _, cx| {
                let dy = f32::from(ev.delta.pixel_delta(px(LINE)).y);
                if let Some(d) = &mut this.print {
                    d.copies = if dy > 0.0 { (d.copies + 1).min(99) } else if dy < 0.0 { d.copies.saturating_sub(1).max(1) } else { d.copies };
                    cx.notify();
                }
            }))
            .child(self.ghost("print-fewer", t, 28.0, 28.0, copies > 1, false, "Fewer copies".into(),
                |c| icon("minus", 14.0, c).into_any_element(), cx, |this, _, cx| {
                    if let Some(d) = &mut this.print { d.copies = d.copies.saturating_sub(1).max(1); cx.notify(); }
                }))
            .child(div().flex_1().flex().justify_center().font_family(NUM_FONT).text_size(px(13.0)).text_color(t.text).child(copies.to_string()))
            .child(self.ghost("print-more", t, 28.0, 28.0, copies < 99, false, "More copies".into(),
                |c| icon("plus", 14.0, c).into_any_element(), cx, |this, _, cx| {
                    if let Some(d) = &mut this.print { d.copies = (d.copies + 1).min(99); cx.notify(); }
                }));
        let copies_row = row().mt(px(8.0)).child(label("Copies")).child(stepper);

        // colour (colour printers only)
        let color_row = d.caps().filter(|c| c.color_device).map(|_| {
            row().mt(px(8.0)).child(label("Print in")).child(segmented(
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
            ))
        });

        // footer
        let n = d.pages().len();
        let count = match (n, copies) {
            (0, _) => String::new(),
            (1, 1) => "1 page".into(),
            (n, 1) => format!("{n} pages"),
            (1, c) => format!("1 page × {c}"),
            (n, c) => format!("{n} pages × {c}"),
        };
        let enabled = d.can_print() && !self.printing;
        let (btn, btn_hover, btn_pressed) = (t.btn, t.btn_hover, t.btn_pressed);
        let print_btn = div()
            .id("print-go")
            .h(px(32.0))
            .min_w(px(88.0))
            .px(px(20.0))
            .when(stacked, |b| b.min_w_0().px(px(4.0)))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .when(enabled, |b| {
                b.bg(linear_gradient(180., linear_color_stop(lighter(btn, 0.05), 0.), linear_color_stop(btn, 1.)))
                    .border_1()
                    .border_color(with_alpha(lighter(btn, -0.12), 0.9))
                    .text_color(t.btn_text)
                    .shadow(vec![BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(2.), spread_radius: px(0.) }])
                    .hover(move |s| s.bg(linear_gradient(180., linear_color_stop(lighter(btn_hover, 0.05), 0.), linear_color_stop(btn_hover, 1.))))
                    .active(move |s| s.bg(btn_pressed))
                    .tooltip(tip("Print (Enter)", t))
                    .on_click(cx.listener(|this, _: &ClickEvent, w, cx| this.print_go(w, cx)))
            })
            .when(!enabled, |b| b.bg(with_alpha(t.text, 0.08)).text_color(with_alpha(t.text, 0.35)))
            .child("Print");
        let footer = div()
            .flex()
            .when(!stacked, |r| r.h(px(32.0)).items_center())
            .when(stacked, |r| r.flex_col())
            .gap(px(8.0))
            .child(div().when(stacked, |d| d.w_full()).when(!stacked, |d| d.flex_1().min_w_0().truncate()).text_size(px(12.0)).text_color(t.text3).child(count))
            .child(self.ghost("print-cancel", t, 80.0, 32.0, true, false, "Esc".into(),
                |c| div().px(px(12.0)).text_size(px(13.0)).text_color(c).child("Cancel").into_any_element(), cx,
                |this, _, cx| this.close_print(cx)).when(stacked, |b| b.min_w_0()))
            .child(print_btn);

        div()
            .id("print-settings")
            .when(geo.wide, |c| c.w(px(COL_W)).flex_none())
            .when(!geo.wide, |c| c.flex_1().min_w_0())
            .when(geo.compact, |c| c.overflow_y_scroll())
            .h_full()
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
                    .child(row().child(label("Printer")).child(picker))
                    .child(summary_row)
                    .child(pages_row)
                    .children(field)
                    .child(copies_row)
                    .children(color_row),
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
        let (hover, pressed) = (t.hover, t.pressed);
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
            .rounded(px(8.0))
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
                    .rounded(px(4.0))
                    .hover(move |s| s.bg(hover))
                    .active(move |s| s.bg(pressed))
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
    }
}
