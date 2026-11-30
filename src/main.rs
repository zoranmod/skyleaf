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

use std::path::PathBuf;

use gpui::{App, Application};

fn main() {
    trace::mark("main");
    // the first argument that isn't a switch: the file ("Open with", drag onto the exe, command line)
    let path = std::env::args_os().skip(1).map(PathBuf::from).find(|p| !p.to_string_lossy().starts_with("--"));
    let path = path.map(|p| std::path::absolute(&p).unwrap_or(p));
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
        if let (Some(window), Some(inbox)) = (window, inbox) {
            app::listen(window, inbox, cx);
        }
        cx.activate(true);
        trace::mark("window created");
    });
}
