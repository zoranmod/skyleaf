//! Start screen. Pointer and keyboard share the same actions and the same
//! visible recent paths. Browsing this list never removes files from disk.
use super::*;

/// A file on the recent list: its path as on disk, the key it is remembered by, its page.
#[derive(Clone, Debug)]
pub(super) struct RecentFile {
    pub path: PathBuf,
    pub key: String,
    pub page: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum StartItem {
    Open,
    BlankNote,
    Settings,
    Recent(usize),
    Clear,
    Hide,
}

impl StartItem {
    fn step(from: Option<Self>, count: usize, back: bool) -> Self {
        use self::StartItem::*;
        let n = if count > 0 { count + 5 } else { 3 };
        let at = match from {
            Some(Open) => 0,
            Some(BlankNote) => 1,
            Some(Settings) => 2,
            Some(Recent(i)) if i < count => i + 3,
            Some(Clear) if count > 0 => n - 2,
            Some(Hide) if count > 0 => n - 1,
            _ => {
                if back {
                    0
                } else {
                    n - 1
                }
            }
        };
        match (at + if back { n - 1 } else { 1 }) % n {
            0 => Open,
            1 => BlankNote,
            2 => Settings,
            i if i == n - 1 => Hide,
            i if i == n - 2 => Clear,
            i => Recent(i - 3),
        }
    }
}

const RECENT_ROW: f32 = 42.;
const START_TOP: f32 = 52.;

fn recent_count(height: f32, available: usize) -> usize {
    // Actions, drop hint, recent header, version and the gaps between them.
    let room = (height - START_TOP - 188.).max(0.);
    available.min(8).min((room / RECENT_ROW) as usize)
}

impl Reader {
    fn visible_recent(&self) -> usize {
        if !self.settings.recent {
            return 0;
        }
        recent_count(self.win.1, self.recent.len())
    }

    pub(super) fn on_start_key(&mut self, ev: &gpui::KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        use self::StartItem::*;
        let m = ev.keystroke.modifiers;
        let key = ev.keystroke.key.as_str();
        if m.control
            || m.alt
            || m.platform
            || (m.shift && key != "tab")
            || self.asking
            || self.modal_open()
            || self.menu_open()
        {
            return;
        }
        let n = self.visible_recent();
        let index = match self.start_key {
            Some(Recent(i)) if i < n => Some(i),
            _ => None,
        };
        match key {
            "tab" => self.start_key = Some(StartItem::step(self.start_key, n, m.shift)),
            "down" if n > 0 => self.start_key = Some(Recent(index.map_or(0, |i| (i + 1) % n))),
            "up" if n > 0 => self.start_key = Some(Recent(index.map_or(n - 1, |i| (i + n - 1) % n))),
            "home" if n > 0 => self.start_key = Some(Recent(0)),
            "end" if n > 0 => self.start_key = Some(Recent(n - 1)),
            "enter" | "space" if !ev.is_held => {
                if let Some(item) = self.start_key {
                    self.start_action(item, w, cx);
                }
            }
            "delete" if !ev.is_held && index.is_some() => {
                if let Some(file) = index.and_then(|i| self.recent.get(i)).cloned() {
                    self.forget_recent(&file.key, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn start_action(&mut self, target: StartItem, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal_open() || self.asking {
            return;
        }
        self.start_key = None;
        match target {
            StartItem::Open => self.ask_open(window, cx),
            StartItem::BlankNote => {
                if let Err(error) = crate::notes::launch(None) {
                    self.show_error(error, cx);
                }
            }
            StartItem::Settings => self.open_settings(window, cx),
            StartItem::Recent(i) if i < self.visible_recent() => {
                let file = self.recent[i].clone();
                if file.path.to_string_lossy().starts_with("\\\\") || file.path.exists() {
                    self.open(file.path, cx);
                } else {
                    let name = file_name(&file.path);
                    self.show_toast(format!("{name} isn't there any more"), cx);
                    self.forget_recent(&file.key, cx);
                }
            }
            StartItem::Clear if self.visible_recent() > 0 => {
                self.positions.clear_recent();
                self.positions.save();
                self.recent.clear();
                self.recent_dirty = true;
                if self.positions.pending() {
                    self.show_error("Couldn’t save the cleared list. Files may reappear on restart.".into(), cx);
                } else {
                    self.show_toast("Recent files cleared".into(), cx);
                }
            }
            StartItem::Hide if self.visible_recent() > 0 => {
                self.settings.recent = false;
                if self.save_settings(cx) {
                    self.show_toast("Show recent files again in Settings".into(), cx);
                } else {
                    self.show_error("Recent files are hidden for now. Couldn’t save this setting.".into(), cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub(super) fn empty_state(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        use self::StartItem::*;
        let narrow = self.view.0 < 390.;
        let short = self.view.1 < 205.;
        let listed = self.visible_recent() > 0;
        let radius = theme::tokens::radius::CONTROL;
        let open = primary_look(
            div()
                .id("open-big")
                .h(px(32.))
                .px(px(16.))
                .flex()
                .gap(px(8.))
                .items_center()
                .justify_center(),
            t,
        )
        .child(icon_on("open", 16., t.fill_text, t.fill_text))
        .child("Open a file…")
        .tooltip(tip("Open (Ctrl+O), or drop files anywhere in the window", t))
        .on_click(cx.listener(|r, _: &ClickEvent, w, cx| r.start_action(Open, w, cx)));
        let action = |id: &'static str, label: &'static str, glyph: &'static str, tip: &str, target, cx: &mut Context<Self>| self.ghost(
            id, t, if narrow { 36. } else { 100. }, 32., true, false, tip.into(),
            |color| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(icon(glyph, 16., color))
                    .when(!narrow, |d| d.child(label))
                    .into_any_element()
            },
            cx,
            move |r, w, cx| r.start_action(target, w, cx),
        ).border_1().border_color(t.stroke).bg(t.control_track());
        let note = action("welcome-note", "Notes", "document", "Resume your notebook", BlankNote, cx);
        let settings = action("welcome-settings", "Settings", "gear", "Settings (Ctrl+,)", Settings, cx);
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .when(listed, |d| d.pt(px(START_TOP)))
            .when(!listed, |d| d.justify_center())
            .when(!listed && !short && self.view.1 > 315., |d| {
                d.child(div().mb(px(14.)).child(logo(58.)))
                    .child(div().text_size(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("Skyleaf"))
                    .child(div().mt(px(4.)).mb(px(20.)).text_size(px(14.)).text_color(t.text2).child("PDFs, photos and notes"))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(if narrow { 8. } else { 12. }))
                    .child(key_ring(open, self.start_key == Some(Open), radius, t))
                    .child(key_ring(note, self.start_key == Some(BlankNote), radius, t))
                    .child(key_ring(settings, self.start_key == Some(Settings), radius, t)),
            )
            .when(!short, |d| {
                d.child(div().mt(px(12.)).px(px(12.)).text_center().whitespace_normal()
                    .text_size(px(12.)).line_height(px(18.)).text_color(t.text2)
                    .child("Or drop a PDF, photo or text file anywhere in this window."))
            })
            .children(self.recent_list(t, cx))
            .when(!short, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(14.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .font_family(NUM_FONT)
                        .text_size(px(12.))
                        .text_color(t.text3)
                        .child(version_label()),
                )
            })
    }

    /// Reads the recent list again (which files still exist, their names as on disk), off the UI
    /// thread.
    pub(super) fn load_recent(&mut self, cx: &mut Context<Self>) {
        if self.recent_loading {
            return;
        }
        self.recent_dirty = false;
        self.recent_loading = true;
        let mut positions = self.positions.clone();
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            positions.refresh();
            let list = positions.recent();
            let mut out = vec![];
            for (key, page) in list.into_iter().take(24) {
                if out.len() >= 8 {
                    break;
                }
                let path = if key.starts_with("\\\\") {
                    Some(PathBuf::from(&key)) // (a network path: not checked, it could take long)
                } else {
                    std::fs::canonicalize(&key).ok().map(|p| {
                        let s = p.to_string_lossy();
                        PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s).to_string())
                    })
                };
                if let Some(path) = path {
                    out.push(RecentFile { path, key, page });
                }
            }
            let _ = tx.send((positions, out));
        });
        cx.spawn(async move |this, cx| {
            let result = rx.recv_async().await;
            let _ = this.update(cx, |r, cx| {
                if !r.recent_dirty
                    && let Ok((positions, list)) = result
                {
                    if !r.positions.pending() {
                        r.positions = positions;
                    }
                    if matches!(r.start_key, Some(StartItem::Recent(_))) {
                        r.start_key = None;
                    }
                    r.recent = list;
                }
                r.recent_loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn forget_recent(&mut self, key: &str, cx: &mut Context<Self>) {
        self.start_key = None;
        self.positions.unlist(key);
        self.positions.save();
        if self.positions.pending() {
            self.show_error("Couldn’t update the list on disk. The file may reappear on restart.".into(), cx);
        }
        self.recent.retain(|r| r.key != key);
        self.recent_dirty = true;
        cx.notify();
    }

    fn recent_list(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        use self::StartItem::*;
        let n = self.visible_recent();
        if n == 0 {
            return None;
        }
        let (link_color, text) = (t.accent_fg, t.text);
        let (tile, remove) = (t.hover_tile(false, false), t.hover_tile(true, true));
        let radius = theme::tokens::radius::CONTROL;
        let link = |id: &'static str, label: &'static str, tooltip: &'static str, item: StartItem| {
            let link = div()
                .id(id)
                .h(px(24.))
                .px(px(6.))
                .flex()
                .items_center()
                .text_size(px(12.5))
                .text_color(link_color)
                .cursor(CursorStyle::PointingHand)
                .hover(move |s| s.text_color(text).underline())
                .child(label)
                .tooltip(tip(tooltip, t))
                .on_click(cx.listener(move |r, _: &ClickEvent, w, cx| r.start_action(item, w, cx)));
            key_ring(link, self.start_key == Some(item), radius, t)
        };
        let header = div()
            .h(px(36.))
            .px(px(4.))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .child("Recent files"),
            )
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .child(link(
                        "recent-clear",
                        "Clear",
                        "Clear recent files from this list",
                        Clear,
                    ))
                    .child(link("recent-hide", "Hide", "Hide recent files", Hide)),
            );
        let rows = self.recent.iter().take(n).enumerate().map(|(i, f)| {
            let name = file_name(&f.path);
            let photo = crate::photo::is_photo(&f.path);
            let text_file = crate::notes::is_text(&f.path);
            let detail = if photo || text_file {
                f.path.extension().unwrap_or_default().to_string_lossy().to_uppercase()
            } else {
                format!("Page {}", f.page.saturating_add(1))
            };
            let ink = if photo {
                gpui::rgb(if t.dark() { 0xff9fc9 } else { 0xa62f69 }).into()
            } else if text_file { t.warn } else { t.accent_fg };
            let group: SharedString = format!("recent{i}").into();
            let (key, expected) = (f.key.clone(), f.key.clone());
            let full = f.path.to_string_lossy().into_owned();
            let focused = self.start_key == Some(Recent(i));
            let row = div()
                .id(("recent", i))
                .group(group.clone())
                .h(px(RECENT_ROW))
                .border_t_1().border_color(t.stroke)
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded(px(radius))
                .cursor(CursorStyle::PointingHand)
                .when(focused, |d| d.bg(t.chosen))
                .hover(move |s| tile.on(s))
                .child(icon(if photo { "photo" } else { "document" }, 20., ink))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .text_color(t.text)
                        .child(name),
                )
                .when(self.view.0 >= 324., |d| {
                    d.child(div().flex_none().text_size(px(12.))
                        .child(with_figures(detail, t.text2, FontWeight::NORMAL)))
                })
                .child(
                    div()
                        .id(("recent-x", i))
                        .size(px(24.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(radius))
                        .when(!focused, |d| d.invisible().group_hover(group, |s| s.visible()))
                        .group(crate::theme::TILE_GROUP)
                        .hover(move |s| remove.on(s))
                        .child(icon_on("close", 12., t.text2, remove.ink))
                        .tooltip(tip("Remove from the list (Delete)", t))
                        .on_click(cx.listener(move |r, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            r.forget_recent(&key, cx);
                        })),
                )
                .tooltip(tip(full, t))
                .on_click(cx.listener(move |r, _: &ClickEvent, w, cx| {
                    if r.recent.get(i).is_some_and(|file| file.key == expected) {
                        r.start_action(Recent(i), w, cx);
                    }
                }));
            key_ring(row, focused, radius, t)
        });
        Some(
            div()
                .id("recent-list")
                .occlude()
                .mt(px(32.))
                .w(px((self.view.0 - 32.).clamp(0., 420.)))
                .flex().flex_col()
                .child(header)
                .children(rows)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::StartItem::*;

    #[test]
    fn recent_rows_fit_above_the_version() {
        assert_eq!(super::recent_count(150., 30), 0);
        assert_eq!(super::recent_count(400., 30), 3);
        assert_eq!(super::recent_count(600., 30), 8);
        assert_eq!(super::recent_count(600., 1), 1);
    }

    #[test]
    fn start_tab_order_only_includes_visible_actions() {
        for (n, items) in [
            (0, vec![Open, BlankNote, Settings]),
            (2, vec![Open, BlankNote, Settings, Recent(0), Recent(1), Clear, Hide]),
        ] {
            let mut it = None;
            for &item in items.iter().chain(items.first()) {
                it = Some(super::StartItem::step(it, n, false));
                assert_eq!(it, Some(item));
            }
            for &item in items.iter().rev() {
                it = Some(super::StartItem::step(it, n, true));
                assert_eq!(it, Some(item));
            }
        }
    }
}
