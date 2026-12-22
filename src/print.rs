//! Printing (after Skyleaf's print dialog, app/print_dialog.rs): PDFium draws each page straight
//! into the printer's device context — vector output at the printer's resolution, not a screenshot of the screen.

use std::ffi::c_void;

use windows::Win32::Graphics::Gdi::{DeleteDC, GetDeviceCaps, HDC, HORZRES, LOGPIXELSX, LOGPIXELSY, VERTRES};
use windows::Win32::Storage::Xps::{AbortDoc, DOCINFOW, EndDoc, EndPage, StartDocW, StartPage};
use windows::core::PCWSTR;

use crate::pdf::{Api, Document, PrintJob};

pub mod batch;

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

/// Hands the document to the printer. On a thread of its own: a printer that makes a file asks
/// for its name first, unless `output` gives it. The error is None when that was cancelled.
pub fn start(job: &mut PrintJob, output: Option<&std::path::Path>) -> Result<(), Option<String>> {
    use windows::Win32::Foundation::{ERROR_CANCELLED, ERROR_PRINT_CANCELLED, GetLastError};
    let name: Vec<u16> = job.name.encode_utf16().chain(Some(0)).collect();
    let output = output.map(windows::core::HSTRING::from);
    let info = DOCINFOW {
        cbSize: size_of::<DOCINFOW>() as i32,
        lpszDocName: PCWSTR(name.as_ptr()),
        lpszOutput: output.as_ref().map_or(PCWSTR::null(), |o| PCWSTR(o.as_ptr())),
        ..Default::default()
    };
    if unsafe { StartDocW(HDC(job.dc as *mut c_void), &info) } > 0 {
        job.started = true;
        return Ok(());
    }
    let cancelled = [ERROR_CANCELLED, ERROR_PRINT_CANCELLED].contains(&unsafe { GetLastError() });
    Err((!cancelled).then(|| "The printer didn't accept the document.".into()))
}

/// Puts an empty side through the printer; whether it took it.
fn empty_side(dc: HDC) -> bool {
    unsafe { StartPage(dc) > 0 && EndPage(dc) > 0 }
}

/// The sides of `copies` copies of these pages. On both sides of the paper, each copy starts on
/// a sheet of its own.
pub fn sides(pages: &[u32], copies: u32, two_sided: bool) -> Vec<Option<u32>> {
    let fill = two_sided && pages.len() % 2 == 1;
    let mut out = Vec::with_capacity(copies as usize * (pages.len() + usize::from(fill)));
    for copy in 0..copies {
        if fill && copy > 0 { out.push(None); }
        out.extend(pages.iter().copied().map(Some));
    }
    out
}

/// One step of a started print job (on the PDF thread): each prints one page, the last ends the
/// document. `Some(result)` when the job is over.
pub fn step(doc: &mut Document, job: &mut PrintJob) -> Option<Result<usize, String>> {
    let r = step_page(doc, job);
    if r.is_some() {
        // (the job is over: the copy a form prints from goes)
        doc.drop_print_copy();
    }
    r
}

fn step_page(doc: &mut Document, job: &mut PrintJob) -> Option<Result<usize, String>> {
    let dc = HDC(job.dc as *mut c_void);
    if !job.frozen {
        // (a form prints as filled in now: edits during the job wait for the next one)
        if !doc.freeze_print_copy() {
            return Some(Err("Couldn't prepare a copy of the filled form for printing.".into()));
        }
        job.frozen = true;
        return None;
    }
    let Some(&side) = job.pages.get(job.next) else {
        job.finished = true;
        // (the spooler may still refuse the document at its end)
        if unsafe { EndDoc(dc) } <= 0 {
            return Some(Err("The printer didn't take the document.".to_string()));
        }
        return Some(Ok(job.printed));
    };
    job.next += 1;
    let Some(p) = side else {
        if empty_side(dc) { return None; }
        return Some(Err("The printer didn't take an empty page.".into()));
    };
    let &pt = doc.pages.get(p as usize)?;
    // the sheet turned the page's way (between pages; a driver that won't turns the page instead)
    if let Some(setup) = &job.setup {
        let now = crate::printers::Paper::from_dc(dc);
        let want = job.orient.unwrap_or(pt.0 > pt.1);
        if now.is_some_and(|n| n.landscape() != want) {
            setup.reset_dc(job.dc, !job.gray, want);
        }
    }
    let paper = unsafe { (GetDeviceCaps(Some(dc), HORZRES), GetDeviceCaps(Some(dc), VERTRES)) };
    let dpi = unsafe { (GetDeviceCaps(Some(dc), LOGPIXELSX), GetDeviceCaps(Some(dc), LOGPIXELSY)) };
    let (x, y, w, h, rotate) = place(pt, paper, dpi);
    // each step counts only when the printer took it: the page started, drawn, and ended
    // (a document with a form prints from its copy with the fields flattened in: vector output,
    // and fields marked not to print stay off paper)
    let ok = unsafe { StartPage(dc) } > 0
        && doc.printable().is_some_and(|d|d.render_to_dc(p, dc.0, (x, y, w, h), rotate, job.gray))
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

fn white_pixels(pixels: &mut [u8], gray: bool) {
    for p in pixels.as_chunks_mut::<4>().0 {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_copy_starts_on_its_own_sheet() {
        assert_eq!(sides(&[0, 1, 2], 2, true), [Some(0), Some(1), Some(2), None, Some(0), Some(1), Some(2)]);
        assert_eq!(sides(&[4], 3, true), [Some(4), None, Some(4), None, Some(4)]);
        assert_eq!(sides(&[0, 1], 2, true), [Some(0), Some(1), Some(0), Some(1)]);
        assert_eq!(sides(&[0, 1, 2], 2, false).iter().flatten().count(), 6);
        assert!(!sides(&[0], 2, false).contains(&None));
    }

    /// Opt in with a PDF and a new output path. Uses only the named virtual printer.
    #[test]
    #[ignore = "requires Microsoft Print to PDF and an explicit test output path"]
    fn pdf_copies_print_with_an_empty_side_between() {
        let input = std::path::PathBuf::from(std::env::var_os("SKYLEAF_ORIENT_INPUT").unwrap());
        let output = std::path::PathBuf::from(std::env::var_os("SKYLEAF_BATCH_OUTPUT_DIR").unwrap()).join("copies.pdf");
        let _one = crate::pdf::tests::PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = crate::pdf::Api::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium")).unwrap();
        let mut doc = Document::open(&api, &input, None).unwrap();
        let setup = crate::printers::Setup::load("Microsoft Print to PDF").unwrap();
        let mut job = PrintJob {
            doc: 1, dc: setup.dc(true).unwrap(), pages: sides(&[0], 2, true), name: "Copies".into(), next: 0, printed: 0,
            started: false, frozen: false, finished: false, gray: false, setup: Some(setup), orient: None,
        };
        start(&mut job, Some(&output)).unwrap();
        let done = loop { if let Some(done) = step(&mut doc, &mut job) { break done; } };
        assert_eq!(done, Ok(2));
        drop(job);
        std::thread::sleep(std::time::Duration::from_secs(2));
        let printed = Document::open(&api, &output, None).unwrap();
        assert_eq!(printed.pages.len(), 3);
    }

    /// Opt in with a fixture PNG and a new output path. Uses only the named virtual printer.
    #[test]
    #[ignore = "requires Microsoft Print to PDF and an explicit test output path"]
    fn photo_print_to_pdf() {
        let Some(output) = std::env::var_os("SKYLEAF_PHOTO_PRINT_OUTPUT") else {
            return;
        };
        let path = std::path::PathBuf::from(std::env::var_os("SKYLEAF_PHOTO_PRINT_SOURCE").unwrap());
        let output = std::path::Path::new(&output);
        assert!(!output.exists());
        let files = batch::inspect(None, None, vec![path], 0, None).unwrap();
        let setup = crate::printers::Setup::load("Microsoft Print to PDF").unwrap();
        let plan = batch::Plan::new(files, setup.paper().unwrap(), batch::Layout::Full, false, 1).unwrap();
        assert_eq!(
            batch::spool(None, None, &plan, &setup, true, Some(output), &false.into()).unwrap(),
            1
        );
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
        let mut surface = crate::dib::Dib::new(400, 200).unwrap();
        assert!(unsafe { PatBlt(surface.dc, 0, 0, 400, 200, WHITENESS) }.as_bool());
        assert!(doc.render_to_dc(0, surface.dc.0, (0, 0, 400, 200), 0, false));
        let px = surface.bytes().unwrap();
        let at = |x: usize, y: usize| &px[(y * 400 + x) * 4..(y * 400 + x) * 4 + 3];
        assert_eq!(at(90, 110), &[0, 0, 0]);
        assert_eq!(at(10, 10), &[255, 255, 255]);
        drop(doc);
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
