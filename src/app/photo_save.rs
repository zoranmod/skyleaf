//! Permanent photo changes are explicit. Rotation by itself is reversible
//! view state, even when the user closes the window or browses the folder.
use super::*;
use crate::forms::{FileStamp, SaveError, SaveTarget};
use crate::photo;

fn explain(error: SaveError, copy: bool) -> String {
    let how = if copy {
        "Choose a new name."
    } else {
        "Use F12 to export a PNG copy."
    };
    match error {
        SaveError::Changed => "The image or destination changed. Reopen the file before saving.".into(),
        SaveError::ReadOnly => format!("This location is read-only. {how}"),
        SaveError::Locked => "The file is in use. Close it in the other program and try again.".into(),
        SaveError::Other(reason) if !copy => format!("Couldn’t save the rotation. {reason} {how}"),
        SaveError::Other(reason) => format!("Couldn’t export a PNG copy. {reason}"),
    }
}

impl Reader {
    pub(super) fn photo_ready(&self) -> bool {
        !self.t.saving
            && self.t.opening.is_none()
            && !self.asking
            && self.t.photo.as_ref().is_some_and(|p| p.image.is_some())
    }

    pub(super) fn photo_save_ready(&self) -> bool {
        self.photo_ready()
            && !self.printing
            && !self.modal_open()
            && self.t.photo.as_ref().is_some_and(|p| p.stamp.is_some())
            && !self.tabs.iter().any(|tab| tab.photo.is_some() && tab.saving)
    }

    /// A short-lived mouse target, also reachable via both menus, including
    /// in clean view. Never carry the button over to the next file.
    pub(super) fn show_rotation_action(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.t.photo.as_ref() else { return };
        if self.t.rot == 0 {
            if self.rotation_hint.take().is_some() {
                self.toast = None;
            }
        } else if self.photo_save_ready() {
            let label = if photo::can_save_rotation(&p.path) {
                "Save rotation"
            } else {
                "Export PNG copy…"
            };
            let time = Duration::from_millis(theme::tokens::size::note::HOLD_WITH_BUTTON_MS as u64);
            self.note_for(label.into(), time, cx);
            self.rotation_hint = Some(self.t.doc_id);
        }
    }

    pub(super) fn rotation_button(&self, text: SharedString, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let token = self.toast_id;
        let copy = self.t.photo.as_ref().is_none_or(|p| !photo::can_save_rotation(&p.path));
        let key = if copy { "F12" } else { "Ctrl+S" };
        let tile = t.hover_tile(false, true);
        div()
            .id("save-turn")
            .group(theme::TILE_GROUP)
            .cursor_pointer()
            .h(px(30.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(theme::tokens::radius::CONTROL))
            .text_size(px(13.))
            .font_weight(FontWeight::SEMIBOLD)
            .hover(move |s| tile.on(s))
            .child(icon_on("save", 16., t.accent_fg, tile.ink))
            .when(self.view.0 < 172., |d| d.tooltip(tip(text.clone(), t)))
            .when(self.view.0 >= 172., |d| d.child(text))
            .when(self.view.0 > 240., |d| {
                d.child(div().text_size(px(12.)).text_color(t.text2).child(key))
            })
            .on_click(cx.listener(move |r, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if r.toast_id == token && r.rotation_hint == Some(r.t.doc_id) && r.t.rot != 0 && !r.menu_open() {
                    r.save_photo(copy, cx);
                }
            }))
    }

    pub(super) fn save_photo(&mut self, as_new: bool, cx: &mut Context<Self>) {
        if !self.photo_save_ready() {
            if self.photo_ready() && self.t.photo.as_ref().is_some_and(|p| p.stamp.is_none()) {
                self.show_error(
                    "Couldn’t verify this image on disk. Reopen it before saving.".into(),
                    cx,
                );
            }
            return;
        }
        let Some(p) = self.t.photo.as_ref() else { return };
        let (id, turns, path, stamp) = (self.t.doc_id, self.t.rot, p.path.clone(), p.stamp);
        let copy = as_new || !photo::can_save_rotation(&path);
        if !copy && turns == 0 {
            self.show_toast("Rotate first with Ctrl+R, or export a PNG copy with F12".into(), cx);
            return;
        }
        self.finish_glide();
        self.t.saving = true;
        self.asking = copy;
        self.close_menus();
        self.rotation_hint = None;
        self.toast = None;
        self.toast_error = false;
        let owner = self.hwnd;
        let (tx, rx) = flume::bounded(1);
        // A native Save dialog needs its own STA. Keep disk writes, verification
        // and the PNG encoder off both the window and the photo decode threads.
        let _ = std::thread::Builder::new().name("Photo save".into()).spawn(move || {
            let target = if copy {
                let folder = path.parent().unwrap_or_else(|| std::path::Path::new(""));
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                let suffix = if turns == 0 { "copy" } else { "rotated" };
                dialog::export_png(owner, folder, &format!("{stem} ({suffix}).png"))
            } else {
                Some(SaveTarget::Current)
            };
            let result = target.map(|target| {
                photo::save_photo(&path, stamp, turns, &target).map(|written| (target.path(&path).to_owned(), written))
            });
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            let result = rx
                .recv_async()
                .await
                .unwrap_or_else(|_| Some(Err(SaveError::Other("Couldn’t start the image writer.".into()))));
            let _ = this.update(cx, |r, cx| {
                if copy {
                    r.asking = false;
                }
                let Some(i) = r.tab_of(id, false) else {
                    cx.notify();
                    return;
                };
                let saved = matches!(result, Some(Ok(_)));
                r.with_tab(i, |r| {
                    r.t.saving = false;
                    let file = r.background.then(|| Self::tab_name(&r.t));
                    let note = |text: &str| match &file {
                        Some(file) => format!("{file} · {text}"),
                        None => text.to_owned(),
                    };
                    match result {
                        None => {}
                        Some(Err(e)) => r.show_error(note(&explain(e, copy)), cx),
                        Some(Ok((dest, written))) => {
                            r.positions.set_photo(&dest, 0, Some(written));
                            r.positions.save();
                            r.recent_dirty = true;
                            if copy {
                                if let Some(worker) = &r.photo_worker {
                                    worker.refresh_folder(id);
                                }
                                if let Some(p) = r.t.photo.as_mut() {
                                    p.thumbs.clear(&mut r.to_drop);
                                }
                                r.show_toast(note("PNG copy exported"), cx);
                            } else {
                                r.refresh_saved_photo(dest, written, cx);
                                r.show_toast(note("Rotation saved"), cx);
                            }
                        }
                    }
                });
                // opening_id changed, but doc_id still identifies the current
                // pixels until the first new preview arrives. Honour a close
                // that came in while a large image was being written.
                r.resume_form_close(id, saved, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn refresh_saved_photo(&mut self, path: PathBuf, written: FileStamp, cx: &mut Context<Self>) {
        if let Some(p) = self.t.photo.as_mut() {
            p.reloading = Some(written);
            p.thumbs.clear(&mut self.to_drop);
        }
        if let Some(worker) = &self.photo_worker {
            worker.close(self.t.opening_id);
        }
        self.next_id += 1;
        self.t.opening_id = self.next_id;
        let (w, h) = self.view_dev();
        self.start_photo(path, (w.max(1.) as u32, h.max(1.) as u32), cx);
    }
}
