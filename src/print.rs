//! Printing (after Skyleaf's print dialog, app/print_dialog.rs): PDFium draws each page straight
//! into the printer's device context — vector output at the printer's resolution, not a screenshot of the screen.

use std::ffi::c_void;

use windows::Win32::Graphics::Gdi::{DeleteDC, GetDeviceCaps, HDC, HORZRES, LOGPIXELSX, LOGPIXELSY, VERTRES};
use windows::Win32::Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
use windows::core::PCWSTR;

use crate::pdf::{Api, Document, PrintJob};

/// Where a page of `pt` points goes on paper of `paper` device pixels at `dpi`: turned a quarter
/// when its orientation differs from the paper's, shrunk (never enlarged) to the printable area,
/// centred. Returns x, y, w, h, rotate.
pub fn place(pt: (f32, f32), paper: (i32, i32), dpi: (i32, i32)) -> (i32, i32, i32, i32, i32) {
    let landscape = paper.0 as f32 / dpi.0.max(1) as f32 > paper.1 as f32 / dpi.1.max(1) as f32;
    let rotate = (pt.0 > pt.1) != landscape;
    let (w_pt, h_pt) = if rotate { (pt.1, pt.0) } else { pt };
    let actual = (dpi.0 as f32 / 72.0, dpi.1 as f32 / 72.0);
    let fit = (paper.0 as f32 / (w_pt * actual.0)).min(paper.1 as f32 / (h_pt * actual.1)).min(1.0);
    let (w, h) = ((w_pt * actual.0 * fit).round() as i32, (h_pt * actual.1 * fit).round() as i32);
    ((paper.0 - w) / 2, (paper.1 - h) / 2, w, h, if rotate { 1 } else { 0 })
}

/// One step of a print job (on the PDF thread): the first starts the document, then each prints
/// one page, the last ends the document. `Some(result)` when the job is over.
pub fn step(api: &Api, doc: &mut Document, job: &mut PrintJob) -> Option<Result<usize, String>> {
    let r = step_page(api, doc, job);
    if r.is_some() {
        // (the job is over: the copy a form prints from goes)
        doc.drop_print_copy(api);
    }
    r
}

fn step_page(api: &Api, doc: &mut Document, job: &mut PrintJob) -> Option<Result<usize, String>> {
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
    // (a document with a form prints from its copy with the fields flattened in: vector output,
    // and fields marked not to print stay off paper)
    let ok = unsafe { StartPage(dc) } > 0
        && doc.printable(api).render_to_dc(api, p, dc.0, x, y, w, h, rotate, job.gray)
        && unsafe { EndPage(dc) } > 0;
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

pub fn photo_points((w, h): (u32, u32), turns: u8) -> (f32, f32) {
    let (w, h) = if turns % 2 == 0 { (w, h) } else { (h, w) };
    (w as f32 * 0.75, h as f32 * 0.75)
}

/// Composite straight-alpha WIC pixels onto the same white paper used by the preview.
pub fn photo_pixels(
    path: &std::path::Path,
    turns: u8,
    target: (i32, i32),
    gray: bool,
) -> Result<(u32, u32, Vec<u8>), String> {
    let (w, h, mut pixels) =
        crate::photo::decode_bgra(path, turns, Some((target.0.max(1) as u32, target.1.max(1) as u32)))?;
    for p in pixels.chunks_exact_mut(4) {
        let a = u32::from(p[3]);
        if a < 255 {
            for c in &mut p[..3] {
                *c = ((u32::from(*c) * a + 255 * (255 - a) + 127) / 255) as u8;
            }
            p[3] = 255;
        }
        if gray {
            let y = ((29 * u32::from(p[0]) + 150 * u32::from(p[1]) + 77 * u32::from(p[2]) + 128) / 256) as u8;
            p[..3].fill(y);
        }
    }
    Ok((w, h, pixels))
}

pub fn photo_job(path: &std::path::Path, source: (u32, u32), turns: u8, job: PrintJob) -> Result<usize, String> {
    photo_job_to(path, source, turns, job, PCWSTR::null())
}

fn photo_job_to(
    path: &std::path::Path,
    source: (u32, u32),
    turns: u8,
    mut job: PrintJob,
    output: PCWSTR,
) -> Result<usize, String> {
    use windows::Win32::Graphics::Gdi::*;
    let dc = HDC(job.dc as *mut _);
    unsafe {
        let paper = (GetDeviceCaps(Some(dc), HORZRES), GetDeviceCaps(Some(dc), VERTRES));
        let dpi = (GetDeviceCaps(Some(dc), LOGPIXELSX), GetDeviceCaps(Some(dc), LOGPIXELSY));
        let (x, y, w, h, turn) = place(photo_points(source, turns), paper, dpi);
        let (pw, ph, pixels) = photo_pixels(path, (turns + turn as u8) % 4, (w, h), job.gray)?;
        let bitmap = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: pw as i32,
                biHeight: -(ph as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let name: Vec<u16> = job.name.encode_utf16().chain(Some(0)).collect();
        let info = DOCINFOW {
            cbSize: size_of::<DOCINFOW>() as i32,
            lpszDocName: PCWSTR(name.as_ptr()),
            lpszOutput: output,
            ..Default::default()
        };
        if StartDocW(dc, &info) <= 0 {
            return Err("The printer didn't accept the photo.".into());
        }
        job.started = true;
        for _ in &job.pages {
            if StartPage(dc) <= 0 {
                return Err("The printer couldn't start the page.".into());
            }
            SetStretchBltMode(dc, HALFTONE);
            let _ = SetBrushOrgEx(dc, 0, 0, None);
            if StretchDIBits(
                dc,
                x,
                y,
                w,
                h,
                0,
                0,
                pw as i32,
                ph as i32,
                Some(pixels.as_ptr().cast()),
                &bitmap,
                DIB_RGB_COLORS,
                SRCCOPY,
            ) <= 0
                || EndPage(dc) <= 0
            {
                return Err("The photo couldn't be printed.".into());
            }
            job.printed += 1;
        }
        if EndDoc(dc) <= 0 {
            return Err("The printer didn't finish the job.".into());
        }
        job.finished = true;
    }
    Ok(job.printed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opt in with a fixture PNG and a new output path. Uses only the named virtual printer.
    #[test]
    #[ignore = "requires Microsoft Print to PDF and an explicit test output path"]
    fn photo_print_to_pdf() {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Graphics::Gdi::CreateDCW;
        use windows::core::w;

        let Some(output) = std::env::var_os("SKYLEAF_PHOTO_PRINT_OUTPUT") else { return };
        let path = std::path::PathBuf::from(std::env::var_os("SKYLEAF_PHOTO_PRINT_SOURCE").unwrap());
        assert!(!std::path::Path::new(&output).exists());
        let output: Vec<_> = output.encode_wide().chain(Some(0)).collect();
        let dc = unsafe { CreateDCW(w!("WINSPOOL"), w!("Microsoft Print to PDF"), PCWSTR::null(), None) };
        assert!(!dc.is_invalid());
        let job = PrintJob { doc: 0, dc: dc.0 as isize, pages: vec![0], name: "Skyleaf photo test".into(),
            next: 0, printed: 0, started: false, finished: false, gray: false };
        assert_eq!(photo_job_to(&path, (640, 400), 0, job, PCWSTR(output.as_ptr())).unwrap(), 1);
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
            assert!(doc.render_to_dc(&api, 0, dc.0, 0, 0, 400, 200, 0, false));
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
