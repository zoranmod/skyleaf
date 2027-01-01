//! Image work is separate from PDFium. The photo threads start with the first photo.
mod stream;
mod jpeg_turn;
mod png_turn;
mod save;
pub(crate) use save::{can_save_rotation, save_photo};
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

pub use wic::Region;
use wic::Pixels;

pub enum Msg {
    /// The photo at about the window's size. With `whole`, `Whole` (or `NoWhole`) follows.
    Opened { id: u64, path: PathBuf, stamp: Option<FileStamp>, size: (u32, u32), image: Arc<RenderImage>, whole: bool },
    /// Every pixel of the photo, as shown (a `RenderImage::photo`: the GPU keeps it with smaller
    /// copies of itself, so it is sharp at any zoom without asking again).
    Whole { id: u64, path: PathBuf, image: Arc<RenderImage> },
    /// The whole photo will not come (it couldn't be read, or there is no memory for it).
    NoWhole { id: u64, path: PathBuf },
    Folder { id: u64, path: PathBuf, paths: Arc<Vec<PathBuf>>, index: usize },
    Detail { id: u64, path: PathBuf, request: DetailRequest, image: Option<Arc<RenderImage>> },
    Thumb { id: u64, path: PathBuf, edge: u32, stamp: Option<FileStamp>, image: Option<Arc<RenderImage>> },
    Failed { id: u64, path: PathBuf, stamp: Option<FileStamp>, message: String },
}

impl Pixels {
    fn image(self) -> Option<Arc<RenderImage>> {
        self.render().map(Arc::new)
    }
    fn render(self) -> Option<RenderImage> {
        let size = u64::from(self.width) * u64::from(self.height);
        if size == 0 || size.checked_mul(4)? != self.bytes.len() as u64 {
            return None;
        }
        let image = image::RgbaImage::from_raw(self.width, self.height, self.bytes)?;
        Some(RenderImage::new(smallvec::smallvec![image::Frame::new(image)]))
    }
}

/// Whether the opened file is the one a photo's preview came from (`None`: not known, so yes).
fn same_file(f: &wic::Frame, expected: Option<FileStamp>) -> bool {
    expected.is_none_or(|e| file_stamp(&f.file) == Some(e))
}

/// The photo as shown, for the clipboard (straight-alpha BGRA, turned as on screen): decoded
/// only if the file is still the one on screen. Call on a background thread.
pub fn decode_shown(path: &Path, quarter_turns: u8, expected: Option<FileStamp>) -> Result<(u32, u32, Vec<u8>), String> {
    let codec = wic::Codec::new().map_err(|e| wic::message(path, e))?;
    let frame = codec.open(path).map_err(|e| wic::message(path, e))?;
    if !same_file(&frame, expected) {
        return Err("This photo was changed by another app. Open it again to copy the new version.".into());
    }
    let p = codec.native(&frame, quarter_turns, || true).map_err(|e| wic::message(path, e))?;
    if !same_file(&frame, expected) {
        return Err("This photo changed while it was being copied. Open it again.".into());
    }
    Ok((p.width, p.height, p.bytes))
}

/// A single WIC frame for all bands of a printed photo. A new file with
/// the same name must not replace part of an image halfway down a sheet.
pub(crate) struct PrintImage<'a> {
    frame: wic::Frame, // release the decoder and file before the COM apartment
    codec: wic::Codec,
    path: &'a Path,
    expected: FileStamp,
}

impl<'a> PrintImage<'a> {
    pub fn open(path: &'a Path, expected: FileStamp) -> Result<Self, String> {
        let codec = wic::Codec::new().map_err(|e| wic::message(path, e))?;
        let frame = codec.open(path).map_err(|e| wic::message(path, e))?;
        let image = Self { frame, codec, path, expected };
        image.check()?;
        Ok(image)
    }

    fn check(&self) -> Result<(), String> {
        if file_stamp(&self.frame.file) != Some(self.expected) {
            return Err("The photo changed. Reopen it before printing.".into());
        }
        Ok(())
    }

    pub fn size(&self) -> (u32, u32) {
        self.frame.size()
    }

    pub fn region(&self, turns: u8, region: Region, bound: (u32, u32)) -> Result<(u32, u32, Vec<u8>), String> {
        let p = self.codec.decode(&self.frame, Some(region), Some(bound), turns)
            .map_err(|e| wic::message(self.path, e))?;
        self.check()?;
        Ok((p.width, p.height, p.bytes))
    }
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
    in_order(paths.into_iter().map(|p| (wide_name(&p), p)).collect())
}
/// Windows' order isn't a consistent one when digits such as ² or ① meet ordinary ones, and the
/// standard library's sort may panic on that. This plain merge takes whatever it answers.
fn in_order(names: Vec<(Vec<u16>, PathBuf)>) -> Vec<PathBuf> {
    fn sort(mut left: Vec<(Vec<u16>, PathBuf)>) -> Vec<(Vec<u16>, PathBuf)> {
        if left.len() < 2 { return left; }
        let right = left.split_off(left.len() / 2);
        let mut out = Vec::with_capacity(left.len() + right.len());
        let (mut a, mut b) = (sort(left).into_iter().peekable(), sort(right).into_iter().peekable());
        while let (Some(x), Some(y)) = (a.peek(), b.peek()) {
            out.extend(if natural(&x.0, &y.0).is_le() { a.next() } else { b.next() });
        }
        out.extend(a);
        out.extend(b);
        out
    }
    sort(names).into_iter().map(|(_, p)| p).collect()
}
/// The tab owns the list. Reuse its natural order while stepping through an
/// unchanged directory, without keeping any large list alive after the tab closes.
struct FolderIndex {
    directory: PathBuf,
    changed: std::time::SystemTime,
    paths: std::sync::Weak<Vec<PathBuf>>,
    last: usize,
}

fn folder(path: &Path, cached: &mut Option<FolderIndex>, refresh: bool) -> (Arc<Vec<PathBuf>>, usize) {
    let directory = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let modified = || fs::metadata(directory).and_then(|m| m.modified()).ok();
    let before = modified();
    if !refresh && let Some(index) = cached
        && index.directory == directory && before == Some(index.changed)
        && let Some(paths) = index.paths.upgrade()
        && let Some(i) = [index.last + 1, index.last.saturating_sub(1), index.last].into_iter()
            .find(|&i| paths.get(i).is_some_and(|p| p == path))
            .or_else(|| paths.iter().position(|p| p == path))
    {
        index.last = i;
        return (paths, i);
    }
    let mut entries = Vec::new();
    let mut complete = false;
    if let Ok(read) = fs::read_dir(directory) {
        complete = true;
        for e in read {
            let Ok(e) = e else { complete = false; continue };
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
    let paths = in_order(entries);
    let ix = paths.iter().position(|p| p == path).unwrap_or(0);
    let paths = Arc::new(paths);
    *cached = None;
    if complete && found.is_some() && let Some(changed) = before && modified() == before {
        *cached = Some(FolderIndex {
            directory: directory.to_owned(), changed, paths: Arc::downgrade(&paths), last: ix,
        });
    }
    (paths, ix)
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
pub(crate) fn whole_fits((w, h): (u32, u32)) -> bool {
    w.max(h) <= WHOLE_SIDE && u64::from(w) * u64::from(h) <= WHOLE_BUDGET / 4
}
/// The same crop at a different zoom is a different request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DetailRequest {
    pub region: Region,
    pub max_size: (u32, u32),
}

impl DetailRequest {
    pub fn output(self) -> (u32, u32) {
        wic::fit((self.region.width, self.region.height), self.max_size)
    }
}
enum Foreground {
    Open(Job),
    Detail(Job, DetailRequest),
}
enum Background {
    Folder(Job, bool),
    Thumb(Job, PathBuf, u32),
    Preload(Job, PathBuf),
    Whole(Job, Option<FileStamp>),
}
/// Never let a fast folder scan or native bitmap overtake its preview in
/// the message queue. Only the current open can occupy this slot.
struct Early {
    epoch: u64,
    folder: Option<Msg>,
    whole: Option<Msg>,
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
    folders: VecDeque<(Job, bool)>,
    thumbs: VecDeque<(Job, PathBuf, u32)>,
    preload: VecDeque<(Job, PathBuf)>,
    // Priority travels with the job until it is taken. The preview may
    // finish (and empty the early reply slot) during a slow folder scan.
    wholes: VecDeque<(Job, bool)>,
    early: Option<Early>,
    previews: VecDeque<Preview>,
    /// The file each photo's preview was read from: sharper pieces and the whole picture are
    /// read only from that same file (one replaced meanwhile is not mixed in).
    seen: HashMap<u64, FileStamp>,
}
impl State {
    fn matches(&self, j: &Job) -> bool {
        !self.quit && self.live.get(&j.id).is_some_and(|v| v.epoch == j.epoch)
    }
    fn remove(&mut self, id: u64) {
        self.live.remove(&id);
        self.seen.remove(&id);
        self.opens.retain(|j| j.id != id);
        self.folders.retain(|(j, _)| j.id != id);
        self.cancel_refinements(id);
    }
    fn cancel_refinements(&mut self, id: u64) {
        self.wanted_detail.remove(&id);
        self.details.retain(|(j, _)| j.id != id);
        self.thumbs.retain(|(j, _, _)| j.id != id);
        self.preload.retain(|(j, _)| j.id != id);
        self.wholes.retain(|(j, _)| j.id != id);
        if self.latest.is_some_and(|(last, _)| last == id) {
            self.latest = None;
            self.early = None;
        }
    }
    fn current(&self, j: &Job) -> bool {
        self.matches(j) && self.latest == Some((j.id, j.epoch))
    }

    fn begin_early(&mut self, j: &Job, stamp: FileStamp) -> bool {
        if !self.current(j) { return false; }
        self.early = Some(Early { epoch: j.epoch, folder: None, whole: None });
        // Scan before the long native pass so arrows work as soon as the
        // image appears. Neither of these jobs can delay the foreground.
        self.folders.push_back((j.clone(), false));
        self.seen.insert(j.id, stamp);
        self.wholes.push_back((j.clone(), true));
        true
    }

    fn cache(&mut self, p: Preview) {
        self.previews.retain(|v| v.path != p.path);
        if u64::from(p.pixels.0) * u64::from(p.pixels.1) > PREVIEW_BUDGET as u64 / 4 {
            return; // A 5K preview need not evict the entire folder cache.
        }
        self.previews.push_front(p);
        // Also bound lookup cost for folders containing thousands of tiny icons.
        self.previews.truncate(32);
        let mut bytes = 0;
        self.previews.retain(|p| {
            bytes += p.pixels.0 as usize * p.pixels.1 as usize * 4;
            bytes <= PREVIEW_BUDGET
        });
    }
}
type ScreenPhoto = ((u32, u32), Arc<RenderImage>, Option<FileStamp>);

struct Shared {
    /// Published by the first file open before WIC starts decoding its pixels.
    first_size: std::sync::OnceLock<((u32, u32), Option<FileStamp>)>,
    state: Mutex<State>,
    fg: Condvar,
    bg: Condvar,
    tx: flume::Sender<Msg>,
}
impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
    /// The same lock guards the preview and any faster background replies.
    /// Deliver them in order even if the full pass wins the race.
    fn finish_open(&self, j: Job, result: Result<ScreenPhoto, (String, Option<FileStamp>)>) {
        let mut s = self.state();
        if !s.matches(&j) {
            return;
        }
        let early = s.early.take_if(|e| e.epoch == j.epoch);
        let msg = match result {
            Ok((size, image, stamp)) => {
                match stamp {
                    Some(stamp) => s.seen.insert(j.id, stamp),
                    None => s.seen.remove(&j.id),
                };
                // (a photo no larger than the window is whole already)
                let whole = s.latest == Some((j.id, j.epoch)) && wic::fit(size, j.viewport) != size && whole_fits(size);
                if whole && early.is_none() {
                    s.wholes.push_back((j.clone(), false));
                }
                Msg::Opened { id: j.id, path: j.path.clone(), size, image, stamp, whole }
            }
            Err((message, stamp)) => {
                s.seen.remove(&j.id);
                s.wholes.retain(|(w, _)| w.epoch != j.epoch);
                Msg::Failed { id: j.id, path: j.path.clone(), message, stamp }
            }
        };
        let _ = self.tx.send(msg);
        if let Some(early) = early {
            if let Some(folder) = early.folder { let _ = self.tx.send(folder); }
            if let Some(reply) = early.whole && s.seen.contains_key(&j.id) {
                let _ = self.tx.send(reply);
            }
        } else if !s.folders.iter().any(|(scheduled, _)| scheduled.epoch == j.epoch) {
            s.folders.push_back((j, false));
        }
        self.bg.notify_one();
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
            if let Some((j, refresh)) = s.folders.pop_back() {
                return Some(Background::Folder(j, refresh));
            }
            // An uncached large image outranks both neighbours, even
            // when its preview is already on screen. Cached hits can wait.
            if s.wholes.back().is_none_or(|(_, urgent)| !urgent) && let Some((j, p)) = s.preload.pop_front() {
                return Some(Background::Preload(j, p));
            }
            if let Some((j, _)) = s.wholes.pop_back() {
                let expected = s.seen.get(&j.id).copied();
                return Some(Background::Whole(j, expected));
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
        let shared = Arc::new(Shared { first_size: Default::default(), state: Mutex::new(State::default()), fg: Condvar::new(), bg: Condvar::new(), tx });
        let fg = shared.clone();
        let bg = shared.clone();
        if thread::Builder::new().name("photo-view".into()).spawn(move || run_foreground(&fg)).is_err()
            || thread::Builder::new().name("photo-cache".into()).spawn(move || run_background(&bg)).is_err()
        {
            shared.state().quit = true;
            shared.fg.notify_one();
        }
        Self { shared, rx }
    }
    /// The window can use this hint without waiting for a slow file or a folder scan.
    pub fn first_size(&self) -> Option<((u32, u32), Option<FileStamp>)> {
        self.shared.first_size.get().copied()
    }

    /// A hidden tab can reload a saved file without cancelling the visible
    /// photo's pending native texture, folder preloads or early replies.
    pub fn open(&self, id: u64, path: PathBuf, viewport: (u32, u32), foreground: bool) {
        let mut s = self.shared.state();
        if s.quit {
            let _ = self.shared.tx.send(Msg::Failed {
                id, path, stamp: None, message: "Windows couldn’t start the photo viewer. Reopen Skyleaf to try again.".into(),
            });
            return;
        }
        s.remove(id);
        s.serial = s.serial.wrapping_add(1);
        let j = Job { id, epoch: s.serial, path, viewport: display_bounds(viewport) };
        s.live.insert(id, j.clone());
        if foreground {
            s.wholes.clear();
            s.early = None;
            s.preload.clear();
            s.latest = Some((id, j.epoch));
            s.opens.push_back(j);
        } else {
            s.opens.push_front(j);
        }
        self.shared.fg.notify_one();
        self.shared.bg.notify_one();
    }
    /// Replace this tab's sharp crop, or cancel it when the preview is sufficient.
    pub fn detail(&self, id: u64, request: Option<DetailRequest>) {
        let mut s = self.shared.state();
        let Some(job) = s.live.get(&id).cloned() else { return };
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
        s.early = None;
        s.wholes.push_back((job, true));
        self.shared.bg.notify_one();
    }
    pub fn refresh_folder(&self, id: u64) {
        let mut s = self.shared.state();
        if let Some(job) = s.live.get(&id).cloned() {
            // An export can finish while an initial scan is still queued.
            // Upgrade it so a cached listing cannot hide the new copy.
            s.folders.retain(|(j, _)| j.id != id);
            s.folders.push_back((job, true));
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
    /// A hidden tab still needs its initial preview and folder, but expensive
    /// refinements and neighbour reads can wait until it is shown again.
    pub fn park(&self, id: u64) {
        let mut s = self.shared.state();
        s.cancel_refinements(id);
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

/// The two existing WIC threads can prepare the screen preview and the native
/// bitmap independently. Reserve this for simple JPEGs and PNGs with enough CPU and
/// memory headroom. Skip speculative work for neighbours and oversize files.
fn overlap_native(frame: &wic::Frame, view: (u32, u32)) -> bool {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let size = frame.size();
    if u64::from(size.0) * u64::from(size.1) < 16_000_000
        || !whole_fits(size) || wic::fit(size, view) == size
        || !(frame.sequential_png || frame.interleaved_jpeg())
        || !thread::available_parallelism().is_ok_and(|n| n.get() >= 4)
    {
        return false;
    }
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() && m.ullAvailPhys >= 1024 * 1024 * 1024
}

fn preview(
    shared: &Shared,
    codec: &Result<wic::Codec, windows::core::Error>,
    path: &Path,
    view: (u32, u32),
    foreground: Option<&Job>,
) -> Result<ScreenPhoto, String> {
    // A cold miss needs only WIC's open handle. On a cache hit check that
    // exact version on disk, keeping slow network I/O outside the state lock.
    let cached = shared.state().previews.iter().find(|p| {
        if p.path != path { return false; }
        let target = wic::fit(p.size, view);
        p.pixels.0 >= target.0 && p.pixels.1 >= target.1
    }).cloned();
    if let Some(p) = cached && stamp(path) == Some(p.stamp) {
        return Ok((p.size, p.image, Some(p.stamp)));
    }
    let codec = codec.as_ref().map_err(|e| wic::message(path, e.clone()))?;
    // Stamp the handle before WIC reads the header or the read-ahead
    // stream fills. An in-place edit must not label old bytes with a new id.
    let file = fs::File::open(path).map_err(|e| wic::message(path, e.into()))?;
    let stamp = file_stamp(&file);
    let f = stream::open_file(codec, path, file).map_err(|e| wic::message(path, e))?;
    // Background previews are only enqueued after this first foreground open.
    shared.first_size.get_or_init(|| (f.size(), stamp));
    if let (Some(j), Some(stamp)) = (foreground, stamp)
        && overlap_native(&f, view)
        && shared.state().begin_early(j, stamp)
    {
        shared.bg.notify_one();
    }
    let pixels = codec.decode(&f, None, Some(view), 0).map_err(|e| wic::message(path, e))?;
    if file_stamp(&f.file) != stamp {
        return Err("This photo changed while it was opening. Open it again.".into());
    }
    let dimensions = (pixels.width, pixels.height);
    let image = pixels.image().ok_or("Windows returned an incomplete photo. Try reopening it.")?;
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
                let result = preview(shared, &codec, &j.path, j.viewport, Some(&j)).map_err(|e| (e, stamp(&j.path)));
                shared.finish_open(j, result);
            }
            Foreground::Detail(j, request) => {
                let region = request.region;
                let output = request.output();
                let ok = region.width != 0
                    && region.height != 0
                    && output.0 <= 16384
                    && output.1 <= 16384
                    && u64::from(output.0) * u64::from(output.1) <= 32 * 1024 * 1024;
                let expected = shared.state().seen.get(&j.id).copied();
                let pixels = if !ok {
                    None
                } else {
                    codec.as_ref().ok().and_then(|c| {
                        let f = stream::open(c, &j.path).ok()?;
                        if !same_file(&f, expected) { return None; }
                        let pixels = c.decode(&f, Some(region), Some(request.max_size), 0).ok()?;
                        same_file(&f, expected).then_some(pixels)
                    })
                };
                let mut s = shared.state();
                if s.matches(&j) && s.wanted_detail.get(&j.id) == Some(&request) {
                    s.wanted_detail.remove(&j.id);
                    drop(s);
                    let _ = shared.tx.send(Msg::Detail { id: j.id, path: j.path, request, image: pixels.and_then(Pixels::image) });
                }
            }
        }
    }
}
fn run_background(shared: &Shared) {
    let codec = wic::Codec::new();
    let mut cached = None;
    while let Some(work) = shared.background() {
        match work {
            Background::Folder(j, refresh) => {
                let (paths, index) = folder(&j.path, &mut cached, refresh);
                let mut s = shared.state();
                if !s.matches(&j) {
                    continue;
                }
                if s.latest == Some((j.id, j.epoch)) {
                    s.preload.clear();
                    for i in [index.checked_add(1), index.checked_sub(1)].into_iter().flatten() {
                        if let Some(p) = paths.get(i) {
                            s.preload.push_back((j.clone(), p.clone()));
                        }
                    }
                }
                let msg = Msg::Folder { id: j.id, path: j.path, paths, index };
                if let Some(e) = &mut s.early && e.epoch == j.epoch {
                    e.folder = Some(msg);
                } else {
                    let _ = shared.tx.send(msg);
                }
            }
            Background::Preload(j, p) => {
                if shared.state().latest == Some((j.id, j.epoch)) {
                    let _ = preview(shared, &codec, &p, j.viewport, None);
                }
            }
            Background::Thumb(j, path, edge) => {
                let read = codec.as_ref().ok().and_then(|c| {
                    let f = stream::open(c, &path).ok()?;
                    let stamp = file_stamp(&f.file);
                    Some((stamp, c.decode(&f, None, Some((edge, edge)), 0).ok()?))
                });
                let (stamp, image) = read.map_or((None, None), |(stamp, p)| (stamp, p.image()));
                if shared.state().matches(&j) {
                    let _ = shared.tx.send(Msg::Thumb { id: j.id, path, edge, stamp, image });
                }
            }
            Background::Whole(j, expected) => {
                // (read a batch of rows at a time: a photo left meanwhile stops at the next)
                let active = |s: &State| s.current(&j) && s.seen.get(&j.id).copied() == expected;
                let current = || active(&shared.state());
                if !current() { continue; }
                let image = codec.as_ref().ok().and_then(|c| {
                    let f = stream::open(c, &j.path).ok()?;
                    if !whole_fits(f.size()) || !same_file(&f, expected) {
                        return None;
                    }
                    let pixels = c.native(&f, 0, current).ok()?;
                    if !same_file(&f, expected) { return None; }
                    Some(pixels.render()?.photo())
                });
                let mut s = shared.state();
                if !active(&s) { continue; }
                // A split-pane focus round trip may have requeued the same
                // request while its last band was already being decoded.
                if image.is_some() { s.wholes.retain(|(w, _)| w.epoch != j.epoch); }
                let msg = match image {
                    Some(image) => Msg::Whole { id: j.id, path: j.path, image: Arc::new(image) },
                    None => Msg::NoWhole { id: j.id, path: j.path },
                };
                if let Some(e) = &mut s.early && e.epoch == j.epoch {
                    e.whole = Some(msg);
                } else {
                    let _ = shared.tx.send(msg);
                }
            }
        }
    }
}
