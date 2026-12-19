//! A plain text field (GPUI has none built in): typing, IME, selection with mouse and keys,
//! clipboard. Adapted from GPUI's own `input` example (Apache-2.0); kept small for the search box.

use std::ops::Range;
use smallvec::SmallVec;

use gpui::{
    App, Bounds, Context, CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, GlobalElementId, Hsla, KeyBinding, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, ShapedLine, SharedString, Style, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, fill, point, prelude::*, px, relative, size,
};

actions!(
    text_input,
    [Backspace, Delete, Left, Right, SelectLeft, SelectRight, SelectAll, Home, End, Paste, Cut, Copy, Submit, SubmitBack]
);

pub const CONTEXT: &str = "TextInput";

pub fn bind_keys(cx: &mut App) {
    let c = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("ctrl-a", SelectAll, c),
        KeyBinding::new("ctrl-v", Paste, c),
        KeyBinding::new("shift-insert", Paste, c),
        KeyBinding::new("ctrl-c", Copy, c),
        KeyBinding::new("ctrl-x", Cut, c),
        KeyBinding::new("home", Home, c),
        KeyBinding::new("end", End, c),
        // (handled by whoever owns the field: search, go to page, password)
        KeyBinding::new("enter", Submit, c),
        KeyBinding::new("shift-enter", SubmitBack, c),
    ]);
}

/// Sent whenever the text changes.
pub struct Changed;
pub struct TooLong;

#[derive(Clone)]
struct Row {
    start: usize,
    line: ShapedLine,
    bounds: Bounds<Pixels>,
}

impl Row {
    fn x(&self, i: usize) -> Pixels {
        self.bounds.left() + self.line.x_for_index(i.saturating_sub(self.start).min(self.line.len()))
    }
}

fn within_limits(value: &str, limits: (usize, usize)) -> bool {
    value.encode_utf16().take(limits.0 + 1).count() <= limits.0 && value.split('\n').count() <= limits.1
}


/// `off` moved back to the start of the character it falls in, and kept within `s` (slicing a
/// string inside a character would abort the app).
fn floor_char(s: &str, off: usize) -> usize {
    let mut off = off.min(s.len());
    while !s.is_char_boundary(off) {
        off -= 1;
    }
    off
}

/// The UTF-8 offset in `s` of UTF-16 offset `units`.
fn utf16_to_utf8(s: &str, units: usize) -> usize {
    let (mut utf8, mut utf16) = (0, 0);
    for ch in s.chars() {
        if utf16 >= units {
            break;
        }
        utf16 += ch.len_utf16();
        utf8 += ch.len_utf8();
    }
    utf8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_limits_count_utf16_units_and_blank_lines() {
        assert!(within_limits("Č\nЖ", (3, 2)));
        assert!(!within_limits("Č\n😀", (3, 2)));
        assert!(!within_limits("a\n\n", (10, 2)));
    }

    #[test]
    fn offsets_stay_on_characters() {
        assert_eq!(floor_char("abあ", 3), 2);
        assert_eq!(floor_char("abあ", 99), 5);
        assert_eq!(floor_char("", 3), 0);
        // an IME selection of 1 UTF-16 unit inside "あい" is byte 3
        assert_eq!(utf16_to_utf8("あい", 1), 3);
        assert_eq!(utf16_to_utf8("a😀b", 3), 5);
    }
}

pub struct TextInput {
    focus: FocusHandle,
    pub content: SharedString,
    placeholder: SharedString,
    selected: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    rows: SmallVec<[Row; 1]>,
    scroll: Point<Pixels>,
    /// Optional UTF-16 and line limits for the PDF note editor. Other fields stay single-line.
    pub multiline: Option<(usize, usize)>,
    last_bounds: Option<Bounds<Pixels>>,
    selecting: bool,
    /// Text, placeholder, caret and selection colours (set by the owner from its theme).
    pub colors: [Hsla; 4],
    /// Shown as dots (a password).
    pub masked: bool,
}

impl EventEmitter<Changed> for TextInput {}
impl EventEmitter<TooLong> for TextInput {}

impl TextInput {
    pub fn new(placeholder: &str, cx: &mut Context<Self>) -> Self {
        TextInput {
            focus: cx.focus_handle(),
            content: SharedString::default(),
            placeholder: placeholder.to_string().into(),
            selected: 0..0,
            reversed: false,
            marked: None,
            rows: SmallVec::new(),
            scroll: Point::default(),
            multiline: None,
            last_bounds: None,
            selecting: false,
            colors: [gpui::black(), gpui::black(), gpui::black(), gpui::black()],
            masked: false,
        }
    }

    /// Replaces the text, all of it selected (as a field shows a value to type over).
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.content = text.to_string().into();
        self.scroll = Point::default();
        self.rows.clear();
        self.selected = 0..self.content.len();
        self.reversed = false;
        self.marked = None;
        cx.notify();
    }

    /// Where content offset `off` falls in the text as shown (the same, or among the dots).
    fn to_shown(&self, off: usize) -> usize {
        if self.masked { self.content[..floor_char(&self.content, off)].chars().count() * '●'.len_utf8() } else { off }
    }

    /// The content offset of shown offset `off`.
    fn from_shown(&self, off: usize) -> usize {
        if !self.masked {
            return off;
        }
        let n = off / '●'.len_utf8();
        self.content.char_indices().nth(n).map(|(i, _)| i).unwrap_or(self.content.len())
    }

    /// Selects everything (as a search box does when it's opened again).
    pub fn select_all_text(&mut self, cx: &mut Context<Self>) {
        self.selected = 0..self.content.len();
        self.reversed = false;
        cx.notify();
    }

    fn set_content(&mut self, text: String, cx: &mut Context<Self>) {
        self.content = text.into();
        cx.emit(Changed);
        cx.notify();
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected.is_empty() { self.prev(self.cursor()) } else { self.selected.start };
        self.move_to(to, cx);
    }
    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        let to = if self.selected.is_empty() { self.next(self.selected.end) } else { self.selected.end };
        self.move_to(to, cx);
    }
    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.prev(self.cursor()), cx);
    }
    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next(self.cursor()), cx);
    }
    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.select_all_text(cx);
    }
    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        let start = self.content[..self.cursor()].rfind('\n').map_or(0, |i| i + 1);
        self.move_to(start, cx);
    }
    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        let at = self.cursor();
        let end = self.content[at..].find('\n').map_or(self.content.len(), |i| at + i);
        self.move_to(end, cx);
    }
    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(self.prev(self.cursor()), cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }
    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() {
            self.select_to(self.next(self.cursor()), cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }
    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            if let Some(limits) = self.multiline {
                if text.len() > limits.0 * 4 {
                    cx.emit(TooLong);
                    return;
                }
                let plain = text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ");
                self.replace_text_in_range(None, &plain, window, cx);
                return;
            }
            let one_line = if self.masked {
                text.chars().filter(|c| *c != '\r' && *c != '\n').collect()
            } else {
                text.split_whitespace().collect::<Vec<_>>().join(" ")
            };
            self.replace_text_in_range(None, &one_line, window, cx);
        }
    }
    fn copy_selection(&self, window: &Window) -> bool {
        !self.selected.is_empty() && !self.masked && crate::backdrop::hwnd(window)
            .is_some_and(|h| crate::clipboard::text(h.0 as isize, &self.content[self.selected.clone()]))
    }
    fn copy(&mut self, _: &Copy, window: &mut Window, _: &mut Context<Self>) {
        self.copy_selection(window);
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.copy_selection(window) {
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        self.selecting = true;
        let at = self.index_at(ev.position);
        if ev.modifiers.shift {
            self.select_to(at, cx);
        } else if ev.click_count >= 2 {
            self.select_all_text(cx);
        } else {
            self.move_to(at, cx)
        }
    }
    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }
    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            self.select_to(self.index_at(ev.position), cx);
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected = offset..offset;
        cx.notify()
    }
    fn cursor(&self) -> usize {
        if self.reversed { self.selected.start } else { self.selected.end }
    }
    fn index_at(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() { return 0; }
        let Some(row) = self.rows.iter().find(|r| position.y < r.bounds.bottom()).or(self.rows.last()) else { return 0 };
        // A mouse event can arrive between an IME replacement and the next paint.
        floor_char(&self.content, self.from_shown(row.start + row.line.closest_index_for_x(position.x - row.bounds.left())))
    }
    pub fn line_break(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.multiline.is_some() {
            self.replace_text_in_range(None, "\n", window, cx);
        }
    }
    fn vertical(&mut self, ev: &gpui::KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.control || k.modifiers.alt || !matches!(k.key.as_str(), "up" | "down") { return; }
        let i = self.cursor();
        let Some(row) = self.rows.iter().rev().find(|r| r.start <= i) else { return };
        let y = if k.key == "up" { row.bounds.top() - px(1.) } else { row.bounds.bottom() + px(1.) };
        let to = self.index_at(point(row.x(i), y));
        if k.modifiers.shift { self.select_to(to, cx); } else { self.move_to(to, cx); }
        cx.stop_propagation();
    }
    fn replacement(&self, range: &Range<usize>, new: &str, cx: &mut Context<Self>) -> Option<String> {
        let value = self.content[..range.start].to_owned() + new + &self.content[range.end..];
        if self.multiline.is_some_and(|limits| !within_limits(&value, limits)) {
            cx.emit(TooLong);
            return None;
        }
        Some(value)
    }
    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.reversed {
            self.selected.start = offset
        } else {
            self.selected.end = offset
        };
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
        cx.notify()
    }
    fn prev(&self, offset: usize) -> usize {
        let offset = floor_char(&self.content, offset);
        self.content[..offset].char_indices().next_back().map(|(i, _)| i).unwrap_or(0)
    }
    fn next(&self, offset: usize) -> usize {
        let offset = floor_char(&self.content, offset);
        self.content[offset..].chars().next().map(|c| offset + c.len_utf8()).unwrap_or(self.content.len())
    }
    fn from_utf16(&self, offset: usize) -> usize {
        let (mut utf8, mut utf16) = (0, 0);
        for ch in self.content.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }
    fn to_utf16(&self, offset: usize) -> usize {
        let (mut utf16, mut utf8) = (0, 0);
        for ch in self.content.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        utf16
    }
    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.to_utf16(r.start)..self.to_utf16(r.end)
    }
    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.from_utf16(r.start)..self.from_utf16(r.end)
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(&mut self, range: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let range = self.range_from_utf16(&range);
        actual.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.selected), reversed: self.reversed })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_to_utf16(r))
    }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }
    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, new: &str, _: &mut Window, cx: &mut Context<Self>) {
        let range = range
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        let Some(text) = self.replacement(&range, new, cx) else { return };
        self.selected = range.start + new.len()..range.start + new.len();
        self.marked = None;
        self.set_content(text, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        new_selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        let Some(text) = self.replacement(&range, new, cx) else { return };
        self.marked = (!new.is_empty()).then(|| range.start..range.start + new.len());
        // (the IME's selection is in UTF-16 units of the composed text `new`, not of the field)
        self.selected = new_selected
            .as_ref()
            .map(|r| utf16_to_utf8(new, r.start) + range.start..utf16_to_utf8(new, r.end) + range.start)
            .unwrap_or_else(|| range.start + new.len()..range.start + new.len());
        self.set_content(text, cx);
        let end = self.content.len();
        self.selected = floor_char(&self.content, self.selected.start.min(end))..floor_char(&self.content, self.selected.end.min(end));
    }
    fn bounds_for_range(&mut self, range: Range<usize>, _: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let range = self.range_from_utf16(&range);
        let start = self.to_shown(range.start);
        let row = self.rows.iter().rev().find(|r| r.start <= start)?;
        Some(Bounds::from_corners(
            point(row.x(start), row.bounds.top()),
            point(row.x(self.to_shown(range.end)), row.bounds.bottom()),
        ))
    }
    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        self.last_bounds?.localize(&p)?;
        Some(self.to_utf16(self.index_at(p)))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct Prepaint {
    rows: SmallVec<[Row; 1]>,
    scroll: Point<Pixels>,
    cursor: Option<PaintQuad>,
    selection: SmallVec<[PaintQuad; 1]>,
}

impl IntoElement for TextElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = if self.input.read(cx).multiline.is_some() { relative(1.).into() } else { window.line_height().into() };
        (window.request_layout(style, [], cx), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Prepaint {
        let input = self.input.read(cx);
        let [text_color, placeholder_color, caret_color, selection_color] = input.colors;
        let content = input.content.clone();
        let selected = input.selected.clone();
        let cursor = input.cursor();
        let style = window.text_style();
        let (shown, color) = if content.is_empty() {
            (input.placeholder.clone(), placeholder_color)
        } else if input.masked {
            (SharedString::from("●".repeat(content.chars().count())), text_color)
        } else {
            (content, text_color)
        };
        let run = TextRun { len: shown.len(), font: style.font(), color, background_color: None, underline: None, strikethrough: None };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let height = window.line_height();
        let mut rows: SmallVec<[Row; 1]> = SmallVec::new();
        let mut start = 0;
        let mut top = bounds.top();
        let mut width = px(0.);
        for text in shown.split('\n') {
            let end = start + text.len();
            let marked = input.marked.as_ref().filter(|m| !input.masked && !input.content.is_empty() && m.start < end && m.end > start);
            let string = if text.len() == shown.len() { shown.clone() } else { SharedString::from(text.to_owned()) };
            let line = if let Some(m) = marked {
                let (from, to) = (m.start.max(start), m.end.min(end));
                let runs: SmallVec<[TextRun; 3]> = [
                    TextRun { len: from - start, ..run.clone() },
                    TextRun { len: to - from, underline: Some(UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false }), ..run.clone() },
                    TextRun { len: end - to, ..run.clone() },
                ].into_iter().filter(|r| r.len > 0).collect();
                window.text_system().shape_line(string, font_size, &runs, None)
            } else {
                window.text_system().shape_line(string, font_size, &[TextRun { len: text.len(), ..run.clone() }], None)
            };
            width = width.max(line.width);
            rows.push(Row { start, line, bounds: Bounds::new(point(bounds.left(), top), size(bounds.size.width, height)) });
            top += height;
            start = end + 1;
        }
        // Keep the insertion point visible even when a long line extends past the view.
        let at = input.to_shown(cursor);
        let caret = rows.iter().rev().find(|r| r.start <= at).unwrap_or(&rows[0]);
        let follow = |old: Pixels, pos: Pixels, view: Pixels, extent: Pixels| {
            old.min(pos).max(pos - view).min(extent - view).max(px(0.))
        };
        let scroll = point(
            follow(input.scroll.x, caret.x(at) - bounds.left(), (bounds.size.width - px(2.)).max(px(0.)), width),
            follow(input.scroll.y, caret.bounds.top() - bounds.top(), (bounds.size.height - height).max(px(0.)), top - bounds.top() - height),
        );
        let cursor = selected.is_empty().then(|| fill(Bounds::new(
            point(caret.x(at) - scroll.x, caret.bounds.top() - scroll.y + px(2.)), size(px(1.5), (height - px(4.)).max(px(1.)))), caret_color));
        let mut selection = SmallVec::new();
        let selected = input.to_shown(selected.start)..input.to_shown(selected.end);
        for row in &mut rows {
            row.bounds.origin -= scroll;
            if !selected.is_empty() && selected.end > row.start && selected.start <= row.start + row.line.len() {
                let x = row.x(selected.start);
                let end = row.x(selected.end);
                selection.push(fill(Bounds::from_corners(
                    point(x.min(end), row.bounds.top() + px(1.)),
                    point(x.max(end).max(x.min(end) + px(1.)), row.bounds.bottom() - px(1.)),
                ), selection_color));
            }
        }
        Prepaint { rows, scroll, cursor, selection }
    }
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&gpui::InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), prepaint: &mut Prepaint, window: &mut Window, cx: &mut App) {
        let focus = self.input.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.input.clone()), cx);
        for selection in prepaint.selection.drain(..) {
            window.paint_quad(selection)
        }
        for row in &prepaint.rows {
            let _ = row.line.paint(row.bounds.origin, row.bounds.size.height, window, cx);
        }
        if focus.is_focused(window) && let Some(cursor) = prepaint.cursor.take() {
            window.paint_quad(cursor);
        }
        self.input.update(cx, |input, _| {
            input.rows = std::mem::take(&mut prepaint.rows);
            input.scroll = prepaint.scroll;
            input.last_bounds = Some(bounds);
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .when(self.multiline.is_some(), |d| d.on_key_down(cx.listener(Self::vertical)))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(TextElement { input: cx.entity() })
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
