//! Each tab owns its native editor and undo history for its entire life.
//! The UI thread switches and groups windows without copying their text.
mod appearance;
mod autosave;
mod canvas;
mod finder;
mod reminders;
mod scroll;
mod sizing;
mod tabs;
mod tray;
mod mixed_tabs;
mod moves;
pub use mixed_tabs::{mixed_start, paired_notes};
pub(crate) mod viewer_tray;
mod voice;
use reminders::notebook;
pub use reminders::{at_login, reminders, remove_reminder, restore};
use std::rc::Rc;
pub(crate) mod chrome;
mod find;
pub(crate) use chrome::menu::{viewer_tray_menu, viewer_tray_message};
pub(crate) mod glyph;
pub(crate) mod material;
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

const REFRESH_GLASS: usize = 302;
const NEW: usize = 101;
const OPEN: usize = 102;
const SAVE: usize = 103;
const SAVE_AS: usize = 104;
const PIN: usize = 105;
const OPACITY: usize = 106;
const MORE: usize = 108;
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
const CLOSE_TAB: usize = 122;
const FINDER: usize = 123;
const TEXT_SIZE: usize = 121;
const UNDO: usize = 107;
const VOICE: usize = 124;
const SPEAK: usize = 125;
const LANGUAGES: usize = 126;
const RESTORE_NOTES: usize = 135;
const FIT_CONTENT: usize = 136;
const HIDE_TRAY: usize = 137;
const SETTINGS: usize = 138;
const SHOW_CONTROLS: usize = 139;
const FINDER_HINT: usize = 140;
const FADE: usize = 307;
const CARET: usize = 308;
const WATCH: usize = 309;
const REMEMBER_GLASS: usize = 310;
const TAB_BLEND: usize = 311;

const AUTOSAVE: usize = 304;
const CHECKPOINT: usize = 306;
/// Undo for the last note has run out.
const EXPIRE: u32 = WM_APP + 10;
const BODY: PCWSTR = w!("SkyleafNoteBody");
const EDIT: usize = 200;
const QUERY: usize = 201;
const CLASS: PCWSTR = w!("SkyleafNote");

pub fn is_text(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ["txt", "log", "md"].iter().any(|kind| ext.eq_ignore_ascii_case(kind)))
}

fn error(owner: Option<HWND>, reason: &str) {
    unsafe {
        MessageBoxW(owner, &HSTRING::from(reason), w!("Skyleaf Notes"), MB_ICONERROR | MB_OK);
    }
}

struct Note {
    // A document keeps its editor, undo history and save timers for life.
    // Only the binding to a physical window moves on a tab change.
    hwnd: Cell<HWND>,
    frame: sizing::Frame,
    rails: RefCell<Rc<crate::one_app::Rails>>,
    body: HWND,
    edit: HWND,
    find: HWND,
    finding: Cell<bool>,
    missing: Cell<bool>,
    path: RefCell<Option<PathBuf>>,
    doc: RefCell<Document>,
    appearance: Cell<Appearance>,
    pinned: Cell<bool>,
    /// How much glass is under the text, in percent, and the least that keeps it readable here.
    alpha: Cell<u8>,
    least: Cell<f32>,
    paper: RefCell<Option<crate::dib::Dib>>,
    canvas: RefCell<Option<canvas::Canvas>>,
    composing: Cell<bool>,
    /// The glass, its colour or its strength: every row has to be finished again.
    ground_changed: Cell<bool>,
    /// How bright it is round the note, to notice a change behind it that Windows does not tell.
    around: Cell<Option<f32>>,
    /// The note's own caret: where it is, whether it shows, how often it has blinked.
    caret: Cell<Option<RECT>>,
    caret_on: Cell<bool>,
    blinks: Cell<u32>,
    notice: RefCell<Option<chrome::Notice>>,
    said_saved: Cell<Option<std::time::Instant>>,
    heading: RefCell<String>,
    zoom: Cell<i32>,
    dirty: Cell<bool>,
    auto_blocked: Cell<bool>,
    /// The last save did not work: the foot says so until one does.
    failed: Cell<bool>,
    /// The newest text is not even in the separate copy.
    exposed: Cell<bool>,
    /// The timer that saves during continuous typing runs.
    checkpoint: Cell<bool>,
    /// An empty note that only holds Undo for the one closed in its place, and goes with it.
    passing: Cell<bool>,
    modal: Cell<bool>,
    outgoing: RefCell<Option<moves::Sending>>,
    hover: Cell<usize>,
    pressed: Cell<usize>,
    scroll: scroll::Scroll,
    draft_saved: Cell<bool>,
    recovery: RefCell<Option<(PathBuf, Document)>>,
    group: Cell<usize>,
    carrier: Cell<bool>,
    selected: Cell<bool>,
    kept: Cell<bool>,
    index_failed: Cell<bool>,
    token: usize,
    revision: Cell<u64>,
    untitled: usize,
}

thread_local! {
    // Clone the Rc before calling Windows: messages may run nested event loops.
    static WINDOWS: RefCell<Vec<Rc<Note>>> = const { RefCell::new(Vec::new()) };
}

thread_local! {
    /// The program has been replaced and the notes still have to start again.
    static UPDATED: Cell<bool> = const { Cell::new(false) };
    /// Notes that were hidden before such a start, and open hidden.
    static HIDDEN: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

/// Started by the version before (`--notes-again`): the notes it had, and which were hidden.
pub fn run_again(shown: Vec<PathBuf>, hidden: Vec<PathBuf>) {
    HIDDEN.set(hidden.clone());
    run_files([shown, hidden].concat(), true);
}

fn all() -> Vec<Rc<Note>> {
    WINDOWS.with(|list| list.borrow().clone())
}

fn lookup(hwnd: HWND) -> Option<Rc<Note>> {
    WINDOWS.with(|list| list.borrow().iter().find(|n| n.hwnd.get() == hwnd || n.edit == hwnd || n.find == hwnd).cloned())
}

pub fn report(reason: &str) {
    error(None, reason);
}
pub fn tearout(){
    let _com=crate::dialog::ComScope::new();
    if let Err(e)=run_loop(vec![],false,None){error(None,&e);}
    tray::shutdown();
}
pub fn run(path: Option<PathBuf>) {
    run_files(path.into_iter().collect(), false);
}

/// The plus sign always creates a fresh editor, even with a saved notebook.
pub(crate) fn requested_blank() -> Result<(), String> {
    // A background group must not surface its previous tab, even for a frame.
    let current = tray::current().filter(|n| unsafe {
        !mixed_tabs::parked(n) && IsWindowVisible(n.hwnd.get()).as_bool() && !IsIconic(n.hwnd.get()).as_bool()
    });
    create(None, current.as_deref(), false).map(drop)
}

/// The native finder needs an owner. Reuse the current group when possible,
/// otherwise give the finder one empty editor without restoring a session.
pub(crate) fn requested_finder() -> Result<(), String> {
    let note = match tray::current() {
        Some(note) => {
            note.activate_tab();
            note
        }
        None => create(None, None, false)?,
    };
    note.command(FINDER);
    Ok(())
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
        let icon = LoadIconW(Some(instance), PCWSTR(std::ptr::without_provenance(1))).map_err(failed)?;
        let class = WNDCLASSW {
            style: CS_DBLCLKS,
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
        let child = WNDCLASSW { lpfnWndProc: Some(body_proc), hInstance: instance,
            lpszClassName: BODY, ..Default::default() };
        if RegisterClassW(&child) == 0 {
            return Err("Couldn’t create an editor surface.".into());
        }
        let news = crate::ipc::listen_news();
        // (the small frame drawn for it, not the large one scaled down)
        let (w, h) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        let small = LoadImageW(Some(instance), PCWSTR(std::ptr::without_provenance(1)), IMAGE_ICON, w, h, LR_SHARED);
        tray::init(small.map_or(icon, |i| HICON(i.0)));
        let _behind = material::Behind::watch();
        let mut active: Option<Rc<Note>> = None;
        if startup {
            notebook::startup(&mut paths);
        } else if mixed_tabs::child() {
            mixed_tabs::prepare_child()?;
        } else if std::env::args_os().nth(1).is_some_and(|a|a=="--tearout-text"){
            requested_blank()?;
        } else if paths.is_empty() {
            match crate::ipc::note_start() {
                crate::ipc::Request::Blank => requested_blank()?,
                crate::ipc::Request::Finder => requested_finder()?,
                _ => notebook::open()?,
            }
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
        HIDDEN.take();
        mixed_tabs::start();
        if all().is_empty() {
            return Ok(());
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            mixed_tabs::pump(&msg);
            if let Some(rx) = &requests {
                while let Ok(p) = rx.try_recv() {
                    let result = match p {
                        crate::ipc::Request::Blank => requested_blank(),
                        crate::ipc::Request::Finder => requested_finder(),
                        crate::ipc::Request::Activate => notebook::open(),
                        crate::ipc::Request::File(path) => {
                            let target=tray::current().filter(|n| !mixed_tabs::parked(n) && !crate::settings::Settings::load().new_windows);
                            create(Some(path), target.as_deref(), false).map(drop)
                        },
                    };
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
            while let Some(Ok(what)) = news.as_ref().map(flume::Receiver::try_recv) {
                match what {
                    crate::ipc::News::Open(handle, files) => {
                        let h = HWND(handle as *mut _);
                        if let Some(n) = lookup(h).filter(|n| {
                            n.hwnd.get() == h && n.selected.get() && mixed_tabs::accepting(n)
                        }) {
                            crate::mixed::activate(handle);
                            n.open_selection(files);
                        } else if let Err(e) = crate::ipc::sheets::open_separately(files) {
                            error(None, &e.to_string());
                        }
                    }
                    crate::ipc::News::Move(handle,t) => {
                        let h=HWND(handle as _);
                        if let Some(n)=lookup(h).filter(|n|n.hwnd.get()==h && n.selected.get() && mixed_tabs::accepting(n)) {
                            n.receive_tab(t);
                        } else {t.refuse();}
                    }
                    crate::ipc::News::Theme => appearance::reload(),
                    crate::ipc::News::Update => go_on_updated(),
                }
            }
            if UPDATED.get() && !all().iter().any(|n| n.modal.get() || n.dirty.get()) {
                go_on_updated();
            }
        }
    }
    Ok(())
}

/// After an update the notes continue in the new version, in the same places; those hidden by the
/// clock stay hidden. Nothing is closed that could not be saved, or while a question is open: then
/// it waits (see `UPDATED`).
fn go_on_updated() {
    let notes = all();
    UPDATED.set(true);
    if notes.iter().any(|n| n.modal.get()) {
        return;
    }
    for n in &notes {
        n.flush_note(false);
        n.remember();
        n.remember_tabs();
    }
    if notes.iter().any(|n| n.dirty.get()) {
        return;
    }
    UPDATED.set(false);
    // (hidden by the clock, or minimized where there is no sign by the clock)
    let seen = |h: HWND| unsafe { IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool() };
    let hidden = |n: &Note| !mixed_tabs::parked(n) && !n.members().iter().any(|m| seen(m.hwnd.get()));
    let files = |hide: bool| -> Vec<PathBuf> {
        notes.iter().filter(|n| hidden(n) == hide).filter_map(|n| n.path.borrow().clone()).collect()
    };
    let (shown, hide) = (files(false), files(true));
    if shown.len() + hide.len() == 0 || !crate::update::start_notes(&shown, &hide) {
        return;
    }
    crate::ipc::accept(false);
    for n in notes {
        unsafe {
            let _ = DestroyWindow(n.hwnd.get());
        }
    }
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
    // A file opened from a note nobody has written in takes its place.
    let untouched = parent.filter(|p| {
        path.is_some() && p.path.borrow().is_none() && !p.dirty.get() && p.text().is_ok_and(|t| t.is_empty())
    });
    let note = build_note(path, 0)?;
    if let Some(parent) = parent {
        if let Some(empty) = untouched {
            empty.passing.set(true);
        }
        note.join(parent);
        if untouched.is_some() && parent.disposable() {
            unsafe {
                let _ = DestroyWindow(parent.hwnd.get());
            }
            note.repaint();
        }
    } else {
        if note.restore_state() {
            note.frame.manual.set(true);
        } else {
            note.size_before_show();
        }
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
    let appearance = Appearance::new(&prefs);
    // Also catch changes made before the listener started or by an older build.
    appearance.apply_all();
    let failed = |e: windows::core::Error| format!("Couldn’t create the text editor.\n\n{e}");
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None).map_err(failed)?.0);
        let hwnd = CreateWindowExW(
            WS_EX_APPWINDOW,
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
        // RichEdit retains its notification parent. Keep the pair of controls
        // together for life and move this transparent, paintless child instead.
        let body = CreateWindowExW(
            WS_EX_TRANSPARENT, BODY, w!(""), WS_CHILD | WS_VISIBLE,
            0, 0, 1, 1, Some(hwnd), None, Some(instance), None,
        ).map_err(failed)?;
        let edit = CreateWindowExW(
            // The ground is the note's (see canvas.rs).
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
            Some(body),
            Some(HMENU(EDIT as *mut _)),
            Some(instance),
            None,
        )
        .map_err(failed)?;
        let find = CreateWindowExW(
            WS_EX_TRANSPARENT,
            MSFTEDIT_CLASS,
            w!(""),
            WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            0,
            0,
            1,
            1,
            Some(body),
            Some(HMENU(QUERY as *mut _)),
            Some(instance),
            None,
        )
        .map_err(failed)?;
        if !scroll::attach(edit) || !scroll::attach(find) {
            return Err("Couldn’t start the text editor.".into());
        }
        canvas::per_pixel(hwnd);
        let path_is_none = path.is_none();
        let draft = path.as_deref().is_some_and(autosave::is_draft);
        let note = Note {
            frame: sizing::Frame::default(),
            rails: RefCell::new(Rc::new(crate::one_app::Rails::new(hwnd.0 as isize))),
            find,
            finding: Cell::new(false),
            missing: Cell::new(false),
            hwnd: Cell::new(hwnd),
            body,
            edit,
            doc: RefCell::new(doc),
            path: RefCell::new(path),
            appearance: Cell::new(appearance),
            pinned: Cell::new(false),
            alpha: Cell::new(100),
            least: Cell::new(0.),
            paper: RefCell::new(None),
            canvas: RefCell::new(None),
            composing: Cell::new(false),
            ground_changed: Cell::new(true),
            around: Cell::new(None),
            caret: Cell::new(None),
            caret_on: Cell::new(false),
            blinks: Cell::new(0),
            notice: RefCell::new(None),
            said_saved: Cell::new(None),
            heading: RefCell::default(),
            zoom: Cell::new(100),
            dirty: Cell::new(false),
            auto_blocked: Cell::new(false),
            failed: Cell::new(false),
            exposed: Cell::new(false),
            checkpoint: Cell::new(false),
            passing: Cell::new(false),
            modal: Cell::new(false),
            outgoing: RefCell::default(),
            hover: Cell::new(0),
            pressed: Cell::new(0),
            scroll: Default::default(),
            draft_saved: Cell::new(draft),
            recovery: RefCell::new(None),
            group: Cell::new(tabs::new_id()),
            carrier: Cell::new(false),
            selected: Cell::new(true),
            kept: Cell::new(false),
            index_failed: Cell::new(false),
            token: tabs::new_id(),
            revision: Cell::new(0),
            untitled: if path_is_none || draft { tabs::next_title(title) } else { 0 },
        };
        let note = Rc::new(note);
        mixed_tabs::accept_files(hwnd);
        note.init_text()?;
        note.take_heading();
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
    fn rails(&self) -> Rc<crate::one_app::Rails> {
        self.rails.borrow().clone()
    }

    fn update_rails(&self) {
        if !self.selected.get() || !unsafe { IsWindowVisible(self.hwnd.get()) }.as_bool() {
            return;
        }
        let appearance = self.appearance.get();
        self.sync_footer();
        self.rails().glass_floor((self.least.get() * 100.).ceil() as u8);
        let tabs = self.members();
        if let Some((names, i)) = self.mixed_titles() {
            self.rails().tabs(names, i);
        } else if let Some(i) = tabs.iter().position(|t| t.hwnd.get() == self.hwnd.get()) {
            let names = tabs.iter().map(|t| {
                if t.dirty.get() { format!("• {}", t.name()) } else { t.name() }
            }).collect();
            self.rails().tabs(names, i);
        }
        self.rails().update(&self.name(), appearance.kind, self.pinned.get(), self.alpha.get(), true, appearance.ui_size);
    }

    fn rail_commands(&self) {
        use crate::one_app::Command;
        while let Some(command) = self.rails().take() {
            // A tab change may hide or destroy the owner before the next posted command.
            if !self.selected.get() || self.modal.get() || !unsafe { IsWindowVisible(self.hwnd.get()) }.as_bool() {
                continue;
            }
            if self.mixed_command(&command) { continue; }
            match command {
                Command::New => self.command(NEW),
                Command::Pin => self.command(PIN),
                Command::More => self.command(MORE),
                Command::Glass(value) => {
                    self.change_glass(value.clamp(crate::one_app::MIN_GLASS, 100));
                    // Coalesce pointer moves and key repeats. Only remember placement
                    // once the drag ends, as the in-sheet slider did on release.
                    unsafe { SetTimer(Some(self.hwnd.get()), REMEMBER_GLASS, 120, None); }
                }
                Command::Tab(i) => {
                    if let Some(tab) = self.members().get(i) {
                        tab.activate_tab();
                    }
                }
                Command::CloseTab(i) => {
                    if let Some(tab) = self.members().get(i) {
                        tab.close_from(self);
                    }
                }
                Command::MoveTab { from, owner, to, x, y } => self.move_tab(from, owner, to, POINT { x, y }),
                Command::Text { x, y } => self.place_caret(POINT { x, y }),
                Command::Fit | Command::ZoomOut | Command::Actual | Command::ZoomIn | Command::Page
                | Command::PhotoPrev | Command::PhotoNext => {}

            }
        }
    }

    /// Whether `child` answers the mouse at `p` (on the screen). The top of the sheet always moves
    /// the window and the commands come first. Windows asks the innermost window before its
    /// parents, so the editor itself has to say so too.
    fn takes_mouse(&self, child: HWND, p: POINT) -> bool {
        let mut r = RECT::default();
        if !unsafe { IsWindowVisible(child).as_bool() && GetWindowRect(child, &mut r).is_ok() } || !chrome::inside(r, p) {
            return false;
        }
        let mut pt = p;
        let _ = unsafe { ScreenToClient(self.hwnd.get(), &mut pt) };
        child == self.find
            || (pt.y >= self.command_height() && !self.rails().over_button(pt) && self.button_at(pt) == 0)
    }

    /// A plain click on the top of the sheet is meant for the line that is written there.
    fn place_caret(&self, mut p: POINT) {
        unsafe {
            let _ = ClientToScreen(self.hwnd.get(), &mut p);
            let _ = ScreenToClient(self.edit, &mut p);
        }
        let p = windows::Win32::Foundation::POINTL { x: p.x.max(0), y: p.y.max(0) };
        let at = self.send(windows::Win32::UI::Controls::EM_CHARFROMPOS, 0, &p as *const _ as isize);
        if at >= 0 {
            self.send(EM_SETSEL, at as usize, at);
        }
        self.rails().hide();
        let _ = unsafe { SetFocus(Some(self.edit)) };
    }

    fn show_note(&self, focus: bool) {
        let hidden = self.path.borrow().as_ref().is_some_and(|p| {
            HIDDEN.with_borrow(|all| all.iter().any(|h| crate::forms::same_path(h, p)))
        });
        if hidden && !focus {
            // (without the sign by the clock a minimized window is the way back to it)
            if !tray::active() {
                let _ = unsafe { ShowWindow(self.hwnd.get(), SW_SHOWMINNOACTIVE) };
            }
            return;
        }
        self.layout();
        self.refresh_paper();
        unsafe {
            let _ = ShowWindow(self.hwnd.get(), if focus { SW_SHOW } else { SW_SHOWNOACTIVATE });
            self.set_pin(self.pinned.get());
            if focus {
                let _ = SetFocus(Some(self.edit));
            }
        }
        self.update_rails();
    }

    fn key_message(&self, msg: &MSG) -> bool {
        if self.modal.get() {
            return false;
        }
        if matches!(msg.message, WM_CHAR | WM_PASTE | WM_CUT) {
            self.rails().hide();
        }
        if msg.hwnd != self.hwnd.get() && matches!(msg.message, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL | WM_IME_STARTCOMPOSITION) {
            self.rails().hide();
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
        if !ctrl {
            if key == 0x75 {
                if !repeated {
                    self.update_rails();
                    self.rails().key("f6", shift);
                    self.follow_caret();
                }
                return true;
            }
            let name = match key {
                9 => "tab",
                13 => "enter",
                32 => "space",
                0x25 => "left",
                0x27 => "right",
                0x24 => "home",
                0x23 => "end",
                0x1b => "escape",
                _ => "",
            };
            if !name.is_empty() && self.rails().key(name, shift) {
                self.follow_caret();
                return true;
            }
        }
        if ctrl && key == 9 {
            if !self.mixed_step(shift) { self.next_tab(shift); }
            return true;
        }
        let cmd = if key == 0x1b {
            if self.finding.get() {
                DISMISS
            } else {
                self.rails().hide();
                return true;
            }
        } else if msg.hwnd == self.find && key == 13 {
            if shift { PREV } else { NEXT }
        } else if key == 13 && !ctrl && !shift && msg.hwnd == self.edit && self.enter() {
            return true;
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

/// The first line that says something, without the marks a list or a title begins with.
fn heading(text: &str) -> Option<String> {
    let bare = |line: &str| {
        let mut s = line.trim();
        for mark in ["#", "- ", "* ", "+ ", "☐", "☑", "[ ]", "[x]", "[X]"] {
            s = s.trim_start_matches(mark).trim_start();
        }
        s.chars().filter(|c| !c.is_control()).take(60).collect::<String>().trim_end().to_owned()
    };
    text.lines().map(bare).find(|s| !s.is_empty())
}

fn shortcut(key: usize, ctrl: bool, shift: bool) -> usize {
    match (ctrl, shift, key) {
        (true, false, 0x46) => FIND,
        (true, true, 0x46) => FIT_CONTENT,
        (true, false, 0x0d) => TASK,
        (false, false, 0x72) => NEXT,
        (false, true, 0x72) => PREV,
        (true, false, 0x4e) => NEW,
        (true, true, 0x4e) => DETACH,
        (true, false, 0x4f) => OPEN,
        (true, false, 0x53) => SAVE,
        (true, true, 0x53) | (false, false, 0x7b) => SAVE_AS,
        (true, true, 0x54) => PIN,
        (true, true, 0x50) => FINDER,
        (true, false, 0x50) => FINDER_HINT,
        (true, false, 0xbc) => SETTINGS,
        (true, true, 0x4f) => OPACITY,
        (true, false, 0x57) => CLOSE_TAB,
        (true, false, 0x73) => CLOSE_TAB,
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
        crate::typeface::lend_to_gdi();
        let mut format = CHARFORMATW {
            cbSize: size_of::<CHARFORMATW>() as u32,
            dwMask: CFM_FACE | CFM_COLOR | CFM_SIZE,
            crTextColor: chrome::rgb(self.palette().text),
            yHeight: 260, // 13 pt Inter
            ..Default::default()
        };
        let mut face = [0; 32];
        for (slot, value) in face.iter_mut().zip(crate::typeface::TEXT.encode_utf16()) {
            *slot = value;
        }
        format.szFaceName = face;
        self.send(EM_SETCHARFORMAT, 0, &format as *const _ as isize);
        unsafe {
            SendMessageW(self.find, EM_SETTEXTMODE, Some(WPARAM(TM_PLAINTEXT.0 as usize)), None);
            SendMessageW(self.find, EM_EXLIMITTEXT, None, Some(LPARAM(512)));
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
        // Plain-text RichEdit rejects paragraph formatting. Use its native
        // Inter line metrics and retain plain paste and Undo semantics.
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
        let file = self.path.borrow();
        let file = file.as_deref().filter(|_| !self.draft_saved.get()).and_then(Path::file_name);
        file.map_or_else(
            || {
                let heading = self.heading.borrow();
                if heading.is_empty() { "New note".into() } else { heading.clone() }
            },
            |n| n.to_string_lossy().into_owned(),
        )
    }

    /// A note is called by its first line. Only its beginning is read, at every change.
    fn take_heading(&self) {
        let mut buf = vec![0u16; 402];
        let mut range = TEXTRANGEW {
            chrg: CHARRANGE { cpMin: 0, cpMax: 400 },
            lpstrText: windows::core::PWSTR(buf.as_mut_ptr()),
        };
        let n = self.send(EM_GETTEXTRANGE, 0, &mut range as *mut _ as isize).clamp(0, 400) as usize;
        let name = heading(&String::from_utf16_lossy(&buf[..n]).replace('\r', "\n")).unwrap_or_default();
        if self.heading.replace(name.clone()) != name {
            self.title();
        }
    }

    /// Types `text` at the caret, as one step of Undo.
    fn insert(&self, text: &str) {
        let value = HSTRING::from(text);
        self.send(windows::Win32::UI::Controls::EM_REPLACESEL, 1, value.as_ptr() as isize);
    }

    fn title(&self) {
        let marker = if self.dirty.get() { "*" } else { "" };
        let name = format!("{marker}{} – Skyleaf Notes", self.name());
        unsafe {
            let _ = SetWindowTextW(self.hwnd.get(), &HSTRING::from(name));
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
                error(Some(self.hwnd.get()), &e);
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
                crate::dialog::save_text(self.hwnd.get().0 as isize, folder, &name)
            else {
                return false;
            };
            if !is_text(&dest) {
                error(Some(self.hwnd.get()), "Save as a .txt, .md or .log file.");
                return false;
            }
            // Exporting a notebook tab does not move its working copy or make
            // the exported file a target for subsequent automatic saves.
            if internal && !self.dirty.get() && self.recovery.borrow().is_none() && !self.auto_blocked.get() {
                if all().iter().any(|n| n.path.borrow().as_ref().is_some_and(|p| crate::forms::same_path(&dest, p))) {
                    error(Some(self.hwnd.get()), "Choose a file that isn't open in Notes.");
                    return false;
                }
                let result = self.doc.borrow().save_copy(&dest, &text, expected);
                if let Err(e) = result {
                    error(Some(self.hwnd.get()), &e);
                    return false;
                }
                return true;
            }
            let result = self.doc.borrow_mut().save_as(&dest, &text, expected);
            path = Some(dest);
            result
        };
        if let Err(e) = result {
            error(Some(self.hwnd.get()), &e);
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
                error(Some(self.hwnd.get()), &e);
            }
        }
        self.auto_blocked.set(false);
        self.failed.set(false);
        self.draft_saved.set(self.path.borrow().as_deref().is_some_and(autosave::is_draft));
        self.recovery.take();
        self.exposed.set(false);
        self.send(EM_SETMODIFY, 0, 0);
        self.dirty.set(false);
        self.title();
        self.remember();
        true
    }

    fn confirm_close(&self) -> bool {
        self.flush_note(false);
        let changed = self.dirty.get() && !self.text().is_ok_and(|s| s == self.doc.borrow().text);
        if changed {
            let prompt = format!("Save changes to {}?", self.name());
            match unsafe {
                MessageBoxW(
                    Some(self.hwnd.get()),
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
        }
    }

    /// More or less glass under the text. The text itself never changes.
    fn change_glass(&self, amount: u8) {
        let old = self.alpha.replace(amount);
        if old != amount {
            if amount == 100 || old == 100 || self.paper.borrow().is_none() {
                self.refresh_paper();
            } else {
                self.redraw_all();
            }
            unsafe {
                SetTimer(Some(self.hwnd.get()), WATCH, material::LOOK, None);
            }
        }
    }

    /// A frame returning from a hidden tab can accept HWND_TOPMOST without
    /// gaining WS_EX_TOPMOST. Reset that stale order once and check the HWND.
    fn set_pin(&self, on: bool) -> bool {
        let topmost = || unsafe { GetWindowLongW(self.hwnd.get(), GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 };
        let order = |z| unsafe {
            SetWindowPos(self.hwnd.get(), Some(z), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE).is_ok()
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

    fn open_document(&self, path: PathBuf) -> Result<(), String> {
        if is_text(&path) {
            return create(Some(path), Some(self), false).map(drop);
        }
        self.mixed_open(vec![path]);
        Ok(())
    }

    fn command(&self, id: usize) {
        if self.modal.replace(true) {
            return;
        }
        match id {
            NEW => {
                if let Err(e) = create(None, Some(self), false) {
                    error(Some(self.hwnd.get()), &e);
                }
            }
            FINDER => self.open_finder(),
            FINDER_HINT => self.say(chrome::Said::FinderKey),
            SHOW_CONTROLS => {
                self.update_rails();
                if !self.rails().focused() {
                    self.rails().key("f6", false);
                    self.follow_caret();
                }
            }
            SETTINGS => {
                if let Err(e) = crate::app::launch_settings(self.pinned.get()) {
                    error(Some(self.hwnd.get()), &e);
                }
            }
            FIT_CONTENT => self.fit_sheet(),
            UNDO => self.reopen_closed(),
            OPEN => {
                if let Some(path) = crate::dialog::open_file(self.hwnd.get().0 as isize)
                    && let Err(e) = self.open_document(path)
                {
                    error(Some(self.hwnd.get()), &e);
                }
            }
            RESTORE_NOTES => {
                if let Err(e) = notebook::open() {
                    error(Some(self.hwnd.get()), &e);
                }
            }
            VOICE => self.voice_typing(),
            DETACH if !self.has_tabs() && self.has_media() => {
                self.modal.set(false);
                let r=tabs::rect(self.hwnd.get());
                self.send_tab(self,0,(r.left+self.px(64),r.top+self.px(30)));
                return;
            }
            DETACH => self.detach(None),
            REMINDER => {
                if let Err(e) = self.toggle_reminder() {
                    error(Some(self.hwnd.get()), &e);
                }
            }
            CLOSE_TAB => self.close_tabs(false),
            SAVE | SAVE_AS => {
                // A note in the notebook is saved already: Ctrl+S says so, F12 makes a copy.
                let ours = id == SAVE && (self.draft_saved.get() || self.path.borrow().is_none());
                let saved = if ours {
                    self.save_now().map_err(|e| error(Some(self.hwnd.get()), &e)).is_ok() && !self.dirty.get()
                } else {
                    self.save(id == SAVE_AS)
                };
                if saved && id == SAVE {
                    self.say(chrome::Said::Saved);
                }
            }
            PIN => {
                if !self.set_pin(!self.pinned.get()) {
                    error(Some(self.hwnd.get()), "Windows couldn’t change Always on top. Try again.");
                }
                // Give Ctrl+Shift+T the same brief feedback as in the viewer.
                // Restoring a window calls set_pin directly and stays quiet.
                self.rails().show();
            }
            OPACITY if self.rails().glass_allowed() => {
                self.change_glass(crate::one_app::next_glass(self.alpha.get()));
                self.rails().show();
            }
            FIND => self.show_find(true),
            TASK => self.toggle_task(),
            NEXT | PREV => self.find_match(id == PREV, false),
            DISMISS => self.show_find(false),
            CLOSE => if !self.mixed_close() { self.close_tabs(true); },
            HIDE_TRAY if tray::active() => {
                self.rails().hide();
                let _ = unsafe { ShowWindow(self.hwnd.get(), SW_HIDE) };
            }
            MORE => {
                let mut choice = self.menu();
                self.modal.set(false);
                // (the text size stays at hand until the menu is closed)
                while matches!(choice, BIGGER | SMALLER | RESET) {
                    self.command(choice);
                    self.modal.set(true);
                    choice = self.menu();
                    self.modal.set(false);
                }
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
                .clamp(50, 300);
                if self.send(EM_SETZOOM, zoom as usize, 100) != 0 {
                    self.zoom.set(zoom);
                    self.layout();
                }
            }
            _ => {}
        }
        self.modal.set(false);
        if matches!(id, PIN | OPACITY | BIGGER | SMALLER | RESET | REMINDER) {
            self.remember();
        }
        if unsafe { IsWindow(Some(self.hwnd.get())) }.as_bool() {
            self.repaint();
        }
    }
}

unsafe extern "system" fn body_proc(body: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND if l.0 != 0 => {
            if let Some(n) = lookup(HWND(l.0 as *mut _)).filter(|n| n.body == body) {
                return n.handle(msg, w, l).unwrap_or_default();
            }
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_NCHITTEST => {
            let p = POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
            let own = unsafe { GetParent(body) }.ok().and_then(lookup)
                .is_some_and(|n| n.takes_mouse(n.edit, p) || n.takes_mouse(n.find, p));
            return LRESULT(if own { HTCLIENT as isize } else { HTTRANSPARENT as isize });
        }
        _ => {}
    }
    unsafe { DefWindowProcW(body, msg, w, l) }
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
    let handled = lookup(hwnd).filter(|n| n.hwnd.get() == hwnd).and_then(|n| n.handle(msg, w, l));
    handled.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, w, l) })
}

impl Note {
    fn handle(&self, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        self.track_placement(msg);
        if msg == crate::one_app::WAKE {
            self.rail_commands();
            return Some(LRESULT(0));
        }
        if self.scroll_event(msg, w, l) {
            return Some(LRESULT(0));
        }
        let hwnd = self.hwnd.get();
        let point = || POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
        unsafe {
            match msg {
                WM_MEASUREITEM | WM_DRAWITEM | WM_ENTERIDLE => return viewer_tray_message(msg, w, l),
                WM_TIMER if w.0 == moves::POLL => self.poll_move(),
                WM_TIMER if w.0 == TAB_BLEND => self.animate_tab(),
                WM_TIMER if w.0 == REMEMBER_GLASS => {
                    if !self.modal.get() && GetCapture().0.is_null() {
                        let _ = KillTimer(Some(hwnd), REMEMBER_GLASS);
                        self.remember();
                    }
                }
                WM_EXITSIZEMOVE => {
                    self.remember();
                    return None;
                }
                WM_NCHITTEST => {
                    let mut pt = point();
                    let _ = ScreenToClient(hwnd, &mut pt);
                    return Some(LRESULT(self.hit(pt) as isize));
                }
                WM_GETMINMAXINFO => {
                    let min = &mut *(l.0 as *mut MINMAXINFO);
                    min.ptMinTrackSize = POINT { x: self.px(260), y: self.px(150) };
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
                WM_SIZE => self.rails().hide(),
                WM_WINDOWPOSCHANGED if self.appearance.get().glass && self.alpha.get() < 100 => {
                    let pos = &*(l.0 as *const WINDOWPOS);
                    if self.selected.get() && !pos.flags.contains(SWP_NOMOVE | SWP_NOSIZE) && !IsIconic(hwnd).as_bool()
                    {
                        SetTimer(Some(hwnd), REFRESH_GLASS, 120, None);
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
                    tray::focused(self.hwnd.get());
                    let _ = SetFocus(Some(self.edit));
                }
                WM_CONTEXTMENU if w.0 == self.edit.0 as usize || w.0 == hwnd.0 as usize => {
                    let mut pt = point();
                    if l.0 == -1 {
                        let _ = GetCaretPos(&mut pt);
                        let _ = ClientToScreen(self.edit, &mut pt);
                    }
                    self.edit_menu(pt);
                }
                WM_ERASEBKGND => return Some(LRESULT(1)),
                WM_PAINT => {
                    self.paint();
                }
                WM_PRINTCLIENT => self.picture(HDC(w.0 as *mut _)),
                WM_TIMER if w.0 == CARET => self.blink(),
                WM_TIMER if w.0 == WATCH => self.watch(),
                WM_MOUSEMOVE => {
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
                    let id = self.button_at(point());
                    if id != 0 {
                        self.pressed.set(id);
                        SetCapture(hwnd);
                    } else {
                        let _ = SetFocus(Some(self.edit));
                    }
                }
                WM_LBUTTONUP => {
                    let id = self.pressed.replace(0);
                    if GetCapture() == hwnd {
                        let _ = ReleaseCapture();
                    }
                    if id != 0 && id == self.button_at(point()) {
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
                        self.carrier.set(false);
                        self.revision.set(self.revision.get().wrapping_add(1));
                        self.finish_tab();
                        self.rails().hide();
                        self.take_heading();
                        self.passing.set(false);
                        let draft = self.draft_saved.get() || self.path.borrow().is_none();
                        if !self.dirty.replace(true) {
                            self.title();
                        }
                        // Continuous typing keeps moving the idle deadline, in a file as in a
                        // note. A separate timer runs from the first edit after each save, also
                        // while only a separate copy can be written.
                        if !self.checkpoint.replace(true) {
                            SetTimer(Some(self.edit), CHECKPOINT, 3000, None);
                        }
                        SetTimer(Some(self.edit), AUTOSAVE, if draft { 420 } else { 900 }, None);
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
                        let _ = KillTimer(Some(self.edit), AUTOSAVE);
                        let _ = KillTimer(Some(self.edit), CHECKPOINT);
                        self.checkpoint.set(false);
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
                WM_DROPFILES => {
                    self.dropped(windows::Win32::UI::Shell::HDROP(w.0 as *mut _));
                }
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
                        ns.retain(|n| n.hwnd.get() != hwnd);
                        ns.is_empty()
                    });
                    mixed_tabs::removed(self.group.get());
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
        assert_eq!(shortcut(0x46, true, true), FIT_CONTENT);
        assert_eq!(shortcut(0x0d, false, false), 0);
        assert_eq!(shortcut(0x53, true, false), SAVE);
        assert_eq!(shortcut(0x53, true, true), SAVE_AS);
        assert_eq!(shortcut(0x54, true, true), PIN);
        assert_eq!(shortcut(0x4e, true, false), NEW);
        assert_eq!(shortcut(0x4e, true, true), DETACH);
        assert_eq!(shortcut(0x57, true, false), CLOSE_TAB);
        assert_eq!(shortcut(0x50, true, true), FINDER);
        assert_eq!(shortcut(0x50, true, false), FINDER_HINT);
        assert_eq!(shortcut(0xbc, true, false), SETTINGS);
        assert_eq!(shortcut(0x4f, true, true), OPACITY);
        assert_eq!(shortcut(0x4f, true, false), OPEN);
        assert_eq!(shortcut(0x73, true, false), CLOSE_TAB);
    }

    #[test]
    fn a_note_is_called_by_its_first_line() {
        assert_eq!(heading("\n  \nWeekend cabin\nkey").as_deref(), Some("Weekend cabin"));
        assert_eq!(heading("☐ Book the boat").as_deref(), Some("Book the boat"));
        assert_eq!(heading("# Plan").as_deref(), Some("Plan"));
        assert_eq!(heading("- [x] Done").as_deref(), Some("Done"));
        assert_eq!(heading(" \n☐ \n"), None);
        assert_eq!(heading(&"a".repeat(90)).unwrap().chars().count(), 60);
    }
}
