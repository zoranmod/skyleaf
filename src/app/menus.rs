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
    Save, SaveAs, Print, RotateRight, RotateLeft, Night, Recent, FastWheel, Clean, CleanImages, CleanPdfs, Pin, Ghost,
    Thumbnails, Update, UpdateDaily, Settings, Open, FitWindow, Actual, CopyPhoto, Folder, Recycle, CopyText,
    SelectAll, Find, GoTo, TextTool, Tab(usize),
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
            Recent => "history",
            FastWheel => "scroll",
            Clean => "clean",
            CleanImages | CleanPdfs => "launch",
            Pin => "pin",
            Ghost => "fade",
            Thumbnails => "sidebar",
            Update => "update",
            UpdateDaily => "daily",
            Settings => "gear",
            Open | Folder => "open",
            FitWindow => "fit-page",
            Actual => "actual",
            CopyPhoto | CopyText => "copy",
            Recycle => "trash",
            SelectAll => "select",
            Find => "search",
            GoTo => "document",
            Tab(_) => "check",
        }
    }
}

impl Entry {
    fn row(&self, k: usize, lit: bool, narrow: bool, scale: f32, t: &Theme) -> Stateful<Div> {
        let height = menu_height(scale);
        let font = scale.max(0.8);
        let tab = matches!(self.cmd, MenuCmd::Tab(_));
        let tile = t.hover_tile(self.cmd == MenuCmd::Recycle, false);
        let ink = if !self.enabled { t.disabled } else if lit { t.fill_text } else { t.text };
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
            .when(self.enabled && lit, |d| d.bg(t.fill))
            .when(self.enabled && !lit, move |d| d.hover(move |s| tile.on(s)))
            .child(div().size(px(symbol)).flex_none()
                .when(!tab || checked, |d| {
                    let color = if tab && !lit { t.accent_fg } else { hint };
                    d.child(icon_on(self.cmd.glyph(), symbol, color, if lit || !self.enabled { ink } else { tile.ink }))
                }))
            .child(div().flex_1().min_w_0()
                .when(tab, |d| d.truncate())
                .when(self.cmd == MenuCmd::Settings, |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(self.label.clone()))
            .when(tab, |d| d.tooltip(tip(self.label.clone(), t)));
        if !narrow && !self.keys.is_empty() {
            row = row.child(div().flex_none().text_size(px(12.0 * font)).text_color(hint)
                .when(self.enabled, |d| d.group_hover(theme::TILE_GROUP, move |s| s.text_color(ink)))
                .child(self.keys));
        }
        if self.checked.is_some() && !tab {
            // An empty square still reads as a switchable preference. The
            // tick stays visible on the solid blue keyboard selection.
            let side = if narrow { 13. } else { 14. * font };
            row = row.child(div().size(px(side)).flex_none().flex().items_center().justify_center()
                .rounded(px(theme::tokens::radius::CHECKBOX))
                .border_1().border_color(if lit { t.fill_text } else if checked { t.fill } else { t.border_strong })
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
            let has_doc = self.t.doc.is_some() || self.photo_ready();
            let writable = self.t.doc.as_ref().is_some_and(|d| d.forms == 1 || d.can_annotate);
            let mut l = vec![];
            if self.t.doc.is_some() {
                l.push(item(TextTool, "Add text", "Ctrl+T", None, self.note_ready()));
            }
            if writable {
                let ready = !self.t.saving && !self.asking;
                l.extend([
                    item(Save, "Save", "Ctrl+S", None, ready && (self.t.dirty || self.t.inflight > 0)),
                    item(SaveAs, "Save as…", "F12", None, ready),
                    MenuLine::Sep,
                ]);
            }
            l.extend(self.photo_save_lines());
            if self.clean {
                l.extend([item(Open, "Open a file…", "Ctrl+O", None, true), MenuLine::Sep]);
            }
            if self.clean && has_doc {
                l.extend([item(Print, "Print…", "Ctrl+P", None, !self.printing && self.t.doc.as_ref().is_none_or(|d| d.can_print)), MenuLine::Sep]);
            }
            l.extend([
                item(RotateRight, "Rotate right", "Ctrl+R", None, has_doc),
                item(RotateLeft, "Rotate left", "Ctrl+Shift+R", None, has_doc),
                MenuLine::Sep,
            ]);
            // A photo uses the wheel for zoom, and its pixels never take
            // the PDF night palette. Keep those options on the PDF menu.
            if self.t.photo.is_none() {
                l.extend([
                    item(Night, "Night pages", "Ctrl+I", Some(self.settings.night), true),
                    item(FastWheel, "Faster long scrolls", "", Some(self.settings.fast_wheel), true),
                    MenuLine::Sep,
                ]);
            }
            l.extend([
                item(Recent, "Show recent files", "", Some(self.settings.recent), true),
                item(Clean, "Clean view", "Ctrl+Shift+F", Some(self.clean), true),
            ]);
            if self.t.doc.is_none() {
                l.push(item(CleanImages, "Open images in clean view", "", Some(self.settings.clean_images), true));
            }
            if self.t.photo.is_none() {
                l.push(item(CleanPdfs, "Open PDFs in clean view", "", Some(self.settings.clean_pdfs), true));
            }
            l.extend([
                item(Pin, "Pin on top", "Ctrl+Shift+T", Some(self.pinned), true),
                item(Ghost, "Fade when pinned", "", Some(self.settings.ghost), true),
                item(Thumbnails, if self.t.photo.is_some() { "Show image thumbnails" } else { "Show page thumbnails" }, "", Some(self.settings.thumbnails), true),
                MenuLine::Sep,
                item(Update, "Check for updates", "", None, true),
                item(UpdateDaily, "Check for updates daily", "", Some(self.settings.updates), true),
                // Always the last keyboard stop, even when pinned below a short list.
                item(Settings, "Settings…", "Ctrl+,", None, true),
            ]);
            return l;
        }
        if self.t.photo.is_some() {
            let has_image = self.photo_ready();
            let mut lines = vec![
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
                MenuLine::Sep,
                item(Recycle, "Move to Recycle Bin…", "Delete", None, self.t.opening.is_none() && !self.t.saving && !self.asking),
            ]);
            return lines;
        }
        let can_copy = self.t.selection.is_some_and(|s| !s.is_empty()) && self.t.doc.as_ref().is_some_and(|d| d.can_copy);
        let editing = self.menu.and_then(|pos| self.note_under(pos)).is_some();
        vec![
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
            Print => self.ask_print(window, cx),
            RotateRight => self.rotate(1, cx),
            RotateLeft => self.rotate(-1, cx),
            Night => self.toggle_setting(settings_ui::Key::Night, cx),
            Recent => self.toggle_setting(settings_ui::Key::Recent, cx),
            FastWheel => self.toggle_setting(settings_ui::Key::FastWheel, cx),
            Clean => self.toggle_clean(cx),
            CleanImages => self.toggle_setting(settings_ui::Key::CleanImages, cx),
            CleanPdfs => self.toggle_setting(settings_ui::Key::CleanPdfs, cx),
            Pin => self.toggle_pin(cx),
            Ghost => self.toggle_setting(settings_ui::Key::Ghost, cx),
            Thumbnails => self.toggle_setting(settings_ui::Key::Thumbnails, cx),
            Update => self.check_updates(false, cx),
            UpdateDaily => self.toggle_setting(settings_ui::Key::Daily, cx),
            Settings => self.open_settings(window, cx),
            Open => self.ask_open(window, cx),
            FitWindow => self.set_fit(Fit::Page, cx),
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
    pub(super) fn focus_menu(&mut self, keyboard: bool, window: &mut Window) {
        if self.more { self.settings.refresh_opening(); }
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
        let fixed_h = if pin_settings { row_h + SEPARATOR_H } else { 0. }
            + if version { version_h } else { 0. } + info_h;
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
                .font_family(NUM_FONT).text_size(px(12.5 * scale.max(0.8))).text_color(t.text3).child(version_label()));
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
            ("more-menu", 296.)
        } else if photo {
            ("photo-menu", 276.)
        } else {
            ("menu", theme::tokens::size::menu::MIN_WIDTH)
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
        let (left, top) = if self.tab_menu {
            (ww - self.title_fit().rail - width, self.top_h() + 2.)
        } else if self.more {
            let top = if self.clean {
                let below = if self.corner_controls() { self.grip_button() + 20. } else { self.grip_bottom() + 4. };
                if wh - below < 96. { 4. } else { below }
            } else { self.top_h() + 2. };
            let left = if self.corner_controls() {
                ww - width - 8.
            } else if self.clean {
                (ww - width) / 2.
            } else {
                let fit = self.title_fit();
                ww - 3. * fit.caption - 6. - (if fit.theme { fit.button + 2. } else { 0. }) - width
            };
            (left, top)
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
