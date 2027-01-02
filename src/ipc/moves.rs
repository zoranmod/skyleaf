//! Move a saved file, never live editor handles. The only shared memory is
//! one decision word. Acceptance and timeout race on the *same* word, so a
//! delayed destination cannot become editable after the source has resumed.
use super::*;
use crate::forms::{FileStamp, stamp};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU32, AtomicU64};
use windows::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE},
    System::Memory::*,
    UI::WindowsAndMessaging::*,
};

const MOVE: usize = 0x534c4d31;
const ACCEPTED: u32 = 1;
const CANCELLED: u32 = 2;
const LIMIT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum View {
    Text {
        revision: u64,
        start: i32,
        end: i32,
        line: isize,
        zoom: i32,
    },
    Page {
        page: usize,
        fraction: f64,
        x: f64,
        rotation: u8,
        zoom: f32,
    },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ticket {
    pub path: PathBuf,
    pub stamp: FileStamp,
    pub view: View,
    pub point: (i32, i32),
    pub to: usize,
    pub detached: bool,
    id: (u32, u64, u64),
}
impl Ticket {
    pub fn same(&self, other: &Ticket) -> bool {
        self.id == other.id
    }
    pub fn text(&self) -> bool {
        matches!(self.view, View::Text { .. })
    }
    fn name(&self) -> HSTRING {
        HSTRING::from(format!(
            "Local\\Skyleaf.Tab.{}.{}.{}",
            self.id.0, self.id.1, self.id.2
        ))
    }
    fn gate(&self) -> Option<Gate> {
        unsafe { Gate::map(OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, &self.name()).ok()?) }
    }
    pub fn valid(&self) -> bool {
        self.gate()
            .is_some_and(|g| g.word().load(Ordering::Acquire) == 0)
            && self.text() == crate::notes::is_text(&self.path)
            && stamp(&self.path) == Some(self.stamp)
    }
    pub fn accept(&self) -> bool {
        self.valid() && self.gate().is_some_and(|g| g.decide(ACCEPTED))
    }
    pub fn refuse(&self) {
        if let Some(g) = self.gate() {
            g.decide(CANCELLED);
        }
    }
    pub fn position(&self, raw: isize) {
        if !self.detached {
            return;
        }
        let h = HWND(raw as _);
        let (x, y) = self.point;
        unsafe {
            let _ = SetWindowPos(
                h,
                None,
                x.saturating_sub(64),
                y.saturating_sub(18),
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}
struct Gate(MEMORY_MAPPED_VIEW_ADDRESS, HANDLE);
impl Gate {
    fn map(handle: HANDLE) -> Option<Self> {
        unsafe {
            let a = MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, 4);
            if a.Value.is_null() {
                let _ = CloseHandle(handle);
                return None;
            }
            Some(Self(a, handle))
        }
    }
    fn word(&self) -> &AtomicU32 {
        // Page aligned, initialized to zero by Windows. No non-atomic accesses.
        unsafe { &*self.0.Value.cast::<AtomicU32>() }
    }
    fn decide(&self, v: u32) -> bool {
        self.word()
            .compare_exchange(0, v, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}
impl Drop for Gate {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(self.0);
            let _ = CloseHandle(self.1);
        }
    }
}
pub struct Pending {
    gate: Gate,
    start: Instant,
    pub ticket: Ticket,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.gate.decide(CANCELLED);
    }
}
impl Pending {
    pub fn result(&self) -> Option<bool> {
        if self.start.elapsed() >= LIMIT {
            self.gate.decide(CANCELLED);
        }
        match self.gate.word().load(Ordering::Acquire) {
            0 => None,
            ACCEPTED => Some(true),
            _ => Some(false),
        }
    }
}

fn prop() -> Option<&'static HSTRING> {
    static NAME: OnceLock<Option<HSTRING>> = OnceLock::new();
    NAME.get_or_init(|| {
        Some(HSTRING::from(format!(
            "{}.Move.1",
            theme_class()?.to_string_lossy()
        )))
    })
    .as_ref()
}
pub fn mark(h: HWND) {
    if let Some(p) = prop() {
        unsafe {
            let _ = SetPropW(h, p, Some(HANDLE(h.0)));
        }
    }
}
pub fn unmark(h: HWND) {
    if let Some(p) = prop() {
        unsafe {
            let _ = RemovePropW(h, p);
        }
    }
}
fn tagged(h: HWND) -> bool {
    !h.is_invalid() && prop().is_some_and(|p| unsafe { GetPropW(h, p).0 == h.0 })
}
fn pid(h: HWND) -> Option<u32> {
    if !tagged(h) {
        return None;
    }
    let mut id = 0;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut id));
    }
    if id == std::process::id() {
        Some(id)
    } else {
        peer_pid(h)
    }
}
pub fn begin(
    from: isize,
    owner: isize,
    point: (i32, i32),
    path: PathBuf,
    expected: FileStamp,
    view: View,
) -> Option<Pending> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    if stamp(&path) != Some(expected) || !path.is_absolute() {
        return None;
    }
    let id = (
        std::process::id(),
        unsafe { windows::Win32::System::SystemInformation::GetTickCount64() },
        NEXT.fetch_add(1, Ordering::Relaxed),
    );
    let ticket = Ticket {
        path,
        stamp: expected,
        view,
        point,
        to: usize::MAX,
        detached: owner == 0,
        id,
    };
    let gate = unsafe {
        let handle = CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            None,
            PAGE_READWRITE,
            0,
            4,
            &ticket.name(),
        )
        .ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Gate::map(handle)?
    };
    if ticket.detached && !ticket.text() {
        return Some(Pending {
            ticket,
            gate,
            start: Instant::now(),
        });
    }
    let t = ticket.clone();
    std::thread::Builder::new()
        .name("Move tab".into())
        .spawn(move || {
            if deliver(&t, from, owner) != Some(true) {
                t.refuse();
            }
        })
        .ok()?;
    Some(Pending {
        ticket,
        gate,
        start: Instant::now(),
    })
}
fn new_host() -> Option<HWND> {
    let mut child = std::process::Command::new(std::env::current_exe().ok()?)
        .arg("--tearout-text")
        .spawn()
        .ok()?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) && child.try_wait().ok()?.is_none() {
        unsafe {
            let mut prev = None;
            while let Ok(h) = FindWindowExW(None, prev, None, None) {
                prev = Some(h);
                let mut id = 0;
                GetWindowThreadProcessId(h, Some(&mut id));
                if id == child.id() && tagged(h) && IsWindowVisible(h).as_bool() {
                    return Some(h);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    None
}
fn deliver(t: &Ticket, from: isize, owner: isize) -> Option<bool> {
    let dest = if t.detached {
        new_host()?
    } else {
        HWND(owner as _)
    };
    let id = pid(dest)?;
    let mut bytes = serde_json::to_vec(t).ok()?;
    if bytes.len() > MAX_UNITS * 2 || !t.valid() {
        return None;
    }
    let d = COPYDATASTRUCT {
        dwData: MOVE,
        cbData: bytes.len() as u32,
        lpData: bytes.as_mut_ptr().cast(),
    };
    unsafe {
        let _ = AllowSetForegroundWindow(id);
        let mut reply = 0;
        let r = SendMessageTimeoutW(
            dest,
            WM_COPYDATA,
            WPARAM(from as _),
            LPARAM(&d as *const _ as isize),
            SMTO_ABORTIFHUNG,
            1200,
            Some(&mut reply),
        );
        Some(r.0 != 0 && reply == 1)
    }
}
pub(super) unsafe fn receive(h: HWND, w: WPARAM, d: &COPYDATASTRUCT) -> Option<LRESULT> {
    if d.dwData != MOVE {
        return None;
    }
    let enqueue = || -> Option<()> {
        if d.lpData.is_null()
            || d.cbData as usize > MAX_UNITS * 2
            || !tagged(h)
            || crate::mixed::parked(h)
            || !unsafe { IsWindowVisible(h) }.as_bool()
            || !unsafe { windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(h) }.as_bool()
        {
            return None;
        }
        let sender = pid(HWND(w.0 as _))?;
        let mut t: Ticket = serde_json::from_slice(unsafe {
            std::slice::from_raw_parts(d.lpData.cast::<u8>(), d.cbData as usize)
        })
        .ok()?;
        if sender != t.id.0 || !t.path.is_absolute() || t.gate().is_none() {
            return None;
        }
        let units: Vec<u16> = t.path.as_os_str().encode_wide().collect();
        request(&units, t.text())??;
        t.to = if t.detached {
            usize::MAX
        } else {
            crate::one_app::landing(h, t.point)?
        };
        THEME_SENDER
            .get()?
            .try_send(News::Move(h.0 as isize, t))
            .ok()?;
        unsafe {
            let _ = PostMessageW(Some(h), WM_NULL, WPARAM(0), LPARAM(0));
        }
        Some(())
    };
    Some(LRESULT(enqueue().is_some() as isize))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn transfer() -> Pending {
        let path = std::env::current_exe().unwrap();
        let meta = stamp(&path).unwrap();
        begin(
            0,
            0,
            (80, 120),
            path,
            meta,
            View::Page {
                page: 3,
                x: 0.4,
                fraction: 0.6,
                rotation: 1,
                zoom: 1.5,
            },
        )
        .unwrap()
    }
    #[test]
    fn late_ack_cannot_outlive_timeout_or_a_closed_source() {
        let mut job = transfer();
        let ticket = job.ticket.clone();
        job.start -= LIMIT;
        assert_eq!(job.result(), Some(false));
        assert!(!ticket.accept());
        let second = transfer();
        let msg = second.ticket.clone();
        drop(second);
        assert!(!msg.accept());
    }
    #[test]
    fn acceptance_wins_once_even_if_the_source_wakes_late() {
        let mut job = transfer();
        let msg: Ticket =
            serde_json::from_slice(&serde_json::to_vec(&job.ticket).unwrap()).unwrap();
        assert!(msg.accept());
        assert!(!msg.accept());
        msg.refuse();
        job.start -= LIMIT;
        assert_eq!(job.result(), Some(true));
    }
}
