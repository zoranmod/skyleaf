//! Native menus keep Windows' keyboard navigation, screen boundaries and dismissal.
//! Provide both the text (including shortcut names) and our own glass row rendering.
use super::*;
use crate::dib::Dib;
use std::rc::Rc;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, EM_CANUNDO, EM_UNDO, MEASUREITEMSTRUCT, ODS_SELECTED, ODT_MENU};
use windows::core::PWSTR;

struct Item {
    id: usize,
    name: String,
    keys: &'static str,
    icon: &'static str,
    enabled: bool,
    checked: Option<bool>,
    group: bool,
}

fn item(id: usize, name: impl Into<String>, keys: &'static str, icon: &'static str) -> Item {
    Item { id, name: name.into(), keys, icon, enabled: true, checked: None, group: false }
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
    glass: Option<Dib>,
    ground: HBRUSH,
    face: HFONT,
    keys: HFONT,
    icon: HFONT,
}

impl Menu {
    fn px(&self, dip: i32) -> i32 {
        (self.dpi * dip + 48) / 96
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.handle);
            let _ = DeleteObject(self.ground.into());
            for font in [self.face, self.keys, self.icon] {
                let _ = DeleteObject(font.into());
            }
        }
    }
}

// A note owns its UI thread. The modal menu borrows no note state across
// TrackPopupMenu. Only the integer row number goes into native item data.
thread_local! { static ACTIVE: RefCell<Option<Rc<Menu>>> = const { RefCell::new(None) }; }

impl Note {
    pub(in crate::notes) fn edit_menu(&self, pt: POINT) {
        if self.modal.replace(true) {
            return;
        }
        let mut sel = CHARRANGE::default();
        self.send(EM_EXGETSEL, 0, &mut sel as *mut _ as isize);
        let selected = sel.cpMin != sel.cpMax;
        let items = vec![
            item(EM_UNDO as usize, "Undo", "Ctrl+Z", "\u{e7a7}").enabled(self.send(EM_CANUNDO, 0, 0) != 0),
            item(EM_REDO as usize, "Redo", "Ctrl+Y", "\u{e7a6}").enabled(self.send(EM_CANREDO, 0, 0) != 0),
            item(WM_CUT as usize, "Cut", "Ctrl+X", "\u{e8c6}").enabled(selected).group(),
            item(WM_COPY as usize, "Copy", "Ctrl+C", "\u{e8c8}").enabled(selected),
            item(WM_PASTE as usize, "Paste", "Ctrl+V", "\u{e77f}").enabled(self.send(EM_CANPASTE, 0, 0) != 0),
            item(EM_SETSEL as usize, "Select all", "Ctrl+A", "\u{e8b3}").group(),
        ];
        let cmd = self.popup(self.hwnd, pt, false, items) as u32;
        self.modal.set(false);
        if cmd != 0 {
            self.send(cmd, 0, if cmd == EM_SETSEL { -1 } else { 0 });
        }
    }

    pub(in crate::notes) fn confirm_remove(&self, reminder: bool) -> bool {
        let mut pt = POINT { x: self.bounds().right - self.px(8), y: self.top() };
        if !unsafe { ClientToScreen(self.hwnd, &mut pt) }.as_bool() {
            return false;
        }
        let message = if reminder { "Close tab and stop its reminder?" } else { "Close this tab?" };
        self.popup(
            self.hwnd,
            pt,
            true,
            vec![
                item(136, message, "", "\u{e946}").enabled(false),
                item(137, "Keep tab open", "Esc", "\u{e72b}"),
                item(
                    CLOSE_TAB,
                    "Close tab",
                    if self.draft_saved.get() { "Keep draft" } else { "Keep file" },
                    "\u{e8bb}",
                ),
            ],
        ) == CLOSE_TAB
    }

    pub(in crate::notes) fn theme_menu(&self) -> usize {
        let r = self.buttons(self.bounds())[3].rect;
        let mut anchor = POINT { x: r.right, y: r.bottom + self.px(4) };
        if !unsafe { ClientToScreen(self.hwnd, &mut anchor) }.as_bool() {
            return 0;
        }
        let items = theme::CHOICES
            .iter()
            .enumerate()
            .map(|(i, &choice)| {
                item(THEME_FIRST + i, choice.name(), "", "\u{e793}").check(choice == self.appearance.get().choice)
            })
            .collect();
        self.popup(self.hwnd, anchor, true, items)
    }

    pub(in crate::notes) fn menu(&self) -> usize {
        let r = self.buttons(self.bounds())[2].rect;
        let mut anchor = POINT { x: r.right, y: r.bottom + self.px(4) };
        if !unsafe { ClientToScreen(self.hwnd, &mut anchor) }.as_bool() {
            return 0;
        }
        let tabs = self.has_tabs();
        let internal = self.draft_saved.get() || self.path.borrow().is_none();
        let reminder = self.is_reminder();
        let available = reminder || self.can_remind();
        let items = vec![
            item(NEW, "New tab", "Ctrl+N", "\u{e710}"),
            item(OPEN, "Open…", "Ctrl+O", "\u{e838}"),
            item(DRAFTS, "Open drafts…", "", "\u{e8b7}"),
            item(SAVE, if internal { "Save a copy…" } else { "Save" }, "Ctrl+S", "\u{e74e}"),
            item(SAVE_AS, "Save as…", "F12", "\u{e792}"),
            item(FIND, "Find…", "Ctrl+F", "\u{e721}").group(),
            item(VOICE, "Voice typing…", "Win+H", "\u{e720}"),
            item(TASK, "Toggle checklist item", "Ctrl+Enter", "\u{e73a}"),
            item(PIN, "Always on top", "Ctrl+Shift+T", "\u{e718}").group().check(self.pinned.get()),
            item(REMINDER, "Open at sign-in", if available { "" } else { "Save locally first" }, "\u{e916}")
                .check(reminder)
                .enabled(available),
            item(OPACITY, "Cycle opacity", "Ctrl+Shift+O", "\u{e790}"),
            item(
                CLEAN,
                if self.clean.get() { "Exit clean view" } else { "Clean view" },
                if self.clean.get() { "Esc" } else { "Ctrl+Shift+F" },
                "\u{e740}",
            )
            .check(self.clean.get()),
            item(BIGGER, "Zoom in", "Ctrl++", "\u{e8a3}").enabled(self.zoom.get() < 300).group(),
            item(SMALLER, "Zoom out", "Ctrl+−", "\u{e71f}").enabled(self.zoom.get() > 60),
            item(RESET, "Actual size", "Ctrl+0", "\u{e9a6}"),
            item(NEXT_TAB, "Next tab", "Ctrl+Tab", "\u{e72a}").enabled(tabs).group(),
            item(DETACH, "Move tab to new window", "Ctrl+Shift+N", "\u{e8a7}").enabled(tabs),
            item(CLOSE_TAB, "Close tab", "Ctrl+W", "\u{e8bb}"),
        ];
        let items = items.into_iter().filter(|i| i.id != SAVE_AS || !internal).collect();
        self.popup(self.hwnd, anchor, true, items)
    }

    pub(in crate::notes) fn voice_menu(&self) -> usize {
        let Some(mut pt) = self.voice_anchor() else { return 0 };
        let lang = unsafe { GetKeyboardLayout(0) }.0 as usize as u16;
        let mut items = vec![
            item(SPEAK, "Start voice typing", "Win+H", "\u{e720}"),
            item(127, "Windows uses online speech", "", "\u{e946}").enabled(false),
        ];
        if super::super::voice::suggest_croatian(lang) {
            items.push(item(128, "Try Croatian (Croatia)", "", "\u{e774}").enabled(false));
        }
        items.push(item(129, "Switch input language", "Win+Space", "\u{e765}").enabled(false));
        items.push(item(LANGUAGES, "Language settings…", "", "\u{e713}").group());
        pt.x += self.px(157);
        pt.y -= self.px(17 + items.len() as i32 * 32);
        self.popup(self.hwnd, pt, true, items)
    }

    pub(in crate::notes) fn tray_menu(&self, owner: HWND, anchor: POINT, notes: &[Rc<Note>]) -> usize {
        let mut items = vec![item(NEW, "New tab", "Ctrl+N", "\u{e710}"), item(DRAFTS, "Open drafts…", "", "\u{e8b7}")];
        items.push(item(RESTORE_NOTES, "Restore notes", "", "\u{e8a5}"));
        for (i, note) in notes.iter().enumerate() {
            // Use titles, never note contents or full paths.
            let prefix = if note.dirty.get() { "•  " } else { "" };
            let mut entry = item(tray::FIRST_NOTE + i, format!("{}{}", prefix, note.name()), "", "\u{e8a5}");
            entry.group = i == 0;
            items.push(entry);
        }
        items.push(item(CLOSE, "Exit notes", "", "\u{e8bb}").group());
        self.popup(owner, anchor, true, items)
    }

    fn popup(&self, owner: HWND, anchor: POINT, right: bool, items: Vec<Item>) -> usize {
        if ACTIVE.with_borrow(|slot| slot.is_some()) {
            return 0;
        }
        let dpi = unsafe { GetDpiForWindow(owner) }.max(96) as i32;
        let px = |u: i32| (u * dpi + 48) / 96;
        let width = px(if right { 314 } else { 218 });
        let height = 2 * px(4) + items.iter().map(|i| px(if i.group { 41 } else { 32 })).sum::<i32>();
        let tray = owner != self.hwnd;
        let mut x = if right { anchor.x - width } else { anchor.x };
        let mut y = anchor.y;
        let mut align = TPM_TOPALIGN;
        let mut sample_y = y;
        let mut popup_x = x;
        unsafe {
            let mut monitor = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST), &mut monitor).as_bool() {
                let area = monitor.rcWork;
                x = x.min(area.right - width).max(area.left);
                popup_x = x;
                if tray && anchor.x - area.left >= width + px(24) {
                    popup_x = anchor.x.min(area.right - px(4));
                    x = popup_x - width;
                    align |= TPM_RIGHTALIGN;
                }
                // Only Windows knows the final menu height, including the
                // native border. Give it the bottom edge when opening upward.
                // Subtracting the row heights here can make it flip twice.
                let (edge, above) = vertical_anchor(anchor.y, area.top, area.bottom, height, px(4), tray);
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
            let glass = if self.appearance.get().glass && i64::from(width) * i64::from(height) <= 4_194_304 {
                let scale = dpi as f32 / 96.;
                crate::glass::take_screen((x, sample_y, width, height), scale, self.appearance.get().kind)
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
                ground: CreateSolidBrush(rgb(self.palette().surface)),
                face: face(px(13), 400, w!("Segoe UI")),
                keys: face(px(12), 400, w!("Segoe UI")),
                icon: face(px(15), 400, w!("Segoe MDL2 Assets")),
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
                let mut text =
                    if row.keys.is_empty() { row.name.to_owned() } else { format!("{}\t{}", row.name, row.keys) };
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
                popup_x,
                y,
                None,
                owner,
                None,
            )
            .0 as usize;
            ACTIVE.set(None);
            if menu.items.iter().any(|item| item.enabled && item.id == result) { result } else { 0 }
        }
    }

    // These structures are supplied by Windows only during native menu tracking.
    pub(in crate::notes) fn menu_item_message(&self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        if w.0 != 0 || l.0 == 0 {
            return None;
        }
        let m = ACTIVE.with_borrow(Clone::clone)?;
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
                    size.itemHeight = (m.px(if row.group { 41 } else { 32 }) + pad) as u32;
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
                    self.draw_item(&m, row, i, draw);
                    let _ = RestoreDC(draw.hDC, saved);
                }
                _ => return None,
            }
        }
        Some(LRESULT(1))
    }

    fn draw_item(&self, m: &Menu, row: &Item, i: usize, draw: &DRAWITEMSTRUCT) {
        let dc = draw.hDC;
        let p = self.palette();
        let mut r = draw.rcItem;
        let px = |u| m.px(u);
        let selected = row.enabled && draw.itemState.0 & ODS_SELECTED.0 != 0;
        let hovered = selected
            && unsafe {
                let mut point = POINT::default();
                let mut hit = RECT::default();
                GetCursorPos(&mut point).is_ok()
                    && GetMenuItemRect(None, m.handle, i as u32, &mut hit).is_ok()
                    && (hit.left..hit.right).contains(&point.x)
                    && (hit.top..hit.bottom).contains(&point.y)
            };
        let lit = selected && !hovered;
        let height = r.bottom - r.top;
        let shown = m.glass.as_ref().is_some_and(|bd| unsafe {
            StretchBlt(dc, r.left, r.top, r.right - r.left, height, Some(bd.dc), 0, r.top, bd.size.0, height, SRCCOPY)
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
            fill(dc, RECT { left: r.left + px(12), right: r.right - px(12), top, bottom: top + 1 }, p.border);
            r.top += px(9);
        }
        r.left += px(4);
        r.right -= px(4);
        if selected {
            tile(dc, r, 2 * px(tokens::radius::MENU_ITEM as i32), if lit { p.fill } else { p.accent_soft });
        }
        let ink = if lit {
            p.fill_text
        } else if row.enabled {
            p.text
        } else {
            p.muted2
        };
        let hint = if lit {
            ink
        } else if hovered {
            p.accent_fg
        } else {
            p.muted
        };
        unsafe {
            let _ = SetBkMode(dc, TRANSPARENT);
        }
        let text_rect = |a, b| RECT { left: r.left + px(a), right: r.right - px(b), ..r };
        let area = RECT { left: r.left + px(7), right: r.left + px(29), ..r };
        if !glyph::draw(dc, area, row.id, hint, px(18), self.appearance.get().kind != Kind::Light, false) {
            label(dc, area, row.icon, m.icon, hint, DT_CENTER);
        }
        let right = if let Some(on) = row.checked {
            let k = px(7);
            let cy = (r.top + r.bottom) / 2;
            let mark = RECT { left: r.right - px(17) - k, right: r.right - px(17) + k, top: cy - k, bottom: cy + k };
            let edge = if lit {
                p.fill_text
            } else if on {
                p.fill
            } else {
                p.border_strong
            };
            tile(dc, mark, px(6), edge);
            if on {
                label(dc, mark, "✓", m.keys, if lit { p.fill } else { p.fill_text }, DT_CENTER);
            } else {
                tile(
                    dc,
                    RECT { left: mark.left + 1, top: mark.top + 1, right: mark.right - 1, bottom: mark.bottom - 1 },
                    px(5),
                    if lit { p.fill } else { p.surface },
                );
            }
            34
        } else {
            10
        };
        let mut bounds = text_rect(36, right);
        if !row.keys.is_empty() {
            let mut size = SIZE::default();
            let units = row.keys.encode_utf16().collect::<Vec<_>>();
            unsafe {
                let old = SelectObject(dc, m.keys.into());
                let _ = GetTextExtentPoint32W(dc, &units, &mut size);
                SelectObject(dc, old);
            }
            label(dc, bounds, row.keys, m.keys, hint, DT_RIGHT);
            bounds.right -= size.cx + px(8);
        }
        label(dc, bounds, &row.name, m.face, ink, DT_LEFT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_edge_is_independent_of_tab_count_and_dpi() {
        for dpi in [96, 120, 144, 192, 240] {
            let px = |v: i32| (v * dpi + 48) / 96;
            for tabs in [1, 3, 8] {
                let height = (tabs + 2) * px(32) + 2 * px(41) + 2 * px(4);
                let bottom = -px(48);
                assert_eq!(vertical_anchor(-px(23), -px(1080), bottom, height, px(4), true), (bottom - px(4), true));
                assert_eq!(vertical_anchor(-px(120), -px(1080), bottom, height, px(4), true), (-px(124), true));
                assert_eq!(vertical_anchor(14, 40, 40 + px(1080), height, px(4), true), (40 + px(4), false));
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
