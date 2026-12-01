//! Skyleaf: a small, fast PDF reader for Windows (GPUI + PDFium).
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
mod positions;
mod print;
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
    if let Some(pid) = args.iter().find_map(|a| a.to_str()?.strip_prefix("--after-update=")?.parse::<u32>().ok()) {
        update::wait_for(pid);
    }
    std::thread::spawn(update::clean_up);
    // the arguments that aren't switches: the files ("Open with", drag onto the exe, command line;
    // after an update, every file that was open)
    let mut paths: Vec<PathBuf> = args
        .into_iter()
        .filter(|p| !p.to_string_lossy().starts_with("--"))
        .map(|p| std::path::absolute(&p).unwrap_or(p))
        .collect();
    let path = (!paths.is_empty()).then(|| paths.remove(0));
    // a Skyleaf already running takes the file, in a new tab
    let inbox = match ipc::start(path.as_deref()) {
        ipc::Start::Forwarded => return,
        ipc::Start::First(rx) => Some(rx),
        ipc::Start::Alone => None,
    };
    let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)).unwrap_or_default();

    // PDFium loads and the file is parsed on the PDF thread while the window is being made
    let worker = pdf::Worker::start(exe_dir);
    if let Some(p) = &path {
        worker.open(1, p.clone(), None);
    }
    let settings = settings::Settings::load();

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
        let window = app::new_window(cx, worker, path, settings);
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
