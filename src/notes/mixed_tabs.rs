//! Notes remain in the native process. The companion has no route to read
//! an editor, its recovery document, selection, undo stack or draft heading.
use super::*;
use crate::mixed::{self, Event, Key, Link, Message, Phase, Pick};
use std::{
    collections::HashMap,
    os::windows::ffi::OsStringExt,
    time::{Duration, Instant},
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};

thread_local! {
    static START: RefCell<Option<Pick>>=const{RefCell::new(None)};
    static CHILD: Cell<bool>=const{Cell::new(false)};
    static OFFLINE: RefCell<HashMap<usize,mixed::Strip>>=RefCell::new(HashMap::new());
    static SESSIONS: RefCell<HashMap<usize,Session>>=RefCell::new(HashMap::new());
}
struct Session {
    link: Link,
    rx: flume::Receiver<Event>,
    last: Instant,
    preparing: bool,
    timer: usize,
    finish: Option<(u64, Vec<(usize, u64)>)>,
}
impl Drop for Session {
    fn drop(&mut self) {
        unsafe {
            let _ = KillTimer(None, self.timer);
        }
    }
}

pub fn mixed_start(files: Vec<PathBuf>) {
    let _com = crate::dialog::ComScope::new();
    let order = files.iter().map(|p| is_text(p)).collect();
    let (text, media): (Vec<_>, Vec<_>) = files.into_iter().partition(|p| is_text(p));
    START.set(Some(Pick::Start(media, order)));
    if let Err(reason) = run_loop(text, false, None) {
        error(None, &reason);
    }
    tray::shutdown();
}
pub fn paired_notes() {
    let _com = crate::dialog::ComScope::new();
    CHILD.set(true);
    if let Err(reason) = run_loop(vec![], false, None) {
        error(None, &reason);
    }
    tray::shutdown();
}
pub(super) fn accept_files(hwnd: HWND) {
    unsafe {
        DragAcceptFiles(hwnd, true);
    }
}
pub(super) fn child() -> bool {
    CHILD.take()
}
pub(super) fn prepare_child() -> Result<(), String> {
    // A hidden carrier has no document in the strip and must never be indexed.
    let n = build_note(None, 0)?;
    n.carrier.set(true);
    let session = connect(true).map_err(|_| "Couldn't connect to the reader.")?;
    SESSIONS.with_borrow_mut(|m| m.insert(n.group.get(), session));
    Ok(())
}
pub(super) fn start() {
    if let Some(Pick::Start(files, order)) = START.take()
        && let Some(note) = all().into_iter().find(|n| n.selected.get())
        && !files.is_empty()
    {
        note.offer(Pick::Start(files, order));
    }
}
fn current(group: usize) -> Option<Rc<Note>> {
    all()
        .into_iter()
        .find(|n| n.group.get() == group && n.selected.get())
}
pub(super) fn attached(n: &Note) -> bool {
    let g = n.group.get();
    SESSIONS.with_borrow(|m| m.contains_key(&g)) || OFFLINE.with_borrow(|m| m.contains_key(&g))
}
pub(super) fn preparing(n: &Note) -> bool {
    with(n.group.get(), |s| s.preparing) == Some(true)
}
pub(super) fn accepting(n: &Note) -> bool {
    !n.modal.get()
        && with(n.group.get(), |s| {
            s.link.turn.phase == Phase::Here && !s.preparing && s.finish.is_none()
        })
        .unwrap_or(true)
}
pub(super) fn parked(n: &Note) -> bool {
    with(n.group.get(), |s| s.link.turn.phase == Phase::Away) == Some(true)
}
pub(super) fn resume(n: &Note) -> bool {
    with(n.group.get(), |s| {
        if s.link.turn.phase != Phase::Away {
            return false;
        }
        s.link.foreground();
        s.link
            .send(Message::Resume(s.link.turn.id, Key::Text(n.token)));
        true
    }) == Some(true)
}
pub(super) fn removed(g: usize) {
    if !all().iter().any(|n| n.group.get() == g) {
        SESSIONS.with_borrow_mut(|m| m.remove(&g));
        OFFLINE.with_borrow_mut(|m| m.remove(&g));
    }
}
fn connect(child: bool) -> std::io::Result<Session> {
    let wake = Some(unsafe { windows::Win32::System::Threading::GetCurrentThreadId() });
    let (link, rx) = if child {
        mixed::inherited(wake)?
    } else {
        mixed::spawn("--paired-reader", wake)?
    };
    let timer = unsafe { SetTimer(None, 0, 1000, None) };
    if timer == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(Session {
        link,
        rx,
        timer,
        last: Instant::now(),
        preparing: false,
        finish: None,
    })
}
fn with<T>(group: usize, f: impl FnOnce(&mut Session) -> T) -> Option<T> {
    SESSIONS.with(|s| s.try_borrow_mut().ok()?.get_mut(&group).map(f))
}
fn disconnect(n: &Note) {
    let group = n.group.get();
    if let Some(mut session) = SESSIONS.with_borrow_mut(|m| m.remove(&group)) {
        if n.carrier.get() && n.members().len() == 1 {
            unsafe {
                let _ = DestroyWindow(n.hwnd.get());
            }
            return;
        }
        let away = session.link.turn.phase != Phase::Here;
        OFFLINE.with_borrow_mut(|m| m.insert(group, std::mem::take(&mut session.link.order)));
        drop(session);
        if away {
            n.show_note(false);
        }
        n.update_rails();
        n.say(chrome::Said::Reader);
    }
}
fn strip<T>(group: usize, f: impl FnOnce(&mut mixed::Strip, bool) -> T) -> Option<T> {
    SESSIONS.with(|s| {
        let mut state = s.try_borrow_mut().ok()?;
        if let Some(session) = state.get_mut(&group) {
            Some(f(&mut session.link.order, true))
        } else {
            OFFLINE.with(|v| {
                v.try_borrow_mut()
                    .ok()?
                    .get_mut(&group)
                    .map(|order| f(order, false))
            })
        }
    })
}

impl Note {
    // A first line is content, even when it doubles as a local title.
    fn public_tab(&self) -> (Key, String) {
        let name = self
            .path
            .borrow()
            .as_deref()
            .filter(|_| !self.draft_saved.get())
            .and_then(Path::file_name)
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("Note {}", self.untitled.max(1)));
        (Key::Text(self.token), name)
    }
    pub(super) fn mixed_titles(&self) -> Option<(Vec<String>, usize)> {
        if !attached(self) {
            return None;
        }
        let notes = self.members();
        strip(self.group.get(), |order, online| {
            let i = order.sync(
                true,
                Key::Text(self.token),
                notes
                    .iter()
                    .filter(|n| !n.carrier.get())
                    .map(|n| n.public_tab())
                    .collect(),
            );
            let mut names = order.names();
            for (j, title) in names.iter_mut().enumerate() {
                if let Some(Key::Text(id)) = order.get(j)
                    && let Some(n) = notes.iter().find(|n| n.token == id)
                {
                    *title = if n.dirty.get() {
                        format!("• {}", n.name())
                    } else {
                        n.name()
                    };
                }
                if !online && matches!(order.get(j), Some(Key::Page(_))) {
                    *title = format!("Unavailable · {title}");
                }
            }
            (names, i)
        })
    }
    fn offer(&self, pick: Pick) {
        if with(self.group.get(), |_| ()).is_none() {
            match connect(false) {
                Ok(s) => {
                    OFFLINE.with_borrow_mut(|m| m.remove(&self.group.get()));
                    SESSIONS.with_borrow_mut(|m| m.insert(self.group.get(), s));
                }
                Err(_) => {
                    self.say(chrome::Said::Reader);
                    return;
                }
            }
        }
        for n in self.members() {
            n.flush_note(false);
        }
        self.remember_tabs();
        self.mixed_titles();
        let row = self.rails().departure();
        let ok = with(self.group.get(), |s| {
            if s.finish.is_some() {
                return false;
            }
            if s.link.turn.phase != Phase::Here {
                return true;
            }
            s.link.offer(self.hwnd.get(), self.alpha.get(), row, pick)
        });
        if ok != Some(true) {
            self.say(chrome::Said::Reader);
        }
    }
    pub(super) fn mixed_open(&self, paths: Vec<PathBuf>) {
        if !paths.is_empty() {
            self.offer(Pick::Open(paths));
        }
    }
    pub(super) fn mixed_step(&self, back: bool) -> bool {
        if with(self.group.get(), |s| s.link.forward_step(back)) == Some(true) {
            return true;
        }
        let Some((_, i)) = self.mixed_titles() else {
            return false;
        };
        let Some(key) = strip(self.group.get(), |o, online| {
            if online { o.next(i, back) } else { None }
        })
        .flatten() else {
            return false;
        };
        self.pick(key, false);
        true
    }
    fn pick(&self, key: Key, close: bool) {
        match key {
            Key::Text(id) => {
                if let Some(n) = self.members().into_iter().find(|n| n.token == id) {
                    if close {
                        n.close_from(self)
                    } else {
                        n.activate_tab()
                    }
                }
            }
            Key::Page(_) if OFFLINE.with_borrow(|m| m.contains_key(&self.group.get())) => {
                if close {
                    strip(self.group.get(), |o, _| o.forget(key));
                    self.update_rails();
                } else {
                    self.say(chrome::Said::Reader);
                }
            }
            Key::Page(_) => self.offer(if close {
                Pick::Close(key)
            } else {
                Pick::Select(key)
            }),
        }
    }
    pub(super) fn mixed_command(&self, c: &crate::one_app::Command) -> bool {
        use crate::one_app::Command::*;
        if !attached(self) {
            return false;
        }
        let (pos, closing) = match *c {
            Tab(i) => (i, false),
            CloseTab(i) => (i, true),
            MoveTab {
                from,
                owner,
                to,
                x,
                y,
            } => {
                let Some(key) = strip(self.group.get(), |o, _| o.get(from)).flatten() else {
                    return false;
                };
                if owner == self.hwnd.get().0 as isize {
                    strip(self.group.get(), |o, _| o.move_to(from, to));
                    self.update_rails();
                } else if let Key::Text(id) = key
                    && let Some(tab) = self.members().iter().find(|n| n.token == id)
                {
                    self.send_tab(tab, owner, (x, y));
                } else if with(self.group.get(), |s| {
                    s.link
                        .send(Message::Export(s.link.turn.id, key, owner, (x, y)))
                }) != Some(true)
                {
                    self.move_failed();
                }
                return true;
            }
            _ => return false,
        };
        let Some(key) = strip(self.group.get(), |o, _| o.get(pos)).flatten() else {
            return false;
        };
        self.pick(key, closing);
        true
    }

    pub(super) fn has_media(&self) -> bool {
        strip(self.group.get(), |o, _| o.first_of(false).is_some()).unwrap_or(false)
    }
    pub(super) fn move_failed(&self) {
        if parked(self) {
            with(self.group.get(), |s| s.link.send(Message::MoveFailed));
        } else {
            self.say(chrome::Said::Move);
        }
    }
    pub(super) fn removed_text(&self, token: usize) {
        let key = Key::Text(token);
        strip(self.group.get(), |o, _| o.forget(key));
        with(self.group.get(), |s| s.link.send(Message::Removed(key)));
    }
    pub(super) fn receive_tab(&self, t: crate::ipc::moves::Ticket) {
        if !t.valid() {
            return t.refuse();
        }
        let h = self.hwnd.get().0 as isize;
        t.position(h);
        if t.text() {
            if !self.import_text(&t) {
                return t.refuse();
            }
            mixed::activate(h);
        } else {
            self.offer(Pick::Import(Box::new(t)));
        }
    }
    pub(super) fn park_empty(&self) -> bool {
        let next = with(self.group.get(), |s| s.link.order.first_of(false)).flatten();
        if let Some(key) = next
            && self.members().len() == 1
            && self.disposable()
        {
            self.carrier.set(true);
            self.offer(Pick::Select(key));
            return true;
        }
        false
    }
    pub(super) fn restore_slot(&self, at: Option<usize>) {
        if let Some(to) = at
            && let Some((_, from)) = self.mixed_titles()
        {
            strip(self.group.get(), |o, _| o.move_to(from, to));
            self.update_rails();
        }
    }
    pub(super) fn mixed_index(&self) -> Option<usize> {
        strip(self.group.get(), |o, _| o.index(Key::Text(self.token))).flatten()
    }
    pub(super) fn mixed_close(&self) -> bool {
        // The last PDF can have closed while this group still owns the
        // channel. No reader vote (or blank reader window) is needed then.
        if with(self.group.get(), |s| s.link.order.first_of(false))
            .flatten()
            .is_none()
        {
            return false;
        }
        self.offer(Pick::Review);
        true
    }
    pub(super) fn dropped(&self, files: HDROP) {
        let mut paths = Vec::new();
        unsafe {
            for i in 0..DragQueryFileW(files, u32::MAX, None).min(512) {
                let len = DragQueryFileW(files, i, None);
                let mut data = vec![0; len as usize + 1];
                if DragQueryFileW(files, i, Some(&mut data)) != len {
                    continue;
                }
                let file = PathBuf::from(std::ffi::OsString::from_wide(&data[..len as usize]));
                paths.push(file);
            }
            DragFinish(files);
        }
        self.open_selection(paths);
    }
    pub(super) fn open_selection(&self, paths: Vec<PathBuf>) {
        let mut media = Vec::new();
        let mut order = Vec::new();
        let start = self
            .mixed_titles()
            .map_or_else(|| self.members().len(), |(names, _)| names.len());
        let mut target = current(self.group.get());
        for file in paths {
            order.push(is_text(&file));
            if is_text(&file) {
                match create(Some(file), target.as_deref(), false) {
                    Ok(n) => target = Some(n),
                    Err(reason) => error(None, &reason),
                }
            } else {
                media.push(file)
            }
        }
        if let Some(n) = target
            && !media.is_empty()
        {
            n.offer(Pick::Drop(media, start, order));
        }
    }
}

pub(super) fn pump(msg: &MSG) {
    if msg.message != WM_NULL && !(msg.message == WM_TIMER && msg.hwnd.0.is_null()) {
        return;
    }
    let groups: Vec<_> = SESSIONS.with_borrow(|m| m.keys().copied().collect());
    for group in groups {
        pump_group(msg, group);
    }
}
fn pump_group(msg: &MSG, group: usize) {
    if msg.message == WM_TIMER && msg.hwnd.0.is_null() {
        let stalled = with(group, |s| {
            if s.timer != msg.wParam.0 {
                return false;
            }
            s.link.send(Message::Ping);
            s.last.elapsed() > Duration::from_secs(6) && s.rx.is_empty()
        });
        if stalled == Some(true)
            && let Some(n) = current(group)
        {
            disconnect(&n);
        }
    }
    while let Some(Ok(event)) = with(group, |s| s.rx.try_recv()) {
        let Some(n) = current(group) else {
            SESSIONS.with_borrow_mut(|m| m.remove(&group));
            break;
        };
        match event {
            Event::Lost => disconnect(&n),
            Event::Input(Message::Parked(id)) => {
                if n.alpha.get() < 100
                    && with(group, |s| {
                        s.link.turn.id == id && s.link.turn.phase == Phase::Here
                    }) == Some(true)
                {
                    unsafe {
                        SetTimer(Some(n.hwnd.get()), REFRESH_GLASS, 70, None);
                    }
                }
            }
            Event::Input(Message::Removed(key @ Key::Page(_))) => {
                strip(group, |o, _| o.forget(key));
                n.update_rails();
            }
            Event::Input(Message::MoveFailed) => n.say(chrome::Said::Move),
            Event::Input(Message::Export(turn, Key::Text(token), owner, point)) => {
                if with(group, |s| {
                    s.link.turn.id == turn && s.link.turn.phase == Phase::Away
                }) == Some(true)
                    && let Some(tab) = n.members().iter().find(|m| m.token == token)
                {
                    n.send_tab(tab, owner, point);
                } else {
                    n.move_failed();
                }
            }
            Event::Input(Message::Pong) => {
                with(group, |s| s.last = Instant::now());
            }
            Event::Input(Message::Step(id, back)) => {
                if with(group, |s| s.link.turn.accepts_step(id)) == Some(true) {
                    n.mixed_step(back);
                }
            }
            Event::Input(Message::Shown(id, order, peer)) => {
                if with(group, |s| {
                    if !s.link.turn.ack(id, true) {
                        return false;
                    }
                    s.link.order = order;
                    true
                }) == Some(true)
                {
                    mixed::park(n.hwnd.get(), peer);
                }
            }
            Event::Input(Message::Refused(id)) => {
                with(group, |s| s.link.turn.ack(id, false));
            }
            Event::Input(Message::Offer(id, mut f, tabs, pick)) => {
                if with(group, |s| {
                    if !s.link.turn.accept(id) {
                        return false;
                    }
                    s.link.prepare_frame(n.hwnd.get(), &mut f);
                    s.link.order = tabs;
                    true
                }) != Some(true)
                {
                    continue;
                }
                let target = match pick {
                    Pick::Select(Key::Text(t)) | Pick::Close(Key::Text(t)) => {
                        n.members().into_iter().find(|m| m.token == t)
                    }
                    _ => Some(n.clone()),
                };
                let Some(target) = target.filter(|_| !n.modal.get() && f.place(n.hwnd.get()))
                else {
                    with(group, |s| {
                        s.link.turn.phase = Phase::Away;
                        s.link.send(Message::Refused(id));
                    });
                    continue;
                };
                with(group, |s| s.preparing = true);
                if n.token != target.token {
                    target.activate_tab();
                }
                match &pick {
                    Pick::Open(paths) | Pick::Drop(paths, ..) => {
                        add_text(target.clone(), paths.clone())
                    }
                    Pick::Import(t) if !target.import_text(t) => {
                        t.refuse();
                        with(group, |s| {
                            s.preparing = false;
                            s.link.turn.phase = Phase::Away;
                            s.link.send(Message::Refused(id));
                        });
                        continue;
                    }
                    Pick::Blank => {
                        if !target.carrier.replace(false) {
                            target.command(NEW);
                        }
                        target.passing.set(false);
                    }
                    _ => {}
                }
                with(group, |s| s.preparing = false);
                let Some(target) = current(group) else {
                    continue;
                };
                if target.carrier.get() && !matches!(pick, Pick::Finish) {
                    target.carrier.set(false);
                }
                let h = target.hwnd.get();
                target.pinned.set(f.pin);
                target.alpha.set(f.glass.clamp(10, 100));
                target.layout();
                // Do not sample a PDF while the reader still occupies this
                // rectangle. Reuse the old sheet until it confirms the hide.
                if target.alpha.get() == 100 {
                    target.refresh_paper();
                }
                target.mixed_titles();
                if let Pick::Drop(_, start, order) = &pick {
                    strip(group, |o, _| o.arrange(*start, order));
                }
                target.update_rails();
                target.rails().arrive(f.row);
                target.redraw_all();
                // Never reveal an empty editor just for the second half of a vote.
                if !target.carrier.get() {
                    target.arrive_from_reader();
                    f.show(h);
                    target.set_pin(f.pin);
                    target.remember_tabs();
                    unsafe {
                        let _ = SetFocus(Some(if target.finding.get() {
                            target.find
                        } else {
                            target.edit
                        }));
                    }
                    target.redraw_all();
                    // The reader goes as soon as it hears of this. Windows composes a window
                    // that was just shown one or two frames later, and for that long there
                    // would be nothing here but the desktop.
                    unsafe {
                        let _ = windows::Win32::Graphics::Gdi::UpdateWindow(h);
                        for _ in 0..2 {
                            let _ = windows::Win32::Graphics::Dwm::DwmFlush();
                        }
                    }
                }
                with(group, |s| {
                    s.link
                        .send(Message::Shown(id, s.link.order.clone(), h.0 as isize))
                });
                match pick {
                    Pick::Close(_) => target.command(CLOSE_TAB),
                    Pick::Finish => {
                        let ready = target
                            .members()
                            .iter()
                            .all(|n| !n.modal.get() && n.confirm_close());
                        if ready {
                            let voted = versions(&target);
                            with(group, |s| {
                                if s.link.send(Message::Commit(id)) {
                                    s.finish = Some((id, voted));
                                }
                            });
                        } else {
                            with(group, |s| s.link.send(Message::Cancel(id)));
                        }
                    }
                    _ => {}
                }
            }
            Event::Input(Message::Confirmed(id)) => {
                if let Some(Some((_, voted))) =
                    with(group, |s| s.finish.take_if(|(vote, _)| *vote == id))
                {
                    SESSIONS.with_borrow_mut(|m| m.remove(&group));
                    if voted == versions(&n) && !n.members().iter().any(|m| m.modal.get()) {
                        n.remember();
                        for tab in n.members() {
                            unsafe {
                                let _ = DestroyWindow(tab.hwnd.get());
                            }
                        }
                    } else {
                        n.update_rails();
                    }
                }
            }
            Event::Input(Message::Cancel(id)) => {
                with(group, |s| {
                    if s.finish.as_ref().is_some_and(|(vote, _)| *vote == id) {
                        s.finish = None
                    }
                });
            }
            _ => {}
        }
    }
}

fn add_text(mut parent: Rc<Note>, paths: Vec<PathBuf>) {
    for p in paths.into_iter().filter(|p| is_text(p) && p.is_absolute()) {
        match create(Some(p), Some(&parent), false) {
            Ok(n) => parent = n,
            Err(e) => error(None, &e),
        }
    }
}

fn versions(n: &Note) -> Vec<(usize, u64)> {
    n.members()
        .iter()
        .map(|m| (m.token, m.revision.get()))
        .collect()
}
