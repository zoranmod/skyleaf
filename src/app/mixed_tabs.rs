//! Keep the real reader, its PDFium thread and every GPUI feature intact.
//! Only the tab strip, activation and the final close vote span processes.
use super::*;
use crate::mixed::{self, Event, Key, Link, Message, Phase, Pick};
use std::sync::atomic::{AtomicUsize, Ordering};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::ShowWindow};

pub(super) fn token() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub(super) struct Pair {
    pub(super) link: Link,
    pub reviewing: bool,
    pub discard: Vec<usize>,
    pub awaiting: Option<u64>,
    show: Option<(mixed::Frame, Instant)>,
    pub arriving: bool,
    pub reveal: Option<Instant>,
    pub steps: std::collections::VecDeque<bool>,
    pub row: Option<Option<[i32; 2]>>,
}

pub fn paired_reader(cx: &mut App, worker: Worker, settings: Settings) {
    let Ok((link, rx)) = mixed::inherited(None) else {
        cx.quit();
        return;
    };
    let Some(win) = instances::create(
        cx,
        worker,
        None,
        None,
        settings,
        None,
        instances::Host::Paired,
    ) else {
        cx.quit();
        return;
    };
    let _ = win.update(cx, |r, w, cx| {
        r.hwnd = backdrop::hwnd(w).map_or(0, |h| h.0 as isize);
        r.pair = Some(Pair::new(link));
        cx.notify();
    });
    listen(win, rx, cx);
}
impl Pair {
    fn new(link: Link) -> Box<Self> {
        Box::new(Self {
            link,
            reviewing: false,
            discard: vec![],
            awaiting: None,
            show: None,
            arriving: false,
            reveal: None,
            steps: Default::default(),
            row: None,
        })
    }
}
fn listen(win: gpui::WindowHandle<Reader>, rx: flume::Receiver<Event>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while let Ok(mut event) = rx.recv_async().await {
            // Heartbeats must still go through the foreground executor
            // (a blocked UI is a lost partner), but never enter a mutable
            // window update just to test liveness.
            if matches!(event, Event::Input(Message::Ping)) {
                let alive = cx.update(|cx| {
                    win.read(cx)
                        .ok()
                        .and_then(|r| r.pair.as_ref())
                        .is_some_and(|p| p.link.send(Message::Pong))
                });
                if alive.is_err() {
                    break;
                }
                continue;
            }
            let mut warm = None;
            let mut placed = true;
            if let Event::Input(Message::Offer(id, f, _, _)) = &mut event {
                let id = *id;
                let target = win.update(cx, |r, _, _| {
                    let p = r.pair.as_mut()?;
                    if p.link.turn.phase != Phase::Away || p.link.turn.id.checked_add(1) != Some(id)
                    {
                        return None;
                    }
                    p.link.prepare_frame(HWND(r.hwnd as *mut _), f);
                    Some(r.hwnd)
                });
                let Ok(Some(raw)) = target else { continue };
                warm = Some(id);
                let f = f.clone();
                // GPUI may drop a reentrant WM_SIZE in a window update.
                placed = cx
                    .background_executor()
                    .spawn(async move { f.place(HWND(raw as *mut _)) })
                    .await;
            }
            if win
                .update(cx, |r, w, cx| r.receive(event, placed, w, cx))
                .is_err()
            {
                break;
            }
            if let Some(turn) = warm {
                // Windows does not invalidate a hidden top level on its own.
                // Drive the regular GPUI frame path without revealing a blank
                // swap chain. Stop as soon as the live window is shown.
                cx.spawn(async move |cx| {
                    for _ in 0..80 {
                        let posted = win.update(cx, |r, _, _| {
                            use windows::Win32::UI::WindowsAndMessaging::*;
                            let h = HWND(r.hwnd as *mut _);
                            r.pair.as_ref().is_some_and(|p| {
                                p.link.turn.id == turn && p.link.turn.phase == Phase::Here
                            }) && unsafe {
                                (!IsWindowVisible(h).as_bool() || mixed::parked(h))
                                    && PostMessageW(
                                        Some(h),
                                        WM_PAINT,
                                        Default::default(),
                                        Default::default(),
                                    )
                                    .is_ok()
                            }
                        });
                        if !matches!(posted, Ok(true)) {
                            break;
                        }
                        cx.background_executor()
                            .timer(Duration::from_millis(16))
                            .await;
                    }
                })
                .detach();
            }
        }
    })
    .detach();
}

impl Reader {
    fn connect_notes(&mut self, cx: &mut Context<Self>) -> bool {
        if self.pair.is_some() {
            return true;
        }
        let Ok((link, rx)) = mixed::spawn("--paired-notes", None) else {
            self.show_toast("Couldn’t open Notes.".into(), cx);
            return false;
        };
        self.pair = Some(Pair::new(link));
        listen(self.sheet, rx, cx);
        true
    }
    fn at_token(&self, id: usize) -> Option<usize> {
        (0..self.tabs.len()).find(|&i| self.slot(i).token == id)
    }
    pub(super) fn slot(&self, i: usize) -> &TabState {
        if i == self.cur {
            &self.t
        } else {
            &self.tabs[i]
        }
    }
    fn empty_reader(&self) -> bool {
        self.tabs.len() == 1
            && self.t.doc.is_none()
            && self.t.photo.is_none()
            && self.t.opening.is_none()
            && self.t.error.is_none()
            && self.t.password.is_none()
            && !self.t.dirty
    }
    pub(super) fn mixed_titles(&mut self) -> Option<(Vec<String>, usize)> {
        self.pair.as_ref()?;
        let empty = self.empty_reader();
        let tabs = (0..self.tabs.len())
            .filter(|_| !empty)
            .map(|i| {
                let t = self.slot(i);
                let title = Self::tab_name(t);
                (
                    Key::Page(t.token),
                    if t.dirty {
                        format!("• {title}")
                    } else {
                        title
                    },
                )
            })
            .collect();
        let order = &mut self.pair.as_mut()?.link.order;
        let i = order.sync(false, Key::Page(self.t.token), tabs);
        Some((order.names(), i))
    }
    // Send one batch. A second offer made before the first acknowledgement
    // is deliberately ignored, so sending one offer per file loses drops.
    pub(super) fn mixed_drop(&mut self, files: &[PathBuf], cx: &mut Context<Self>) -> bool {
        if files.len() < 2 || !files.iter().any(|p| crate::notes::is_text(p)) {
            return false;
        }
        if self.modal_open() || self.asking {
            self.pending_opens.extend_from_slice(files);
            return true;
        }
        if !self.connect_notes(cx) {
            return true;
        }
        let start = self.mixed_titles().map_or(0, |(names, _)| names.len());
        let order: Vec<_> = files.iter().map(|p| crate::notes::is_text(p)).collect();
        let mut text = Vec::new();
        for (path, &note) in files.iter().zip(&order) {
            if note {
                text.push(path.clone());
            } else {
                self.open_tab(path.clone(), cx);
            }
        }
        if !text.is_empty() {
            self.offer(Pick::Drop(text, start, order), cx);
        }
        true
    }
    pub(super) fn offer(&mut self, what: Pick, cx: &mut Context<Self>) {
        if self.modal_open() || self.asking || self.print_only || !self.connect_notes(cx) {
            return;
        }
        self.form_leave(cx);
        self.mixed_titles();
        let Some(p) = &mut self.pair else { return };
        if p.link.turn.phase != Phase::Here {
            return;
        }
        let host = HWND(self.hwnd as *mut _);
        let marker = self.chrome.rails.as_ref().and_then(|r| r.departure());
        if !p.link.offer(host, self.chrome.glass, marker, what) {
            self.show_toast("Notes unavailable.".into(), cx);
        }
    }
    fn pick(&mut self, key: Key, close: bool, cx: &mut Context<Self>) {
        if let Key::Page(id) = key {
            if let Some(i) = self.at_token(id) {
                if close {
                    self.request_close_tab(i, cx)
                } else {
                    self.switch_to(i, cx)
                }
            }
        } else {
            self.offer(
                if close {
                    Pick::Close(key)
                } else {
                    Pick::Select(key)
                },
                cx,
            );
        }
    }
    pub(super) fn mixed_step(&mut self, back: bool, cx: &mut Context<Self>) -> bool {
        if let Some(p) = &mut self.pair {
            if p.arriving {
                if p.steps.len() < 64 {
                    p.steps.push_back(back);
                }
                return true;
            }
            if p.link.forward_step(back) {
                return true;
            }
        }
        let Some((_, i)) = self.mixed_titles() else {
            return false;
        };
        let Some(key) = self.pair.as_ref().and_then(|p| p.link.order.next(i, back)) else {
            return false;
        };
        self.pick(key, false, cx);
        true
    }
    pub(super) fn mixed_command(
        &mut self,
        c: &crate::one_app::Command,
        cx: &mut Context<Self>,
    ) -> bool {
        use crate::one_app::Command::*;
        let Some(p) = &mut self.pair else {
            return false;
        };
        if p.link.turn.phase != Phase::Here {
            return true;
        }
        match *c {
            Tab(i) | CloseTab(i) => {
                if let Some(key) = p.link.order.get(i) {
                    self.pick(key, matches!(c, CloseTab(_)), cx);
                }
            }
            MoveTab {
                from,
                owner,
                to,
                x,
                y,
            } => {
                if owner == self.hwnd {
                    p.link.order.move_to(from, to);
                    cx.notify();
                } else if let Some(key) = p.link.order.get(from) {
                    match key {
                        Key::Page(id) => {
                            if let Some(i) = self.at_token(id) {
                                self.move_tab(i, owner, to, (x, y), cx)
                            }
                        }
                        Key::Text(_) => {
                            if !p
                                .link
                                .send(Message::Export(p.link.turn.id, key, owner, (x, y)))
                            {
                                self.move_failed(cx)
                            }
                        }
                    }
                }
            }
            _ => return false,
        }
        true
    }
    fn import(
        &mut self,
        paths: Vec<PathBuf>,
        start: usize,
        order: Vec<bool>,
        cx: &mut Context<Self>,
    ) {
        for path in paths
            .into_iter()
            .filter(|p| !crate::notes::is_text(p) && p.is_absolute())
        {
            self.open_tab(path, cx);
        }
        self.mixed_titles();
        if !order.is_empty()
            && let Some(pair) = self.pair.as_mut()
        {
            pair.link.order.arrange(start, &order);
        }
    }
    fn receive(&mut self, event: Event, placed: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &mut self.pair else { return };
        let h = HWND(self.hwnd as *mut _);
        match event {
            Event::Delivered(id) if p.awaiting == Some(id) && p.link.turn.phase == Phase::Away => {
                w.remove_window();
                return;
            }
            Event::Lost => {
                let hidden = p.link.turn.phase != Phase::Here;
                if p.reviewing && self.ask_save.is_none() {
                    self.close_window_pending = false;
                    self.focus_doc = true;
                }
                self.pair = None;
                if hidden
                    && self.empty_reader()
                    && !self.printing
                    && !self.modal_open()
                    && self.pending_opens.is_empty()
                    && !self.asking
                    && !self.update_installing()
                {
                    w.remove_window();
                    return;
                }
                if hidden {
                    unsafe {
                        let _ = ShowWindow(
                            h,
                            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNOACTIVATE,
                        );
                    }
                }
                self.show_toast(
                    "Notes unavailable. Your documents are still open.".into(),
                    cx,
                );
            }
            Event::Input(Message::Removed(key @ Key::Text(_))) => {
                p.link.order.forget(key);
            }
            Event::Input(Message::MoveFailed) => {
                self.show_toast("This tab couldn’t move. Check the saved file.".into(), cx)
            }
            Event::Input(Message::Export(id, Key::Page(token), owner, point)) => {
                if p.link.turn.id == id
                    && p.link.turn.phase == Phase::Away
                    && let Some(i) = self.at_token(token)
                {
                    self.move_tab(i, owner, usize::MAX, point, cx);
                } else {
                    self.move_failed(cx);
                }
            }
            Event::Input(Message::Resume(id, key))
                if p.link.turn.id == id && p.link.turn.phase == Phase::Here =>
            {
                tray::restore(self.hwnd);
                unsafe {
                    use windows::Win32::UI::WindowsAndMessaging::*;
                    if IsIconic(h).as_bool() {
                        let _ = ShowWindow(h, SW_RESTORE);
                    }
                }
                self.offer(Pick::Select(key), cx);
            }
            Event::Input(Message::Step(id, back)) if p.link.turn.accepts_step(id) => {
                self.mixed_step(back, cx);
            }
            Event::Input(Message::Shown(id, order, peer)) => {
                if p.link.turn.ack(id, true) {
                    p.link.order = order;
                    mixed::park(h, peer);
                    p.link.send(Message::Parked(id));
                }
            }
            Event::Input(Message::Refused(id)) => {
                if p.link.turn.ack(id, false) {
                    p.reset_close();
                }
            }
            Event::Input(Message::Cancel(id)) => {
                if p.awaiting == Some(id) {
                    p.reset_close();
                }
            }
            Event::Input(Message::Commit(id)) => {
                if p.awaiting != Some(id) || p.link.turn.phase != Phase::Away {
                    return;
                }
                if !self.printing
                    && !self.modal_open()
                    && !self.asking
                    && self.pending_opens.is_empty()
                    && !(0..self.tabs.len())
                        .any(|i| self.tab_has_pending_writes(i) || self.unapproved(i))
                {
                    self.save_places();
                    if let Some(p) = &self.pair {
                        p.link.send(Message::Confirmed(id));
                    }
                } else if let Some(p) = self.pair.as_mut() {
                    p.link.send(Message::Cancel(id));
                    p.reset_close();
                }
            }
            Event::Input(Message::Offer(id, f, order, pick)) => {
                if !p.link.turn.accept(id) {
                    return;
                }
                if !placed || self.printing && matches!(pick, Pick::Review) {
                    p.link.turn.phase = Phase::Away;
                    p.link.send(Message::Refused(id));
                    return;
                }
                p.reset_close();
                p.link.order = order;
                p.show = Some((f.clone(), Instant::now()));
                p.row = Some(f.row);
                p.arriving = true;
                p.reveal = None;
                self.pinned = f.pin;
                self.chrome.glass = f.glass.clamp(10, 100);
                self.focus_doc = true;
                self.chrome.fade = Default::default();
                match pick {
                    Pick::Start(paths, order) => self.import(paths, 0, order, cx),
                    Pick::Drop(paths, start, order) => self.import(paths, start, order, cx),
                    Pick::Open(paths) => self.import(paths, 0, vec![], cx),
                    Pick::Import(t) => self.receive_tab(*t, cx),
                    Pick::Select(key) => self.pick(key, false, cx),
                    Pick::Close(key) => self.pick(key, true, cx),
                    Pick::Review => {
                        if let Some(s) = &mut self.pair {
                            s.reviewing = true
                        }
                    }
                    _ => {}
                }
                self.mixed_titles();
                self.chrome.fade = Default::default();
            }
            _ => return,
        }
        cx.notify();
    }
    // A hidden GPUI window is prepared before the previous host steps aside.
    pub(super) fn mixed_present(&mut self, pending: bool, w: &mut Window) {
        let Some(p) = self.pair.as_mut() else { return };
        let Some((_, start)) = &p.show else { return };
        if pending && start.elapsed() < Duration::from_millis(800) {
            w.request_animation_frame();
            return;
        }
        let Some((f, _)) = p.show.take() else { return };
        let id = p.link.turn.id;
        let raw = self.hwnd;
        w.on_next_frame(move |_, cx| {
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .spawn(async move {
                        f.show(HWND(raw as *mut _));
                    })
                    .await;
                // A background ShowWindow cannot set the GPUI thread's
                // keyboard focus. Do this outside a borrowed Window.
                let h = HWND(raw as *mut _);
                unsafe {
                    use windows::Win32::UI::Input::KeyboardAndMouse::{SetActiveWindow, SetFocus};
                    let _ = SetActiveWindow(h);
                    let _ = SetFocus(Some(h));
                }
                let _ = cx.update(|cx| {
                    for win in instances::readers(cx) {
                        let _ = win.update(cx, |r, _, cx| {
                            if r.hwnd == raw
                                && let Some(pair) = &mut r.pair
                                && pair.link.turn.id == id
                            {
                                pair.link
                                    .send(Message::Shown(id, pair.link.order.clone(), raw));
                                if pair.reviewing {
                                    r.close_window_pending = true;
                                }
                                pair.arriving = false;
                                if !pair.reviewing && crate::one_app::motion_enabled() {
                                    pair.reveal = Some(Instant::now());
                                }
                                let steps = std::mem::take(&mut pair.steps);
                                for back in steps {
                                    r.mixed_step(back, cx);
                                }
                                cx.notify();
                            }
                        });
                    }
                });
            })
            .detach();
        });
        w.request_animation_frame();
    }
    pub(super) fn arrival(&mut self, ground: Hsla, w: &mut Window) -> Option<Div> {
        let p = self.pair.as_mut()?;
        if (!p.arriving && p.reveal.is_none()) || p.reviewing || !crate::one_app::motion_enabled() {
            return None;
        }
        let amount = if p.arriving {
            1.
        } else {
            let t =
                p.reveal?.elapsed().as_secs_f32() * 1000. / (crate::one_app::TAB_MS as f32 * 0.64);
            if t >= 1. {
                p.reveal = None;
                return None;
            }
            w.request_animation_frame();
            1. - t * t * (3. - 2. * t)
        };
        Some(div().absolute().inset_0().bg(with_alpha(ground, amount)))
    }
    pub(super) fn unapproved(&self, i: usize) -> bool {
        let tab = self.slot(i);
        tab.dirty
            && !self
                .pair
                .as_ref()
                .is_some_and(|p| p.reviewing && p.discard.contains(&tab.token))
    }
    pub(super) fn finish_review(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.pair {
            p.reviewing = true;
            p.awaiting = p.link.turn.id.checked_add(1);
        }
        self.offer(Pick::Finish, cx);
    }
}
impl Pair {
    pub fn reset_close(&mut self) {
        self.awaiting = None;
        self.discard.clear();
        self.reviewing = false;
    }
}
