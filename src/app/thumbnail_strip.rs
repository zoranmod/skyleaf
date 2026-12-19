//! The clean thumbnail strip. The native surface and the space between sheets are transparent.

use std::cell::RefCell;

use gpui::{ListAlignment, ListOffset, ListState, list};

use super::*;

pub(super) const WIDTH: f32 = 124.0;
const MAX_HEIGHT: f32 = 132.0;
/// The space between sheets: room for the plate round the page shown (6 beyond it, Preview's).
const ROW_GAP: f32 = 14.0;
const INSET: f32 = 8.0;
const SWITCH_HEIGHT: f32 = 21.0;
/// The page number under each sheet in the sidebar, and the gap above it (Preview's plate holds
/// both).
const NUMBER_HEIGHT: f32 = 16.0;
const NUMBER_GAP: f32 = 4.0;

pub(super) struct SheetList {
    rows: ListState,
    dimensions: (usize, u32, bool, bool),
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
            let row_height = (width - INSET * 2.).clamp(1., 93.) + 9.;
            let height = (photo.folder.len() as f32 * row_height + INSET * 2.).min(available).max(1.);
            return (((available - height) * 0.5).max(0.), height);
        }
        let Some(doc) = &self.t.doc else { return (0.0, available) };
        let width = (width - 2.0 * INSET).max(1.0).floor();
        let turned = self.t.rot % 2 == 1;
        let mut pages_height = 2.0 * INSET;
        for &page in doc.pages.iter() {
            pages_height += sheet_size(page, turned, width).1 + ROW_GAP;
            if pages_height >= available {
                break;
            }
        }
        let count = self.t.side.outline.as_ref().map_or(0, |items| items.len());
        let toc_height = 2.0 * INSET + SWITCH_HEIGHT + count as f32 * 24.0;
        let height = if self.t.side.contents && count > 0 { toc_height } else { pages_height };
        let top = ((available - pages_height.max(toc_height)) * 0.5).max(0.0);
        (top, height.min(available).max(1.0))
    }

    /// A clean sheet has no card beneath it. Its bitmap owns the same corner radius as
    /// the paper and the current-page stroke is painted on top, without resizing it.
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
        let radius = px(5.0_f32.min(w / 4.0).min(h / 4.0));
        let current = i == self.current_page();
        // the sidebar numbers its pages under the sheets; clean view's free sheets keep the
        // number on the sheet, under the pointer (there is no plate to hold it)
        let numbered = self.sidebar_docked();
        let sheet = div()
            .id(("clean-sheet", i))
            .relative()
            .w(px(w))
            .h(px(h))
            .flex_none()
            .rounded(radius)
            .bg(self.paper_color())
            .shadow(vec![
                BoxShadow {
                    color: with_alpha(gpui::black(), 0.20),
                    offset: point(px(0.), px(2.)),
                    blur_radius: px(5.),
                    spread_radius: px(0.),
                },
                BoxShadow {
                    color: with_alpha(gpui::black(), 0.12),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(1.),
                    spread_radius: px(0.),
                },
            ])
            .when_some(image, |d, image| d.child(img(image).size_full().rounded(radius)))
            .child(
                div()
                    .absolute()
                    .bottom(px(4.0))
                    .right(px(4.0))
                    .px(px(4.0))
                    .rounded(px(3.0))
                    .bg(with_alpha(gpui::black(), 0.58))
                    .font_family(NUM_FONT)
                    .text_size(px(9.0))
                    .line_height(px(13.0))
                    .text_color(gpui::white())
                    .opacity(0.0)
                    .when(!numbered, |d| d.group_hover("clean-sheet", |s| s.opacity(1.0)))
                    .child((i + 1).to_string()),
            )
            .cursor(CursorStyle::PointingHand)
            .on_click(cx.listener(move |r, _: &ClickEvent, _, cx| r.go_to_page(i, cx)));
        // the page shown on the quiet in-use plate, the one under the pointer on the hover
        // tile (Preview's plate in the family's blue, Sky design D21)
        // (the single-button tile: the row's softer one came out the same as the in-use plate)
        let tile = t.hover_tile(false, true);
        let plate = div()
            .group("clean-sheet")
            .p(px(6.0))
            .flex()
            .flex_col()
            .items_center()
            .rounded(px(crate::theme::tokens::radius::CARD))
            .when(current, |d| t.in_use_tile().on(d))
            .when(!current, |d| d.hover(move |s| tile.on(s)))
            .child(sheet)
            .when(numbered, |d| {
                d.child(
                    div()
                        .mt(px(NUMBER_GAP))
                        .h(px(NUMBER_HEIGHT))
                        .font_family(NUM_FONT)
                        .text_size(px(12.0))
                        .line_height(px(NUMBER_HEIGHT))
                        .text_color(if current { t.text } else { t.text2 })
                        .when(current, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .group_hover("clean-sheet", |s| s.text_color(t.text))
                        .child((i + 1).to_string()),
                )
            });
        let extra = if numbered { NUMBER_HEIGHT + NUMBER_GAP } else { 0.0 };
        div().h(px(h + ROW_GAP + extra)).w_full().flex().justify_center().items_center().child(plate).into_any_element()
    }

    fn sheet_list(&mut self, t: &Theme, scale: f32, width: f32, height: f32, flown: bool, cx: &mut Context<Self>) -> AnyElement {
        let current = self.current_page();
        let Some(doc) = &self.t.doc else { return div().into_any_element() };
        let n = doc.pages.len();
        if n == 0 {
            return div().into_any_element();
        }
        let turned = self.t.rot % 2 == 1;
        let numbered = self.sidebar_docked();
        let key = (n, width.to_bits(), turned, numbered);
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
            let extra = if numbered { NUMBER_HEIGHT + NUMBER_GAP } else { 0.0 };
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

    fn clean_outline_rows(&self, range: std::ops::Range<usize>, t: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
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
                    .id(("clean-outline", i))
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

    pub(super) fn clean_thumbnail_strip(
        &mut self,
        t: &Theme,
        scale: f32,
        viewport: (f32, f32),
        flown: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = WIDTH.min(viewport.0).max(1.0);
        let (top, height) = if flown { (0.0, viewport.1) } else { self.strip_vertical(width, viewport.1) };
        let paper_width = (width - 2.0 * INSET).max(1.0).floor();
        let has_outline = self.t.side.outline.as_ref().is_some_and(|items| !items.is_empty());
        let contents = has_outline && self.t.side.contents;
        // Docked and glass containers animate their whole list. Floating sheets fade individually.
        let hovered = self.t.side.hovered;
        let progress = if flown && !self.clean && !self.flown_out() { 1.0 } else { self.t.side.t };
        let eased = progress * progress * (3.0 - 2.0 * progress);
        let slide = (1.0 - eased) * 15.0;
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
            uniform_list("clean-outline", count, cx.processor(move |r, range, _, cx| r.clean_outline_rows(range, &theme, cx)))
                .track_scroll(self.t.side.toc.clone())
                .size_full()
                .into_any_element()
        } else if self.t.photo.is_some() {
            self.photo_sheet_list(flown, t, scale, paper_width, cx)
        } else {
            self.sheet_list(t, scale, paper_width, (height - INSET * 2.0).max(1.0), flown, cx)
        };
        div()
            .id("clean-thumbnail-strip")
            .group("clean-thumbnail-strip")
            .occlude()
            .absolute()
            .top(px(top))
            .h(px(height))
            .left(px(if flown && !self.flyout_right() { slide } else { -slide }))
            .w(px(width))
            .py(px(INSET))
            .opacity(eased)
            .when(!flown, |d| d.on_hover(cx.listener(|r, hover: &bool, _, cx| r.side_hover(*hover, cx))))
            .child(div().size_full().when(contents, |d| d.pt(px(SWITCH_HEIGHT))).child(list))
            .when(has_outline, |d| {
                // Float the switch above the sheets without moving them when the pointer enters.
                d.child(
                    div()
                        .id("clean-outline-toggle")
                        .occlude()
                        .absolute()
                        .top(px(3.0))
                        .right(px(4.0))
                        .opacity(if hovered { 1.0 } else { 0.0 })
                        .group_hover("clean-thumbnail-strip", |s| s.opacity(1.0))
                        .hover(|s| s.opacity(1.0))
                        .h(px(SWITCH_HEIGHT))
                        .flex()
                        .items_center()
                        .px(px(7.0))
                        .rounded(px(crate::theme::tokens::radius::CONTROL))
                        .bg(with_alpha(t.pill, 0.94))
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text)
                        .cursor(CursorStyle::PointingHand)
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
    fn clean_sheets_preserve_aspect_and_follow_only_the_local_rows() {
        assert_eq!(sheet_size((200.0, 100.0), false, 108.0), (108.0, 54.0));
        assert_eq!(sheet_size((200.0, 100.0), true, 108.0), (66.0, 132.0));
        assert_eq!(sheet_size((200.0, 100.0), true, 24.0), (24.0, 48.0));
        let pages = [(200.0, 100.0); 1000];
        let top = centered(&pages, 760, false, 108.0, 5.0 * (54.0 + ROW_GAP), 0.0);
        assert_eq!((top.item_ix, top.offset_in_item), (758, px(0.0)));
    }
}
