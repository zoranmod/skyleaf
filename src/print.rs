//! Printing: Windows' own print dialog, then PDFium draws each page straight into the printer's
//! device context — vector output at the printer's resolution, not a screenshot of the screen.

use std::ffi::c_void;

use windows::Win32::Foundation::{GlobalFree, HGLOBAL, HWND};
use windows::Win32::Graphics::Gdi::{DeleteDC, GetDeviceCaps, HDC, HORZRES, LOGPIXELSX, LOGPIXELSY, VERTRES};
use windows::Win32::Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
use windows::Win32::UI::Controls::Dialogs::{
    PD_CURRENTPAGE, PD_NOSELECTION, PD_PAGENUMS, PD_RESULT_PRINT, PD_RETURNDC, PD_USEDEVMODECOPIESANDCOLLATE,
    PRINTDLGEXW, PRINTPAGERANGE, PrintDlgExW,
};
use windows::core::PCWSTR;

use crate::pdf::{Api, Document, PrintJob};

pub struct Choice {
    pub dc: isize,
    pub pages: Vec<u32>,
}

/// Shows the print dialog (blocks: call it on a thread of its own). `current` is 0-based.
pub fn ask(owner: isize, page_count: u32, current: u32) -> Option<Choice> {
    let _com = crate::dialog::ComScope::new();
    let mut ranges = [PRINTPAGERANGE { nFromPage: 1, nToPage: page_count }; 16];
    let mut pd = PRINTDLGEXW {
        lStructSize: size_of::<PRINTDLGEXW>() as u32,
        hwndOwner: HWND(owner as *mut c_void),
        Flags: PD_RETURNDC | PD_NOSELECTION | PD_USEDEVMODECOPIESANDCOLLATE,
        nPageRanges: 0,
        nMaxPageRanges: ranges.len() as u32,
        lpPageRanges: ranges.as_mut_ptr(),
        nMinPage: 1,
        nMaxPage: page_count,
        nCopies: 1,
        nStartPage: u32::MAX, // START_PAGE_GENERAL
        ..Default::default()
    };
    let ok = unsafe { PrintDlgExW(&mut pd) }.is_ok();
    unsafe {
        if !pd.hDevMode.is_invalid() {
            let _ = GlobalFree(Some(HGLOBAL(pd.hDevMode.0)));
        }
        if !pd.hDevNames.is_invalid() {
            let _ = GlobalFree(Some(HGLOBAL(pd.hDevNames.0)));
        }
    }
    if !ok || pd.dwResultAction != PD_RESULT_PRINT || pd.hDC.is_invalid() {
        if !pd.hDC.is_invalid() {
            unsafe { let _ = DeleteDC(pd.hDC); }
        }
        return None;
    }
    let pages = if pd.Flags.contains(PD_PAGENUMS) {
        pages_from(&ranges[..pd.nPageRanges as usize], page_count)
    } else if pd.Flags.contains(PD_CURRENTPAGE) {
        vec![current]
    } else {
        (0..page_count).collect()
    };
    Some(Choice { dc: pd.hDC.0 as isize, pages })
}

/// 1-based inclusive ranges as 0-based page numbers, in order, within the document.
pub fn pages_from(ranges: &[PRINTPAGERANGE], count: u32) -> Vec<u32> {
    let mut out = vec![];
    for r in ranges {
        let (a, b) = (r.nFromPage.min(r.nToPage).max(1), r.nFromPage.max(r.nToPage).min(count));
        out.extend((a..=b).map(|p| p - 1));
    }
    out
}

/// Where a page of `pt` points goes on paper of `paper` device pixels at `dpi`: turned a quarter
/// when its orientation differs from the paper's, shrunk (never enlarged) to the printable area,
/// centred. Returns x, y, w, h, rotate.
pub fn place(pt: (f32, f32), paper: (i32, i32), dpi: (i32, i32)) -> (i32, i32, i32, i32, i32) {
    let rotate = (pt.0 > pt.1) != (paper.0 > paper.1);
    let (w_pt, h_pt) = if rotate { (pt.1, pt.0) } else { pt };
    let actual = (dpi.0 as f32 / 72.0, dpi.1 as f32 / 72.0);
    let fit = (paper.0 as f32 / (w_pt * actual.0)).min(paper.1 as f32 / (h_pt * actual.1)).min(1.0);
    let (w, h) = ((w_pt * actual.0 * fit).round() as i32, (h_pt * actual.1 * fit).round() as i32);
    ((paper.0 - w) / 2, (paper.1 - h) / 2, w, h, if rotate { 1 } else { 0 })
}

/// One step of a print job (on the PDF thread): the first starts the document, then each prints
/// one page, the last ends the document. `Some(result)` when the job is over.
pub fn step(api: &Api, doc: &mut Document, job: &mut PrintJob) -> Option<Result<usize, String>> {
    let dc = HDC(job.dc as *mut c_void);
    if !job.started {
        let name: Vec<u16> = job.name.encode_utf16().chain(Some(0)).collect();
        let info = DOCINFOW { cbSize: size_of::<DOCINFOW>() as i32, lpszDocName: PCWSTR(name.as_ptr()), ..Default::default() };
        if unsafe { StartDocW(dc, &info) } <= 0 {
            job.finished = true;
            return Some(Err("The printer didn't accept the document.".to_string()));
        }
        job.started = true;
        return None;
    }
    let Some(&p) = job.pages.get(job.next) else {
        job.finished = true;
        // (the spooler may still refuse the document at its end)
        if unsafe { EndDoc(dc) } <= 0 {
            return Some(Err("The printer didn't take the document.".to_string()));
        }
        return Some(Ok(job.printed));
    };
    job.next += 1;
    let Some(&pt) = doc.pages.get(p as usize) else { return None };
    let paper = unsafe { (GetDeviceCaps(Some(dc), HORZRES), GetDeviceCaps(Some(dc), VERTRES)) };
    let dpi = unsafe { (GetDeviceCaps(Some(dc), LOGPIXELSX), GetDeviceCaps(Some(dc), LOGPIXELSY)) };
    let (x, y, w, h, rotate) = place(pt, paper, dpi);
    // each step counts only when the printer took it: the page started, drawn, and ended
    let ok = unsafe { StartPage(dc) } > 0 && doc.render_to_dc(api, p, dc.0, x, y, w, h, rotate) && unsafe { EndPage(dc) } > 0;
    if !ok {
        unsafe { AbortDoc(dc) };
        job.finished = true;
        return Some(Err(format!("Page {} couldn't be printed.", p + 1)));
    }
    job.printed += 1;
    None
}

/// Ends a print job that didn't finish (the document changed, Skyleaf closed) and deletes the
/// printer's device context. Called when a job is dropped.
pub fn release(job: &mut PrintJob) {
    let dc = std::mem::replace(&mut job.dc, 0);
    if dc == 0 {
        return;
    }
    unsafe {
        if job.started && !job.finished {
            AbortDoc(HDC(dc as *mut c_void));
        }
        let _ = DeleteDC(HDC(dc as *mut c_void));
    }
}

impl Choice {
    /// Hands the device context on (to a print job); this choice no longer owns it.
    pub fn take_dc(&mut self) -> isize {
        std::mem::replace(&mut self.dc, 0)
    }
}

impl Drop for Choice {
    fn drop(&mut self) {
        if self.dc != 0 {
            unsafe { let _ = DeleteDC(HDC(self.dc as *mut c_void)); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_to_pages() {
        let r = |a, b| PRINTPAGERANGE { nFromPage: a, nToPage: b };
        assert_eq!(pages_from(&[r(1, 3), r(5, 5)], 10), vec![0, 1, 2, 4]);
        assert_eq!(pages_from(&[r(9, 20)], 10), vec![8, 9]);
        assert_eq!(pages_from(&[r(3, 2)], 10), vec![1, 2]);
    }

    /// PDFium draws into a GDI device context exactly as into a printer's: here a bitmap's.
    #[test]
    fn draws_into_a_device_context() {
        use windows::Win32::Graphics::Gdi::*;
        let _one = crate::pdf::tests::PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium")).unwrap();
        let path = std::env::temp_dir().join(format!("skyleaf-print-test-{}.pdf", std::process::id()));
        std::fs::write(&path, crate::pdf::tests::tiny_pdf()).unwrap();
        let mut doc = Document::open(&api, &path, None).unwrap();
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut info = BITMAPINFO::default();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 400,
                biHeight: -200, // top-down
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let old = SelectObject(dc, bmp.into());
            let _ = PatBlt(dc, 0, 0, 400, 200, WHITENESS);
            assert!(doc.render_to_dc(&api, 0, dc.0, 0, 0, 400, 200, 0));
            let _ = GdiFlush();
            let px = std::slice::from_raw_parts(bits as *const u8, 400 * 200 * 4);
            let at = |x: usize, y: usize| &px[(y * 400 + x) * 4..(y * 400 + x) * 4 + 3];
            assert_eq!(at(90, 110), &[0, 0, 0]);
            assert_eq!(at(10, 10), &[255, 255, 255]);
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
        }
        doc.close(&api);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn places_pages_on_paper() {
        // A4 page on A4 paper at 600 dpi with a printable area a bit smaller: shrunk to fit, centred
        let (x, y, w, h, rot) = place((595.0, 842.0), (4760, 6812), (600, 600));
        assert_eq!(rot, 0);
        assert!(w <= 4760 && h <= 6812 && (h == 6812 || w == 4760));
        assert_eq!((x, y), ((4760 - w) / 2, (6812 - h) / 2));
        // a small page is printed at its real size, not blown up
        let (_, _, w, h, _) = place((288.0, 432.0), (4760, 6812), (600, 600));
        assert_eq!((w, h), (2400, 3600));
        // a landscape page on portrait paper is turned
        let (_, _, w, h, rot) = place((842.0, 595.0), (4760, 6812), (600, 600));
        assert_eq!(rot, 1);
        assert!(h > w);
    }
}
