//! Each tab owns its native editor and undo history for its entire life.
//! The UI thread switches and groups windows without copying their text.
mod appearance;
mod autosave;
mod reminders;
mod scroll;
mod tabs;
mod tray;
mod voice;
use reminders::notebook;
pub use reminders::{reminders, remove_reminder, restore};
use std::rc::Rc;
mod chrome;
mod find;
mod glyph;
mod material;
mod storage;
mod tasks;

use crate::theme::{self, Kind, tokens};
use appearance::Appearance;
use std::cell::{Cell, RefCell};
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
const REMINDER: usize = 119;
const DETACH: usize = 120;
const NEXT_TAB: usize = 121;
const CLOSE_TAB: usize = 122;
const DRAFTS: usize = 123;
const VOICE: usize = 124;
const SPEAK: usize = 125;
const LANGUAGES: usize = 126;
const RESTORE_NOTES: usize = 135;
const THEME: usize = 130;
const THEME_FIRST: usize = 131;
const THEME_LAST: usize = THEME_FIRST + theme::CHOICES.len() - 1;
const AUTOSAVE: usize = 304;
const CHECKPOINT: usize = 306;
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
    appearance: Cell<Appearance>,
    icon: HICON,
    pinned: Cell<bool>,
    pin_notice: Cell<bool>,
    alpha: Cell<u8>,
    pin_alpha: Cell<u8>,
    clean: Cell<bool>,
    paper: RefCell<Option<crate::dib::Dib>>,
    revealed: Cell<bool>,
    zoom: Cell<i32>,
    dirty: Cell<bool>,
    auto_blocked: Cell<bool>,
    tab_delta: Cell<i32>,
    modal: Cell<bool>,
    hover: Cell<usize>,
    pressed: Cell<usize>,
    scroll: scroll::Scroll,
    key_focus: Cell<usize>,
    draft_saved: Cell<bool>,
    recovery: RefCell<Option<(PathBuf, Document)>>,
    group: Cell<usize>,
    selected: Cell<bool>,
    drag: Cell<Option<tabs::Drag>>,
    moving: Cell<bool>,
    kept: Cell<bool>,
    index_failed: Cell<bool>,
    untitled: usize,
}

thread_local! {
    // Clone the Rc before calling Windows: messages may run nested event loops.
    static WINDOWS: RefCell<Vec<Rc<Note>>> = const { RefCell::new(Vec::new()) };
}

fn all() -> Vec<Rc<Note>> {
    WINDOWS.with(|list| list.borrow().clone())
}

fn lookup(hwnd: HWND) -> Option<Rc<Note>> {
    WINDOWS.with(|list| list.borrow().iter().find(|n| n.hwnd == hwnd || n.edit == hwnd || n.find == hwnd).cloned())
}

pub fn report(reason: &str) {
    error(None, reason);
}
pub fn run(path: Option<PathBuf>) {
    run_files(path.into_iter().collect(), false);
}

pub fn run_files(mut paths: Vec<PathBuf>, startup: bool) {
    let _com = crate::dialog::ComScope::new();
    let requests = match crate::ipc::start_notes(&mut paths, startup) {
        crate::ipc::Start::Forwarded => return,
        crate::ipc::Start::First(rx) => Some(rx),
        crate::ipc::Start::Alone => None,
    };
    if let Err(e) = run_loop(paths, startup, requests)
        && !startup
    {
        error(None, &e);
    }
    tray::shutdown();
}

fn run_loop(
    mut paths: Vec<PathBuf>,
    startup: bool,
    requests: Option<flume::Receiver<crate::ipc::Request>>,
) -> Result<(), String> {
    let failed = |e: windows::core::Error| format!("Couldn’t start the text editor.\n\n{e}");
    unsafe {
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
        let themes = crate::ipc::listen_theme();
        tray::init(icon);
        let mut active: Option<Rc<Note>> = None;
        if startup {
            notebook::startup(&mut paths);
        } else if paths.is_empty() {
            notebook::open()?;
        }
        for path in paths {
            match create(Some(path), active.as_deref(), startup) {
                Ok(n) => {
                    if !startup {
                        active = Some(n);
                    }
                }
                Err(reason) => {
                    if !startup {
                        error(None, &reason);
                    }
                }
            }
        }
        if all().is_empty() {
            return Ok(());
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if let Some(rx) = &requests {
                while let Ok(p) = rx.try_recv() {
                    let result = if p.is_none() { notebook::open() } else { create(p, None, false).map(drop) };
                    if let Err(e) = result {
                        error(None, &e);
                    }
                }
            }
            if let Some(n) = lookup(msg.hwnd)
                && n.key_message(&msg)
            {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if themes.as_ref().is_some_and(|rx| rx.try_recv().is_ok()) {
                appearance::reload();
            }
        }
    }
    Ok(())
}

fn create(path: Option<PathBuf>, parent: Option<&Note>, startup: bool) -> Result<Rc<Note>, String> {
    if let Some(p) = path.as_ref() {
        if !is_text(p) {
            return Err("Open a .txt, .md or .log file.".into());
        }
        if let Some(open) =
            all().into_iter().find(|n| n.path.borrow().as_ref().is_some_and(|other| crate::forms::same_path(p, other)))
        {
            if !startup {
                open.activate_tab();
            }
            return Ok(open);
        }
    }
    let note = build_note(path, 0)?;
    if let Some(parent) = parent {
        note.join(parent);
    } else {
        note.restore_state();
        note.show_note(!startup);
    }
    Ok(note)
}

fn build_note(path: Option<PathBuf>, title: usize) -> Result<Rc<Note>, String> {
    let doc = match path.as_deref() {
        Some(p) => Document::load(p)?,
        None => Document::blank(),
    };
    let prefs = crate::settings::Settings::load();
    let appearance = Appearance::new(prefs.theme);
    // Also catch changes made before the listener started or by an older build.
    appearance.apply_all();
    let failed = |e: windows::core::Error| format!("Couldn’t create the text editor.\n\n{e}");
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None).map_err(failed)?.0);
        let icon = LoadIconW(Some(instance), PCWSTR(1 as *const u16)).map_err(failed)?;
        let hwnd = CreateWindowExW(
            if tray::active() { WS_EX_TOOLWINDOW } else { WS_EX_APPWINDOW },
            CLASS,
            w!("Skyleaf Notes"),
            WS_OVERLAPPEDWINDOW,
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
        let guard = Pending(hwnd);
        let edit = CreateWindowExW(
            // One background owner in every theme, including the solid fallback.
            WS_EX_TRANSPARENT,
            MSFTEDIT_CLASS,
            w!(""),
            WS_CHILD
                | WS_VISIBLE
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
        if !scroll::attach(edit) {
            return Err("Couldn’t start note scrolling.".into());
        }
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
        let path_is_none = path.is_none();
        let draft = path.as_deref().is_some_and(autosave::is_draft);
        let note = Note {
            find,
            finding: Cell::new(false),
            missing: Cell::new(false),
            hwnd,
            edit,
            doc: RefCell::new(doc),
            path: RefCell::new(path),
            appearance: Cell::new(appearance),
            icon,
            pinned: Cell::new(false),
            pin_notice: Cell::new(false),
            alpha: Cell::new(100),
            pin_alpha: Cell::new(if prefs.ghost { prefs.pin_opacity } else { 100 }),
            clean: Cell::new(true),
            paper: RefCell::new(None),
            revealed: Cell::new(false),
            zoom: Cell::new(100),
            dirty: Cell::new(false),
            auto_blocked: Cell::new(false),
            tab_delta: Cell::new(0),
            modal: Cell::new(false),
            hover: Cell::new(0),
            pressed: Cell::new(0),
            scroll: Default::default(),
            key_focus: Cell::new(0),
            draft_saved: Cell::new(draft),
            recovery: RefCell::new(None),
            group: Cell::new(tabs::new_id()),
            selected: Cell::new(true),
            drag: Cell::new(None),
            moving: Cell::new(false),
            kept: Cell::new(false),
            index_failed: Cell::new(false),
            untitled: if path_is_none || draft { tabs::next_title(title) } else { 0 },
        };
        let note = Rc::new(note);
        note.init_text()?;
        note.title();
        WINDOWS.with(|ns| ns.borrow_mut().push(note.clone()));
        std::mem::forget(guard);
        chrome::place(hwnd, appearance.kind);
        let _ = KillTimer(Some(hwnd), REFRESH_GLASS);
        Ok(note)
    }
}

// Release partially constructed windows when a child creation fails.
struct Pending(HWND);
impl Drop for Pending {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

impl Note {
    fn show_note(&self, focus: bool) {
        self.refresh_paper();
        unsafe {
            let _ = ShowWindow(self.hwnd, if focus { SW_SHOW } else { SW_SHOWNOACTIVATE });
            self.set_pin(self.pinned.get());
            if focus {
                let _ = SetFocus(Some(self.edit));
                self.reveal();
            }
        }
    }

    fn key_message(&self, msg: &MSG) -> bool {
        if self.modal.get() {
            return false;
        }
        if msg.hwnd == self.edit && matches!(msg.message, WM_CHAR | WM_PASTE | WM_CUT) {
            self.hide_tools();
        }
        if msg.message != WM_KEYDOWN && !(msg.message == WM_SYSKEYDOWN && msg.wParam.0 == 0x79) {
            return false;
        }
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) < 0 };
        if down(VK_MENU) {
            return false;
        }
        let (key, ctrl, shift) = (msg.wParam.0, down(VK_CONTROL), down(VK_SHIFT));
        let repeated = msg.lParam.0 & (1 << 30) != 0;
        let focus = self.key_focus.get();
        if key == 0x75 || focus != 0 && !ctrl {
            if focus != 0 && matches!(key, 0x1b | 0x75) {
                self.key_focus.set(0);
                self.repaint();
                unsafe {
                    let _ = SetFocus(Some(self.edit));
                }
            } else if key == 0x75 || key == 9 || matches!(key, 0x25 | 0x27) && focus != OPACITY {
                self.reveal();
                let ids = self.toolbar_order();
                if !ids.is_empty() {
                    let i = ids.iter().position(|&x| x == focus);
                    let prev = shift || key == 0x25;
                    let next = i.map_or(if prev { ids.len() - 1 } else { 0 }, |i| {
                        if prev { (i + ids.len() - 1) % ids.len() } else { (i + 1) % ids.len() }
                    });
                    self.key_focus.set(ids[next]);
                    self.repaint();
                }
            } else if focus == OPACITY && matches!(key, 0x25 | 0x27 | 0x24 | 0x23) {
                self.change_opacity(match key {
                    0x25 => self.alpha.get().saturating_sub(5).max(50),
                    0x27 => (self.alpha.get() + 5).min(100),
                    0x24 => 50,
                    _ => 100,
                });
                self.repaint();
                self.remember();
            } else if matches!(key, 13 | 32) && !repeated {
                self.key_focus.set(0);
                self.command(focus);
            } else if !matches!(key, 0x10 | 0x11 | 0x12) {
                self.key_focus.set(0);
                self.repaint();
                return false;
            }
            return true;
        }
        if ctrl && key == 9 {
            self.next_tab(shift);
            return true;
        }
        let cmd = if key == 0x1b {
            if self.finding.get() {
                DISMISS
            } else if self.clean.get() {
                CLEAN
            } else {
                0
            }
        } else if msg.hwnd == self.find && key == 13 {
            if shift { PREV } else { NEXT }
        } else {
            shortcut(key, ctrl, shift)
        };
        if cmd == 0 {
            return false;
        }
        if !repeated || matches!(cmd, BIGGER | SMALLER) {
            self.command(cmd);
        }
        true
    }
}

fn shortcut(key: usize, ctrl: bool, shift: bool) -> usize {
    match (ctrl, shift, key) {
        (true, false, 0x46) => FIND,
        (true, false, 0x0d) => TASK,
        (false, false, 0x72) => NEXT,
        (false, true, 0x72) => PREV,
        (true, false, 0x4e) => NEW,
        (true, true, 0x4e) => DETACH,
        (true, false, 0x4f) => OPEN,
        (true, false, 0x53) => SAVE,
        (true, true, 0x53) | (false, false, 0x7b) => SAVE_AS,
        (true, true, 0x54) => PIN,
        (true, true, 0x46) => CLEAN,
        (true, true, 0x4f) => OPACITY,
        (true, false, 0x57) => CLOSE_TAB,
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
        self.send(EM_EXLIMITTEXT, 0, storage::MAX_BYTES as isize);
        self.send(EM_SETBKGNDCOLOR, 0, chrome::rgb(self.palette().surface).0 as isize);
        let mut format = CHARFORMATW {
            cbSize: size_of::<CHARFORMATW>() as u32,
            dwMask: CFM_FACE | CFM_COLOR | CFM_SIZE,
            crTextColor: chrome::rgb(self.palette().text),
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
            SendMessageW(
                self.find,
                EM_SETBKGNDCOLOR,
                None,
                Some(LPARAM(chrome::rgb(self.palette().surface).0 as isize)),
            );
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
        self.send(EM_SETEVENTMASK, 0, (ENM_CHANGE | ENM_SCROLL) as isize);
        Ok(())
    }

    fn text(&self) -> Result<String, String> {
        let length = GETTEXTLENGTHEX { flags: GTL_PRECISE | GTL_NUMCHARS, codepage: 1200 };
        let n = self.send(EM_GETTEXTLENGTHEX, &length as *const _ as usize, 0);
        if !(0..=storage::MAX_BYTES as isize).contains(&n) {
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
        if self.draft_saved.get() {
            return format!("Note {}", self.untitled);
        }
        self.path.borrow().as_deref().and_then(Path::file_name).map_or_else(
            || if self.untitled <= 1 { "Untitled".into() } else { format!("Untitled {}", self.untitled) },
            |n| n.to_string_lossy().into_owned(),
        )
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
        if self.path.borrow().is_none() || self.draft_saved.get() {
            self.flush_note(false);
        }
        let mut path = self.path.borrow().clone();
        let choose = choose || self.recovery.borrow().is_some();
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
            let internal = self.draft_saved.get() || path.is_none();
            let folder =
                if internal { Path::new("") } else { path.as_deref().and_then(Path::parent).unwrap_or(Path::new("")) };
            let name = if self.draft_saved.get() {
                format!("{}.txt", self.name())
            } else if path.is_some() {
                self.name()
            } else {
                "Note.txt".into()
            };
            let Some(crate::forms::SaveTarget::Chosen { path: dest, expected }) =
                crate::dialog::save_text(self.hwnd.0 as isize, folder, &name)
            else {
                return false;
            };
            if !is_text(&dest) {
                error(Some(self.hwnd), "Save as a .txt, .md or .log file.");
                return false;
            }
            // Exporting a notebook tab does not move its working copy or make
            // the exported file a target for subsequent automatic saves.
            if internal && !self.dirty.get() && self.recovery.borrow().is_none() && !self.auto_blocked.get() {
                if all().iter().any(|n| n.path.borrow().as_ref().is_some_and(|p| crate::forms::same_path(&dest, p))) {
                    error(Some(self.hwnd), "Choose a file that isn't open in Notes.");
                    return false;
                }
                let result = self.doc.borrow().save_copy(&dest, &text, expected);
                if let Err(e) = result {
                    error(Some(self.hwnd), &e);
                    return false;
                }
                return true;
            }
            let result = self.doc.borrow_mut().save_as(&dest, &text, expected);
            path = Some(dest);
            result
        };
        if let Err(e) = result {
            error(Some(self.hwnd), &e);
            return false;
        }
        let previous = self.path.replace(path);
        if let Some(old) = previous
            && let Some(new) = self.path.borrow().clone()
            && !crate::forms::same_path(&old, &new)
        {
            if self.kept.get() {
                notebook::forget(&old);
            }
            if self.draft_saved.get()
                && let Err(e) = self.move_draft_reminder(&old, new)
            {
                error(Some(self.hwnd), &e);
            }
        }
        self.auto_blocked.set(false);
        self.draft_saved.set(self.path.borrow().as_deref().is_some_and(autosave::is_draft));
        self.recovery.take();
        self.send(EM_SETMODIFY, 0, 0);
        self.dirty.set(false);
        self.title();
        self.remember();
        true
    }

    fn confirm_close(&self) -> bool {
        self.flush_note(false);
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
        discard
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

    /// A frame returning from a hidden tab can accept HWND_TOPMOST without
    /// gaining WS_EX_TOPMOST. Reset that stale order once and check the HWND.
    fn set_pin(&self, on: bool) -> bool {
        let topmost = || unsafe { GetWindowLongW(self.hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 };
        let order = |z| unsafe {
            SetWindowPos(self.hwnd, Some(z), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE).is_ok()
        };
        if topmost() != on {
            if on {
                if order(HWND_TOPMOST) && !topmost() && order(HWND_NOTOPMOST) {
                    order(HWND_TOPMOST);
                }
            } else {
                order(HWND_NOTOPMOST);
            }
        }
        self.pinned.set(topmost());
        self.pinned.get() == on
    }

    fn command(&self, id: usize) {
        if self.modal.replace(true) {
            return;
        }
        self.key_focus.set(0);
        self.pin_notice.set(false);
        if id != CLOSE {
            self.reveal();
        }
        match id {
            NEW => {
                if let Err(e) = create(None, Some(self), false) {
                    error(Some(self.hwnd), &e);
                }
            }
            OPEN | DRAFTS => {
                let path = if id == DRAFTS {
                    autosave::draft_folder().and_then(|p| crate::dialog::drafts(self.hwnd.0 as isize, &p))
                } else {
                    crate::dialog::open_text(self.hwnd.0 as isize)
                };
                if let Some(path) = path
                    && let Err(e) = create(Some(path), Some(self), false)
                {
                    error(Some(self.hwnd), &e);
                }
            }
            RESTORE_NOTES => {
                if let Err(e) = notebook::open() {
                    error(Some(self.hwnd), &e);
                }
            }
            VOICE => self.voice_typing(),
            DETACH => self.detach(None),
            NEXT_TAB => self.next_tab(false),
            REMINDER => {
                if let Err(e) = self.toggle_reminder() {
                    error(Some(self.hwnd), &e);
                }
            }
            CLOSE_TAB => self.close_tabs(false),
            SAVE | SAVE_AS => {
                self.save(id == SAVE_AS || self.draft_saved.get());
            }
            PIN => {
                let on = !self.pinned.get();
                if self.set_pin(on) {
                    self.pin_notice.set(self.clean.get());
                    if on && self.alpha.get() == 100 {
                        self.change_opacity(self.pin_alpha.get());
                    }
                } else {
                    error(Some(self.hwnd), "Windows couldn’t change Always on top. Try again.");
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
            CLOSE => self.close_tabs(true),
            MINIMIZE => unsafe {
                let _ = ShowWindow(self.hwnd, if tray::active() { SW_HIDE } else { SW_MINIMIZE });
            },
            THEME_FIRST..=THEME_LAST => self.choose_theme(theme::CHOICES[id - THEME_FIRST]),
            MORE | THEME => {
                self.reveal();
                let choice = if id == THEME { self.theme_menu() } else { self.menu() };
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
        if matches!(id, PIN | CLEAN | OPACITY | BIGGER | SMALLER | RESET | REMINDER) {
            self.remember();
        }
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
    let handled = lookup(hwnd).filter(|n| n.hwnd == hwnd).and_then(|n| n.handle(msg, w, l));
    handled.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, w, l) })
}

impl Note {
    fn handle(&self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        if self.tab_event(msg, w, l) || self.scroll_event(msg, w, l) {
            return Some(LRESULT((msg == WM_MOVING) as isize));
        }
        let hwnd = self.hwnd;
        let point = || POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
        unsafe {
            match msg {
                WM_MEASUREITEM | WM_DRAWITEM => return self.menu_item_message(msg, w, l),
                WM_TIMER if matches!(w.0, AUTOSAVE | CHECKPOINT) => {
                    if !self.modal.get() {
                        self.flush_note(true);
                    }
                }
                WM_SYSCOMMAND if w.0 & 0xfff0 == SC_MINIMIZE as usize && tray::active() => {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                WM_NCHITTEST => {
                    let mut pt = point();
                    let _ = ScreenToClient(hwnd, &mut pt);
                    let hit = self.hit(pt);
                    return Some(LRESULT(
                        if hit == HTCAPTION && self.hit_tab(pt).is_some() { HTCLIENT } else { hit } as isize
                    ));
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
                WM_SETTINGCHANGE | WM_THEMECHANGED => {
                    // Coalesce the series of notifications Windows sends for a theme switch.
                    if self.selected.get() {
                        SetTimer(Some(hwnd), appearance::REFRESH, 80, None);
                    }
                    return None;
                }
                WM_TIMER if w.0 == appearance::REFRESH => {
                    let _ = KillTimer(Some(hwnd), appearance::REFRESH);
                    appearance::reload();
                }
                WM_SIZE if w.0 != SIZE_MINIMIZED as usize => self.layout(),
                WM_WINDOWPOSCHANGED if self.appearance.get().glass && self.clean.get() => {
                    let pos = &*(l.0 as *const WINDOWPOS);
                    if self.selected.get() && !pos.flags.contains(SWP_NOMOVE | SWP_NOSIZE) && !IsIconic(hwnd).as_bool()
                    {
                        SetTimer(Some(hwnd), REFRESH_GLASS, 190, None);
                    }
                    return None;
                }
                WM_TIMER if w.0 == REFRESH_GLASS => {
                    let _ = KillTimer(Some(hwnd), REFRESH_GLASS);
                    if self.selected.get() && IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
                        self.refresh_paper();
                    }
                }
                WM_SETFOCUS => {
                    tray::focused(self.hwnd);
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
                    self.paper_background(HDC(w.0 as *mut _), self.bounds());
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
                    if self.pressed.get() == 0
                        && self.key_focus.get() == 0
                        && self.drag.get().is_none()
                        && !self.modal.get()
                    {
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
                    self.key_focus.set(0);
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
                        self.remember();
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
                    EN_CHANGE => {
                        let draft = self.draft_saved.get() || self.path.borrow().is_none();
                        if !self.dirty.replace(true) {
                            self.title();
                            // Continuous typing keeps moving the idle deadline.
                            // Start a separate timer only on the first edit.
                            if draft {
                                SetTimer(Some(hwnd), CHECKPOINT, 3000, None);
                            }
                        }
                        SetTimer(Some(hwnd), AUTOSAVE, if draft { 420 } else { 900 }, None);
                    }
                    EN_KILLFOCUS
                        if !self.modal.get()
                            && self.dirty.get()
                            && (self.draft_saved.get() || self.path.borrow().is_none()) =>
                    {
                        self.flush_note(false)
                    }
                    EN_MAXTEXT => {
                        self.auto_blocked.set(true);
                        let _ = KillTimer(Some(hwnd), AUTOSAVE);
                        let _ = KillTimer(Some(hwnd), CHECKPOINT);
                        if !self.modal.replace(true) {
                            error(
                                Some(hwnd),
                                "This note is full. Some text may be missing. Autosave is paused until you review and save your changes.",
                            );
                            self.modal.set(false);
                        }
                    }
                    _ => {}
                },
                WM_COMMAND if l.0 == 0 => self.command(w.0 & 0xffff),
                WM_CLOSE => self.command(CLOSE),
                WM_QUERYENDSESSION => {
                    if !self.modal.get() {
                        self.flush_note(false);
                        self.remember();
                    }
                    return Some(LRESULT((!self.dirty.get() && !self.modal.get()) as isize));
                }
                WM_DESTROY => {
                    let empty = WINDOWS.with(|ns| {
                        let mut ns = ns.borrow_mut();
                        ns.retain(|n| n.hwnd != hwnd);
                        ns.is_empty()
                    });
                    if empty {
                        crate::ipc::accept(false);
                        PostQuitMessage(0);
                    }
                }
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
        assert_eq!(shortcut(0x4e, true, false), NEW);
        assert_eq!(shortcut(0x4e, true, true), DETACH);
        assert_eq!(shortcut(0x57, true, false), CLOSE_TAB);
    }
}
