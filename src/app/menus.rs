//! The More (⋯) menu in the title bar — rotate, night pages, recent files, save — and the
//! recent files listed in the empty window.

use super::*;

/// A file on the recent list: its path as on disk, the key it is remembered by, its page.
#[derive(Clone, Debug)]
pub(super) struct RecentFile {
    pub path: PathBuf,
    pub key: String,
    pub page: u32,
}

/// The menus' items: a check slot, the label, the keys.
fn menu_item(id: &'static str, label: &'static str, keys: &'static str, checked: Option<bool>, enabled: bool, narrow: bool, t: &Theme) -> Stateful<Div> {
    let (hover, pressed, text, text3, accent) = (t.hover, t.pressed, t.text, t.text3, t.accent_fg);
    div()
        .id(id)
        .h(px(32.0))
        .flex_none()
        .pl(px(8.0))
        .pr(px(12.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .when(narrow, |d| d.h_auto().min_h(px(32.0)).px(px(3.0)).py(px(3.0)).gap(px(4.0)))
        .rounded(px(4.0))
        .text_size(px(13.0))
        .text_color(if enabled { text } else { with_alpha(text, 0.35) })
        .when(enabled, move |d| d.hover(move |s| s.bg(hover)).active(move |s| s.bg(pressed)))
        .child(div().w(px(if narrow { 12.0 } else { 16.0 })).flex_none().when(checked == Some(true), |d| d.child(icon("check", 14.0, accent))))
        .child(div().flex_1().min_w_0().child(label))
        .when(!narrow && !keys.is_empty(), |d| d.child(div().text_size(px(12.0)).text_color(if enabled { text3 } else { with_alpha(text, 0.25) }).child(keys)))
}

fn separator(t: &Theme) -> Div {
    div().h(px(1.0)).flex_none().mx(px(8.0)).my(px(4.0)).bg(t.stroke2)
}

impl Reader {
    pub(super) fn photo_menu(&self, t: &Theme, at: (f32,f32), cx: &mut Context<Self>) -> AnyElement {
        let (vw,vh) = (self.win.0, self.win.1 + self.top_h());
        let w = (vw-8.).clamp(1.,228.);
        let x = at.0.min(vw-w-4.).max(4.);
        let y = at.1.min(vh-8.*32.-12.).max(self.top_h());
        let has_image = self.t.photo.as_ref().is_some_and(|p| p.image.is_some());
        let mut menu = div().id("photo-menu").occlude().absolute().left(px(x)).top(px(y)).w(px(w))
            .max_h(px((vh-y-4.).max(1.))).overflow_y_scroll().p(px(4.)).rounded(px(6.))
            .bg(t.pill).border_1().border_color(t.stroke2)
            .on_mouse_down_out(cx.listener(|r,_,_,cx| { r.menu = None; cx.notify(); }));
        for (id,label,keys,enabled) in [
            ("photo-fit","Fit to window","Ctrl+0",has_image), ("photo-actual","Actual pixels","Ctrl+1",has_image),
            ("photo-right","Rotate right","Ctrl+R",has_image), ("photo-left","Rotate left","Ctrl+Shift+R",has_image),
            ("photo-copy","Copy image","Ctrl+C",has_image), ("photo-print","Print…","Ctrl+P",has_image),
            ("photo-folder","Show in folder","",true), ("photo-delete","Move to Recycle Bin…","Delete",true)
        ] {
            menu = menu.child(menu_item(id,label,keys,None,enabled,w<218.,t).when(enabled, |d| {
                d.on_click(cx.listener(move |r, _: &ClickEvent, window, cx| {
                    r.menu = None;
                    match id {
                        "photo-fit" => r.set_fit(Fit::Page,cx),
                        "photo-actual" => r.zoom_to(1.,None,cx),
                        "photo-right" => r.rotate(1,cx),
                        "photo-left" => r.rotate(-1,cx),
                        "photo-copy" => r.copy_photo(cx),
                        "photo-print" => r.ask_print(window,cx),
                        "photo-folder" => r.show_photo_in_folder(cx),
                        _ => r.ask_delete_photo(cx),
                    }
                    cx.notify();
                }))
            }));
        }
        menu.into_any_element()
    }

    pub(super) fn more_menu(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let has_doc = self.t.doc.is_some() || self.t.photo.as_ref().is_some_and(|p| p.image.is_some());
        let forms = self.t.doc.as_ref().is_some_and(|d| d.forms == 1);
        let (ww, wh) = self.win;
        let width = 248.0_f32.min((ww - 8.0).max(1.0));
        let top = if self.clean {
            let below_grip = self.grip_bottom() + 4.0;
            if wh - below_grip < 96.0 { 4.0 } else { below_grip }
        } else {
            self.top_h() + 2.0
        };
        let left = if self.clean { (ww - width) / 2.0 } else { ww - 189.0 - width };
        let item = |id, label, keys, checked, enabled| menu_item(id, label, keys, checked, enabled, width < 218.0, t);
        let close = |this: &mut Reader| this.more = false;
        div()
            .id("more-menu")
            .occlude()
            .absolute()
            .left(px(left.max(4.0)))
            .top(px(top))
            .w(px(width))
            .max_h(px((wh + self.top_h() - top - 6.0).max(1.0)))
            .overflow_y_scroll()
            .p(px(4.0))
            .flex()
            .flex_col()
            .rounded(px(8.0))
            .bg(t.pill)
            .border_1()
            .border_color(t.stroke2)
            .shadow(vec![
                BoxShadow { color: t.shadow2, offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.) },
                BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.) },
            ])
            .on_mouse_down_out(cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                close(this);
                this.more_closed = Some(Instant::now());
                cx.notify();
            }))
            // saving first (what a filled-in form needs most), when the document has a form
            .when(forms, |m| {
                let dirty = self.t.dirty;
                m.child(item("mm-save", "Save", "Ctrl+S", None, dirty).when(dirty, |d| {
                    d.on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                        close(this);
                        this.save(false, w, cx);
                    }))
                }))
                .child(item("mm-save-as", "Save as…", "F12", None, true).on_click(cx.listener(move |this, _: &ClickEvent, w, cx| {
                    close(this);
                    this.save(true, w, cx);
                })))
                .child(separator(t))
            })
            .when(self.clean && has_doc, |m| {
                m.child(item("mm-print", "Print…", "Ctrl+P", None, !self.printing).when(!self.printing, |d| {
                    d.on_click(cx.listener(|this, _: &ClickEvent, w, cx| {
                        this.more = false;
                        this.ask_print(w, cx);
                    }))
                })).child(separator(t))
            })
            .child(item("mm-rot-r", "Rotate right", "Ctrl+R", None, has_doc).when(has_doc, |d| {
                d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    close(this);
                    this.rotate(1, cx);
                }))
            }))
            .child(item("mm-rot-l", "Rotate left", "Ctrl+Shift+R", None, has_doc).when(has_doc, |d| {
                d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    close(this);
                    this.rotate(-1, cx);
                }))
            }))
            .child(separator(t))
            .child(item("mm-night", "Night pages", "Ctrl+I", Some(self.settings.night), true).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                close(this);
                this.toggle_night(cx);
            })))
            .child(item("mm-recent", "Show recent files", "", Some(self.settings.recent), true).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                close(this);
                this.settings.recent = !this.settings.recent;
                this.settings.zoom = this.zoom_setting();
                this.settings.save();
                this.recent_dirty = true;
                let text = if this.settings.recent { "Recent files: on" } else { "Recent files: off" };
                this.show_toast(text.into(), cx);
            })))
            .child(item("mm-fast-wheel", "Faster long scrolls", "", Some(self.settings.fast_wheel), true).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                close(this);
                this.settings.fast_wheel = !this.settings.fast_wheel;
                this.settings.zoom = this.zoom_setting();
                this.settings.save();
                let text = if this.settings.fast_wheel { "Faster long scrolls: on" } else { "Faster long scrolls: off" };
                this.show_toast(text.into(), cx);
            })))
            .child(separator(t))
            .child(item("mm-clean", "Clean view", "Ctrl+Shift+F", Some(self.clean), true).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                close(this);
                this.toggle_clean(cx);
            })))
            .child(item("mm-clean-start", "Start in clean view", "", Some(self.settings.clean_start), true).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                close(this);
                this.toggle_clean_start(cx);
            })))
            .child(item("mm-pin", "Pin on top", "Ctrl+Shift+T", Some(self.pinned), true).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                close(this);
                this.toggle_pin(cx);
            })))
            .child(item("mm-ghost", "Fade when pinned", "", Some(self.settings.ghost), true).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                close(this);
                this.toggle_ghost(cx);
            })))
            .child(item("mm-thumbnails", "Show page thumbnails", "", Some(self.settings.thumbnails), true).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                close(this);
                this.toggle_thumbnails(cx);
            })))
            .child(separator(t))
            .child(item("mm-update", "Check for updates", "", None, true).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                close(this);
                this.check_updates(false, cx);
            })))
            .child(item("mm-update-daily", "Check daily", "", Some(self.settings.updates), true).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                close(this);
                this.toggle_daily_updates(cx);
            })))
            .when(self.clean && self.t.photo.is_some(), |m| m.child(separator(t)).child(item("mm-open", "Open file…", "Ctrl+O", None, true)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    close(this);
                    this.ask_open(window, cx);
                }))))
            .child(separator(t))
            .child(div().flex_none().pl(px(32.0)).py(px(4.0)).font_family(NUM_FONT).text_size(px(11.0)).text_color(t.text3).child(version_label()))
    }

    /// Reads the recent list again (which files still exist, their names as on disk), off the UI
    /// thread.
    pub(super) fn load_recent(&mut self, cx: &mut Context<Self>) {
        if self.recent_loading {
            return;
        }
        self.recent_dirty = false;
        self.recent_loading = true;
        let list = self.positions.recent();
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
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
            let _ = tx.send(out);
        });
        cx.spawn(async move |this, cx| {
            let list = rx.recv_async().await.unwrap_or_default();
            let _ = this.update(cx, |r, cx| {
                r.recent = list;
                r.recent_loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn forget_recent(&mut self, key: &str, cx: &mut Context<Self>) {
        self.positions.unlist(key);
        self.positions.save();
        self.recent.retain(|r| r.key != key);
        self.recent_dirty = true;
        cx.notify();
    }

    /// The recent files under the empty window's welcome (none when turned off).
    pub(super) fn recent_list(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.settings.recent || self.recent.is_empty() {
            return None;
        }
        let (ww, wh) = self.win;
        let n = self.recent.len().min(8).min(((wh - 338.0) / 32.0).floor().max(0.0) as usize);
        if n == 0 {
            return None;
        }
        let (hover, pressed, text3, text) = (t.hover, t.pressed, t.text3, t.text);
        let link = |id: &'static str, label: &'static str, tooltip: &'static str| {
            div()
                .id(id)
                .text_size(px(12.0))
                .text_color(text3)
                .cursor(CursorStyle::PointingHand)
                .hover(move |s| s.text_color(text).underline())
                .active(|s| s.opacity(0.75))
                .child(label)
                .tooltip(tip(tooltip, t))
        };
        let rows: Vec<AnyElement> = self
            .recent
            .iter()
            .take(n)
            .enumerate()
            .map(|(i, f)| {
                let name = f.path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let folder = match f.path.parent() {
                    Some(p) if p.parent().is_none() => p.to_string_lossy().into_owned(),
                    Some(p) => p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                    None => String::new(),
                };
                let meta = if f.page > 0 { format!("{folder} · p. {}", f.page + 1) } else { folder };
                let group: SharedString = format!("recent{i}").into();
                let (path, key, key2) = (f.path.clone(), f.key.clone(), f.key.clone());
                let full = f.path.to_string_lossy().into_owned();
                div()
                    .id(("recent", i))
                    .group(group.clone())
                    .h(px(32.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(6.0))
                    .cursor(CursorStyle::PointingHand)
                    .hover(move |s| s.bg(hover))
                    .active(move |s| s.bg(pressed))
                    .child(icon("mark", 14.0, t.text3))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(13.0)).text_color(t.text).child(name.clone()))
                    .child(div().flex_none().max_w(px(160.0)).truncate().text_size(px(12.0)).text_color(t.text3).child(meta))
                    .child(
                        div()
                            .id(("recent-x", i))
                            .size(px(20.0))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.0))
                            .invisible()
                            .group_hover(group, |s| s.visible())
                            .hover(move |s| s.bg(hover))
                            .child(icon("close", 12.0, t.text2))
                            .tooltip(tip("Remove from the list", t))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.forget_recent(&key, cx);
                            })),
                    )
                    .tooltip(tip(full, t))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if path.to_string_lossy().starts_with("\\\\") || path.exists() {
                            this.open(path.clone(), cx);
                        } else {
                            this.show_toast(format!("{name} isn't there any more"), cx);
                            this.forget_recent(&key2, cx);
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        Some(
            div()
                .id("recent-list")
                .occlude()
                .mt(px(28.0))
                .w(px((ww - 32.0).min(380.0)))
                .flex()
                .flex_col()
                .child(
                    div()
                        .h(px(24.0))
                        .px(px(8.0))
                        .mb(px(4.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.text3).child("Recent"))
                        .child(
                            div()
                                .flex()
                                .gap(px(12.0))
                                .child(link("recent-clear", "Clear", "Forget this list").on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.positions.clear_recent();
                                    this.positions.save();
                                    this.recent.clear();
                                    this.show_toast("Recent files cleared".into(), cx);
                                })))
                                .child(link("recent-hide", "Hide", "Don't show recent files").on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.settings.recent = false;
                                    this.settings.zoom = this.zoom_setting();
                                    this.settings.save();
                                    this.show_toast("Recent files hidden. Turn them back on in More (⋯)".into(), cx);
                                }))),
                        ),
                )
                .children(rows)
                .into_any_element(),
        )
    }
}
