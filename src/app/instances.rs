//! The windows of this Skyleaf.

use super::*;

thread_local! {
    /// Windows on their way (their file's size is being read): Skyleaf stays for them.
    static COMING: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How long a new window waits for its file's dimensions, to open at the right size at once.
const SIZE_WAIT: Duration = Duration::from_millis(120);

pub(super) fn readers(cx: &App) -> Vec<gpui::WindowHandle<Reader>> {
    cx.windows().iter().filter_map(|w| w.downcast::<Reader>()).collect()
}

/// Whether closing this window leaves Skyleaf running.
pub(super) fn other_windows(cx: &App) -> bool {
    COMING.get() > 0 || readers(cx).len() > 1
}

/// The reader window used last.
fn front(cx: &App) -> Option<gpui::WindowHandle<Reader>> {
    readers(cx).into_iter().max_by_key(|w| w.read(cx).ok().map(|r| r.last_active))
}

/// Files handed over by another Skyleaf (opened from Explorer while this one runs) open in a
/// window or a tab here, as Settings say, and it comes to the front.
pub fn listen(inbox: flume::Receiver<crate::ipc::Request>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while let Ok(request) = inbox.recv_async().await {
            if cx.update(|cx| take_request(request, cx)).is_err() {
                break;
            }
        }
    })
    .detach();
}

/// Notes can change the theme even while a reader window stays in the background.
pub fn listen_theme(cx: &mut App) {
    let Some(changes) = crate::ipc::listen_news() else { return };
    cx.spawn(async move |cx| {
        while changes.recv_async().await.is_ok() {
            if cx.update(|cx| {
                for window in readers(cx) {
                    let _ = window.update(cx, |r, _, cx| r.refresh_settings(cx));
                }
            }).is_err() { break; }
        }
    })
    .detach();
}

pub fn take_request(request: crate::ipc::Request, cx: &mut App) {
    let path = match request {
        crate::ipc::Request::Activate => None,
        crate::ipc::Request::File(path) => Some(path),
        _ => return,
    };
    let Some(window) = front(cx) else {
        open_window(path, None, cx);
        return;
    };
    let _ = window.update(cx, |r, window, cx| {
        if !path.is_some_and(|p| r.open(p, cx)) {
            tray::restore(r.hwnd);
            window.activate_window();
        }
        cx.notify();
    });
}

/// Whether Skyleaf has nothing left to show: no window, and none coming.
pub fn finished(cx: &App) -> bool {
    cx.windows().is_empty() && COMING.get() == 0
}

/// A window of its own for `path` in this process. If Windows refuses it, the file opens in a
/// tab of `from`.
pub(super) fn open_window(path: Option<PathBuf>, from: Option<gpui::WeakEntity<Reader>>, cx: &mut App) {
    open_at(path, from, None, cx);
}

pub(super) fn open_at(path: Option<PathBuf>, from: Option<gpui::WeakEntity<Reader>>, transfer: Option<tabs::Transfer>, cx: &mut App) {
    COMING.set(COMING.get() + 1);
    let settings = Settings::load();
    let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)).unwrap_or_default();
    let photo = path.as_deref().is_some_and(crate::photo::is_photo);
    let worker = Worker::start(exe_dir, photo);
    if let Some(p) = path.as_ref().filter(|_| !photo) {
        worker.open(1, p.clone(), None);
    }
    let first_photo = path.as_deref().filter(|_| photo).map(Reader::first_photo);
    cx.spawn(async move |cx| {
        let until = Instant::now() + SIZE_WAIT;
        while path.is_some() && Instant::now() < until
            && first_photo.as_ref().map_or(worker.rx.is_empty(), |p| p.first_size().is_none())
        {
            cx.background_executor().timer(Duration::from_millis(3)).await;
        }
        let _ = cx.update(|cx| {
            COMING.set(COMING.get().saturating_sub(1));
            let origin = transfer.as_ref().and_then(|t| t.origin);
            match create(cx, worker, first_photo, path.clone(), settings, None, origin) {
                Some(window) => {
                    let _ = window.update(cx, |r, w, cx| {
                        r.chrome.transfer = transfer;
                        w.activate_window();
                        cx.notify();
                    });
                }
                None => {
                    let shown = from.zip(path).and_then(|(r, p)| r.update(cx, |r, cx| {
                        r.show_toast("Couldn't open a new window. Opening a tab instead.".into(), cx);
                        r.open_tab(p, cx);
                    }).ok());
                    if shown.is_none() && finished(cx) {
                        cx.quit();
                    }
                }
            }
        });
    })
    .detach();
}

/// The rest of the files given at start, in tabs of their own.
pub fn open_more(window: gpui::WindowHandle<Reader>, paths: Vec<PathBuf>, cx: &mut App) {
    if paths.is_empty() {
        return;
    }
    let _ = window.update(cx, |r, _, cx| {
        for p in paths {
            r.open_tab(p, cx);
        }
    });
}

/// The main screen's work area (above the taskbar), in logical px: x, y, width, height.
pub(crate) fn work_area() -> Option<(f32, f32, f32, f32)> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::HiDpi::GetDpiForSystem;
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let mut r = RECT::default();
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut RECT as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.ok()?;
    let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    (w > 0.0 && h > 0.0).then(|| (r.left as f32 / scale, r.top as f32 / scale, w / scale, h / scale))
}

/// The start screen's window (logical px): room for its recent files.
const START: (f32, f32) = (920.0, 720.0);

/// Only the initial, unsnapped sheet needs room on the monitor for the two
/// external rows. Its entire client area still belongs to the document.
pub(super) fn first_sheet_height(work_height: f32, ui_size: u8) -> f32 {
    let (title, foot) = crate::one_app::heights(ui_size);
    // A gap at each edge and room for the native resize border.
    (work_height.floor() - 2. * (title.max(foot) as f32 + 12.)).max(sidebar::MIN_HEIGHT)
}

pub fn new_window(cx: &mut App, worker: Worker, first_photo: Option<crate::photo::Worker>, path: Option<PathBuf>, settings: Settings, print_paths: Option<Vec<PathBuf>>) -> Option<gpui::WindowHandle<Reader>> {
    create(cx, worker, first_photo, path, settings, print_paths, None)
}

fn create(cx: &mut App, worker: Worker, first_photo: Option<crate::photo::Worker>, path: Option<PathBuf>, settings: Settings,
          print_paths: Option<Vec<PathBuf>>, origin: Option<(i32, i32)>) -> Option<gpui::WindowHandle<Reader>> {
    use gpui::{TitlebarOptions, WindowOptions};
    let print_only = print_paths.is_some();
    // WIC knows the dimensions before it decodes the preview. PDFium will
    // usually have sent the first page sizes by now too. Never wait for either.
    let positions = if print_only { Positions::default() } else { Positions::load() };
    let client_origin = if print_only { None } else { origin.or_else(placement::load) };
    let monitor = placement::work(client_origin);
    let work = monitor.map(|m| m.0).or_else(work_area);
    let mut first_pdf = None;
    let mut sized = false;
    let (mut width, mut height) = (980.0, 1000.0);
    if !print_only && let Some((_, _, ww, wh)) = work {
        let h = if path.is_some() { first_sheet_height(wh, settings.ui_size) } else { wh };
        (width, height) = ((h * 0.82).round().min(ww * 0.92).max(sidebar::MIN_WIDTH), h);
        if let Some(path) = path.as_ref() {
            let mut turn = positions.rot(path);
            let content = if let Some(photos) = &first_photo {
                photos.first_size().map(|(size, stamp)| {
                    turn = positions.photo_rot(path, stamp);
                    sidebar::Content::Image(size)
                })
            } else {
                first_pdf = worker.rx.try_recv().ok();
                match &first_pdf {
                    Some(Msg::Opened { doc: 1, info }) => info.pages.first().copied().map(sidebar::Content::Page),
                    _ => None,
                }
            };
            let scale = monitor.map_or_else(|| unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() } as f32 / 96., |m| m.1);
            if let Some(size) = content.and_then(|c| c.opening_size(ww, h, scale, turn, 0.)) {
                (width, height) = (size.width, size.height);
                sized = true;
            }
        }
        // nothing to show yet but a few lines: not a window of the screen's whole height
        if path.is_none() || matches!(first_pdf, Some(Msg::OpenFailed { .. })) {
            (width, height) = (START.0.min(ww * 0.92), START.1.min(h));
        }
    }
    let size_ = if print_only { size(px(860.), px(620.)) } else { size(px(width), px(height)) };
    let bounds = match work {
        Some((wx, wy, ww, _)) if !print_only => Bounds::new(point(px(wx + ((ww - width) / 2.0).max(0.0)), px(wy)), size_),
        _ => Bounds::centered(None, size_, cx),
    };
    // (it opens as a window, never maximized: a maximized window showed pages full-screen and
    // enlarged; the user maximizes it when they want to)
    let wait_for_content = !print_only && path.is_some();
    let opening = Opening { path, settings, print_paths, positions, first_pdf, sized, origin: client_origin };
    let handle = cx
        .open_window(
            WindowOptions {
                windows_wait_for_content: wait_for_content,
                // The content is already fitted to 92% of the work width. This
                // outer-width cap must leave room for the invisible resize edges.
                windows_work_area_fit: (!print_only).then_some(gpui::WindowsWorkAreaFit { client_origin, full_height: false, max_width: 1. }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions { title: Some(if print_only { "Print with Skyleaf" } else { "Skyleaf" }.into()), appears_transparent: true, ..Default::default() }),
                window_min_size: Some(if print_only { size(px(420.), px(320.)) }
                    else { size(px(sidebar::MIN_WIDTH), px(sidebar::MIN_HEIGHT)) }),
                app_id: Some("Skyleaf".into()),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Reader::new(window, cx, worker, first_photo, opening)),
        )
        .ok()?;
    Some(handle)
}
