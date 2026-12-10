//! The photo worker is created on the first image. Its replies belong to a particular open,
//! so a slow decode can never replace an image selected later or reopen a closed tab.
use super::*;
use crate::photo::{self, Msg, Region};

pub(super) struct PhotoTab {
    pub(super) path: PathBuf,
    pub(super) stamp: Option<crate::forms::FileStamp>,
    pub(super) size: (u32, u32),
    pub(super) image: Option<Arc<RenderImage>>,
    pub(super) folder: Arc<Vec<PathBuf>>,
    /// The folder has been read (until then `folder` is the photo alone).
    pub(super) listed: bool,
    pub(super) index: usize,
    pub(super) view: photos::PhotoView,
    pub(super) error: Option<String>,
    /// Every pixel of the photo, in the GPU's hands: drawn sharp at any zoom from there.
    pub(super) whole: Option<photos::Whole>,
    /// A sharp part read from the file (only for a photo too large to have `whole`).
    pub(super) detail: Option<(Region, Arc<RenderImage>)>,
    pub(super) detail_wanted: Option<Region>,
    pub(super) thumbs: HashMap<PathBuf, Arc<RenderImage>>,
    pub(super) thumb_pending: HashSet<PathBuf>,
}

impl PhotoTab {
    pub(super) fn new(path: PathBuf) -> Self {
        Self {
            folder: Arc::new(vec![path.clone()]),
            listed: false,
            path,
            index: 0,
            stamp: None,
            size: (0, 0),
            image: None,
            view: Default::default(),
            error: None,
            whole: None,
            detail: None,
            detail_wanted: None,
            thumbs: HashMap::new(),
            thumb_pending: HashSet::new(),
        }
    }

    fn retire(&mut self, drop: &mut Vec<Arc<RenderImage>>) {
        drop.extend(self.image.take());
        drop.extend(self.whole.take().map(|whole| whole.image));
        drop.extend(self.detail.take().map(|(_, image)| image));
        self.detail_wanted = None;
        self.thumb_pending.clear();
    }
}

impl Reader {
    /// Begin WIC decoding while GPUI creates the device and window. The view refines
    /// this preview to its actual viewport if Windows chooses another monitor or size.
    pub(crate) fn first_photo(path: &std::path::Path, settings: &Settings) -> photo::Worker {
        use windows::Win32::UI::HiDpi::GetDpiForSystem;
        use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
        let viewport = unsafe {
            let scale = GetDpiForSystem() as f32 / 96.;
            if settings.sized {
                (
                    (settings.width * scale).ceil() as u32,
                    (settings.height * scale).ceil() as u32,
                )
            } else {
                // (as `new_window` and `fit_window_to_doc` will size it: two thirds of the
                // screen's height, and as wide as the photo asks, to 1.8 times that)
                let h = (GetSystemMetrics(SM_CYSCREEN).max(1) as f32 * 0.66).round().max(320. * scale);
                let w = (h * 1.8).min(GetSystemMetrics(SM_CXSCREEN).max(1) as f32 * 0.92);
                (w.ceil() as u32, h.ceil() as u32)
            }
        };
        let worker = photo::Worker::start();
        worker.open(1, path.to_owned(), viewport);
        worker
    }

    pub(super) fn drop_photo(&mut self) {
        if !self.background {
            self.zoom_glide = None;
        }
        if let Some(mut p) = self.t.photo.take() {
            if let Some(worker) = &self.photo_worker {
                worker.close(self.t.doc_id);
                worker.close(self.t.opening_id);
            }
            p.retire(&mut self.to_drop);
            self.to_drop.extend(p.thumbs.into_values());
            if self.tabs.iter().all(|tab| tab.photo.is_none()) {
                self.photo_worker = None;
            }
        }
    }

    pub(super) fn attach_photo_worker(&mut self, worker: photo::Worker, cx: &mut Context<Self>) {
        let rx = worker.rx.clone();
        cx.spawn(async move |this, cx| {
            while let Ok(first) = rx.recv_async().await {
                if this
                    .update(cx, |r, cx| {
                        r.photo_message(first);
                        while let Ok(next) = rx.try_recv() {
                            r.photo_message(next);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        self.photo_worker = Some(worker);
    }

    pub(super) fn start_photo(&mut self, path: PathBuf, viewport: (u32, u32), cx: &mut Context<Self>) {
        if self.photo_worker.is_none() {
            self.attach_photo_worker(photo::Worker::start(), cx);
        }
        self.t.opening = Some(path.clone());
        self.t.error = None;
        self.t.photo.get_or_insert_with(|| PhotoTab::new(path.clone()));
        self.photo_worker
            .as_ref()
            .unwrap()
            .open(self.t.opening_id, path, viewport);
        cx.notify();
    }

    pub(super) fn go_photo(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(p) = &self.t.photo else { return };
        let Some(path) = p.folder.get(index).cloned() else {
            return;
        };
        if self.t.opening.as_ref().unwrap_or(&p.path) == &path {
            return;
        }
        self.remember_position();
        if !self.background {
            self.menu = None;
            self.recycle_prompt = None;
            self.close_print(cx);
        }
        if let Some(worker) = &self.photo_worker {
            worker.close(self.t.opening_id);
        }
        self.next_id += 1;
        self.t.opening_id = self.next_id;
        self.t.photo.as_mut().unwrap().index = index;
        let (w, h) = self.view_dev();
        self.start_photo(path, (w.max(1.) as u32, h.max(1.) as u32), cx);
    }

    fn photo_message(&mut self, msg: Msg) {
        let id = match &msg {
            Msg::Opened { id, .. }
            | Msg::Whole { id, .. }
            | Msg::NoWhole { id, .. }
            | Msg::Failed { id, .. }
            | Msg::Folder { id, .. }
            | Msg::Detail { id, .. }
            | Msg::Thumb { id, .. }
            | Msg::ThumbFailed { id, .. } => *id,
        };
        let Some(i) = self.tab_of(id, true) else { return };
        self.with_tab(i, |r| {
            match msg {
                Msg::Opened { path, size, image, stamp, whole, .. } => r.set_photo(id, path, size, Some(image), None, stamp, whole),
                Msg::Failed { path, message, stamp, .. } => r.set_photo(id, path, (0, 0), None, Some(message), stamp, false),
                Msg::Whole { path, image, .. } => r.take_whole(path, Some(image)),
                Msg::NoWhole { path, .. } => r.take_whole(path, None),
                Msg::Folder { path, paths, index, .. } => {
                    if let Some(p) = r.t.photo.as_mut().filter(|p| p.path == path) {
                        p.folder = paths;
                        p.index = index;
                        p.listed = true;
                        // (now it is known whether the sidebar stands beside the photo)
                        r.fit_window_to_doc();
                    }
                }
                Msg::Detail {
                    path, region, image, ..
                } => {
                    if let Some(p) = r.t.photo.as_mut().filter(|p| {
                        p.path == path && p.detail_wanted == Some(region) && p.view.accepts_detail(region, &image)
                    }) {
                        trace::zoom(|| format!("part in {region:?}"));
                        if let Some((_, old)) = p.detail.replace((region, image)) {
                            r.to_drop.push(old);
                        }
                    }
                }
                Msg::Thumb { path, image, .. } => {
                    if let Some(p) = &mut r.t.photo {
                        p.thumb_pending.remove(&path);
                        if let Some(old) = p.thumbs.insert(path, image) {
                            r.to_drop.push(old);
                        }
                    }
                }
                // Keep the failed request marked until navigation or a change of region.
                Msg::ThumbFailed { path, .. } => {
                    if let Some(p) = &mut r.t.photo {
                        p.thumb_pending.remove(&path);
                        p.view.failed_thumbs.insert(path);
                    }
                }
            }
        });
    }

    /// The whole photo has come for the GPU (or will not come).
    fn take_whole(&mut self, path: PathBuf, image: Option<Arc<RenderImage>>) {
        let Some(p) = self.t.photo.as_mut().filter(|p| p.path == path && p.image.is_some()) else { return };
        p.view.whole_coming = false;
        // (only the tab in front keeps one; a file changed since its preview was read has none)
        let image = image.filter(|im| !self.background && (im.size(0).width.0 as u32, im.size(0).height.0 as u32) == p.size);
        trace::zoom(|| format!("whole photo {}", if image.is_some() { "came" } else { "not kept" }));
        if let Some(image) = image
            && let Some(old) = p.whole.replace(photos::Whole::new(image))
        {
            self.to_drop.push(old.image);
        }
    }

    fn set_photo(
        &mut self,
        id: u64,
        path: PathBuf,
        size: (u32, u32),
        image: Option<Arc<RenderImage>>,
        error: Option<String>,
        stamp: Option<crate::forms::FileStamp>,
        whole: bool,
    ) {
        if self.t.opening.as_ref() != Some(&path) {
            return;
        }
        let Some(p) = &mut self.t.photo else { return };
        p.retire(&mut self.to_drop);
        if p.path.parent() != path.parent() {
            self.to_drop.extend(p.thumbs.drain().map(|(_, im)| im));
            p.folder = Arc::new(vec![path.clone()]);
            p.listed = false;
            p.index = 0;
        }
        p.path = path;
        p.stamp = stamp;
        p.size = size;
        p.image = image;
        p.error = error;
        p.view = Default::default();
        // (the whole photo is only kept for the tab in front: see `rest_photo`)
        p.view.whole_coming = whole && !self.background;
        self.t.doc_id = id;
        self.t.opening = None;
        self.t.rot = self.positions.rot(&p.path);
        if p.image.is_some() && !self.background {
            self.positions.set(&p.path, 0, 0., self.t.rot);
        }
        self.t.first_page_shown = false;
        if !self.background {
            self.zoom_glide = None;
            self.painted.take();
        }
        self.t.fit = Fit::Page;
        self.t.anchor = None;
        self.t.layout = None;
        self.t.scroll = (0., 0.);
        self.t.target = None;
        if !self.background {
            self.clean_shape = None;
            self.drag = None;
        }
        self.recent_dirty = true;
        self.title_dirty = true;
        self.fit_window_to_doc();
    }
}
