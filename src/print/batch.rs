//! A sheet plan shared by the Explorer print dialog, its preview, and the printer.
//! Coordinates are device pixels relative to the hardware-printable rectangle.
use super::{Api, Document};
use crate::pdf::Turn;
use crate::forms::FileStamp;
use crate::photo::{self, PrintImage, Region};
use crate::printers::{Paper, Setup};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
use windows::core::PCWSTR;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    #[default]
    Full,
    Two,
    Four,
    Nine,
    Small,
    Medium,
    Large,
}
impl Layout {
    pub const ALL: [Self; 7] = [
        Self::Full,
        Self::Two,
        Self::Four,
        Self::Nine,
        Self::Small,
        Self::Medium,
        Self::Large,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Full => "Full page",
            Self::Two => "2 per page",
            Self::Four => "4 per page",
            Self::Nine => "9 per page",
            Self::Small => "10 × 15 cm",
            Self::Medium => "13 × 18 cm",
            Self::Large => "20 × 25 cm",
        }
    }
}

#[derive(Clone)]
pub enum Kind {
    Pdf(crate::pdf::PageSizes),
    Photo { size: (u32, u32), turns: u8 },
}
pub struct Source {
    pub path: PathBuf,
    pub kind: Kind,
    stamp: crate::forms::FileStamp,
}
fn stamp(path: &Path) -> Result<crate::forms::FileStamp, String> {
    crate::forms::stamp(path).ok_or_else(|| format!("Windows couldn't read {}.", path.display()))
}
impl Source {
    fn check(&self) -> Result<(), String> {
        if stamp(&self.path)? != self.stamp {
            return Err(format!(
                "{} changed after the preview. Open the print dialog again.",
                self.path.display()
            ));
        }
        Ok(())
    }
    pub fn pdf(&self) -> bool {
        matches!(self.kind, Kind::Pdf(_))
    }
}
fn open_pdf<'a>(api: Option<&'a Api>, path: &Path, expected: FileStamp) -> Result<Document<'a>, String> {
    let api = api.ok_or_else(|| "The PDF engine couldn't be loaded.".to_owned())?;
    let doc = Document::open(api, path, None).map_err(|e| {
        format!(
            "{}: {}",
            path.display(),
            if e == crate::pdf::OpenError::Password {
                "Open this PDF in Skyleaf and enter its password before printing.".into()
            } else {
                e.detail()
            }
        )
    })?;
    if doc.stamp != Some(expected) {
        return Err("The PDF changed. Reopen it before printing.".into());
    }
    if !doc.can_print {
        return Err(format!("{} does not allow printing.", path.display()));
    }
    Ok(doc)
}

pub fn inspect(
    api: Option<&Api>,
    mut turn: Option<&mut Turn>,
    paths: Vec<PathBuf>,
    turns: u8,
    displayed: Option<FileStamp>,
) -> Result<Arc<Vec<Source>>, String> {
    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        if let Some(turn) = &mut turn { turn.without(|| ()); }
        let before = stamp(&path)?;
        if displayed.is_some_and(|expected| before != expected) {
            return Err("The photo on disk changed. Reopen it before printing.".into());
        }
        let kind = if photo::is_photo(&path) {
            Kind::Photo {
                size: PrintImage::open(&path, before).map(|image| image.size())
                    .map_err(|e| format!("{}: {e}", path.display()))?,
                turns,
            }
        } else {
            Kind::Pdf(open_pdf(api, &path, before)?.pages.clone())
        };
        let file = Source {
            path,
            kind,
            stamp: before,
        };
        file.check()?;
        files.push(file);
    }
    if files.is_empty() {
        return Err("No files were selected.".into());
    }
    Ok(Arc::new(files))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}
fn frames(layout: Layout, paper: Paper) -> Result<Vec<Rect>, String> {
    let (_, _, w, h) = paper.printable;
    let mm = |n: f64, d: i32| (n * f64::from(d) / 25.4).round() as i32;
    let (gx, gy) = (mm(3., paper.dpi.0), mm(3., paper.dpi.1));
    let grid = |cols: i32, rows: i32, sw: i32, sh: i32| {
        let tw = cols * sw + (cols - 1) * gx;
        let th = rows * sh + (rows - 1) * gy;
        (0..rows)
            .flat_map(move |r| {
                (0..cols).map(move |c| Rect {
                    x: (w - tw) / 2 + c * (sw + gx),
                    y: (h - th) / 2 + r * (sh + gy),
                    w: sw,
                    h: sh,
                })
            })
            .collect()
    };
    if let Some((a, b)) = match layout {
        Layout::Small => Some((100., 150.)),
        Layout::Medium => Some((130., 180.)),
        Layout::Large => Some((200., 250.)),
        _ => None,
    } {
        let mut best = None;
        for (width, height) in [(a, b), (b, a)] {
            let (sw, sh) = (
                mm(width, paper.dpi.0).max(1),
                mm(height, paper.dpi.1).max(1),
            );
            let cols = (i64::from(w) + i64::from(gx)) / (i64::from(sw) + i64::from(gx));
            let rows = (i64::from(h) + i64::from(gy)) / (i64::from(sh) + i64::from(gy));
            let n = cols.saturating_mul(rows);
            if n > 256 {
                return Err("This paper is too large for this photo layout.".into());
            }
            if n > 0 && best.is_none_or(|(old, _, _, _, _)| n > old) {
                best = Some((n, cols as i32, rows as i32, sw, sh))
            }
        }
        return best
            .map(|(_, c, r, sw, sh)| grid(c, r, sw, sh))
            .ok_or_else(|| {
                format!(
                    "{} won't fit in this printer's printable area. Choose a larger paper size.",
                    layout.label()
                )
            });
    }
    let landscape = f64::from(w) / f64::from(paper.dpi.0) > f64::from(h) / f64::from(paper.dpi.1);
    let (c, r) = match layout {
        Layout::Two if landscape => (2, 1),
        Layout::Two => (1, 2),
        Layout::Four => (2, 2),
        Layout::Nine => (3, 3),
        _ => (1, 1),
    };
    let (sw, sh) = ((w - (c - 1) * gx) / c, (h - (r - 1) * gy) / r);
    if sw <= 0 || sh <= 0 {
        return Err("The printer's printable area is too small for this layout.".into());
    }
    Ok(grid(c, r, sw, sh))
}

struct Run {
    start: usize,
    end: usize,
    file: usize,
    count: usize,
}
pub struct Plan {
    pub files: Arc<Vec<Source>>,
    pub paper: Paper,
    pub layout: Layout,
    pub crop: bool,
    /// The orientation chosen for every sheet (None: each sheet its own way).
    pub orient: Option<bool>,
    pub copies: u32,
    slots: Vec<Rect>,
    runs: Vec<Run>,
    pub sheets: usize,
}
#[derive(Clone, Copy)]
struct Picture {
    file: usize,
    dest: Rect,
    region: Region,
    turns: u8,
    ppi: f64,
}
enum Sheet {
    Pdf(usize, usize, Rect, i32),
    Photos(Vec<Picture>),
}
impl Plan {
    pub fn new(
        files: Arc<Vec<Source>>,
        paper: Paper,
        layout: Layout,
        crop: bool,
        copies: u32,
    ) -> Result<Self, String> {
        let slots = frames(layout, paper)?;
        let mut runs = vec![];
        let mut sheets = 0usize;
        let mut i = 0;
        let copies = copies.max(1);
        while i < files.len() {
            let first = i;
            i += 1;
            let n = match &files[first].kind {
                Kind::Pdf(pages) => pages.len().checked_mul(copies as usize),
                Kind::Photo { .. } => {
                    while i < files.len() && !files[i].pdf() {
                        i += 1
                    }
                    (i - first)
                        .checked_mul(copies as usize)
                        .map(|n| n.div_ceil(slots.len()))
                }
            }
            .ok_or_else(|| "Too many sheets in this job.".to_string())?;
            let end = sheets
                .checked_add(n)
                .filter(|n| *n <= u32::MAX as usize)
                .ok_or_else(|| "Too many sheets in this job.".to_string())?;
            runs.push(Run {
                start: sheets,
                end,
                file: first,
                count: i - first,
            });
            sheets = end;
        }
        Ok(Self {
            files,
            paper,
            layout,
            crop,
            orient: None,
            copies,
            slots,
            runs,
            sheets,
        })
    }
    /// Whether sheet `n` goes on a landscape sheet: a PDF page its own way, a photo alone on a
    /// full page its own way; several photos to a sheet keep the printer's orientation.
    pub fn landscape_for(&self, n: usize) -> bool {
        if let Some(o) = self.orient {
            return o;
        }
        let base = self.paper.landscape();
        let Some(run) = self.runs.get(self.runs.partition_point(|r| r.end <= n)) else { return base };
        let local = n - run.start;
        match &self.files[run.file].kind {
            Kind::Pdf(pages) => {
                let pt = pages[local % pages.len()];
                pt.0 > pt.1
            }
            Kind::Photo { .. } if self.layout == Layout::Full && self.slots.len() == 1 => {
                let index = local / self.copies as usize;
                match self.files.get(run.file + index).map(|f| &f.kind) {
                    Some(Kind::Photo { size, turns }) => {
                        let (w, h) = if turns % 2 == 0 { *size } else { (size.1, size.0) };
                        if w == h { base } else { w > h }
                    }
                    _ => base,
                }
            }
            _ => base,
        }
    }

    /// Whether sheet `n` begins a copy or a file, so it belongs on the front of the paper.
    fn starts_anew(&self, n: usize) -> bool {
        let Some(run) = self.runs.get(self.runs.partition_point(|r| r.end <= n)) else { return false };
        match &self.files[run.file].kind {
            Kind::Pdf(pages) => (n - run.start).is_multiple_of(pages.len()),
            Kind::Photo { .. } => n == run.start,
        }
    }

    /// The sheet `n` is laid out on: the printer's paper, turned its way.
    pub fn paper_for(&self, n: usize) -> Paper {
        self.paper.oriented(self.landscape_for(n))
    }

    fn sheet(&self, n: usize) -> Option<Sheet> {
        self.sheet_on(n, self.paper_for(n))
    }

    /// Sheet `n` laid out on `paper` (the printer's own measure of it while printing).
    fn sheet_on(&self, n: usize, paper: Paper) -> Option<Sheet> {
        let run = self.runs.get(self.runs.partition_point(|r| r.end <= n))?;
        let local = n - run.start;
        match &self.files[run.file].kind {
            Kind::Pdf(pages) => {
                let page = local % pages.len();
                let (_, _, w, h) = paper.printable;
                let (x, y, w, h, rot) = super::place(pages[page], (w, h), paper.dpi);
                Some(Sheet::Pdf(run.file, page, Rect { x, y, w, h }, rot))
            }
            Kind::Photo { .. } => {
                let turned;
                let slots = if paper == self.paper {
                    &self.slots
                } else {
                    turned = frames(self.layout, paper).ok()?;
                    &turned
                };
                // Respect the preview's page breaks if ResetDC reports new
                // margins. Extra slots would duplicate the next sheet, fewer
                // could silently drop pictures in the middle of the job.
                let first = local * self.slots.len();
                let count = (run.count * self.copies as usize - first).min(self.slots.len());
                let slots = slots.get(..count)?;
                let mut out = Vec::with_capacity(count);
                for (j, &slot) in slots.iter().enumerate() {
                    let index = (first + j) / self.copies as usize;
                    let file = run.file + index;
                    let Kind::Photo { size, turns } = self.files[file].kind else {
                        return None;
                    };
                    out.push(picture(file, size, turns, slot, paper.dpi, self.crop));
                }
                Some(Sheet::Photos(out))
            }
        }
    }
    pub fn needs_pdf(&self) -> bool {
        self.files.iter().any(Source::pdf)
    }
    pub fn low_ppi(&self, n: usize) -> Option<u32> {
        match self.sheet(n)? {
            Sheet::Photos(p) => p
                .iter()
                .map(|p| p.ppi.round() as u32)
                .min()
                .filter(|n| *n < 150),
            _ => None,
        }
    }
}

fn picture(
    file: usize,
    size: (u32, u32),
    turns: u8,
    slot: Rect,
    dpi: (i32, i32),
    crop: bool,
) -> Picture {
    let (mut sw, mut sh) = if turns.is_multiple_of(2) {
        size
    } else {
        (size.1, size.0)
    };
    let (fw, fh) = (
        f64::from(slot.w) / f64::from(dpi.0),
        f64::from(slot.h) / f64::from(dpi.1),
    );
    let auto = (sw > sh) != (fw > fh) && sw != sh && (fw - fh).abs() > 0.001;
    if auto {
        std::mem::swap(&mut sw, &mut sh)
    }
    let turns = (turns + u8::from(auto)) % 4;
    let ratio = fw / fh;
    let (mut rw, mut rh) = (sw, sh);
    if crop {
        if f64::from(sw) / f64::from(sh) > ratio {
            rw = (f64::from(sh) * ratio).round().clamp(1., f64::from(sw)) as u32
        } else {
            rh = (f64::from(sw) / ratio).round().clamp(1., f64::from(sh)) as u32
        }
    }
    let region = Region {
        x: (sw - rw) / 2,
        y: (sh - rh) / 2,
        width: rw,
        height: rh,
    };
    let k = (fw / f64::from(rw)).min(fh / f64::from(rh));
    let dest = if crop {
        slot
    } else {
        let w = (f64::from(rw) * k * f64::from(dpi.0))
            .round()
            .clamp(1., f64::from(slot.w)) as i32;
        let h = (f64::from(rh) * k * f64::from(dpi.1))
            .round()
            .clamp(1., f64::from(slot.h)) as i32;
        Rect {
            x: slot.x + (slot.w - w) / 2,
            y: slot.y + (slot.h - h) / 2,
            w,
            h,
        }
    };
    Picture {
        file,
        dest,
        region,
        turns,
        ppi: 1. / k,
    }
}

/// Copies of a photo occupy consecutive slots on the same sheet.
fn with_photos(items: Vec<Picture>, files: &[Source], mut draw: impl FnMut(&PrintImage<'_>, Picture) -> Result<(), String>) -> Result<(), String> {
    let mut items = items.into_iter().peekable();
    while let Some(p) = items.next() {
        let f = &files[p.file];
        let image = PrintImage::open(&f.path, f.stamp)?;
        draw(&image, p)?;
        while let Some(copy) = items.next_if(|next| next.file == p.file) {
            draw(&image, copy)?;
        }
    }
    Ok(())
}

fn raster(
    image: &PrintImage<'_>,
    r: Region,
    turns: u8,
    target: (i32, i32),
    gray: bool,
) -> Result<(u32, u32, Vec<u8>), String> {
    // Printer X and Y DPI may differ. Supply sufficient source samples for both axes.
    let k = (f64::from(target.0) / f64::from(r.width))
        .max(f64::from(target.1) / f64::from(r.height))
        .min(1.);
    let bound = (
        (f64::from(r.width) * k).ceil().max(1.) as u32,
        (f64::from(r.height) * k).ceil().max(1.) as u32,
    );
    let (w, h, mut bytes) = image.region(turns, r, bound)?;
    super::white_pixels(&mut bytes, gray);
    Ok((w, h, bytes))
}
pub fn preview(
    api: Option<&Api>,
    plan: &Plan,
    n: usize,
    w: u32,
    h: u32,
    gray: bool,
) -> Result<Vec<u8>, String> {
    if w == 0 || h == 0 || w > 3200 || h > 3200 {
        return Err("Invalid preview size.".into());
    }
    let mut canvas = image::RgbaImage::from_pixel(w, h, image::Rgba([255; 4]));
    let paper = plan.paper_for(n);
    let rect = |r: Rect| {
        let x = |v: i32| (f64::from(v) * f64::from(w) / f64::from(paper.size.0)).round() as i64;
        let y = |v: i32| (f64::from(v) * f64::from(h) / f64::from(paper.size.1)).round() as i64;
        let (a, b) = (paper.printable.0 + r.x, paper.printable.1 + r.y);
        (
            x(a),
            y(b),
            (x(a + r.w) - x(a)).max(1) as u32,
            (y(b + r.h) - y(b)).max(1) as u32,
        )
    };
    let mut paste = |r: Rect, im: image::RgbaImage| {
        let (x, y, w, h) = rect(r);
        let im = if im.dimensions() == (w, h) {
            im
        } else {
            image::imageops::resize(&im, w, h, image::imageops::FilterType::Triangle)
        };
        image::imageops::replace(&mut canvas, &im, x, y);
    };
    match plan.sheet(n).ok_or("This sheet is unavailable.")? {
        Sheet::Pdf(f, page, r, turn) => {
            let file = &plan.files[f];
            file.check()?;
            let mut doc = open_pdf(api, &file.path, file.stamp)?;
            let (_, _, dw, dh) = rect(r);
            let bytes = doc
                .printable()
                .and_then(|d| d.render_page(page as u32, dw as i32, dh as i32, turn, gray))
                .ok_or("Couldn't preview this PDF page.")?;
            paste(
                r,
                image::RgbaImage::from_raw(dw, dh, bytes).ok_or("Invalid PDF preview.")?,
            );
        }
        Sheet::Photos(items) => {
            with_photos(items, &plan.files, |image, p| {
                let (_, _, dw, dh) = rect(p.dest);
                let (iw, ih, bytes) =
                    raster(image, p.region, p.turns, (dw as i32, dh as i32), gray)?;
                paste(
                    p.dest,
                    image::RgbaImage::from_raw(iw, ih, bytes).ok_or("Invalid photo preview.")?,
                );
                Ok(())
            })?;
        }
    }
    Ok(canvas.into_raw())
}

struct Spool {
    dc: HDC,
    active: bool,
}
impl Drop for Spool {
    fn drop(&mut self) {
        unsafe {
            if self.active {
                AbortDoc(self.dc);
            }
            let _ = DeleteDC(self.dc);
        }
    }
}
fn draw_photo(dc: HDC, image: &PrintImage<'_>, p: Picture, gray: bool, cancel: &std::sync::atomic::AtomicBool) -> Result<(), String> {
    let r = p.region;
    let dest = p.dest;
    let k = (f64::from(dest.w) / f64::from(r.width))
        .max(f64::from(dest.h) / f64::from(r.height))
        .min(1.);
    let output_w = (f64::from(r.width) * k).ceil().max(1.);
    let rows = ((16. * 1024. * 1024.) / (output_w * k))
        .floor()
        .clamp(1., f64::from(r.height)) as u32;
    let edge = |v: u32| (f64::from(v) * f64::from(dest.h) / f64::from(r.height)).round() as i32;
    for start in (0..r.height).step_by(rows as usize) {
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Err("Printing was cancelled.".into());
        }
        let end = start.saturating_add(rows).min(r.height);
        let top = edge(start);
        let dh = edge(end) - top;
        if dh <= 0 {
            continue;
        }
        let band = Region {
            y: r.y + start,
            height: end - start,
            ..r
        };
        let (w, h, bytes) = raster(image, band, p.turns, (dest.w, dh), gray)?;
        let bitmap = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            SetStretchBltMode(dc, HALFTONE);
            let _ = SetBrushOrgEx(dc, 0, 0, None);
            if StretchDIBits(
                dc,
                dest.x,
                dest.y + top,
                dest.w,
                dh,
                0,
                0,
                w as i32,
                h as i32,
                Some(bytes.as_ptr().cast()),
                &bitmap,
                DIB_RGB_COLORS,
                SRCCOPY,
            ) <= 0
            {
                return Err("The photo couldn't be printed.".into());
            }
        }
    }
    Ok(())
}

/// Prints the plan and says how many sheets that took. The other windows get PDFium between
/// sheets, and while the printer asks where to put its file.
pub fn spool(
    api: Option<&Api>,
    mut turn: Option<&mut Turn>,
    plan: &Plan,
    setup: &Setup,
    color: bool,
    output: Option<&Path>,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<usize, String> {
    use std::os::windows::ffi::OsStrExt;
    for f in &*plan.files {
        f.check()?
    }
    let dc = setup.dc(color).ok_or("The printer could not be reached.")?;
    let mut spool = Spool {
        dc: HDC(dc as *mut _),
        active: false,
    };
    // The real printable rectangle is measured on every sheet below.
    // Replanning here would also discard an explicit orientation choice.
    let title = if plan.files.len() == 1 {
        plan.files[0]
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    } else {
        format!("Skyleaf – {} files", plan.files.len())
    };
    let name: Vec<_> = title.encode_utf16().chain(Some(0)).collect();
    let out = output.map(|p| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    });
    let info = DOCINFOW {
        cbSize: size_of::<DOCINFOW>() as i32,
        lpszDocName: PCWSTR(name.as_ptr()),
        lpszOutput: out.as_ref().map_or(PCWSTR::null(), |p| PCWSTR(p.as_ptr())),
        ..Default::default()
    };
    let start = || unsafe { StartDocW(spool.dc, &info) };
    if match &mut turn { Some(turn) => turn.without(start), None => start() } <= 0 {
        return Err("The print job was cancelled or the printer didn't accept it.".into());
    }
    spool.active = true;
    let mut pdf: Option<(usize, Document<'_>)> = None;
    let two_sided = setup.two_sided();
    let mut back = false;
    for number in 0..plan.sheets {
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Err("Printing was cancelled.".into());
        }
        if let Some(turn) = &mut turn { turn.without(|| ()); }
        if back && plan.starts_anew(number) {
            if !super::empty_side(spool.dc) {
                return Err("The printer couldn't start a page.".into());
            }
            back = false;
        }
        back = two_sided && !back;
        // the printer's sheet turned this sheet's way (between pages), measured as it now is
        let want = plan.landscape_for(number);
        let mut on = Paper::from_dc(spool.dc).ok_or("The printer returned an invalid printable area.")?;
        if on.landscape() != want && setup.reset_dc(spool.dc.0 as isize, color, want) {
            on = Paper::from_dc(spool.dc).ok_or("The printer returned an invalid printable area.")?;
        }
        let sheet = plan.sheet_on(number, on)
            .ok_or("The printable area changed. Check the paper size and preview again.")?;
        if unsafe { StartPage(spool.dc) } <= 0 {
            return Err("The printer couldn't start a page.".into());
        }
        match sheet {
            Sheet::Pdf(f, page, r, turn) => {
                if pdf.as_ref().is_none_or(|(i, _)| *i != f) {
                    drop(pdf.take());
                    let file = &plan.files[f];
                    file.check()?;
                    pdf = Some((f, open_pdf(api, &file.path, file.stamp)?));
                }
                let doc = &mut pdf.as_mut().unwrap().1;
                if !doc
                    .printable()
                    .is_some_and(|d| {
                        d.render_to_dc(
                            page as u32,
                            spool.dc.0,
                            (r.x, r.y, r.w, r.h),
                            turn,
                            !color,
                        )
                    })
                {
                    return Err(format!(
                        "Page {} of {} couldn't be printed.",
                        page + 1,
                        plan.files[f].path.display()
                    ));
                }
            }
            Sheet::Photos(items) => {
                pdf = None;
                with_photos(items, &plan.files, |image, p| draw_photo(spool.dc, image, p, !color, cancel))?;
            }
        }
        if unsafe { EndPage(spool.dc) } <= 0 {
            return Err(format!("The printer didn't finish sheet {}.", number + 1));
        }
    }
    if cancel.load(std::sync::atomic::Ordering::Acquire) {
        return Err("Printing was cancelled.".into());
    }
    if unsafe { EndDoc(spool.dc) } <= 0 {
        return Err("The printer didn't finish the job.".into());
    }
    spool.active = false;
    Ok(plan.sheets)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paper() -> Paper {
        Paper {
            size: (2100, 2970),
            printable: (50, 85, 2000, 2800),
            dpi: (254, 254),
        }
    }

    #[test]
    fn physical_frames_and_anisotropic_resolution() {
        let sheet = paper();
        let frames_small = frames(Layout::Small, sheet).unwrap();
        assert_eq!(
            frames_small,
            [
                Rect {
                    x: 250,
                    y: 385,
                    w: 1500,
                    h: 1000
                },
                Rect {
                    x: 250,
                    y: 1415,
                    w: 1500,
                    h: 1000
                }
            ]
        );
        let small_paper = Paper {
            printable: (0, 0, 900, 900),
            ..sheet
        };
        assert!(frames(Layout::Large, small_paper).is_err());
        for (layout, count) in [
            (Layout::Full, 1),
            (Layout::Two, 2),
            (Layout::Four, 4),
            (Layout::Nine, 9),
        ] {
            let cells = frames(layout, sheet).unwrap();
            assert_eq!(cells.len(), count);
            assert!(
                cells
                    .iter()
                    .all(|r| r.x >= 0 && r.y >= 0 && r.x + r.w <= 2000 && r.y + r.h <= 2800)
            );
        }
        let cell = Rect {
            x: 0,
            y: 0,
            w: 3000,
            h: 600,
        };
        let fitted = picture(0, (1000, 2000), 0, cell, (600, 300), false);
        assert_eq!(
            fitted.dest,
            Rect {
                x: 300,
                y: 0,
                w: 2400,
                h: 600
            }
        );
        assert_eq!(fitted.turns, 1);
        let cropped = picture(0, (1000, 2000), 0, cell, (600, 300), true);
        assert_eq!(cropped.dest, cell);
        assert_eq!(
            cropped.region,
            Region {
                x: 0,
                y: 100,
                width: 2000,
                height: 800
            }
        );
        assert!(picture(0, (30, 20), 0, cell, (600, 300), false).ppi < 150.);
    }

    #[test]
    fn driver_margin_changes_never_duplicate_or_skip_photos() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let stamp = stamp(&path).unwrap();
        let files = Arc::new((0..5).map(|_| Source {
            path: path.clone(),
            kind: Kind::Photo { size: (600, 400), turns: 0 },
            stamp,
        }).collect());
        let mut plan = Plan::new(files, paper(), Layout::Small, false, 1).unwrap();
        assert_eq!(plan.sheets, 3);
        plan.orient = Some(true);
        let wider = Paper { size: (3300, 3400), printable: (20, 30, 3200, 3300), ..paper() };
        let smaller = Paper { size: (1600, 1200), printable: (0, 0, 1600, 1200), ..paper() };
        let mut seen = Vec::new();
        for i in 0..plan.sheets {
            assert!(plan.landscape_for(i));
            let Some(Sheet::Photos(items)) = plan.sheet_on(i, wider) else { panic!() };
            seen.extend(items.iter().map(|p| p.file));
        }
        assert_eq!(seen, [0, 1, 2, 3, 4]);
        assert!(plan.sheet_on(0, smaller).is_none());
        assert!(plan.sheet_on(2, smaller).is_some());
    }

    #[test]
    fn documents_break_photo_runs_and_preserve_page_and_copy_order() {
        let known = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let make = |kind| Source {
            path: known.clone(),
            kind,
            stamp: stamp(&known).unwrap(),
        };
        let photo = || {
            make(Kind::Photo {
                size: (60, 40),
                turns: 0,
            })
        };
        let pdf = |pages| make(Kind::Pdf(Arc::new(vec![(72., 144.); pages])));
        let files = Arc::new(vec![photo(), photo(), pdf(2), photo(), pdf(1)]);
        let plan = Plan::new(files, paper(), Layout::Four, false, 2).unwrap();
        assert_eq!(plan.sheets, 8);
        let photos = |n| match plan.sheet(n).unwrap() {
            Sheet::Photos(photos) => photos.iter().map(|p| p.file).collect::<Vec<_>>(),
            _ => panic!("expected photos"),
        };
        assert_eq!(photos(0), [0, 0, 1, 1]);
        assert_eq!(photos(5), [3, 3]);
        // each copy of the first PDF, then each file, begins on a sheet of its own
        assert_eq!((0..8).map(|n| plan.starts_anew(n)).collect::<Vec<_>>(), [true, true, false, true, false, true, true, true]);
        for (n, f, p) in [
            (1, 2, 0),
            (2, 2, 1),
            (3, 2, 0),
            (4, 2, 1),
            (6, 4, 0),
            (7, 4, 0),
        ] {
            assert!(matches!(plan.sheet(n),Some(Sheet::Pdf(file,page,_,_)) if file==f && page==p));
        }
        assert!(plan.sheet(8).is_none());
    }

    /// Dedicated synthetic inputs, with explicit output filenames for the Windows virtual printer.
    #[test]
    #[ignore = "requires Microsoft Print to PDF and SKYLEAF_BATCH_INPUT/OUTPUT_DIR"]
    fn landscape_pages_print_on_landscape_sheets() {
        // SKYLEAF_ORIENT_INPUT: a PDF whose first page is landscape and second portrait
        let input = PathBuf::from(std::env::var_os("SKYLEAF_ORIENT_INPUT").unwrap());
        let output = PathBuf::from(std::env::var_os("SKYLEAF_BATCH_OUTPUT_DIR").unwrap()).join("orient.pdf");
        let _one = crate::pdf::tests::PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium")).unwrap();
        let setup = Setup::load("Microsoft Print to PDF").unwrap();
        let paper = setup.paper().unwrap().oriented(false);
        let files = inspect(Some(&api), None, vec![input], 0, None).unwrap();
        let plan = Plan::new(files, paper, Layout::Full, false, 1).unwrap();
        assert!(plan.landscape_for(0) && !plan.landscape_for(1));
        assert!(plan.paper_for(0).landscape() && !plan.paper_for(1).landscape());
        assert_eq!(spool(Some(&api), None, &plan, &setup, true, Some(&output), &false.into()).unwrap(), 2);
        let doc = crate::pdf::Document::open(&api, &output, None).unwrap();
        assert!(doc.pages[0].0 > doc.pages[0].1, "first sheet landscape: {:?}", doc.pages[0]);
        assert!(doc.pages[1].0 < doc.pages[1].1, "second sheet portrait: {:?}", doc.pages[1]);
    }

    #[test]
    #[ignore = "requires Microsoft Print to PDF and SKYLEAF_BATCH_INPUT/OUTPUT_DIR"]
    fn mixed_selection_to_microsoft_pdf() {
        let input = PathBuf::from(std::env::var_os("SKYLEAF_BATCH_INPUT").unwrap());
        let output = PathBuf::from(std::env::var_os("SKYLEAF_BATCH_OUTPUT_DIR").unwrap());
        let names = [
            "01-red.png",
            "02-green.jpg",
            "03-vector.pdf",
            "04-blue.png",
            "05-last.pdf",
        ];
        let _one = crate::pdf::tests::PDFIUM
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium")).unwrap();
        let setup = Setup::load("Microsoft Print to PDF").unwrap();
        let paper = setup.paper().unwrap();
        let run = |name: &str, files: Arc<Vec<Source>>, layout, crop, copies, gray| {
            let plan = Plan::new(files, paper, layout, crop, copies).unwrap();
            let destination = output.join(name).with_extension("pdf");
            assert!(!destination.exists());
            let bytes = preview(Some(&api), &plan, 0, 240, 340, gray).unwrap();
            assert_eq!(bytes.len(), 240 * 340 * 4);
            let preview_path = output.join(format!("{name}-preview.bgra"));
            assert!(!preview_path.exists());
            std::fs::write(preview_path, bytes).unwrap();
            assert_eq!(
                spool(
                    Some(&api), None,
                    &plan,
                    &setup,
                    !gray,
                    Some(&destination),
                    &false.into()
                )
                .unwrap(),
                plan.sheets
            );
            plan.sheets
        };
        let files = inspect(Some(&api), None, names.iter().map(|n| input.join(n)).collect(), 0, None).unwrap();
        assert_eq!(run("mixed", files, Layout::Four, false, 2, false), 8);
        let images = inspect(
            None,
            None,
            [names[0], names[1], names[3]]
                .iter()
                .map(|n| input.join(n))
                .collect(),
            0,
            None,
        )
        .unwrap();
        for (name, layout, crop, gray) in [
            ("full", Layout::Full, false, false),
            ("two", Layout::Two, false, false),
            ("four", Layout::Four, false, false),
            ("nine", Layout::Nine, true, false),
            ("10x15", Layout::Small, true, false),
            ("13x18", Layout::Medium, false, false),
            ("20x25", Layout::Large, true, false),
            ("gray", Layout::Full, false, true),
        ] {
            let pages = run(name, images.clone(), layout, crop, 1, gray);
            assert!((1..=3).contains(&pages));
        }
    }
}
