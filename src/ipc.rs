//! One Skyleaf at a time: a PDF opened from Explorer while Skyleaf runs goes to the running
//! window, in a new tab, instead of starting a second copy.
//!
//! The running copy owns a hidden message-only window; a new copy finds it, hands over the
//! path with WM_COPYDATA, lets it come to the front and exits. A named mutex settles two copies
//! started at the same moment (several files opened at once from Explorer). SKYLEAF_NEW_WINDOW
//! (and benchmarks) skip all of this; SKYLEAF_IPC gives test runs a channel of their own.

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, FindWindowExW, GetWindowThreadProcessId,
    RegisterClassW, SendMessageTimeoutW, HWND_MESSAGE, SMTO_ABORTIFHUNG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COPYDATA,
    WNDCLASSW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// Marks Skyleaf's own WM_COPYDATA ("SKLF").
const MAGIC: usize = 0x534B_4C46;
/// Files waiting to be opened at most (more are refused until these are taken).
const QUEUE: usize = 64;

/// What the running copy is asked: show this file (or just come to the front).
pub type Request = Option<PathBuf>;

static SENDER: OnceLock<flume::Sender<Request>> = OnceLock::new();

fn skipped() -> bool {
    // An explicitly named test channel stays isolated from the normal reader even when the
    // harness forces a new test window. A missing/invalid name must never use the default.
    std::env::var_os("SKYLEAF_BENCH").is_some()
        || (std::env::var_os("SKYLEAF_NEW_WINDOW").is_some() && std::env::var("SKYLEAF_IPC").map_or(true, |s| s.is_empty()))
}

fn names() -> (HSTRING, HSTRING) {
    let suffix = std::env::var("SKYLEAF_IPC").map(|s| format!("-{s}")).unwrap_or_default();
    (HSTRING::from(format!("SkyleafIPC{suffix}")), HSTRING::from(format!("Local\\SkyleafOne{suffix}")))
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
pub fn start(paths: &mut Vec<PathBuf>) -> Start {
    if skipped() {
        return Start::Alone;
    }
    let (class, mutex) = names();
    // (the handle is kept for the life of the process: it marks this copy as the first)
    let first = unsafe {
        match CreateMutexW(None, false, &mutex) {
            Ok(_) => GetLastError() != ERROR_ALREADY_EXISTS,
            Err(_) => true,
        }
    };
    if !first {
        // the first copy may still be starting: give it a moment to open its mailbox
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            if let Some(hwnd) = unsafe { FindWindowExW(Some(HWND_MESSAGE), None, &class, PCWSTR::null()) }.ok() {
                if paths.is_empty() && send(hwnd, None) {
                    return Start::Forwarded;
                }
                let sent = paths.iter().take_while(|p| send(hwnd, Some(p))).count();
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

/// Whether the window belongs to this same skyleaf.exe (the path goes to nobody else).
fn same_program(pid: u32) -> bool {
    let Ok(me) = std::env::current_exe() else { return false };
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        ok && PathBuf::from(OsString::from_wide(&buf[..len as usize])).to_string_lossy().to_lowercase()
            == me.to_string_lossy().to_lowercase()
    }
}

fn send(hwnd: HWND, path: Option<&Path>) -> bool {
    let wide: Vec<u16> = path.map(|p| p.as_os_str().encode_wide().collect()).unwrap_or_default();
    let data = COPYDATASTRUCT {
        dwData: MAGIC,
        cbData: (wide.len() * 2) as u32,
        lpData: if wide.is_empty() { std::ptr::null_mut() } else { wide.as_ptr() as *mut _ },
    };
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == std::process::id() || !same_program(pid) {
            return false;
        }
        // (so the running copy may bring its window to the front)
        let _ = AllowSetForegroundWindow(pid);
        let mut answer = 0usize;
        let ok = SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            WPARAM(0),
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
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )
        .ok()?;
    }
    Some(rx)
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_COPYDATA && lparam.0 != 0 {
        let data = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
        if data.dwData != MAGIC || data.cbData % 2 != 0 || data.cbData > 64 * 1024 {
            return LRESULT(0);
        }
        let path = if data.cbData == 0 || data.lpData.is_null() {
            None
        } else {
            let units = unsafe { std::slice::from_raw_parts(data.lpData as *const u16, data.cbData as usize / 2) };
            let p = PathBuf::from(OsString::from_wide(units));
            // (a full path to a file that is there; anything else is refused)
            // (only the form of the path here: checking the file could hang on a network share;
            // opening it reports a missing file)
            if !p.is_absolute() {
                return LRESULT(0);
            }
            Some(p)
        };
        let taken = SENDER.get().is_some_and(|tx| tx.try_send(path).is_ok());
        return LRESULT(taken as isize);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
