//! Settings uses one stable frame across sections. The header, navigation and
//! foot stay put while the cards change. Preferences apply immediately.

mod general;

use gpui::{KeyDownEvent, TitlebarOptions, WeakEntity, WindowOptions};

use super::*;
use crate::theme::{Choice, tokens::size::settings as metrics};

const W: f32 = metrics::WIDTH + 160.0;
const H: f32 = 620.0;
const FOOT: f32 = 50.0;
const SIDE: f32 = metrics::SIDEBAR_WIDTH + 24.0;
const TOP: f32 = 88.0;
const GAP: f32 = metrics::CARD_GAP;
const PAD: f32 = 24.0;
/// The About tab's first card (the logo, the name, the version and its button).
const ABOUT_HEAD: f32 = 84.0;
const KEYS_AIR: f32 = 8.0;

use crate::settings::DefaultZoom;
use crate::theme::tokens::size::settings_size_slider as slider;

const SHORTCUTS_TAB: usize = 3;
const ABOUT_TAB: usize = 4;
const TABS: [(&str, &str); 5] = [("General", "gear"), ("Reading", "book"), ("Appearance", "theme"), ("Shortcuts", "keyboard"), ("About", "info")];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Key {
    Recent,
    FastWheel,
    CleanImages,
    CleanPdfs,
    NotesLogin,
    Ghost,
    Night,
    Daily,
}

/// Everything that can be pointed at or reached by Tab, in Tab's order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Item {
    Tab(usize),
    Switch(Key),
    Segment(Group, usize),
    Slider(Slider, u8),
    Shortcut(usize),
    DefaultApps,
    Reminders,
    Reminder(usize),
    CheckNow,
    DataFolder,
    Source,
    License,
    Log,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Group { Pdf, Photos, Toolbar, Theme, Zoom, PdfSide, ImageSide, Keys }

impl Group {
    fn label(self) -> &'static str {
        match self {
            Self::Pdf => "Open PDFs in",
            Self::Photos => "Open images in",
            Self::Toolbar => "Clean view controls",
            Self::Theme => "Theme", Self::Zoom => "Default PDF zoom",
            Self::PdfSide => "PDF sidebar", Self::ImageSide => "Image sidebar", Self::Keys => "Show",
        }
    }

    fn choices(self) -> &'static [&'static str] {
        match self {
            Self::Pdf | Self::Photos => &["New window", "New tab"],
            Self::Toolbar => &["Top right", "Top edge"],
            Self::Theme => &["System", "Light", "Dark", "OLED"],
            Self::Zoom => &["Fit page", "Fit width", "As last time"],
            Self::PdfSide | Self::ImageSide => &["Edge + F9", "F9 only", "Off"],
            Self::Keys => &["Files", "Reading", "Editing"],
        }
    }
}

/// SkyGlide's title/detail rhythm, with quiet icons on a shared left rail.
/// About and the shortcut reference have denser rows to fit the same frame.
fn row_height(tab: usize) -> f32 {
    match tab {
        0 => metrics::ROW_HEIGHT + 12.,
        SHORTCUTS_TAB => metrics::ROW_HEIGHT - 2.,
        ABOUT_TAB => metrics::ROW_HEIGHT + 16.,
        _ => 2. * theme::tokens::size::CONTROL_HEIGHT,
    }
}

fn item_icon(item: Item) -> &'static str {
    match item {
        Item::Segment(group, _) => match group {
            Group::Photos => "photo",
            Group::Pdf => "document",
            Group::Toolbar => "toolbar",
            Group::Theme => "theme",
            Group::Zoom => "fit-page",
            Group::PdfSide | Group::ImageSide => "sidebar",
            Group::Keys => "keyboard",
        },
        Item::Switch(key) => match key {
            Key::CleanImages => "photo",
            Key::CleanPdfs => "clean",
            Key::NotesLogin => "daily",
            Key::Recent => "history",
            Key::FastWheel => "scroll",
            Key::Night => "moon",
            Key::Ghost => "fade",
            Key::Daily => "daily",
        },
        Item::Slider(Slider::Size, _) => "size",
        Item::Slider(Slider::Opacity, _) => "opacity",
        Item::DefaultApps => "system",
        Item::Reminders => "pin",
        Item::DataFolder => "open",
        Item::Source => "code",
        Item::License => "license",
        Item::Log => "log",
        _ => "info",
    }
}

fn shortcut_caps(keys: &'static str, t: &Theme) -> Div {
    let cap = |key: &'static str| {
        div().flex_none().h(px(24.)).min_w(px(24.)).px(px(7.))
            .flex().items_center().justify_center()
            .rounded(px(theme::tokens::radius::CHECKBOX)).bg(t.control_track())
            .border_1().border_color(t.glass_stroke)
            .font_family(NUM_FONT).text_size(px(12.5)).text_color(t.text).child(key)
    };
    let mut group = div().flex_none().flex().gap(px(6.)).items_center();
    let (sep, label) = if keys.contains(", then ") { (", then ", "then") } else { (" / ", "/") };
    for (i, key) in keys.split(sep).enumerate() {
        if i > 0 { group = group.child(div().text_size(px(12.)).text_color(t.text2).child(label)); }
        group = group.child(cap(key));
    }
    group
}

const ZOOMS: [DefaultZoom; 3] = [DefaultZoom::Page, DefaultZoom::Width, DefaultZoom::Last];
// The selector is a filter, not a preference. Keep the height steady while browsing.
const SHORTCUTS: [[(&str, &str); 9]; 3] = [
    [
        ("Open / Notes / Print", "Ctrl+O / Ctrl+N / Ctrl+P"),
        ("Save / Save as", "Ctrl+S / F12"),
        ("Next tab / Close tab", "Ctrl+Tab / Ctrl+W"),
        ("Previous tab", "Ctrl+Shift+Tab"),
        ("Two side by side", "Ctrl+Shift+S"),
        ("Sync scroll", "Ctrl+Shift+L"),
        ("Pin on top", "Ctrl+Shift+T"),
        ("More / Settings", "F10 / Ctrl+,"),
        ("Dismiss a menu or dialog", "Esc"),
    ], [
        ("Find / Go to page", "Ctrl+F / Ctrl+G"),
        ("Next match / Previous match", "F3 / Shift+F3"),
        ("Zoom in / Zoom out", "Ctrl++ / Ctrl+−"),
        ("Actual size / Fit page", "Ctrl+0 / Ctrl+9"),
        ("Scroll one screen", "Page Up / Page Down"),
        ("First page / Last page", "Home / End"),
        ("Sidebar", "F9"),
        ("Night pages", "Ctrl+I"),
        ("Clean view", "Ctrl+Shift+F"),
    ], [
        ("Rotate right / Rotate left", "Ctrl+R / Ctrl+Shift+R"),
        ("Previous photo / Next photo", "← / →"),
        ("Copy text or image", "Ctrl+C"),
        ("Move photo to Recycle Bin", "Delete, then Delete"),
        ("Add PDF text / New line", "Ctrl+T / Shift+Enter"),
        ("Select all text", "Ctrl+A"),
        ("Cut / Paste in a form", "Ctrl+X / Ctrl+V"),
        ("Undo / Redo in a form", "Ctrl+Z / Ctrl+Y"),
        ("Save rotation / Export PNG", "Ctrl+S / F12"),
    ],
];

const TRACK: f32 = 190.0;
const KNOB_PAD: f32 = 9.0;
const RUN: f32 = TRACK - 2.0 * KNOB_PAD;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Slider { Size, Opacity }

impl Slider {
    fn bounds(self) -> (f32, f32) {
        match self {
            Self::Size => (slider::MIN, slider::MAX),
            Self::Opacity => (50., 100.),
        }
    }

    fn value(self, snap: &Snap) -> u8 {
        match self {
            Self::Size => snap.size,
            Self::Opacity => snap.opacity,
        }
    }

    fn at(self, x: f32) -> u8 {
        let start = W - PAD - 1.0 - 12.0 - TRACK + KNOB_PAD;
        let fraction = ((x - start) / RUN).clamp(0.0, 1.0);
        match self {
            Self::Opacity => crate::settings::opacity_at(fraction),
            Self::Size => crate::settings::stepped((slider::MIN + fraction * (slider::MAX - slider::MIN)).round() as i32,
                slider::MIN as u8, slider::MAX as u8),
        }
    }

    fn key(self, current: u8, key: &str) -> u8 {
        let (min, max) = self.bounds();
        let step = if self == Self::Size { slider::STEP } else { 5. };
        match key {
            "home" => min as u8,
            "end" => max as u8,
            "left" | "down" => (current as f32 - step).max(min) as u8,
            _ => (current as f32 + step).min(max) as u8,
        }
    }
}

use crate::theme::CHOICES as THEMES;

const DATA_TITLE: &str = "Where your data is";

/// A path cut in the middle to `max` characters, so its drive and its last folder both show.
fn middle_elide(path: &str, max: usize) -> String {
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= max {
        return path.to_string();
    }
    let tail = max * 3 / 5;
    let head = max.saturating_sub(tail + 1);
    format!("{}…{}", chars[..head].iter().collect::<String>(), chars[chars.len() - tail..].iter().collect::<String>())
}

/// The rows of a tab's cards, in order (each inner list is a card).
fn cards(tab: usize) -> Vec<Vec<Item>> {
    match tab {
        0 => vec![
            vec![Item::Segment(Group::Photos, 0), Item::Segment(Group::Pdf, 0)],
            vec![Item::Switch(Key::CleanImages), Item::Switch(Key::CleanPdfs)],
            vec![Item::Switch(Key::Recent), Item::DefaultApps],
            vec![Item::Switch(Key::NotesLogin), Item::Reminders],
        ],
        1 => vec![
            vec![Item::Segment(Group::Zoom, 0), Item::Switch(Key::FastWheel)],
            vec![Item::Segment(Group::PdfSide, 0), Item::Segment(Group::ImageSide, 0)],
            vec![Item::Segment(Group::Toolbar, 0)],
        ],
        2 => vec![
            vec![Item::Segment(Group::Theme, 0), Item::Slider(Slider::Size, 0), Item::Switch(Key::Night)],
            vec![Item::Switch(Key::Ghost), Item::Slider(Slider::Opacity, 0)],
        ],
        SHORTCUTS_TAB => vec![std::iter::once(Item::Segment(Group::Keys, 0))
            .chain((0..SHORTCUTS[0].len()).map(Item::Shortcut)).collect()],
        _ => vec![vec![Item::Switch(Key::Daily)], vec![Item::DataFolder], vec![Item::Source, Item::License, Item::Log]],
    }
}

/// Body child for the keyboard target. About has a separate header card.
fn card_index(tab: usize, item: Item) -> Option<usize> {
    if matches!(item, Item::Tab(_) | Item::Close) {
        return None;
    }
    if tab == ABOUT_TAB && item == Item::CheckNow {
        return Some(0);
    }
    if tab == 0 && let Item::Reminder(i) = item {
        return Some(cards(0).len() + i);
    }
    cards(tab).iter().position(|items| items.contains(&item)).map(|i| i + usize::from(tab == ABOUT_TAB))
}

const DESCRIPTIONS: [&str; 5] = [
    "Choose where files open and how Skyleaf starts.",
    "Set zoom, navigation and clean view controls.",
    "Choose colours, control size and window opacity.",
    "Choose a category to see its keyboard shortcuts.",
    "PDFs, photos and notes",
];

#[derive(Clone, Copy, PartialEq, Eq)]
struct Snap {
    kind: theme::Kind,
    choice: Choice,
    windows: bool,
    images: bool,
    toolbar: bool,
    zoom: DefaultZoom,
    pdf_side: usize,
    image_side: usize,
    opacity: u8,
    size: u8,
    last_check: u64,
    flags: [(Key, bool); 8],
}

pub(super) struct SettingsWindow {
    reader: WeakEntity<Reader>,
    snap: Snap,
    tab: usize,
    focus: FocusHandle,
    /// What the keyboard is on (the ring shows only after a key was used).
    focused: Option<Item>,
    keyboard: bool,
    dragging: Option<(Slider, u8)>,
    keys: usize,
    general: general::General,
    body: gpui::ScrollHandle,
    /// Only the latest timer matters while dragging the slider or the window.
    saved: Option<gpui::Task<()>>,
    /// The last change couldn't be written (the note says so in red).
    save_failed: bool,
    applied_dark: Option<bool>,
    backdrop: Option<crate::glass::Backdrop>,
    moved: Option<gpui::Task<()>>,
    retake: bool,
    _subscriptions: Vec<gpui::Subscription>,
}

/// Above a pinned reader Settings has to be pinned too, or it opens behind it.
fn stand_over(window: &Window, pinned: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };
    if let Some(hwnd) = backdrop::hwnd(window) {
        let order = if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let _ = unsafe { SetWindowPos(hwnd, Some(order), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }
}

impl Reader {
    /// Opens Settings (or brings it to the front): centred on this window, on glass taken
    /// before it shows.
    pub(super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.refresh_settings(cx);
        self.close_menus();
        if let Some(h) = self.settings_window
            && h.update(cx, |_, w, _| {
                stand_over(w, self.pinned);
                w.activate_window();
            }).is_ok()
        {
            return;
        }
        let scale = window.scale_factor();
        let (mut w, mut h) = (W, H);
        let center = window.bounds().center();
        let mut origin = point(center.x - px(w / 2.), center.y - px(h / 2.));
        if let Some(d) = window.display(cx) {
            let b = d.bounds();
            w = W.min((f32::from(b.size.width) - 16.).max(448.));
            h = H.min((f32::from(b.size.height) - 72.).max(380.));
            let start = b.origin + point(px(8.), px(8.));
            origin.x = (center.x - px(w / 2.)).min(b.origin.x + b.size.width - px(w + 8.)).max(start.x);
            origin.y = (center.y - px(h / 2.)).min(b.origin.y + b.size.height - px(h + 64.)).max(start.y);
        }
        let t = self.theme();
        // (window bounds are in logical screen pixels; the picture is taken in device ones)
        let (sx, sy) = (f32::from(origin.x) * scale, f32::from(origin.y) * scale);
        let backdrop = backdrop::transparency_on().then(|| crate::glass::take_screen((sx.round() as i32, sy.round() as i32, (w * scale).round() as i32, (h * scale).round() as i32), scale, t.kind)).flatten();
        let reader = cx.weak_entity();
        let snap = self.settings_snap();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(origin, size(px(w), px(h))))),
            titlebar: Some(TitlebarOptions { title: Some("Skyleaf Settings".into()), appears_transparent: true, ..Default::default() }),
            is_resizable: false,
            is_minimizable: false,
            app_id: Some("Skyleaf".into()),
            ..Default::default()
        };
        let pinned = self.pinned;
        match cx.open_window(options, |window, cx| {
            stand_over(window, pinned);
            cx.new(|cx| SettingsWindow::new(reader, snap, backdrop, window, cx))
        }) {
            Ok(handle) => self.settings_window = Some(handle),
            Err(_) => self.show_toast("Windows couldn't open Settings".into(), cx),
        }
    }

    /// The menu, grip and keyboard share the same change and persistence
    /// path as Settings. Only these entry points need a reader notification.
    pub(super) fn toggle_setting(&mut self, key: Key, cx: &mut Context<Self>) {
        if !self.apply_setting(Item::Switch(key), cx) {
            self.show_error("Couldn’t save this setting to disk.".into(), cx);
            return;
        }
        let on = self.setting_on(key);
        let label = match key {
            Key::Night => if on { "Night pages on" } else { "Night pages off" },
            Key::Ghost => if on { "Pinned window fades" } else { "Pinned window stays opaque" },
            // (the others are only in Settings, which says "Saved" itself)
            _ => return,
        };
        self.show_toast(label.into(), cx);
    }

    /// Report persistence to the originating control. A change in Settings
    /// must not replace a pending photo action or dismiss a reader error.
    fn apply_setting(&mut self, item: Item, cx: &mut Context<Self>) -> bool {
        match item {
            Item::Switch(Key::Recent) => {
                self.settings.recent = !self.settings.recent;
                self.recent_dirty = true;
            }
            Item::Switch(Key::FastWheel) => {
                self.settings.fast_wheel = !self.settings.fast_wheel;
            }
            Item::Switch(Key::CleanImages) => self.settings.clean_images = !self.settings.clean_images,
            Item::Switch(Key::CleanPdfs) => self.settings.clean_pdfs = !self.settings.clean_pdfs,
            Item::Switch(Key::NotesLogin) => {
                let on = !self.settings.notes_login;
                if let Err(reason) = crate::notes::at_login(on) {
                    self.show_error(reason, cx);
                    return false;
                }
                self.settings.notes_login = on;
            }
            Item::Switch(Key::Ghost) => {
                self.settings.ghost = !self.settings.ghost;
                // Older builds allowed a 100% fade. Give the switch a visible effect.
                if self.settings.ghost && self.settings.pin_opacity == 100 {
                    self.settings.pin_opacity = crate::settings::Settings::default().pin_opacity;
                }
                self.sync_pin_fade(cx);
            }
            Item::Switch(Key::Night) => {
                self.settings.night = !self.settings.night;
                self.drop_thumbs();
            }
            Item::Switch(Key::Daily) => self.settings.updates = !self.settings.updates,
            Item::Segment(Group::Pdf, n) => self.settings.new_windows = n == 0,
            Item::Segment(Group::Photos, n) => self.settings.image_windows = n == 0,
            Item::Segment(Group::Toolbar, n) => {
                self.settings.clean_toolbar = n == 1;
                self.grip = false;
            }
            Item::Segment(Group::Zoom, n) => {
                self.settings.default_zoom = ZOOMS[n];
                if !self.clean && self.t.doc.is_some() && ZOOMS[n] != DefaultZoom::Last {
                    let (fit, _) = Self::opening_zoom(ZOOMS[n], self.settings.zoom);
                    self.set_fit(fit, cx);
                }
            }
            Item::Segment(group @ (Group::PdfSide | Group::ImageSide), n) => {
                self.set_sidebar_pref(group == Group::ImageSide, crate::settings::Sidebar {
                    enabled: n != 2, edge: n == 0,
                });
            }
            Item::Slider(Slider::Opacity, n) => self.apply_pin_opacity(n, cx),
            Item::Slider(Slider::Size, n) => self.settings.ui_size = n,
            Item::Segment(Group::Theme, n) => {
                self.settings.theme = THEMES[n];
                self.system_light = backdrop::system_light();
                self.applied = None;
            }
            _ => return true,
        }
        cx.notify();
        let saved = self.save_settings(cx);
        if !saved && item == Item::Switch(Key::NotesLogin) {
            // (Windows must not start what the settings on disk know nothing of)
            self.settings.notes_login = !self.settings.notes_login;
            let _ = crate::notes::at_login(self.settings.notes_login);
        }
        saved
    }

    fn settings_snap(&self) -> Snap {
        let keys = [Key::Recent, Key::FastWheel, Key::CleanImages, Key::CleanPdfs, Key::NotesLogin, Key::Ghost, Key::Night, Key::Daily];
        Snap { kind: theme::kind_for(self.settings.theme, self.system_light), choice: self.settings.theme,
            windows: self.settings.new_windows, images: self.settings.image_windows, toolbar: self.settings.clean_toolbar,
            zoom: self.settings.default_zoom, pdf_side: self.settings.pdf_side.selection(), image_side: self.settings.image_side.selection(),
            opacity: self.saved_pin_percent(), size: self.settings.ui_size, last_check: self.settings.update_checked, flags: keys.map(|k| (k, self.setting_on(k))) }
    }

    fn setting_on(&self, key: Key) -> bool {
        match key {
            Key::Recent => self.settings.recent,
            Key::FastWheel => self.settings.fast_wheel,
            Key::CleanImages => self.settings.clean_images,
            Key::CleanPdfs => self.settings.clean_pdfs,
            Key::NotesLogin => self.settings.notes_login,
            Key::Ghost => self.settings.ghost,
            Key::Night => self.settings.night,
            Key::Daily => self.settings.updates,
        }
    }
}

impl Snap {
    fn selected(&self, group: Group, keys: usize) -> usize {
        match group {
            Group::Pdf => usize::from(!self.windows),
            Group::Photos => usize::from(!self.images),
            Group::Toolbar => usize::from(self.toolbar),
            Group::Theme => THEMES.iter().position(|&c| c == self.choice).unwrap_or(0),
            Group::Zoom => ZOOMS.iter().position(|&z| z == self.zoom).unwrap_or(0),
            Group::PdfSide => self.pdf_side,
            Group::ImageSide => self.image_side,
            Group::Keys => keys,
        }
    }
}

impl SettingsWindow {
    /// Keep drag previews local. Saving on every pointer move would write the profile
    /// repeatedly and compete with the reader's settings observer.
    fn move_slider(&mut self, which: Slider, x: f32, window: &Window, cx: &mut Context<Self>) {
        let n = which.at(x + W - f32::from(window.viewport_size().width));
        if self.dragging != Some((which, n)) {
            self.dragging = Some((which, n));
            cx.notify();
        }
    }

    fn release_slider(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((which, n)) = self.dragging.take() {
            if which.value(&self.snap) != n {
                self.activate(Item::Slider(which, n), window, cx);
            } else {
                cx.notify();
            }
        }
    }

    fn new(reader: WeakEntity<Reader>, snap: Snap, backdrop: Option<crate::glass::Backdrop>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus);
        let mut subscriptions = vec![];
        if let Some(r) = reader.upgrade() {
            // (observers run once the reader's update is over: reading it is safe here)
            subscriptions.push(cx.observe(&r, |this, r, cx| {
                // Scrolling or decoding in the reader does not change Settings.
                let next = r.read(cx).settings_snap();
                if this.snap != next {
                    this.snap = next;
                    cx.notify();
                }
            }));
            // (closed with the window it belongs to)
            subscriptions.push(cx.observe_release_in(&r, window, |_, _, w, _| w.remove_window()));
        }
        subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.refresh_reminders(None, false, cx);
            } else if this.dragging.take().is_some() {
                cx.notify();
            }
        }));
        // a window that was moved takes its glass again once it has stood still a moment
        subscriptions.push(cx.observe_window_bounds(window, |this, _, cx| {
            this.moved = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                let _ = this.update(cx, |this, cx| {
                    this.retake = true;
                    cx.notify();
                });
            }));
        }));
        Self { reader, snap, tab: 0, focus, focused: None, keyboard: false, dragging: None, keys: 0, general: general::General::default(), body: gpui::ScrollHandle::new(), saved: None, save_failed: false, applied_dark: None, backdrop, moved: None, retake: false, _subscriptions: subscriptions }
    }

    fn items(&self) -> Vec<Item> {
        let mut v: Vec<Item> = (0..TABS.len()).map(Item::Tab).collect();
        if self.tab == ABOUT_TAB {
            v.push(Item::CheckNow);
        }
        for card in cards(self.tab) {
            v.extend(card.into_iter().filter(|it| !matches!(it, Item::Shortcut(_))));
        }
        if self.tab == 0 {
            v.extend((0..self.general.entries().len()).map(Item::Reminder));
        }
        v.push(Item::Close);
        v
    }

    fn activate(&mut self, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        match item {
            Item::Shortcut(_) => return,
            Item::Segment(Group::Keys, n) => self.keys = n,
            Item::Tab(i) => {
                if self.tab != i {
                    self.tab = i;
                    self.dragging = None;
                    self.body = gpui::ScrollHandle::new();
                    self.refresh_reminders(None, false, cx);
                }
            }
            Item::Close => window.remove_window(),
            Item::DefaultApps => self.open_defaults(cx),
            Item::Reminders => self.toggle_reminders(cx),
            Item::Reminder(i) => self.refresh_reminders(Some(i), false, cx),
            Item::Source => cx.open_url("https://github.com/zoranmod/skyleaf"),
            Item::License => cx.open_url("https://github.com/zoranmod/skyleaf/blob/main/LICENSE"),
            Item::Log => {
                // (in File Explorer, chosen: it may not exist yet when nothing has gone wrong)
                if let Some(path) = crate::log_path() {
                    let mut c = std::process::Command::new("explorer.exe");
                    if path.exists() { c.arg(format!("/select,{}", path.display())) } else { c.arg(path.parent().unwrap_or(&path)) };
                    let _ = c.spawn();
                }
            }
            Item::DataFolder => {
                if let Some(dir) = std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("Skyleaf")) {
                    let _ = std::process::Command::new("explorer.exe").arg(dir).spawn();
                }
            }
            // (the reader is changed once this update is over, never inside it: a change there
            // can make Windows ask this window to draw at once)
            Item::CheckNow => {
                if let Some(r) = self.reader.upgrade() {
                    // The update card lives in the reader. Do not leave the
                    // floating Settings window covering the result.
                    window.remove_window();
                    cx.defer(move |cx| r.update(cx, |r, cx| r.check_updates(false, cx)));
                }
            }
            Item::Switch(_) | Item::Segment(_, _) | Item::Slider(_, _) => {
                if let Some(r) = self.reader.upgrade() {
                    // ("Saved" only once the file is written; a failed write says so instead)
                    let me = cx.entity().downgrade();
                    cx.defer(move |cx| {
                        let ok = r.update(cx, |r, cx| r.apply_setting(item, cx));
                        let _ = me.update(cx, |s, cx| s.say_saved(ok, cx));
                    });
                }
            }
        }
        cx.notify();
    }

    /// The quiet "Saved" (Sky design D18), for about a second and a half.
    fn say_saved(&mut self, ok: bool, cx: &mut Context<Self>) {
        self.save_failed = !ok;
        cx.notify();
        if !ok {
            self.saved = None;
            return;
        }
        self.saved = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(crate::theme::tokens::size::note::SAVED_MS as u64)).await;
            let _ = this.update(cx, |this, cx| {
                this.saved = None;
                cx.notify();
            });
        }));
    }

    fn focus_item(&mut self, item: Item) {
        self.keyboard = true;
        self.focused = Some(item);
        if let Some(index) = card_index(self.tab, item) {
            // The shortcut list can exceed the body height. Its only focusable
            // element is the first row, so keep that row in view.
            if self.tab == SHORTCUTS_TAB {
                self.body.scroll_to_top_of_item(index);
            } else {
                self.body.scroll_to_item(index);
            }
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev.keystroke.key.as_str() {
            "tab" => {
                let items = self.items();
                let at = self.focused.and_then(|f| items.iter().position(|i| *i == f));
                let n = items.len();
                let next = match (at, ev.keystroke.modifiers.shift) {
                    (None, false) => 0,
                    (None, true) => n - 1,
                    (Some(i), false) => (i + 1) % n,
                    (Some(i), true) => (i + n - 1) % n,
                };
                self.focus_item(items[next]);
            }
            "pageup" | "pagedown" => {
                let step = (f32::from(self.body.bounds().size.height) - 32.).max(32.);
                let by = if ev.keystroke.key == "pagedown" { -step } else { step };
                let mut pos = self.body.offset();
                pos.y = px((f32::from(pos.y) + by).clamp(-f32::from(self.body.max_offset().height), 0.));
                self.body.set_offset(pos);
                if self.focused.is_some_and(|item| card_index(self.tab, item).is_some()) {
                    self.focused = Some(Item::Tab(self.tab));
                }
                self.keyboard = true;
            }
            key @ ("left" | "right" | "up" | "down" | "home" | "end")
                if matches!(self.focused, Some(Item::Slider(_, _))) => {
                if let Some(item @ Item::Slider(which, _)) = self.focused {
                    self.focus_item(item);
                    self.activate(Item::Slider(which, which.key(which.value(&self.snap), key)), window, cx);
                }
            }
            "up" | "down" | "home" | "end" => {
                let Some(Item::Tab(current)) = self.focused else { return };
                let next = match ev.keystroke.key.as_str() {
                    "up" => (current + TABS.len() - 1) % TABS.len(),
                    "down" => (current + 1) % TABS.len(),
                    "home" => 0,
                    _ => TABS.len() - 1,
                };
                self.activate(Item::Tab(next), window, cx);
                self.focus_item(Item::Tab(next));
            }
            "space" | "enter" if !ev.is_held => {
                // (the theme is one stop: the arrows choose it, Space keeps what they chose)
                if let Some(item) = self.focused.filter(|i| !matches!(i, Item::Segment(_, _) | Item::Slider(_, _))) {
                    self.focus_item(item);
                    self.activate(item, window, cx);
                }
            }
            "left" | "right" => {
                let right = ev.keystroke.key == "right";
                if let Some(item) = self.focused {
                    self.focus_item(item);
                }
                if let Some(Item::Segment(group, _)) = self.focused {
                    let count = group.choices().len();
                    let next = (self.snap.selected(group, self.keys) + if right { 1 } else { count - 1 }) % count;
                    self.activate(Item::Segment(group, next), window, cx);
                }
            }
            "escape" => window.remove_window(),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.reader.upgrade().is_none() {
            return div().into_any_element();
        }
        let Snap { kind, last_check, flags, .. } = self.snap;
        let t = theme::theme(kind);
        t.use_for_icons();
        // (the keys come to Settings whatever was clicked in it last)
        if window.focused(cx).is_none() {
            window.focus(&self.focus);
        }
        if self.applied_dark != Some(t.dark()) {
            backdrop::apply(window, t.dark());
            self.applied_dark = Some(t.dark());
        }
        // (a theme changed here: the glass is tinted again for it; transparency off: solid)
        if self.backdrop.as_ref().is_some_and(|b| b.kind != t.kind) {
            self.retake = true;
        }
        if !backdrop::transparency_on() {
            self.retake = false;
            if let Some(old) = self.backdrop.take() {
                let _ = window.drop_image(old.image);
            }
        }
        if self.retake {
            self.retake = false;
            if let Some(hwnd) = backdrop::hwnd(window)
                && let Some(new) = crate::glass::take_behind(hwnd, window.scale_factor(), t.kind)
                && let Some(old) = self.backdrop.replace(new)
            {
                let _ = window.drop_image(old.image);
            }
            if self.backdrop.as_ref().is_some_and(|b| b.kind != t.kind) && let Some(old) = self.backdrop.take() {
                let _ = window.drop_image(old.image);
            }
        }
        let height = f32::from(window.viewport_size().height);
        let width = f32::from(window.viewport_size().width);
        let compact = width < 768.;
        // Allow the longest selector label at the 640 px sidebar breakpoint.
        let narrow = width < 580. || (metrics::WIDTH..684.).contains(&width);
        let rail = width < metrics::WIDTH;
        // A portrait monitor at high scaling can be narrower than the
        // family's regular 640 px window. Keep the controls on screen.
        let side = if rail { 64. } else if compact { metrics::SIDEBAR_WIDTH } else { SIDE };
        let glyphs = !compact && self.tab != SHORTCUTS_TAB;
        let on = |k: Key| flags.iter().any(|(key, on)| *key == k && *on);
        let ring = |d: Stateful<Div>, item: Item| {
            super::key_ring(d, self.keyboard && self.focused == Some(item), crate::theme::tokens::radius::CARD, &t)
        };
        let hover = t.hover_tile(false, true);
        let row_hover = t.hover_tile(false, false);
        let text = t.text;

        // the column of tabs
        let strip = if t.dark() { with_alpha(gpui::black(), 30.0 / 255.0) } else { with_alpha(gpui::black(), 12.0 / 255.0) };
        let tabs = TABS.iter().enumerate().map(|(i, (name, glyph))| {
            let chosen = self.tab == i;
            let item = Item::Tab(i);
            let d = div()
                .id(("settings-tab", i))
                .h(px(metrics::TAB[1] + 8.0))
                .w(px(side - 24.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .when(rail, |d| d.justify_center().tooltip(super::tip(*name, &t)))
                .when(!rail, |d| d.pl(px(12.0)))
                .rounded(px(crate::theme::tokens::radius::CARD))
                .text_size(px(15.5))
                .text_color(if chosen { t.fill_text } else { t.text2 })
                // (the chosen tab keeps its white icon under the pointer: no tile group there)
                .when(chosen, |d| d.bg(t.fill).font_weight(FontWeight::SEMIBOLD))
                .when(!chosen, |d| d.group(crate::theme::TILE_GROUP).hover(move |s| hover.on(s).text_color(text)))
                .child(icon(glyph, 18.0, if chosen { t.fill_text } else { t.text2 }))
                .when(!rail, |d| d.child(*name))
                .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                    this.keyboard = false;
                    this.focused = Some(item);
                    this.activate(item, w, cx);
                }));
            ring(d, item)
        }).collect::<Vec<_>>();
        let column = div()
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(px(side))
            .bg(strip)
            .border_r_1()
            .border_color(t.glass_stroke)
            .child(
                div().absolute().left(px(if rail { 14. } else { 18. })).top(px(22.0)).flex().items_center().gap(px(10.0))
                    .child(super::logo(36.0))
                    .when(!rail, |d| d.child(div().flex().flex_col()
                        .child(div().font_family(DISPLAY_FONT).text_size(px(15.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("Skyleaf"))
                        .child(div().text_size(px(12.0)).text_color(t.text2).child("Settings")))),
            )
            .child(div().absolute().left(px(12.0)).top(px(TOP)).flex().flex_col().gap(px(4.0)).children(tabs));

        // (its place and colour say on or off, no word is needed beside it)
        let switch = |on: bool| {
            div().flex().items_center().gap(px(10.0))
                .child(
                    div().w(px(40.0)).h(px(20.0)).rounded_full().flex().items_center().px(px(3.0))
                        .when(on, |d| d.bg(t.fill).justify_end())
                        .when(!on, |d| d.border_1().border_color(t.border_strong))
                        .child(div().size(px(if on { 14.0 } else { 12.0 })).rounded_full().bg(if on { gpui::white() } else { t.text2 })),
                )
        };
        let button = |id: &'static str, label: &'static str, item: Item, cx: &mut Context<Self>| {
            let d = div()
                .id((id, if let Item::Reminder(i) = item { i } else { 0 }))
                .h(px(32.0))
                .w(px(if compact { 104. } else { 122. }))
                .flex_none()
                .justify_center()
                .cursor_pointer()
                .flex()
                .items_center()
                .rounded(px(crate::theme::tokens::radius::CONTROL))
                .bg(t.control_track())
                .border_1()
                .border_color(t.glass_stroke)
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text)
                .hover(move |s| hover.on(s))
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                    this.keyboard = false;
                    this.focused = Some(item);
                    this.activate(item, w, cx);
                }));
            ring(d, item)
        };
        let link = |id: &'static str, label: SharedString, item: Item, cx: &mut Context<Self>| {
            let d = div()
                .id(id)
                .text_size(px(13.0))
                .text_color(t.accent_fg)
                .cursor(CursorStyle::PointingHand)
                .hover(|s| s.underline())
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                    this.keyboard = false;
                    this.focused = Some(item);
                    this.activate(item, w, cx);
                }));
            ring(d, item)
        };
        // a row: its words on the left (and a second line in `muted`), its control on the right
        let row = |id: ((&'static str, usize), Item), title: &'static str, sub: Option<SharedString>, control: AnyElement, click: Option<Item>, cx: &mut Context<Self>| {
            // Below the usual minimum, give the selector an entire line.
            // Neither a clipped setting name nor an abbreviated option is useful.
            if narrow && matches!(id.1, Item::Segment(_, _) | Item::Slider(_, _)) {
                return div().id(id.0).px(px(12.)).h(px(80.)).flex_none().flex().flex_col()
                    .justify_center().gap(px(6.))
                    .child(div().flex().items_center().justify_between()
                        .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(title))
                        .when_some(sub, |d, s| d.child(div().text_size(px(12.5)).text_color(t.text2).child(s))))
                    .child(div().flex().justify_end().child(control));
            }
            let failure = match id.1 {
                Item::DefaultApps => self.general.defaults_error.as_ref(),
                Item::Reminders => self.general.reminders_error.as_ref(),
                _ => None,
            };
            let d = div()
                .id(id.0)
                .group(super::ROW_GROUP)
                // (the choice above the shortcuts needs air round it)
                .h(px(row_height(self.tab) + if matches!(id.1, Item::Segment(Group::Keys, _)) { KEYS_AIR } else { 0. })).flex_none()
                .px(px(12.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .rounded(px(crate::theme::tokens::radius::CARD))
                .when(glyphs, |d| d.child(svg().path(icons::path(item_icon(id.1)))
                    .size(px(theme::tokens::size::ICON_GRID)).flex_none().text_color(t.text2)
                    .when(click.is_some(), |v| v.group_hover(super::ROW_GROUP, move |s| s.text_color(row_hover.ink)))))
                .child(
                    div().flex_1().min_w_0().flex().flex_col()
                        .child(div().text_size(px(if self.tab == SHORTCUTS_TAB || compact { 14. } else { 15.5 }))
                            .when(self.tab != SHORTCUTS_TAB, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .text_color(t.text).truncate().child(title))
                        // (the second line brightens on the row's tile, so it still reads on the blue;
                        // a folder is written in Cascadia, section 4)
                        .children(sub.map(|s| div().text_size(px(13.0)).text_color(t.text2).truncate()
                            .when(title == DATA_TITLE, |d| d.font_family(NUM_FONT))
                            .group_hover(super::ROW_GROUP, move |st| st.text_color(text))
                            .when(failure.is_some(), |d| d.flex().items_center().gap(px(5.)).text_color(t.err)
                                .child(icon("warn", 14., t.err)))
                            .child(s))),
                )
                .when_some(failure, |d, message| d.tooltip(super::tip(message.clone(), &t)))
                .child(control);
            match click {
                Some(item) => ring(
                    d.cursor(CursorStyle::PointingHand).hover(move |s| row_hover.on(s)).on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                        this.keyboard = false;
                        this.focused = Some(item);
                        this.activate(item, w, cx);
                    })),
                    item,
                ),
                None => d,
            }
        };
        let card = |rows: Vec<AnyElement>| {
            let mut c = div().flex().flex_col().flex_none().rounded(px(crate::theme::tokens::radius::CARD)).bg(t.glass_card).border_1().border_color(t.glass_stroke);
            for (i, r) in rows.into_iter().enumerate() {
                if i > 0 {
                    c = c.child(div().h(px(1.)).flex_none().ml(px(if glyphs { 44. } else { 12. }))
                        .mr(px(12.)).bg(t.glass_stroke));
                }
                c = c.child(r);
            }
            c
        };

        let snap = &self.snap;
        let key_set = self.keys;
        let mut body: Vec<AnyElement> = vec![];
        if self.tab == ABOUT_TAB {
            // About (section 11): the logo, the name, the version and the button that checks
            body.push(
                card(vec![
                    div().h(px(ABOUT_HEAD - 2.0)).px(px(16.0)).flex().items_center().gap(px(14.0))
                        .child(super::logo(44.0))
                        .child(div().flex_1().flex().flex_col().gap(px(2.0))
                            .child(div().font_family(DISPLAY_FONT).text_size(px(15.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("Skyleaf"))
                            .child(div().flex().gap(px(4.0)).text_size(px(13.0)).text_color(t.text2).child("Version").child(div().font_family(NUM_FONT).child(env!("CARGO_PKG_VERSION")))))
                        .child(ring(
                            super::primary_look(div().id("settings-check").h(px(32.0)).px(px(16.0)).flex().items_center(), &t)
                                .child("Check for updates")
                                .on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                                    this.keyboard = false;
                                    this.focused = Some(Item::CheckNow);
                                    this.activate(Item::CheckNow, w, cx);
                                })),
                            Item::CheckNow,
                        ))
                        .into_any_element(),
                ])
                .into_any_element(),
            );
        }
        for (k, items) in cards(self.tab).into_iter().enumerate() {
            let rows: Vec<AnyElement> = items
                .into_iter()
                .enumerate()
                .map(|(j, item)| {
                    let id = (("settings-row", k * 10 + j), item);
                    match item {
                        Item::Switch(key) => {
                            let (title, sub): (&str, &str) = match key {
                                Key::Recent => ("Show recent files", "Keep a list on the start screen"),
                                Key::FastWheel => ("Faster long scrolls", "Scroll farther with repeated wheel turns"),
                                Key::CleanImages => ("Open images in clean view", "Show just the photo, without the title bar"),
                                Key::NotesLogin => ("Bring notes back at sign-in", "All of them, as you left them"),
                                Key::CleanPdfs => ("Open PDFs in clean view", "Show just the pages, without the title bar"),
                                Key::Ghost => ("Fade when pinned", "Lower opacity when the pointer leaves"),
                                Key::Night => ("Night pages", "Darken PDFs on screen only"),
                                Key::Daily => ("Check for updates daily", ""),
                            };
                            let sub: SharedString = if key == Key::Daily {
                                if last_check > 0 { format!("Last checked {}", ago(last_check)).into() } else { "Not checked yet".into() }
                            } else {
                                sub.into()
                            };
                            row(id, title, Some(sub), switch(on(key)).into_any_element(), Some(item), cx).into_any_element()
                        }
                        Item::Segment(group, _) => {
                            let selected = snap.selected(group, key_set);
                            let count = group.choices().len() as f32;
                            let track_width = if narrow {
                                width - side - 2. * PAD - 26.
                            } else if compact { 244. } else { 304. };
                            let width = (track_width - 4. - 2. * (count - 1.)) / count;
                            let segments = group.choices().iter().enumerate().map(|(n, &label)| {
                                let chosen = n == selected;
                                div().id(("segment", group as usize * 10 + n))
                                    .h(px(32.)).w(px(width)).flex().items_center().justify_center()
                                    .rounded(px(crate::theme::tokens::radius::CONTROL))
                                    .text_size(px(13.)).font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if chosen { t.fill_text } else { t.text2 })
                                    .when(chosen, |d| d.bg(t.fill))
                                    .when(!chosen, |d| d.group(theme::TILE_GROUP).hover(move |s| hover.on(s).text_color(text)))
                                    .when(group == Group::Theme && !compact, |d| d.gap(px(4.))
                                        .child(icon(THEMES[n].glyph(), 15., if chosen { t.fill_text } else { t.text2 })))
                                    .child(label)
                                    .on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                                        this.keyboard = false;
                                        this.focused = Some(item);
                                        this.activate(Item::Segment(group, n), w, cx);
                                    }))
                            });
                            let track = ring(div().id(("segments", group as usize)).flex_none().p(px(2.0))
                                .flex().gap(px(2.0)).rounded(px(crate::theme::tokens::radius::CARD))
                                .bg(t.control_track()).children(segments), item);
                            let detail = match group {
                                Group::Photos => Some(if compact { "JPG, PNG and more" } else { "JPG, PNG, WebP and more" }),
                                Group::Pdf => Some("Documents and forms"),
                                Group::Toolbar => Some(if snap.toolbar { "Full toolbar on hover" } else { "Compact on hover" }),
                                Group::Zoom => Some("In normal view"),
                                Group::PdfSide => Some("Pages and contents"),
                                Group::ImageSide => Some("Folder thumbnails"),
                                Group::Theme => Some(match snap.choice {
                                    Choice::System => "Follow Windows",
                                    Choice::Light => "Light surfaces",
                                    Choice::Dark => "Dark surfaces",
                                    Choice::Oled => "Black background",
                                }),
                                Group::Keys => None,
                            }.map(SharedString::from);
                            row(id, group.label(), detail, track.into_any_element(), None, cx).into_any_element()
                        }
                        Item::Slider(which, _) => {
                            let (name, title, detail) = match which {
                                Slider::Size => ("menu-size", "Control size", "Menus and toolbars"),
                                Slider::Opacity => ("pin-opacity", "Pinned opacity",
                                    if on(Key::Ghost) { "When faded" } else { "Lower to enable fade" }),
                            };
                            let value = self.dragging.filter(|(active, _)| *active == which)
                                .map_or_else(|| which.value(&self.snap), |(_, n)| n);
                            let (min, max) = which.bounds();
                            let offset = RUN * (value as f32 - min) / (max - min);
                            let track = div().id(name).relative().w(px(TRACK)).h(px(32.0))
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, w, cx| {
                                    this.keyboard = false;
                                    this.focused = Some(item);
                                    this.move_slider(which, ev.position.x.into(), w, cx);
                                }))
                                .child(div().absolute().left(px(KNOB_PAD)).top(px(14.)).w(px(RUN))
                                    .h(px(4.)).rounded_full().bg(t.control_track())
                                    .child(div().h_full().w(px(offset)).rounded_full().bg(t.lit)))
                                .child(div().absolute().left(px(TRACK / 2.)).top(px(22.)).w(px(1.)).h(px(4.)).bg(t.text3))
                                .child(super::opacity::slider_knob(KNOB_PAD + offset, 16., &t));
                            let control = div().flex().gap(px(10.)).items_center()
                                .child(div().font_family(NUM_FONT).text_size(px(12.5)).child(format!("{value}%")))
                                .child(ring(track, item));
                            row(id, title, Some(detail.into()), control.into_any_element(), None, cx).into_any_element()
                        }
                        Item::Shortcut(i) => {
                            let (name, keys) = SHORTCUTS[key_set][i];
                            let label = shortcut_caps(keys, &t);
                            if narrow && keys.contains(" / ") {
                                return div().id(id.0).flex().flex_col().flex_none().px(px(12.))
                                    .justify_center().h(px(66.)).gap(px(4.))
                                    .child(div().text_size(px(14.)).child(name)).child(label).into_any_element();
                            }
                            row(id, name, None, label.into_any_element(), None, cx).into_any_element()
                        }
                        Item::DefaultApps => {
                            let hint = if self.general.defaults_error.is_some() { "Couldn’t open Default apps" }
                                else if compact { "PDFs, photos and text files" }
                                else { "Choose Skyleaf for PDFs, photos and text in Windows" };
                            let label = if self.general.opening { "Opening…" } else { "Set defaults…" };
                            row(id, "Default apps", Some(hint.into()),
                                button("settings-default", label, item, cx).into_any_element(), None, cx).into_any_element()
                        }
                        Item::Reminders => {
                            let open = self.general.reminders.is_some();
                            let hint = if self.general.reminders_error.is_some() { "Couldn’t disable reminder" }
                                else if open && !self.general.busy && self.general.entries().is_empty() { "No notes open at sign-in" }
                                else if compact { "Notes → Open at sign-in" }
                                else { "In a note, choose ⋯ → Open at sign-in" };
                            let label = if self.general.busy { "Updating…" } else if open { "Hide list" } else { "Show list" };
                            row(id, "Single notes at sign-in", Some(hint.into()),
                                button("settings-reminders", label, item, cx).into_any_element(), None, cx).into_any_element()
                        }
                        Item::DataFolder => {
                            // (the folder in the second line, the link to it on the right)
                            let path = std::env::var_os("APPDATA").map(|a| format!("{}\\Skyleaf", a.to_string_lossy())).unwrap_or_default();
                            // (a long folder keeps its start and its end, the full one in the tooltip)
                            row(id, DATA_TITLE, Some(middle_elide(&path, if compact { 32 } else { 44 }).into()),
                                link("settings-folder", "Open folder".into(), item, cx).into_any_element(), None, cx)
                                .tooltip(super::tip(path, &t)).into_any_element()
                        }
                        Item::Source => row(id, "Source code and bug reports", None,
                            link("settings-source", "GitHub".into(), item, cx).into_any_element(), None, cx).into_any_element(),
                        Item::License => row(id, "License", None,
                            link("settings-license", "Apache 2.0".into(), item, cx).into_any_element(), None, cx).into_any_element(),
                        Item::Log => row(id, "Error log", Some("skyleaf.log".into()),
                            link("settings-log", "Show in folder".into(), item, cx).into_any_element(), None, cx).into_any_element(),
                        _ => div().into_any_element(),
                    }
                })
                .collect();
            body.push(card(rows).into_any_element());
        }

        // One scroll child per note keeps Tab navigation and Page Down usable
        // even when the list is taller than the entire Settings window.
        if self.tab == 0 {
            for (i, (_, path)) in self.general.entries().iter().enumerate() {
                let name = std::path::Path::new(path).file_name().and_then(|s| s.to_str()).unwrap_or(path);
                let item = Item::Reminder(i);
                let row = div().id(("reminder", i)).h(px(row_height(0))).px(px(12.)).flex().items_center().gap(px(12.))
                    .when(glyphs, |d| d.child(icon("document", 20., t.text2)))
                    .child(div().flex_1().min_w_0().flex().flex_col()
                        .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(name.to_owned()))
                        .child(div().text_size(px(12.5)).text_color(t.text2).truncate()
                            .child(middle_elide(path, if compact { 32 } else { 50 }))))
                    .tooltip(super::tip(path.clone(), &t))
                    .child(button("stop-reminder", "Disable", item, cx)
                        .tooltip(super::tip("Stop opening this note at sign-in. The file stays on disk.", &t)));
                body.push(card(vec![row.into_any_element()]).into_any_element());
            }
        }

        let close = ring(
            div()
                .id("settings-close")
                .absolute()
                .top(px(14.0))
                .right(px(14.0))
                .size(px(28.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(crate::theme::tokens::radius::CONTROL))
                .group(crate::theme::TILE_GROUP)
                .child(super::caption_sign("close", true, &t, window.is_window_active()))
                .on_click(cx.listener(|_, _: &ClickEvent, w, _| w.remove_window())),
            Item::Close,
        );

        div()
            .id("settings")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, w, cx| {
                if let Some((which, _)) = this.dragging {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        this.move_slider(which, ev.position.x.into(), w, cx);
                    } else {
                        this.release_slider(w, cx);
                    }
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, w, cx| this.release_slider(w, cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, w, cx| this.release_slider(w, cx)))
            .size_full()
            .relative()
            .overflow_hidden()
            .font_family(UI_FONT)
            .text_size(px(14.0))
            .text_color(t.text)
            .bg(if t.dark() { t.pill } else { theme::theme(kind).bg })
            .when_some(self.backdrop.as_ref(), |d, b| d.child(img(b.image.clone()).absolute().top_0().left_0().w(px(b.size.0)).h(px(b.size.1.max(height)))))
            .child(column)
            // the header moves the window (not over the ×)
            .child(div().absolute().top_0().left(px(side)).right(px(56.0)).h(px(metrics::HEADER_HEIGHT)).window_control_area(WindowControlArea::Drag))
            .child(div().absolute().left(px(side + PAD)).top(px(18.0)).font_family(DISPLAY_FONT).text_size(px(26.5)).font_weight(FontWeight::SEMIBOLD).child(TABS[self.tab].0))
            .child(div().absolute().left(px(side + PAD)).top(px(54.)).right(px(PAD)).truncate().text_color(t.text2).text_size(px(14.)).child(DESCRIPTIONS[self.tab]))
            .child(div().id(("settings-body", self.tab)).absolute().left(px(side + PAD)).right(px(PAD))
                .top(px(TOP)).bottom(px(FOOT)).overflow_y_scroll().track_scroll(&self.body)
                .flex().flex_col().gap(px(GAP)).children(body))
            .child(div().absolute().right(px(8.)).w(px(8.)).top(px(TOP)).bottom(px(FOOT))
                .child(super::overflow_thumb(&self.body, t.border_strong)))
            .child(close)
            .when(self.saved.is_none() && !self.save_failed, |d| d.child(
                div().absolute().left(px(side + PAD)).bottom(px(16.)).right(px(PAD))
                    .text_size(px(13.)).text_color(t.text2).truncate()
                    .child(match self.tab {
                        0 if self.general.reminders.is_some() && !compact => "Notes keep their pin and opacity without taking focus.",
                        0 if self.general.reminders.is_some() => "Notes open in the background.",
                        0 => "Files opened together share a window.",
                        1 => if compact { "Drag a photo to move. Shift+drag pans." }
                        else { "In clean view, drag to move a photo. Shift+drag pans." },
                        2 if narrow => "Document zoom stays the same.",
                        2 => "Control size leaves document zoom unchanged.",
                        SHORTCUTS_TAB if height < H => "Use Page Up and Page Down to scroll.",
                        SHORTCUTS_TAB => "Use ← and → to switch categories.",
                        _ => "Settings are saved on this computer.",
                    })))
            .when(self.saved.is_some() || self.save_failed, |d| {
                // the quiet note (D18): bottom middle of the window, a moment
                d.child(
                    div().absolute().bottom(px(10.0)).left(px(side + PAD)).right(px(PAD)).flex().justify_center().child(
                        div().h(px(30.0)).px(px(12.0)).flex().items_center().gap(px(6.0)).rounded(px(crate::theme::tokens::radius::CARD))
                            .bg(t.pill).border_1().border_color(t.glass_stroke).text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD)
                            .when(!self.save_failed, |d| d.child(icon("check", 14.0, t.ok)).child("Saved"))
                            // (D23: a failure in red with the warning sign)
                            .when(self.save_failed, |d| d.text_color(t.err).child(icon("warn", 14.0, t.err)).child("Couldn’t save settings")),
                    ),
                )
            })
            .into_any_element()
    }
}

/// "today", "yesterday" or "on 9 Dec" for a time in seconds since 1970.
fn ago(secs: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    match now.saturating_sub(secs) / 86_400 {
        0 => "today".into(),
        1 => "yesterday".into(),
        n => format!("{n} days ago"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_size_stops_and_endpoints() {
        let mid = W - PAD - 1. - 12. - TRACK / 2.;
        assert_eq!(Slider::Size.at(mid), 100);
        assert_eq!(Slider::Size.at(mid + RUN * 0.05), 105);
        assert_eq!(Slider::Size.at(0.), 50);
        assert_eq!(Slider::Size.at(W), 150);
    }

    #[test]
    fn opacity_mouse_and_keyboard_share_all_stops() {
        let start = W - PAD - 1. - 12. - TRACK + KNOB_PAD;
        let opacity = Slider::Opacity;
        assert_eq!(opacity.at(0.), 50);
        assert_eq!(opacity.at(W), 100);
        assert_eq!(opacity.key(75, "end"), 100);
        assert_eq!(opacity.key(75, "home"), 50);
        for i in 0..=10 {
            let n = opacity.at(start + RUN * i as f32 / 10.);
            assert_eq!(n, 50 + i * 5);
            assert_eq!(opacity.key(n, "left"), (n - 5).max(50));
            assert_eq!(opacity.key(n, "right"), (n + 5).min(100));
        }
    }

    #[test]
    fn every_keyboard_stop_in_the_body_scrolls_to_its_card() {
        for tab in 0..TABS.len() {
            for (index, items) in cards(tab).into_iter().enumerate() {
                for item in items {
                    assert_eq!(card_index(tab, item), Some(index + usize::from(tab == ABOUT_TAB)));
                }
            }
            for item in [Item::Tab(tab), Item::Close] {
                assert_eq!(card_index(tab, item), None);
            }
        }
        assert_eq!(card_index(ABOUT_TAB, Item::CheckNow), Some(0));
        assert_eq!(card_index(0, Item::Reminders), Some(cards(0).len() - 1));
        assert_eq!(card_index(0, Item::Reminder(23)), Some(cards(0).len() + 23));
        assert_eq!(card_index(1, Item::Reminder(0)), None);
    }

    #[test]
    fn every_section_fits_the_stable_frame() {
        for tab in 0..TABS.len() {
            let groups = cards(tab);
            let row = row_height(tab);
            let rows: usize = groups.iter().map(Vec::len).sum();
            let header = if tab == ABOUT_TAB { ABOUT_HEAD + GAP } else if tab == SHORTCUTS_TAB { KEYS_AIR } else { 0. };
            let needed = header + rows as f32 * (row + 1.) + groups.len() as f32 + (groups.len() - 1) as f32 * GAP;
            assert!(needed <= H - TOP - FOOT, "section {tab}");
        }
    }
}
