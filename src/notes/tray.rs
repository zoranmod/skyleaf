//! One notification icon per UI thread. Notes register on launch. The viewer
//! registers only while it has hidden windows and shares the same native menu.
//! The owner is a hidden top-level window so it receives TaskbarCreated when
//! Explorer restarts. Notes never hide to an unregistered icon.
use super::*;
use std::rc::Rc;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_SELECT, NINF_KEY,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER, Shell_NotifyIconGetRect, Shell_NotifyIconW,
};

const OWNER: PCWSTR = w!("SkyleafNotesTray");
const CALLBACK: u32 = WM_APP + 7;
const RETRY: usize = 1;
const ID: u32 = 1;
const KEY_SELECTED: u32 = NIN_SELECT | NINF_KEY;
// Keep dynamic note IDs clear of the RichEdit command IDs used by the shared glyph renderer.
pub(super) const FIRST_NOTE: usize = 10_000;

#[derive(Clone, Copy)]
struct Tray {
    hwnd: HWND,
    viewer: bool,
    icon: HICON,
    created: u32,
    registered: bool,
    modern: bool,
    attempts: u8,
}

thread_local! {
    static TRAY:Cell<Option<Tray>>=const {Cell::new(None)};
    static CURRENT:Cell<HWND>=const {Cell::new(HWND(std::ptr::null_mut()))};
    static BUSY:Cell<bool>=const {Cell::new(false)};
}

pub(super) fn focused(hwnd: HWND) {
    CURRENT.set(hwnd);
}

pub(super) fn current() -> Option<Rc<Note>> {
    let notes = all();
    let available = |note: &&Rc<Note>| note.active_tab() && !note.modal.get();
    notes.iter().rev().filter(available).find(|n| n.hwnd.get() == CURRENT.get())
        .or_else(|| notes.iter().rev().find(available)).cloned()
}

pub(super) fn active() -> bool {
    TRAY.get().is_some_and(|t| t.registered)
}

pub(super) fn simulate() -> bool {
    cfg!(any(test, feature = "test-harness"))
        && std::env::var("SKYLEAF_NEW_WINDOW").as_deref() == Ok("1")
        && (std::env::var("SKYLEAF_NO_TRAY").as_deref() == Ok("simulate")
            || (std::env::var("SKYLEAF_NO_TRAY").as_deref() == Ok("1")
                && std::env::var("SKYLEAF_TEST_TRAY").as_deref() == Ok("1")))
}

pub(super) fn init(icon: HICON) -> bool {
    register_icon(icon, false)
}

pub(super) fn register_icon(icon: HICON, viewer: bool) -> bool {
    if TRAY.get().is_some() {
        return TRAY.get().is_some_and(|t| t.registered && t.viewer == viewer);
    }
    if !simulate() && matches!(std::env::var("SKYLEAF_NO_TRAY").as_deref(), Ok("1" | "simulate")) {
        return false;
    }
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return false;
        };
        let instance = HINSTANCE(module.0);
        let class =
            WNDCLASSW { hInstance: instance, lpfnWndProc: Some(procedure), lpszClassName: OWNER, ..Default::default() };
        let created = RegisterWindowMessageW(w!("TaskbarCreated"));
        if created == 0 || RegisterClassW(&class) == 0 {
            return false;
        }
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            OWNER,
            w!("Skyleaf Notes"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance),
            None,
        ) else {
            let _ = UnregisterClassW(OWNER, Some(instance));
            return false;
        };
        let tray = Tray { hwnd, viewer, icon, created, registered: false, modern: false, attempts: 0 };
        tray.register();
    }
    active()
}

pub(super) fn stop_viewer() {
    if !BUSY.get() && TRAY.get().is_some_and(|t| t.viewer) {
        shutdown();
    }
}

pub(super) fn shutdown() {
    if let Some(tray) = TRAY.take() {
        unsafe {
            let _ = KillTimer(Some(tray.hwnd), RETRY);
            if tray.registered && !simulate() {
                let _ = Shell_NotifyIconW(NIM_DELETE, &tray.data());
            }
            let _ = DestroyWindow(tray.hwnd);
            if let Ok(module) = GetModuleHandleW(None) {
                let _ = UnregisterClassW(OWNER, Some(HINSTANCE(module.0)));
            }
        }
    }
}

impl Tray {
    fn data(self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: ID,
            uCallbackMessage: CALLBACK,
            hIcon: self.icon,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            ..Default::default()
        };
        let label = if self.viewer { "Skyleaf" } else { "Skyleaf Notes" };
        for (dest, c) in data.szTip.iter_mut().zip(label.encode_utf16()) {
            *dest = c;
        }
        data
    }

    fn register(mut self) {
        let was_active = self.registered;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), RETRY);
            let mut data = self.data();
            self.registered = simulate()
                || Shell_NotifyIconW(NIM_ADD, &data).as_bool()
                || Shell_NotifyIconW(NIM_MODIFY, &data).as_bool();
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            self.modern = self.registered && (simulate() || Shell_NotifyIconW(NIM_SETVERSION, &data).as_bool());
            // Explorer can be slow to finish signing in. Keep the taskbar
            // fallback if the shell stays unavailable. No idle polling.
            if self.registered {
                self.attempts = 0;
            } else if !self.viewer && self.attempts < 4 {
                SetTimer(Some(self.hwnd), RETRY, 1000 << self.attempts, None);
                self.attempts += 1;
            }
        }
        TRAY.set(Some(self));
        if was_active && !self.registered {
            if self.viewer {
                viewer_tray::reveal_hidden();
            } else {
                reveal_hidden();
            }
        }
    }

    fn point(self, w: WPARAM) -> POINT {
        let mut pt = POINT { x: w.0 as i16 as i32, y: (w.0 >> 16) as i16 as i32 };
        if !self.modern || (pt.x == -1 && pt.y == -1) {
            unsafe {
                let id = NOTIFYICONIDENTIFIER {
                    cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
                    hWnd: self.hwnd,
                    uID: ID,
                    ..Default::default()
                };
                if self.modern
                    && let Ok(r) = Shell_NotifyIconGetRect(&id)
                {
                    pt = POINT { x: (r.left + r.right) / 2, y: r.top };
                } else {
                    let _ = GetCursorPos(&mut pt);
                }
            }
        }
        pt
    }

    fn click(self, menu: bool, w: WPARAM) {
        if self.viewer {
            viewer_tray::click(self.hwnd, self.point(w), menu);
            return;
        }
        let notes = all();
        if let Some(showing) = notes.iter().find(|n| n.modal.get()) {
            // Do not change tabs under a Save As dialog or an unsaved prompt.
            unsafe {
                let _ = SetForegroundWindow(GetLastActivePopup(showing.hwnd.get()));
            }
            return;
        }
        let Some(current) = notes
            .iter()
            .rev()
            .find(|n| n.hwnd.get() == CURRENT.get() && n.active_tab())
            .or_else(|| notes.iter().rev().find(|n| n.active_tab()))
        else {
            return;
        };
        if !menu {
            for note in notes.iter().filter(|n| n.active_tab() && !mixed_tabs::parked(n) && n.hwnd.get() != current.hwnd.get()) {
                unsafe {
                    if !IsWindowVisible(note.hwnd.get()).as_bool() {
                        let _ = ShowWindow(note.hwnd.get(), SW_SHOWNOACTIVATE);
                        note.update_rails();
                    }
                }
            }
            current.activate_tab();
            return;
        }
        let pt = self.point(w);
        // Let Windows scale the menu for the taskbar's monitor and dismiss
        // it when the user clicks in another application.
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, pt.x, pt.y, 0, 0, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE);
            let _ = SetForegroundWindow(self.hwnd);
        }
        let selected = current.tray_menu(self.hwnd, pt, &notes);
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        }
        // Dispatch only to windows that are still registered after the modal loop.
        let still_open = |target: &Rc<Note>| all().iter().any(|n| Rc::ptr_eq(n, target));
        match selected {
            NEW => {
                if let Err(reason) = requested_blank() {
                    error(None, &reason);
                }
            }
            FINDER | RESTORE_NOTES if still_open(current) => {
                current.activate_tab();
                current.command(selected);
            }
            CLOSE => {
                for note in notes.iter().filter(|n| n.active_tab()) {
                    if !still_open(note) {
                        continue;
                    }
                    let group = note.group.get();
                    note.activate_tab();
                    note.command(CLOSE);
                    if all().iter().any(|n| n.group.get() == group) {
                        break;
                    }
                }
            }
            i if i >= FIRST_NOTE => {
                if let Some(note) = notes.get(i - FIRST_NOTE).filter(|n| still_open(n)) {
                    note.activate_tab();
                }
            }
            _ => {}
        }
    }
}

/// Every selected frame already has a taskbar button when visible. If the
/// tray disappears, reveal hidden groups without activating inactive tabs.
fn reveal_hidden() {
    for note in all() {
        unsafe {
            if note.active_tab() && !mixed_tabs::parked(&note) && !IsWindowVisible(note.hwnd.get()).as_bool() {
                let _ = ShowWindow(note.hwnd.get(), SW_SHOWNOACTIVATE);
                note.update_rails();
            }
        }
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if let Some(mut tray) = TRAY.get().filter(|t| t.hwnd == hwnd) {
        if msg == tray.created {
            tray.attempts = 0;
            tray.register();
            return LRESULT(0);
        }
        match msg {
            WM_TIMER if w.0 == RETRY => {
                tray.register();
                return LRESULT(0);
            }
            WM_MEASUREITEM | WM_DRAWITEM | WM_ENTERIDLE => {
                if let Some(result) = viewer_tray_message(msg, w, l) {
                    return result;
                }
            }
            CALLBACK if tray.registered => {
                let event = l.0 as u32 & 0xffff;
                let open = match (tray.modern, event) {
                    (true, NIN_SELECT | KEY_SELECTED) | (_, WM_LBUTTONUP) => false,
                    (true, WM_CONTEXTMENU) | (false, WM_RBUTTONUP) => true,
                    _ => return LRESULT(0),
                };
                if !BUSY.replace(true) {
                    tray.click(open, w);
                    BUSY.set(false);
                    if tray.viewer {
                        viewer_tray::finish_menu();
                    }
                }
                return LRESULT(0);
            }
            WM_CLOSE => return LRESULT(0),
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}
