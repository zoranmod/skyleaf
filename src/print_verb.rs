//! Explorer supplies one complete selection to an out-of-process drop target. This keeps
//! separate print invocations and the ordinary single-instance reader independent.

use std::cell::RefCell;
use std::ffi::{OsString, c_void};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::rc::Rc;
use windows::Win32::Foundation::{CLASS_E_NOAGGREGATION, E_INVALIDARG, E_OUTOFMEMORY, E_POINTER, POINTL};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoInitializeEx, CoRegisterClassObject,
    CoRevokeClassObject, CoTaskMemFree, CoUninitialize, IClassFactory, IClassFactory_Impl,
    IDataObject, REGCLS_SINGLEUSE,
};
use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_COPY, IDropTarget, IDropTarget_Impl};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{IShellItemArray, SHCreateShellItemArrayFromDataObject, SIGDN_FILESYSPATH};
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, KillTimer, MSG, PostQuitMessage, SetTimer, WM_TIMER};
use windows::core::{BOOL, GUID, IUnknown, Interface, Ref, Result, implement};

const CLASS: GUID = GUID::from_u128(0xc84b84a6_86eb_49bd_8ec7_6459405c3e79);
type Selection = Rc<RefCell<Option<Vec<PathBuf>>>>;

// The selection and the startup message loop belong to this one STA. An agile
// factory would let Drop run on an RPC thread and signal the wrong message queue.
#[implement(IClassFactory, Agile = false)]
struct Factory(Selection);

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, iid: *const GUID, out: *mut *mut c_void) -> Result<()> {
        if out.is_null() || iid.is_null() { return Err(E_POINTER.into()) }
        unsafe { *out = std::ptr::null_mut(); }
        if !outer.is_null() { return Err(CLASS_E_NOAGGREGATION.into()) }
        let target: IDropTarget = Target(self.0.clone()).into();
        unsafe { target.query(iid, out).ok() }
    }

    fn LockServer(&self, _: BOOL) -> Result<()> { Ok(()) }
}

#[implement(IDropTarget, Agile = false)]
struct Target(Selection);

fn effect(out: *mut DROPEFFECT) -> Result<()> {
    if out.is_null() { return Err(E_POINTER.into()) }
    unsafe { *out = DROPEFFECT_COPY; }
    Ok(())
}

fn file_paths(data: &IDataObject) -> Result<Vec<PathBuf>> {
    let items: IShellItemArray = unsafe { SHCreateShellItemArrayFromDataObject(data)? };
    let count = unsafe { items.GetCount()? };
    let mut paths = Vec::new();
    paths.try_reserve(count as usize).map_err(|_| E_OUTOFMEMORY)?;
    for i in 0..count {
        let item = unsafe { items.GetItemAt(i)? };
        let name = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH)? };
        let path = unsafe { OsString::from_wide(name.as_wide()) };
        unsafe { CoTaskMemFree(Some(name.as_ptr().cast())); }
        paths.push(PathBuf::from(path));
    }
    if paths.is_empty() { return Err(E_INVALIDARG.into()) }
    Ok(paths)
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, _: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, out: *mut DROPEFFECT) -> Result<()> { effect(out) }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, out: *mut DROPEFFECT) -> Result<()> { effect(out) }
    fn DragLeave(&self) -> Result<()> { Ok(()) }
    fn Drop(&self, data: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, out: *mut DROPEFFECT) -> Result<()> {
        let paths = data.as_ref().ok_or_else(|| windows::core::Error::from(E_POINTER)).and_then(file_paths);
        // Only this startup thread's message loop ends. The GPUI thread starts after Drop returns.
        unsafe { PostQuitMessage(0); }
        effect(out)?;
        *self.0.borrow_mut() = Some(paths?);
        Ok(())
    }
}

/// A shell client may disappear before it delivers the selection. Retire that local server
/// after thirty idle seconds, without leaving a background reader or joining normal IPC.
pub fn shell_selection() -> Option<Vec<PathBuf>> {
    std::thread::spawn(|| unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let selection = Rc::new(RefCell::new(None));
        let factory: IClassFactory = Factory(selection.clone()).into();
        if let Ok(registration) = CoRegisterClassObject(&CLASS, &factory, CLSCTX_LOCAL_SERVER, REGCLS_SINGLEUSE) {
            let timer = SetTimer(None, 0, 30_000, None);
            if timer != 0 {
                let mut message = MSG::default();
                while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                    if message.message == WM_TIMER && message.wParam.0 == timer { break }
                    DispatchMessageW(&message);
                }
                let _ = KillTimer(None, timer);
            }
            let _ = CoRevokeClassObject(registration);
        }
        drop(factory);
        CoUninitialize();
        selection.take()
    }).join().ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::IAgileObject;

    #[test]
    fn drop_and_factory_are_bound_to_the_waiting_apartment() {
        let selection = Rc::new(RefCell::new(None));
        let factory: IClassFactory = Factory(selection.clone()).into();
        let target: IDropTarget = Target(selection).into();
        assert!(factory.cast::<IAgileObject>().is_err());
        assert!(target.cast::<IAgileObject>().is_err());
    }
}
