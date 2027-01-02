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
mod mixed;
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

#[derive(Debug, PartialEq, Eq)]
enum Entry {
    Reader,
    Notes,
    Mixed,
}

fn entry(files: &[PathBuf]) -> Entry {
    match files.iter().filter(|p| notes::is_text(p)).count() {
        0 => Entry::Reader,
        n if n == files.len() => Entry::Notes,
        _ => Entry::Mixed,
    }
}

fn main() {
    log_panics();
    trace::mark("main");
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let verb = args.first().and_then(|a| a.to_str());
    let partner = verb == Some("--paired-reader");
    if partner || verb == Some("--paired-notes") {
        if args.len() != 1 || std::env::var_os("SKYLEAF_TAB_PARENT").is_none() { return }
        if !partner {
            notes::paired_notes();
            return;
        }
    }
    if verb == Some("--reminders") {
        notes::restore();
        return;
    }
    // Started by an update. The old Skyleaf finishes closing first.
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
    if verb == Some("--tearout-text") {return notes::tearout();}
    let new_note = matches!(verb, Some("--note" | ipc::NEW_NOTE | ipc::FIND_NOTE));
    if verb == Some("--settings") {
        // Settings launched by a note is its own GPUI root. No Start window,
        // document IPC, worker thread or background update timer.
        let pinned = args.iter().any(|a| a.as_os_str() == "--pinned");
        Application::new().with_assets(icons::Assets).run(move |cx| {
            let _ = cx.text_system().add_fonts(typeface::files());
            app::bind_keys(cx);
            app::listen_theme(cx);
            cx.on_window_closed(|cx| {
                if app::finished(cx) { cx.quit(); }
            }).detach();
            if app::Reader::standalone_settings(pinned, cx) {
                cx.activate(true);
            } else {
                notes::report("Windows couldn’t open Settings.");
                cx.quit();
            }
        });
        return;
    }
    let force_window = verb == Some("--new-window");
    let args_after_update = args.iter().any(|a|a.to_string_lossy().starts_with("--after-update="));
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
    // Prefer the last active sheet. Text alone never starts GPUI or PDFium.
    if !print_only {
        if new_note && paths.is_empty() {
            notes::run(None);
            return;
        }
        if !force_window && !paths.is_empty() && !args_after_update && ipc::sheets::join_existing(&paths) {
            return;
        }
        match entry(&paths) {
            Entry::Reader => {}
            Entry::Mixed => return notes::mixed_start(paths),
            Entry::Notes => return notes::run_files(paths, false),
        }
    }
    // A file is handed to the Skyleaf that runs, which opens a window or a tab for it. A
    // selection given in one invocation stays together: where files get windows, in its own.
    let settings = settings::Settings::load();
    let separate = force_window || paths.first().is_some_and(|p|settings.separate_window(p));
    let inbox = if print_only || partner { None } else { match ipc::start(&mut paths, separate) {
        ipc::Start::Forwarded => return,
        ipc::Start::First(rx) => Some(rx),
        ipc::Start::Alone => None,
    }};
    // (not in a copy that only hands its file over)
    if !print_only && !partner { std::thread::spawn(update::clean_up); }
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
        if partner {
            app::paired_reader(cx, worker, settings);
            return;
        }
        let window = app::new_window(cx, worker, first_photo, path, settings, selection);
        if window.is_none() { cx.quit(); return; }
        if let Some(window) = window {
            app::open_more(window, paths, cx);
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
    fn ordinary_entry_never_splits_or_reorders_a_selection() {
        let text = ["memo.TXT", "list.md", "notes.LOG"].map(PathBuf::from);
        let media = ["photo.jpg", "doc.pdf"].map(PathBuf::from);
        assert_eq!(entry(&[]), Entry::Reader);
        assert_eq!(entry(&text), Entry::Notes);
        assert_eq!(entry(&media), Entry::Reader);
        assert_eq!(entry(&[text[1].clone(), media[0].clone()]), Entry::Mixed);
        assert_eq!(entry(&[media[1].clone(), text[0].clone()]), Entry::Mixed);
    }
}
