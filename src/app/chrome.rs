//! The two control windows are owned by the sheet. Their visibility
//! never enters GPUI's layout, sizing, saved coordinates or PDF tile keys.
use super::*;
use crate::one_app::{Command, MIN_GLASS, Rails, next_glass};

pub(super) struct Chrome {
    pub(super) rails: Option<Rails>,
    pub(super) glass: u8,
    focus: bool,
    pub(super) transfer: Option<tabs::Transfer>,
    keys: Option<gpui::Subscription>,
}

impl Chrome {
    pub(super) fn new() -> Self {
        Self {
            rails: None,
            glass: 100,
            keys: None,
            focus: false,
            transfer: None,
        }
    }
}

impl Reader {
    pub(super) fn document_sheet(&self) -> bool {
        !self.print_only && (self.t.doc.is_some() || self.t.photo.is_some() || self.t.opening.is_some())
    }

    fn rails_enabled(&self) -> bool {
        self.document_sheet()
            && !self.menu_open()
            && !self.clean_controls_blocked()
            && !self.t.page_edit
    }

    pub(super) fn focus_controls(&mut self) {
        self.chrome.focus = true;
    }

    pub(super) fn control_anchor(&self) -> Option<(f32, f32)> {
        use windows::Win32::{Foundation::HWND, Graphics::Gdi::ScreenToClient};
        let mut pt = self.chrome.rails.as_ref()?.menu_anchor()?;
        unsafe {
            ScreenToClient(HWND(self.hwnd as *mut _), &mut pt).ok().ok()?;
        }
        Some((pt.x as f32 / self.scale, pt.y as f32 / self.scale))
    }

    pub(super) fn apply_window_glass(&mut self) {
        if self.chrome.glass == 100
            || self.chrome.rails.as_ref().is_some_and(|r| !r.glass_allowed())
            || !self.rails_enabled()
            || self.settings_window.is_some()
            || self.t.form_focus.is_some()
            || self.t.find.open
            || self.t.saving
            || self.note.is_some()
            || matches!(self.drag, Some(Drag::Select | Drag::Field { .. }))
            || self.t.selection.is_some_and(|s| !s.is_empty())
        {
            self.release_alpha();
        } else {
            self.set_alpha(((u16::from(self.chrome.glass) * 255 + 50) / 100) as u8);
        }
    }

    pub(super) fn step_glass(&mut self, cx: &mut Context<Self>) {
        if !self.document_sheet() {
            return;
        }
        if self.chrome.rails.as_ref().is_some_and(|r| !r.glass_allowed()) {
            self.show_toast("Glass is off in Windows settings.".into(), cx);
            return;
        }
        self.chrome.glass = next_glass(self.chrome.glass);
        self.apply_window_glass();
        self.reveal_chrome();
        cx.notify();
    }

    pub(super) fn reveal_chrome(&mut self) {
        if self.rails_enabled()
            && let Some(rails) = self.chrome.rails.as_mut()
        {
            rails.show();
        }
    }

    fn connect_rails(&mut self, window: &Window, cx: &mut Context<Self>) {
        let mut rails = Rails::new(self.hwnd);
        let events = rails.subscribe();
        self.chrome.rails = Some(rails);
        cx.spawn(async move |this, cx| {
            while events.recv_async().await.is_ok() {
                while events.try_recv().is_ok() {}
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();

        // Route the focused row before the document's own arrows, Home/End
        // and Space are resolved. Other sheets and text fields keep their keys.
        let id = window.window_handle().window_id();
        let reader = cx.entity().downgrade();
        self.chrome.keys = Some(cx.intercept_keystrokes(move |event, w, cx| {
            let k = &event.keystroke;
            if w.window_handle().window_id() != id || k.modifiers.control || k.modifiers.alt || k.modifiers.platform {
                return;
            }
            let _ = reader.update(cx, |r, cx| {
                if r.rails_enabled()
                    && let Some(rails) = r.chrome.rails.as_mut()
                    && rails.key(&k.key, k.modifiers.shift)
                {
                    cx.stop_propagation();
                    w.prevent_default();
                }
            });
        }));
        self.apply_window_glass();
    }

    pub(super) fn process_rails(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.hwnd == 0 {
            return;
        }
        self.finish_transfer(cx);
        if self.settings_window.is_some_and(|w| w.read(cx).is_err()) {
            self.settings_window = None;
        }
        if self.chrome.rails.is_none() && self.document_sheet() {
            self.connect_rails(window, cx);
        }
        while let Some(cmd) = self.chrome.rails.as_mut().and_then(|rails| rails.take()) {
            if !self.rails_enabled() && !matches!(cmd, Command::Glass(_)) {
                continue;
            }
            match cmd {
                Command::New => self.new_note(window, cx),
                Command::Pin => self.toggle_pin(cx),
                Command::Glass(value) => {
                    self.chrome.glass = value.clamp(MIN_GLASS, 100);
                    self.apply_window_glass();
                }
                Command::More => {
                    self.close_menus();
                    self.more = true;
                    self.focus_menu(false, window, cx);
                }
                Command::Tab(i) => self.switch_to(i, cx),
                Command::CloseTab(i) => {
                    if i < self.tabs.len() {
                        self.request_close_tab(i, cx);
                    }
                }
                Command::MoveTab { from, owner, to, x, y } => self.move_tab(from, owner, to, (x, y), cx),
                Command::Page => self.start_page_edit(window, cx),
                Command::PhotoPrev => self.photo_step(-1, cx),
                Command::PhotoNext => self.photo_step(1, cx),
                Command::Fit => self.set_fit(Fit::Page, cx),
                Command::ZoomOut => self.zoom_step(-1, cx),
                Command::Actual => self.zoom_to(1., None, cx),
                Command::ZoomIn => self.zoom_step(1, cx),
            }
        }
    }

    pub(super) fn update_rails(&mut self, t: &Theme) {
        if self.chrome.rails.is_none() {
            return;
        }
        let enabled = self.rails_enabled();
        self.apply_window_glass();
        let label = |tab: &TabState| {
            let name = Self::tab_name(tab);
            if tab.dirty { format!("• {name}") } else { name }
        };
        let title = label(&self.t);
        let names = if self.tabs.len() > 1 {
            self.tabs
                .iter()
                .enumerate()
                .map(|(i, tab)| if i == self.cur { title.clone() } else { label(tab) })
                .collect()
        } else {
            Vec::new()
        };
        let zoom = (self.t.zoom * 100.).round() as i32;
        let position = if let Some(doc) = &self.t.doc {
            format!("{} / {}", self.current_page() + 1, doc.pages.len())
        } else if let Some(p) = &self.t.photo
            && p.folder.len() > 1
        {
            format!("{} / {}", p.index + 1, p.folder.len())
        } else {
            String::new()
        };
        if let Some(rails) = &self.chrome.rails {
            rails.viewer(&position, self.t.doc.is_some(), zoom);
            rails.tabs(names, self.cur);
            rails.update(
                &title,
                t.kind,
                self.pinned,
                self.chrome.glass,
                enabled,
                self.settings.ui_size,
            );
            if enabled && std::mem::take(&mut self.chrome.focus) && !rails.focused() {
                rails.key("f6", false);
            }
        }
    }
}
