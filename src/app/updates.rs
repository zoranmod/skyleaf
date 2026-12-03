//! New versions: a check once a day (and from the More menu), the card that offers the update,
//! and installing it (see crate::update for the work itself).

use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use crate::update::{self, Release};

/// How often the daily check looks whether a day has passed.
const TICK: Duration = Duration::from_secs(60 * 60);
const DAY: u64 = 24 * 60 * 60;

pub(super) enum UpdateState {
    Checking,
    UpToDate,
    /// Found; `auto` when the daily check found it (it may then be skipped).
    Available { rel: Release, auto: bool, can_install: bool },
    Downloading { rel: Release, done: u64, total: u64 },
    Failed { text: String },
    /// Installed: Skyleaf is closing to start the new version.
    Restarting,
    /// Installed earlier in this run; it starts next time.
    Installed,
}

pub(super) struct UpdateCard {
    pub(super) state: UpdateState,
    /// Bumped when the card closes or starts anew: answers for an older one are dropped.
    seq: u64,
    cancel: Arc<AtomicBool>,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1_048_576.0)
}

impl Reader {
    /// The daily check: a little after the start, then whenever a day has passed.
    pub(super) fn start_update_timer(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(8)).await;
            loop {
                let alive = this.update(cx, |r, cx| {
                    let due = now().saturating_sub(r.settings.update_checked) >= DAY;
                    if r.settings.updates && due && r.update.is_none() {
                        r.check_updates(true, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
                cx.background_executor().timer(TICK).await;
            }
        })
        .detach();
    }

    /// Asks GitHub for the latest version. `auto`: the daily check, which says nothing unless
    /// there is a new version (and not the one skipped).
    pub(super) fn check_updates(&mut self, auto: bool, cx: &mut Context<Self>) {
        if matches!(self.update.as_ref().map(|u| &u.state), Some(UpdateState::Downloading { .. } | UpdateState::Restarting)) {
            return;
        }
        self.update_seq += 1;
        let seq = self.update_seq;
        if self.update_installed {
            if !auto {
                self.update = Some(UpdateCard { state: UpdateState::Installed, seq, cancel: Arc::new(AtomicBool::new(false)) });
                self.focus_update = true;
                cx.notify();
            }
            return;
        }
        if !auto {
            self.update = Some(UpdateCard { state: UpdateState::Checking, seq, cancel: Arc::new(AtomicBool::new(false)) });
            self.focus_update = true;
            cx.notify();
        }
        let (tx, rx) = flume::bounded(1);
        std::thread::spawn(move || {
            let result = update::latest();
            let can_install = result.as_ref().is_ok_and(|r| update::is_newer(&r.version, update::current())) && update::app_dir().is_some();
            let _ = tx.send((result, can_install));
        });
        cx.spawn(async move |this, cx| {
            let Ok((answer, can_install)) = rx.recv_async().await else { return };
            let _ = this.update(cx, |r, cx| r.got_latest(answer, auto, seq, can_install, cx));
        })
        .detach();
    }

    fn got_latest(&mut self, answer: Result<Release, String>, auto: bool, seq: u64, can_install: bool, cx: &mut Context<Self>) {
        if seq != self.update_seq {
            return; // (the card was closed, or another check started)
        }
        if answer.is_ok() || !auto {
            self.settings.update_checked = now();
            self.settings.zoom = self.zoom_setting();
            self.settings.save();
        }
        let card = |state| Some(UpdateCard { state, seq, cancel: Arc::new(AtomicBool::new(false)) });
        self.update = match answer {
            Ok(rel) if update::is_newer(&rel.version, update::current()) => {
                if auto && rel.version == self.settings.update_skip {
                    None
                } else {
                    card(UpdateState::Available { rel, auto, can_install })
                }
            }
            Ok(_) if !auto => card(UpdateState::UpToDate),
            Err(text) if !auto => card(UpdateState::Failed { text }),
            _ => None,
        };
        self.focus_update = self.update.is_some();
        cx.notify();
    }

    /// Whether Esc may close the card (not while Skyleaf is restarting).
    pub(super) fn update_closable(&self) -> bool {
        self.update.as_ref().is_some_and(|u| !matches!(u.state, UpdateState::Restarting))
    }

    pub(super) fn close_update(&mut self, cx: &mut Context<Self>) {
        if let Some(u) = &self.update {
            u.cancel.store(true, Ordering::Relaxed);
        }
        self.update_seq += 1;
        self.update = None;
        self.focus_doc = true;
        cx.notify();
    }

    fn skip_update(&mut self, cx: &mut Context<Self>) {
        if let Some(UpdateCard { state: UpdateState::Available { rel, .. }, .. }) = &self.update {
            self.settings.update_skip = rel.version.clone();
            self.settings.zoom = self.zoom_setting();
            self.settings.save();
        }
        self.close_update(cx);
    }

    pub(super) fn toggle_daily_updates(&mut self, cx: &mut Context<Self>) {
        self.settings.updates = !self.settings.updates;
        self.settings.zoom = self.zoom_setting();
        self.settings.save();
        let text = if self.settings.updates { "Daily update check: on" } else { "Daily update check: off" };
        self.show_toast(text.into(), cx);
    }

    /// Downloads, checks and installs the version on the card, then restarts Skyleaf.
    fn install_update(&mut self, cx: &mut Context<Self>) {
        let Some(UpdateCard { state: UpdateState::Available { rel, .. }, seq, cancel }) = &self.update else { return };
        let (rel, seq, cancel) = (rel.clone(), *seq, cancel.clone());
        let Some(dir) = update::app_dir() else {
            // (a folder Skyleaf may not write to: the release page instead)
            cx.open_url(&rel.page);
            self.close_update(cx);
            return;
        };
        self.update.as_mut().unwrap().state = UpdateState::Downloading { rel: rel.clone(), done: 0, total: 0 };
        cx.notify();
        enum Step {
            Progress(u64, u64),
            Done(Result<(), String>),
        }
        let (tx, rx) = flume::unbounded();
        std::thread::spawn(move || {
            let mut last = Instant::now();
            let progress_tx = tx.clone();
            let result = update::download(&rel, &dir, &mut |done, total| {
                if last.elapsed() >= Duration::from_millis(80) {
                    last = Instant::now();
                    let _ = progress_tx.send(Step::Progress(done, total));
                }
                !cancel.load(Ordering::Relaxed)
            })
            .and_then(|new| {
                if cancel.load(Ordering::Relaxed) {
                    return Err(String::new());
                }
                update::install(new, &dir)
            });
            let _ = tx.send(Step::Done(result));
        });
        cx.spawn(async move |this, cx| {
            while let Ok(step) = rx.recv_async().await {
                let go_on = this
                    .update(cx, |r, cx| {
                        let Some(u) = r.update.as_mut().filter(|u| u.seq == seq) else {
                            return matches!(step, Step::Progress(..)); // (closed: the thread stops itself)
                        };
                        match step {
                            Step::Progress(d, t) => {
                                if let UpdateState::Downloading { done, total, .. } = &mut u.state {
                                    (*done, *total) = (d, t);
                                }
                                cx.notify();
                                true
                            }
                            Step::Done(Ok(())) => {
                                u.state = UpdateState::Restarting;
                                r.update_installed = true;
                                r.restart_after_close = true;
                                r.close_window_pending = true;
                                cx.notify();
                                false
                            }
                            Step::Done(Err(text)) => {
                                u.state = if text.is_empty() { return false } else { UpdateState::Failed { text } };
                                cx.notify();
                                false
                            }
                        }
                    })
                    .unwrap_or(false);
                if !go_on {
                    break;
                }
            }
        })
        .detach();
    }

    /// The files open now, in tab order (the new Skyleaf opens them again).
    pub(super) fn open_paths(&self) -> Vec<PathBuf> {
        let path = |t: &TabState| t.opening.clone().or_else(|| t.doc.as_ref().map(|d| d.path.clone()))
            .or_else(|| t.photo.as_ref().map(|p| p.path.clone()));
        (0..self.tabs.len()).filter_map(|i| if i == self.cur { path(&self.t) } else { path(&self.tabs[i]) }).collect()
    }

    /// The window was closed after an update was installed: the new version starts.
    pub(super) fn restart_if_updated(&mut self) {
        if std::mem::take(&mut self.restart_after_close) {
            update::restart(&self.open_paths());
        }
    }

    /// Closing was cancelled (a form's changes kept): the update waits for the next start.
    pub(super) fn restart_cancelled(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.restart_after_close) {
            self.update = None;
            self.show_toast("The update is installed: the new version starts next time".into(), cx);
        }
    }

    fn card_button(&self, id: &'static str, label: String, t: &Theme, cx: &mut Context<Self>, on: impl Fn(&mut Reader, &mut Context<Reader>) + 'static) -> Stateful<Div> {
        let (btn, hover, pressed) = (t.btn, t.btn_hover, t.btn_pressed);
        div()
            .id(id)
            .h(px(32.0))
            .min_w(px(88.0))
            .px(px(16.0))
            .when(self.clean && self.win.0 < 338.0, |b| b.min_w_0().h_auto().min_h(px(32.0)).px(px(4.0)).text_center())
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .bg(linear_gradient(180., linear_color_stop(lighter(btn, 0.05), 0.), linear_color_stop(btn, 1.)))
            .border_1()
            .border_color(with_alpha(lighter(btn, -0.12), 0.9))
            .text_color(t.btn_text)
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .shadow(vec![BoxShadow { color: t.shadow1, offset: point(px(0.), px(1.)), blur_radius: px(2.), spread_radius: px(0.) }])
            .hover(move |s| s.bg(linear_gradient(180., linear_color_stop(lighter(hover, 0.05), 0.), linear_color_stop(hover, 1.))))
            .active(move |s| s.bg(pressed))
            .child(label)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| on(this, cx)))
    }

    fn text_button(&self, id: &'static str, label: &'static str, t: &Theme, cx: &mut Context<Self>, on: impl Fn(&mut Reader, &mut Context<Reader>) + 'static) -> Stateful<Div> {
        let narrow = self.clean && self.win.0 < 338.0;
        self.ghost(id, t, 72.0, 32.0, true, false, String::new(), |c| div().px(px(if narrow { 4.0 } else { 12.0 })).text_size(px(13.0)).text_color(c).child(label).into_any_element(), cx, move |this, _, cx| on(this, cx))
            .when(narrow, |b| b.min_w_0().h_auto().min_h(px(32.0)).text_center())
    }

    /// The update card, over the document.
    pub(super) fn update_overlay(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let u = self.update.as_ref()?;
        if self.ask_save.is_some() || self.print.is_some() {
            return None;
        }
        let scrim = match t.kind {
            theme::Kind::Light => 0.28,
            theme::Kind::Dark => 0.45,
            theme::Kind::Oled => 0.60,
        };
        let title = |text: String| {
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(icon("mark", 20.0, t.accent_fg))
                .child(div().when(self.clean && self.win.0 < 338.0, |d| d.flex_1().min_w_0()).font_family(DISPLAY_FONT).text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(text))
        };
        let line = |text: String| div().text_size(px(13.0)).line_height(px(20.0)).text_color(t.text2).child(text);
        let narrow = self.clean && self.win.0 < 338.0;
        let row = || div().mt(px(12.0)).flex().gap(px(8.0)).when(narrow, |r| r.flex_col()).when(!narrow, |r| r.items_center());
        let mut card = div()
            .id("update-card")
            .occlude()
            .track_focus(&self.update_focus)
            .w(px((self.win.0 - 32.0).min(440.0)))
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .rounded(px(8.0))
            .bg(t.pill)
            .border_1()
            .border_color(t.stroke2)
            .shadow(vec![BoxShadow { color: t.shadow2, offset: point(px(0.), px(8.)), blur_radius: px(24.), spread_radius: px(0.) }]);
        let current = update::current();
        match &u.state {
            UpdateState::Checking => {
                card = card
                    .child(title("Checking for updates…".into()))
                    .child(line("Asking GitHub for the latest version.".into()))
                    .child(row().justify_end().child(self.text_button("upd-cancel", "Cancel", t, cx, |r, cx| r.close_update(cx))));
            }
            UpdateState::UpToDate => {
                card = card
                    .child(title("Skyleaf is up to date".into()))
                    .child(line(format!("You have the latest version, {current}.")))
                    .child(row().justify_end().child(self.card_button("upd-ok", "OK".into(), t, cx, |r, cx| r.close_update(cx))));
            }
            UpdateState::Failed { text } => {
                card = card
                    .child(title("Couldn't update".into()))
                    .child(div().text_size(px(13.0)).line_height(px(20.0)).text_color(t.err).child(text.clone()))
                    .child(
                        row()
                            .justify_between()
                            .child(self.text_button("upd-page", "Open download page", t, cx, |r, cx| {
                                cx.open_url(update::PAGE);
                                r.close_update(cx);
                            }))
                            .child(self.card_button("upd-ok", "OK".into(), t, cx, |r, cx| r.close_update(cx))),
                    );
            }
            UpdateState::Available { rel, auto, can_install } => {
                let can_install = *can_install;
                let notes = rel.notes.trim();
                card = card
                    .child(title(format!("Skyleaf {} is here", rel.version)))
                    .child(line(if can_install {
                        format!("You have {current}. Installing takes a moment; Skyleaf then starts again with your files open.")
                    } else {
                        format!("You have {current}. Skyleaf can't write to its folder, so the download page opens instead.")
                    }))
                    .when(!notes.is_empty(), |c| {
                        c.child(
                            div()
                                .id("upd-notes")
                                .mt(px(4.0))
                                .max_h(px(200.0))
                                .overflow_y_scroll()
                                .p(px(12.0))
                                .rounded(px(6.0))
                                .bg(t.hover)
                                .text_size(px(12.0))
                                .line_height(px(18.0))
                                .text_color(t.text2)
                                .children(notes.lines().map(|l| div().min_h(px(8.0)).child(l.to_string()))),
                        )
                    })
                    .child(
                        row()
                            .justify_between()
                            .child(if *auto {
                                self.text_button("upd-skip", "Skip this version", t, cx, |r, cx| r.skip_update(cx)).into_any_element()
                            } else {
                                div().into_any_element()
                            })
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.0))
                                    .when(narrow, |r| r.flex_col())
                                    .child(self.text_button("upd-later", "Later", t, cx, |r, cx| r.close_update(cx)))
                                    .child(self.card_button(
                                        "upd-install",
                                        if can_install { "Install and restart".into() } else { "Open download page".into() },
                                        t,
                                        cx,
                                        |r, cx| r.install_update(cx),
                                    )),
                            ),
                    );
            }
            UpdateState::Downloading { rel, done, total } => {
                let f = if *total > 0 { (*done as f32 / *total as f32).clamp(0.0, 1.0) } else { 0.0 };
                let what = if *total > 0 { format!("{} of {} MB", mb(*done), mb(*total)) } else { format!("{} MB", mb(*done)) };
                card = card
                    .child(title(format!("Downloading Skyleaf {}…", rel.version)))
                    .child(line(what))
                    .child(
                        div()
                            .mt(px(4.0))
                            .h(px(6.0))
                            .rounded(px(3.0))
                            .bg(t.hover)
                            .child(div().h_full().rounded(px(3.0)).bg(t.accent_fg).w(gpui::relative(f))),
                    )
                    .child(row().justify_end().child(self.text_button("upd-cancel", "Cancel", t, cx, |r, cx| r.close_update(cx))));
            }
            UpdateState::Installed => {
                card = card
                    .child(title("The update is installed".into()))
                    .child(line("Close Skyleaf and open it again to use the new version.".into()))
                    .child(row().justify_end().child(self.card_button("upd-ok", "OK".into(), t, cx, |r, cx| r.close_update(cx))));
            }
            UpdateState::Restarting => {
                card = card.child(title("Starting the new version…".into())).child(line("Skyleaf closes and opens again in a moment.".into()));
            }
        }
        Some(
            div()
                .id("update-overlay")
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
                .child(self.fit_clean_card("update-scroll", self.win.0, card))
                .into_any_element(),
        )
    }
}
