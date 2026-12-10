//! Start-up timings, measured from the moment Windows created the process (so the time before
//! `main` counts too). Off unless SKYLEAF_BENCH names a file to append them to.

use std::sync::Mutex;
use std::sync::OnceLock;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

static MARKS: Mutex<Vec<(&'static str, f64)>> = Mutex::new(Vec::new());
static ENABLED: OnceLock<Option<String>> = OnceLock::new();

fn ticks(t: FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
}

/// Milliseconds since this process was created.
pub fn since_launch_ms() -> f64 {
    let (mut created, mut a, mut b, mut c) = Default::default();
    let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, &mut a, &mut b, &mut c) }.is_ok();
    if !ok {
        return 0.0;
    }
    let now = unsafe { GetSystemTimePreciseAsFileTime() };
    (ticks(now).saturating_sub(ticks(created))) as f64 / 10_000.0
}

pub fn bench_file() -> Option<&'static str> {
    ENABLED.get_or_init(|| std::env::var("SKYLEAF_BENCH").ok().filter(|s| !s.is_empty())).as_deref()
}

pub fn mark(what: &'static str) {
    if bench_file().is_some() {
        MARKS.lock().unwrap().push((what, since_launch_ms()));
    }
}

static ZOOM: OnceLock<Option<String>> = OnceLock::new();
static ZOOM_LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Whether zoom frames are being timed (SKYLEAF_ZOOM_TRACE names the file to append them to).
pub fn zooming() -> bool {
    ZOOM.get_or_init(|| std::env::var("SKYLEAF_ZOOM_TRACE").ok().filter(|s| !s.is_empty())).is_some()
}

/// Notes one line for the zoom trace, with the time (ms since the process started). The text is
/// only made while tracing; lines are kept in memory until `zoom_flush`.
pub fn zoom(what: impl FnOnce() -> String) {
    if zooming() {
        ZOOM_LINES.lock().unwrap().push(format!("{:.3} {}", since_launch_ms(), what()));
    }
}

/// Writes the zoom trace's lines out (called once things are at rest, never in a moving frame).
pub fn zoom_flush() {
    let Some(Some(path)) = ZOOM.get() else { return };
    let lines = std::mem::take(&mut *ZOOM_LINES.lock().unwrap());
    if lines.is_empty() {
        return;
    }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{}", lines.join("\n"));
    }
}

/// Appends one line ("main=12.3 pdfium loaded=20.1 …") to the bench file.
pub fn flush() {
    let Some(path) = bench_file() else { return };
    let line = MARKS
        .lock()
        .unwrap()
        .iter()
        .map(|(k, v)| format!("{k}={v:.1}"))
        .collect::<Vec<_>>()
        .join(" | ");
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}
