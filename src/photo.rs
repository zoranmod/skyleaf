//! Image work is separate from PDFium. The photo threads start with the first photo.
#[cfg(test)]
mod tests;
mod wic;

use crate::forms::{FileStamp, file_stamp, stamp};
use gpui::RenderImage;
use std::{
    cmp::Ordering,
    collections::{HashMap, VecDeque},
    fs,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock},
    thread,

};
use windows::{
    Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    core::{s, w},
};

pub fn is_photo(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["jpg", "jpeg", "jfif", "jpe", "png", "gif", "bmp", "dib", "tif", "tiff", "webp", "ico", "heic", "heif", "avif"]
            .iter()
            .any(|ext| e.eq_ignore_ascii_case(ext))
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}
impl Region {
    fn fits(self, (w, h): (u32, u32)) -> bool {
        self.width > 0
            && self.height > 0
            && self.x.checked_add(self.width).is_some_and(|r| r <= w)
            && self.y.checked_add(self.height).is_some_and(|b| b <= h)
    }
}
pub enum Msg {
    /// The photo at about the window's size. With `whole`, `Whole` (or `NoWhole`) follows.
    Opened { id: u64, path: PathBuf, stamp: Option<FileStamp>, size: (u32, u32), image: Arc<RenderImage>, whole: bool },
    /// Every pixel of the photo, as shown (a `RenderImage::photo`: the GPU keeps it with smaller
    /// copies of itself, so it is sharp at any zoom without asking again).
    Whole { id: u64, path: PathBuf, image: Arc<RenderImage> },
    /// The whole photo will not come (it couldn't be read, or there is no memory for it).
    NoWhole { id: u64, path: PathBuf },
    Folder { id: u64, path: PathBuf, paths: Arc<Vec<PathBuf>>, index: usize },
    Detail { id: u64, path: PathBuf, region: Region, image: Arc<RenderImage> },
    Thumb { id: u64, path: PathBuf, image: Arc<RenderImage> },
    Failed { id: u64, path: PathBuf, stamp: Option<FileStamp>, message: String },
    ThumbFailed { id: u64, path: PathBuf },
}

struct Pixels {
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}
impl Pixels {
    fn image(self) -> Arc<RenderImage> {
        Arc::new(self.render())
    }
    fn render(self) -> RenderImage {
        let image = image::RgbaImage::from_raw(self.width, self.height, self.bytes).expect("WIC output size");
        RenderImage::new(smallvec::smallvec![image::Frame::new(image)])
    }
    /// The picture as the camera stored it, turned and mirrored the way it is shown. None when
    /// there is no memory for it, or `current` says the photo has gone meanwhile.
    fn oriented(self, orientation: wic::Orientation, current: impl Fn() -> bool) -> Option<Pixels> {
        if orientation == wic::Orientation::exif(1) {
            return Some(self);
        }
        let raw = (self.width, self.height);
        let (w, h) = orientation.size(raw);
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(w as usize * h as usize * 4).ok()?;
        for y in 0..h {
            if y % 256 == 0 && !current() {
                return None;
            }
            // (a shown row is a stored row or column, read forwards or backwards)
            let (x0, y0) = orientation.source_pixel(0, y, raw);
            let (x1, y1) = orientation.source_pixel(w - 1, y, raw);
            let at = |x: u32, y: u32| (y as usize * raw.0 as usize + x as usize) as isize * 4;
            let step = if w > 1 { (at(x1, y1) - at(x0, y0)) / (w as isize - 1) } else { 0 };
            let mut i = at(x0, y0);
            if step == 4 {
                bytes.extend_from_slice(&self.bytes[i as usize..i as usize + w as usize * 4]);
                continue;
            }
            for _ in 0..w {
                bytes.extend_from_slice(&self.bytes[i as usize..i as usize + 4]);
                i += step;
            }
        }
        Some(Pixels { width: w, height: h, bytes })
    }
}

/// Straight-alpha BGRA for clipboard or printing. Call on a background thread.
/// The optional bound and clockwise turns apply in displayed (EXIF-corrected) space.
pub fn decode_bgra(path: &Path, quarter_turns: u8, max_size: Option<(u32, u32)>) -> Result<(u32, u32, Vec<u8>), String> {
    decode_print_region(path, quarter_turns, None, max_size)
}

pub(crate) fn print_dimensions(path: &Path) -> Result<(u32, u32), String> {
    (|| {
        let codec = wic::Codec::new()?;
        Ok(codec.open(path)?.size())
    })()
    .map_err(|e| wic::message(path, e))
}

pub(crate) fn decode_print_region(
    path: &Path,
    quarter_turns: u8,
    region: Option<Region>,
    max_size: Option<(u32, u32)>,
) -> Result<(u32, u32, Vec<u8>), String> {
    let run = || {
        let codec = wic::Codec::new()?;
        let frame = codec.open(path)?;
        codec.decode(&frame, region, max_size, quarter_turns)
    };
    let p = run().map_err(|e| wic::message(path, e))?;
    Ok((p.width, p.height, p.bytes))
}

fn wide_name(path: &Path) -> Vec<u16> {
    path.file_name().unwrap_or_default().encode_wide().chain(Some(0)).collect()
}
fn explorer_order(a: &[u16], b: &[u16]) -> Ordering {
    type Compare = unsafe extern "system" fn(*const u16, *const u16) -> i32;
    // A PDF-only process need not load the Explorer sorter. Hold its module for the
    // lifetime of the cached function, and resolve it only from the system directory.
    static COMPARE: OnceLock<Option<Compare>> = OnceLock::new();
    let compare = COMPARE.get_or_init(|| unsafe {
        let module = LoadLibraryExW(w!("shlwapi.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let proc = GetProcAddress(module, s!("StrCmpLogicalW"))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, Compare>(proc))
    });
    compare.map_or_else(|| a.cmp(b), |cmp| unsafe { cmp(a.as_ptr(), b.as_ptr()) }.cmp(&0))
}
fn natural(a: &[u16], b: &[u16]) -> Ordering {
    explorer_order(a, b).then_with(|| a.cmp(b))
}
/// Explorer orders a print selection by display name, including numeric parts of the name.
pub(crate) fn sort_print_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut names: Vec<_> = paths.into_iter().map(|p| (wide_name(&p), p)).collect();
    names.sort_by(|a, b| natural(&a.0, &b.0));
    names.into_iter().map(|(_, p)| p).collect()
}
fn folder(path: &Path) -> (Arc<Vec<PathBuf>>, usize) {
    let directory = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let mut entries = Vec::new();
    if let Ok(read) = fs::read_dir(directory) {
        for e in read.flatten() {
            let p = e.path();
            if is_photo(&p) && e.file_type().is_ok_and(|t| t.is_file() || (t.is_symlink() && p.is_file())) {
                entries.push((wide_name(&p), p));
            }
        }
    }
    let name = wide_name(path);
    // Prefer the exact spelling. Explorer can also open a differently cased spelling.
    let found = entries.iter().position(|(k, _)| *k == name).or_else(|| entries.iter().position(|(k, _)| explorer_order(k, &name).is_eq()));
    if let Some(i) = found {
        entries[i].1 = path.to_owned();
    } else {
        entries.push((name, path.to_owned()));
    }
    entries.sort_unstable_by(|a, b| natural(&a.0, &b.0));
    let paths: Vec<_> = entries.into_iter().map(|(_, p)| p).collect();
    let ix = paths.iter().position(|p| p == path).unwrap_or(0);
    (Arc::new(paths), ix)
}

#[derive(Clone)]
struct Job {
    id: u64,
    epoch: u64,
    path: PathBuf,
    viewport: (u32, u32),
}
#[derive(Clone)]
struct Preview {
    path: PathBuf,
    stamp: FileStamp,
    size: (u32, u32),
    pixels: (u32, u32),
    image: Arc<RenderImage>,
}
const PREVIEW_BUDGET: usize = 64 * 1024 * 1024;
/// The largest photo handed to the GPU whole (bytes of its pixels; its smaller copies add a
/// third there). A larger one is shown from its preview and sharp parts read as needed.
const WHOLE_BUDGET: u64 = 224 * 1024 * 1024;
/// The longest side a Direct3D 11 texture takes.
const WHOLE_SIDE: u32 = 16_384;
fn display_bounds(view: (u32, u32)) -> (u32, u32) {
    wic::fit((view.0.max(1), view.1.max(1)), (5120, 5120))
}
/// Whether a photo this size can go to the GPU whole.
fn whole_fits((w, h): (u32, u32)) -> bool {
    w.max(h) <= WHOLE_SIDE && u64::from(w) * u64::from(h) <= WHOLE_BUDGET / 4
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct DetailRequest {
    region: Region,
    max_size: Option<(u32, u32)>,
}
enum Foreground {
    Open(Job),
    Detail(Job, DetailRequest),
}
enum Background {
    Folder(Job),
    Thumb(Job, PathBuf, u32),
    Preload(Job, PathBuf),
    Whole(Job),
}
#[derive(Default)]
struct State {
    quit: bool,
    serial: u64,
    live: HashMap<u64, Job>,
    latest: Option<(u64, u64)>,
    opens: VecDeque<Job>,
    details: VecDeque<(Job, DetailRequest)>,
    wanted_detail: HashMap<u64, DetailRequest>,
    folders: VecDeque<Job>,
    thumbs: VecDeque<(Job, PathBuf, u32)>,
    preload: VecDeque<(Job, PathBuf)>,
    wholes: VecDeque<Job>,
    previews: VecDeque<Preview>,
}
impl State {
    fn matches(&self, j: &Job) -> bool {
        !self.quit && self.live.get(&j.id).is_some_and(|v| v.epoch == j.epoch)
    }
    fn remove(&mut self, id: u64) {
        self.live.remove(&id);
        self.wanted_detail.remove(&id);
        self.opens.retain(|j| j.id != id);
        self.details.retain(|(j, _)| j.id != id);
        self.folders.retain(|j| j.id != id);
        self.thumbs.retain(|(j, _, _)| j.id != id);
        self.preload.retain(|(j, _)| j.id != id);
        self.wholes.retain(|j| j.id != id);
        if self.latest.is_some_and(|(last, _)| last == id) {
            self.latest = None;
        }
    }
    fn cache(&mut self, p: Preview) {
        self.previews.retain(|v| v.path != p.path);
        self.previews.push_front(p);
        let mut bytes = 0;
        self.previews.retain(|p| {
            bytes += p.pixels.0 as usize * p.pixels.1 as usize * 4;
            bytes <= PREVIEW_BUDGET
        });
    }
}
struct Shared {
    state: Mutex<State>,
    fg: Condvar,
    bg: Condvar,
    tx: flume::Sender<Msg>,
}
impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
    fn foreground(&self) -> Option<Foreground> {
        let mut s = self.state();
        loop {
            if s.quit {
                return None;
            }
            if let Some(j) = s.opens.pop_back() {
                return Some(Foreground::Open(j));
            }
            if let Some((j, r)) = s.details.pop_back() {
                return Some(Foreground::Detail(j, r));
            }
            s = self.fg.wait(s).unwrap();
        }
    }
    fn background(&self) -> Option<Background> {
        let mut s = self.state();
        loop {
            if s.quit {
                return None;
            }
            if let Some(j) = s.folders.pop_back() {
                return Some(Background::Folder(j));
            }
            // (the neighbours first, so stepping on is at once; then the photo in view whole,
            // before the folder's small pictures)
            if let Some((j, p)) = s.preload.pop_front() {
                return Some(Background::Preload(j, p));
            }
            if let Some(j) = s.wholes.pop_back() {
                return Some(Background::Whole(j));
            }
            if let Some((j, p, e)) = s.thumbs.pop_front() {
                return Some(Background::Thumb(j, p, e));
            }
            s = self.bg.wait(s).unwrap();
        }
    }
}

pub struct Worker {
    shared: Arc<Shared>,
    pub rx: flume::Receiver<Msg>,
}
impl Worker {
    pub fn start() -> Self {
        let (tx, rx) = flume::unbounded();
        let shared = Arc::new(Shared { state: Mutex::new(State::default()), fg: Condvar::new(), bg: Condvar::new(), tx });
        let fg = shared.clone();
        thread::spawn(move || run_foreground(&fg));
        let bg = shared.clone();
        thread::spawn(move || run_background(&bg));
        Self { shared, rx }
    }
    pub fn open(&self, id: u64, path: PathBuf, viewport: (u32, u32)) {
        let mut s = self.shared.state();
        s.remove(id);
        s.serial = s.serial.wrapping_add(1);
        let j = Job { id, epoch: s.serial, path, viewport: display_bounds(viewport) };
        s.wholes.clear();
        s.preload.clear();
        s.latest = Some((id, j.epoch));
        s.live.insert(id, j.clone());
        s.opens.push_back(j);
        self.shared.fg.notify_one();
        self.shared.bg.notify_one();
    }
    pub fn detail(&self, id: u64, path: PathBuf, region: Option<Region>) {
        self.request_detail(id, path, region.map(|region| DetailRequest { region, max_size: None }));
    }
    /// Refine a large source region to the requested number of display pixels.
    pub fn detail_scaled(&self, id: u64, path: PathBuf, region: Region, target: (u32, u32)) {
        self.request_detail(id, path, Some(DetailRequest { region, max_size: Some(target) }));
    }
    fn request_detail(&self, id: u64, path: PathBuf, request: Option<DetailRequest>) {
        let mut s = self.shared.state();
        let Some(job) = s.live.get(&id).filter(|j| j.path == path).cloned() else { return };
        s.details.retain(|(j, _)| j.id != id);
        s.wanted_detail.remove(&id);
        if let Some(r) = request {
            s.wanted_detail.insert(id, r);
            s.details.push_back((job, r));
            self.shared.fg.notify_one();
        }
    }
    /// Asks for the whole photo (again): its tab is shown again, or the GPU lost its copy.
    /// `Whole` or `NoWhole` answers.
    pub fn whole(&self, id: u64) {
        let mut s = self.shared.state();
        let Some(job) = s.live.get(&id).cloned() else { return };
        s.latest = Some((id, job.epoch));
        s.wholes.clear();
        s.wholes.push_back(job);
        self.shared.bg.notify_one();
    }
    pub fn refresh_folder(&self, id: u64) {
        let mut s = self.shared.state();
        if let Some(job) = s.live.get(&id).cloned() && !s.folders.iter().any(|j| j.id == id) {
            s.folders.push_back(job);
            self.shared.bg.notify_one();
        }
    }
    pub fn thumbnails(&self, id: u64, paths: Vec<PathBuf>, edge: u32) {
        let mut s = self.shared.state();
        s.thumbs.retain(|(j, _, _)| j.id != id);
        if let Some(job) = s.live.get(&id).cloned() {
            s.thumbs.extend(paths.into_iter().map(|p| (job.clone(), p, edge.clamp(1, 512))));
            self.shared.bg.notify_one();
        }
    }
    pub fn close(&self, id: u64) {
        self.shared.state().remove(id);
        self.shared.bg.notify_one();
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.shared.state().quit = true;
        self.shared.fg.notify_one();
        self.shared.bg.notify_one();
    }
}

fn preview(
    shared: &Shared,
    codec: &Result<wic::Codec, windows::core::Error>,
    path: &Path,
    view: (u32, u32),
) -> Result<((u32, u32), Arc<RenderImage>, Option<FileStamp>), String> {
    let stamp = stamp(path);
    if let Some(stamp) = stamp {
        let s = shared.state();
        if let Some(p) = s.previews.iter().find(|p| {
            let target = wic::fit(p.size, view);
            p.path == path && p.stamp == stamp && p.pixels.0 >= target.0 && p.pixels.1 >= target.1
        }) {
            return Ok((p.size, p.image.clone(), Some(stamp)));
        }
    }
    let codec = codec.as_ref().map_err(|e| wic::message(path, e.clone()))?;
    let f = codec.open(path).map_err(|e| wic::message(path, e))?;
    let pixels = codec.decode(&f, None, Some(view), 0).map_err(|e| wic::message(path, e))?;
    let stamp = file_stamp(&f.file);
    let dimensions = (pixels.width, pixels.height);
    let image = pixels.image();
    if let Some(stamp) = stamp {
        shared.state().cache(Preview { path: path.to_owned(), stamp, size: f.size(), pixels: dimensions, image: image.clone() });
    }
    Ok((f.size(), image, stamp))
}
fn run_foreground(shared: &Shared) {
    let codec = wic::Codec::new();
    while let Some(work) = shared.foreground() {
        match work {
            Foreground::Open(j) => {
                let result = preview(shared, &codec, &j.path, j.viewport).map_err(|e| (e, stamp(&j.path)));
                let mut s = shared.state();
                if !s.matches(&j) {
                    continue;
                }
                let msg = match result {
                    Ok((size, image, stamp)) => {
                        // (a photo no larger than the window is whole already)
                        let whole = s.latest == Some((j.id, j.epoch)) && wic::fit(size, j.viewport) != size && whole_fits(size);
                        if whole {
                            s.wholes.push_back(j.clone());
                        }
                        Msg::Opened { id: j.id, path: j.path.clone(), size, image, stamp, whole }
                    }
                    Err((message, stamp)) => Msg::Failed { id: j.id, path: j.path.clone(), message, stamp },
                };
                let _ = shared.tx.send(msg);
                s.folders.push_back(j);
                shared.bg.notify_one();
            }
            Foreground::Detail(j, request) => {
                let region = request.region;
                let native = (region.width, region.height);
                let output = request.max_size.map_or(native, |target| wic::fit(native, target));
                let ok = region.width != 0
                    && region.height != 0
                    && output.0 <= 16384
                    && output.1 <= 16384
                    && u64::from(output.0) * u64::from(output.1) <= 32 * 1024 * 1024;
                let pixels = if !ok {
                    None
                } else {
                    codec.as_ref().ok().and_then(|c| c.open(&j.path).and_then(|f| c.decode(&f, Some(region), request.max_size, 0)).ok())
                };
                let s = shared.state();
                // Keep displaying the preview if this refinement fails.
                if let Some(p) = pixels.filter(|_| s.matches(&j) && s.wanted_detail.get(&j.id) == Some(&request)) {
                    let _ = shared.tx.send(Msg::Detail { id: j.id, path: j.path, region, image: p.image() });
                }
            }
        }
    }
}
fn run_background(shared: &Shared) {
    let codec = wic::Codec::new();
    while let Some(work) = shared.background() {
        match work {
            Background::Folder(j) => {
                let (paths, index) = folder(&j.path);
                let mut s = shared.state();
                if !s.matches(&j) {
                    continue;
                }
                if s.latest == Some((j.id, j.epoch)) {
                    for i in [index.checked_add(1), index.checked_sub(1)].into_iter().flatten() {
                        if let Some(p) = paths.get(i) {
                            s.preload.push_back((j.clone(), p.clone()));
                        }
                    }
                }
                let _ = shared.tx.send(Msg::Folder { id: j.id, path: j.path, paths, index });
            }
            Background::Preload(j, p) => {
                let _ = preview(shared, &codec, &p, j.viewport);
            }
            Background::Thumb(j, path, edge) => {
                let p = codec.as_ref().ok().and_then(|c| c.open(&path).and_then(|f| c.decode(&f, None, Some((edge, edge)), 0)).ok());
                if shared.state().matches(&j) {
                    let msg =
                        if let Some(p) = p { Msg::Thumb { id: j.id, path, image: p.image() } } else { Msg::ThumbFailed { id: j.id, path } };
                    let _ = shared.tx.send(msg);
                }
            }
            Background::Whole(j) => {
                // (read a batch of rows at a time: a photo left meanwhile stops at the next)
                let current = || {
                    let s = shared.state();
                    s.matches(&j) && s.latest == Some((j.id, j.epoch))
                };
                if !current() {
                    continue;
                }
                let image = codec.as_ref().ok().and_then(|c| {
                    let f = c.open(&j.path).ok()?;
                    if !whole_fits(f.size()) {
                        return None;
                    }
                    Some(c.native(&f, current).ok()?.oriented(f.orientation, current)?.render().photo())
                });
                if !current() {
                    continue;
                }
                let msg = match image {
                    Some(image) => Msg::Whole { id: j.id, path: j.path, image: Arc::new(image) },
                    None => Msg::NoWhole { id: j.id, path: j.path },
                };
                let _ = shared.tx.send(msg);
            }
        }
    }
}
