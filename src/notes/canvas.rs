//! A note's pixels. Letters and signs are always solid; only the glass under them thins out, so
//! the desktop shows through it live. Windows has no transparent editor, so the editor and the
//! controls are drawn twice, on black and on white: the difference tells how much ink a pixel has.
use super::*;
use crate::dib::Dib;
use windows::Win32::Graphics::Dwm::{DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND, DwmEnableBlurBehindWindow};
use windows::Win32::System::Threading::GetCurrentThreadId;

/// The editor's print flags: its client area only.
const PRF_CLIENT: isize = 4;
/// Above this many pixels the work is shared between threads.
const SHARE: usize = 300_000;
const WHITE: u32 = 0x00ff_ffff;

pub(super) struct Canvas {
    /// The finished window (premultiplied).
    picture: Dib,
    /// The ink on black, then the ink itself, and the ink on white.
    black: Dib,
    white: Dib,
    /// How solid the ink is, for the whole window: the soft ground reaches past what is redrawn.
    ink: Vec<u8>,
    /// What the ink of each row was when it was last put in the picture, over the columns `span`.
    /// The editor asks for its whole area at every letter; only rows that differ are finished.
    rows: Vec<u64>,
    span: (usize, usize),
}

impl Canvas {
    fn new(w: i32, h: i32) -> Option<Self> {
        Some(Self {
            picture: Dib::new(w, h)?,
            black: Dib::new(w, h)?,
            white: Dib::new(w, h)?,
            ink: vec![0; (w * h) as usize],
            rows: vec![0; h as usize],
            span: (0, 0),
        })
    }
}

/// Lets each pixel have its own transparency, without any blur of Windows' own.
pub(super) fn per_pixel(hwnd: HWND) {
    unsafe {
        let region = CreateRectRgn(0, 0, -1, -1);
        let blur = DWM_BLURBEHIND {
            dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
            fEnable: true.into(),
            hRgnBlur: region,
            ..Default::default()
        };
        let _ = DwmEnableBlurBehindWindow(hwnd, &blur);
        let _ = DeleteObject(region.into());
    }
}

fn clip(r: RECT, to: RECT) -> RECT {
    RECT {
        left: r.left.max(to.left),
        top: r.top.max(to.top),
        right: r.right.min(to.right),
        bottom: r.bottom.min(to.bottom),
    }
}

pub(super) fn grow(r: RECT, by: i32) -> RECT {
    RECT { left: r.left - by, top: r.top - by, right: r.right + by, bottom: r.bottom + by }
}

/// The ink of one pixel, premultiplied with its solidity on top, from its two drawings. Windows
/// smooths letters per colour channel; on glass that shows as coloured edges, so ink of the
/// text's own colour is made even again, in the colour `shown`.
fn ink(on_black: u32, on_white: u32, text: u32, shown: u32) -> u32 {
    let (a, b) = (on_black & WHITE, on_white & WHITE);
    if a == 0 && b == WHITE {
        return 0;
    }
    let mut cover = [0u32; 3];
    let mut plain = true;
    for (i, c) in cover.iter_mut().enumerate() {
        let shift = i * 8;
        let (x, y, t) = (a >> shift & 255, b >> shift & 255, text >> shift & 255);
        *c = 255 - y.saturating_sub(x);
        plain &= (t * *c / 255).abs_diff(x) < 6;
    }
    let all = (cover[0] + cover[1] + cover[2]) / 3;
    if plain {
        return all << 24 | scale(shown, all);
    }
    all << 24 | (0..3).fold(0, |v, i| v | (a >> (i * 8) & 255).min(all) << (i * 8))
}

/// Every channel of `c` (and its alpha) times k / 255.
fn scale(c: u32, k: u32) -> u32 {
    if k >= 255 {
        return c;
    }
    let pair = |v: u32| {
        let v = (v & 0x00ff_00ff) * k + 0x0080_0080;
        (v + (v >> 8 & 0x00ff_00ff)) >> 8 & 0x00ff_00ff
    };
    pair(c) | pair(c >> 8) << 8
}

/// The glass of one pixel with its ink on top. `glass` is how much of the glass is there.
fn blend(paper: u32, glass: u32, ink: u32) -> u32 {
    let ground = scale(paper | 0xff00_0000, glass);
    match ink >> 24 {
        0 => ground,
        solid => ink + scale(ground, 255 - solid),
    }
}

/// The ink in `area`, softened by two box passes of radius `r`.
fn soften(ink: &[u8], (w, h): (usize, usize), area: RECT, r: usize) -> Vec<u8> {
    let (x0, y0) = (area.left as usize, area.top as usize);
    let (x1, y1) = (area.right as usize, area.bottom as usize);
    let (l, t) = (x0.saturating_sub(2 * r), y0.saturating_sub(2 * r));
    let (cw, ch) = ((x1 + 2 * r).min(w) - l, (y1 + 2 * r).min(h) - t);
    let mut a: Vec<u8> = (0..ch).flat_map(|y| ink[(t + y) * w + l..][..cw].iter().copied()).collect();
    let mut b = vec![0u8; a.len()];
    // (division by the width of the window, as a multiplication)
    let part = 65536 / (2 * r as u32 + 1) + 1;
    let mean = |sum: u16| ((u32::from(sum) * part) >> 16) as u8;
    for _ in 0..2 {
        for (from, to) in a.chunks_exact(cw).zip(b.chunks_exact_mut(cw)) {
            let mut sum: u16 = from[..r.min(cw)].iter().map(|&v| u16::from(v)).sum();
            for x in 0..cw {
                sum += from.get(x + r).map_or(0, |&v| u16::from(v));
                sum -= if x > r { u16::from(from[x - r - 1]) } else { 0 };
                to[x] = mean(sum);
            }
        }
        // down the columns, but row by row: every column's sum at once
        let mut sums = vec![0u16; cw];
        for line in b.chunks_exact(cw).take(r) {
            sums.iter_mut().zip(line).for_each(|(s, &v)| *s += u16::from(v));
        }
        for y in 0..ch {
            if y + r < ch {
                sums.iter_mut().zip(&b[(y + r) * cw..][..cw]).for_each(|(s, &v)| *s += u16::from(v));
            }
            if y > r {
                sums.iter_mut().zip(&b[(y - r - 1) * cw..][..cw]).for_each(|(s, &v)| *s -= u16::from(v));
            }
            a[y * cw..][..cw].iter_mut().zip(&sums).for_each(|(o, &s)| *o = mean(s));
        }
    }
    (y0..y1).flat_map(|y| a[(y - t) * cw + x0 - l..][..x1 - x0].iter().copied()).collect()
}

impl Note {
    /// How much of the glass is shown, 0 to 255: the slider's value, or what the text needs.
    fn glass(&self) -> u32 {
        if !self.appearance.get().glass {
            return 255;
        }
        let wanted = f32::from(self.alpha.get()) / 100.;
        (wanted.max(self.least.get()).min(1.) * 255.).round() as u32
    }

    /// Redraws `area` of the window: the editor, the controls and the glass, in one step.
    pub(super) fn compose(&self, area: RECT) {
        if !self.selected.get() || self.composing.replace(true) {
            return;
        }
        self.compose_now(area);
        self.composing.set(false);
    }

    fn compose_now(&self, area: RECT) {
        let bounds = self.bounds();
        let (w, h) = (bounds.right, bounds.bottom);
        if w < 1 || h < 1 {
            return;
        }
        let mut canvas = self.canvas.take();
        let mut area = area;
        if canvas.as_ref().is_none_or(|c| c.picture.size != (w, h)) {
            canvas = Canvas::new(w, h);
            area = bounds;
        }
        let Some(mut c) = canvas else { return };
        if self.ground_changed.replace(false) {
            c.span = (0, 0);
        }
        let radius = self.px(3).max(1);
        let area = clip(grow(area, 4 * radius), bounds);
        if area.left >= area.right || area.top >= area.bottom {
            self.canvas.replace(Some(c));
            return;
        }
        let marks = self.marks(area);
        for (dc, ground) in [(c.black.dc, 0), (c.white.dc, WHITE)] {
            unsafe {
                let saved = SaveDC(dc);
                IntersectClipRect(dc, area.left, area.top, area.right, area.bottom);
                chrome::fill(dc, area, ground << 8);
                if area.bottom > self.top() && area.top < h - self.foot() {
                    self.print(self.edit, dc);
                }
                if self.finding.get() {
                    self.print(self.find, dc);
                }
                for m in &marks {
                    m.draw(self, dc, ground << 8);
                }
                self.draw(dc);
                let _ = RestoreDC(dc, saved);
            }
        }
        unsafe {
            let _ = GdiFlush();
        }
        let done = self.merge(&mut c, area, radius as usize, &marks);
        unsafe {
            let dc = GetDC(Some(self.hwnd));
            let (aw, ah) = (done.right - done.left, done.bottom - done.top);
            if ah > 0 {
                let _ = BitBlt(dc, done.left, done.top, aw, ah, Some(c.picture.dc), done.left, done.top, SRCCOPY);
            }
            self.canvas.replace(Some(c));
            self.draw_caret(dc);
            ReleaseDC(Some(self.hwnd), dc);
        }
    }

    unsafe fn print(&self, child: HWND, dc: HDC) {
        let mut origin = POINT::default();
        unsafe {
            if !ClientToScreen(child, &mut origin).as_bool() || !ScreenToClient(self.hwnd, &mut origin).as_bool() {
                return;
            }
            let saved = SaveDC(dc);
            let mut r = RECT::default();
            let _ = GetClientRect(child, &mut r);
            IntersectClipRect(dc, origin.x, origin.y, origin.x + r.right, origin.y + r.bottom);
            let _ = SetViewportOrgEx(dc, origin.x, origin.y, None);
            SendMessageW(child, WM_PRINTCLIENT, Some(WPARAM(dc.0 as usize)), Some(LPARAM(PRF_CLIENT)));
            let _ = RestoreDC(dc, saved);
        }
    }

    /// Finishes the rows of `area` whose ink has changed. Returns what was finished.
    fn merge(&self, c: &mut Canvas, area: RECT, radius: usize, marks: &[tasks::Mark]) -> RECT {
        let (w, h) = (c.picture.size.0 as usize, c.picture.size.1 as usize);
        let (text, quieter) = (self.palette().text >> 8, self.palette().muted >> 8);
        let glass = self.glass();
        // the controls fade as a whole; the editor between them never does
        let (head, foot) = (self.top() as usize, h.saturating_sub(self.foot() as usize));
        let tools = (self.tools.get() * 255.) as u32;
        let low = if self.finding.get() || self.says_failed() {
            255
        } else if self.notice.borrow().is_some() {
            (self.notice_strength() * 255.) as u32
        } else {
            tools
        };
        let row = |y: usize| if y < head { tools } else if y >= foot { low } else { 255 };
        let (x0, x1) = (area.left as usize, area.right as usize);
        let (y0, y1) = (area.top as usize, area.bottom as usize);
        let wide = x1 - x0;
        let workers = if wide * (y1 - y0) > SHARE {
            std::thread::available_parallelism().map_or(1, |n| n.get().min(6))
        } else {
            1
        };
        let step = (y1 - y0).div_ceil(workers);
        // (a finished task is quieter, in a colour that can still be read)
        let quiet: Vec<RECT> = marks.iter().filter(|m| m.done).map(|m| m.line).collect();
        let white = &c.white.pixels()[y0 * w..y1 * w];
        let black = &mut c.black.pixels()[y0 * w..y1 * w];
        // (a narrow strip, as the scroll thumb, says nothing of the rest of its rows)
        let known = c.span == (x0, x1);
        if wide * 2 > w && !known {
            c.span = (x0, x1);
            c.rows.fill(0);
        }
        let whole = c.span == (x0, x1);
        let mut differs = vec![true; y1 - y0];
        std::thread::scope(|s| {
            let parts = black
                .chunks_mut(step * w)
                .zip(white.chunks(step * w))
                .zip(c.ink[y0 * w..y1 * w].chunks_mut(step * w))
                .zip(c.rows[y0..y1].chunks_mut(step))
                .zip(differs.chunks_mut(step));
            for (i, ((((black, white), ink_of), rows), differs)) in parts.enumerate() {
                let quiet = &quiet;
                let mut work = move || {
                    for (j, line) in black.chunks_exact_mut(w).enumerate() {
                        let y = y0 + i * step + j;
                        let k = row(y);
                        let from = quiet
                            .iter()
                            .filter(|r| (r.top..r.bottom).contains(&(y as i32)))
                            .map(|r| r.left.max(0) as usize)
                            .min()
                            .unwrap_or(usize::MAX);
                        // (never 0, which stands for a row that is not known)
                        let mut mark = 0xcbf2_9ce4_8422_2325u64;
                        for x in x0..x1 {
                            let shown = if x >= from { quieter } else { text };
                            let mut v = ink(line[x], white[j * w + x], text, shown);
                            if v != 0 {
                                v = scale(v, k);
                                mark = (mark ^ (u64::from(v) << 24 ^ x as u64)).wrapping_mul(0x0100_0000_01b3);
                            }
                            line[x] = v;
                            ink_of[j * w + x] = (v >> 24) as u8;
                        }
                        let mark = if whole { mark | 1 } else { 0 };
                        differs[j] = !whole || rows[j] != mark;
                        rows[j] = mark;
                    }
                };
                if workers > 1 { drop(s.spawn(work)) } else { work() }
            }
        });
        let Some(first) = differs.iter().position(|&d| d) else { return RECT::default() };
        let last = differs.iter().rposition(|&d| d).unwrap_or(first);
        // (the soft ground of a changed row reaches a little above and below it)
        let reach = if glass < 255 { 2 * radius } else { 0 };
        let (y1, y0) = ((y0 + last + 1 + reach).min(y1), (y0 + first).saturating_sub(reach).max(y0));
        let step = (y1 - y0).div_ceil(if wide * (y1 - y0) > SHARE { workers } else { 1 });
        let workers = (y1 - y0).div_ceil(step);
        // As the glass thins out, the text keeps a soft ground of its own.
        let hold = (255 - glass) * 215 / 255;
        let paper = self.paper.borrow();
        let solid = self.palette().surface >> 8;
        let sheet = paper.as_ref().map(|p| (p.view(), p.size.0 as usize, p.size.1 as usize));
        let columns: Option<Vec<usize>> =
            sheet.filter(|s| (s.1, s.2) != (w, h)).map(|(_, pw, _)| (x0..x1).map(|x| x * pw / w).collect());
        let picture = &mut c.picture.pixels()[y0 * w..y1 * w];
        let black = &c.black.view()[y0 * w..y1 * w];
        let (columns, solid_ink) = (&columns, &c.ink);
        std::thread::scope(|s| {
            for (i, (part, inks)) in picture.chunks_mut(step * w).zip(black.chunks(step * w)).enumerate() {
                let mut work = move || {
                    let first = y0 + i * step;
                    let band = RECT { top: first as i32, bottom: (first + part.len() / w) as i32, ..area };
                    let soft = (glass < 255).then(|| soften(solid_ink, (w, h), band, radius));
                    for (j, line) in part.chunks_exact_mut(w).enumerate() {
                        let y = y0 + i * step + j;
                        let from = sheet.map(|(p, pw, ph)| &p[(y * ph / h) * pw..][..pw]);
                        let edge_row = y == 0 || y + 1 == h;
                        for x in x0..x1 {
                            let under = match (from, columns) {
                                (Some(p), None) => p[x],
                                (Some(p), Some(c)) => p[c[x - x0]],
                                _ => solid,
                            };
                            let mut g = glass;
                            if let Some(soft) = &soft {
                                let near = u32::from(soft[j * wide + x - x0]);
                                if near > 0 {
                                    let more = (near * 5 / 2).min(255) * hold / 255;
                                    g += (255 - g) * more / 255;
                                }
                                // the sheet keeps its outline however clear it is
                                if edge_row || x == 0 || x + 1 == w {
                                    g = g.max(150);
                                }
                            }
                            line[x] = blend(under, g, inks[j * w + x]);
                        }
                    }
                };
                if workers > 1 { drop(s.spawn(work)) } else { work() }
            }
        });
        RECT { top: y0 as i32, bottom: y1 as i32, ..area }
    }

    /// The parts of the window that have to be drawn again, as Windows knows them: the title row
    /// and the foot are two thin strips, not all that lies between them.
    pub(super) fn paint(&self) {
        let mut parts = Vec::new();
        unsafe {
            let region = CreateRectRgn(0, 0, 0, 0);
            if GetUpdateRgn(self.hwnd, region, false) != RGN_ERROR {
                let size = GetRegionData(region, 0, None) as usize;
                let mut data = vec![0u32; size.div_ceil(4)];
                if size > size_of::<RGNDATAHEADER>()
                    && GetRegionData(region, size as u32, Some(data.as_mut_ptr().cast())) as usize == size
                {
                    let (count, at) = (data[2] as usize, size_of::<RGNDATAHEADER>() / 4);
                    parts.extend(data[at..].as_chunks::<4>().0.iter().take(count).map(|r| {
                        let [left, top, right, bottom] = r.map(|v| v as i32);
                        RECT { left, top, right, bottom }
                    }));
                }
            }
            let _ = DeleteObject(region.into());
            let _ = ValidateRect(Some(self.hwnd), None);
        }
        if parts.len() > 4 {
            let all = parts.iter().copied().reduce(|a, b| RECT {
                left: a.left.min(b.left),
                top: a.top.min(b.top),
                right: a.right.max(b.right),
                bottom: a.bottom.max(b.bottom),
            });
            parts = all.into_iter().collect();
        }
        for r in parts {
            self.compose(r);
        }
    }

    /// Where the editor's own caret is, in this window. Windows inverts the pixels under a caret,
    /// their transparency too, so it stays hidden and the note draws one.
    pub(super) fn follow_caret(&self) {
        let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let at = unsafe {
            if GetGUIThreadInfo(GetCurrentThreadId(), &mut info).is_err() {
                return;
            }
            let ours = info.hwndCaret == self.edit || info.hwndCaret == self.find;
            if ours && info.flags.0 & GUI_CARETBLINKING.0 != 0 {
                let _ = HideCaret(Some(info.hwndCaret));
            }
            let mut p = POINT { x: info.rcCaret.left, y: info.rcCaret.top };
            (ours
                && ClientToScreen(info.hwndCaret, &mut p).as_bool()
                && ScreenToClient(self.hwnd, &mut p).as_bool())
            .then(|| RECT {
                left: p.x,
                top: p.y,
                right: p.x + self.px(2).max(2),
                bottom: p.y + info.rcCaret.bottom - info.rcCaret.top,
            })
        };
        let old = self.caret.replace(at);
        if old == at && self.caret_on.get() {
            return;
        }
        self.caret_on.set(true);
        self.blinks.set(0);
        unsafe {
            let dc = GetDC(Some(self.hwnd));
            if old != at && let Some(r) = old {
                self.restore(dc, r);
            }
            self.draw_caret(dc);
            ReleaseDC(Some(self.hwnd), dc);
            let time = GetCaretBlinkTime();
            if at.is_some() && time != 0 && time != u32::MAX {
                SetTimer(Some(self.hwnd), CARET, time, None);
            } else {
                let _ = KillTimer(Some(self.hwnd), CARET);
            }
        }
    }

    pub(super) fn blink(&self) {
        let n = self.blinks.get() + 1;
        self.blinks.set(n);
        let on = !self.caret_on.get();
        self.caret_on.set(on);
        unsafe {
            // (as Windows does: a caret left alone stops blinking, and the note is truly idle)
            if on && n > 18 {
                let _ = KillTimer(Some(self.hwnd), CARET);
            }
            let dc = GetDC(Some(self.hwnd));
            if on {
                self.draw_caret(dc);
            } else if let Some(r) = self.caret.get() {
                self.restore(dc, r);
            }
            ReleaseDC(Some(self.hwnd), dc);
        }
    }

    /// The finished picture again, where the caret was.
    fn restore(&self, dc: HDC, r: RECT) {
        if let Some(c) = self.canvas.borrow().as_ref() {
            unsafe {
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                let _ = BitBlt(dc, r.left, r.top, w, h, Some(c.picture.dc), r.left, r.top, SRCCOPY);
            }
        }
    }

    fn draw_caret(&self, dc: HDC) {
        let Some(r) = self.caret.get().filter(|_| self.caret_on.get()) else { return };
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let Some(mut bar) = Dib::new(w, h) else { return };
        bar.pixels().fill(0xff00_0000 | self.palette().accent >> 8);
        unsafe {
            let _ = BitBlt(dc, r.left, r.top, w, h, Some(bar.dc), 0, 0, SRCCOPY);
        }
    }

    /// For a picture of the window taken by Windows or another program.
    pub(super) fn picture(&self, dc: HDC) {
        if let Some(c) = self.canvas.borrow().as_ref() {
            let (w, h) = c.picture.size;
            unsafe {
                let _ = BitBlt(dc, 0, 0, w, h, Some(c.picture.dc), 0, 0, SRCCOPY);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ink_is_found_from_two_drawings_and_loses_its_coloured_edges() {
        assert_eq!(ink(0, WHITE, 0xf3f5f8, 0xf3f5f8), 0);
        assert_eq!(ink(0xf3f5f8, 0xf3f5f8, 0xf3f5f8, 0xf3f5f8), 0xfff3_f5f8);
        // a finished task: the same letters in the quieter colour, just as solid
        assert_eq!(ink(0xf3f5f8, 0xf3f5f8, 0xf3f5f8, 0xb3bbc6), 0xffb3_bbc6);
        // a letter's edge, smoothed per channel: 40, 50 and 60 % of ink
        let text = 0x00f3_f5f8u32;
        let part = |ground: u32| {
            (0..3).fold(0, |v, i| {
                let k = [102, 127, 153][i];
                let (t, g) = (text >> (i * 8) & 255, ground >> (i * 8) & 255);
                v | (t * k / 255 + g * (255 - k) / 255) << (i * 8)
            })
        };
        let even = ink(part(0), part(WHITE), text, text);
        assert!((even >> 24).abs_diff(127) < 3);
        assert!((even & 255).abs_diff(even >> 16 & 255) < 5);
        // another colour (an emoji, a button) stays what it is
        assert_eq!(ink(0x2466c9, 0x2466c9, text, 0xb3bbc6), 0xff24_66c9);
    }

    #[test]
    fn text_is_solid_whatever_the_glass() {
        for glass in [0, 40, 255] {
            assert_eq!(blend(0x30343a, glass, 0xfff3_f5f8), 0xfff3_f5f8);
        }
        assert_eq!(blend(0x30343a, 255, 0), 0xff30_343a);
        assert_eq!(blend(0x30343a, 0, 0), 0);
        let half = blend(0xffffff, 128, 0);
        assert_eq!(half, 0x8080_8080);
    }

    #[test]
    fn the_soft_ground_is_the_same_however_little_is_redrawn() {
        let (w, h) = (60usize, 40usize);
        let ink: Vec<u8> = (0..w * h).map(|i| if i % 7 == 0 || i % 11 < 3 { 255 } else { 0 }).collect();
        let whole = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
        let all = soften(&ink, (w, h), whole, 3);
        let part = RECT { left: 20, top: 9, right: 41, bottom: 30 };
        let some = soften(&ink, (w, h), part, 3);
        for y in 9..30 {
            for x in 20..41 {
                assert_eq!(some[(y - 9) * 21 + x - 20], all[y * w + x]);
            }
        }
    }
}
