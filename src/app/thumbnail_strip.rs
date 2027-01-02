//! The same numbered thumbnails follow a document in its external strip,
//! docked column and explicit fallback when the work area is blocked.

use std::cell::RefCell;

use gpui::{ListAlignment, ListOffset, ListState, list};

use super::*;

pub(super) const WIDTH: f32 = 112.;
const MAX_HEIGHT: f32 = 96.;
const ROW_GAP: f32 = 8.;
const INSET: f32 = 12.;
const SWITCH_HEIGHT: f32 = 28.;
const NUMBER_HEIGHT: f32 = 16.;
const NUMBER_GAP: f32 = 4.;

pub(super) fn photo_row_height(width: f32) -> f32 {
    width.min(56.) + ROW_GAP + NUMBER_HEIGHT + NUMBER_GAP
}

pub(super) fn thumbnail_number(index: usize, current: bool, t: &Theme) -> Div {
    div().mt(px(NUMBER_GAP)).h(px(NUMBER_HEIGHT)).flex_none().font_family(NUM_FONT)
        .text_size(px(11.)).line_height(px(NUMBER_HEIGHT))
        .text_color(if current { t.accent_fg } else { t.text2 })
        .child((index + 1).to_string())
}

pub(super) struct SheetList {
    rows: ListState,
    dimensions: (usize, u32, bool),
    followed: Option<usize>,
}

fn sheet_size((w, h): (f32, f32), turned: bool, width: f32) -> (f32, f32) {
    let (w, h) = if turned { (h, w) } else { (w, h) };
    let k = (width / w.max(1.0)).min(MAX_HEIGHT / h.max(1.0));
    ((w * k).round().max(1.0), (h * k).round().max(1.0))
}

/// Follow the document without measuring the entire list. Only the half-viewport before
/// the current sheet is needed, even when the reader jumps straight to the last page.
fn centered(pages: &[(f32, f32)], current: usize, turned: bool, width: f32, height: f32, extra: f32) -> ListOffset {
    let row_height = |i| sheet_size(pages[i], turned, width).1 + ROW_GAP + extra;
    let mut i = current;
    let mut remaining = ((height - row_height(i)) * 0.5).max(0.0);
    while remaining > 0.0 && i > 0 {
        i -= 1;
        remaining -= row_height(i);
    }
    ListOffset { item_ix: i, offset_in_item: px((-remaining).max(0.0)) }
}

impl Reader {
    /// Keep a short document's transparent window and inline hitbox just tall enough for its
    /// contents. Both views share a top edge so their hover switch stays under the pointer.
    pub(super) fn strip_vertical(&self, width: f32, available: f32) -> (f32, f32) {
        if let Some(photo) = &self.t.photo {
            let row_height = photo_row_height((width - INSET * 2.).clamp(1., 80.));
            let height = (photo.folder.len() as f32 * row_height + INSET * 2.).min(available).max(1.);
            return (((available - height) * 0.5).max(0.), height);
        }
        let Some(doc) = &self.t.doc else { return (0.0, available) };
        let width = (width - 2.0 * INSET).max(1.0).floor();
        let turned = self.t.rot % 2 == 1;
        let count = self.t.side.outline.as_ref().map_or(0, |items| items.len());
        let mut pages_height = 2. * INSET + if count > 0 { SWITCH_HEIGHT } else { 0. };
        for &page in doc.pages.iter() {
            pages_height += sheet_size(page, turned, width).1 + ROW_GAP + NUMBER_HEIGHT + NUMBER_GAP;
            if pages_height >= available {
                break;
            }
        }
        let toc_height = 2.0 * INSET + SWITCH_HEIGHT + count as f32 * 24.0;
        let height = if self.t.side.contents && count > 0 { toc_height } else { pages_height };
        let top = ((available - pages_height.max(toc_height)) * 0.5).max(0.0);
        (top, height.min(available).max(1.0))
    }

    /// Keep the current-page outline outside the bitmap so changing pages
    /// never changes the preview's raster dimensions.
    fn sheet_row(
        &mut self,
        i: usize,
        width: f32,
        scale: f32,
        t: &Theme,
        missing: &mut Vec<ThumbnailRequest>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(page) = self.t.doc.as_ref().and_then(|d| d.pages.get(i)).copied() else {
            return div().into_any_element();
        };
        let (w, h) = sheet_size(page, self.t.rot % 2 == 1, width);
        let device = ((w * scale).round().max(1.0) as i32, (h * scale).round().max(1.0) as i32);
        let image = self.thumbnail_image(i, device, self.look(), missing);
        let radius = px(2.0_f32.min(w / 4.).min(h / 4.));
        let current = i == self.current_page();
        let tile = t.hover_tile(false, true);
        let sheet = div()
            .relative().w(px(w)).h(px(h)).flex_none().rounded(radius)
            .bg(self.paper_color())
            .shadow(vec![BoxShadow {
                color: with_alpha(gpui::black(), 0.16),
                offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.),
            }])
            .when_some(image, |d, image| d.child(img(image).size_full().rounded(radius)));
        div().id(("pdf-thumbnail", i))
            .h(px(h + ROW_GAP + NUMBER_HEIGHT + NUMBER_GAP))
            .w_full().flex().flex_col().justify_center().items_center()
            .cursor(CursorStyle::PointingHand)
            .child(div().p(px(1.)).border_2().rounded(px(4.)).flex_none()
                .border_color(if current { t.lit } else { gpui::transparent_black() })
                .when(!current, |d| d.hover(move |s| tile.on(s)))
                .child(sheet))
            .child(thumbnail_number(i, current, t))
            .on_click(cx.listener(move |r, _: &ClickEvent, _, cx| r.go_to_page(i, cx)))
            .into_any_element()
    }

    fn sheet_list(&mut self, t: &Theme, scale: f32, width: f32, height: f32, flown: bool, cx: &mut Context<Self>) -> AnyElement {
        let current = self.current_page();
        let Some(doc) = &self.t.doc else { return div().into_any_element() };
        let n = doc.pages.len();
        if n == 0 {
            return div().into_any_element();
        }
        let turned = self.t.rot % 2 == 1;
        let key = (n, width.to_bits(), turned);
        let sheets = self.t.side.sheets.get_or_insert_with(|| SheetList {
            rows: ListState::new(n, ListAlignment::Top, px(MAX_HEIGHT)),
            dimensions: key,
            followed: None,
        });
        if sheets.dimensions != key {
            let top = sheets.rows.logical_scroll_top();
            sheets.rows.reset(n);
            sheets.rows.scroll_to(top);
            sheets.dimensions = key;
            sheets.followed = None;
        }
        if !self.t.side.hovered && sheets.followed != Some(current) {
            let extra = NUMBER_HEIGHT + NUMBER_GAP;
            sheets.rows.scroll_to(centered(&doc.pages, current.min(n - 1), turned, width, height, extra));
            sheets.followed = Some(current);
        }
        let rows = sheets.rows.clone();
        let doc_id = self.t.doc_id;
        let reader = cx.weak_entity();
        // The variable-height list asks for one visible row at a time. Submit their PDFium
        // requests as a single wish list once this frame has finished measuring and painting.
        let missing = Rc::new(RefCell::new(Vec::new()));
        let requests = missing.clone();
        cx.defer(move |cx| {
            let _ = reader.update(cx, |r, _| {
                if r.sidebar_pref().enabled && r.t.doc_id == doc_id && r.t.side.t > 0.0 && (r.flown_out() || r.sidebar_docked()) == flown {
                    let mut batch = std::mem::take(&mut *requests.borrow_mut());
                    batch.sort_unstable_by_key(|entry: &ThumbnailRequest| entry.1);
                    batch.dedup_by_key(|entry| entry.1);
                    r.request_thumbnails(batch);
                }
            });
        });
        let theme = t.clone();
        list(rows, cx.processor(move |r, i, _, cx| r.sheet_row(i, width, scale, &theme, &mut missing.borrow_mut(), cx)))
            .size_full()
            .into_any_element()
    }

    fn outline_rows(&self, range: std::ops::Range<usize>, t: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(items) = &self.t.side.outline else { return vec![] };
        let current = self.current_section();
        range
            .filter_map(|i| items.get(i).map(|entry| (i, entry)))
            .map(|(i, entry)| {
                let target = entry.target.clone();
                let (here, tile) = (current == Some(i), t.hover_tile(false, false));
                let label = div()
                    .min_w_0()
                    .px(px(6.0))
                    .rounded(px(crate::theme::tokens::radius::MENU_ITEM))
                    .truncate()
                    .bg(with_alpha(t.pill, 0.90))
                    .text_color(t.text)
                    .font_weight(if here { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                    .when(here, |d| t.in_use_tile().on(d));
                let label = label.child(entry.title.clone());
                div()
                    .id(("thumbnail-outline", i))
                    .h(px(24.0))
                    .w_full()
                    .flex()
                    .items_center()
                    .pl(px(3.0 + entry.depth.min(3) as f32 * 5.0))
                    .pr(px(3.0))
                    .text_size(px(11.0))
                    .cursor(CursorStyle::PointingHand)
                    .child(label.when(!here, |d| d.hover(move |s| tile.on(s))))
                    .on_click(cx.listener(move |r, _: &ClickEvent, _, cx| {
                        if let Some(target) = target.clone() {
                            r.follow(target, cx);
                        }
                    }))
                    .into_any_element()
            })
            .collect()
    }

    pub(super) fn thumbnail_strip(
        &mut self,
        t: &Theme,
        scale: f32,
        viewport: (f32, f32),
        flown: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = WIDTH.min(viewport.0).max(1.0);
        let height = viewport.1;
        let paper_width = (width - 2.0 * INSET).max(1.0).floor();
        let has_outline = self.t.side.outline.as_ref().is_some_and(|items| !items.is_empty());
        let contents = has_outline && self.t.side.contents;
        let hovered = self.t.side.hovered;
        let heading = if has_outline { SWITCH_HEIGHT } else { 0. };
        let progress = if self.sidebar_docked() { 1. } else { self.t.side.t };
        let eased = progress * progress * (3. - 2. * progress);
        let slide = (1. - eased) * 15.;
        let list = if contents {
            let current = self.current_page();
            if !hovered && self.t.side.followed != Some((current, true)) {
                self.t.side.followed = Some((current, true));
                if let Some(i) = self.current_section() {
                    self.t.side.toc.scroll_to_item(i, ScrollStrategy::Center);
                }
            }
            let theme = t.clone();
            let count = self.t.side.outline.as_ref().map_or(0, |items| items.len());
            uniform_list("thumbnail-outline", count, cx.processor(move |r, range, _, cx| r.outline_rows(range, &theme, cx)))
                .track_scroll(self.t.side.toc.clone())
                .size_full()
                .into_any_element()
        } else if self.t.photo.is_some() {
            self.photo_sheet_list(flown, t, scale, paper_width.min(80.), cx)
        } else {
            self.sheet_list(t, scale, paper_width, (height - INSET * 2. - heading).max(1.), flown, cx)
        };
        div()
            .id("thumbnail-strip")
            .occlude()
            .absolute().top_0().h(px(height))
            .left(px(if flown && !self.flyout_right() { slide } else { -slide }))
            .w(px(width)).py(px(INSET))
            .child(div().size_full().pt(px(heading)).child(list))
            .when(has_outline, |d| {
                let tile = t.hover_tile(false, true);
                d.child(
                    div()
                        .id("thumbnail-outline-toggle")
                        .occlude().absolute().top(px(6.)).left(px(6.)).right(px(6.))
                        .h(px(SWITCH_HEIGHT)).flex().items_center().justify_center().gap(px(4.))
                        .rounded(px(crate::theme::tokens::radius::CONTROL))
                        .hover(move |s| tile.on(s))
                        .text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(t.text)
                        .cursor(CursorStyle::PointingHand)
                        .child(icon(if contents { "sidebar" } else { "book" }, 16., t.text2))
                        .child(if contents { "Pages" } else { "Contents" })
                        .on_click(cx.listener(|r, _: &ClickEvent, _, cx| {
                            r.t.side.contents = !r.t.side.contents;
                            r.t.side.followed = None;
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheets_preserve_aspect_and_follow_only_the_local_rows() {
        assert_eq!(sheet_size((200.0, 100.0), false, 108.0), (108.0, 54.0));
        assert_eq!(sheet_size((200.0, 100.0), true, 108.0), (48.0, 96.0));
        assert_eq!(sheet_size((200.0, 100.0), true, 24.0), (24.0, 48.0));
        let pages = [(200.0, 100.0); 1000];
        let top = centered(&pages, 760, false, 108.0, 5.0 * (54.0 + ROW_GAP), 0.0);
        assert_eq!((top.item_ix, top.offset_in_item), (758, px(0.0)));
    }
}
