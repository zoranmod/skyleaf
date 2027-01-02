//! Geometry belongs to the sheet. Never measure a whole book to fit one screen.
//! Only a deliberate resize adds ordinary files to this independent, bounded
//! placement history. Nothing here opens files, saves drafts or opts into startup.
use super::*;
use crate::profile;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

const RECENT: usize = 128;
const SAMPLE_LIMIT: usize = 65536;
const HISTORY: &str = "text-windows.txt";

#[derive(Default)]
pub(super) struct Frame {
    pub(super) manual: Cell<bool>,
    previous: Cell<Option<RECT>>,
    sizing: Cell<bool>,
    opening: Cell<Option<RECT>>,
}

#[derive(Clone, Copy, Debug)]
struct Metrics {
    work: RECT,
    dpi: i32,
    advance: i32,
    line: i32,
}

fn width(r: RECT) -> i32 {
    r.right.saturating_sub(r.left)
}
fn height(r: RECT) -> i32 {
    r.bottom.saturating_sub(r.top)
}
fn px(dpi: i32, n: i32) -> i32 {
    (n * dpi + 48) / 96
}

fn constrain(r: RECT, area: RECT) -> RECT {
    let w = width(r).min(width(area));
    let h = height(r).min(height(area));
    let left = r.left.clamp(area.left, area.right - w);
    let top = r.top.clamp(area.top, area.bottom - h);
    RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

fn resized(r: RECT, area: RECT, size: (i32, i32)) -> RECT {
    let (w, h) = size;
    let left = r.left + (width(r) - w) / 2;
    let top = r.top + (height(r) - h) / 2;
    constrain(
        RECT {
            left,
            top,
            right: left + w,
            bottom: top + h,
        },
        area,
    )
}

impl Metrics {
    fn margins(self) -> i32 {
        2 * px(self.dpi, chrome::READING_MARGIN)
    }
    fn height_limit(self) -> i32 {
        (height(self.work) * 85 / 100).max(1)
    }
    fn rows(self) -> usize {
        ((self.height_limit() - self.margins()) / self.line + 1).max(1) as usize
    }
    fn sample_limit(self) -> usize {
        // A narrow letter takes about a third of an average advance. Include
        // a partial line at the end to distinguish a full page from overflow.
        self.rows()
            .saturating_mul((width(self.work) / (self.advance / 3).max(1) + 1) as usize)
            .min(SAMPLE_LIMIT)
    }
    fn size(self, text: &[u16], truncated: bool, mut measure: impl FnMut(&[u16]) -> i32) -> (i32, i32) {
        let pad = self.margins();
        let min_w = px(self.dpi, 536).min(width(self.work));
        let max_w = (width(self.work) * 60 / 100).max(min_w);
        let comfortable = (self.advance * 80 + pad).clamp(min_w, max_w);
        let max_h = self.height_limit();
        let min_h = px(self.dpi, 382).min(max_h);
        let mut lengths = Vec::new();
        let mut wide = comfortable;
        for line in text.split(|&u| u == 13).take(self.rows()) {
            // Even a single 4 MiB line has a strictly bounded measurement cost.
            let measured = if line.len() > 2048 { i32::MAX / 2 } else { measure(line) };
            wide = wide.max((measured + pad + px(self.dpi, 8)).min(max_w));
            lengths.push(measured);
        }
        if truncated || lengths.len() >= self.rows() {
            return (wide, max_h);
        }
        let run = (wide - pad - px(self.dpi, 8)).max(1);
        let mut rows = 0;
        for length in lengths {
            rows += (1 + length.saturating_sub(1) / run).max(1);
            if rows >= self.rows() as i32 {
                return (wide, max_h);
            }
        }
        let h = rows * self.line + pad + px(self.dpi, 4);
        (wide, h.clamp(min_h, max_h))
    }
}

fn monitor(m: HMONITOR) -> Option<RECT> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    (unsafe { GetMonitorInfoW(m, &mut info) }.as_bool() && width(info.rcWork) > 0 && height(info.rcWork) > 0)
        .then_some(info.rcWork)
}

fn history_entry(line: &str) -> Option<(&str, RECT, u32)> {
    let mut fields = line.splitn(6, '\t');
    let mut number = || fields.next()?.parse::<i32>().ok();
    let (left, top, w, h, dpi) = (number()?, number()?, number()?, number()?, number()?);
    if !(1..=100_000).contains(&w) || !(1..=100_000).contains(&h) || !(48..=960).contains(&dpi) {
        return None;
    }
    let r = RECT {
        left,
        top,
        right: left.checked_add(w)?,
        bottom: top.checked_add(h)?,
    };
    Some((fields.next()?, r, dpi as u32))
}

fn merge(old: &str, key: &str, r: RECT, dpi: u32) -> String {
    let mut result = format!("{}\t{}\t{}\t{}\t{}\t{}\n", r.left, r.top, width(r), height(r), dpi, key);
    for line in old
        .lines()
        .filter(|l| history_entry(l).is_some_and(|(path, _, _)| path != key))
        .take(RECENT - 1)
    {
        result.push_str(line);
        result.push('\n');
    }
    result
}

fn ordinary_key(n: &Note) -> Option<String> {
    if n.draft_saved.get() {
        return None;
    }
    let path = n.path.borrow();
    let key = path.as_ref()?.to_str()?.to_lowercase();
    (!key.contains(['\t', '\n', '\r'])).then_some(key)
}

fn saved(n: &Note) -> Option<RECT> {
    let key = ordinary_key(n)?;
    let list = std::fs::read_to_string(profile::path(HISTORY)?).ok()?;
    let (_, r, dpi) = list
        .lines()
        .filter_map(history_entry)
        .find(|(name, _, _)| *name == key)?;
    let m = unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) };
    let area = monitor(m)?;
    let (mut d, mut dy) = (dpi, dpi);
    let _ = unsafe { GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut d, &mut dy) };
    let scale = |v: i32| ((i64::from(v) * i64::from(d) + i64::from(dpi) / 2) / i64::from(dpi)) as i32;
    let w = scale(width(r)).max(px(d as i32, 260));
    let h = scale(height(r)).max(px(d as i32, 150));
    Some(constrain(
        RECT {
            right: r.left.saturating_add(w),
            bottom: r.top.saturating_add(h),
            ..r
        },
        area,
    ))
}

fn free(hwnd: HWND) -> bool {
    !unsafe { IsZoomed(hwnd) }.as_bool() && !unsafe { IsIconic(hwnd) }.as_bool() && !crate::app::arranged(hwnd)
}

impl Note {
    fn target_size(&self, window: HWND) -> Option<(RECT, (i32, i32))> {
        let work = monitor(unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) })?;
        let dpi = unsafe { GetDpiForWindow(window) }.max(96) as i32;
        let size = ((dpi * self.zoom.get() + 300) / 600).max(1); // 12 point text
        let font = chrome::Font::new(size, 400);
        let dc = unsafe { GetDC(Some(window)) };
        if dc.0.is_null() {
            return None;
        }
        let old = unsafe { SelectObject(dc, font.0.into()) };
        let measure = |s: &[u16]| {
            if s.is_empty() {
                return 0;
            }
            let mut result = SIZE::default();
            let _ = unsafe { GetTextExtentPoint32W(dc, s, &mut result) };
            result.cx + s.iter().filter(|&&v| v == 9).count() as i32 * size * 2
        };
        let words: Vec<u16> = "The quick brown fox jumps over the lazy dog. 0123456789"
            .encode_utf16()
            .collect();
        let count = words.len() as i32;
        let mut tm = TEXTMETRICW::default();
        let _ = unsafe { GetTextMetricsW(dc, &mut tm) };
        let metrics = Metrics {
            work,
            dpi,
            advance: ((measure(&words) + count / 2) / count).max(1),
            // Mirrors RichEdit's PARAFORMAT2 25/20 line spacing.
            line: ((tm.tmHeight.max(size) * 5 + 3) / 4).max(1),
        };
        let limit = metrics.sample_limit();
        let mut text = vec![0u16; limit + 1];
        let mut range = TEXTRANGEW {
            chrg: CHARRANGE {
                cpMin: 0,
                cpMax: limit as i32,
            },
            lpstrText: windows::core::PWSTR(text.as_mut_ptr()),
        };
        let length = self
            .send(EM_GETTEXTRANGE, 0, &mut range as *mut _ as isize)
            .clamp(0, limit as isize) as usize;
        let size = if length == 0 {
            (px(dpi, 536).min(width(work)), px(dpi, 382).min(height(work)))
        } else {
            metrics.size(&text[..length], length == limit, measure)
        };
        unsafe {
            SelectObject(dc, old);
            ReleaseDC(Some(window), dc);
        }
        Some((work, size))
    }

    fn place_sheet(&self, rect: RECT) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                rect.left,
                rect.top,
                width(rect),
                height(rect),
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
    }

    /// Called once, before ShowWindow. A new tab's frame is installed by take_frame.
    pub(super) fn size_before_show(&self, parent: Option<&Note>) {
        if self.path.borrow().is_none() || self.draft_saved.get() {
            return;
        }
        if let Some(current) = parent {
            if current.frame.manual.get() || !free(current.hwnd) {
                return;
            }
            if let Some((work, (w, h))) = self.target_size(current.hwnd) {
                let r = tabs::rect(current.hwnd);
                if w > width(r) || h > height(r) {
                    self.frame
                        .opening
                        .set(Some(resized(r, work, (width(r).max(w), height(r).max(h)))));
                }
            }
        } else if let Some(bounds) = saved(self) {
            self.frame.manual.set(true);
            self.place_sheet(bounds);
            // A DPI transition may have changed the first suggested rectangle.
            if tabs::rect(self.hwnd) != bounds {
                self.place_sheet(bounds);
            }
        } else if let Some((work, size)) = self.target_size(self.hwnd) {
            self.place_sheet(resized(tabs::rect(self.hwnd), work, size));
        }
    }

    pub(super) fn tab_bounds(&self, previous: &Note) -> RECT {
        self.frame
            .manual
            .set(previous.frame.manual.get() || !free(previous.hwnd));
        self.frame.previous.set(previous.frame.previous.get());
        self.frame.opening.take().unwrap_or_else(|| tabs::rect(previous.hwnd))
    }

    pub(super) fn fit_sheet(&self) {
        if !free(self.hwnd) {
            return;
        }
        if let Some(prior) = self.frame.previous.take() {
            let work = monitor(unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) }).unwrap_or(prior);
            self.place_sheet(constrain(prior, work));
        } else if let Some((work, size)) = self.target_size(self.hwnd) {
            let r = tabs::rect(self.hwnd);
            self.frame.previous.set(Some(r));
            self.place_sheet(resized(r, work, size));
        }
        self.remember();
    }

    pub(super) fn track_placement(&self, msg: u32) {
        match msg {
            WM_SIZING => self.frame.sizing.set(true),
            WM_EXITSIZEMOVE => {
                let resized = self.frame.sizing.replace(false);
                if !free(self.hwnd) {
                    return;
                }
                if resized {
                    self.frame.manual.set(true);
                    self.frame.previous.set(None);
                }
                if !self.frame.manual.get() || self.frame.previous.get().is_some() {
                    return;
                }
                let Some(file) = profile::path(HISTORY) else { return };
                let r = tabs::rect(self.hwnd);
                let dpi = unsafe { GetDpiForWindow(self.hwnd) };
                let names: Vec<_> = self.members().iter().filter_map(|n| ordinary_key(n)).collect();
                if !names.is_empty() {
                    let _ = profile::update(&file, |old| {
                        let list = names
                            .iter()
                            .fold(old.to_owned(), |list, name| merge(&list, name, r, dpi));
                        (list, ())
                    });
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics(dpi: i32, zoom: i32) -> Metrics {
        let scale = |n| n * dpi * zoom / 9600;
        Metrics {
            dpi,
            work: RECT {
                right: px(dpi, 1920),
                bottom: px(dpi, 1040),
                ..RECT::default()
            },
            advance: scale(8),
            line: scale(24),
        }
    }
    fn measure(m: Metrics, text: &str) -> (i32, i32) {
        let units: Vec<_> = text.encode_utf16().collect();
        m.size(&units, false, |line| line.len() as i32 * m.advance)
    }

    #[test]
    fn files_fit_once_across_dpis_and_text_sizes() {
        for dpi in [96, 144, 192] {
            for zoom in [50, 75, 100, 125, 150] {
                let m = metrics(dpi, zoom);
                let brief = measure(m, &"short\r".repeat(5));
                let readme = measure(m, &"Read this\r".repeat(60));
                let log = measure(m, &"status\r".repeat(5000));
                let code = measure(m, &"a".repeat(4096));
                assert_eq!(brief.1, px(dpi, 382));
                assert!(brief.0 >= px(dpi, 536));
                assert!(readme.1 > brief.1 && readme.1 <= m.height_limit());
                assert_eq!(log.1, m.height_limit());
                assert_eq!(code.0, width(m.work) * 60 / 100);
            }
        }
    }

    #[test]
    fn only_a_screenful_is_measured() {
        let m = metrics(96, 100);
        let log: Vec<u16> = "line\r".repeat(840_000).encode_utf16().take(m.sample_limit()).collect();
        let mut seen = 0;
        let size = m.size(&log, true, |_| {
            seen += 1;
            20
        });
        assert_eq!(size.1, m.height_limit());
        assert_eq!(seen, m.rows());
        assert!(m.sample_limit() <= SAMPLE_LIMIT);
    }

    #[test]
    fn small_and_offset_displays_keep_the_entire_frame() {
        let work = RECT {
            left: -720,
            top: 20,
            right: 0,
            bottom: 400,
        };
        let m = Metrics {
            work,
            ..metrics(144, 100)
        };
        let size = measure(m, &"line\r".repeat(60));
        assert_eq!(size, (720, 323));
        assert_eq!(
            resized(RECT::default(), work, size),
            RECT {
                left: -720,
                top: 20,
                right: 0,
                bottom: 343
            }
        );
    }

    #[test]
    fn placement_history_replaces_duplicates_and_drops_the_oldest() {
        let r = RECT {
            left: -360,
            top: 5,
            right: 230,
            bottom: 490,
        };
        let mut list = String::new();
        for i in 0..=RECENT {
            list = merge(&list, &format!("file{i}.txt"), r, 144);
        }
        list = merge(&list, "file2.txt", r, 192);
        assert_eq!(list.lines().count(), RECENT);
        assert!(!list.contains("file0.txt"));
        assert_eq!(list.matches("file2.txt").count(), 1);
        assert_eq!(history_entry(list.lines().next().unwrap()), Some(("file2.txt", r, 192)));
        assert!(history_entry("999999999\tbroken").is_none());
    }
}
