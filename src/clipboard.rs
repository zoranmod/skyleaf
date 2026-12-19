//! Windows clipboard writes must succeed before we remove selected text.
//! Prepare the entire block before opening or emptying the clipboard.
use windows::Win32::{
    Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND},
    System::{
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        Memory::{GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalUnlock},
        Ole::CF_UNICODETEXT,
    },
    UI::WindowsAndMessaging::GetWindowThreadProcessId,
};

pub const ERROR: &str = "Windows couldn't copy the text. Try again.";

/// Until SetClipboardData succeeds we own this allocation, including on error.
pub struct Block(HGLOBAL);

impl Drop for Block {
    fn drop(&mut self) {
        unsafe { let _ = GlobalFree(Some(self.0)); }
    }
}

impl Block {
    pub fn new(len: usize, fill: impl FnOnce(&mut [u8])) -> Option<Self> {
        if len == 0 || len > isize::MAX as usize { return None; }
        let block = Self(unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, len) }.ok()?);
        let ptr = unsafe { GlobalLock(block.0) }.cast::<u8>();
        if ptr.is_null() { return None; }
        // GlobalAlloc returned at least len initialized bytes. This block
        // remains private until publish transfers ownership to Windows.
        fill(unsafe { std::slice::from_raw_parts_mut(ptr, len) });
        unsafe { let _ = GlobalUnlock(block.0); }
        Some(block)
    }

    pub fn publish(self, owner: isize, format: u32) -> bool {
        let hwnd = HWND(owner as *mut _);
        let mut pid = 0;
        unsafe {
            // A photo decode can finish after its window has closed.
            if owner == 0 || GetWindowThreadProcessId(hwnd, Some(&mut pid)) == 0
                || pid != std::process::id() || OpenClipboard(Some(hwnd)).is_err() {
                return false;
            }
            let accepted = EmptyClipboard()
                .and_then(|_| SetClipboardData(format, Some(HANDLE(self.0.0)))).is_ok();
            let _ = CloseClipboard();
            if accepted { std::mem::forget(self); }
            accepted
        }
    }

    #[cfg(test)]
    pub fn handle(&self) -> HGLOBAL { self.0 }
}

fn unicode(units: &[u16]) -> Option<Block> {
    // Embedded NUL would silently truncate the selection on paste.
    if units.is_empty() || units.contains(&0) { return None; }
    let len = units.len().checked_add(1)?.checked_mul(2)?;
    Block::new(len, |bytes| unsafe {
        // The final UTF-16 NUL is supplied by GMEM_ZEROINIT.
        std::ptr::copy_nonoverlapping(units.as_ptr().cast::<u8>(), bytes.as_mut_ptr(), len - 2);
    })
}

pub fn wide(owner: isize, units: &[u16]) -> bool {
    unicode(units).is_some_and(|block| block.publish(owner, CF_UNICODETEXT.0 as u32))
}

pub fn text(owner: isize, text: &str) -> bool {
    let mut units = Vec::new();
    if units.try_reserve_exact(text.len()).is_err() { return false; }
    units.extend(text.encode_utf16());
    wide(owner, &units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_block_is_terminated_and_invalid_writes_never_open_the_clipboard() {
        let mut sample: Vec<_> = "Š ć 😀".encode_utf16().collect();
        let block = unicode(&sample).unwrap();
        sample.push(0);
        unsafe {
            let ptr = GlobalLock(block.0).cast::<u16>();
            assert!(!ptr.is_null());
            assert_eq!(std::slice::from_raw_parts(ptr, sample.len()), sample);
            let _ = GlobalUnlock(block.0);
        }
        assert!(unicode(&sample).is_none());
        assert!(unicode(&[]).is_none());
        assert!(!block.publish(0, CF_UNICODETEXT.0 as u32));
    }
}
