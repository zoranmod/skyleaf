//! A document's outline ("Contents") and where its entries and links point.

use super::*;

impl Document<'_> {
    /// The document's outline (its bookmarks, "Contents"), flattened in reading order with each
    /// entry's depth. Bounded (depth 8, 5000 entries, each bookmark once) against odd files.
    /// Where on its page an entry points is only estimated: see `outline_step`.
    pub fn outline(&self, doc: u64) -> OutlineJob {
        let api = self.api;
        let mut out = vec![];
        let mut heights = vec![];
        let mut seen = HashSet::new();
        // (bookmark, depth): a stack of next siblings to visit, deepest first
        let mut stack = vec![(unsafe { (api.bm_first)(self.raw, std::ptr::null_mut()) }, 0u8)];
        let mut visited = 0;
        while let Some((bm, depth)) = stack.pop() {
            if bm.is_null() || !seen.insert(bm as usize) || out.len() >= 5000 {
                continue;
            }
            // (bookmarks without titles count too: a file can't keep the thread busy with them)
            visited += 1;
            if visited > 20_000 {
                break;
            }
            unsafe {
                stack.push(((api.bm_next)(self.raw, bm), depth));
                if depth < 8 {
                    stack.push(((api.bm_first)(self.raw, bm), depth + 1));
                }
                let n = (api.bm_title)(bm, std::ptr::null_mut(), 0);
                let n = if n as u64 > MAX_TEXT_BYTES { 0 } else { n };
                let mut buf = vec![0u16; (n as usize).div_ceil(2)];
                if n >= 2 {
                    (api.bm_title)(bm, buf.as_mut_ptr() as *mut c_void, n);
                }
                while buf.last() == Some(&0) {
                    buf.pop();
                }
                let title = String::from_utf16_lossy(&buf).split_whitespace().collect::<Vec<_>>().join(" ");
                let mut dest = (api.bm_dest)(self.raw, bm);
                if dest.is_null() {
                    let action = (api.bm_action)(bm);
                    if !action.is_null() && (api.action_type)(action) == 1 {
                        dest = (api.action_dest)(self.raw, action);
                    }
                }
                if !title.is_empty() {
                    let place = dest_place(api, self.raw, &self.pages, dest);
                    if let Some((page, Some(y))) = place {
                        heights.push((out.len(), page, y));
                    }
                    let target = place.map(|(page, y)| crate::select::Target::Page { page, y: y.map(|y| plain_frac(y, self.height(page))) });
                    out.push(OutlineItem { title, depth, target });
                }
            }
        }
        OutlineJob { doc, items: out, heights, next: 0 }
    }

    /// Works out more of the exact places of an outline (each new page is loaded for it), for
    /// about 10 ms. True when all are known.
    pub fn outline_step(&mut self, job: &mut OutlineJob) -> bool {
        let started = Instant::now();
        while let Some(&(item, page, y)) = job.heights.get(job.next) {
            if started.elapsed() >= Duration::from_millis(10) { return false; }
            let y = self.geo.y_frac(self.api, self.raw, page, y, self.pages[page as usize].1.max(1.0));
            job.items[item].target = Some(crate::select::Target::Page { page, y: Some(y) });
            job.next += 1;
        }
        true
    }

    fn height(&self, page: u32) -> f32 {
        self.pages.get(page as usize).map_or(1.0, |p| p.1.max(1.0))
    }
}

/// An outline on its way: a slice of it at a time.
pub struct OutlineJob {
    pub(super) doc: u64,
    pub(super) items: Vec<OutlineItem>,
    /// The entries whose height on the page the file gives: which, its page and the height.
    pub(super) heights: Vec<(usize, u32, f32)>,
    pub(super) next: usize,
}

/// Where a destination points: its page and how far down it (0..1), if the file says.
pub(super) fn dest_target(api: &Api, raw: FDoc, sizes: &[(f32, f32)], dest: FDest, geo: &mut DestGeo) -> Option<crate::select::Target> {
    let (page, y) = dest_place(api, raw, sizes, dest)?;
    let y = y.map(|y| geo.y_frac(api, raw, page, y, sizes[page as usize].1.max(1.0)));
    Some(crate::select::Target::Page { page, y })
}

/// Its page and the height there, in PDF coordinates.
fn dest_place(api: &Api, raw: FDoc, sizes: &[(f32, f32)], dest: FDest) -> Option<(u32, Option<f32>)> {
    if dest.is_null() {
        return None;
    }
    let page = unsafe { (api.dest_page)(raw, dest) };
    if page < 0 || page as usize >= sizes.len() {
        return None;
    }
    let (mut hx, mut hy, mut hz) = (0, 0, 0);
    let (mut x, mut y, mut z) = (0.0f32, 0.0f32, 0.0f32);
    let ok = unsafe { (api.dest_location)(dest, &mut hx, &mut hy, &mut hz, &mut x, &mut y, &mut z) } != 0;
    Some((page as u32, (ok && hy != 0).then_some(y)))
}

/// A height in PDF coordinates as a share of a plain page, from the top.
fn plain_frac(y: f32, h: f32) -> f32 {
    1.0 - (y / h).clamp(0.0, 1.0)
}

/// How far down a page (0..1, the page as shown) a height in its PDF coordinates is: through the
/// page's own crop box and turn, so the page is loaded for it (once per page, a few hundred at
/// most; past that the plain proportion).
#[derive(Default)]
pub(super) struct DestGeo {
    pub(super) pages: HashMap<u32, Option<(f32, f32)>>,
}

impl DestGeo {
    pub(super) fn y_frac(&mut self, api: &Api, raw: FDoc, page: u32, y: f32, h: f32) -> f32 {
        let plain = plain_frac(y, h);
        if self.pages.len() >= 300 && !self.pages.contains_key(&page) {
            return plain;
        }
        let m = *self.pages.entry(page).or_insert_with(|| unsafe {
            let p = (api.load_page)(raw, page as i32);
            if p.is_null() {
                return None;
            }
            let (sx, sy) = (10_000, 10_000);
            let at = |py: f64| {
                let (mut dx, mut dy) = (0, 0);
                (api.page_to_device)(p, 0, 0, sx, sy, 0, 0.0, py, &mut dx, &mut dy);
                dy as f32 / sy as f32
            };
            let (a, b) = (at(0.0), at(1000.0));
            (api.close_page)(p);
            Some((a, (b - a) / 1000.0))
        });
        match m {
            Some((a, k)) => (a + k * y).clamp(0.0, 1.0),
            None => plain,
        }
    }
}

/// One entry of the outline ("Contents").
#[derive(Clone, Debug, PartialEq)]
pub struct OutlineItem {
    pub title: String,
    pub depth: u8,
    pub target: Option<crate::select::Target>,
}
