//! One visible sheet, two independent UI loops. Only the foreground owner
//! edits the strip. The other side gets a snapshot with a monotonically
//! increasing turn. No editor buffers, draft headings or passwords. Peer HWNDs are checked against the paired PID.
mod shell;
use serde::{Deserialize, Serialize};
pub use shell::parked;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::ClientToScreen,
    UI::WindowsAndMessaging::*,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Key {
    Text(usize),
    Page(usize),
}
impl Key {
    fn text(self) -> bool {
        matches!(self, Self::Text(_))
    }
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct Strip(Vec<(Key, String)>);

impl Strip {
    // Local indices are meaningful only until the next close or reorder.
    pub fn sync(&mut self, text: bool, current: Key, items: Vec<(Key, String)>) -> usize {
        self.0
            .retain(|(k, _)| k.text() != text || items.iter().any(|(i, _)| i == k));
        for (key, name) in items {
            if let Some(i) = self.0.iter_mut().find(|i| i.0 == key) {
                i.1 = name;
            } else {
                self.0.push((key, name));
            }
        }
        self.0
            .iter()
            .position(|i| i.0 == current)
            .unwrap_or_default()
    }
    pub fn names(&self) -> Vec<String> {
        self.0.iter().map(|i| i.1.clone()).collect()
    }
    pub fn get(&self, i: usize) -> Option<Key> {
        self.0.get(i).map(|i| i.0)
    }
    pub fn next(&self, i: usize, back: bool) -> Option<Key> {
        let n = self.0.len();
        if n < 2 {
            return None;
        }
        self.get((i + if back { n - 1 } else { 1 }) % n)
    }
    pub fn move_to(&mut self, from: usize, to: usize) {
        if from < self.0.len() {
            let item = self.0.remove(from);
            self.0.insert(to.min(self.0.len()), item);
        }
    }
    pub fn forget(&mut self, key: Key) {
        self.0.retain(|item| item.0 != key);
    }
    pub fn index(&self, k: Key) -> Option<usize> {
        self.0.iter().position(|(id, _)| *id == k)
    }
    pub fn first_of(&self, text: bool) -> Option<Key> {
        self.0.iter().find(|(id, _)| id.text() == text).map(|i| i.0)
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    // Apply the source order only to the newly appended batch. Previously
    // moved or reopened tabs have priority over the order of a new drop.
    pub fn arrange(&mut self, start: usize, order: &[bool]) {
        let mut items = self.0.split_off(start.min(self.len()));
        let out = &mut self.0;
        for kind in order {
            if let Some(i) = items.iter().position(|i| i.0.text() == *kind) {
                out.push(items.remove(i));
            }
        }
        out.extend(items);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Pick {
    Select(Key),
    Close(Key),
    Open(Vec<PathBuf>),
    Import(Box<crate::ipc::moves::Ticket>),
    Drop(Vec<PathBuf>, usize, Vec<bool>),
    Blank,
    Start(Vec<PathBuf>, Vec<bool>),
    Review,
    Finish,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Frame {
    source: isize,
    rect: [i32; 4],
    restore: [i32; 4],
    zoomed: bool,
    pub pin: bool,
    pub glass: u8,
    pub row: Option<[i32; 2]>,
}

fn ours(h: HWND) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) != 0 && pid == std::process::id() }
}

// Scope the DWM policy to one synchronous visibility change. Minimize,
// ordinary launches and real closes retain the user's animation settings.
struct Still(HWND, i32);
impl Still {
    fn new(h: HWND) -> Option<Self> {
        use windows::Win32::Graphics::Dwm::*;
        let mut old = 0i32;
        unsafe {
            // Some DWM versions support only SET for this attribute (GET
            // returns E_INVALIDARG). Both hosts are ours and start with
            // transitions enabled. Preserve a readable override when possible.
            if DwmGetWindowAttribute(
                h,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                &mut old as *mut _ as _,
                4,
            )
            .is_err()
            {
                old = 0;
            }
            DwmSetWindowAttribute(
                h,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                &1i32 as *const _ as _,
                4,
            )
            .ok()?;
        }
        Some(Self(h, old))
    }
}
impl Drop for Still {
    fn drop(&mut self) {
        use windows::Win32::Graphics::Dwm::*;
        unsafe {
            let _ = DwmSetWindowAttribute(
                self.0,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                &self.1 as *const _ as _,
                4,
            );
        }
    }
}
pub fn activate(raw: isize) {
    let h = HWND(raw as *mut _);
    if ours(h) {
        unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindowAsync(h, SW_RESTORE);
            }
            let _ = SetForegroundWindow(h);
        }
    }
}
pub fn park(h: HWND, target: isize) {
    if ours(h) && !shell::park(h, target) {
        let _still = Still::new(h);
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
}
impl Frame {
    // WINDOWPLACEMENT describes the outer frame in workspace coordinates.
    // GPUI has invisible resizing borders, a note normally has none. Never
    // derive normal insets from an already-maximized window.
    fn insets(h: HWND) -> Option<[i32; 4]> {
        unsafe {
            if IsZoomed(h).as_bool() || IsIconic(h).as_bool() {
                return None;
            }
            let [x, y, w, d] = client(h)?;
            let mut r = RECT::default();
            GetWindowRect(h, &mut r).ok()?;
            Some([x - r.left, y - r.top, x + w - r.right, y + d - r.bottom])
        }
    }
    fn offset_restore(&mut self, insets: [i32; 4], sign: i32) {
        for (edge, inset) in self.restore.iter_mut().zip(insets) {
            *edge = edge.saturating_add(sign * inset);
        }
    }

    pub fn at(h: HWND, glass: u8) -> Option<Self> {
        let mut placement = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        unsafe {
            if IsIconic(h).as_bool() {
                return None;
            }
            GetWindowPlacement(h, &mut placement).ok()?;
            let r = placement.rcNormalPosition;
            Some(Self {
                source: h.0 as isize,
                rect: client(h)?,
                restore: [r.left, r.top, r.right, r.bottom],
                zoomed: IsZoomed(h).as_bool(),
                pin: GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0,
                glass,
                row: None,
            })
        }
    }
    pub fn place(&self, h: HWND) -> bool {
        let [x, y, w, hgt] = self.rect;
        let [left, top, right, bottom] = self.restore;
        if !ours(h)
            || !(1..=32768).contains(&w)
            || !(1..=32768).contains(&hgt)
            || x.unsigned_abs() > 200000
            || y.unsigned_abs() > 200000
        {
            return false;
        }
        unsafe {
            if IsZoomed(h).as_bool() || self.zoomed || IsIconic(h).as_bool() {
                let placement = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    showCmd: if parked(h) {
                        SW_SHOWNOACTIVATE
                    } else {
                        SW_HIDE
                    }
                    .0 as u32,
                    rcNormalPosition: RECT {
                        left,
                        top,
                        right,
                        bottom,
                    },
                    ..Default::default()
                };
                if SetWindowPlacement(h, &placement).is_err() {
                    return false;
                }
            }
            let level = if self.pin {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            for _ in 0..2 {
                let mut outer = RECT::default();
                let Some([a, b, c, d]) = client(h) else {
                    return false;
                };
                if GetWindowRect(h, &mut outer).is_err() {
                    return false;
                }
                if SetWindowPos(
                    h,
                    Some(level),
                    outer.left + x - a,
                    outer.top + y - b,
                    outer.right - outer.left + w - c,
                    outer.bottom - outer.top + hgt - d,
                    SWP_NOACTIVATE,
                )
                .is_err()
                {
                    return false;
                }
                if client(h) == Some(self.rect) {
                    break;
                }
            }
        }
        self.zoomed || unsafe { IsZoomed(h).as_bool() } || client(h) == Some(self.rect)
    }
    pub fn show(&self, h: HWND) {
        if !ours(h) {
            return;
        }
        let _still = Still::new(h);
        unsafe {
            let _ = ShowWindow(
                h,
                if self.zoomed {
                    SW_SHOWMAXIMIZED
                } else {
                    SW_SHOWNORMAL
                },
            );
            if self.zoomed {
                // Moving the prepared hidden surface changes rcNormalPosition.
                // Write back the original restore bounds *after* maximizing.
                let [left, top, right, bottom] = self.restore;
                let placement = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    showCmd: SW_SHOWMAXIMIZED.0 as u32,
                    rcNormalPosition: RECT {
                        left,
                        top,
                        right,
                        bottom,
                    },
                    ..Default::default()
                };
                let _ = SetWindowPlacement(h, &placement);
                // A tool window may be placed with its invisible resize
                // border inside the work area. Align the client, not the frame.
                if let Some([a, b, _, _]) = client(h) {
                    let [x, y, _, _] = self.rect;
                    let mut outer = RECT::default();
                    if (a, b) != (x, y) && GetWindowRect(h, &mut outer).is_ok() {
                        let _ = SetWindowPos(
                            h,
                            None,
                            outer.left + x - a,
                            outer.top + y - b,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                        );
                    }
                }
            } else if client(h) != Some(self.rect) {
                self.place(h);
            }
            shell::reveal(h);
            let _ = SetForegroundWindow(h);
        }
    }
}
fn client(h: HWND) -> Option<[i32; 4]> {
    let mut p = POINT::default();
    let mut r = RECT::default();
    unsafe {
        GetClientRect(h, &mut r).ok()?;
        ClientToScreen(h, &mut p).ok().ok()?;
    }
    Some([p.x, p.y, r.right, r.bottom])
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Message {
    Offer(u64, Frame, Strip, Pick),
    Shown(u64, Strip, isize),
    Refused(u64),
    Cancel(u64),
    Commit(u64),
    Confirmed(u64),
    Ping,
    Pong,
    Step(u64, bool),
    Parked(u64),
    Resume(u64, Key),
    Export(u64, Key, isize, (i32, i32)),
    Removed(Key),
    MoveFailed,
}
#[derive(Debug)]
pub enum Event {
    Delivered(u64),
    Input(Message),
    Lost,
}

#[derive(Debug, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Here,
    Away,
    Sending,
}

#[derive(Default)]
pub struct Turn {
    pub id: u64,
    pub phase: Phase,
}
impl Turn {
    // Pipes are FIFO in each direction. A burst can start the next transfer
    // before the tail of the previous burst reaches this end. Relay that tail
    // with the new offer until the next acknowledgement, never past it.
    pub fn accepts_step(&self, id: u64) -> bool {
        match self.phase {
            Phase::Here => self.id == id,
            Phase::Sending => id.checked_add(1) == Some(self.id),
            Phase::Away => false,
        }
    }
    pub fn begin(&mut self) -> Option<u64> {
        if self.phase != Phase::Here {
            return None;
        }
        self.id = self.id.checked_add(1)?;
        self.phase = Phase::Sending;
        Some(self.id)
    }
    pub fn accept(&mut self, id: u64) -> bool {
        if self.phase != Phase::Away || self.id.checked_add(1) != Some(id) {
            return false;
        }
        self.id = id;
        self.phase = Phase::Here;
        true
    }
    pub fn ack(&mut self, id: u64, shown: bool) -> bool {
        if self.phase != Phase::Sending || self.id != id {
            return false;
        }
        self.phase = if shown { Phase::Away } else { Phase::Here };
        true
    }
}

pub struct Link {
    seat: Option<shell::Seat>,
    pub order: Strip,
    pub turn: Turn,
    out: flume::Sender<Message>,
    other: u32,
    normal: [i32; 4],
}
impl Link {
    pub fn foreground(&self) {
        unsafe {
            let _ = AllowSetForegroundWindow(self.other);
        }
    }
    pub fn forward_step(&self, back: bool) -> bool {
        self.turn.phase == Phase::Sending && self.send(Message::Step(self.turn.id, back))
    }
    pub fn send(&self, m: Message) -> bool {
        self.out.try_send(m).is_ok()
    }
    pub fn prepare_frame(&mut self, h: HWND, frame: &mut Frame) {
        if self.seat.is_none() {
            self.seat = shell::Seat::attach(h, self.other, true);
        }
        shell::bind(h, frame.source);
        if let Some(i) = Frame::insets(h) {
            self.normal = i
        }
        frame.offset_restore(self.normal, -1);
    }
    pub fn offer(&mut self, h: HWND, glass: u8, row: Option<[i32; 2]>, pick: Pick) -> bool {
        if self.seat.is_none() {
            self.seat = shell::Seat::attach(h, self.other, false);
        }
        let Some(mut frame) = Frame::at(h, glass) else {
            return false;
        };
        if let Some(i) = Frame::insets(h) {
            self.normal = i
        }
        frame.offset_restore(self.normal, 1);
        frame.row = row;
        let Some(id) = self.turn.begin() else {
            return false;
        };
        unsafe {
            let _ = AllowSetForegroundWindow(self.other);
        }
        if self.send(Message::Offer(id, frame, self.order.clone(), pick)) {
            return true;
        }
        self.turn.ack(id, false);
        false
    }
}

// A blocked partner cannot stop editing or autosave. Only these two threads
// can wait on the private inherited pipes, never either UI thread.
const MAX: usize = 1024 * 1024;
fn read_message(input: &mut impl Read) -> io::Result<Message> {
    let mut bytes = [0u8; 4];
    input.read_exact(&mut bytes)?;
    let n = u32::from_le_bytes(bytes) as usize;
    if n > MAX {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = vec![0; n];
    input.read_exact(&mut data)?;
    Ok(serde_json::from_slice(&data)?)
}

pub type Connection = (Link, flume::Receiver<Event>);

pub fn spawn(role: &str, wake: Option<u32>) -> io::Result<Connection> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(std::env::current_exe()?)
        .arg(role)
        .env("SKYLEAF_TAB_PARENT", std::process::id().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let input = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
    let output = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
    pipes(input, output, child.id(), wake, Phase::Here)
}
pub fn inherited(wake: Option<u32>) -> io::Result<Connection> {
    let pid = std::env::var("SKYLEAF_TAB_PARENT")
        .ok()
        .and_then(|s| s.parse().ok())
        .ok_or(io::ErrorKind::InvalidInput)?;
    pipes(std::io::stdin(), std::io::stdout(), pid, wake, Phase::Away)
}

fn pipes(
    mut input: impl Read + Send + 'static,
    mut output: impl Write + Send + 'static,
    other: u32,
    wake: Option<u32>,
    phase: Phase,
) -> io::Result<Connection> {
    let (out, rx) = flume::bounded::<Message>(24);
    let (tx, inbox) = flume::bounded(24);
    let delivered = tx.clone();
    std::thread::Builder::new().spawn(move || {
        while let Ok(msg) = rx.recv() {
            let Ok(data) = serde_json::to_vec(&msg) else {
                break;
            };
            if data.len() > MAX
                || output
                    .write_all(&(data.len() as u32).to_le_bytes())
                    .and_then(|_| output.write_all(&data))
                    .and_then(|_| output.flush())
                    .is_err()
            {
                break;
            }
            if let Message::Confirmed(id) = msg {
                let _ = delivered.send(Event::Delivered(id));
            }
        }
    })?;
    std::thread::Builder::new().spawn(move || {
        loop {
            let event = read_message(&mut input)
                .map(Event::Input)
                .unwrap_or(Event::Lost);
            let last = matches!(event, Event::Lost);
            if tx.send(event).is_err() {
                break;
            }
            if let Some(tid) = wake {
                unsafe {
                    let _ =
                        PostThreadMessageW(tid, WM_NULL, Default::default(), Default::default());
                }
            }
            if last {
                break;
            }
        }
    })?;
    let turn = Turn { phase, id: 0 };
    Ok((
        Link {
            seat: None,
            turn,
            order: Strip::default(),
            out,
            other,
            normal: [0; 4],
        },
        inbox,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interleaved_tabs_survive_local_closes_and_reordering() {
        use Key::*;
        let mut strip = Strip::default();
        strip.sync(
            true,
            Text(1),
            vec![(Text(1), "One".into()), (Text(2), "Two".into())],
        );
        strip.sync(
            false,
            Page(1),
            vec![(Page(1), "PDF".into()), (Page(2), "Photo".into())],
        );
        strip.arrange(0, &[true, false, true, false]);
        assert_eq!(strip.next(0, false), Some(Page(1)));
        assert_eq!(strip.next(0, true), Some(Page(2)));
        strip.move_to(2, 0);
        strip.sync(false, Page(2), vec![(Page(2), "New photo".into())]);
        assert_eq!(strip.names(), ["Two", "One", "New photo"]);
    }
    #[test]
    fn drop_preserves_the_existing_order() {
        use Key::*;
        let mut s = Strip(vec![
            (Page(1), "A".into()),
            (Text(1), "B".into()),
            (Page(2), "D".into()),
            (Text(2), "C".into()),
            (Text(3), "E".into()),
        ]);
        s.arrange(2, &[true, false, true]);
        assert_eq!(s.names(), ["A", "B", "C", "D", "E"]);
    }
    #[test]
    fn late_ack_cannot_hide_a_newer_editor() {
        let mut turn = Turn::default();
        assert_eq!(turn.begin(), Some(1));
        assert_eq!(turn.begin(), None);
        assert!(!turn.ack(0, true));
        assert!(turn.ack(1, true));
        assert!(!turn.accept(1));
        assert!(turn.accept(2));
        assert!(!turn.ack(1, true));
        assert_eq!(turn.phase, Phase::Here);
    }
    #[test]
    fn a_key_burst_can_cross_back_before_the_previous_burst_has_drained() {
        let mut t = Turn {
            id: 2,
            phase: Phase::Here,
        };
        assert!(t.accepts_step(2));
        assert_eq!(t.begin(), Some(3));
        assert!(t.accepts_step(2));
        assert!(!t.accepts_step(1));
        assert!(!t.accepts_step(3));
        assert!(t.ack(3, true));
        assert!(!t.accepts_step(2));
        assert!(!t.accepts_step(3));
        assert!(t.accept(4));
        assert!(t.accepts_step(4));
    }

    #[test]
    fn truncated_or_oversized_message_is_a_disconnect() {
        for mut b in [&[0u8; 2][..], &[255; 4][..], &[5, 0, 0, 0, b'{'][..]] {
            assert!(read_message(&mut b).is_err());
        }
    }
}
