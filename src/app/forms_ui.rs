//! Filling in forms, from the window's side: clicks and keys go to the PDF thread's form engine,
//! the parts it redraws come back as tiles to draw again; Save / Save as; and the "Save your
//! changes?" card when a changed document is closed.

use super::*;
use crate::forms::{FIELD_TEXT, MOD_ALT, MOD_CTRL, MOD_SHIFT, SaveError};
use crate::pdf::{FormEvent, MouseKind};

/// A close waiting for this document's pending form input or save.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum CloseLater {
    Tab(u64),
    Window(u64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SaveChoice { Discard, Cancel, Save }

/// Closing a document with changes: which, and whether the whole window is closing.
pub(super) struct AskSave {
    pub doc_id: u64,
    pub window: bool,
    pub error: Option<String>,
    key: Option<SaveChoice>,
    scroll: gpui::ScrollHandle,
}

impl AskSave {
    fn new(doc_id: u64, window: bool) -> Self {
        Self { doc_id, window, error: None, key: None, scroll: gpui::ScrollHandle::new() }
    }
}

fn mods(m: &gpui::Modifiers) -> i32 {
    (if m.shift { MOD_SHIFT } else { 0 }) | (if m.control { MOD_CTRL } else { 0 }) | (if m.alt { MOD_ALT } else { 0 })
}

impl Reader {
    /// An edit for the form engine; counted until the PDF thread says it's done (closing and
    /// saving wait for what was typed to arrive).
    pub(super) fn send_form(&mut self, ev: FormEvent) {
        self.t.inflight += 1;
        self.worker.form(self.t.doc_id, ev);
    }

    /// Called after restoring the live tab. A background completion can close its
    /// own tab without accidentally operating on the tab the user switched to.
    pub(super) fn resume_form_close(&mut self, doc: u64, success: bool, cx: &mut Context<Self>) {
        let Some(pending) = self.close_later else { return };
        let (CloseLater::Tab(waiting) | CloseLater::Window(waiting)) = pending;
        if waiting != doc { return }
        let Some(i) = self.tab_of(doc, false) else { self.close_later = None; return };
        if success && self.tab_has_pending_writes(i) { return }
        self.close_later = None;
        if success {
            match pending {
                CloseLater::Tab(_) => self.request_close_tab(i, cx),
                CloseLater::Window(_) => self.close_window_pending = true,
            }
        } else if matches!(pending, CloseLater::Window(_)) {
            self.restart_cancelled(cx);
        }
        cx.notify();
    }

    pub(super) fn tab_has_pending_writes(&self, i: usize) -> bool {
        let tab = if i == self.cur { &self.t } else { &self.tabs[i] };
        tab.inflight > 0 || tab.saving
    }

    /// Changes that closing the tab now would lose.
    pub(super) fn tab_has_changes(&self, i: usize) -> bool {
        self.tab_has_pending_writes(i) || if i == self.cur { self.t.dirty } else { self.tabs[i].dirty }
    }

    fn fillable(&self) -> bool {
        self.t.doc.as_ref().is_some_and(|d| d.forms == 1)
    }

    /// A press on a field (page point as fractions of the page as stored); true when the form
    /// took it.
    pub(super) fn form_press(&mut self, page: u32, fx: f32, fy: f32, field: crate::select::Field, m: &gpui::Modifiers, cx: &mut Context<Self>) -> bool {
        if !self.fillable() || field.read_only {
            return false;
        }
        if self.t.doc.as_ref().is_some_and(|d| !d.can_fill) {
            self.show_toast("This PDF doesn't allow filling in its form".into(), cx);
            return true;
        }
        self.t.selection = None;
        self.send_form(FormEvent::Mouse { page, fx, fy, kind: MouseKind::Down, mods: mods(m) });
        self.drag = Some(Drag::Field { page });
        // (so the first keys typed right after the click aren't lost; the engine's answer follows)
        self.t.form_focus = Some((page, field.kind, field.rect));
        cx.notify();
        true
    }

    /// The pointer moved or was let go while pressing in a field.
    pub(super) fn form_pointer(&mut self, page: u32, x: f32, y: f32, up: bool) {
        let kind = if up { MouseKind::Up } else { MouseKind::Drag };
        match self.page_point(x, y, true) {
            Some((p, fx, fy)) if p as u32 == page => {
                self.send_form(FormEvent::Mouse { page, fx, fy, kind, mods: 0 });
            }
            // let go past the page: the press still ends (outside the field)
            _ if up => self.send_form(FormEvent::Mouse { page, fx: -1.0, fy: -1.0, kind, mods: 0 }),
            _ => {}
        }
    }

    /// The field loses the keyboard (what was typed stays).
    pub(super) fn form_leave(&mut self, cx: &mut Context<Self>) {
        if self.t.form_focus.take().is_some() {
            self.send_form(FormEvent::KillFocus);
            cx.notify();
        }
    }

    /// Keys that aren't text, while a field has the keyboard (text arrives through the input
    /// handler below).
    pub(super) fn on_form_key(&mut self, ev: &gpui::KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.t.form_focus.is_none() {
            return;
        }
        let k = &ev.keystroke;
        let (vk, ch) = match k.key.as_str() {
            "backspace" => (0x08, Some(8)),
            "enter" => (0x0D, Some(13)),
            "tab" => (0x09, None),
            "delete" => (0x2E, None),
            "left" => (0x25, None),
            "up" => (0x26, None),
            "right" => (0x27, None),
            "down" => (0x28, None),
            "home" => (0x24, None),
            "end" => (0x23, None),
            "pageup" => (0x21, None),
            "pagedown" => (0x22, None),
            _ => return,
        };
        if k.modifiers.control && !matches!(vk, 0x25..=0x28 | 0x24 | 0x23 | 0x08 | 0x2E) {
            return;
        }
        self.send_form(FormEvent::Key { vk, ch, mods: mods(&k.modifiers) });
        cx.stop_propagation();
    }

    pub(super) fn form_command(&mut self, ev: FormEvent, cx: &mut Context<Self>) {
        if self.t.form_focus.is_some() {
            self.send_form(ev);
            cx.notify();
        }
    }

    pub(super) fn form_paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
            self.form_command(FormEvent::Paste(text.replace("\r\n", "\n")), cx);
        }
    }

    /// Parts of pages the form engine drew anew: the tiles over them are drawn again (the old
    /// ones stay on screen until then), the small pages too.
    pub(super) fn got_form_dirty(&mut self, doc: u64, rects: Vec<(u32, [f32; 4])>, edit: bool) {
        let hits = |a: [f32; 4], b: [f32; 4]| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
        let keys: Vec<TileKey> = self.tiles.keys().filter(|k| k.doc == doc && rects.iter().any(|(p, _)| *p == k.page)).copied().collect();
        for k in keys {
            let (pw, ph) = (k.page_w as i32, k.page_h as i32);
            let g = layout::grid(pw, ph);
            let (x, y, w, h) = g.rect(pw, ph, k.tx, k.ty);
            let tile = [x as f32 / pw as f32, y as f32 / ph as f32, (x + w) as f32 / pw as f32, (y + h) as f32 / ph as f32];
            if rects.iter().any(|(p, r)| *p == k.page && hits(tile, rot_rect(k.look & 3, *r))) {
                self.stale.insert(k);
                if edit { self.failed.remove(&k); }
                // The PDF thread may have drawn this tile (and taken it off its list) in the same
                // batch of messages: the list it has is no longer the one remembered here, so the
                // next frame sends it whole again (else a field could stop showing what's typed).
                self.wanted.clear();
            }
        }
        // (the small pages only when a value changed, not for the caret's blink)
        if let Some(i) = self.tab_of(doc, false).filter(|_| edit) {
            self.with_tab(i, |r| {
                for (p, _) in &rects {
                    if let Some(th) = r.t.side.thumbs.remove(p) {
                        r.to_drop.push(th.image);
                    }
                }
                // (the PDF thread may have taken the earlier request already)
                r.t.side.failed.retain(|k, _| !rects.iter().any(|(p, _)| *p == k.1));
                r.t.side.wanted.clear();
            });
        }
    }

    pub(super) fn got_form_focus(&mut self, focus: Option<(u32, u8, [f32; 4])>, cx: &mut Context<Self>) {
        let moved = focus.map(|f| (f.0, f.2)) != self.t.form_focus.map(|f| (f.0, f.2));
        self.t.form_focus = focus;
        if let Some((page, _, rect)) = focus {
            self.t.selection = None;
            // a field reached with Tab: brought into view
            if moved && !self.background
                && let Some((_, l)) = &self.t.layout
                && let Some(p) = l.pages.get(page as usize).copied()
            {
                let r = rot_rect(self.t.rot, rect);
                let (top, bottom) = (p.y as f64 + r[1] as f64 * p.h as f64, p.y as f64 + r[3] as f64 * p.h as f64);
                let (_, vh) = self.view_dev();
                let s = self.t.scroll;
                if top < s.1 || bottom > s.1 + vh {
                    let to = (s.0, top - vh * 0.3);
                    self.scroll_to(to, true, cx);
                }
            }
        }
        cx.notify();
    }

    /// Ctrl+S (`as_new` false: the same file) or Save as (F12).
    pub(super) fn save(&mut self, as_new: bool, _: &mut Window, cx: &mut Context<Self>) {
        if self.t.photo.is_some() {
            self.save_photo(as_new, cx);
            return;
        }
        if self.note.is_some() {
            self.apply_note(super::text_tool::Done::Save(as_new), cx);
        } else {
            self.save_pdf(as_new, cx);
        }
    }

    pub(super) fn save_pdf(&mut self, as_new: bool, cx: &mut Context<Self>) {
        let Some(doc) = &self.t.doc else { return };
        // (edits still on their way count: the save is queued behind them)
        if (doc.forms != 1 && !doc.can_annotate) || self.t.saving || (!as_new && !self.t.dirty && self.t.inflight == 0) {
            return;
        }
        let path = doc.path.clone();
        let read_only = std::fs::metadata(&path).is_ok_and(|m| m.permissions().readonly());
        if as_new || read_only {
            if !as_new {
                self.show_toast("This file is read-only. Save it under another name".into(), cx);
            }
            self.ask_save_as(path, cx);
        } else {
            self.t.saving = true;
            self.worker.save(self.t.doc_id, crate::forms::SaveTarget::Current);
        }
        self.close_menus();
        cx.notify();
    }

    /// Windows' save dialog suggests a sibling copy, then queues the save.
    fn ask_save_as(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.asking {
            return;
        }
        let owner = self.hwnd;
        let folder = path.parent().map(PathBuf::from).unwrap_or_default();
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Document".into());
        let suffix = if self.t.doc.as_ref().is_some_and(|d| d.forms == 1) { "filled" } else { "edited" };
        let name = format!("{stem} ({suffix}).pdf");
        let doc_id = self.t.doc_id;
        self.t.saving = true;
        self.asking = true;
        self.release_alpha();
        cx.notify();
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send(dialog::save_pdf(owner, &folder, &name));
        });
        cx.spawn(async move |this, cx| {
            let chosen = rx.recv_async().await.ok().flatten();
            let _ = this.update(cx, |r, cx| {
                r.asking = false;
                cx.notify();
                if let Some(i) = r.tab_of(doc_id, false) {
                    if let Some(target) = chosen {
                        r.worker.save(doc_id, target);
                    } else {
                        r.with_tab(i, |r| r.t.saving = false);
                        r.resume_form_close(doc_id, false, cx);
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn got_saved(&mut self, path: PathBuf, result: Result<(), SaveError>, cx: &mut Context<Self>) {
        self.t.saving = false;
        let name = file_name(&path);
        match result {
            Ok(()) => {
                self.t.dirty = false;
                self.title_dirty = true;
                if let Some(d)=&mut self.t.doc {d.stamp=crate::forms::stamp(&path);}
                let renamed = self.t.doc.as_ref().is_some_and(|d| d.path != path);
                if renamed {
                    if let Some(d) = &mut self.t.doc {
                        // (a restart after an update opens the form under its new name)
                        for p in &mut self.restart_paths {
                            if *p == d.path {
                                *p = path.clone();
                            }
                        }
                        d.path = path;
                    }
                    self.show_toast(format!("Saved as {name}"), cx);
                } else {
                    self.show_toast("Saved".into(), cx);
                }
                if !self.background && self.ask_save.as_ref().is_some_and(|a| a.doc_id == self.t.doc_id) {
                    self.finish_close(cx);
                }
            }
            Err(e) => {
                let text = match e {
                    SaveError::ReadOnly => {
                        let p = self.t.doc.as_ref().map(|d| d.path.clone()).unwrap_or(path);
                        self.ask_save_as(p, cx);
                        "This file is read-only. Save it under another name".to_string()
                    }
                    SaveError::Locked => format!("Couldn't save: {name} is open in another app"),
                    SaveError::Changed => {
                        let p = self.t.doc.as_ref().map(|d| d.path.clone()).unwrap_or(path);
                        self.ask_save_as(p, cx);
                        format!("{name} was changed by another app. Save under another name to keep both")
                    }
                    SaveError::Other(reason) => format!("Couldn't save {name}. {reason}"),
                };
                match &mut self.ask_save {
                    Some(a) if a.doc_id == self.t.doc_id => a.error = Some(text),
                    _ => self.show_error(text, cx),
                }
            }
        }
        cx.notify();
    }

    /// Closing tab `i`: asks first if it has changes.
    pub(super) fn request_close_tab(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.ask_save.is_some() || i >= self.tabs.len() {
            return;
        }
        // (a PDF being printed is read page by page: closing it would stop the printout)
        let doc = if i == self.cur { self.t.doc_id } else { self.tabs[i].doc_id };
        if self.printing_doc == Some(doc) {
            self.show_toast("Still printing. This tab can close once the printer has every page.".into(), cx);
            return;
        }
        if self.note.is_some() && (i != self.cur || !self.finish_note_for_close(cx)) { return; }
        if self.tab_has_pending_writes(i) {
            self.switch_to(i, cx);
            self.close_later = Some(CloseLater::Tab(self.t.doc_id));
            return;
        }
        let dirty = if i == self.cur { self.t.dirty } else { self.tabs.get(i).is_some_and(|t| t.dirty) };
        if !dirty {
            self.close_tab(i, cx);
            return;
        }
        self.switch_to(i, cx);
        self.ask_save = Some(AskSave::new(self.t.doc_id, false));
        self.focus_save = true;
        cx.notify();
    }

    /// Closing the window: asks about each tab with changes first; true when it may close now.
    pub(super) fn request_close_window(&mut self, cx: &mut Context<Self>) -> bool {
        // Explorer print sessions never save reader settings or interrupt a spooler job.
        if self.print_only { return !self.printing }
        if self.ask_save.is_some() {
            return false;
        }
        // (closing now would stop a printout or an update's files halfway)
        if self.printing {
            self.show_toast("Still printing. Skyleaf can close once the printer has every page.".into(), cx);
            return false;
        }
        if self.update_installing() {
            self.show_toast("Installing the update. Skyleaf closes by itself in a moment.".into(), cx);
            return false;
        }
        if !self.finish_note_for_close(cx) { return false; }
        if self.update_closable() { self.close_update(cx); }
        // Dismiss the previous card before a Save prompt takes the keyboard.
        self.close_print(cx);
        self.recycle_prompt = None;
        if !self.pending_opens.is_empty() && !self.restart_after_close {
            self.focus_doc = true;
            cx.notify();
            return false;
        }
        if let Some(i) = (0..self.tabs.len()).find(|&i| self.tab_has_pending_writes(i)) {
            self.switch_to(i, cx);
            self.close_later = Some(CloseLater::Window(self.t.doc_id));
            return false;
        }
        if let Some(pair) = self.pair.as_mut() {
            if pair.awaiting.is_some() { return false; }
            pair.reviewing = true;
        }
        let first = if self.unapproved(self.cur) { Some(self.cur) } else { (0..self.tabs.len()).find(|&i| self.unapproved(i)) };
        match first {
            Some(i) => {
                self.switch_to(i, cx);
                self.ask_save = Some(AskSave::new(self.t.doc_id, true));
                self.focus_save = true;
                cx.notify();
                false
            }
            None => {
                // The updater already asked the editor to relaunch its own groups.
                // A normal close vote here would also consume that editor.
                if self.pair.is_some() && !self.restart_after_close {
                    self.finish_review(cx);
                    return false;
                }
                self.save_places();
                self.restart_if_updated(cx)
            }
        }
    }

    /// The card answered (saved, or not to be saved): the tab closes, and the window goes on
    /// closing if that's what it was doing.
    fn finish_close(&mut self, cx: &mut Context<Self>) {
        let Some(a) = self.ask_save.take() else { return };
        if a.window && let Some(p) = self.pair.as_mut() {
            // A vote to discard takes effect only when every document agrees.
            // The card has left the focus tree. If the editor cancels or
            // dies during its vote, shortcuts must still reach this document.
            self.focus_doc = true;
            if self.t.dirty { p.discard.push(self.t.token); }
            self.close_window_pending = self.pending_opens.is_empty();
            if !self.close_window_pending { p.reset_close(); }
            cx.notify();
            return;
        }
        self.t.dirty = false;
        let i = self.cur;
        self.close_tab(i, cx);
        // (a file opened from Explorer while the card was up keeps the window open to show it)
        self.close_window_pending = a.window && self.pending_opens.is_empty();
        if a.window && !self.close_window_pending { self.restart_cancelled(cx); }
        self.focus_doc = true;
        cx.notify();
    }

    fn save_key(&mut self, ev: &gpui::KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        use SaveChoice::{Cancel, Discard, Save};
        let Some(card) = self.ask_save.as_mut() else { return };
        let stops: &[_] = if self.t.saving { &[Cancel] } else { &[Discard, Cancel, Save] };
        let key = if !self.t.saving && ev.keystroke.key == "n" && !ev.keystroke.modifiers.modified() && !ev.is_held {
            Some(card::ButtonKey::Press(Discard))
        } else {
            card::button_key(ev, stops, card.key, Some(Save))
        };
        match key {
            Some(card::ButtonKey::Focus(button)) => {
                card.key = Some(button);
                card.scroll.scroll_to_bottom();
                cx.notify();
            }
            Some(card::ButtonKey::Press(answer)) => self.ask_save_answer(answer, w, cx),
            None => return,
        }
        cx.stop_propagation();
    }

    pub(super) fn ask_save_answer(&mut self, answer: SaveChoice, window: &mut Window, cx: &mut Context<Self>) {
        match answer {
            SaveChoice::Save => {
                if let Some(a) = &mut self.ask_save {
                    a.error = None;
                }
                self.save(false, window, cx);
            }
            SaveChoice::Discard if self.t.saving => (),
            SaveChoice::Discard => self.finish_close(cx),
            SaveChoice::Cancel => {
                if let Some(p) = self.pair.as_mut() { p.reset_close(); }
                self.ask_save = None;
                self.close_window_pending = false;
                self.restart_cancelled(cx);
                self.focus_doc = true;
                cx.notify();
            }
        }
    }

    /// The "Save your changes?" card, over the document.
    pub(super) fn ask_save_overlay(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let a = self.ask_save.as_ref()?;
        let name = self.t.doc.as_ref().map(|d| file_name(&d.path)).unwrap_or_default();
        let name = if name.chars().count() > 48 {
            let c: Vec<char> = name.chars().collect();
            format!("{}…{}", c[..22].iter().collect::<String>(), c[c.len() - 22..].iter().collect::<String>())
        } else {
            name
        };
        let scrim = match t.kind {
            theme::Kind::Light => 0.28,
            theme::Kind::Dark => 0.45,
            theme::Kind::Oled => 0.60,
        };
        let saving = self.t.saving;
        let narrow = self.clean && self.win.0 < 338.0;
        let button = |d, choice| super::key_ring(d, a.key == Some(choice) && (!saving || choice == SaveChoice::Cancel),
                                                crate::theme::tokens::radius::CONTROL, t);
        let on_save = cx.listener(|this, _: &ClickEvent, w, cx| this.ask_save_answer(SaveChoice::Save, w, cx));
        let save_btn = super::primary_look(
            div()
                .id("ask-save")
                .h(px(32.0))
                .min_w(px(88.0))
                .px(px(20.0))
                .when(narrow, |b| b.min_w_0().px(px(4.0)))
                .flex()
                .items_center()
                .justify_center(),
            t,
        )
            .when(!saving, move |b| b.on_click(on_save))
            .when(saving, |b| b.opacity(0.6))
            .when(a.key.is_none_or(|key| key == SaveChoice::Save), |b| b.tooltip(tip("Enter", t)))
            .child("Save");
        let card = div()
            .id("ask-card")
            .occlude()
            .track_focus(&self.save_focus)
            .key_context("SaveCard")
            .on_key_down(cx.listener(Self::save_key))
            .w(px((self.win.0 - 32.0).min(400.0)))
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .rounded(px(crate::theme::tokens::radius::WINDOW))
            .bg(t.pill)
            .border_1()
            .border_color(t.stroke2)
            .shadow(vec![BoxShadow { color: t.shadow2, offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.) }])
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(super::logo(20.0))
                    .child(div().when(narrow, |d| d.flex_1().min_w_0()).font_family(DISPLAY_FONT).text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("Save your changes?")),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(t.text2)
                    .child(format!("Your changes to {name} will be lost if you don't save them.")),
            )
            .children(a.error.clone().map(|e| super::error_line(t, e, 12.0)))
            .child(
                div()
                    .mt(px(12.0))
                    .flex()
                    .justify_between()
                    .when(narrow, |r| r.flex_col().gap(px(4.0)))
                    .child(button(self.ghost("ask-discard", t, 96.0, 32.0, !saving, false, "N".into(),
                        |c| div().px(px(12.0)).text_size(px(13.0)).text_color(c).child("Don't save").into_any_element(), cx,
                        |this, w, cx| this.ask_save_answer(SaveChoice::Discard, w, cx)).when(narrow, |b| b.min_w_0()), SaveChoice::Discard))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .when(narrow, |r| r.flex_col().gap(px(4.0)))
                            .child(button(self.ghost("ask-cancel", t, 80.0, 32.0, true, false, "Esc".into(),
                                |c| div().px(px(12.0)).text_size(px(13.0)).text_color(c).child("Cancel").into_any_element(), cx,
                                |this, w, cx| this.ask_save_answer(SaveChoice::Cancel, w, cx)).when(narrow, |b| b.min_w_0()), SaveChoice::Cancel))
                            .child(button(save_btn, SaveChoice::Save)),
                    ),
            );
        Some(
            div()
                .id("ask-overlay")
                .occlude()
                .absolute()
                .top(px(self.top_h()))
                .left_0()
                .right_0()
                .bottom_0()
                .bg(with_alpha(gpui::black(), scrim))
                .flex()
                .items_center()
                .justify_center()
                .child(self.scroll_card("save-scroll", self.win.0, 400.0, Some(&a.scroll), card))
                .into_any_element(),
        )
    }
}

/// Text typed into a field: arrives here (as for any text box, so every keyboard layout, AltGr
/// and dead keys work) while a field has the keyboard.
impl gpui::EntityInputHandler for Reader {
    fn text_for_range(&mut self, _: std::ops::Range<usize>, _: &mut Option<std::ops::Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        None
    }
    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<gpui::UTF16Selection> {
        Some(gpui::UTF16Selection { range: 0..0, reversed: false })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<std::ops::Range<usize>> {
        None
    }
    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    fn replace_text_in_range(&mut self, _: Option<std::ops::Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        // An IME can commit through the previous frame's handler between a tab switch and redraw.
        if self.clean_open_pending() { return }
        // (control characters come as keys: Enter, Backspace, Tab)
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        if !text.is_empty() && self.t.form_focus.is_some() {
            self.send_form(FormEvent::Text(text));
            cx.notify();
        }
    }
    fn replace_and_mark_text_in_range(&mut self, _: Option<std::ops::Range<usize>>, _: &str, _: Option<std::ops::Range<usize>>, _: &mut Window, _: &mut Context<Self>) {
        // (text being composed: it arrives above once committed)
    }
    fn bounds_for_range(&mut self, _: std::ops::Range<usize>, bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }
    fn character_index_for_point(&mut self, _: gpui::Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

/// Whether a field kind takes text (the pointer is an I-beam over it).
pub(super) fn is_text(kind: u8) -> bool {
    kind == FIELD_TEXT
}
