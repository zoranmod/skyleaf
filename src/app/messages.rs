//! What comes back from the PDF thread.

use super::*;

impl Reader {
    pub(super) fn on_msg(&mut self, msg: Msg, cx: &mut Context<Self>) {
        let form_completion = match &msg {
            Msg::FormDone { doc } => Some((*doc, true)),
            Msg::Saved { doc, result, .. } => Some((*doc, result.is_ok())),
            Msg::NoteDone { doc, result, .. } => Some((*doc, result.is_ok())),
            _ => None,
        };
        let route = match &msg {
            Msg::Opened { doc, .. } | Msg::OpenFailed { doc, .. } => Some(self.tab_of(*doc, true)),
            Msg::Layer { doc, .. } | Msg::Thumb { doc, .. } | Msg::ThumbFailed { doc, .. } | Msg::Outline { doc, .. } => Some(self.tab_of(*doc, false)),
            Msg::NoteDone { doc, .. } | Msg::FormChanged { doc } | Msg::FormFocus { doc, .. } | Msg::Saved { doc, .. } | Msg::FormDone { doc } => Some(self.tab_of(*doc, false)),
            Msg::Found { id, .. } | Msg::Searched { id, .. } | Msg::HitRects { id, .. } => Some(
                if self.t.find.id == *id { Some(self.cur) } else { (0..self.tabs.len()).find(|&i| i != self.cur && self.tabs[i].find.id == *id) },
            ),
            _ => None,
        };
        match route {
            Some(Some(i)) if i != self.cur => self.with_tab(i, |r| r.on_msg_live(msg, cx)),
            Some(None) => match msg {
                Msg::Thumb { image, .. } => self.to_drop.push(image),
                Msg::Opened { doc, .. } => self.worker.close(doc),
                _ => {}
            },
            _ => self.on_msg_live(msg, cx),
        }
        if let Some((doc, success)) = form_completion {
            self.resume_form_close(doc, success, cx);
        }
    }

    fn on_msg_live(&mut self, msg: Msg, cx: &mut Context<Self>) {
        match msg {
            Msg::Opened { doc, info } if doc == self.t.opening_id => {
                trace::mark("window has document");
                if self.t.doc_id != 0 && self.t.doc_id != doc {
                    let old = self.t.doc_id;
                    self.forget_doc(old, 0);
                }
                self.t.doc_id = doc;
                self.t.doc = Some(info);
                self.t.opening = None;
                self.t.error = None;
                // (fit and zoom stay as they are: a new document opens as the last one was left)
                self.t.scroll = (0.0, 0.0);
                self.t.target = None;
                self.t.layout = None;
                self.t.anchor = None;
                self.title_dirty = true;
                self.t.first_page_shown = false;
                self.t.layers.clear();
                self.t.layers_asked.clear();
                self.t.selection = None;
                if !self.background {
                    self.wanted.clear();
                    self.press = None;
                    self.hover = Hover::None;
                    self.menu = None;
                    self.page_glide = None;
                    self.tiles_hold = None;
                    self.tiles_wait = None;
                }
                self.t.page_edit = false;
                if self.t.password.take().is_some() && !self.background {
                    self.focus_pw = false;
                    self.focus_doc = true;
                }
                if let Some(d) = &self.t.doc {
                    self.t.restore = self.positions.get(&d.path).map(|(p, f)| (p as usize, f as f64));
                    self.t.rot = self.positions.rot(&d.path);
                    let key = d.path.to_string_lossy().to_lowercase();
                    let text = match (d.forms, d.can_fill) {
                        (1, true) => Some("This PDF has fields you can fill in"),
                        (2, _) => Some("This kind of form (XFA) can't be filled in here"),
                        _ => None,
                    };
                    if let Some(text) = text.filter(|_| !self.background && self.fill_toasted.insert(key)) {
                        self.show_toast(text.into(), cx);
                    }
                }
                self.t.dirty = false;
                self.t.form_focus = None;
                self.fit_window_to_doc();
                self.restart_search(cx);
                self.drop_thumbs();
                self.t.side = Side::new();
            }
            Msg::OpenFailed { doc, path, error } if doc == self.t.opening_id => {
                if self.t.doc_id != 0 && self.t.doc_id != doc {
                    let old = self.t.doc_id;
                    self.forget_doc(old, 0);
                }
                self.t.doc_id = doc;
                self.t.doc = None;
                self.t.opening = None;
                self.t.selection = None;
                if error == OpenError::Password && trace::bench_file().is_none() {
                    // ask for the password (again, if one was just tried)
                    let wrong = self.t.password.as_ref().is_some_and(|p| p.path == path);
                    if !wrong && !self.background {
                        self.pw_input.update(cx, |i, cx| i.set_text("", cx));
                    }
                    self.t.password = Some(PasswordPrompt { path, wrong });
                    self.focus_pw = !self.background;
                    self.t.error = None;
                } else {
                    if self.t.password.take().is_some() && !self.background {
                        self.focus_pw = false;
                        self.focus_doc = true;
                    }
                    self.t.error = Some((error, path));
                }
                self.t.layout = None;
                self.title_dirty = true;
                if trace::bench_file().is_some() {
                    trace::mark("open failed");
                    trace::flush();
                    cx.quit();
                }
            }
            Msg::Tile { key, image, bytes } if self.has_doc(key.doc) => {
                if self.tiles.is_empty() {
                    trace::mark("first tile");
                }
                self.stale.remove(&key);
                self.failed.remove(&key);
                if let Some(old) = self.tiles.insert(key, Tile { image, bytes, used: self.frame, warm: false }) {
                    self.tile_bytes -= old.bytes;
                    self.to_drop.push(old.image);
                }
                self.tile_bytes += bytes;
            }
            Msg::Tile { image, .. } => self.to_drop.push(image),
            Msg::Thumb { doc, page, w, h, look, image } if self.sidebar_pref().enabled && doc == self.t.doc_id => {
                self.t.side.failed.remove(&(doc, page, w, h, look));
                if let Some(old) = self.t.side.thumbs.insert(page, Thumb { w, h, look, image, used: self.frame }) {
                    self.to_drop.push(old.image);
                }
            }
            Msg::Thumb { image, .. } => self.to_drop.push(image),
            Msg::ThumbFailed { doc, page, w, h, look } => {
                self.t.side.thumbnail_failed((doc, page, w, h, look));
            }
            Msg::Outline { doc, items } if doc == self.t.doc_id => self.t.side.outline = Some(items),
            Msg::Layer { doc, page, layer } if doc == self.t.doc_id => {
                if self.t.layers_asked.remove(&page) {
                    self.t.layers.insert(page, layer);
                }
            }
            Msg::Copied { doc, text } if self.has_doc(doc) => {
                if text.is_empty() {
                    self.show_toast("There's no text to copy here (the page may be a scan)".into(), cx);
                } else if crate::clipboard::wide(self.hwnd, &text) {
                    self.show_toast("Copied".into(), cx);
                } else {
                    self.show_error(crate::clipboard::ERROR.into(), cx);
                }
            }
            Msg::CopyFailed { doc } if self.has_doc(doc) => self.show_error(crate::clipboard::ERROR.into(), cx),
            Msg::Found { id, page, hits } if id == self.t.find.id => self.t.find.found(page, hits),
            Msg::Searched { id, done, total } if id == self.t.find.id => self.t.find.progress = (done, total),
            Msg::HitRects { id, page, rects } if id == self.t.find.id => self.t.find.measured(page, rects),
            Msg::Preview { req, image } => self.got_preview(req, image),
            Msg::FormDirty { doc, rects, edit } => self.got_form_dirty(doc, rects, edit),
            Msg::FormChanged { .. } => {
                // A discard vote applies only to the edits seen at the prompt.
                if let Some(pair) = self.pair.as_mut() {
                    pair.discard.retain(|&id| id != self.t.token);
                }
                if !self.t.dirty {
                    self.t.dirty = true;
                    self.title_dirty = true;
                }
            }
            Msg::FormFocus { focus, .. } => self.got_form_focus(focus, cx),
            Msg::FormCopied { text } => {
                if !crate::clipboard::text(self.hwnd, &text) {
                    self.show_error(crate::clipboard::ERROR.into(), cx);
                }
            }
            Msg::NoteDone { page, result, .. } => self.got_note(page, result, cx),
            Msg::FormDone { .. } => self.t.inflight = self.t.inflight.saturating_sub(1),
            Msg::TileFailed { key } if self.has_doc(key.doc) => {
                let count = self.failed.entry(key).or_default();
                *count = count.saturating_add(1);
                // (the PDF thread took it off its list: the next frame sends the list again)
                self.wanted.clear();
            }
            Msg::PreviewFailed { req } => self.preview_failed(req),
            Msg::Saved { path, result, .. } => self.got_saved(path, result, cx),
            Msg::Printed { result } => {
                self.printing = false;
                self.printing_doc = None;
                let text = match result {
                    Ok(1) => "Sent 1 page to the printer".to_string(),
                    Ok(n) => format!("Sent {n} pages to the printer"),
                    Err(e) => {
                        self.show_error(e, cx);
                        String::new()
                    }
                };
                if !text.is_empty() {
                    self.show_toast(text, cx);
                }
            }
            _ => {}
        }
    }
}
