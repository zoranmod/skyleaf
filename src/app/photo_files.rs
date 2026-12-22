//! The photo worker is created on the first image. Its replies belong to a particular open,
//! so a slow decode can never replace an image selected later or reopen a closed tab.
use super::*;
use crate::photo::{self, DetailRequest, Msg, Region};

/// The same strip can move between windows with different DPIs. Only the
/// outstanding requests for the current display size may populate its cache.
#[derive(Default)]
pub(super) struct PhotoThumbs {
    edge: u32,
    /// (each with the version of the file it shows)
    images: HashMap<PathBuf, (Option<crate::forms::FileStamp>, Arc<RenderImage>)>,
    pending: HashSet<PathBuf>,
    failed: HashSet<PathBuf>,
}

impl PhotoThumbs {
    pub(super) fn get(&self, path: &std::path::Path) -> Option<Arc<RenderImage>> {
        self.images.get(path).map(|(_, image)| image.clone())
    }

    pub(super) fn cancel(&mut self) -> bool {
        let pending = !self.pending.is_empty();
        self.pending.clear();
        self.failed.clear();
        pending
    }

    pub(super) fn clear(&mut self, drop: &mut Vec<Arc<RenderImage>>) {
        self.cancel();
        drop.extend(self.images.drain().map(|(_, (_, im))| im));
    }

    /// The file is now at this version: a small picture of an earlier one is made again.
    fn refresh(&mut self, path: &std::path::Path, stamp: Option<crate::forms::FileStamp>, drop: &mut Vec<Arc<RenderImage>>) {
        if stamp.is_some() && self.images.get(path).is_some_and(|(shown, _)| *shown != stamp) {
            drop.extend(self.images.remove(path).map(|(_, image)| image));
        }
    }

    /// A virtual list can request a single measurement row and several real
    /// rows in one frame. Evict only after gathering all of them.
    pub(super) fn requests(&mut self, folder: &[PathBuf], mut rows: Vec<usize>, edge: u32,
                           drop: &mut Vec<Arc<RenderImage>>) -> Option<Vec<PathBuf>> {
        let resized = edge != self.edge;
        if resized {
            self.clear(drop);
            self.edge = edge;
        }
        rows.sort_unstable();
        rows.dedup();
        let visible = || rows.iter().filter_map(|&i| folder.get(i));
        if self.images.len() > 48 {
            let keep: HashSet<_> = rows.iter().flat_map(|&i| {
                i.saturating_sub(8)..i.saturating_add(9).min(folder.len())
            }).filter_map(|i| folder.get(i)).collect();
            self.images.retain(|path, (_, image)| {
                if keep.contains(path) { return true; }
                drop.push(image.clone());
                false
            });
        }
        // A broken image cannot cause a busy retry loop. Leaving the strip
        // and coming back gives a replaced or unlocked file another chance.
        self.failed.retain(|path| visible().any(|v| v == path));
        let paths: Vec<_> = visible().filter(|p| !self.images.contains_key(*p) && !self.failed.contains(*p)).cloned().collect();
        if !resized && paths.len() == self.pending.len() && paths.iter().all(|p| self.pending.contains(p)) {
            return None;
        }
        self.pending = paths.iter().cloned().collect();
        Some(paths)
    }

    fn finish(&mut self, path: PathBuf, edge: u32, stamp: Option<crate::forms::FileStamp>, image: Option<Arc<RenderImage>>) {
        if edge != self.edge || !self.pending.remove(&path) { return; }
        if let Some(image) = image {
            self.images.insert(path, (stamp, image));
        } else {
            self.failed.insert(path);
        }
    }
}

pub(super) struct PhotoTab {
    pub(super) path: PathBuf,
    pub(super) stamp: Option<crate::forms::FileStamp>,
    /// Keep painting the old view until the newly saved orientation decodes.
    pub(super) reloading: Option<crate::forms::FileStamp>,
    pub(super) size: (u32, u32),
    pub(super) image: Option<Arc<RenderImage>>,
    pub(super) folder: Arc<Vec<PathBuf>>,
    /// Position in the folder, initially zero until the scan completes.
    pub(super) index: usize,
    pub(super) clean_zoom: Option<f32>,
    pub(super) whole_coming: bool,
    pub(super) error: Option<String>,
    /// Every pixel of the photo, in the GPU's hands: drawn sharp at any zoom from there.
    pub(super) whole: Option<photos::Whole>,
    /// A sharp part read from the file (only for a photo too large to have `whole`).
    pub(super) detail: Option<(Region, Arc<RenderImage>)>,
    pub(super) detail_wanted: Option<DetailRequest>,
    pub(super) detail_retried: bool,
    pub(super) thumbs: PhotoThumbs,
}

impl PhotoTab {
    pub(super) fn new(path: PathBuf) -> Self {
        Self {
            folder: Arc::new(vec![path.clone()]),
            path,
            index: 0,
            stamp: None,
            reloading: None,
            size: (0, 0),
            image: None,
            clean_zoom: None,
            whole_coming: false,
            detail_retried: false,
            error: None,
            whole: None,
            detail: None,
            detail_wanted: None,
            thumbs: PhotoThumbs::default(),
        }
    }

    fn retire(&mut self, drop: &mut Vec<Arc<RenderImage>>) {
        drop.extend(self.image.take());
        drop.extend(self.whole.take().map(|whole| whole.image));
        drop.extend(self.detail.take().map(|(_, image)| image));
        self.detail_wanted = None;
        self.detail_retried = false;
        self.thumbs.cancel();
    }
}

impl Reader {
    /// Begin WIC decoding while GPUI creates the device and window. The view refines
    /// this preview to its actual viewport if Windows chooses another monitor or size.
    pub(crate) fn first_photo(path: &std::path::Path) -> photo::Worker {
        use windows::Win32::UI::HiDpi::GetDpiForSystem;
        use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
        let viewport = unsafe {
            let scale = GetDpiForSystem() as f32 / 96.;
            // (as `new_window` and `fit_window_to_doc` will size it: the screen's full height
            // above the taskbar, and as wide as the photo asks, to 1.8 times that)
            let h = match super::work_area() {
                Some((_, _, _, wh)) => wh * scale,
                None => GetSystemMetrics(SM_CYSCREEN).max(1) as f32,
            }
            .round()
            .max(320. * scale);
            let w = (h * 1.8).min(GetSystemMetrics(SM_CXSCREEN).max(1) as f32 * 0.92);
            (w.ceil() as u32, h.ceil() as u32)
        };
        let worker = photo::Worker::start();
        worker.open(1, path.to_owned(), viewport, true);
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
            p.thumbs.clear(&mut self.to_drop);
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
            .open(self.t.opening_id, path, viewport, !self.background);
        cx.notify();
    }

    pub(super) fn go_photo(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(p) = &self.t.photo else { return };
        if self.t.saving || p.reloading.is_some() { return; }
        let Some(path) = p.folder.get(index).cloned() else {
            return;
        };
        if self.t.opening.as_ref().unwrap_or(&p.path) == &path {
            return;
        }
        self.remember_position();
        if !self.background {
            self.close_menus();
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

    pub(super) fn photo_message(&mut self, msg: Msg) {
        let id = match &msg {
            Msg::Opened { id, .. }
            | Msg::Whole { id, .. }
            | Msg::NoWhole { id, .. }
            | Msg::Failed { id, .. }
            | Msg::Folder { id, .. }
            | Msg::Detail { id, .. }
            | Msg::Thumb { id, .. } => *id,
        };
        let Some(i) = self.tab_of(id, true) else { return };
        self.with_tab(i, |r| {
            match msg {
                Msg::Opened { path, size, image, stamp, whole, .. } => r.set_photo(id, path, size, Ok(image), stamp, whole),
                Msg::Failed { path, message, stamp, .. } => r.set_photo(id, path, (0, 0), Err(message), stamp, false),
                Msg::Whole { path, image, .. } => r.take_whole(path, Some(image)),
                Msg::NoWhole { path, .. } => r.take_whole(path, None),
                Msg::Folder { path, paths, index, .. } => {
                    if let Some(p) = r.t.photo.as_mut().filter(|p| p.path == path) {
                        p.folder = paths;
                        p.index = index;
                    }
                }
                Msg::Detail { path, request, image, .. } => {
                    let Some(p) = r.t.photo.as_mut().filter(|p| p.path == path && p.detail_wanted == Some(request))
                        else { return };
                    if let Some(image) = image.filter(|im| {
                        let size = im.size(0);
                        request.output() == (size.width.0 as u32, size.height.0 as u32)
                    }) {
                        trace::zoom(|| format!("part in {request:?}"));
                        if let Some((_, old)) = p.detail.replace((request.region, image)) {
                            r.to_drop.push(old);
                        }
                    } else if !p.detail_retried && let Some(worker) = &r.photo_worker {
                        // One retry for a transient codec/file error. Keep the preview
                        // on a persistent failure until the requested crop changes.
                        p.detail_retried = true;
                        worker.detail(id, Some(request));
                    }
                }
                Msg::Thumb { path, edge, stamp, image, .. } => {
                    if let Some(p) = &mut r.t.photo {
                        p.thumbs.finish(path, edge, stamp, image);
                    }
                }
            }
        });
    }

    /// The whole photo has come for the GPU (or will not come).
    fn take_whole(&mut self, path: PathBuf, image: Option<Arc<RenderImage>>) {
        let Some(p) = self.t.photo.as_mut().filter(|p| p.path == path && p.image.is_some()) else { return };
        p.whole_coming = false;
        // (only the tab in front keeps one; a file changed since its preview was read has none)
        let image = image.filter(|im| !self.background && (im.size(0).width.0 as u32, im.size(0).height.0 as u32) == p.size);
        trace::zoom(|| format!("whole photo {}", if image.is_some() { "came" } else { "not kept" }));
        if let Some(image) = image {
            self.painted.take();
            if let Some(old) = p.whole.replace(photos::Whole::new(image)) {
                self.to_drop.push(old.image);
            }
        }
    }

    fn set_photo(
        &mut self,
        id: u64,
        path: PathBuf,
        size: (u32, u32),
        image: Result<Arc<RenderImage>, String>,
        stamp: Option<crate::forms::FileStamp>,
        whole: bool,
    ) {
        if self.t.opening.as_ref() != Some(&path) {
            return;
        }
        let Some(p) = &mut self.t.photo else { return };
        let keep_view = p.reloading.take().is_some_and(|saved| stamp == Some(saved))
            && p.path == path && image.is_ok()
            && size == if self.t.rot % 2 == 1 { (p.size.1, p.size.0) } else { p.size };
        p.retire(&mut self.to_drop);
        if p.path.parent() != path.parent() {
            p.thumbs.clear(&mut self.to_drop);
            p.folder = Arc::new(vec![path.clone()]);
            p.index = 0;
        }
        p.thumbs.refresh(&path, stamp, &mut self.to_drop);
        p.path = path;
        p.stamp = stamp;
        p.size = size;
        (p.image, p.error) = match image { Ok(image) => (Some(image), None), Err(message) => (None, Some(message)) };
        if !keep_view { p.clean_zoom = None; }
        // (the whole photo is only kept for the tab in front: see `rest_photo`)
        p.whole_coming = whole && !self.background;
        // The same view was already presented. Treating a new worker id
        // as a newly opened image would re-centre and enlarge a clean window.
        if keep_view && !self.background && self.presented_file == Some(self.t.doc_id) {
            self.presented_file = Some(id);
        }
        self.t.doc_id = id;
        self.t.opening = None;
        self.t.rot = if keep_view { 0 } else { self.positions.photo_rot(&p.path, stamp) };
        if p.image.is_some() && !self.background {
            self.positions.set_photo(&p.path, self.t.rot, stamp);
        }
        // The previous GPU acknowledgement belongs to the old texture.
        // If the tab was hidden and restored while it opened, its native
        // pass was parked and the switch could not yet request a new one.
        if !self.background {
            self.painted.take();
            self.want_whole();
        }
        if keep_view { return; }
        self.t.first_page_shown = false;
        if !self.background { self.zoom_glide = None; }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_photo_replies_cannot_refill_a_closed_or_resized_strip() {
        let folder = vec![PathBuf::from("first"), PathBuf::from("second")];
        let mut cache = PhotoThumbs::default();
        let mut retired = vec![];
        assert_eq!(cache.requests(&folder, vec![1, 0, 1], 96, &mut retired), Some(folder.clone()));
        assert_eq!(cache.requests(&folder, vec![0, 1], 144, &mut retired), Some(folder.clone()));
        cache.finish(folder[0].clone(), 96, None, None);
        assert_eq!(cache.pending.len(), 2);
        cache.finish(folder[0].clone(), 144, None, None);
        assert!(cache.requests(&folder, vec![0, 1], 144, &mut retired).is_none());
        assert!(cache.requests(&folder, vec![1], 144, &mut retired).is_none());
        assert_eq!(cache.requests(&folder, vec![0], 144, &mut retired), Some(vec![folder[0].clone()]));
        assert!(cache.cancel());
        cache.finish(folder[0].clone(), 144, None, None);
        assert!(cache.pending.is_empty() && cache.failed.is_empty());
    }

    #[test]
    fn one_row_viewports_still_evict_and_keep_the_visible_thumbnail() {
        let folder: Vec<_> = (0..200).map(|i| PathBuf::from(format!("{i}"))).collect();
        let mut cache = PhotoThumbs { edge: 100, ..Default::default() };
        let image = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(image::RgbaImage::new(1, 1))]));
        let mut retired = vec![];
        for (i, path) in folder.iter().enumerate() {
            assert!(cache.requests(&folder, vec![i], 100, &mut retired).is_some());
            cache.finish(path.clone(), 100, None, Some(image.clone()));
            assert!(cache.get(path).is_some());
            assert!(cache.images.len() <= 49);
        }
        assert_eq!(retired.len() + cache.images.len(), 200);
    }
}
