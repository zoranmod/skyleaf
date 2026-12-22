//! The in-process part of the Explorer extension. It only marshals the Shell's
//! read-only input stream, supervises a child and returns a bounded DIB.
mod broker;
#[allow(dead_code)]
mod protocol;

use std::{
    ffi::c_void,
    panic::{catch_unwind, AssertUnwindSafe},
    ptr,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        OnceLock,
    },
};
type Ptr = *mut c_void;
type Hr = i32;
const OK: Hr = 0;
const FAIL: Hr = 0x80004005u32 as i32;
const NO_INTERFACE: Hr = 0x80004002u32 as i32;
const POINTER: Hr = 0x80004003u32 as i32;
const INVALID: Hr = 0x80070057u32 as i32;

#[derive(Clone, Copy, Eq, PartialEq)]
#[repr(C)]
pub struct Guid(u32, u16, u16, [u8; 8]);
impl Guid {
    const fn new(bits: u128) -> Self {
        Self(
            (bits >> 96) as u32,
            (bits >> 80) as u16,
            (bits >> 64) as u16,
            (bits as u64).to_be_bytes(),
        )
    }
}

const UNKNOWN: Guid = Guid::new(0x00000000_0000_0000_c000_000000000046);
const FACTORY: Guid = Guid::new(0x00000001_0000_0000_c000_000000000046);
const STREAM: Guid = Guid::new(0x0000000c_0000_0000_c000_000000000046);
const INITIALIZE: Guid = Guid::new(0xb824b49d_22ac_4161_ac8a_9916e8fa3f7f);
const PROVIDER: Guid = Guid::new(0xe357fccd_a995_4576_b01f_234630154e96);
const CLASS: Guid = Guid::new(protocol::CLSID);

#[repr(C)]
struct Unknown {
    query: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr,
    add: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
}
const BASE: Unknown = Unknown { query, add, release };
#[repr(C)]
struct FactoryTable(
    Unknown,
    unsafe extern "system" fn(Ptr, Ptr, *const Guid, *mut Ptr) -> Hr,
    unsafe extern "system" fn(Ptr, i32) -> Hr,
);
#[repr(C)]
struct InitTable(Unknown, unsafe extern "system" fn(Ptr, Ptr, u32) -> Hr);
#[repr(C)]
struct ThumbTable(Unknown, unsafe extern "system" fn(Ptr, u32, *mut Ptr, *mut i32) -> Hr);
static FACTORY_TABLE: FactoryTable = FactoryTable(BASE, create, lock_server);
static INIT_TABLE: InitTable = InitTable(BASE, initialize);
static THUMB_TABLE: ThumbTable = ThumbTable(BASE, thumbnail);

#[repr(C)]
struct Face {
    vtable: *const c_void,
    owner: *mut Object,
}
// Both interface pointers refer to one immovable Box. Its initial reference is
// handed to QueryInterface and every interface shares the same atomic count.
struct Object {
    first: Face,
    init: Face,
    factory: bool,
    refs: AtomicU32,
    stream: OnceLock<Stream>,
    busy: AtomicBool,
}
struct Stream(Ptr);
impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            ((**(self.0 as *const *const Unknown)).release)(self.0);
        }
    }
}
static LIVE: AtomicU32 = AtomicU32::new(0);
static LOCKS: AtomicU32 = AtomicU32::new(0);

fn boundary<T>(fallback: T, body: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(body)).unwrap_or(fallback)
}
unsafe fn object<'a>(this: Ptr) -> &'a Object {
    &*(*(this as *const Face)).owner
}

unsafe fn make(factory: bool, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() {
        return POINTER;
    }
    *out = ptr::null_mut();
    let primary = if factory {
        (&FACTORY_TABLE as *const FactoryTable).cast()
    } else {
        (&THUMB_TABLE as *const ThumbTable).cast()
    };
    let mut obj = Box::new(Object {
        first: Face {
            vtable: primary,
            owner: ptr::null_mut(),
        },
        init: Face {
            vtable: (&INIT_TABLE as *const InitTable).cast(),
            owner: ptr::null_mut(),
        },
        factory,
        refs: AtomicU32::new(1),
        stream: OnceLock::new(),
        busy: AtomicBool::new(false),
    });
    let owner = &mut *obj as *mut Object;
    obj.first.owner = owner;
    obj.init.owner = owner;
    let ptr = Box::into_raw(obj);
    LIVE.fetch_add(1, Ordering::SeqCst);
    let first = ptr::addr_of_mut!((*ptr).first).cast();
    let result = query(first, iid, out);
    release(first);
    result
}

unsafe extern "system" fn query(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    boundary(FAIL, || {
        if out.is_null() {
            return POINTER;
        }
        *out = ptr::null_mut();
        if iid.is_null() || this.is_null() {
            return POINTER;
        }
        let obj = object(this);
        let face = if *iid == UNKNOWN || (obj.factory && *iid == FACTORY) || (!obj.factory && *iid == PROVIDER) {
            &obj.first
        } else if !obj.factory && *iid == INITIALIZE {
            &obj.init
        } else {
            return NO_INTERFACE;
        };
        obj.refs.fetch_add(1, Ordering::Relaxed);
        *out = (face as *const Face).cast_mut().cast();
        OK
    })
}
unsafe extern "system" fn add(this: Ptr) -> u32 {
    boundary(0, || {
        if this.is_null() {
            0
        } else {
            object(this).refs.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
        }
    })
}
unsafe extern "system" fn release(this: Ptr) -> u32 {
    boundary(0, || {
        if this.is_null() {
            return 0;
        }
        let owner = (*(this as *const Face)).owner;
        let old = (*owner).refs.fetch_sub(1, Ordering::AcqRel);
        if old == 1 {
            drop(Box::from_raw(owner));
            LIVE.fetch_sub(1, Ordering::SeqCst);
        }
        old.wrapping_sub(1)
    })
}

unsafe extern "system" fn create(_this: Ptr, outer: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    boundary(FAIL, || {
        if out.is_null() {
            return POINTER;
        }
        *out = ptr::null_mut();
        if !outer.is_null() {
            return 0x80040110u32 as i32;
        } // CLASS_E_NOAGGREGATION
        make(false, iid, out)
    })
}
unsafe extern "system" fn lock_server(_this: Ptr, lock: i32) -> Hr {
    boundary(FAIL, || {
        if lock != 0 {
            LOCKS.fetch_add(1, Ordering::SeqCst);
        } else if LOCKS
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_err()
        {
            return FAIL;
        }
        OK
    })
}

unsafe extern "system" fn initialize(this: Ptr, stream: Ptr, _mode: u32) -> Hr {
    boundary(FAIL, || {
        if this.is_null() || stream.is_null() {
            return POINTER;
        }
        ((**(stream as *const *const Unknown)).add)(stream);
        if object(this).stream.set(Stream(stream)).is_err() {
            return 0x800704dfu32 as i32;
        } // already initialized
        OK
    })
}

unsafe extern "system" fn thumbnail(this: Ptr, edge: u32, bitmap: *mut Ptr, alpha: *mut i32) -> Hr {
    boundary(FAIL, || {
        if !bitmap.is_null() {
            *bitmap = ptr::null_mut();
        }
        if !alpha.is_null() {
            *alpha = 0;
        }
        if this.is_null() || bitmap.is_null() || alpha.is_null() {
            return POINTER;
        }
        if protocol::map_len(edge).is_none() {
            return INVALID;
        }
        let obj = object(this);
        let Some(stream) = obj.stream.get() else {
            return FAIL;
        };
        if obj.busy.swap(true, Ordering::AcqRel) {
            return FAIL;
        }
        struct Busy<'a>(&'a AtomicBool);
        impl Drop for Busy<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _busy = Busy(&obj.busy);
        match broker::get(stream.0, edge) {
            Ok((dib, mode)) => {
                *bitmap = dib;
                *alpha = mode;
                OK
            }
            Err(hr) => hr,
        }
    })
}

/// # Safety
/// As COM calls it: ids that can be read, and `out` null or writable.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(clsid: *const Guid, iid: *const Guid, out: *mut Ptr) -> Hr {
    boundary(FAIL, || {
        if out.is_null() {
            return POINTER;
        }
        *out = ptr::null_mut();
        if clsid.is_null() || iid.is_null() {
            return POINTER;
        }
        if *clsid != CLASS {
            return 0x80040111u32 as i32;
        }
        make(true, iid, out)
    })
}
#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> Hr {
    boundary(1, || {
        if LIVE.load(Ordering::SeqCst) == 0 && LOCKS.load(Ordering::SeqCst) == 0 {
            OK
        } else {
            1
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ffi_catches_panics_and_rejects_bad_requests() {
        assert_eq!(boundary(FAIL, || panic!("synthetic COM failure")), FAIL);
        unsafe {
            let mut out = 1usize as Ptr;
            assert_eq!(DllGetClassObject(&UNKNOWN, &FACTORY, &mut out), 0x80040111u32 as i32);
            assert!(out.is_null());
        }
    }
}
