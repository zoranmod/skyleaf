use super::{Guid, Hr, Ptr, Stream, Unknown, FAIL, STREAM};
use crate::protocol::*;
use std::{
    ffi::OsString,
    mem::size_of,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    ptr,
    sync::atomic::{AtomicU32, Ordering},
    time::Instant,
};

const FROM_ADDRESS: u32 = 4;
const UNCHANGED_REFCOUNT: u32 = 2;
const MSHCTX_LOCAL: u32 = 0;
const MSHLFLAGS_TABLESTRONG: u32 = 1;
const PAGE_READWRITE: u32 = 4;
const FILE_MAP_WRITE: u32 = 2;
const FILE_MAP_READ: u32 = 4;
const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: u32 = 9;
const LIMIT_ACTIVE_PROCESS: u32 = 0x8;
const LIMIT_PROCESS_MEMORY: u32 = 0x100;
const LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;
const CREATE_NO_WINDOW: u32 = 0x08000000;
const CREATE_SUSPENDED: u32 = 4;
const DIB_RGB_COLORS: u32 = 0;

#[link(name = "ole32")]
extern "system" {
    fn CreateStreamOnHGlobal(global: Ptr, delete: i32, out: *mut Ptr) -> Hr;
    fn GetHGlobalFromStream(stream: Ptr, global: *mut Ptr) -> Hr;
    fn CoGetMarshalSizeMax(
        size: *mut u32,
        iid: *const Guid,
        object: Ptr,
        context: u32,
        reserved: Ptr,
        flags: u32,
    ) -> Hr;
    fn CoMarshalInterface(
        stream: Ptr,
        iid: *const Guid,
        object: Ptr,
        context: u32,
        reserved: Ptr,
        flags: u32,
    ) -> Hr;
    fn CoReleaseMarshalData(stream: Ptr) -> Hr;
    fn CoCreateGuid(guid: *mut Guid) -> Hr;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleExW(flags: u32, address: *const u16, module: *mut Ptr) -> i32;
    fn GetModuleFileNameW(module: Ptr, path: *mut u16, len: u32) -> u32;
    fn GlobalLock(global: Ptr) -> Ptr;
    fn GlobalUnlock(global: Ptr) -> i32;
    fn CreateFileMappingW(file: Ptr, sa: Ptr, protection: u32, high: u32, low: u32, name: *const u16) -> Ptr;
    fn MapViewOfFile(mapping: Ptr, access: u32, high: u32, low: u32, size: usize) -> Ptr;
    fn UnmapViewOfFile(address: Ptr) -> i32;
    fn CloseHandle(handle: Ptr) -> i32;
    fn CreateJobObjectW(sa: Ptr, name: *const u16) -> Ptr;
    fn SetInformationJobObject(job: Ptr, class: u32, info: *const ExtendedLimits, size: u32) -> i32;
    fn CreateProcessW(
        path: *const u16,
        command: *mut u16,
        process_sa: Ptr,
        thread_sa: Ptr,
        inherit: i32,
        flags: u32,
        environment: Ptr,
        directory: *const u16,
        info: *const Startup,
        process: *mut ProcessInfo,
    ) -> i32;
    fn AssignProcessToJobObject(job: Ptr, process: Ptr) -> i32;
    fn TerminateProcess(process: Ptr, exit: u32) -> i32;
    fn ResumeThread(thread: Ptr) -> u32;
    fn GetExitCodeProcess(process: Ptr, code: *mut u32) -> i32;
    fn WaitForSingleObject(handle: Ptr, timeout: u32) -> u32;
}
#[link(name = "gdi32")]
extern "system" {
    fn CreateDIBSection(
        dc: Ptr,
        info: *const DibHeader,
        usage: u32,
        pixels: *mut Ptr,
        section: Ptr,
        offset: u32,
    ) -> Ptr;
    fn DeleteObject(handle: Ptr) -> i32;
}
#[repr(C)]
struct Startup {
    cb: u32,
    reserved: *const u16,
    desktop: *const u16,
    title: *const u16,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    cols: u32,
    rows: u32,
    fill: u32,
    flags: u32,
    show: u16,
    reserved2: u16,
    reserved_ptr: Ptr,
    input: Ptr,
    output: Ptr,
    error: Ptr,
}
#[repr(C)]
struct ProcessInfo {
    process: Ptr,
    thread: Ptr,
    pid: u32,
    tid: u32,
}
#[repr(C)]
struct BasicLimits {
    user_time: i64,
    job_time: i64,
    flags: u32,
    min_ws: usize,
    max_ws: usize,
    active: u32,
    affinity: usize,
    priority: u32,
    scheduling: u32,
}
#[repr(C)]
struct ExtendedLimits {
    basic: BasicLimits,
    io: [u64; 6],
    process_memory: usize,
    job_memory: usize,
    peak_process: usize,
    peak_job: usize,
}
#[repr(C)]
struct DibHeader {
    size: u32,
    w: i32,
    h: i32,
    planes: u16,
    bpp: u16,
    compression: u32,
    bytes: u32,
    xres: i32,
    yres: i32,
    used: u32,
    important: u32,
}
#[repr(C)]
struct StreamPrefix {
    _unknown: Unknown,
    _read: usize,
    _write: usize,
    seek: unsafe extern "system" fn(Ptr, i64, u32, *mut u64) -> Hr,
}
unsafe fn seek(stream: Ptr, whence: u32) -> Result<u64, Hr> {
    let mut pos = 0;
    check(((**(stream as *const *const StreamPrefix)).seek)(
        stream, 0, whence, &mut pos,
    ))?;
    Ok(pos)
}
fn check(hr: Hr) -> Result<(), Hr> {
    if hr < 0 {
        Err(hr)
    } else {
        Ok(())
    }
}
struct Packet(Stream);
impl Drop for Packet {
    fn drop(&mut self) {
        unsafe {
            if seek(self.0 .0, 0).is_ok() {
                CoReleaseMarshalData(self.0 .0);
            }
        }
    }
}
struct Handle(Ptr);
impl Handle {
    fn new(p: Ptr) -> Result<Self, Hr> {
        if p.is_null() {
            Err(FAIL)
        } else {
            Ok(Self(p))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
struct View(Ptr);
impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(self.0);
        }
    }
}
fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain(Some(0)).collect()
}

unsafe fn worker_path() -> Result<PathBuf, Hr> {
    let mut module = ptr::null_mut();
    if GetModuleHandleExW(
        FROM_ADDRESS | UNCHANGED_REFCOUNT,
        super::DllGetClassObject as *const u16,
        &mut module,
    ) == 0
    {
        return Err(FAIL);
    }
    let mut path = vec![0u16; 32768];
    let n = GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) as usize;
    if n == 0 || n >= path.len() {
        return Err(FAIL);
    }
    Ok(PathBuf::from(OsString::from_wide(&path[..n])).with_file_name("skyleaf-thumbnail-worker.exe"))
}

static ACTIVE: AtomicU32 = AtomicU32::new(0);
struct Slot;
impl Drop for Slot {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::Release);
    }
}

pub(super) unsafe fn get(input: Ptr, edge: u32) -> Result<(Ptr, i32), Hr> {
    let started = Instant::now();
    let len = map_len(edge).ok_or(FAIL)?;
    ACTIVE
        .try_update(Ordering::AcqRel, Ordering::Acquire, |n| (n < 3).then_some(n + 1))
        .map_err(|_| FAIL)?;
    let _slot = Slot;
    let mut guid = Guid::new(0);
    check(CoCreateGuid(&mut guid))?;
    let nonce = format!(
        "{:08x}{:04x}{:04x}{:016x}",
        guid.0,
        guid.1,
        guid.2,
        u64::from_be_bytes(guid.3)
    );
    let name = wide(format!("Local\\SkyleafThumb-{nonce}").as_ref());
    let map = Handle::new(CreateFileMappingW(
        usize::MAX as Ptr,
        ptr::null_mut(),
        PAGE_READWRITE,
        0,
        len as u32,
        name.as_ptr(),
    ))?;
    let address = MapViewOfFile(map.0, FILE_MAP_WRITE | FILE_MAP_READ, 0, 0, len);
    if address.is_null() {
        return Err(FAIL);
    }
    let view = View(address);
    let bytes = view.0.cast::<u8>();
    // TABLESTRONG leaves the marshaled reference owned by this apartment even if
    // a decoder times out before it unmarshals the packet.
    let mut estimate = 0;
    check(CoGetMarshalSizeMax(
        &mut estimate,
        &STREAM,
        input,
        MSHCTX_LOCAL,
        ptr::null_mut(),
        MSHLFLAGS_TABLESTRONG,
    ))?;
    if estimate as usize > PACKET {
        return Err(FAIL);
    }
    let mut raw = ptr::null_mut();
    check(CreateStreamOnHGlobal(ptr::null_mut(), 1, &mut raw))?;
    let stream = Stream(raw);
    check(CoMarshalInterface(
        raw,
        &STREAM,
        input,
        MSHCTX_LOCAL,
        ptr::null_mut(),
        MSHLFLAGS_TABLESTRONG,
    ))?;
    let _packet = Packet(stream);
    let size = seek(raw, 1)? as usize;
    if size == 0 || size > PACKET {
        return Err(FAIL);
    }
    let mut global = ptr::null_mut();
    check(GetHGlobalFromStream(raw, &mut global))?;
    let data = GlobalLock(global);
    if data.is_null() {
        return Err(FAIL);
    }
    ptr::copy_nonoverlapping(data.cast::<u8>(), bytes.add(16), size);
    GlobalUnlock(global);
    bytes.cast::<u32>().write(size as u32);

    let job = Handle::new(CreateJobObjectW(ptr::null_mut(), ptr::null()))?;
    let mut limits: ExtendedLimits = std::mem::zeroed();
    // ACTIVE_PROCESS | PROCESS_MEMORY | KILL_ON_JOB_CLOSE
    limits.basic.flags = LIMIT_ACTIVE_PROCESS | LIMIT_PROCESS_MEMORY | LIMIT_KILL_ON_JOB_CLOSE;
    limits.basic.active = 1;
    limits.process_memory = JOB_MEMORY;
    if SetInformationJobObject(
        job.0,
        JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
        &limits,
        size_of::<ExtendedLimits>() as u32,
    ) == 0
    {
        return Err(FAIL);
    }
    let exe = worker_path()?;
    let application = wide(exe.as_os_str());
    let mut cmd = wide(format!("worker --render {nonce} {edge}").as_ref());
    let mut startup: Startup = std::mem::zeroed();
    startup.cb = size_of::<Startup>() as u32;
    let mut pi: ProcessInfo = std::mem::zeroed();
    // Do not inherit any Explorer/prevhost handles. The worker must enter the job
    // before even its CRT can run. Its only IPC is a per-request pagefile mapping.
    if CreateProcessW(
        application.as_ptr(),
        cmd.as_mut_ptr(),
        ptr::null_mut(),
        ptr::null_mut(),
        0,
        CREATE_NO_WINDOW | CREATE_SUSPENDED,
        ptr::null_mut(),
        ptr::null(),
        &startup,
        &mut pi,
    ) == 0
    {
        return Err(FAIL);
    }
    let child = Handle::new(pi.process)?;
    let thread = Handle::new(pi.thread)?;
    if AssignProcessToJobObject(job.0, child.0) == 0 {
        TerminateProcess(child.0, 1);
        return Err(FAIL);
    }
    if ResumeThread(thread.0) == u32::MAX {
        return Err(FAIL);
    }
    let remaining = DEADLINE_MS.saturating_sub(started.elapsed().as_millis().min(u32::MAX as u128) as u32);
    // Do not dispatch an arbitrary incoming GetThumbnail or stream call inside
    // this wait. A blocked apartment-local stream falls back within the same limit.
    if WaitForSingleObject(child.0, remaining) != 0 {
        return Err(0x800705b4u32 as i32);
    }
    let mut code = 1;
    if GetExitCodeProcess(child.0, &mut code) == 0 || code != 0 {
        return Err(FAIL);
    }
    let w = bytes.cast::<u32>().add(1).read_volatile();
    let h = bytes.cast::<u32>().add(2).read_volatile();
    let mode = bytes.cast::<u32>().add(3).read_volatile();
    if w == 0 || h == 0 || w > edge || h > edge || !(1..=2).contains(&mode) {
        return Err(FAIL);
    }
    let header = DibHeader {
        size: size_of::<DibHeader>() as u32,
        w: w as i32,
        h: -(h as i32),
        planes: 1,
        bpp: 32,
        compression: 0,
        bytes: w * h * 4,
        xres: 0,
        yres: 0,
        used: 0,
        important: 0,
    };
    let mut output = ptr::null_mut();
    // The caller takes ownership of this top-down DIB only on success.
    let dib = CreateDIBSection(
        ptr::null_mut(),
        &header,
        DIB_RGB_COLORS,
        &mut output,
        ptr::null_mut(),
        0,
    );
    if dib.is_null() {
        return Err(FAIL);
    }
    if output.is_null() {
        DeleteObject(dib);
        return Err(FAIL);
    }
    ptr::copy_nonoverlapping(bytes.add(PIXELS), output.cast::<u8>(), (w * h * 4) as usize);
    Ok((dib, mode as i32))
}
