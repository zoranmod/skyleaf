//! Skyleaf: a small, fast PDF reader and photo viewer for Windows.
#![windows_subsystem = "windows"]

mod app;
mod backdrop;
mod dialog;
mod forms;
mod icons;
mod input;
mod ipc;
mod layout;
mod pdf;
mod photo;
mod positions;
mod print;
mod print_verb;
mod printers;
mod search;
mod select;
mod settings;
mod theme;
mod trace;
mod update;

use std::path::PathBuf;

use gpui::{App, Application};

fn main() {
    trace::mark("main");
    // started by an update: the old Skyleaf finishes closing first
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let verb = args.first().and_then(|a| a.to_str());
    let print_only = matches!(verb, Some("--print" | "--print-drop-target"));
    if !print_only && let Some(pid) = args.iter().find_map(|a| a.to_str()?.strip_prefix("--after-update=")?.parse::<u32>().ok()) {
        update::wait_for(pid);
    }
    if !print_only { std::thread::spawn(update::clean_up); }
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
    // a Skyleaf already running takes the file, in a new tab
    let inbox = if print_only { None } else { match ipc::start(&mut paths) {
        ipc::Start::Forwarded => return,
        ipc::Start::First(rx) => Some(rx),
        ipc::Start::Alone => None,
    }};
    let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)).unwrap_or_default();
    let selection = print_only.then(|| photo::sort_print_paths(std::mem::take(&mut paths)));
    let path = (!paths.is_empty()).then(|| paths.remove(0));

    // PDFium loads and the file is parsed on the PDF thread while the window is being made
    let photo = path.as_deref().is_some_and(photo::is_photo);
    let worker = pdf::Worker::start(exe_dir, photo || print_only);
    if let Some(p) = path.as_ref().filter(|_| !photo) {
        worker.open(1, p.clone(), None);
    }
    let settings = settings::Settings::load();
    let first_photo = path.as_deref().filter(|_| photo).map(|p| app::Reader::first_photo(p, &settings));

    let application = Application::new().with_assets(icons::Assets);
    trace::mark("gpui ready");
    application.run(move |cx: &mut App| {
        trace::mark("gpui running");
        app::bind_keys(cx);
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let window = app::new_window(cx, worker, first_photo, path, settings, selection);
        if window.is_none() { cx.quit(); return; }
        if let Some(window) = window {
            app::open_more(window, paths, cx);
        }
        if let (Some(window), Some(inbox)) = (window, inbox) {
            app::listen(window, inbox, cx);
        }
        cx.activate(true);
        trace::mark("window created");
    });
}
