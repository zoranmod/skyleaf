//! More, the document context menus and the overflow list of tabs.

use super::*;

/// Where the keyboard moves in a menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum MenuStep {
    Next,
    Prev,
    First,
    Last,
}

/// What a menu item does (the same for a click and for Enter on it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum MenuCmd {
    Save, SaveAs, Print, RotateRight, RotateLeft, Night, FitSheet, Hide, ShowControls, Settings, Open, FitWindow, Actual, CopyPhoto, Folder, Recycle, CopyText,
    SelectAll, Find, GoTo, TextTool, BlankNote, FindNote, SplitView, SyncScroll, Close, Detach, Tab(usize),
    FitWidth, Smaller, Larger,
    Sidebar,
}

/// The same entries drive drawing, keyboard navigation and activation.
struct Entry {
    cmd: MenuCmd,
    label: SharedString,
    keys: &'static str,
    checked: Option<bool>,
    enabled: bool,
}

enum MenuLine {
    Item(Entry),
    Sep,
}

fn item(cmd: MenuCmd, label: impl Into<SharedString>, keys: &'static str, checked: Option<bool>, enabled: bool) -> MenuLine {
    MenuLine::Item(Entry { cmd, label: label.into(), keys, checked, enabled })
}

impl MenuCmd {
    fn glyph(self) -> &'static str {
        use MenuCmd::*;
        match self {
            TextTool => "add-text",
            Save | SaveAs => "save",
            Print => "print",
            RotateRight => "rotate-right",
            RotateLeft => "rotate-left",
            Night => "moon",
            FitSheet => "clean",
            Hide => "minimize",
            ShowControls => "more",
            FindNote => "find",
            SplitView => "split",
            SyncScroll => "link",
            Close => "close",
            Detach => "launch",
            Settings => "gear",
            Open | Folder => "open",
            FitWindow => "fit-page",
            FitWidth => "fit-width",
            Smaller => "minus",
            Larger => "plus",
            Sidebar => "sidebar",
            Actual => "actual",
            CopyPhoto | CopyText => "copy",
            Recycle => "trash",
            SelectAll => "select",
            Find => "search",
            GoTo | BlankNote => "document",
            Tab(_) => "check",
        }
    }
}

impl Entry {
    fn row(&self, k: usize, lit: bool, narrow: bool, scale: f32, t: &Theme) -> Stateful<Div> {
        let height = menu_height(scale);
        let font = scale.max(0.8);
        let tab = matches!(self.cmd, MenuCmd::Tab(_));
        // (one quiet tile for the chosen row, as in the notes' menus; only deleting is red)
        let danger = self.cmd == MenuCmd::Recycle;
        let tile = t.hover_tile(true, false);
        let quiet = with_alpha(t.text, 0.1);
        let ink = if !self.enabled { t.disabled } else { t.text };
        let hint = if !self.enabled || lit { ink } else { t.text2 };
        let symbol = if narrow { 14.0 } else { 16.0 * font };
        let checked = self.checked == Some(true);
        let mut row = div().id(("menu-item", k))
            .h(px(height)).flex_none().px(px(10. * font))
            .flex().items_center().gap(px(10. * font))
            .when(narrow, |d| d.h_auto().min_h(px(height)).px(px(4.)).py(px(3.)).gap(px(4.)))
            .rounded(px(theme::tokens::radius::MENU_ITEM))
            .text_size(px(13.0 * font)).text_color(ink)
            .group(theme::TILE_GROUP)
            .border_1().border_color(if self.enabled && lit { t.focus_ring } else { gpui::transparent_black() })
            .when(self.enabled && lit, |d| d.bg(quiet))
            .when(self.enabled && !lit, move |d| d.hover(move |s| if danger { tile.on(s) } else { s.bg(quiet) }))
            .child(div().size(px(symbol)).flex_none()
                .when(!tab || checked, |d| {
                    let color = if tab { t.accent_fg } else { hint };
                    d.child(icon_on(self.cmd.glyph(), symbol, color, if danger && self.enabled { tile.ink } else { ink }))
                }))
            .child(div().flex_1().min_w_0()
                .when(tab, |d| d.truncate())
                .when(self.cmd == MenuCmd::Settings, |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(self.label.clone()))
            .when(tab, |d| d.tooltip(tip(self.label.clone(), t)));
        if !narrow && !self.keys.is_empty() {
            row = row.child(div().flex_none().font_family(NUM_FONT).text_size(px(12.0 * font)).text_color(hint)
                .when(self.enabled, |d| d.group_hover(theme::TILE_GROUP, move |s| s.text_color(ink)))
                .child(self.keys));
        }
        if self.checked.is_some() && !tab {
            // An empty square still reads as a switchable preference.
            let side = if narrow { 13. } else { 14. * font };
            row = row.child(div().size(px(side)).flex_none().flex().items_center().justify_center()
                .rounded(px(theme::tokens::radius::CHECKBOX))
                .border_1().border_color(if checked { t.fill } else { t.border_strong })
                .when(checked, |d| d.bg(t.fill).child(icon_on("check", side - 1., t.fill_text, t.fill_text))));
        }
        row
    }
}

const MENU_PAD: f32 = theme::tokens::space::XS;
const SEPARATOR_H: f32 = 2. * MENU_PAD + 1.;

fn menu_height(scale: f32) -> f32 {
    (theme::tokens::size::CONTROL_HEIGHT * scale).round().max(24.)
}

fn list_height(lines: &[MenuLine], scale: f32) -> f32 {
    2. * MENU_PAD + lines.iter().map(|l| match l {
        MenuLine::Item(_) => menu_height(scale),
        MenuLine::Sep => SEPARATOR_H,
    }).sum::<f32>()
}

fn separator(t: &Theme) -> Div {
    div().h(px(1.)).flex_none().mx(px(8.)).my(px(MENU_PAD)).bg(t.stroke)
}

fn photo_dimensions((w, h): (u32, u32), rotation: u8) -> String {
    let (w, h) = if rotation % 2 == 1 { (h, w) } else { (w, h) };
    let mp = f64::from(w) * f64::from(h) / 1_000_000.;
    if mp >= 1. {
        format!("{w} × {h}  ·  {mp:.1} MP")
    } else {
        format!("{w} × {h} px")
    }
}

impl Reader {
    /// Any menu open: More, the right-click menu (photo or page), the list of tabs.
    pub(super) fn menu_open(&self) -> bool {
        self.more || self.menu.is_some() || self.tab_menu
    }

    pub(super) fn close_menus(&mut self) {
        self.more = false;
        self.tab_menu = false;
        self.menu = None;
        self.menu_key = None;
    }

    fn photo_save_lines(&self) -> Vec<MenuLine> {
        let Some(p) = &self.t.photo else { return vec![] };
        let enabled = self.photo_save_ready();
        let mut lines = Vec::new();
        if crate::photo::can_save_rotation(&p.path) {
            lines.push(item(MenuCmd::Save, "Save rotation", "Ctrl+S", None, enabled && self.t.rot != 0));
        }
        lines.push(item(MenuCmd::SaveAs, "Export PNG copy…", "F12", None, enabled));
        lines.push(MenuLine::Sep);
        lines
    }

    /// The lines of the menu that is open.
    fn menu_lines(&self) -> Vec<MenuLine> {
        use MenuCmd::*;
        if self.tab_menu {
            return (0..self.tabs.len())
                .map(|i| {
                    let state = if i == self.cur { &self.t } else { &self.tabs[i] };
                    item(Tab(i), Self::tab_name(state), "", Some(i == self.cur), true)
                })
                .collect();
        }
        if self.more {
            let pdf = self.t.doc.is_some();
            let image = self.photo_ready();
            let mut l = vec![item(Open, "Open a file…", "Ctrl+O", None, true)];
            if !pdf && !image {
                l.extend([
                    item(BlankNote, "New note", "Ctrl+N", None, true),
                    item(FindNote, "Find a note…", "Ctrl+Shift+P", None, true),
                ]);
            }
            if pdf {
                l.push(item(Find, "Find…", "Ctrl+F", None, true));
                l.push(item(TextTool, "Add text", "Ctrl+T", None, self.note_ready()));
                if self.t.doc.as_ref().is_some_and(|d| d.forms == 1 || d.can_annotate) {
                    if self.t.dirty || self.t.inflight > 0 {
                        l.push(item(Save, "Save", "Ctrl+S", None, !self.t.saving));
                    }
                    l.push(item(SaveAs, "Save a copy…", "Ctrl+Shift+S", None, !self.t.saving));
                }
            }
            if image {
                if self.t.rot != 0 {
                    l.extend(self.photo_save_lines());
                } else {
                    l.push(item(SaveAs, "Export PNG copy…", "F12", None, self.photo_save_ready()));
                }
            }
            if image || pdf {
                l.push(item(Print, "Print…", "Ctrl+P", None, !self.printing && self.t.doc.as_ref().is_none_or(|d| d.can_print)));
                l.push(item(RotateRight, "Rotate right", "Ctrl+R", None, true));
                if pdf { l.push(item(Night, "Night pages", "Ctrl+I", Some(self.settings.night), true)); }
                l.push(item(Sidebar, "Thumbnails", "F9", None, self.sidebar_pref().enabled));
                if self.tabs.len() > 1 {
                    l.push(item(SplitView, "Side by side", "Ctrl+\\", Some(self.split.is_some()), true));
                    if let Some(split) = self.split {
                        l.push(item(SyncScroll, "Sync scroll", "Ctrl+Shift+L", Some(split.sync), true));
                    }
                }
                l.push(MenuLine::Sep);
                if let Some(rows) = self.chrome.rails.as_ref() {
                    if pdf && !rows.has_page() {
                        l.push(item(GoTo, "Go to page…", "Ctrl+G", None, true));
                    }
                    if !rows.has_zoom() {
                        l.push(item(FitWindow, "Fit to window", "Ctrl+9", None, true));
                        l.push(item(Smaller, "Zoom out", "Ctrl+−", None, true));
                        l.push(item(Actual, "Actual size", "Ctrl+0", None, true));
                        l.push(item(Larger, "Zoom in", "Ctrl++", None, true));
                    }
                }
                l.push(item(FitSheet, crate::one_app::FIT_LABEL, "Ctrl+Shift+F", Some(self.clean), true));
                if tray::available() { l.push(item(Hide, "Hide to tray", "", None, true)); }
            }
            l.push(item(Settings, "Settings…", "Ctrl+,", None, true));
            return l;
        }
        if self.t.photo.is_some() {
            let has_image = self.photo_ready();
            let mut lines = vec![
                item(ShowControls, "Show controls", "F6", None, true),
                item(FitWindow, "Fit to window", "Ctrl+9", None, has_image),
                item(Actual, "Actual pixels", "Ctrl+0", None, has_image),
                MenuLine::Sep,
                item(RotateRight, "Rotate right", "Ctrl+R", None, has_image),
                item(RotateLeft, "Rotate left", "Ctrl+Shift+R", None, has_image),
                MenuLine::Sep,
            ];
            lines.extend(self.photo_save_lines());
            lines.extend([
                item(CopyPhoto, "Copy image", "Ctrl+C", None, has_image),
                item(Print, "Print…", "Ctrl+P", None, has_image && !self.printing),
                item(Folder, "Show in folder", "", None, true),
                item(Detach, "Move to new window", "Ctrl+Shift+N", None, self.tabs.len() > 1),
                item(Close, "Close tab", "Ctrl+W", None, true),
                MenuLine::Sep,
                item(Recycle, "Move to Recycle Bin…", "Delete", None, self.t.opening.is_none() && !self.t.saving && !self.asking),
            ]);
            return lines;
        }
        let can_copy = self.t.selection.is_some_and(|s| !s.is_empty()) && self.t.doc.as_ref().is_some_and(|d| d.can_copy);
        let editing = self.menu.and_then(|pos| self.note_under(pos)).is_some();
        vec![
            item(ShowControls, "Show controls", "F6", None, true),
            item(FitWindow, "Fit page", "Ctrl+9", None, true),
            item(FitWidth, "Fit width", "", None, true),
            item(Actual, "Actual size", "Ctrl+0", None, true),
            MenuLine::Sep,
            item(TextTool, if editing { "Edit text…" } else { "Add text" }, "Ctrl+T", None, self.note_ready()),
            MenuLine::Sep,
            item(CopyText, "Copy", "Ctrl+C", None, can_copy),
            item(SelectAll, "Select all", "Ctrl+A", None, true),
            MenuLine::Sep,
            item(Find, "Find…", "Ctrl+F", None, true),
            item(GoTo, "Go to page…", "Ctrl+G", None, true),
            MenuLine::Sep,
            item(RotateRight, "Rotate right", "Ctrl+R", None, true),
            item(RotateLeft, "Rotate left", "Ctrl+Shift+R", None, true),
            MenuLine::Sep,
            item(Detach, "Move to new window", "Ctrl+Shift+N", None, self.tabs.len() > 1),
            item(Close, "Close tab", "Ctrl+W", None, true),
        ]
    }

    /// Does what a menu item says and closes the menus; the page gets the keyboard back unless the
    /// command gives it to something else.
    pub(super) fn run_menu(&mut self, cmd: MenuCmd, window: &mut Window, cx: &mut Context<Self>) {
        use MenuCmd::*;
        let at = self.menu;
        self.close_menus();
        window.focus(&self.focus);
        match cmd {
            TextTool => self.begin_note(at, window, cx),
            Save => self.save(false, window, cx),
            SaveAs => self.save(true, window, cx),
            Print => self.ask_print(cx),
            RotateRight => self.rotate(1, cx),
            RotateLeft => self.rotate(-1, cx),
            Night => self.toggle_setting(settings_ui::Key::Night, cx),
            FitSheet => self.toggle_clean(cx),
            Hide => {
                if !tray::hide(self.hwnd, Self::tab_name(&self.t)) {
                    self.show_toast("The notification area is unavailable. Try minimizing instead.".into(), cx);
                }
            }
            ShowControls => self.focus_controls(),
            FindNote => self.note_request(crate::ipc::FIND_NOTE, window, cx),
            SplitView => self.toggle_split(cx),
            SyncScroll => self.toggle_sync(cx),
            Close => self.request_close_tab(self.cur, cx),
            Detach => self.detach_current(cx),
            Settings => self.open_settings(window, cx),
            Open => self.ask_open(window, cx),
            BlankNote => self.new_note(window, cx),
            FitWindow => self.set_fit(Fit::Page, cx),
            FitWidth => self.set_fit(Fit::Width, cx),
            Smaller => self.zoom_step(-1, cx),
            Larger => self.zoom_step(1, cx),
            Sidebar => self.toggle_sidebar(cx),
            Actual => self.zoom_to(1., None, cx),
            CopyPhoto => self.copy_photo(cx),
            Folder => self.show_photo_in_folder(cx),
            Recycle => self.ask_delete_photo(cx),
            CopyText => self.copy_selection(cx),
            SelectAll => self.select_all(cx),
            Find => self.open_find(window, cx),
            GoTo => self.start_page_edit(window, cx),
            Tab(i) => self.switch_to(i, cx),
        }
        cx.notify();
    }

    /// Opens a menu so the keyboard is in it (`keyboard`: on its first item, as F10 does).
    pub(super) fn focus_menu(&mut self, keyboard: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.more { self.refresh_settings(cx); }
        self.menu_scroll = gpui::ScrollHandle::new();
        window.focus(&self.menu_focus);
        self.menu_key = None;
        if keyboard {
            self.menu_step(MenuStep::First);
        }
    }

    /// Moves the keyboard in the open menu, over the items that can be used.
    pub(super) fn menu_step(&mut self, step: MenuStep) {
        let lines = self.menu_lines();
        let usable: Vec<usize> = lines.iter()
            .filter_map(|l| if let MenuLine::Item(e) = l { Some(e.enabled) } else { None })
            .enumerate()
            .filter_map(|(k, e)| e.then_some(k))
            .collect();
        if usable.is_empty() {
            self.menu_key = None;
            return;
        }
        let at = self.menu_key.and_then(|k| usable.iter().position(|&u| u == k));
        let n = usable.len();
        let i = match (step, at) {
            (MenuStep::First, _) | (MenuStep::Next, None) => 0,
            (MenuStep::Last, _) | (MenuStep::Prev, None) => n - 1,
            (MenuStep::Next, Some(i)) => (i + 1) % n,
            (MenuStep::Prev, Some(i)) => (i + n - 1) % n,
        };
        self.menu_key = Some(usable[i]);
        // Separators count as children. Settings can be outside the scrolling list.
        if self.more && i == n - 1 {
            self.menu_scroll.scroll_to_bottom();
        } else if let Some((row, _)) = lines.iter().enumerate()
            .filter(|(_, line)| matches!(line, MenuLine::Item(_))).nth(usable[i])
        {
            self.menu_scroll.scroll_to_item(row);
        }
    }

    /// Enter or Space in a menu: the item the keyboard is on.
    pub(super) fn menu_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(k) = self.menu_key else { return };
        let cmd = self
            .menu_lines()
            .into_iter()
            .filter_map(|l| match l {
                MenuLine::Item(e) => Some((e.cmd, e.enabled)),
                _ => None,
            })
            .nth(k);
        if let Some((cmd, true)) = cmd {
            self.run_menu(cmd, window, cx);
        }
    }

    /// Only the commands scroll. Leave Settings under the pointer on a
    /// short window whenever there is room for it and at least two commands.
    fn menu_body(&self, id: &'static str, lines: Vec<MenuLine>, narrow: bool, max_h: f32, t: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let scale = self.ui_scale();
        let row_h = menu_height(scale);
        let natural = list_height(&lines, scale);
        let pin_settings = self.more && !narrow && max_h >= row_h * 3. + 4. * MENU_PAD + 1.;
        let version_h = (24. * scale.max(0.8)).max(22.);
        let version = pin_settings && max_h >= natural + SEPARATOR_H + version_h;
        // With an 800 × 600 image at 150% scaling there is room for
        // one line of dimensions, but not a full extra command row.
        let info_h = if self.menu.is_some() && !self.more && !self.tab_menu
            && self.t.photo.as_ref().is_some_and(|p| p.image.is_some()) && !narrow
            && max_h >= natural + version_h + 1.
        {
            (row_h + MENU_PAD + 1.).min(max_h - natural)
        } else { 0. };
        let fixed_h = if pin_settings { row_h + SEPARATOR_H } else { 0. } + if version { version_h } else { 0. } + info_h;
        let mut panel = div().id(id).occlude()
            .track_focus(&self.menu_focus)
            .key_context("Menu")
            .on_action(cx.listener(|r, _: &MenuNext, _, cx| { r.menu_step(MenuStep::Next); cx.notify(); }))
            .on_action(cx.listener(|r, _: &MenuPrev, _, cx| { r.menu_step(MenuStep::Prev); cx.notify(); }))
            .on_action(cx.listener(|r, _: &MenuFirst, _, cx| { r.menu_step(MenuStep::First); cx.notify(); }))
            .on_action(cx.listener(|r, _: &MenuLast, _, cx| { r.menu_step(MenuStep::Last); cx.notify(); }))
            .on_action(cx.listener(|r, _: &MenuRun, w, cx| r.menu_enter(w, cx)))
            .on_mouse_move(cx.listener(|r, _: &MouseMoveEvent, _, cx| {
                if r.menu_key.take().is_some() { cx.notify(); }
            }))
            .max_h(px(max_h)).flex().flex_col();
        if info_h > 0. && let Some(p) = &self.t.photo {
            panel = panel
                .child(div().h(px(info_h - 1.)).flex_none().flex().items_center().gap(px(8.)).px(px(14.))
                    .text_size(px(12.5 * scale.max(0.8))).text_color(t.text2).font_family(NUM_FONT)
                    .child(icon("photo", 16. * scale.max(0.8), t.text2))
                    .child(photo_dimensions(p.size, self.t.rot)))
                .child(div().h(px(1.)).flex_none().bg(t.stroke));
        }
        let mut list = div().id("menu-commands").track_scroll(&self.menu_scroll)
            .max_h(px((max_h - fixed_h).max(1.))).overflow_y_scroll()
            .p(px(MENU_PAD)).flex().flex_col();
        let mut footer = None;
        let mut k = 0;
        for line in lines {
            match line {
                MenuLine::Item(entry) => {
                    let cmd = entry.cmd;
                    let row = entry.row(k, self.menu_key == Some(k), narrow, scale, t)
                        .when(entry.enabled, |d| d.on_click(cx.listener(move |r, _: &ClickEvent, w, cx| r.run_menu(cmd, w, cx))));
                    if pin_settings && cmd == MenuCmd::Settings {
                        footer = Some(row);
                    } else {
                        list = list.child(row);
                    }
                    k += 1;
                }
                MenuLine::Sep => list = list.child(separator(t)),
            }
        }
        panel = panel.child(div().relative().flex_none().child(list).child(super::overflow_thumb(&self.menu_scroll, t.border_strong)));
        if let Some(row) = footer {
            panel = panel
                .child(div().h(px(1.)).flex_none().bg(t.stroke2))
                .child(div().flex_none().p(px(MENU_PAD)).child(row));
        }
        if version {
            panel = panel.child(div().h(px(version_h)).flex_none().pl(px(4. + 36. * scale.max(0.8)))
                .font_family(NUM_FONT).text_size(px(12. * scale.max(0.8))).text_color(t.text3).child(version_label()));
        }
        panel
    }

    /// Size the glass to the painted menu, even on a very tall monitor. The
    /// same command list supplies layout, hit targets and keyboard positions.
    pub(super) fn popup_menu(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let lines = self.menu_lines();
        let scale = self.ui_scale();
        let font = scale.max(0.8);
        let (ww, wh) = (self.win.0, self.win.1 + self.top_h());
        let photo = self.t.photo.is_some();
        let (id, requested) = if self.tab_menu {
            ("tab-menu", 280.)
        } else if self.more {
            ("more-menu", 344.)
        } else if photo {
            ("photo-menu", 300.)
        } else {
            ("menu", theme::tokens::size::menu::MIN_WIDTH.max(300.))
        };
        let width = (requested * font).min((ww - 8.).max(1.));
        let narrow = width + 1. < requested * font;
        let natural = list_height(&lines, scale);
        let extra = if self.more {
            SEPARATOR_H + (24. * font).max(22.)
        } else if photo && !self.tab_menu {
            menu_height(scale) + MENU_PAD + 1.
        } else { 0. };
        let border = 2. / self.scale.max(1.);
        let height = natural + extra + border;
        let (left, top) = if self.tab_menu || self.more {
            let (x, y) = self.control_anchor().unwrap_or((ww - 8., self.top_h() + 2.));
            let y = if y > wh / 2. { (y - height - 4.).max(4.) } else { (y + 2.).max(4.) };
            (x - width, y.min((wh - height - 4.).max(4.)))
        } else {
            let (x, y) = self.menu.unwrap_or_default();
            let top = if y + height <= wh - 4. { y }
                else if y - height >= self.top_h() { y - height }
                else { wh - height - 4. };
            (x, top.max(self.top_h()))
        };
        let left = left.clamp(4., (ww - width - 4.).max(4.));
        let max_h = (wh - top - 4.).max(1.);
        let capture_h = if narrow { max_h } else { max_h.min(height.ceil() + 2.) };
        let bd = self.panel_glass(id, (left, top, width, capture_h), t);
        let body = self.menu_body(id, lines, narrow, (max_h - border).max(1.), t, cx)
            .on_mouse_down_out(cx.listener(|r, _: &MouseDownEvent, _, cx| {
                if r.more || r.tab_menu { r.more_closed = Some(Instant::now()); }
                r.close_menus();
                cx.notify();
            }));
        super::glass_box(bd.as_ref(), t, theme::tokens::radius::MENU, self.scale)
            .absolute().left(px(left)).top(px(top)).w(px(width)).max_h(px(max_h)).child(body)
    }
}
