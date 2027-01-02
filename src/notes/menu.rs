//! Native menus keep Windows' keyboard navigation, screen boundaries and dismissal.
//! Provide both the text (including shortcut names) and our own glass row rendering.
use super::*;
use crate::dib::Dib;
use std::rc::Rc;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, EM_CANUNDO, EM_UNDO, MEASUREITEMSTRUCT, ODS_SELECTED, ODT_MENU};
use windows::core::PWSTR;

const TRAY_HEADER: usize = 141;
const VERSION: usize = 142;

struct Item {
    id: usize,
    name: String,
    keys: &'static str,
    enabled: bool,
    checked: Option<bool>,
    group: bool,
}

fn item(id: usize, name: impl Into<String>, keys: &'static str) -> Item {
    Item {
        id,
        name: name.into(),
        keys,
        enabled: true,
        checked: None,
        group: false,
    }
}

impl Item {
    fn enabled(mut self, yes: bool) -> Self {
        self.enabled = yes;
        self
    }
    fn check(mut self, yes: bool) -> Self {
        self.checked = Some(yes);
        self
    }
    fn group(mut self) -> Self {
        self.group = true;
        self
    }
}

fn vertical_anchor(y: i32, top: i32, bottom: i32, rows: i32, gap: i32, tray: bool) -> (i32, bool) {
    let pad = if tray { gap } else { 0 };
    let below = y.max(top) + pad;
    let above = y.min(bottom) - pad;
    if above - top >= rows + gap && (tray || below + rows + gap > bottom) {
        (above, true)
    } else {
        (below.min(bottom - rows - gap).max(top), false)
    }
}

struct Menu {
    handle: HMENU,
    items: Vec<Item>,
    width: i32,
    dpi: i32,
    appearance: Appearance,
    zoom: i32,
    row: i32,
    glass: Option<Dib>,
    ground: HBRUSH,
    face: Font,
    keys: Font,
    /// Where the row of the text size is on the screen: its ends make the text smaller and larger.
    size_row: Cell<RECT>,
    framed: Cell<bool>,
}

impl Menu {
    fn px(&self, dip: i32) -> i32 {
        (self.dpi * dip + 48) / 96
    }

    /// The text size's row: what choosing it with the pointer where it is means.
    fn size_choice(&self) -> usize {
        let mut p = POINT::default();
        let _ = unsafe { GetCursorPos(&mut p) };
        let row = self.size_row.get();
        let from_right = row.right - p.x;
        if !inside(row, p) || from_right < self.px(36) {
            BIGGER
        } else if from_right < self.px(86) {
            RESET
        } else {
            SMALLER
        }
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.handle);
            let _ = DeleteObject(self.ground.into());
        }
    }
}

// No borrow across TrackPopupMenu. The snapshot also works in a viewer
// process which has never constructed a Note or loaded RichEdit.
thread_local! { static ACTIVE: RefCell<Option<Rc<Menu>>> = const { RefCell::new(None) }; }

impl Note {
    pub(in crate::notes) fn edit_menu(&self, pt: POINT) {
        if self.modal.replace(true) {
            return;
        }
        let mut sel = CHARRANGE::default();
        self.send(EM_EXGETSEL, 0, &mut sel as *mut _ as isize);
        let selected = sel.cpMin != sel.cpMax;
        let mut items = vec![
            item(EM_UNDO as usize, "Undo", "Ctrl+Z").enabled(self.send(EM_CANUNDO, 0, 0) != 0),
            item(EM_REDO as usize, "Redo", "Ctrl+Y").enabled(self.send(EM_CANREDO, 0, 0) != 0),
            item(WM_CUT as usize, "Cut", "Ctrl+X").enabled(selected).group(),
            item(WM_COPY as usize, "Copy", "Ctrl+C").enabled(selected),
            item(WM_PASTE as usize, "Paste", "Ctrl+V").enabled(self.send(EM_CANPASTE, 0, 0) != 0),
            item(EM_SETSEL as usize, "Select all", "Ctrl+A").group(),
        ];
        items.push(item(TASK, "Checklist", "Ctrl+Enter").group());
        items.push(item(VOICE, "Voice typing…", "Win+H"));
        if self.has_tabs() || self.has_media() {
            items.push(item(DETACH, "Move to new window", "Ctrl+Shift+N"));
        }
        items.push(item(SHOW_CONTROLS, "Show controls", "F6").group());
        let cmd = self.popup(self.hwnd.get(), pt, false, items);
        self.modal.set(false);
        match cmd {
            0 => {}
            TASK | VOICE | DETACH | SHOW_CONTROLS => self.command(cmd),
            _ => {
                self.send(cmd as u32, 0, if cmd == EM_SETSEL as usize { -1 } else { 0 });
            }
        }
    }

    pub(in crate::notes) fn menu(&self) -> usize {
        let Some(anchor) = self.menu_anchor() else { return 0 };
        let reminder = self.is_reminder();
        let items = more_items(reminder, reminder || self.can_remind(), tray::active());
        self.popup(self.hwnd.get(), anchor, true, items)
    }

    pub(in crate::notes) fn voice_menu(&self) -> usize {
        let Some(pt) = self.menu_anchor() else { return 0 };
        let lang = unsafe { GetKeyboardLayout(0) }.0 as usize as u16;
        let mut items = vec![
            item(SPEAK, "Start voice typing", "Win+H"),
            item(127, "Windows uses online speech", "").enabled(false),
        ];
        if super::super::voice::suggest_croatian(lang) {
            items.push(item(128, "Try Croatian (Croatia)", "").enabled(false));
        }
        items.push(item(129, "Switch input language", "Win+Space").enabled(false));
        items.push(item(LANGUAGES, "Language settings…", "").group());
        self.popup(self.hwnd.get(), pt, true, items)
    }

    pub(in crate::notes) fn tray_menu(&self, owner: HWND, anchor: POINT, notes: &[Rc<Note>]) -> usize {
        let hidden = notes
            .iter()
            .filter(|n| n.active_tab() && !unsafe { IsWindowVisible(n.hwnd.get()) }.as_bool())
            .count();
        let mut items = vec![
            tray_header(hidden),
            item(NEW, "New note", "Ctrl+N").group(),
            item(FINDER, "Find a note…", "Ctrl+Shift+P"),
        ];
        items.push(item(RESTORE_NOTES, "Show all notes", ""));
        for (i, note) in notes.iter().enumerate() {
            // Use titles, never note contents or full paths.
            let prefix = if note.dirty.get() { "•  " } else { "" };
            let mut entry = item(tray::FIRST_NOTE + i, format!("{}{}", prefix, note.name()), "");
            entry.group = i == 0;
            items.push(entry);
        }
        items.push(item(CLOSE, "Close notes", "").group());
        self.popup(owner, anchor, true, items)
    }

    fn popup(&self, owner: HWND, anchor: POINT, right: bool, items: Vec<Item>) -> usize {
        let layout = if owner != self.hwnd.get() {
            Layout::Tray
        } else if right {
            Layout::More
        } else {
            Layout::Context
        };
        popup(owner, anchor, layout, items, self.appearance.get(), self.zoom.get())
    }
}

fn more_items(reminder: bool, available: bool, tray: bool) -> Vec<Item> {
    let mut items = vec![
        item(OPEN, "Open a file…", "Ctrl+O"),
        item(SAVE_AS, "Save a copy…", "Ctrl+Shift+S"),
        item(FINDER, "Find a note…", "Ctrl+Shift+P").group(),
        item(FIND, "Find in this note", "Ctrl+F"),
        item(TEXT_SIZE, "Text size", ""),
        item(
            REMINDER,
            "Open at sign-in",
            if available { "" } else { "Save locally first" },
        )
        .check(reminder)
        .enabled(available),
        item(FIT_CONTENT, crate::one_app::FIT_LABEL, "Ctrl+Shift+F").group(),
    ];
    if tray {
        items.push(item(HIDE_TRAY, "Hide to tray", ""));
    }
    items.push(item(SETTINGS, "Settings…", "Ctrl+,"));
    items.push(item(CLOSE_TAB, "Close this note", "Ctrl+W"));
    items.push(
        item(VERSION, concat!("Skyleaf   ", env!("CARGO_PKG_VERSION")), "")
            .enabled(false)
            .group(),
    );
    items
}

fn tray_header(hidden: usize) -> Item {
    item(TRAY_HEADER, format!("Skyleaf    ·    {hidden} hidden"), "").enabled(false)
}

pub(crate) fn viewer_tray_menu(owner: HWND, anchor: POINT, entries: &[String]) -> Option<usize> {
    if entries.is_empty() {
        return None;
    }
    let mut items = vec![tray_header(entries.len())];
    items.extend(entries.iter().enumerate().map(|(i, name)| {
        let mut row = item(tray::FIRST_NOTE + i, name, "");
        row.group = i == 0;
        row
    }));
    let appearance = Appearance::new(&crate::settings::Settings::load());
    popup(owner, anchor, Layout::Tray, items, appearance, 100).checked_sub(tray::FIRST_NOTE)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Layout {
    Tray,
    More,
    Context,
}

fn popup(owner: HWND, anchor: POINT, layout: Layout, items: Vec<Item>, appearance: Appearance, zoom: i32) -> usize {
    if ACTIVE.with_borrow(|slot| slot.is_some()) {
        return 0;
    }
    let base_dpi = unsafe { GetDpiForWindow(owner) }.max(96) as i32;
    let dpi = (base_dpi * i32::from(appearance.ui_size.clamp(50, 150)) + 50) / 100;
    let px = |u: i32| (u * dpi + 48) / 96;
    let tray = layout == Layout::Tray;
    let row = px(if tray { 34 } else { 32 }).max((base_dpi * 24 + 48) / 96);
    let mut width = px(if layout == Layout::Context { 300 } else { 344 });
    let height = 2 * px(4) + items.iter().map(|i| row + if i.group { px(9) } else { 0 }).sum::<i32>();
    let origin = |width| match layout {
        Layout::Context => anchor.x,
        Layout::Tray => anchor.x - width / 2,
        Layout::More => anchor.x - width,
    };
    let mut x = origin(width);
    let mut y = anchor.y;
    let mut align = TPM_TOPALIGN;
    let mut sample_y = y;
    unsafe {
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST), &mut monitor).as_bool() {
            let area = monitor.rcWork;
            width = width.min((area.right - area.left - px(12)).max(1));
            x = origin(width).min(area.right - width - px(4)).max(area.left + px(4));
            // Only Windows knows the final menu height, including the
            // native border. Give it the bottom edge when opening upward.
            // Subtracting the row heights here can make it flip twice.
            let (edge, above) = vertical_anchor(
                anchor.y,
                area.top,
                area.bottom,
                height,
                px(if tray { 10 } else { 4 }),
                tray,
            );
            y = edge;
            if above {
                align |= TPM_BOTTOMALIGN;
                sample_y = y - height;
            } else {
                sample_y = y;
            }
        }
        let Ok(handle) = CreatePopupMenu() else {
            return 0;
        };
        let glass = if appearance.glass && i64::from(width) * i64::from(height) <= 4_194_304 {
            let scale = base_dpi as f32 / 96.;
            crate::glass::take_screen((x, sample_y, width, height), scale, appearance.kind)
                .and_then(|b| material::materialize(&b, width, height))
        } else {
            None
        };
        let menu = Rc::new(Menu {
            handle,
            items,
            width,
            dpi,
            glass,
            row,
            appearance,
            zoom,
            ground: CreateSolidBrush(rgb(appearance.palette().surface)),
            face: Font::new(px(13), 400),
            keys: Font::numbers((dpi * 25 + 96) / 192),
            size_row: Cell::default(),
            framed: Cell::new(false),
        });
        let style = MENUINFO {
            cbSize: size_of::<MENUINFO>() as u32,
            fMask: MIM_BACKGROUND | MIM_STYLE,
            hbrBack: menu.ground,
            dwStyle: MNS_NOCHECK,
            ..Default::default()
        };
        let _ = SetMenuInfo(handle, &style);
        for (i, row) in menu.items.iter().enumerate() {
            let mut text = if row.keys.is_empty() {
                row.name.to_owned()
            } else {
                format!("{}\t{}", row.name, row.keys)
            };
            text = text.replace('&', "&&");
            text.push('\0');
            let mut name: Vec<u16> = text.encode_utf16().collect();
            let mut state = if row.enabled { MFS_ENABLED } else { MFS_DISABLED };
            if row.checked == Some(true) {
                state |= MFS_CHECKED;
            }
            let info = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_ID | MIIM_FTYPE | MIIM_STRING | MIIM_STATE | MIIM_DATA,
                fType: MFT_OWNERDRAW,
                fState: state,
                wID: row.id as u32,
                dwItemData: i + 1,
                dwTypeData: PWSTR(name.as_mut_ptr()),
                cch: (name.len() - 1) as u32,
                ..Default::default()
            };
            if InsertMenuItemW(handle, i as u32, true, &info).is_err() {
                return 0;
            }
        }
        ACTIVE.set(Some(menu.clone()));
        let result = TrackPopupMenu(
            handle,
            TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_WORKAREA | align,
            x,
            y,
            None,
            owner,
            None,
        )
        .0 as usize;
        ACTIVE.set(None);
        if result == TEXT_SIZE {
            return menu.size_choice();
        }
        if menu.items.iter().any(|item| item.enabled && item.id == result) {
            result
        } else {
            0
        }
    }
}

/// The menu's own window gets the family's round corners and a quiet outline.
fn round_menu(appearance: Appearance) -> bool {
    unsafe extern "system" fn find(h: HWND, l: LPARAM) -> windows::core::BOOL {
        let mut class = [0; 16];
        let n = unsafe { GetClassNameW(h, &mut class) }.max(0) as usize;
        if class[..n].iter().copied().eq("#32768".encode_utf16()) && unsafe { IsWindowVisible(h) }.as_bool() {
            unsafe { *(l.0 as *mut HWND) = h };
            return false.into();
        }
        true.into()
    }
    let mut menu = HWND::default();
    unsafe {
        let thread = windows::Win32::System::Threading::GetCurrentThreadId();
        let _ = EnumThreadWindows(thread, Some(find), LPARAM(&mut menu as *mut _ as isize));
        if menu.is_invalid() {
            return false;
        }
        let p = appearance.palette();
        let (round, edge) = (DWMWCP_ROUND, rgb(p.border));
        let _ = DwmSetWindowAttribute(menu, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(menu, DWMWA_BORDER_COLOR, &edge as *const _ as _, 4);
    }
    true
}

// These structures are supplied by Windows only during native menu tracking.
pub(crate) fn viewer_tray_message(msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    let m = ACTIVE.with_borrow(Clone::clone)?;
    if !m.framed.get() && matches!(msg, WM_DRAWITEM | WM_ENTERIDLE) {
        m.framed.set(round_menu(m.appearance));
    }
    if w.0 != 0 || l.0 == 0 || msg == WM_ENTERIDLE {
        return None;
    }
    unsafe {
        match msg {
            WM_MEASUREITEM => {
                let size = &mut *(l.0 as *mut MEASUREITEMSTRUCT);
                if size.CtlType != ODT_MENU {
                    return None;
                }
                let i = size.itemData.checked_sub(1)?;
                let row = m.items.get(i)?;
                size.itemWidth = m.width as u32;
                let pad = if i == 0 || i + 1 == m.items.len() { m.px(4) } else { 0 };
                size.itemHeight = (m.row + if row.group { m.px(9) } else { 0 } + pad) as u32;
            }
            WM_DRAWITEM => {
                let draw = &*(l.0 as *const DRAWITEMSTRUCT);
                if draw.CtlType != ODT_MENU || draw.hwndItem.0 != m.handle.0 {
                    return None;
                }
                let i = draw.itemData.checked_sub(1)?;
                let row = m.items.get(i)?;
                let saved = SaveDC(draw.hDC);
                if saved == 0 {
                    return None;
                }
                draw_item(&m, row, i, draw);
                let _ = RestoreDC(draw.hDC, saved);
            }
            _ => return None,
        }
    }
    Some(LRESULT(1))
}

fn draw_item(m: &Menu, row: &Item, i: usize, draw: &DRAWITEMSTRUCT) {
    let dc = draw.hDC;
    let p = m.appearance.palette();
    let mut r = draw.rcItem;
    let px = |u| m.px(u);
    let selected = row.enabled && draw.itemState.0 & ODS_SELECTED.0 != 0;
    let height = r.bottom - r.top;
    let shown = m.glass.as_ref().is_some_and(|bd| unsafe {
        StretchBlt(
            dc,
            r.left,
            r.top,
            r.right - r.left,
            height,
            Some(bd.dc),
            0,
            r.top,
            bd.size.0,
            height,
            SRCCOPY,
        )
        .as_bool()
    });
    if !shown {
        fill(dc, r, p.surface);
    }
    if i == 0 {
        r.top += px(4);
    }
    if i + 1 == m.items.len() {
        r.bottom -= px(4);
    }
    if row.group {
        let top = r.top + px(4);
        fill(
            dc,
            RECT {
                left: r.left + px(12),
                right: r.right - px(12),
                top,
                bottom: top + 1,
            },
            p.border,
        );
        r.top += px(9);
    }
    r.left += px(4);
    r.right -= px(4);
    let mut ink = if row.enabled { p.text } else { p.muted2 };
    if selected {
        ink = highlight(dc, r, px(6), matches!(row.id, CLOSE | CLOSE_TAB), m.appearance);
        let mut point = POINT::default();
        let mut row = RECT::default();
        let pointed =
            unsafe { GetCursorPos(&mut point).is_ok() && GetMenuItemRect(None, m.handle, i as u32, &mut row).is_ok() }
                && inside(row, point);
        if !pointed {
            // chosen by the keyboard: easier to follow with an outline
            ring(dc, r, px(5), px(2), p.focus_ring);
        }
    }
    let hint = if selected { ink } else { p.muted };
    unsafe {
        let _ = SetBkMode(dc, TRANSPARENT);
    }
    let text_rect = |a, b| RECT {
        left: r.left + px(a),
        right: r.right - px(b),
        ..r
    };
    if matches!(row.id, VERSION | TRAY_HEADER) {
        let header = row.id == TRAY_HEADER;
        let font = if header { m.face.0 } else { m.keys.0 };
        label(
            dc,
            text_rect(12, 12),
            &row.name,
            font,
            if header { p.text } else { p.muted },
            DT_LEFT,
        );
        return;
    }
    let area = RECT {
        left: r.left + px(7),
        right: r.left + px(29),
        ..r
    };
    glyph::draw(dc, area, row.id, hint, px(16), m.appearance.kind != Kind::Light, false);
    let right = if let Some(on) = row.checked {
        let k = px(8);
        let cy = (r.top + r.bottom) / 2;
        let mark = RECT {
            left: r.right - px(18) - k,
            right: r.right - px(18) + k,
            top: cy - k,
            bottom: cy + k,
        };
        if on {
            glyph::plain(dc, mark, "box-full", p.fill, 2 * k);
            glyph::plain(dc, mark, "check", p.fill_text, 2 * k - px(4));
        } else {
            glyph::plain(dc, mark, "box", p.border_strong, 2 * k);
        }
        34
    } else {
        10
    };
    let indent = if m.items.iter().any(|i| glyph::known(i.id)) {
        36
    } else {
        12
    };
    let mut bounds = text_rect(indent, right);
    if !row.keys.is_empty() {
        let mut size = SIZE::default();
        let units = row.keys.encode_utf16().collect::<Vec<_>>();
        unsafe {
            let old = SelectObject(dc, m.keys.0.into());
            let _ = GetTextExtentPoint32W(dc, &units, &mut size);
            SelectObject(dc, old);
        }
        label(dc, bounds, row.keys, m.keys.0, hint, DT_RIGHT);
        bounds.right -= size.cx + px(8);
    }
    if row.id == TEXT_SIZE {
        let mut row = RECT::default();
        if unsafe { GetMenuItemRect(None, m.handle, i as u32, &mut row) }.is_ok() {
            m.size_row.set(row);
        }
        let ends = [(r.right - px(104), "minus"), (r.right - px(28), "plus")];
        for (x, name) in ends {
            glyph::plain(
                dc,
                RECT {
                    left: x,
                    right: x + px(22),
                    ..r
                },
                name,
                p.text,
                px(16),
            );
        }
        let middle = RECT {
            left: r.right - px(82),
            right: r.right - px(28),
            ..r
        };
        label(dc, middle, &format!("{}%", m.zoom), m.keys.0, p.text, DT_CENTER);
    }
    label(dc, bounds, &row.name, m.face.0, ink, DT_LEFT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn more_keeps_window_actions_and_leaves_row_controls_in_their_rows() {
        let items = super::more_items(false, true, true);
        let ids: Vec<_> = items.iter().filter(|i| i.enabled).map(|i| i.id).collect();
        assert_eq!(ids.len(), 10);
        for id in [
            super::FIT_CONTENT,
            super::SETTINGS,
            super::HIDE_TRAY,
            super::FINDER,
            super::REMINDER,
        ] {
            assert!(ids.contains(&id));
        }
        for id in [super::PIN, super::OPACITY, super::NEW] {
            assert!(!ids.contains(&id));
        }
        assert!(
            !super::more_items(false, true, false)
                .iter()
                .any(|i| i.id == super::HIDE_TRAY)
        );
    }

    #[test]
    fn tray_edge_is_independent_of_tab_count_and_dpi() {
        for dpi in [96, 120, 144, 192, 240] {
            let px = |v: i32| (v * dpi + 48) / 96;
            for tabs in [1, 3, 8] {
                let height = (tabs + 2) * px(32) + 2 * px(41) + 2 * px(4);
                let bottom = -px(48);
                assert_eq!(
                    vertical_anchor(-px(23), -px(1080), bottom, height, px(4), true),
                    (bottom - px(4), true)
                );
                assert_eq!(
                    vertical_anchor(-px(120), -px(1080), bottom, height, px(4), true),
                    (-px(124), true)
                );
                assert_eq!(
                    vertical_anchor(14, 40, 40 + px(1080), height, px(4), true),
                    (40 + px(4), false)
                );
            }
        }
    }

    #[test]
    fn tall_menus_and_regular_popups_remain_in_the_work_area() {
        assert_eq!(vertical_anchor(844, 0, 820, 1200, 4, true), (0, false));
        assert_eq!(vertical_anchor(40, 0, 820, 300, 4, false), (40, false));
        assert_eq!(vertical_anchor(552, 0, 820, 300, 4, false), (552, true));
    }
}
