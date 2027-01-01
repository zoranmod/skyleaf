//! Against the real pdfium.dll, one test at a time (`PDFIUM`).

use super::worker::{CopyJob, FormOp, State};
use super::*;

/// PDFium is not thread-safe and tests run in parallel: one test at a time uses it.
pub(crate) static PDFIUM: Mutex<()> = Mutex::new(());

/// The test PDFs (tools/make_test_pdf.py into target/testpdf), made if `path` is missing.
pub(crate) fn fixtures(path: &Path) {
    if path.exists() {
        return;
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let status = std::process::Command::new("python")
        .args(["tools/make_test_pdf.py", "target/testpdf"])
        .current_dir(&root)
        .status();
    assert!(path.exists(), "{} is missing and `python tools/make_test_pdf.py target/testpdf` didn't make it ({status:?})", path.display());
}

/// Every window has a PDF thread; PDFium must see them one at a time, and stay set up while
/// any of them is left.
#[test]
fn windows_share_pdfium_without_disturbing_each_other() {
    let _one = PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let file = root.join("target/testpdf/text.pdf");
    fixtures(&file);
    let window = |pages: std::ops::Range<u32>| {
        let w = Worker::start(root.join("vendor/pdfium"), false);
        w.open(1, file.clone(), None);
        w.with(|s| s.thumbs.extend(pages.map(|p| (1, p, 140, 198, 0))));
        w
    };
    let next = |w: &Worker| loop {
        match w.rx.recv_timeout(Duration::from_secs(20)).expect("no answer") {
            Msg::Thumb { page, image, .. } => return (page, image.as_bytes(0).unwrap().to_vec()),
            Msg::ThumbFailed { page, .. } => panic!("page {page} failed"),
            _ => {}
        }
    };
    let alone = window(0..30);
    let expected: HashMap<_, _> = (0..30).map(|_| next(&alone)).collect();
    drop(alone);
    let mut windows: Vec<_> = (0..5).map(|_| window(0..30)).collect();
    for i in 0..30 {
        // Windows close in the middle of it, their threads still at work.
        if i % 10 == 5 { windows.pop(); }
        for w in &windows {
            let (page, bytes) = next(w);
            assert!(expected[&page] == bytes, "page {page} differs");
        }
    }
}

/// A one-page PDF (200 × 100 pt) with a black square at (20, 20)–(70, 70) in PDF coordinates.
pub(crate) fn tiny_pdf() -> Vec<u8> {
    tiny_pdf_with_boxes("/MediaBox [0 0 200 100]")
}

pub(crate) fn tiny_pdf_with_boxes(boxes: &str) -> Vec<u8> {
    let content = "0 0 0 rg 20 20 50 50 re f";
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!("<< /Type /Page /Parent 2 0 R {boxes} /Contents 4 0 R >>"),
        format!("<< /Length {} >>\nstream\n{}\nendstream", content.len(), content),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{}\nendobj\n", i + 1, o).as_bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

/// A one-page PDF (200 × 100 pt) with "Hello Skyleaf, hello" set in Helvetica 12 at (20, 50).
fn text_pdf() -> Vec<u8> {
    let content = "BT /F1 12 Tf 20 50 Td (Hello Skyleaf, hello) Tj ET";
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{}\nendstream", content.len(), content),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{}\nendobj\n", i + 1, o).as_bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

#[test]
fn finds_text_and_where_it_is() {
    let _one = PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
    let api = Api::load(&dll_dir()).expect("pdfium");
    let path = std::env::temp_dir().join(format!("skyleaf-text-test-{}.pdf", std::process::id()));
    std::fs::write(&path, text_pdf()).unwrap();
    // A password containing NUL must never silently become "no password".
    assert_eq!(Document::open(&api, &path, Some("ignored\0bad")).err(), Some(OpenError::Password));
    let mut doc = Document::open(&api, &path, None).expect("open");
    use crate::select::Caret;
    assert_eq!(doc.text_between(Caret { page: 0, pos: 0 }, Caret { page: 0, pos: 5 }), "Hello");
    let hits = crate::search::find_all(doc.text(0), &crate::search::fold_query("HELLO"));
    assert_eq!(hits.len(), 2);
    let rects = doc.hit_rects(0, &hits);
    let r = rects.get(0).unwrap()[0];
    // the first "Hello" starts 20 pt from the left of a 200 pt page, its baseline 50 pt up
    assert!((r[0] - 0.10).abs() < 0.02, "{r:?}");
    assert!(r[1] > 0.30 && r[3] < 0.55 && r[3] > r[1], "{r:?}");
    assert!(rects.get(1).unwrap()[0][0] > r[2], "the second hello is further right");
    doc.texts.clear();
    doc.text_bytes = TEXT_BUDGET;
    assert_eq!(crate::search::find_all(doc.text(0), &crate::search::fold_query("HELLO")), hits);
    assert!(doc.texts.is_empty(), "can still search beyond the cache budget");
    drop(doc);
    let _ = std::fs::remove_file(&path);
}

fn dll_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium")
}

#[test]
fn a_worker_that_could_not_start_reports_errors_instead_of_queuing_requests() {
    let (tx, rx) = flume::unbounded();
    let state = State { unavailable: Some(tx), ..Default::default() };
    let worker = Worker { shared: Arc::new((Mutex::new(state), Condvar::new())), rx };
    worker.open(34, PathBuf::from("test.pdf"), Some("example".into()));
    assert!(matches!(worker.rx.try_recv(), Ok(Msg::OpenFailed { doc: 34, error: OpenError::Worker, .. })));
    assert!(worker.print_work(true, |_, _| Ok(())).try_recv().unwrap().is_err());
    worker.with(|s| assert!(s.open.is_empty() && s.batch_print.is_empty()));
}

#[test]
fn closing_a_tab_releases_queued_passwords_including_cloud_fetches() {
    let worker = Worker { shared: Arc::new((Mutex::new(State::default()), Condvar::new())), rx: flume::unbounded().1 };
    worker.open(1, PathBuf::from("test.pdf"), Some("example".into()));
    worker.with(|s| { s.fetching.insert(2, Some(Zeroizing::new("example".into()))); });
    worker.close(1);
    worker.close(2);
    worker.with(|s| assert!(s.open.is_empty() && s.fetching.is_empty()));
}

#[test]
fn scroll_jump_culls_only_the_old_pages_of_the_affected_pane() {
    let worker = Worker { shared: Arc::new((Mutex::new(State::default()), Condvar::new())), rx: flume::unbounded().1 };
    for doc in [1, 2] {
        for page in 0..100 {
            worker.layer(doc, page);
            worker.rects(RectsJob { id: doc, doc, page, hits: Arc::new(vec![(1, 1)]) });
        }
    }
    worker.retain_page_work(1, 55..75, Some(1));
    worker.with(|s| {
        assert_eq!(s.layers.len(), 120);
        assert_eq!(s.rects.len(), 121);
        assert!(s.rects.iter().any(|r| r.doc == 1 && r.page == 1));
        assert_eq!(s.layers.iter().filter(|(d, _)| *d == 2).count(), 100);
        assert_eq!(s.rects.iter().filter(|r| r.doc == 2).count(), 100);
    });
}

#[test]
fn split_search_and_pending_form_saves_are_independent() {
    let worker = Worker { shared: Arc::new((Mutex::new(State::default()), Condvar::new())), rx: flume::unbounded().1 };
    for (doc, id) in [(10, 1), (20, 2)] {
        worker.search(doc, Some(SearchJob { id, doc, query: crate::search::fold_query("a"), order: vec![1, 0], next: 0 }));
        worker.rects(RectsJob { id, doc, page: 1, hits: Arc::new(vec![(1, 1)]) });
    }
    worker.search(10, None);
    worker.with(|s| {
        assert_eq!(s.searches.len(), 1);
        assert_eq!(s.searches[0].doc, 20);
        assert_eq!(s.rects.len(), 1);
        assert_eq!(s.rects[0].id, 2);
        assert_eq!(s.search_ids.get(&10), None);
    });
    worker.form(20, FormEvent::Text("last letter".into()));
    worker.save(20, SaveTarget::Current);
    worker.close(20);
    worker.with(|s| {
        assert!(s.searches.is_empty() && s.rects.is_empty() && s.search_ids.is_empty());
        assert!(matches!(&s.forms[0].1, FormOp::Event(FormEvent::Text(_))));
        assert!(matches!(&s.forms[1].1, FormOp::Save(_)));
    });
}

#[test]
fn copy_streams_utf16_preserving_blank_pages_and_skips_empty_selections() {
    use crate::select::Caret;
    let new = || CopyJob::new(12, Caret { page: 5, pos: 0 }, Caret { page: 8, pos: 5 });
    let mut job = new();
    for s in ["", "Ž 😀", "", "last"] { job.append(s).unwrap(); }
    assert_eq!(job.next, 9);
    assert_eq!(String::from_utf16(&job.finish()).unwrap(), "\r\nŽ 😀\r\n\r\nlast");
    let mut blank = new();
    for s in ["", "  ", "\r\n", "\t"] { blank.append(s).unwrap(); }
    assert!(blank.finish().is_empty());
}

#[test]
fn bitmap_bounds_are_checked_before_rendering() {
    assert!(white_bitmap(-1, -1).is_none());
    assert!(white_bitmap(0, 100).is_none());
    assert!(white_bitmap(65536, 65536).is_none());
    assert_eq!(white_bitmap(2, 1).unwrap(), [255; 8]);
    assert!(worker::bitmap(2, 1, vec![0; 7]).is_none());
    assert!(worker::bitmap(2, 1, vec![0; 9]).is_none());
    assert!(worker::bitmap(2, 1, vec![0; 8]).is_some());
}

#[test]
fn save_as_checks_what_was_confirmed_before_waiting_for_the_pdf_thread() {
    let _one = PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
    let api = Api::load(&dll_dir()).unwrap();
    let dir = std::env::temp_dir().join(format!("skyleaf-confirm-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let src = dir.join("source.pdf");
    let dest = dir.join("out.pdf");
    std::fs::write(&src, tiny_pdf()).unwrap();
    let mut doc = Document::open(&api, &src, None).unwrap();
    let chosen = || SaveTarget::Chosen { path: dest.clone(), expected: crate::forms::stamp(&dest) };
    let new_file = chosen();
    std::fs::write(&dest, b"created while queued").unwrap();
    assert_eq!(doc.save(&new_file), Err(SaveError::Changed));
    let existing = chosen();
    std::fs::write(&dest, b"another app just saved its work").unwrap();
    assert_eq!(doc.save(&existing), Err(SaveError::Changed));
    assert_eq!(doc.path, src);
    assert_eq!(std::fs::read(&dest).unwrap(), b"another app just saved its work");

    // A new confirmation authorizes precisely that version.
    doc.save(&chosen()).unwrap();
    assert_eq!(doc.path, dest);
    assert!(std::fs::read(&dest).unwrap().starts_with(b"%PDF"));
    drop(doc);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn early_return_releases_file_and_page_handles() {
    use std::os::windows::fs::OpenOptionsExt;
    let _one = PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
    let api = Api::load(&dll_dir()).unwrap();
    let path = std::env::temp_dir().join(format!("skyleaf-release-{}.pdf", std::process::id()));
    let exclusive = || File::options().read(true).share_mode(0).open(&path);
    std::fs::write(&path, tiny_pdf()).unwrap();
    let inspect = || -> Result<(), OpenError> {
        let mut doc = Document::open(&api, &path, None)?;
        assert!(doc.page(0).is_some());
        assert!(exclusive().is_err());
        Err(OpenError::Security)
    };
    assert_eq!(inspect(), Err(OpenError::Security));
    drop(exclusive().expect("file released on early return"));
    std::fs::write(&path, b"not a PDF").unwrap();
    assert_eq!(inspect(), Err(OpenError::NotPdf));
    drop(exclusive().expect("file released on failed load"));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn opens_and_renders_a_tile() {
    let _one = PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
    let api = Api::load(&dll_dir()).expect("pdfium");
    let dir = std::env::temp_dir().join(format!("skyleaf-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tiny.pdf");
    std::fs::write(&path, tiny_pdf()).unwrap();

    let mut doc = Document::open(&api, &path, None).expect("open");
    assert_eq!(doc.pages.as_slice(), &[(200.0, 100.0)]);
    assert!(doc.layer(1).fields.is_empty());
    assert_eq!(Arc::strong_count(&doc.pages), 1);
    // the page at 2 px per point is 400 × 200; take the tile 0..200 × 0..200 (the left half)
    let key = TileKey { doc: 1, page: 0, page_w: 400, page_h: 200, tx: 0, ty: 0, look: 0 };
    let px = doc.render_tile(&TileReq { key, x: 0, y: 0, w: 200, h: 200 }).expect("render");
    let at = |x: usize, y: usize| &px[(y * 200 + x) * 4..(y * 200 + x) * 4 + 4];
    // the square spans x 40..140 and (from the top) y 60..160 at this size
    assert_eq!(at(90, 110), &[0, 0, 0, 255]);
    assert_eq!(at(10, 10), &[255, 255, 255, 255]);
    assert_eq!(at(150, 110), &[255, 255, 255, 255]);
    // an offset tile sees the same page moved: x 100..300 holds the square's right part
    let px2 = doc.render_tile(&TileReq { key, x: 100, y: 0, w: 200, h: 200 }).unwrap();
    assert_eq!(&px2[(110 * 200 + 20) * 4..(110 * 200 + 20) * 4 + 4], &[0, 0, 0, 255]);
    assert_eq!(&px2[(110 * 200 + 60) * 4..(110 * 200 + 60) * 4 + 4], &[255, 255, 255, 255]);
    drop(doc);

    std::fs::write(&path, b"not a pdf at all").unwrap();
    assert_eq!(Document::open(&api, &path, None).err(), Some(OpenError::NotPdf));
    let _ = std::fs::remove_dir_all(&dir);
}

mod bench {
    use super::*;

    /// `SKYLEAF_BENCH_PDF=file.pdf cargo test --release index_speed -- --ignored --nocapture`:
    /// how long reading every page's text for search takes, and a search over all of it.
    #[test]
    #[ignore]
    fn index_speed() {
        let Some(path) = std::env::var_os("SKYLEAF_BENCH_PDF") else { return };
        let _one = super::PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium")).unwrap();
        let mut doc = Document::open(&api, std::path::Path::new(&path), None).unwrap();
        let n = doc.pages.len() as u32;
        let t = Instant::now();
        let chars: usize = (0..n).map(|p| doc.text(p).len()).sum();
        let index = t.elapsed();
        let q = crate::search::fold_query("skyleaf page");
        let t = Instant::now();
        let hits: usize = (0..n).map(|p| crate::search::find_all(doc.text(p), &q).len()).sum();
        let search = t.elapsed();
        println!("{n} pages, {chars} chars: text read in {index:?}; a search over all of it in {search:?} ({hits} hits), {} bytes indexed", doc.text_bytes);
        drop(doc);
    }
}

mod password {
    use super::*;

    /// tools/make_test_pdf.py writes target/testpdf/locked.pdf (password "skyleaf").
    #[test]
    fn opens_only_with_the_password() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/testpdf/locked.pdf");
        if !path.exists() {
            return; // (the test PDFs haven't been made on this machine)
        }
        let _one = super::PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium")).unwrap();
        assert_eq!(Document::open(&api, &path, None).err(), Some(OpenError::Password));
        assert_eq!(Document::open(&api, &path, Some("wrong")).err(), Some(OpenError::Password));
        let mut doc = Document::open(&api, &path, Some("skyleaf")).expect("opens with the password");
        assert!(doc.password.is_none(), "ordinary PDFs do not retain the password");
        assert!(doc.printable().is_some());
        let layer = doc.layer(0);
        let text: String = layer.chars.iter().collect();
        assert!(text.contains("Unlocked: Skyleaf"), "{text:?}");
        // every visible character has a box on the page
        assert!(layer.boxes.iter().zip(&layer.chars).filter(|(_, c)| !c.is_whitespace()).all(|(b, _)| b[2] > b[0] && b[0] >= 0.0 && b[2] <= 1.0));
        drop(doc);
    }
}

mod links {
    use super::*;
    use crate::select::Target;

    #[test]
    fn caps_link_count_and_aggregate_url_bytes_per_page() {
        let _one = super::PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&dll_dir()).unwrap();
        let path = std::env::temp_dir().join(format!("skyleaf-links-{}.pdf", std::process::id()));
        for (suffix, count) in [(0, MAX_LINKS + 5), (8192, 100)] {
            let uri = format!("https://example.com/{}", "a".repeat(suffix));
            let expected = count.min(MAX_LINKS).min(MAX_LINK_BYTES / uri.len());
            let link = format!("<< /Subtype /Link /Rect [10 10 30 30] /A << /S /URI /URI ({uri}) >> >> ");
            let page = format!("/MediaBox [0 0 200 100] /Annots [{}]", link.repeat(count));
            std::fs::write(&path, tiny_pdf_with_boxes(&page)).unwrap();
            let mut doc = Document::open(&api, &path, None).unwrap();
            let layer = doc.layer(0);
            assert_eq!(layer.links.len(), expected);
            assert!(layer.links.iter().all(|l| matches!(&l.target, Target::Uri(u) if u == &uri)));
        }
        let _ = std::fs::remove_file(&path);
    }

    /// tools/make_test_pdf.py writes target/testpdf/links.pdf: on page 1 a link to page 3 and a
    /// web address written in the text.
    #[test]
    fn finds_links_and_where_they_go() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/testpdf/links.pdf");
        crate::pdf::tests::fixtures(&path);
        let _one = super::PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium")).unwrap();
        let mut doc = Document::open(&api, &path, None).unwrap();
        let layer = doc.layer(0);
        println!("{:#?}", layer.links);
        let to_page = layer.links.iter().find(|l| matches!(l.target, Target::Page { .. })).expect("page link");
        assert!(matches!(to_page.target, Target::Page { page: 2, .. }), "{:?}", to_page.target);
        // the link box is around "Chapter three ... page 3": x 70..300 pt, y 108..128 pt from the top
        let r = to_page.rects[0];
        assert!((r[0] - 70.0 / 595.0).abs() < 0.01 && (r[1] - 108.0 / 842.0).abs() < 0.01, "{r:?}");
        let web = layer.links.iter().find(|l| matches!(&l.target, Target::Uri(u) if u.contains("example.com"))).expect("web link");
        assert!(web.rects[0][1] > r[3], "the web address is below the contents line");
        drop(doc);
    }
}

mod outlines {
    use super::*;
    use crate::select::Target;

    /// links.pdf has an outline: Contents (page 1), Chapter three (page 3) › Section 3.1 (half way).
    #[test]
    fn reads_the_outline() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/testpdf/links.pdf");
        crate::pdf::tests::fixtures(&path);
        let _one = super::PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium")).unwrap();
        let mut doc = Document::open(&api, &path, None).unwrap();
        let mut o = doc.outline(1);
        while !doc.outline_step(&mut o) {}
        let o = o.items;
        let titles: Vec<(&str, u8)> = o.iter().map(|i| (i.title.as_str(), i.depth)).collect();
        assert_eq!(titles, vec![("Contents", 0), ("Chapter three", 0), ("Section 3.1", 1)]);
        assert!(matches!(o[1].target, Some(Target::Page { page: 2, y: Some(y) }) if y.abs() < 0.001), "{:?}", o[1].target);
        assert!(matches!(o[2].target, Some(Target::Page { page: 2, y: Some(y) }) if (y - 0.5).abs() < 0.01));
        // a thumbnail is a whole page drawn small
        let key = TileKey { doc: 1, page: 0, page_w: 60, page_h: 85, tx: 0, ty: 0, look: 0 };
        let px = doc.render_tile(&TileReq { key, x: 0, y: 0, w: 60, h: 85 }).unwrap();
        assert_eq!(px.len(), 60 * 85 * 4);
        let _ = &mut doc;
        drop(doc);
    }
}

mod form {
    use super::*;

    #[test]
    fn form_print_snapshot_can_reopen_with_a_supplied_password() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/testpdf/form.pdf");
        crate::pdf::tests::fixtures(&path);
        let _one = super::PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&dll_dir()).unwrap();
        // This fixture accepts any password. Exercise the same C buffer used for an encrypted form.
        let mut doc = Document::open(&api, &path, Some("example")).unwrap();
        assert_eq!(doc.password.as_ref().unwrap().as_slice(), b"example\0");
        assert!(doc.printable().is_some());
        doc.drop_print_copy();
        assert!(doc.printable().is_some());
    }

    /// form.pdf (tools/make_test_pdf.py): Name (text) at 140..420 × 118..138 pt from the top,
    /// Note (multi-line), "I agree" (check box), City (combo box).
    #[test]
    fn fills_in_and_saves_a_form() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/testpdf/form.pdf");
        crate::pdf::tests::fixtures(&path);
        let _one = super::PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let api = Api::load(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium")).unwrap();
        let mut doc = Document::open(&api, &path, None).unwrap();
        assert_eq!(doc.forms, 1);
        let layer = doc.layer(0);
        let kinds: Vec<u8> = layer.fields.iter().map(|f| f.kind).collect();
        assert_eq!(kinds, vec![FIELD_TEXT, FIELD_TEXT, FIELD_CHECKBOX, FIELD_COMBO, FIELD_TEXT]);
        let name = layer.fields[0].rect;
        assert!((name[0] - 140.0 / 595.0).abs() < 0.01 && (name[1] - 118.0 / 842.0).abs() < 0.01, "{name:?}");

        // a click in Name gives it the keyboard
        let (cx, cy) = ((name[0] + name[2]) / 2.0, (name[1] + name[3]) / 2.0);
        for kind in [MouseKind::Down, MouseKind::Up] {
            let out = doc.form_event(FormEvent::Mouse { page: 0, fx: cx, fy: cy, kind, mods: 0 });
            if kind == MouseKind::Up {
                let focus = out.focus.expect("focus asked").expect("a field has focus");
                assert_eq!((focus.0, focus.1), (0, FIELD_TEXT));
            }
        }
        let out = doc.form_event(FormEvent::Text("Field Š".into()));
        assert!(out.changed, "typing changes the document");
        assert!(!out.dirty.is_empty(), "and redraws the field");
        // Backspace in an empty field changes nothing (Note is empty)
        let note = layer.fields[1].rect;
        let (nx, ny) = ((note[0] + note[2]) / 2.0, (note[1] + note[3]) / 2.0);
        doc.form_event(FormEvent::Mouse { page: 0, fx: nx, fy: ny, kind: MouseKind::Down, mods: 0 });
        doc.form_event(FormEvent::Mouse { page: 0, fx: nx, fy: ny, kind: MouseKind::Up, mods: 0 });
        let out = doc.form_event(FormEvent::Key { vk: 0x08, ch: Some(8), mods: 0 });
        assert!(!out.changed, "Backspace in an empty field is no change");
        // an emoji goes in whole
        let out = doc.form_event(FormEvent::Text("a😀b".into()));
        assert!(out.changed);
        doc.form_event(FormEvent::SelectAll);
        assert_eq!(doc.form_event(FormEvent::Copy).copied.as_deref(), Some("a😀b"));
        // No owner window. Refusal must leave both the text and its selection intact.
        let failed = doc.form_event(FormEvent::Cut { owner: 0 });
        assert!(failed.copy_failed && !failed.changed);
        assert_eq!(doc.form_event(FormEvent::Copy).copied.as_deref(), Some("a😀b"));
        let mut received = String::new();
        let cut = doc.apply_form_event(FormEvent::Cut { owner: 42 }, |owner, units| {
            assert_eq!(owner, 42);
            received = String::from_utf16(units).unwrap();
            true
        });
        assert_eq!(received, "a😀b");
        assert!(cut.changed && !cut.copy_failed && cut.copied.is_none());
        doc.form_event(FormEvent::SelectAll);
        assert!(doc.form_event(FormEvent::Copy).copied.is_none());
        doc.form_event(FormEvent::Text(received));
        // back to Name
        doc.form_event(FormEvent::Mouse { page: 0, fx: cx, fy: cy, kind: MouseKind::Down, mods: 0 });
        doc.form_event(FormEvent::Mouse { page: 0, fx: cx, fy: cy, kind: MouseKind::Up, mods: 0 });
        doc.form_event(FormEvent::Key { vk: 0x23, ch: None, mods: 0 });
        // Backspace, then select all and copy
        doc.form_event(FormEvent::Key { vk: 0x08, ch: Some(8), mods: 0 });
        doc.form_event(FormEvent::SelectAll);
        let copied = doc.form_event(FormEvent::Copy).copied;
        assert_eq!(copied.as_deref(), Some("Field "));
        // the check box
        let agree = layer.fields[2].rect;
        let (ax, ay) = ((agree[0] + agree[2]) / 2.0, (agree[1] + agree[3]) / 2.0);
        doc.form_event(FormEvent::Mouse { page: 0, fx: ax, fy: ay, kind: MouseKind::Down, mods: 0 });
        let up = doc.form_event(FormEvent::Mouse { page: 0, fx: ax, fy: ay, kind: MouseKind::Up, mods: 0 });
        assert!(up.changed, "checking it changes the document");
        // drawn with its fields
        let key = TileKey { doc: 1, page: 0, page_w: 595, page_h: 842, tx: 0, ty: 0, look: 0 };
        assert!(doc.render_tile(&TileReq { key, x: 0, y: 0, w: 595, h: 842 }).is_some());

        // printed (and previewed) from a copy with the fields flattened in: what was typed shows,
        // a field marked not to print doesn't
        let dark_in = |px: &[u8], r: [f32; 4]| {
            let (x0, y0, x1, y1) = ((r[0] * 595.0) as usize, (r[1] * 842.0) as usize, (r[2] * 595.0) as usize, (r[3] * 842.0) as usize);
            (y0 + 3..y1 - 3).flat_map(|y| (x0 + 3..x1 - 3).map(move |x| (x, y))).filter(|&(x, y)| px[(y * 595 + x) * 4] < 100).count()
        };
        let screen = layer.fields[4].rect;
        let original_sizes = doc.pages.clone();
        assert!(Arc::ptr_eq(&doc.printable().unwrap().pages, &original_sizes));
        let px = doc.printable().unwrap().render_page(0, 595, 842, 0, false).unwrap();
        assert!(dark_in(&px, name) > 20, "the typed name prints ({} dark pixels)", dark_in(&px, name));
        assert_eq!(dark_in(&px, screen), 0, "a field marked not to print stays off paper");
        doc.drop_print_copy();

        // saved, the values are in the file
        let out_path = std::env::temp_dir().join(format!("skyleaf-form-{}.pdf", std::process::id()));
        doc.save(&SaveTarget::Chosen { path: out_path.clone(), expected: None }).unwrap();
        assert_eq!(doc.stamp, crate::forms::stamp(&out_path));
        doc.save(&SaveTarget::Current).unwrap();
        assert_eq!(doc.stamp, crate::forms::stamp(&out_path));
        drop(doc);
        let saved = std::fs::read(&out_path).unwrap();
        assert!(saved.len() > std::fs::metadata(&path).unwrap().len() as usize);
        let mut again = Document::open(&api, &out_path, None).unwrap();
        assert_eq!(again.forms, 1);
        let _ = again.layer(0);
        drop(again);
        let text = String::from_utf8_lossy(&saved);
        assert!(text.contains("Field") || text.contains("00460069"), "the typed name is saved");
        assert!(text.contains("/V /Yes") || text.contains("/V/Yes"), "the check box is saved checked");
        let _ = std::fs::remove_file(&out_path);

        // saving over a file another app changed since it was opened is refused
        let path2 = std::env::temp_dir().join(format!("skyleaf-form2-{}.pdf", std::process::id()));
        std::fs::copy(&path, &path2).unwrap();
        let mut doc = Document::open(&api, &path2, None).unwrap();
        doc.form_event(FormEvent::Text("x".into()));
        std::thread::sleep(std::time::Duration::from_millis(20));
        let mut other = std::fs::read(&path2).unwrap();
        other.extend_from_slice(b"
% changed elsewhere
");
        std::fs::write(&path2, &other).unwrap();
        assert_eq!(doc.save(&SaveTarget::Current), Err(SaveError::Changed));
        assert_eq!(std::fs::read(&path2).unwrap(), other, "the other app's file is untouched");
        drop(doc);
        let _ = std::fs::remove_file(&path2);
    }
}
