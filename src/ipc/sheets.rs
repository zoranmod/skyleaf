use super::*;

// The shell starts a short-lived process for each selection. Prefer the
// most recently activated sheet across *both* UI loops in this installation
// for this profile. A single accepted envelope owns the entire selection.
const SHEET_OPEN: usize = 0x534C4632;
fn sheet_class() -> Option<&'static HSTRING> {
    static PROP: OnceLock<Option<HSTRING>> = OnceLock::new();
    PROP.get_or_init(|| {
        if skipped() {
            return None;
        }
        Some(HSTRING::from(format!(
            "{}.Sheet.2",
            theme_class()?.to_string_lossy()
        )))
    })
    .as_ref()
}
pub(crate) fn activated(h: HWND) {
    use windows::Win32::{
        Foundation::HANDLE, System::SystemInformation::GetTickCount64,
        UI::WindowsAndMessaging::SetPropW,
    };
    if let Some(name) = sheet_class() {
        unsafe {
            let tick = GetTickCount64().max(1) as usize;
            let _ = SetPropW(h, name, Some(HANDLE(tick as *mut _)));
        }
    }
}
pub(crate) fn unmark(h: HWND) {
    moves::unmark(h);
    if let Some(name) = sheet_class() {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::RemovePropW(h, name);
        }
    }
}
fn unpack(batch: &[u16]) -> Option<Vec<PathBuf>> {
    if batch.is_empty() || batch.len() > MAX_UNITS {
        return None;
    }
    let mut files = vec![];
    for item in batch.split(|&c| c == 0) {
        if files.len() >= 512 {
            return None;
        }
        let path = request(item, false)??;
        if crate::notes::is_text(&path) {
            request(item, true)??;
        }
        files.push(path);
    }
    Some(files)
}
// A forwarded selection can outlive the targeted frame, or arrive just
// as it hands off. Keep the selection together and never forward in a loop.
pub fn open_separately(paths: Vec<PathBuf>) -> std::io::Result<()> {
    std::process::Command::new(std::env::current_exe()?)
        .arg("--new-window")
        .args(paths)
        .spawn()
        .map(drop)
}
pub fn join_existing(paths: &[PathBuf]) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let Some(name) = sheet_class() else {
        return false;
    };
    let Some(first) = paths.first() else {
        return false;
    };
    if crate::settings::Settings::load().separate_window(first) {
        return false;
    }
    let mut batch = Vec::new();
    for path in paths {
        if !batch.is_empty() {
            batch.push(0);
        }
        batch.extend(path.as_os_str().encode_wide());
        if batch.len() > MAX_UNITS {
            return false;
        }
    }
    if unpack(&batch).is_none() {
        return false;
    }
    let mut newest = 0;
    let mut target = None;
    unsafe {
        let mut prev = None;
        while let Ok(h) = FindWindowExW(None, prev, PCWSTR::null(), PCWSTR::null()) {
            prev = Some(h);
            let time = GetPropW(h, name).0 as usize;
            if time <= newest || !IsWindowVisible(h).as_bool() || crate::mixed::parked(h) {
                continue;
            }
            if let Some(pid) = peer_pid(h) {
                newest = time;
                target = Some((h, pid));
            }
        }
        let Some((to, pid)) = target else {
            return false;
        };
        let Some(sender) = message_window(w!("STATIC")) else {
            return false;
        };
        let data = COPYDATASTRUCT {
            dwData: SHEET_OPEN,
            cbData: (batch.len() * 2) as u32,
            lpData: batch.as_mut_ptr().cast(),
        };
        let _ = AllowSetForegroundWindow(pid);
        let mut answer = 0;
        let result = SendMessageTimeoutW(
            to,
            WM_COPYDATA,
            WPARAM(sender.0 as usize),
            LPARAM(&data as *const _ as isize),
            SMTO_ABORTIFHUNG,
            1000,
            Some(&mut answer),
        );
        let _ = DestroyWindow(sender);
        result.0 != 0 && answer == 1
    }
}
// WM_COPYDATA owns the buffer only for this call. The UI consumes an owned
// copy outside the window procedure, never during a nested GPUI update.
pub(crate) unsafe fn accept_sheet(h: HWND, w: WPARAM, l: LPARAM) -> LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let reject = LRESULT(0);
    if l.0 == 0 {
        return reject;
    }
    unsafe {
        let d = &*(l.0 as *const COPYDATASTRUCT);
        if let Some(result) = moves::receive(h, w, d) {
            return result;
        }
        if !ACCEPTING.load(Ordering::SeqCst)
            || sheet_class().is_none()
            || d.dwData != SHEET_OPEN
            || d.cbData as usize > MAX_UNITS * 2
            || !d.cbData.is_multiple_of(2)
            || crate::mixed::parked(h)
            || !IsWindowVisible(h).as_bool()
            || !windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(h).as_bool()
            || peer_pid(HWND(w.0 as *mut _)).is_none()
        {
            return reject;
        }
        let ptr = d.lpData.cast::<u16>();
        if ptr.is_null() || !ptr.is_aligned() {
            return reject;
        }
        let Some(paths) = unpack(std::slice::from_raw_parts(ptr, d.cbData as usize / 2)) else {
            return reject;
        };
        let queued = THEME_SENDER
            .get()
            .is_some_and(|tx| tx.try_send(News::Open(h.0 as isize, paths)).is_ok());
        if queued {
            let _ = PostMessageW(Some(h), WM_NULL, WPARAM(0), LPARAM(0));
        }
        LRESULT(queued as isize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_is_atomic_and_local_notes_only() {
        let files = |s: &str| unpack(&s.encode_utf16().collect::<Vec<_>>());
        let group = files("C:\\Guide.pdf\0D:\\New note.txt\0C:\\Photo.jpg").unwrap();
        assert_eq!(group.len(), 3);
        assert_eq!(group[1], PathBuf::from(r"D:\New note.txt"));
        for invalid in [
            "",
            "C:\\One.txt\0",
            "C:\\One.jpg\0foo.pdf",
            "\\\\server\\data\\one.txt",
            "--note",
        ] {
            assert!(files(invalid).is_none());
        }
    }
}
