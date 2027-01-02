//! The first reader takes the files opened later, for a window or a tab of its own.
//!
//! The running copy owns a hidden message-only window; a new copy finds it, hands over the
//! path with WM_COPYDATA, lets it come to the front and exits. A named mutex settles two copies
//! started at the same moment (several files opened at once from Explorer). SKYLEAF_NEW_WINDOW
//! (and benchmarks) skip all of this; SKYLEAF_IPC gives test runs a channel of their own.

pub(crate) mod sheets;
pub(crate) mod moves;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowExW, GetWindowThreadProcessId,
    RegisterClassW, SendMessageTimeoutW, HWND_MESSAGE, SMTO_ABORTIFHUNG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COPYDATA,
    WNDCLASSW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

/// Marks Skyleaf's own WM_COPYDATA ("SKLF").
const MAGIC: usize = 0x534B_4C46;
/// Files waiting to be opened at most (more are refused until these are taken).
const QUEUE: usize = 64;
const MAX_UNITS: usize = 32_767;

/// An empty legacy activation resumes Notes. Blank and Find are distinct
/// commands, so an older peer can decline them without opening a notebook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Activate,
    File(PathBuf),
    Blank,
    Finder,
}

const BLANK: usize = 0x534B_4E42;
const FINDER: usize = 0x534B_4E46;
pub const NEW_NOTE: &str = "--new-note";
pub const FIND_NOTE: &str = "--find-note";

pub fn note_start() -> Request {
    match std::env::args_os().nth(1).as_deref().and_then(|s| s.to_str()) {
        Some(NEW_NOTE) => Request::Blank,
        Some(FIND_NOTE) => Request::Finder,
        _ => Request::Activate,
    }
}

fn route(tag: usize, units: &[u16], notes: bool) -> Option<Request> {
    match tag {
        BLANK if notes && units.is_empty() => Some(Request::Blank),
        FINDER if notes && units.is_empty() => Some(Request::Finder),
        MAGIC => match request(units, notes)? {
            None => Some(Request::Activate),
            Some(p) if !notes || crate::notes::is_text(&p) => Some(Request::File(p)),
            _ => None,
        },
        _ => None,
    }
}

static SENDER: OnceLock<flume::Sender<Request>> = OnceLock::new();
static ACCEPTING: AtomicBool = AtomicBool::new(true);

/// Refuse files while closing: whoever sends one then shows it.
pub fn accept(on: bool) {
    ACCEPTING.store(on, Ordering::SeqCst);
}

static NOTES: AtomicBool = AtomicBool::new(false);

fn test_channel() -> Option<String> {
    #[cfg(any(test,feature="test-harness"))]
    return std::env::var("SKYLEAF_IPC").ok().filter(|s|!s.is_empty());
    #[cfg(not(any(test,feature="test-harness")))]
    None
}

fn skipped() -> bool {
    std::env::var_os("SKYLEAF_BENCH").is_some()
        || (std::env::var_os("SKYLEAF_NEW_WINDOW").is_some() && test_channel().is_none())
}

fn names() -> (HSTRING, HSTRING) {
    let suffix = test_channel().map(|s| format!("-{s}")).unwrap_or_default();
    let prefix = if NOTES.load(Ordering::Relaxed) { "SkyleafNotes" } else { "Skyleaf" };
    (HSTRING::from(format!("{prefix}IPC{suffix}")), HSTRING::from(format!("Local\\{prefix}One{suffix}")))
}

// Note windows share one UI thread, independent of GPUI.
pub fn start_notes(paths: &mut Vec<PathBuf>, separate: bool) -> Start {
    NOTES.store(true, Ordering::Relaxed);
    start(paths, separate)
}

/// Where this copy stands.
pub enum Start {
    /// Another copy took the file: exit.
    Forwarded,
    /// This is the copy that runs; requests arrive here.
    First(flume::Receiver<Request>),
    /// Run on its own (switched off, or the other copy didn't answer).
    Alone,
}

/// Hands `path` to a running Skyleaf, or sets this copy up to receive.
pub fn start(paths: &mut Vec<PathBuf>, separate: bool) -> Start {
    if skipped() {
        return Start::Alone;
    }
    let (class, mutex) = names();
    // (the handle is kept for the life of the process: it marks this copy as the first)
    let first = unsafe {
        match CreateMutexW(None, false, &mutex) {
            Ok(handle) => {
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    // A second process must not keep the first one's marker alive after its
                    // mailbox has closed.
                    let _ = CloseHandle(handle);
                    false
                } else {
                    // The first process owns this marker until process exit.
                    true
                }
            },
            Err(_) => true,
        }
    };
    if !first {
        if separate { return Start::Alone; }
        // the first copy may still be starting: give it a moment to open its mailbox
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            if let Ok(hwnd) = unsafe { FindWindowExW(Some(HWND_MESSAGE), None, &class, PCWSTR::null()) } {
                // Supply a real sender window for the whole batch. If the other
                // process cannot verify it, keep the files in this process.
                let Some(source) = message_window(w!("STATIC")) else { return Start::Alone };
                let activate = paths.is_empty() && send(hwnd, source, None);
                let sent = paths.iter().take_while(|p| send(hwnd, source, Some(p))).count();
                unsafe { let _ = DestroyWindow(source); }
                if activate { return Start::Forwarded; }
                if sent > 0 {
                    paths.drain(..sent);
                    if paths.is_empty() { return Start::Forwarded }
                }
                break;
            }
            if Instant::now() > until {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        return Start::Alone;
    }
    match listen(&class) {
        Some(rx) => Start::First(rx),
        None => Start::Alone,
    }
}

/// A consistency check for both ends of WM_COPYDATA. A supplied HWND
/// is not an authentication token. Always validate the message separately.
fn peer_pid(window: HWND) -> Option<u32> {
    if window.0.is_null() { return None; }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)); }
    if pid == 0 || pid == std::process::id() { return None; }
    let me = std::env::current_exe().ok()?;
    let mut buf = vec![0u16; (me.as_os_str().len() + 1).clamp(260, MAX_UNITS + 1)];
    let mut len = buf.len() as u32;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let result = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        result.ok()?;
    }
    same_app(Path::new(&OsString::from_wide(&buf[..len as usize])), &me).then_some(pid)
}

/// Whether `other` is this program: the same file, or the copy an update put aside while it was
/// running (Windows then reports the running one under `.skyleaf-maintenance\update-…\previous`).
fn same_app(other: &Path, me: &Path) -> bool {
    let same = |a: &Path, b: &Path| a == b || a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase();
    same(other, me) || (|| {
        let previous = other.parent()?;
        let maintenance = previous.parent()?.parent()?;
        Some(previous.file_name()? == "previous" && maintenance.file_name()? == crate::update::STAGE
            && other.file_name() == me.file_name() && same(maintenance.parent()?, me.parent()?))
    })() == Some(true)
}

fn send(hwnd: HWND, source: HWND, path: Option<&Path>) -> bool {
    let wide: Vec<u16> = path.map(|p| p.as_os_str().encode_wide().collect()).unwrap_or_default();
    if wide.len() > MAX_UNITS { return false; }
    let data = COPYDATASTRUCT {
        dwData: if path.is_none() && NOTES.load(Ordering::Relaxed) {
            match note_start() {
                Request::Blank => BLANK,
                Request::Finder => FINDER,
                _ => MAGIC,
            }
        } else { MAGIC },
        cbData: (wide.len() * 2) as u32,
        lpData: if wide.is_empty() { std::ptr::null_mut() } else { wide.as_ptr() as *mut _ },
    };
    unsafe {
        let Some(pid) = peer_pid(hwnd) else { return false };
        // (so the running copy may bring its window to the front)
        let _ = AllowSetForegroundWindow(pid);
        let mut answer = 0usize;
        let ok = SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            WPARAM(source.0 as usize),
            LPARAM(&data as *const COPYDATASTRUCT as isize),
            SMTO_ABORTIFHUNG,
            5000,
            Some(&mut answer),
        );
        ok.0 != 0 && answer == 1
    }
}

fn listen(class: &HSTRING) -> Option<flume::Receiver<Request>> {
    let (tx, rx) = flume::bounded(QUEUE);
    SENDER.set(tx).ok()?;
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: instance.into(), lpszClassName: PCWSTR(class.as_ptr()), ..Default::default() };
        if RegisterClassW(&wc) == 0 {
            return None;
        }
    }
    message_window(PCWSTR(class.as_ptr()))?;
    Some(rx)
}

// Reader and Notes have different UI loops and can run in separate processes.
// The notification has no payload. Each receiver re-reads its own preferences.
// Message-only windows keep the wake-up off the desktop and out of other profiles.
const THEME_CHANGED: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 57;
/// A new version has been put in place: the notes go on with it.
const UPDATED: u32 = THEME_CHANGED + 1;
static THEME_SENDER: OnceLock<flume::Sender<News>> = OnceLock::new();

/// What the other Skyleaf process has done.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Open(isize, Vec<PathBuf>),
    Move(isize, moves::Ticket),
    Theme,
    Update,
}

fn theme_class() -> Option<HSTRING> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    crate::profile::path("settings.txt")?.hash(&mut h);
    Some(HSTRING::from(format!("Skyleaf.Theme.{:016X}", h.finish())))
}

pub fn listen_news() -> Option<flume::Receiver<News>> {
    unsafe extern "system" fn receive(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if matches!(msg, THEME_CHANGED | UPDATED) {
            if let Some(tx) = THEME_SENDER.get() {
                let _ = tx.try_send(if msg == UPDATED { News::Update } else { News::Theme });
            }
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(hwnd, msg, w, l) }
    }
    let class = theme_class()?;
    let (tx, rx) = flume::bounded(QUEUE);
    THEME_SENDER.set(tx).ok()?;
    unsafe {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(receive), hInstance: GetModuleHandleW(None).ok()?.into(),
            lpszClassName: PCWSTR(class.as_ptr()), ..Default::default()
        };
        if RegisterClassW(&wc) == 0 { return None; }
    }
    message_window(PCWSTR(class.as_ptr()))?;
    Some(rx)
}

pub fn notify_theme() {
    tell(THEME_CHANGED);
}

pub fn notify_update() {
    tell(UPDATED);
}

fn tell(message: u32) {
    use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
    let Some(class) = theme_class() else { return };
    let mut prev = None;
    unsafe {
        while let Ok(hwnd) = FindWindowExW(Some(HWND_MESSAGE), prev, &class, PCWSTR::null()) {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            // (the theme is the profile's, an update only this installation's)
            if pid != std::process::id() && (message != UPDATED || peer_pid(hwnd).is_some()) {
                let _ = PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(0));
            }
            prev = Some(hwnd);
        }
    }
}

fn message_window(class: PCWSTR) -> Option<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        CreateWindowExW(
            WINDOW_EX_STYLE(0), class, PCWSTR::null(), WINDOW_STYLE(0),
            0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(instance.into()), None,
        ).ok()
    }
}

/// Do not probe the filesystem on the receiving UI thread. A UNC path may
/// need network I/O. The document worker will handle a missing file, but notes load on their
/// one UI thread, so a shared file gets a note process of its own.
fn request(units: &[u16], notes: bool) -> Option<Option<PathBuf>> {
    if units.is_empty() { return Some(None); }
    if units.len() > MAX_UNITS || units.contains(&0) { return None; }
    let path = PathBuf::from(OsString::from_wide(units));
    if !path.is_absolute() || path.file_name().is_none() { return None; }
    let Some(Component::Prefix(prefix)) = path.components().next() else { return None };
    match prefix.kind() {
        Prefix::Disk(_) | Prefix::VerbatimDisk(_) => Some(Some(path)),
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) if !notes => Some(Some(path)),
        _ => None,
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_COPYDATA && lparam.0 != 0 {
        let data = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
        if !matches!(data.dwData, MAGIC | BLANK | FINDER) || !data.cbData.is_multiple_of(2) || data.cbData as usize > MAX_UNITS * 2
            || peer_pid(HWND(wparam.0 as *mut _)).is_none() {
            return LRESULT(0);
        }
        let units = if data.cbData == 0 {
            &[]
        } else {
            let ptr = data.lpData.cast::<u16>();
            if ptr.is_null() || !ptr.is_aligned() { return LRESULT(0); }
            // Windows copies this payload into the receiver for the duration of the callback.
            unsafe { std::slice::from_raw_parts(ptr, data.cbData as usize / 2) }
        };
        let notes = NOTES.load(Ordering::Relaxed);
        let Some(path) = route(data.dwData, units, notes) else { return LRESULT(0) };
        let taken = ACCEPTING.load(Ordering::SeqCst) && SENDER.get().is_some_and(|tx| tx.try_send(path).is_ok());
        if notes && taken {
            use windows::Win32::UI::WindowsAndMessaging::{PostMessageW,WM_NULL};
            let _ = unsafe { PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0)) };
        }
        return LRESULT(taken as isize);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_copy_that_an_update_put_aside_still_takes_files() {
        let me = Path::new(r"C:\Apps\Skyleaf\skyleaf.exe");
        let same = |p| same_app(Path::new(p), me);
        assert!(same(r"c:\apps\skyleaf\SKYLEAF.exe"));
        assert!(same(r"C:\Apps\Skyleaf\.skyleaf-maintenance\update-7\previous\skyleaf.exe"));
        assert!(!same(r"C:\Other\.skyleaf-maintenance\update-7\previous\skyleaf.exe"));
        assert!(!same(r"C:\Apps\Skyleaf\update-7\previous\skyleaf.exe"));
        assert!(!same(r"C:\Apps\Skyleaf\.skyleaf-maintenance\update-7\previous\other.exe"));
        assert!(!same("skyleaf.exe"));
    }

    #[test]
    fn blank_and_find_never_resume_a_session() {
        assert_eq!(route(MAGIC, &[], true), Some(Request::Activate));
        assert_eq!(route(BLANK, &[], true), Some(Request::Blank));
        assert_eq!(route(FINDER, &[], true), Some(Request::Finder));
        for tag in [BLANK, FINDER] {
            assert_eq!(route(tag, &[], false), None);
            assert_eq!(route(tag, &[1], true), None);
        }
        assert_eq!(route(MAGIC, &r"C:\work\page.pdf".encode_utf16().collect::<Vec<_>>(), true), None);
    }

    #[test]
    fn paths_are_copied_without_opening_them_or_losing_unicode() {
        let notes = |units: &[u16]| super::request(units, true);
        let request = |units: &[u16]| super::request(units, false);
        assert_eq!(request(&[]), Some(None));
        for path in [r"\\server\share\file.pdf", r"\\?\UNC\server\share\file.pdf"] {
            let units = path.encode_utf16().collect::<Vec<_>>();
            assert_eq!(request(&units), Some(Some(path.into())));
            assert_eq!(notes(&units), None);
        }
        for path in [r"C:\test\đž 1.pdf", r"\\?\D:\image.webp"] {
            assert_eq!(request(&path.encode_utf16().collect::<Vec<_>>()), Some(Some(path.into())));
        }
        for path in [r"file.pdf", r"C:relative.pdf", r"\name.pdf", "C:\\ab\0cd.pdf", r"C:\", r"\\.\pipe\example"] {
            assert_eq!(request(&path.encode_utf16().collect::<Vec<_>>()), None);
        }
        assert!(request(&vec![1; MAX_UNITS + 1]).is_none());
    }
}
