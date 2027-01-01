//! One plain-text note per process, independent of PDFium and the reader's lifetime.
//! The thread owns exactly one editor. No Rust pointers escape into HWND user data.
mod chrome;
mod find;
mod material;
mod storage;
mod tasks;

use crate::theme::{self, Kind, tokens};
use std::cell::{Cell, OnceCell, RefCell};
use std::path::{Path, PathBuf};
use storage::Document;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::UI::Controls::{EM_EMPTYUNDOBUFFER, EM_SETMODIFY, EM_SETSEL, RichEdit::*, WM_MOUSELEAVE};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

const HIDE_TOOLS: usize = 301;
const REFRESH_GLASS: usize = 302;
const NEW: usize = 101;
const OPEN: usize = 102;
const SAVE: usize = 103;
const SAVE_AS: usize = 104;
const PIN: usize = 105;
const OPACITY: usize = 106;
const CLEAN: usize = 107;
const MORE: usize = 108;
const MINIMIZE: usize = 109;
const CLOSE: usize = 110;
const BIGGER: usize = 111;
const SMALLER: usize = 112;
const RESET: usize = 113;
const FIND: usize = 114;
const PREV: usize = 115;
const NEXT: usize = 116;
const DISMISS: usize = 117;
const TASK: usize = 118;
const EDIT: usize = 200;
const QUERY: usize = 201;
const CLASS: PCWSTR = w!("SkyleafNote");

pub fn is_text(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ["txt", "log", "md"].iter().any(|kind| ext.eq_ignore_ascii_case(kind)))
}

pub fn launch(path: Option<&Path>) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--note");
    if let Some(path) = path {
        if !is_text(path) {
            return Err("Choose a .txt, .md or .log file.".into());
        }
        cmd.arg(path);
    }
    cmd.spawn().map(|_| ()).map_err(|e| format!("Couldn’t open a note.\n\n{e}"))
}

fn error(owner: Option<HWND>, reason: &str) {
    unsafe {
        MessageBoxW(owner, &HSTRING::from(reason), w!("Skyleaf Notes"), MB_ICONERROR | MB_OK);
    }
}

struct Note {
    hwnd: HWND,
    edit: HWND,
    find: HWND,
    finding: Cell<bool>,
    missing: Cell<bool>,
    path: RefCell<Option<PathBuf>>,
    doc: RefCell<Document>,
    palette: tokens::Palette,
    icon: HICON,
    pinned: Cell<bool>,
    pin_notice: Cell<bool>,
    alpha: Cell<u8>,
    pin_alpha: Cell<u8>,
    clean: Cell<bool>,
    glass: bool,
    kind: Kind,
    paper: RefCell<Option<crate::dib::Dib>>,
    revealed: Cell<bool>,
    zoom: Cell<i32>,
    dirty: Cell<bool>,
    modal: Cell<bool>,
    hover: Cell<usize>,
    pressed: Cell<usize>,
}

thread_local! { static NOTE: OnceCell<Note> = const { OnceCell::new() }; }

pub fn run(path: Option<PathBuf>) {
    let _com = crate::dialog::ComScope::new();
    let doc = match path.as_deref() {
        Some(path) => match Document::load(path) {
            Ok(doc) => doc,
            Err(e) => {
                error(None, &e);
                return;
            }
        },
        None => Document::blank(),
    };
    if let Err(e) = start(path, doc) {
        error(None, &e);
    }
}

fn start(path: Option<PathBuf>, doc: Document) -> Result<(), String> {
    let prefs = crate::settings::Settings::load();
    let kind = theme::kind_for(prefs.theme, crate::backdrop::system_light());
    let palette = match kind {
        Kind::Light => tokens::LIGHT,
        Kind::Dark => tokens::DARK,
        Kind::Oled => tokens::OLED,
    };
    let failed = |e: windows::core::Error| format!("Couldn’t start the text editor.\n\n{e}");
    unsafe {
        // Keep the registered control class loaded for this process's lifetime.
        LoadLibraryExW(w!("msftedit.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).map_err(failed)?;
        let instance = HINSTANCE(GetModuleHandleW(None).map_err(failed)?.0);
        let icon = LoadIconW(Some(instance), PCWSTR(1 as *const u16)).map_err(failed)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance,
            hIcon: icon,
            hCursor: LoadCursorW(None, IDC_ARROW).map_err(failed)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err("Couldn’t create a note window.".into());
        }
        let glass = crate::backdrop::transparency_on() && kind != Kind::Oled;
        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
            CLASS,
            w!("Skyleaf Notes"),
            WS_OVERLAPPEDWINDOW | if glass { WINDOW_STYLE(0) } else { WS_CLIPCHILDREN },
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            540,
            390,
            None,
            None,
            Some(instance),
            None,
        )
        .map_err(failed)?;
        let edit = CreateWindowExW(
            if glass { WS_EX_TRANSPARENT } else { WINDOW_EX_STYLE::default() },
            MSFTEDIT_CLASS,
            w!(""),
            WS_CHILD
                | WS_VISIBLE
                | WS_VSCROLL
                | WS_TABSTOP
                | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN | ES_NOHIDESEL) as u32),
            0,
            0,
            1,
            1,
            Some(hwnd),
            Some(HMENU(EDIT as *mut _)),
            Some(instance),
            None,
        )
        .map_err(failed)?;
        let find = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            MSFTEDIT_CLASS,
            w!(""),
            WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            0,
            0,
            1,
            1,
            Some(hwnd),
            Some(HMENU(QUERY as *mut _)),
            Some(instance),
            None,
        )
        .map_err(failed)?;
        let note = Note {
            find,
            finding: Cell::new(false),
            missing: Cell::new(false),
            hwnd,
            edit,
            doc: RefCell::new(doc),
            path: RefCell::new(path),
            palette,
            icon,
            pinned: Cell::new(false),
            pin_notice: Cell::new(false),
            alpha: Cell::new(100),
            pin_alpha: Cell::new(if prefs.ghost { prefs.pin_opacity } else { 100 }),
            clean: Cell::new(true),
            glass,
            kind,
            paper: RefCell::new(None),
            revealed: Cell::new(false),
            zoom: Cell::new(100),
            dirty: Cell::new(false),
            modal: Cell::new(false),
            hover: Cell::new(0),
            pressed: Cell::new(0),
        };
        note.init_text()?;
        note.title();
        NOTE.with(|n| {
            let _ = n.set(note);
        });
        chrome::place(hwnd, kind);
        let _ = KillTimer(Some(hwnd), REFRESH_GLASS);
        NOTE.with(|n| {
            if let Some(n) = n.get() {
                n.refresh_paper();
            }
        });
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetFocus(Some(edit));
        NOTE.with(|n| {
            if let Some(n) = n.get() {
                n.reveal();
            }
        });
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.hwnd == edit && matches!(msg.message, WM_CHAR | WM_PASTE | WM_CUT) {
                NOTE.with(|n| {
                    if let Some(n) = n.get() {
                        n.hide_tools();
                    }
                });
            }
            if (msg.message == WM_KEYDOWN || (msg.message == WM_SYSKEYDOWN && msg.wParam.0 == 0x79))
                && (msg.hwnd == edit || msg.hwnd == hwnd || msg.hwnd == find)
            {
                let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                if GetKeyState(VK_MENU.0 as i32) >= 0 {
                    let cmd = if msg.wParam.0 == 0x1b {
                        NOTE.with(|n| match n.get() {
                            Some(n) if n.finding.get() => DISMISS,
                            Some(n) if n.clean.get() => CLEAN,
                            _ => 0,
                        })
                    } else if msg.hwnd == find && msg.wParam.0 == 0x0d {
                        if shift { PREV } else { NEXT }
                    } else {
                        shortcut(msg.wParam.0, ctrl, shift)
                    };
                    if cmd != 0 {
                        if msg.lParam.0 & (1 << 30) == 0 || matches!(cmd, BIGGER | SMALLER) {
                            NOTE.with(|n| {
                                if let Some(n) = n.get() {
                                    n.command(cmd);
                                }
                            });
                        }
                        continue;
                    }
                }
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

fn shortcut(key: usize, ctrl: bool, shift: bool) -> usize {
    match (ctrl, shift, key) {
        (true, false, 0x46) => FIND,
        (true, false, 0x0d) => TASK,
        (false, false, 0x72) => NEXT,
        (false, true, 0x72) => PREV,
        (true, false, 0x4e) => NEW,
        (true, false, 0x4f) => OPEN,
        (true, false, 0x53) => SAVE,
        (true, true, 0x53) | (false, false, 0x7b) => SAVE_AS,
        (true, true, 0x54) => PIN,
        (true, true, 0x46) => CLEAN,
        (true, true, 0x4f) => OPACITY,
        (true, false, 0x57) => CLOSE,
        (false, false, 0x79) => MORE,
        (true, _, 0xbb | 0x6b) => BIGGER,
        (true, _, 0xbd | 0x6d) => SMALLER,
        (true, false, 0x30 | 0x60) => RESET,
        _ => 0,
    }
}

impl Note {
    fn send(&self, msg: u32, w: usize, l: isize) -> isize {
        unsafe { SendMessageW(self.edit, msg, Some(WPARAM(w)), Some(LPARAM(l))).0 }
    }

    fn init_text(&self) -> Result<(), String> {
        if self.send(EM_SETTEXTMODE, TM_PLAINTEXT.0 as usize, 0) != 0 {
            return Err("Windows couldn’t enable plain text editing.".into());
        }
        self.send(EM_EXLIMITTEXT, 0, 8 * 1024 * 1024);
        self.send(EM_SETBKGNDCOLOR, 0, chrome::rgb(self.palette.surface).0 as isize);
        let mut format = CHARFORMATW {
            cbSize: size_of::<CHARFORMATW>() as u32,
            dwMask: CFM_FACE | CFM_COLOR | CFM_SIZE,
            crTextColor: chrome::rgb(self.palette.text),
            yHeight: 240,
            ..Default::default()
        };
        let mut face = [0; 32];
        for (slot, value) in face.iter_mut().zip("Segoe UI".encode_utf16()) {
            *slot = value;
        }
        format.szFaceName = face;
        self.send(EM_SETCHARFORMAT, 0, &format as *const _ as isize);
        unsafe {
            SendMessageW(self.find, EM_SETTEXTMODE, Some(WPARAM(TM_PLAINTEXT.0 as usize)), None);
            SendMessageW(self.find, EM_EXLIMITTEXT, None, Some(LPARAM(512)));
            SendMessageW(self.find, EM_SETBKGNDCOLOR, None, Some(LPARAM(chrome::rgb(self.palette.surface).0 as isize)));
            format.yHeight = 210;
            SendMessageW(self.find, EM_SETCHARFORMAT, None, Some(LPARAM(&format as *const _ as isize)));
            SendMessageW(self.find, EM_SETEVENTMASK, None, Some(LPARAM(ENM_CHANGE as isize)));
        }
        let doc = self.doc.borrow();
        if !doc.text.is_empty() {
            let body = HSTRING::from(doc.text.replace('\n', "\r"));
            unsafe { SetWindowTextW(self.edit, &body) }.map_err(|e| e.to_string())?;
            if self.text()? != doc.text {
                return Err("Windows could not display this file exactly. The original is unchanged.".into());
            }
        }
        // A little breathing room between baselines, including wrapped lines.
        let spacing = PARAFORMAT2 {
            Base: PARAFORMAT { cbSize: size_of::<PARAFORMAT2>() as u32, dwMask: PFM_LINESPACING, ..Default::default() },
            bLineSpacingRule: 5,
            dyLineSpacing: 24, // 1.2 lines in twentieths
            ..Default::default()
        };
        self.send(EM_SETSEL, 0, -1);
        self.send(EM_SETPARAFORMAT, 0, &spacing as *const _ as isize);
        self.send(EM_SETSEL, 0, 0);
        self.send(EM_EMPTYUNDOBUFFER, 0, 0);
        self.send(EM_SETMODIFY, 0, 0);
        self.send(EM_SETEVENTMASK, 0, ENM_CHANGE as isize);
        Ok(())
    }

    fn text(&self) -> Result<String, String> {
        let length = GETTEXTLENGTHEX { flags: GTL_PRECISE | GTL_NUMCHARS, codepage: 1200 };
        let n = self.send(EM_GETTEXTLENGTHEX, &length as *const _ as usize, 0);
        if !(0..=8 * 1024 * 1024).contains(&n) {
            return Err("Couldn’t read the full note.".into());
        }
        let mut buf = vec![0u16; n as usize + 1];
        let req = GETTEXTEX { cb: (buf.len() * 2) as u32, codepage: 1200, ..Default::default() };
        let got = self.send(EM_GETTEXTEX, &req as *const _ as usize, buf.as_mut_ptr() as isize);
        if got != n {
            return Err("Couldn’t read the full note. Nothing was saved.".into());
        }
        String::from_utf16(&buf[..n as usize])
            .map(|s| s.replace('\r', "\n"))
            .map_err(|_| "Incomplete Unicode character. Check your last edit.".into())
    }

    fn name(&self) -> String {
        self.path
            .borrow()
            .as_deref()
            .and_then(Path::file_name)
            .map_or_else(|| "Untitled".into(), |n| n.to_string_lossy().into_owned())
    }

    fn title(&self) {
        let marker = if self.dirty.get() { "*" } else { "" };
        let name = format!("{marker}{} – Skyleaf Notes", self.name());
        unsafe {
            let _ = SetWindowTextW(self.hwnd, &HSTRING::from(name));
        }
        self.repaint();
    }

    fn save(&self, choose: bool) -> bool {
        let mut path = self.path.borrow().clone();
        let text = match self.text() {
            Ok(text) => text,
            Err(e) => {
                error(Some(self.hwnd), &e);
                return false;
            }
        };
        let result = if let Some(file) = path.as_ref().filter(|_| !choose) {
            if !self.dirty.get() {
                return true;
            }
            self.doc.borrow_mut().save(file, &text)
        } else {
            let folder = path.as_deref().and_then(Path::parent).unwrap_or(Path::new(""));
            let name = if path.is_some() { self.name() } else { "Note.txt".into() };
            let Some(crate::forms::SaveTarget::Chosen { path: dest, expected }) =
                crate::dialog::save_text(self.hwnd.0 as isize, folder, &name)
            else {
                return false;
            };
            if !is_text(&dest) {
                error(Some(self.hwnd), "Save as a .txt, .md or .log file.");
                return false;
            }
            let result = self.doc.borrow_mut().save_as(&dest, &text, expected);
            path = Some(dest);
            result
        };
        if let Err(e) = result {
            error(Some(self.hwnd), &e);
            return false;
        }
        self.path.replace(path);
        self.send(EM_SETMODIFY, 0, 0);
        self.dirty.set(false);
        self.title();
        true
    }

    fn close(&self) {
        let changed = self.dirty.get() && !self.text().is_ok_and(|s| s == self.doc.borrow().text);
        let discard = if changed {
            let prompt = format!("Save changes to {}?", self.name());
            match unsafe {
                MessageBoxW(
                    Some(self.hwnd),
                    &HSTRING::from(prompt),
                    w!("Skyleaf Notes"),
                    MB_ICONQUESTION | MB_YESNOCANCEL,
                )
            } {
                IDYES => self.save(false),
                IDNO => true,
                _ => false,
            }
        } else {
            true
        };
        if discard {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }

    fn change_opacity(&self, amount: u8) {
        unsafe {
            let style = GetWindowLongW(self.hwnd, GWL_EXSTYLE) as u32;
            if amount == 100 && style & WS_EX_LAYERED.0 == 0 {
                return;
            }
            if style & WS_EX_LAYERED.0 == 0 {
                SetWindowLongW(self.hwnd, GWL_EXSTYLE, (style | WS_EX_LAYERED.0) as i32);
            }
            if SetLayeredWindowAttributes(self.hwnd, COLORREF(0), ((amount as u16 * 255 + 50) / 100) as u8, LWA_ALPHA)
                .is_ok()
            {
                self.alpha.set(amount);
                if self.pinned.get() {
                    self.pin_alpha.set(amount);
                }
            }
        }
    }

    fn command(&self, id: usize) {
        if self.modal.replace(true) {
            return;
        }
        self.pin_notice.set(false);
        if id != CLOSE {
            self.reveal();
        }
        match id {
            NEW => {
                if let Err(e) = launch(None) {
                    error(Some(self.hwnd), &e);
                }
            }
            OPEN => {
                if let Some(path) = crate::dialog::open_text(self.hwnd.0 as isize)
                    && let Err(e) = launch(Some(&path))
                {
                    error(Some(self.hwnd), &e);
                }
            }
            SAVE | SAVE_AS => {
                self.save(id == SAVE_AS);
            }
            PIN => {
                let on = !self.pinned.get();
                let z = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
                if unsafe { SetWindowPos(self.hwnd, Some(z), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) }
                    .is_ok()
                {
                    self.pinned.set(on);
                    self.pin_notice.set(self.clean.get());
                    self.change_opacity(if on && self.alpha.get() != 100 {
                        self.alpha.get()
                    } else if on {
                        self.pin_alpha.get()
                    } else {
                        100
                    });
                }
            }
            OPACITY => self.change_opacity(if self.alpha.get() <= 50 { 100 } else { self.alpha.get() - 10 }),
            CLEAN => {
                self.clean.set(!self.clean.get());
                self.refresh_paper();
                self.reveal();
                self.layout();
            }
            FIND => self.show_find(true),
            TASK => self.toggle_task(),
            NEXT | PREV => self.find_match(id == PREV, false),
            DISMISS => self.show_find(false),
            CLOSE => self.close(),
            MINIMIZE => unsafe {
                let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
            },
            MORE => {
                self.reveal();
                let choice = self.menu();
                self.modal.set(false);
                if choice != 0 {
                    self.command(choice);
                }
                return;
            }
            BIGGER | SMALLER | RESET => {
                let zoom = match id {
                    BIGGER => self.zoom.get() + 10,
                    SMALLER => self.zoom.get() - 10,
                    _ => 100,
                }
                .clamp(60, 300);
                if self.send(EM_SETZOOM, zoom as usize, 100) != 0 {
                    self.zoom.set(zoom);
                }
            }
            _ => {}
        }
        self.modal.set(false);
        if unsafe { IsWindow(Some(self.hwnd)) }.as_bool() {
            self.repaint();
        }
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCCALCSIZE {
        // Keep the native resize, snap and system menu, but draw one unified title row.
        if w.0 != 0 && unsafe { IsZoomed(hwnd) }.as_bool() {
            let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if unsafe { GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut m) }.as_bool() {
                unsafe {
                    (*(l.0 as *mut NCCALCSIZE_PARAMS)).rgrc[0] = m.rcWork;
                }
            }
        }
        return LRESULT(0);
    }
    let handled = NOTE.with(|n| n.get().filter(|n| n.hwnd == hwnd).and_then(|n| n.handle(msg, w, l)));
    handled.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, w, l) })
}

impl Note {
    fn handle(&self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let hwnd = self.hwnd;
        let point = || POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
        unsafe {
            match msg {
                WM_NCHITTEST => {
                    let mut pt = point();
                    let _ = ScreenToClient(hwnd, &mut pt);
                    return Some(LRESULT(self.hit(pt) as isize));
                }
                WM_GETMINMAXINFO => {
                    let min = &mut *(l.0 as *mut MINMAXINFO);
                    min.ptMinTrackSize = POINT { x: self.px(342), y: self.px(168) };
                }
                WM_DPICHANGED => {
                    let r = *(l.0 as *const RECT);
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    self.layout();
                }
                WM_SIZE if w.0 != SIZE_MINIMIZED as usize => self.layout(),
                WM_WINDOWPOSCHANGED if self.glass && self.clean.get() => {
                    let pos = &*(l.0 as *const WINDOWPOS);
                    if !pos.flags.contains(SWP_NOMOVE | SWP_NOSIZE) && !IsIconic(hwnd).as_bool() {
                        SetTimer(Some(hwnd), REFRESH_GLASS, 190, None);
                    }
                    return None;
                }
                WM_TIMER if w.0 == REFRESH_GLASS => {
                    let _ = KillTimer(Some(hwnd), REFRESH_GLASS);
                    if !IsIconic(hwnd).as_bool() {
                        self.refresh_paper();
                    }
                }
                WM_SETFOCUS => {
                    let _ = SetFocus(Some(self.edit));
                }
                WM_CONTEXTMENU if w.0 == self.edit.0 as usize => {
                    let mut pt = point();
                    if l.0 == -1 {
                        let _ = GetCaretPos(&mut pt);
                        let _ = ClientToScreen(self.edit, &mut pt);
                    }
                    self.edit_menu(pt);
                }
                WM_ERASEBKGND => {
                    if self.glass {
                        self.paper_background(HDC(w.0 as *mut _), self.bounds());
                    }
                    return Some(LRESULT(1));
                }
                WM_PAINT => {
                    let mut ps = PAINTSTRUCT::default();
                    let dc = BeginPaint(hwnd, &mut ps);
                    self.draw(dc);
                    let _ = EndPaint(hwnd, &ps);
                }
                WM_PRINTCLIENT => self.draw(HDC(w.0 as *mut _)),
                WM_NCMOUSEMOVE => {
                    if w.0 == HTCAPTION as usize {
                        self.reveal();
                    }
                    return None;
                }
                WM_TIMER if w.0 == HIDE_TOOLS => {
                    if self.pin_notice.replace(false) {
                        self.repaint();
                    }
                    if self.pressed.get() == 0 && !self.modal.get() {
                        let mut p = POINT::default();
                        let _ = GetCursorPos(&mut p);
                        let _ = ScreenToClient(hwnd, &mut p);
                        if self.button_at(p) == 0 {
                            self.hide_tools();
                        }
                    }
                }
                WM_MOUSEMOVE => {
                    self.reveal();
                    if self.pressed.get() == OPACITY {
                        if w.0 & 1 != 0 {
                            self.slide(point().x);
                        }
                        return Some(LRESULT(0));
                    }
                    let id = self.button_at(point());
                    if self.hover.replace(id) != id {
                        self.repaint();
                        let mut req = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: hwnd,
                            ..Default::default()
                        };
                        let _ = TrackMouseEvent(&mut req);
                    }
                }
                WM_MOUSELEAVE => {
                    self.hover.set(0);
                    self.repaint();
                }
                WM_LBUTTONDOWN => {
                    let id = if self.tools_visible() {
                        self.button_at(point())
                    } else {
                        self.reveal();
                        0
                    };
                    if id != 0 {
                        self.pressed.set(id);
                        SetCapture(hwnd);
                        self.reveal();
                        if id == OPACITY {
                            self.slide(point().x);
                        }
                    } else {
                        let _ = SetFocus(Some(self.edit));
                    }
                }
                WM_LBUTTONUP => {
                    let id = self.pressed.replace(0);
                    if GetCapture() == hwnd {
                        let _ = ReleaseCapture();
                    }
                    if id == OPACITY {
                        self.slide(point().x);
                    } else if id != 0 && id == self.button_at(point()) {
                        self.command(id);
                    }
                }
                WM_CAPTURECHANGED => self.pressed.set(0),
                WM_COMMAND if l.0 == self.find.0 as isize => {
                    if (w.0 >> 16) as u32 == EN_CHANGE {
                        self.find_match(false, true);
                    }
                }
                WM_COMMAND if l.0 == self.edit.0 as isize => match (w.0 >> 16) as u32 {
                    EN_CHANGE if !self.dirty.replace(true) => self.title(),
                    EN_MAXTEXT => error(Some(hwnd), "This note is full. Some of the text couldn’t be inserted."),
                    _ => {}
                },
                WM_COMMAND if l.0 == 0 => self.command(w.0 & 0xffff),
                WM_CLOSE => self.command(CLOSE),
                WM_QUERYENDSESSION if self.dirty.get() || self.modal.get() => return Some(LRESULT(0)),
                WM_DESTROY => PostQuitMessage(0),
                _ => return None,
            }
        }
        Some(LRESULT(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_extensions_are_explicit() {
        for name in ["Notes.TXT", "diary.Md", "test.log"] {
            assert!(is_text(Path::new(name)));
        }
        for name in ["picture.jpg", "paper.txt.pdf", "no extension"] {
            assert!(!is_text(Path::new(name)));
        }
    }

    #[test]
    fn note_keys_leave_typing_and_standard_edits_alone() {
        for c in b'A'..=b'Z' {
            assert_eq!(shortcut(c as usize, false, false), 0);
        }
        for c in b"ACVXYZ" {
            assert_eq!(shortcut(*c as usize, true, false), 0);
        }
        assert_eq!(shortcut(0x0d, true, false), TASK);
        assert_eq!(shortcut(0x0d, false, false), 0);
        assert_eq!(shortcut(0x53, true, false), SAVE);
        assert_eq!(shortcut(0x53, true, true), SAVE_AS);
        assert_eq!(shortcut(0x54, true, true), PIN);
    }
}
