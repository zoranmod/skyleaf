//! Skyleaf: PDFs, photos and plain-text notes for Windows.
#![windows_subsystem = "windows"]

mod app;
mod backdrop;
mod clipboard;
mod dialog;
mod defaults;
mod dib;
mod forms;
mod glass;
mod icons;
mod input;
mod ipc;
mod layout;
mod notes;
mod one_app;
mod pdf;
mod photo;
mod positions;
mod print;
mod print_verb;
mod printers;
mod profile;
mod search;
mod select;
mod settings;
mod theme;
mod trace;
mod typeface;
mod update;

use std::path::PathBuf;

use gpui::{App, Application};

/// Where Skyleaf notes what went wrong: %APPDATA%\Skyleaf\skyleaf.log (About shows it).
pub fn log_path() -> Option<PathBuf> {
    profile::path("skyleaf.log")
}

/// A panic is written to the log (with where it happened) before Skyleaf closes, so that a crash
/// leaves more than a vanished window. The log is kept short: it starts again past 256 KB.
fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(path) = log_path() {
            use std::io::Write;
            let _ = std::fs::create_dir_all(path.parent().unwrap_or(&path));
            let fresh = std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024);
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(!fresh).write(true).truncate(fresh).open(&path) {
                let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                let trace = std::backtrace::Backtrace::force_capture();
                let _ = writeln!(f, "[{secs}] Skyleaf {} panicked: {info}\n{trace}\n", env!("CARGO_PKG_VERSION"));
            }
        }
        default(info);
    }));
}

/// Text windows have their own message loop. Keep the reader's file order,
/// including when a mixed selection starts with a text file.
fn take_notes(paths: &mut Vec<PathBuf>) -> Vec<PathBuf> {
    let mut text = Vec::new();
    paths.retain(|p| {
        if !notes::is_text(p) { return true; }
        text.push(p.clone());
        false
    });
    text
}

fn main() {
    log_panics();
    trace::mark("main");
    // started by an update: the old Skyleaf finishes closing first
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let verb = args.first().and_then(|a| a.to_str());
    if verb == Some("--reminders") {
        notes::restore();
        return;
    }
    if verb == Some("--notes-again") {
        if let Some(pid) = args.get(1).and_then(|a| a.to_str()?.parse().ok()) {
            update::wait_for(pid);
        }
        let mut shown: Vec<PathBuf> = args.into_iter().skip(2).collect();
        let at = shown.iter().position(|a| a.as_os_str() == "--hidden").unwrap_or(shown.len());
        let hidden = shown.split_off(at).into_iter().skip(1).collect();
        notes::run_again(shown, hidden);
        return;
    }
    let new_note = matches!(verb, Some("--note" | ipc::NEW_NOTE | ipc::FIND_NOTE));
    let settings_only = verb == Some("--settings");
    let force_window = settings_only || verb == Some("--new-window");
    let print_only = matches!(verb, Some("--print" | "--print-drop-target"));
    if !print_only && let Some(pid) = args.iter().find_map(|a| a.to_str()?.strip_prefix("--after-update=")?.parse::<u32>().ok()) {
        update::wait_for(pid);
    }
    // the arguments that aren't switches: the files ("Open with", drag onto the exe, command line;
    // after an update, every file that was open)
    let files: Vec<PathBuf> = match verb {
        Some("--print-drop-target") => print_verb::shell_selection().unwrap_or_default(),
        Some("--print") => args.into_iter().skip(1).collect(),
        _ => args.into_iter().filter(|p| !p.to_string_lossy().starts_with("--")).collect(),
    };
    if print_only && files.is_empty() { return }
    let mut paths: Vec<PathBuf> = files.into_iter()
        .map(|p| std::path::absolute(&p).unwrap_or(p))
        .collect();
    // Skip IPC, PDFium and GPUI entirely for a note. Only the extra
    // windows in a multi-file selection need to start another process.
    if !print_only {
        if new_note && paths.is_empty() {
            notes::run(None);
            return;
        }
        let text = take_notes(&mut paths);
        if paths.is_empty() && !text.is_empty() {
            notes::run_files(text, false);
            return;
        }
        for path in text {
            if let Err(reason) = notes::launch(Some(&path)) {
                notes::report(&reason);
            }
        }
    }
    // A file is handed to the Skyleaf that runs, which opens a window or a tab for it. A
    // selection given in one invocation stays together: where files get windows, in its own.
    let settings = settings::Settings::load();
    let separate = force_window || (paths.len() > 1 && settings.separate_window(&paths[0]));
    let inbox = if print_only { None } else { match ipc::start(&mut paths, separate) {
        ipc::Start::Forwarded => return,
        ipc::Start::First(rx) => Some(rx),
        ipc::Start::Alone => None,
    }};
    // (not in a copy that only hands its file over)
    if !print_only { std::thread::spawn(update::clean_up); }
    let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)).unwrap_or_default();
    let selection = print_only.then(|| photo::sort_print_paths(std::mem::take(&mut paths)));
    let path = (!paths.is_empty()).then(|| paths.remove(0));

    // PDFium loads and the file is parsed on the PDF thread while the window is being made
    let photo = path.as_deref().is_some_and(photo::is_photo);
    let worker = pdf::Worker::start(exe_dir, photo || print_only);
    if let Some(p) = path.as_ref().filter(|_| !photo) {
        worker.open(1, p.clone(), None);
    }
    let first_photo = path.as_deref().filter(|_| photo).map(app::Reader::first_photo);

    let application = Application::new().with_assets(icons::Assets);
    trace::mark("gpui ready");
    application.run(move |cx: &mut App| {
        trace::mark("gpui running");
        // (without it Windows' own face is drawn instead)
        let _ = cx.text_system().add_fonts(typeface::files());
        trace::mark("fonts");
        app::bind_keys(cx);
        let late = inbox.clone();
        cx.on_window_closed(move |cx| {
            if !app::finished(cx) {
                return;
            }
            // (from here on a new file starts its own Skyleaf; one just taken is still shown)
            ipc::accept(false);
            if let Some(request) = late.as_ref().and_then(|inbox| inbox.try_recv().ok()) {
                ipc::accept(true);
                app::take_request(request, cx);
            } else {
                cx.quit();
            }
        })
        .detach();
        app::listen_theme(cx);
        let window = app::new_window(cx, worker, first_photo, path, settings, selection);
        if window.is_none() { cx.quit(); return; }
        if let Some(window) = window {
            app::open_more(window, paths, cx);
            if settings_only {
                let _ = window.update(cx, |reader, w, cx| reader.open_settings(w, cx));
            }
        }
        if let Some(inbox) = inbox {
            app::listen(inbox, cx);
        }
        cx.activate(true);
        trace::mark("window created");
    });
}

#[cfg(test)]
mod routing_tests {
    use super::*;

    #[test]
    fn mixed_selection_separates_notes_and_preserves_order() {
        let mut files = ["memo.TXT", "photo.png", "list.md", "doc.pdf", "notes.LOG"].map(PathBuf::from).to_vec();
        assert_eq!(take_notes(&mut files), ["memo.TXT", "list.md", "notes.LOG"].map(PathBuf::from));
        assert_eq!(files, ["photo.png", "doc.pdf"].map(PathBuf::from));
        assert!(take_notes(&mut files).is_empty());
    }
}
