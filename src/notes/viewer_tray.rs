//! Viewer windows share one icon. The hidden list and all window operations
//! stay on the owning UI thread, including Explorer restart recovery.
use super::*;

#[derive(Clone)]
struct Entry {
    hwnd: isize,
    title: String,
}

thread_local! {
    static HIDDEN_WINDOWS: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn available() -> bool {
    match std::env::var("SKYLEAF_NO_TRAY").as_deref() {
        Ok("1" | "simulate") => tray::simulate(),
        _ => true,
    }
}

fn register() -> bool {
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return false };
        let (w, h) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        let resource = PCWSTR(std::ptr::without_provenance(1));
        let Ok(icon) = LoadImageW(Some(HINSTANCE(module.0)), resource, IMAGE_ICON, w, h, LR_SHARED) else {
            return false;
        };
        tray::register_icon(HICON(icon.0), true)
    }
}

pub(crate) fn hide(hwnd: isize, title: String) -> bool {
    let window = HWND(hwnd as *mut _);
    if !available() || !unsafe { IsWindow(Some(window)) }.as_bool() {
        return false;
    }
    if !register() {
        finish_menu();
        return false;
    }
    HIDDEN_WINDOWS.with_borrow_mut(|entries| {
        entries.retain(|e| e.hwnd != hwnd);
        entries.push(Entry { hwnd, title });
    });
    let _ = unsafe { ShowWindow(window, SW_HIDE) };
    if unsafe { IsWindowVisible(window) }.as_bool() {
        forget(hwnd);
        return false;
    }
    true
}

pub(crate) fn forget(hwnd: isize) {
    HIDDEN_WINDOWS.with_borrow_mut(|entries| entries.retain(|e| e.hwnd != hwnd));
    finish_menu();
}

pub(super) fn finish_menu() {
    if HIDDEN_WINDOWS.with_borrow(Vec::is_empty) {
        tray::stop_viewer();
    }
}

pub(crate) fn restore(hwnd: isize) {
    if !HIDDEN_WINDOWS.with_borrow(|entries| entries.iter().any(|e| e.hwnd == hwnd)) {
        return;
    }
    forget(hwnd);
    let window = HWND(hwnd as *mut _);
    unsafe {
        if IsWindow(Some(window)).as_bool() {
            let _ = ShowWindow(window, if IsIconic(window).as_bool() { SW_RESTORE } else { SW_SHOW });
            let _ = SetForegroundWindow(window);
        }
    }
}

pub(super) fn reveal_hidden() {
    let entries = HIDDEN_WINDOWS.take();
    for entry in entries {
        let window = HWND(entry.hwnd as *mut _);
        unsafe {
            if IsWindow(Some(window)).as_bool() {
                let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            }
        }
    }
    finish_menu();
}

pub(super) fn click(owner: HWND, anchor: POINT, menu: bool) {
    let entries = HIDDEN_WINDOWS.with_borrow(Clone::clone);
    if !menu && let [entry] = entries.as_slice() {
        restore(entry.hwnd);
        return;
    }
    unsafe {
        let _ = SetWindowPos(owner, None, anchor.x, anchor.y, 0, 0, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE);
        let _ = SetForegroundWindow(owner);
    }
    let titles: Vec<_> = entries.iter().map(|e| e.title.clone()).collect();
    let chosen = viewer_tray_menu(owner, anchor, &titles);
    unsafe {
        let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
    }
    if let Some(entry) = chosen.and_then(|i| entries.get(i)) {
        restore(entry.hwnd);
    }
}
