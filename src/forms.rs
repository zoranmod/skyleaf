//! Filling in PDF forms (AcroForms) with PDFium's own form-fill engine, on the PDF thread.
//!
//! PDFium draws the fields (values, caret, selection, highlight) and handles the editing; Skyleaf
//! hands it clicks and keys and redraws what it says changed. The engine calls back through the
//! FormInfo table below: what it asks for lands in FormState, which the PDF thread reads after
//! each event. No JavaScript (this PDFium is built without V8), no XFA.

use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::time::{Duration, Instant};

pub type FPage = *mut c_void;
pub type FDoc = *mut c_void;

// (the kinds of field, as PDFium numbers them; 1 is a button)
pub const FIELD_CHECKBOX: u8 = 2;
pub const FIELD_RADIO: u8 = 3;
pub const FIELD_COMBO: u8 = 4;
pub const FIELD_LIST: u8 = 5;
pub const FIELD_TEXT: u8 = 6;

/// Modifier flags as PDFium's form events take them.
pub const MOD_SHIFT: i32 = 1;
pub const MOD_CTRL: i32 = 2;
pub const MOD_ALT: i32 = 4;
pub const MOD_LBUTTON: i32 = 1 << 6;

#[repr(C)]
#[derive(Default)]
struct SystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

type TimerCallback = unsafe extern "C" fn(i32);

/// PDFium's FPDF_FORMFILLINFO (version 1: the stable interface), with Skyleaf's state after it.
#[repr(C)]
pub struct FormInfo {
    version: i32,
    release: Option<unsafe extern "C" fn(*mut FormInfo)>,
    invalidate: Option<unsafe extern "C" fn(*mut FormInfo, FPage, f64, f64, f64, f64)>,
    output_selected_rect: Option<unsafe extern "C" fn(*mut FormInfo, FPage, f64, f64, f64, f64)>,
    set_cursor: Option<unsafe extern "C" fn(*mut FormInfo, i32)>,
    set_timer: Option<unsafe extern "C" fn(*mut FormInfo, i32, Option<TimerCallback>) -> i32>,
    kill_timer: Option<unsafe extern "C" fn(*mut FormInfo, i32)>,
    get_local_time: Option<unsafe extern "C" fn(*mut FormInfo) -> SystemTime>,
    on_change: Option<unsafe extern "C" fn(*mut FormInfo)>,
    get_page: Option<unsafe extern "C" fn(*mut FormInfo, FDoc, i32) -> FPage>,
    get_current_page: Option<unsafe extern "C" fn(*mut FormInfo, FDoc) -> FPage>,
    get_rotation: Option<unsafe extern "C" fn(*mut FormInfo, FPage) -> i32>,
    execute_named_action: Option<unsafe extern "C" fn(*mut FormInfo, *const c_char)>,
    set_text_field_focus: Option<unsafe extern "C" fn(*mut FormInfo, *const u16, u32, i32)>,
    do_uri_action: Option<unsafe extern "C" fn(*mut FormInfo, *const c_char)>,
    do_goto_action: Option<unsafe extern "C" fn(*mut FormInfo, i32, i32, *mut f32, i32)>,
    js_platform: *mut c_void,
    xfa_disabled: i32,
    /// Version 2 (XFA) callbacks: never called with version 1, kept null for the layout.
    v2: [*mut c_void; 17],
    /// Skyleaf's side (not read by PDFium).
    pub state: FormState,
}

/// What the engine asked for since it was last looked at.
#[derive(Default)]
pub struct FormState {
    /// Rectangles to redraw, in page coordinates, by page handle.
    pub invalid: Vec<(FPage, [f64; 4])>,
    /// A field's value changed (the document now differs from the file).
    pub changed: bool,
    /// The pages the engine knows (loaded and announced to it), by index.
    pub pages: HashMap<i32, FPage>,
    timers: Vec<Timer>,
}

/// Timer ids for every document (PDFium looks timers up by id across the process).
static NEXT_TIMER: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(1);
/// Per document, including timers waiting to run while another window has the PDF engine.
const MAX_FORM_TIMERS: usize = 64;

struct Timer {
    id: i32,
    every: Duration,
    due: Instant,
    call: TimerCallback,
}

fn state<'a>(this: *mut FormInfo) -> &'a mut FormState {
    unsafe { &mut (*this).state }
}

unsafe extern "C" fn cb_release(_: *mut FormInfo) {}

unsafe extern "C" fn cb_invalidate(this: *mut FormInfo, page: FPage, l: f64, t: f64, r: f64, b: f64) {
    // PDFium can invalidate the same field many times during a single paste.
    // Coalesce now, before allocating or converting to device coordinates.
    let invalid = &mut state(this).invalid;
    let rect = [l.min(r), t.min(b), l.max(r), t.max(b)];
    if let Some((_, old)) = invalid.iter_mut().find(|(p, _)| *p == page) {
        *old = [old[0].min(rect[0]), old[1].min(rect[1]), old[2].max(rect[2]), old[3].max(rect[3])];
    } else {
        invalid.push((page, rect));
    }
}

unsafe extern "C" fn cb_set_cursor(_: *mut FormInfo, _: i32) {}

unsafe extern "C" fn cb_set_timer(this: *mut FormInfo, ms: i32, call: Option<TimerCallback>) -> i32 {
    use std::sync::atomic::Ordering::Relaxed;
    let s = state(this);
    let Some(call) = call else { return 0 };
    if s.timers.len() >= MAX_FORM_TIMERS || s.timers.try_reserve(1).is_err() {
        return 0;
    }
    let Ok(id) = NEXT_TIMER.try_update(Relaxed, Relaxed, |n| n.checked_add(1)) else { return 0 };
    let every = Duration::from_millis(ms.clamp(10, 60_000) as u64);
    s.timers.push(Timer { id, every, due: Instant::now() + every, call });
    id
}

unsafe extern "C" fn cb_kill_timer(this: *mut FormInfo, id: i32) {
    state(this).timers.retain(|t| t.id != id);
}

unsafe extern "C" fn cb_local_time(_: *mut FormInfo) -> SystemTime {
    // (only used by date fields' JavaScript, which this PDFium doesn't run)
    SystemTime { year: 2000, month: 1, day: 1, ..Default::default() }
}

unsafe extern "C" fn cb_on_change(this: *mut FormInfo) {
    state(this).changed = true;
}

unsafe extern "C" fn cb_get_page(this: *mut FormInfo, _: FDoc, index: i32) -> FPage {
    state(this).pages.get(&index).copied().unwrap_or(std::ptr::null_mut())
}

unsafe extern "C" fn cb_current_page(this: *mut FormInfo, _: FDoc) -> FPage {
    state(this).pages.values().next().copied().unwrap_or(std::ptr::null_mut())
}

unsafe extern "C" fn cb_rotation(_: *mut FormInfo, _: FPage) -> i32 {
    0
}

unsafe extern "C" fn cb_named_action(_: *mut FormInfo, _: *const c_char) {}
unsafe extern "C" fn cb_text_focus(_: *mut FormInfo, _: *const u16, _: u32, _: i32) {}
// (push buttons that open web addresses are not followed: links on the page are, with their checks)
unsafe extern "C" fn cb_uri(_: *mut FormInfo, _: *const c_char) {}
unsafe extern "C" fn cb_goto(_: *mut FormInfo, _: i32, _: i32, _: *mut f32, _: i32) {}

impl FormInfo {
    /// A new table, boxed (PDFium keeps its address).
    pub fn new() -> Box<FormInfo> {
        Box::new(FormInfo {
            version: 1,
            release: Some(cb_release),
            invalidate: Some(cb_invalidate),
            // (left unset: PDFium then paints the selection in a field itself)
            output_selected_rect: None,
            set_cursor: Some(cb_set_cursor),
            set_timer: Some(cb_set_timer),
            kill_timer: Some(cb_kill_timer),
            get_local_time: Some(cb_local_time),
            on_change: Some(cb_on_change),
            get_page: Some(cb_get_page),
            get_current_page: Some(cb_current_page),
            get_rotation: Some(cb_rotation),
            execute_named_action: Some(cb_named_action),
            set_text_field_focus: Some(cb_text_focus),
            do_uri_action: Some(cb_uri),
            do_goto_action: Some(cb_goto),
            js_platform: std::ptr::null_mut(),
            xfa_disabled: 1,
            v2: [std::ptr::null_mut(); 17],
            state: FormState::default(),
        })
    }

    /// When the next timer is due.
    ///
    /// Safety: `this` is a live table (no Rust reference to it is held across PDFium calls:
    /// PDFium writes to it from its callbacks).
    pub unsafe fn next_timer(this: *mut FormInfo) -> Option<Instant> {
        unsafe { (*this).state.timers.iter().map(|t| t.due).min() }
    }

    /// Runs the timers that are due (the caret's blink); when the next one is due.
    ///
    /// Safety: as `next_timer`.
    pub unsafe fn run_timers(this: *mut FormInfo) -> Option<Instant> {
        let now = Instant::now();
        let due: Vec<(i32, TimerCallback)> = unsafe {
            let s = &mut (*this).state;
            let due = s.timers.iter().filter(|t| t.due <= now).map(|t| (t.id, t.call)).collect();
            for t in s.timers.iter_mut().filter(|t| t.due <= now) {
                t.due = now + t.every;
            }
            due
        };
        for (id, call) in due {
            // (a timer killed by an earlier callback in this round is skipped)
            if unsafe { (*this).state.timers.iter().any(|t| t.id == id) } {
                unsafe { call(id) };
            }
        }
        unsafe { Self::next_timer(this) }
    }
}

/// PDFium's FPDF_FILEWRITE, writing straight into a file (a large PDF is never held in memory).
#[repr(C)]
pub struct Writer {
    version: i32,
    write_block: unsafe extern "C" fn(*mut Writer, *const c_void, u32) -> i32,
    file: std::io::BufWriter<std::fs::File>,
    pub written: u64,
    pub failed: bool,
}

unsafe extern "C" fn write_block(this: *mut Writer, data: *const c_void, size: u32) -> i32 {
    use std::io::Write;
    let Some(w) = (unsafe { this.as_mut() }) else { return 0 };
    if w.failed || (size != 0 && data.is_null()) {
        w.failed = true;
        return 0;
    }
    if size > 0 {
        let bytes = unsafe { std::slice::from_raw_parts(data as *const u8, size as usize) };
        if w.file.write_all(bytes).is_err() {
            w.failed = true;
            return 0;
        }
        w.written += size as u64;
    }
    1
}

/// Exclusively create a sibling. A pre-existing name is never reused, even
/// when the app is saving two different formats with the same stem.
pub(crate) fn create_temp(path: &std::path::Path) -> Result<(std::fs::File, std::path::PathBuf), SaveError> {
    use std::os::windows::fs::OpenOptionsExt;
    let mut n = 0u32;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true).share_mode(windows::Win32::Storage::FileSystem::FILE_SHARE_READ.0);
    loop {
        let tmp = temp_for(path, n);
        match options.open(&tmp) {
            Ok(file) => return Ok((file, tmp)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 50 => n += 1,
            Err(e) => return Err(map_io(e)),
        }
    }
}

impl Writer {
    pub fn create(path: &std::path::Path) -> Result<(Writer, std::path::PathBuf), SaveError> {
        let (file, tmp) = create_temp(path)?;
        let w = Writer { version: 1, write_block, file: std::io::BufWriter::new(file), written: 0, failed: false };
        Ok((w, tmp))
    }

    /// Everything on the disk (flushed and synced).
    pub fn finish(self) -> Result<(), SaveError> {
        let file = self.file.into_inner().map_err(|e| map_io(e.into_error()))?;
        file.sync_all().map_err(map_io)
    }
}

/// Why a save didn't work.
#[derive(Clone, Debug, PartialEq)]
pub enum SaveError {
    ReadOnly,
    Locked,
    /// The file was changed (or replaced) by another app since it was opened.
    Changed,
    Other(String),
}

/// PDFium's FPDF_FILEWRITE into memory (a copy of the document to print from).
#[repr(C)]
pub struct MemWriter {
    version: i32,
    write_block: unsafe extern "C" fn(*mut MemWriter, *const c_void, u32) -> i32,
    pub out: Vec<u8>,
    pub failed: bool,
}

unsafe extern "C" fn mem_block(this: *mut MemWriter, data: *const c_void, size: u32) -> i32 {
    if size == 0 { return 1; }
    if this.is_null() { return 0; }
    let writer = unsafe { &mut *this };
    if data.is_null() || writer.failed || writer.out.try_reserve(size as usize).is_err() {
        writer.failed = true;
        return 0;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data as *const u8, size as usize) };
    writer.out.extend_from_slice(bytes);
    1
}

impl MemWriter {
    pub fn new() -> MemWriter {
        MemWriter { version: 1, write_block: mem_block, out: Vec::new(), failed: false }
    }
}

pub(crate) fn map_io(e: std::io::Error) -> SaveError {
    match (e.kind(), e.raw_os_error()) {
        (std::io::ErrorKind::PermissionDenied, _) | (_, Some(5)) => SaveError::ReadOnly,
        (_, Some(32)) | (_, Some(33)) => SaveError::Locked,
        _ => SaveError::Other(e.to_string()),
    }
}

/// Where a file is written before it replaces `path` (try `n`).
fn temp_for(path: &std::path::Path, n: u32) -> std::path::PathBuf {
    path.with_extension(format!("skyleaf-{}-{n}.tmp", std::process::id()))
}

/// Shell items may capitalize existing parent folders differently from a
/// typed path. File identity is still checked separately before replacement.
pub fn same_path(a: &std::path::Path, b: &std::path::Path) -> bool {
    a == b || a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
        || a.to_str().zip(b.to_str()).is_some_and(|(a, b)| a.to_lowercase() == b.to_lowercase())
}

/// A Save As request carries the identity seen at Windows' overwrite prompt.
/// Without that prompt the destination must still be a new file.
pub enum SaveTarget {
    Current,
    Chosen { path: std::path::PathBuf, expected: Option<FileStamp> },
}

impl SaveTarget {
    pub fn path<'a>(&'a self, current: &'a std::path::Path) -> &'a std::path::Path {
        match self {
            Self::Current => current,
            Self::Chosen { path, .. } => path,
        }
    }
}

/// Windows file identity also detects replacement by an equal-size, equal-timestamp copy.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FileStamp {
    volume: u32,
    index: u64,
    modified: u64,
    len: u64,
}

impl FileStamp {
    pub(crate) fn same_file(self, other: Self) -> bool {
        self.volume == other.volume && self.index == other.index
    }

    /// Whether this is `other` after a move. Memory cards (FAT, exFAT) number a file by its
    /// place in the folder, so there the size and time have to do.
    fn moved_from(self, other: Self, stable_ids: bool) -> bool {
        if stable_ids { self == other } else { (self.volume, self.modified, self.len) == (other.volume, other.modified, other.len) }
    }

    /// A view-only rotation belongs to this version, not a future photo with
    /// the same path. The token is local to the reader's position history.
    pub(crate) fn version_tag(self) -> String {
        format!("{:x}.{:x}.{:x}.{:x}", self.volume, self.index, self.modified, self.len)
    }
}

/// Whether the disk `file` is on keeps a file's number when it is moved or renamed.
fn stable_ids(file: &std::path::Path) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::GetVolumeInformationByHandleW;
    use windows::Win32::System::SystemServices::FILE_SUPPORTS_OPEN_BY_FILE_ID;
    let Ok(file) = std::fs::File::open(file) else { return true };
    let mut flags = 0;
    let known = unsafe { GetVolumeInformationByHandleW(HANDLE(file.as_raw_handle()), None, None, None, Some(&mut flags), None) }.is_ok();
    !known || flags & FILE_SUPPORTS_OPEN_BY_FILE_ID != 0
}

pub fn file_stamp(file: &std::fs::File) -> Option<FileStamp> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.ok()?;
    let pair = |hi: u32, lo: u32| u64::from(hi) << 32 | u64::from(lo);
    Some(FileStamp { volume: info.dwVolumeSerialNumber, index: pair(info.nFileIndexHigh, info.nFileIndexLow),
        modified: pair(info.ftLastWriteTime.dwHighDateTime, info.ftLastWriteTime.dwLowDateTime),
        len: pair(info.nFileSizeHigh, info.nFileSizeLow) })
}

pub fn stamp(path: &std::path::Path) -> Option<FileStamp> {
    file_stamp(&std::fs::File::open(path).ok()?)
}

/// Capture the destination before serializing, including absence for a new Save As file.
pub fn destination_stamp(path: &std::path::Path) -> Result<Option<FileStamp>, SaveError> {
    match std::fs::File::open(path) {
        Ok(file) => file_stamp(&file).map(Some).ok_or(SaveError::Changed),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(map_io(err)),
    }
}

/// Before writing: a file marked read-only can't be saved over.
pub fn check_writable(path: &std::path::Path) -> Result<(), SaveError> {
    if std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) {
        return Err(SaveError::ReadOnly);
    }
    Ok(())
}

/// Serialize the final comparison and replacement between Skyleaf processes.
/// Tag the *old file*, not a spelling of its path. A second writer must either
/// see this guard or see the new file when it rechecks the destination.
struct SaveGuard(windows::Win32::Foundation::HANDLE);

impl SaveGuard {
    fn acquire(stamp: FileStamp) -> Result<Self, SaveError> {
        use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
        use windows::Win32::System::Threading::CreateMutexW;
        let name = windows::core::HSTRING::from(format!(
            r"Local\Skyleaf.Save.{:08x}.{:016x}", stamp.volume, stamp.index));
        let guard = Self(unsafe { CreateMutexW(None, false, &name) }.map_err(|_| SaveError::Locked)?);
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            return Err(SaveError::Locked);
        }
        Ok(guard)
    }
}

impl Drop for SaveGuard {
    fn drop(&mut self) {
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(self.0) };
    }
}

/// Puts the written temporary file in the place of `path` (removed if that fails). An existing
/// file is replaced the way Windows does it for documents (its permissions, attributes and
/// other streams are kept); a new one is simply renamed into place.
pub fn replace(tmp: &std::path::Path, path: &std::path::Path, expected: Option<FileStamp>) -> Result<FileStamp, SaveError> {
    replace_checked(tmp, path, expected, None)
}

/// When the encoded image has been independently checked, reject a replacement
/// of that temporary file between validation and the final move.
pub(crate) fn replace_checked(
    tmp: &std::path::Path, path: &std::path::Path, expected: Option<FileStamp>, verified: Option<FileStamp>,
) -> Result<FileStamp, SaveError> {
    use windows::Win32::Storage::FileSystem::{MoveFileW, ReplaceFileW, REPLACE_FILE_FLAGS};
    use windows::core::HSTRING;
    let (source, destination) = (HSTRING::from(tmp.as_os_str()), HSTRING::from(path.as_os_str()));
    let mut recovery = tmp.as_os_str().to_owned();
    recovery.push(".recovery");
    let recovery = std::path::PathBuf::from(recovery);
    let mut backup = recovery.join("original");
    if let Some(ext) = path.extension() { backup.set_extension(ext); }
    // Never clean up another writer's file, even when a later operation
    // fails after validation and someone has replaced the temporary path.
    let remove_temp = || {
        if verified.is_none() || stamp(tmp) == verified {
            let _ = std::fs::remove_file(tmp);
        }
    };
    let discard = |_: &SaveError| remove_temp();
    // Keep the identity of the file we actually prepared, even if a different
    // writer replaces it immediately after this save.
    let written = stamp(tmp).ok_or(SaveError::Changed).inspect_err(discard)?;
    if verified.is_some_and(|v| v != written) { return Err(SaveError::Changed); }
    let stable = stable_ids(tmp);
    let moved = |now: Option<FileStamp>, before: FileStamp| now.is_some_and(|now| now.moved_from(before, stable));
    let _guard = expected.map(SaveGuard::acquire).transpose().inspect_err(discard)?;
    let current = destination_stamp(path).inspect_err(discard)?;
    if current != expected {
        remove_temp();
        return Err(SaveError::Changed);
    }
    let existing = expected.is_some();
    let result = if existing {
        if let Err(e) = std::fs::create_dir(&recovery) {
            remove_temp();
            return Err(map_io(e));
        }
        if verified.is_some() && (stamp(tmp) != Some(written) || stamp(path) != expected) {
            let _ = std::fs::remove_dir(&recovery);
            remove_temp();
            return Err(SaveError::Changed);
        }
        unsafe { ReplaceFileW(&destination, &source, &HSTRING::from(backup.as_os_str()), REPLACE_FILE_FLAGS(0), None, None) }
    } else {
        if verified.is_some() && stamp(tmp) != Some(written) { return Err(SaveError::Changed); }
        unsafe { MoveFileW(&source, &destination) }
    };
    if existing {
        if result.is_ok() {
            // External editors do not take our guard. If one won the last
            // instant before ReplaceFile, keep its version and report both.
            if verified.is_some() && !moved(stamp(path), written) {
                return Err(SaveError::Other(format!(
                    "The new file changed during saving. The original is at {}.", backup.display())));
            }
            if !expected.is_some_and(|before| moved(stamp(&backup), before)) {
                return Err(SaveError::Other(format!(
                    "The original changed during saving. Its copy is at {}. Your edits are at {}.",
                    backup.display(), path.display())));
            }
            let _ = std::fs::remove_file(&backup);
        } else if backup.exists() {
            // A partially completed ReplaceFile can have moved the original already.
            // MoveFile cannot overwrite a file another program just put back.
            let _ = unsafe { MoveFileW(&HSTRING::from(backup.as_os_str()), &destination) };
        }
        let _ = std::fs::remove_dir(&recovery);
    }
    // (the number it has in its new place)
    let settled = || if stable { written } else { stamp(path).unwrap_or(written) };
    result.map(|_| settled()).map_err(|err| {
        let e = std::io::Error::from_raw_os_error(err.code().0 & 0xffff);
        if backup.exists() {
            return SaveError::Other(format!("Windows interrupted the save. Original: {}. Edited copy: {}", backup.display(), tmp.display()));
        }
        remove_temp();
        // (access denied on a file that isn't read-only: another app holds it open)
        match map_io(e) {
            SaveError::ReadOnly if !std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) => SaveError::Locked,
            other => other,
        }
    })
}

/// Writes `bytes` to `path` whole or not at all.
#[cfg(test)]
pub fn write_file(path: &std::path::Path, bytes: &[u8]) -> Result<(), SaveError> {
    use std::io::Write;
    check_writable(path)?;
    let expected = destination_stamp(path)?;
    let (w, tmp) = Writer::create(path)?;
    let mut file = w.file;
    file.write_all(bytes).map_err(map_io)?;
    drop(file);
    replace(&tmp, path, expected).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_limit_is_per_document_and_killing_a_timer_releases_a_slot() {
        unsafe extern "C" fn tick(_: i32) {}
        let mut first = FormInfo::new();
        let mut second = FormInfo::new();
        let set = |info: &mut FormInfo| unsafe { cb_set_timer(info, 300, Some(tick)) };
        let id = set(&mut first);
        assert!(id > 0);
        for _ in 1..MAX_FORM_TIMERS {
            assert!(set(&mut first) > 0);
        }
        assert_eq!(set(&mut first), 0);
        assert!(set(&mut second) > 0);
        unsafe { cb_kill_timer(&mut *first, id) };
        let next = set(&mut first);
        assert!(next > 0 && next != id);
        assert_eq!(first.state.timers.len(), MAX_FORM_TIMERS);
    }

    #[test]
    fn invalidations_are_bounded_by_open_pages() {
        let mut info = FormInfo::new();
        let page = std::ptr::dangling_mut::<c_void>();
        for y in 0..10_000 {
            unsafe { cb_invalidate(&mut *info, page, 2., y as f64 + 1., 8., y as f64); }
        }
        assert_eq!(info.state.invalid, [(page, [2., 0., 8., 10_000.])]);
    }

    #[test]
    fn the_table_is_laid_out_as_pdfium_expects() {
        // version, 15 callbacks, JS platform, xfa_disabled (padded), 17 more pointers
        let p = size_of::<*const c_void>();
        let before_state = std::mem::offset_of!(FormInfo, state);
        assert_eq!(std::mem::offset_of!(FormInfo, js_platform), p * 16);
        assert_eq!(before_state, p * 16 + p + p + 17 * p);
    }

    #[test]
    fn equal_size_and_time_do_not_identify_a_replaced_file() {
        let path = std::env::temp_dir().join(format!("skyleaf-stamp-{}.pdf", std::process::id()));
        let other = path.with_extension("replacement");
        std::fs::write(&path, b"one").unwrap();
        let original = std::fs::File::open(&path).unwrap();
        let before = file_stamp(&original).unwrap();
        std::fs::write(&other, b"two").unwrap();
        std::fs::File::options().write(true).open(&other).unwrap().set_modified(original.metadata().unwrap().modified().unwrap()).unwrap();
        std::fs::rename(&other, &path).unwrap();
        assert_ne!(stamp(&path), Some(before));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn save_as_preserves_a_destination_created_while_writing() {
        let dest = std::env::temp_dir().join(format!("skyleaf-save-race-{}.pdf", std::process::id()));
        let (writer, tmp) = Writer::create(&dest).unwrap();
        drop(writer);
        std::fs::write(&dest, b"another document").unwrap();
        assert!(matches!(replace(&tmp, &dest, None), Err(SaveError::Changed)));
        assert_eq!(std::fs::read(&dest).unwrap(), b"another document");
        assert!(!tmp.exists());
        std::fs::remove_file(dest).unwrap();
    }

    #[test]
    fn competing_writers_cannot_both_commit_the_same_revision() {
        let path = std::env::temp_dir().join(format!("skyleaf-writers-{}.pdf", std::process::id()));
        write_file(&path, b"first").unwrap();
        let before = stamp(&path).unwrap();
        let lock = SaveGuard::acquire(before).unwrap();
        assert_eq!(write_file(&path, b"other"), Err(SaveError::Locked));
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        drop(lock);
        let (w, tmp) = Writer::create(&path).unwrap();
        drop(w);
        write_file(&path, b"newer").unwrap();
        assert_eq!(replace(&tmp, &path, Some(before)), Err(SaveError::Changed));
        assert!(!tmp.exists());
        assert_eq!(std::fs::read(&path).unwrap(), b"newer");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn writes_whole_files() {
        let path = std::env::temp_dir().join(format!("skyleaf-write-{}.pdf", std::process::id()));
        write_file(&path, b"one").unwrap();
        write_file(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        let _ = std::fs::remove_file(&path);
    }
}
