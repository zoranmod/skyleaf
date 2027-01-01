//! New versions: a check once a day (and from the More menu), the card that offers the update,
//! and installing it (see crate::update for the work itself).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::*;
use crate::update::{self, Release};

/// How often the daily check looks whether a day has passed.
const TICK: Duration = Duration::from_secs(60 * 60);
const DAY: u64 = 24 * 60 * 60;

/// The new version is in place: every window of this Skyleaf still runs the old one.
static INSTALLED: AtomicBool = AtomicBool::new(false);
/// When a daily check last began, in any window (seconds since 1970).
static ASKED: AtomicU64 = AtomicU64::new(0);

pub(super) enum UpdateState {
    Checking,
    UpToDate,
    /// Found; `auto` when the daily check found it (it may then be skipped).
    Available { rel: Release, auto: bool, can_install: bool },
    /// `installing`: downloaded and checked, the files being swapped (no Cancel then).
    Downloading { rel: Release, done: u64, total: u64, installing: bool },
    Failed { text: String },
    /// Installed: Skyleaf is closing to start the new version.
    Restarting,
    /// Installed earlier in this run; it starts next time.
    Installed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice { Skip, Close, Install, Page }

pub(super) struct UpdateCard {
    key: Option<Choice>,
    scroll: gpui::ScrollHandle,
    pub(super) state: UpdateState,
    /// Bumped when the card closes or starts anew: answers for an older one are dropped.
    seq: u64,
    cancel: Arc<AtomicBool>,
}

impl UpdateCard {
    fn new(state: UpdateState, seq: u64) -> Self {
        Self { state, seq, cancel: Arc::new(AtomicBool::new(false)), key: None, scroll: gpui::ScrollHandle::new() }
    }

    fn actions(&self) -> &'static [Choice] {
        use Choice::{Close, Install, Page, Skip};
        match &self.state {
            UpdateState::Checking | UpdateState::UpToDate | UpdateState::Installed
                | UpdateState::Downloading { installing: false, .. } => &[Close],
            UpdateState::Available { auto: true, .. } => &[Skip, Close, Install],
            UpdateState::Available { auto: false, .. } => &[Close, Install],
            UpdateState::Failed { .. } => &[Page, Close],
            UpdateState::Downloading { installing: true, .. } | UpdateState::Restarting => &[],
        }
    }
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
                    // (one window asks, for all of them)
                    let asked = now().saturating_sub(ASKED.load(Ordering::Relaxed)) < TICK.as_secs();
                    if r.settings.updates && due && !asked && r.update.is_none() {
                        ASKED.store(now(), Ordering::Relaxed);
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
        if INSTALLED.load(Ordering::Relaxed) {
            if !auto {
                self.update = Some(UpdateCard::new(UpdateState::Installed, seq));
                self.focus_update = true;
                cx.notify();
            }
            return;
        }
        if !auto {
            self.update = Some(UpdateCard::new(UpdateState::Checking, seq));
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
        if seq != self.update_seq || (auto && (!self.settings.updates || self.ask_save.is_some()
            || self.print.is_some() || self.printing || self.asking || self.t.password.is_some()
            || self.recycle_prompt.is_some() || self.note.is_some())) {
            return; // (the card was closed, or another check started)
        }
        if answer.is_ok() || !auto {
            self.settings.update_checked = now();
            self.save_settings(cx);
        }
        let card = |state| Some(UpdateCard::new(state, seq));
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

    /// Closing is disabled after the installer has permission to replace files.
    pub(super) fn update_closable(&self) -> bool {
        !self.installing_update
            && self.update.as_ref().is_some_and(|u| !matches!(u.state, UpdateState::Restarting | UpdateState::Downloading { installing: true, .. }))
    }

    /// The update's files are being swapped right now (the window waits for that).
    pub(super) fn update_installing(&self) -> bool {
        self.installing_update
    }

    pub(super) fn close_update(&mut self, cx: &mut Context<Self>) {
        if !self.update_closable() { return; }
        self.focus_update = false;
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
            self.save_settings(cx);
        }
        self.close_update(cx);
    }

    /// Downloads, checks and installs the version on the card, then restarts Skyleaf.
    fn install_update(&mut self, cx: &mut Context<Self>) {
        let Some(UpdateCard { state: UpdateState::Available { rel, can_install, .. }, seq, cancel, .. }) = &self.update else { return };
        let (rel, seq, cancel) = (rel.clone(), *seq, cancel.clone());
        let Some(dir) = can_install.then(update::app_dir).flatten() else {
            // (a folder Skyleaf may not write to: the release page instead)
            cx.open_url(&rel.page);
            self.close_update(cx);
            return;
        };
        let Some(card) = &mut self.update else { return };
        card.key = None;
        card.state = UpdateState::Downloading { rel: rel.clone(), done: 0, total: 0, installing: false };
        cx.notify();
        enum Step {
            Progress(u64, u64),
            /// Downloaded and checked: the files are swapped now.
            Installing(flume::Sender<()>),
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
                // The swap cannot begin until the live window has actually
                // disabled Cancel and close. A queued notification alone can
                // lose a race with the user closing either the card or window.
                let (ready, ack) = flume::bounded(1);
                if tx.send(Step::Installing(ready)).is_err() || ack.recv().is_err() {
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
                            // A closed card drops the acknowledgement sender.
                            return false;
                        };
                        match step {
                            Step::Progress(d, t) => {
                                if let UpdateState::Downloading { done, total, .. } = &mut u.state {
                                    (*done, *total) = (d, t);
                                }
                                cx.notify();
                                true
                            }
                            Step::Installing(ready) => {
                                u.key = None;
                                let UpdateState::Downloading { installing, .. } = &mut u.state else { return false };
                                *installing = true;
                                r.installing_update = true;
                                if ready.send(()).is_err() {
                                    r.installing_update = false;
                                    u.state = UpdateState::Failed { text: "The installer stopped. Please try again.".into() };
                                }
                                cx.notify();
                                r.installing_update
                            }
                            Step::Done(Ok(())) => {
                                u.key = None;
                                r.installing_update = false;
                                INSTALLED.store(true, Ordering::Relaxed);
                                // (notes have a process of their own: it saves them and starts again)
                                crate::ipc::notify_update();
                                // (other windows are left as they are: they may hold unsaved work)
                                if r.printing || r.ask_save.is_some() || super::other_windows(cx) {
                                    u.state = UpdateState::Installed;
                                    cx.notify();
                                    return false;
                                }
                                u.state = UpdateState::Restarting;
                                r.restart_after_close = true;
                                r.restart_paths = r.open_paths();
                                r.close_window_pending = true;
                                cx.notify();
                                false
                            }
                            Step::Done(Err(text)) => {
                                u.key = None;
                                r.installing_update = false;
                                u.state = UpdateState::Failed { text };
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
            .or_else(|| t.photo.as_ref().map(|p| p.path.clone()))
            .or_else(|| t.password.as_ref().map(|p| p.path.clone()));
        (0..self.tabs.len()).filter_map(|i| if i == self.cur { path(&self.t) } else { path(&self.tabs[i]) }).collect()
    }

    /// Spawn before allowing the current window to close. Windows can refuse
    /// the launch, for example when the combined paths exceed its command line.
    pub(super) fn restart_if_updated(&mut self, cx: &mut Context<Self>) -> bool {
        if !std::mem::take(&mut self.restart_after_close) { return true; }
        // (a window opened meanwhile keeps this Skyleaf running: the new version starts next time)
        if super::other_windows(cx) {
            self.restart_paths.clear();
            return true;
        }
        let mut paths = std::mem::take(&mut self.restart_paths);
        if paths.is_empty() {
            paths = self.open_paths();
        }
        // Keep forwarded files in the queue until Windows accepts the restart.
        paths.extend(self.pending_opens.iter().cloned());
        if update::restart(&paths) { return true; }
        self.update = None;
        self.focus_update = false;
        self.focus_doc = true;
        self.show_error("The update is installed, but Skyleaf couldn't restart. Close and reopen it to use the new version.".into(), cx);
        false
    }

    /// Closing was cancelled (a form's changes kept): the update waits for the next start.
    pub(super) fn restart_cancelled(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.restart_after_close) {
            self.restart_paths.clear();
            self.update = None;
            self.focus_update = false;
            self.focus_doc = self.ask_save.is_none();
            self.show_toast("The update is installed: the new version starts next time".into(), cx);
        }
    }

    fn choose_update(&mut self, action: Choice, cx: &mut Context<Self>) {
        if self.update.as_ref().is_none_or(|u| !u.actions().contains(&action)) { return; }
        match action {
            Choice::Close => self.close_update(cx),
            Choice::Skip => self.skip_update(cx),
            Choice::Install => self.install_update(cx),
            Choice::Page => {
                cx.open_url(update::PAGE);
                self.close_update(cx);
            }
        }
    }

    fn update_key(&mut self, ev: &gpui::KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(u) = &mut self.update else { return };
        // A card may arrive while the reader is typing. Installation and
        // navigation to a website always need an explicit choice.
        let enter = matches!(u.state, UpdateState::Installed | UpdateState::UpToDate | UpdateState::Failed { .. })
            .then_some(Choice::Close);
        match card::button_key(ev, u.actions(), u.key, enter) {
            Some(card::ButtonKey::Focus(key)) => {
                u.key = Some(key);
                u.scroll.scroll_to_bottom();
                cx.notify();
            }
            Some(card::ButtonKey::Press(action)) => self.choose_update(action, cx),
            None => return,
        }
        cx.stop_propagation();
    }

    fn update_button(&self, d: Stateful<Div>, action: Choice, t: &Theme) -> Stateful<Div> {
        super::key_ring(d, self.update.as_ref().and_then(|u| u.key) == Some(action),
                        crate::theme::tokens::radius::CONTROL, t)
    }

    fn card_button(&self, id: &'static str, label: &'static str, t: &Theme, cx: &mut Context<Self>, action: Choice) -> Stateful<Div> {
        let d = div()
            .id(id)
            .h(px(32.0))
            .min_w(px(88.0))
            .px(px(16.0))
            .when(self.win.0 < 400.0, |b| b.min_w_0().h_auto().min_h(px(32.0)).px(px(4.0)).text_center())
            .flex()
            .items_center()
            .justify_center();
        let button = super::primary_look(d, t)
            .child(label)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.choose_update(action, cx)));
        self.update_button(button, action, t)
    }

    fn text_button(&self, id: &'static str, label: &'static str, t: &Theme, cx: &mut Context<Self>, action: Choice) -> Stateful<Div> {
        let narrow = self.win.0 < 400.0;
        let button = self.ghost(id, t, 72.0, 32.0, true, false, String::new(), |c| div().px(px(if narrow { 4.0 } else { 12.0 })).text_size(px(13.0)).text_color(c).child(label).into_any_element(), cx, move |this, _, cx| this.choose_update(action, cx))
            .when(narrow, |b| b.min_w_0().h_auto().min_h(px(32.0)).text_center());
        self.update_button(button, action, t)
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
                .child(super::logo(20.0))
                .child(div().when(self.win.0 < 400.0, |d| d.flex_1().min_w_0()).font_family(DISPLAY_FONT).text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(text))
        };
        let line = |text: String| div().text_size(px(13.0)).line_height(px(20.0)).text_color(t.text2).child(text);
        let narrow = self.win.0 < 400.0;
        let row = || div().mt(px(12.0)).flex().gap(px(8.0)).when(narrow, |r| r.flex_col()).when(!narrow, |r| r.items_center());
        let mut card = div()
            .id("update-card")
            .occlude()
            .track_focus(&self.update_focus)
            .on_key_down(cx.listener(Self::update_key))
            .w(px((self.win.0 - 32.0).min(440.0)))
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .rounded(px(crate::theme::tokens::radius::WINDOW))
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
                    .child(row().justify_end().child(self.text_button("upd-cancel", "Cancel", t, cx, Choice::Close)));
            }
            UpdateState::UpToDate => {
                card = card
                    .child(title("Skyleaf is up to date".into()))
                    .child(line(format!("You have the latest version, {current}.")))
                    .child(row().justify_end().child(self.card_button("upd-ok", "OK", t, cx, Choice::Close)));
            }
            UpdateState::Failed { text } => {
                card = card
                    .child(title("Couldn't update".into()))
                    .child(super::error_line(t, text.clone(), 13.0))
                    .child(
                        row()
                            .justify_between()
                            .child(self.text_button("upd-page", "Open download page", t, cx, Choice::Page))
                            .child(self.card_button("upd-ok", "OK", t, cx, Choice::Close)),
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
                                .rounded(px(crate::theme::tokens::radius::CONTROL))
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
                                self.text_button("upd-skip", "Skip this version", t, cx, Choice::Skip).into_any_element()
                            } else {
                                div().into_any_element()
                            })
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.0))
                                    .when(narrow, |r| r.flex_col())
                                    .child(self.text_button("upd-later", "Later", t, cx, Choice::Close))
                                    .child(self.card_button(
                                        "upd-install",
                                        if can_install { "Install and restart" } else { "Open download page" },
                                        t,
                                        cx,
                                        Choice::Install,
                                    )),
                            ),
                    );
            }
            UpdateState::Downloading { rel, done, total, installing } => {
                let f = if *installing { 1.0 } else if *total > 0 { (*done as f32 / *total as f32).clamp(0.0, 1.0) } else { 0.0 };
                let what = if *installing {
                    "Replacing Skyleaf's files. It restarts by itself.".to_string()
                } else if *total > 0 {
                    format!("{} of {} MB", mb(*done), mb(*total))
                } else {
                    format!("{} MB", mb(*done))
                };
                let installing = *installing;
                card = card
                    .child(title(format!("{} Skyleaf {}…", if installing { "Installing" } else { "Downloading" }, rel.version)))
                    .child(line(what))
                    .child(
                        div()
                            // (Sky's progress: a 4 px track with a `lit` chunk)
                            .mt(px(4.0))
                            .h(px(crate::theme::tokens::size::PROGRESS_HEIGHT))
                            .rounded(px(crate::theme::tokens::radius::PROGRESS))
                            .bg(t.hover)
                            .child(div().h_full().rounded(px(crate::theme::tokens::radius::PROGRESS)).bg(t.lit).w(gpui::relative(f))),
                    )
                    .when(!installing, |c| c.child(row().justify_end().child(self.text_button("upd-cancel", "Cancel", t, cx, Choice::Close))));
            }
            UpdateState::Installed => {
                card = card
                    .child(title("The update is installed".into()))
                    .child(line("Close all Skyleaf windows and open it again to use the new version.".into()))
                    .child(row().justify_end().child(self.card_button("upd-ok", "OK", t, cx, Choice::Close)));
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
                .child(self.scroll_card("update-scroll", self.win.0, 440.0, Some(&u.scroll), card))
                .into_any_element(),
        )
    }
}
