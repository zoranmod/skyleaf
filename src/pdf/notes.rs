//! Small, independently editable PDF FreeText annotations. Everything here runs on the
//! document's worker, ordered with form input and saves. No page content is regenerated.
use super::{Api, Document, FPage, RectF, api::FAnnot, lettering};
use crate::select::Note;
use std::ffi::CStr;

const FREE_TEXT: i32 = 3;
const PRINT: i32 = 4;
const MARKER: &CStr = c"SkyleafText";
const CONTENTS: &CStr = c"Contents";
const FAILED: &str = "Couldn't update the text on this page. Your draft is still here.";
const CHANGED: &str = "This note has changed. Close the editor and select it again.";
pub const MIN_SIZE: u8 = 6;
pub const MAX_SIZE: u8 = 72;
pub const MAX_UNITS: usize = 1024;
pub const MAX_LINES: usize = 24;
pub const MAX_NOTES: usize = 256;

#[derive(Clone, Debug)]
pub struct Draft {
    /// Top left as fractions of the page in the orientation used to write the text.
    pub at: (f32, f32),
    pub turn: u8,
    pub size: u8,
    pub text: String,
}

#[derive(Debug)]
pub struct Change {
    pub page: u32,
    pub before: Option<Note>,
    pub after: Option<Draft>,
}

fn valid(text: &str) -> bool {
    !text.trim().is_empty() && text.encode_utf16().count() <= MAX_UNITS
        && text.split('\n').count() <= MAX_LINES && !text.chars().any(|c| c.is_control() && c != '\n')
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn get(api: &Api, a: FAnnot, key: &CStr, limit: usize) -> Option<String> {
    let bytes = unsafe { (api.annot_get_string)(a, key.as_ptr(), std::ptr::null_mut(), 0) };
    if bytes < 4 || bytes % 2 != 0 || bytes as usize > 2 * (limit + 1) { return None; }
    let mut buf = vec![0u16; bytes as usize / 2];
    if unsafe { (api.annot_get_string)(a, key.as_ptr(), buf.as_mut_ptr(), bytes) } != bytes || buf.pop() != Some(0) {
        return None;
    }
    String::from_utf16(&buf).ok()
}

/// Never adopt another reader's annotations, locked text, widgets, or arbitrary PDF strings.
pub(super) fn read(api: &Api, a: FAnnot, index: i32, rect: [f32; 4]) -> Option<Note> {
    if unsafe { (api.annot_subtype)(a) != FREE_TEXT || (api.annot_flags)(a) != PRINT }
        || !(rect[0] < rect[2] && rect[1] < rect[3]) || !rect.iter().all(|x| (0.0..=1.0).contains(x)) {
        return None;
    }
    let tag = get(api, a, MARKER, 16)?;
    let (rotation, pt) = tag.strip_prefix("1 ")?.split_once(' ')?;
    let turn = rotation.parse::<u8>().ok()?;
    let size = pt.parse::<u8>().ok()?;
    if turn > 3 || !(MIN_SIZE..=MAX_SIZE).contains(&size) { return None; }
    let text = get(api, a, CONTENTS, MAX_UNITS)?.replace("\r\n", "\n").replace('\r', "\n");
    valid(&text).then_some(Note { index, rect, text, size, turn })
}

/// PDFium uses an absolute /BBox for SetAP. Derive both axes from the actual crop and
/// rotation rather than assuming a zero origin, portrait media, or a particular screen DPI.
fn appearance(api: &Api, p: FPage, draft: &Draft) -> Result<(RectF, String), &'static str> {
    let Draft { at: (x, y), turn, size, text } = draft;
    if !valid(text) || *turn > 3 || !(MIN_SIZE..=MAX_SIZE).contains(size)
        || !(0.0..=1.0).contains(x) || !(0.0..=1.0).contains(y) {
        return Err("Use up to 1,024 characters and 24 lines of plain text.");
    }
    let drawing = lettering::outline(text, *size)?;
    let corner = |x, y| {
        let (mut u, mut v) = (0., 0.);
        let ok = unsafe { (api.device_to_page)(p, 0, 0, 1, 1, *turn as i32, x, y, &mut u, &mut v) };
        if ok == 0 || !u.is_finite() || !v.is_finite() { return Err(FAILED); }
        Ok((u as f32, v as f32))
    };
    let (ox, oy) = corner(0, 0)?;
    let (rx, ry) = corner(1, 0)?;
    let (bx, by) = corner(0, 1)?;
    let (a, b, c, d) = (rx - ox, ry - oy, bx - ox, by - oy);
    let (w, h) = (a.hypot(b), c.hypot(d));
    if !w.is_finite() || !h.is_finite() || w < drawing.width || h < drawing.height {
        return Err("The text is larger than the page. Reduce its size or add a line break.");
    }
    let (a, b, c, d) = (a / w, b / w, c / h, d / h);
    let (u, v) = ((x * w).min(w - drawing.width), (y * h).min(h - drawing.height));
    let (ex, ey) = (ox + u * a + v * c, oy + u * b + v * d);
    let (fx, fy) = (ex + drawing.width * a + drawing.height * c, ey + drawing.width * b + drawing.height * d);
    let rect = RectF { left: ex.min(fx), right: ex.max(fx), top: ey.max(fy), bottom: ey.min(fy) };
    if !(rect.left < rect.right && rect.bottom < rect.top) { return Err(FAILED); }
    let s = drawing.scale;
    let ap = format!("q 0 g {} {} {} {} {ex} {ey} cm\n{}f Q", a*s, b*s, c*s, d*s, drawing.path);
    Ok((rect, ap))
}

impl Document<'_> {
    /// Check the identity again on the PDF thread. In particular an index left over from
    /// a previous layer can never delete an unrelated link or form field.
    fn note_matches(&self, page: u32, p: FPage, expected: &Note) -> bool {
        let api = self.api;
        let a = unsafe { (api.annot_get)(p, expected.index) };
        if a.is_null() { return false; }
        let mut r = RectF::default();
        let ok = unsafe { (api.annot_rect)(a, &mut r) } != 0 && {
            let rect = self.page_rect(p, page, [r.left as f64, r.top as f64, r.right as f64, r.bottom as f64]);
            read(api, a, expected.index, rect).as_ref() == Some(expected)
        };
        unsafe { (api.annot_close)(a) };
        ok
    }

    pub(super) fn change_note(&mut self, change: &Change) -> Result<(), &'static str> {
        let api = self.api;
        let Change { page, before, after } = change;
        if !self.can_annotate || self.forms == 2 { return Err("This PDF doesn't allow adding text."); }
        if unsafe { (api.signature_count)(self.raw) } != 0 {
            return Err("Skyleaf won't change a digitally signed PDF.");
        }
        if *page as usize >= self.pages.len() { return Err(FAILED); }
        let p = self.page(*page as i32).ok_or(FAILED)?;
        if let Some(note) = before {
            if !self.note_matches(*page, p, note) { return Err(CHANGED); }
        } else if after.is_none() {
            return Err(FAILED);
        }

        // Build and validate the complete replacement before removing any previous version.
        let mut added = None;
        if let Some(draft) = after {
            let count = unsafe { (api.annot_count)(p) };
            if !(0..10_000).contains(&count) { return Err("This page has too many annotations."); }
            // Only the first MAX_NOTES Skyleaf annotations are retained for editing.
            // Don't append an annotation that would be unreachable after reopening.
            if before.is_none() && count as usize >= MAX_NOTES {
                let mut own = 0;
                for i in 0..count {
                    let a = unsafe { (api.annot_get)(p, i) };
                    if a.is_null() { continue; }
                    let ours = unsafe { (api.annot_subtype)(a) } == FREE_TEXT && get(api, a, MARKER, 16).is_some();
                    unsafe { (api.annot_close)(a) };
                    if ours { own += 1; }
                    if own >= MAX_NOTES { return Err("This page has reached its text limit."); }
                }
            }
            let (rect, appearance) = appearance(api, p, draft)?;
            let contents = wide(&draft.text.replace('\n', "\r"));
            let tag = wide(&format!("1 {} {}", draft.turn, draft.size));
            let da = wide(&format!("/Helv {} Tf 0 g", draft.size));
            let ap = wide(&appearance);
            unsafe {
                let a = (api.annot_create)(p, FREE_TEXT);
                if a.is_null() { return Err(FAILED); }
                let index = (api.annot_index)(p, a);
                let ok = index == count && (api.annot_set_rect)(a, &rect) != 0
                    && (api.annot_set_flags)(a, PRINT) != 0
                    && (api.annot_string)(a, MARKER.as_ptr(), tag.as_ptr()) != 0
                    && (api.annot_string)(a, CONTENTS.as_ptr(), contents.as_ptr()) != 0
                    && (api.annot_string)(a, c"DA".as_ptr(), da.as_ptr()) != 0
                    && (api.annot_ap)(a, 0, ap.as_ptr()) != 0;
                (api.annot_close)(a);
                if !ok {
                    (api.annot_remove)(p, count);
                    return Err(FAILED);
                }
                added = Some(index);
            }
        }
        if let Some(old) = before && unsafe { (api.annot_remove)(p, old.index) } == 0 {
            if let Some(i) = added { unsafe { (api.annot_remove)(p, i) }; }
            return Err(FAILED);
        }
        self.copy_stale = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forms::SaveTarget;
    use crate::pdf::{TileKey, TileReq, tests::{PDFIUM, fixtures, tiny_pdf}};
    use std::{fs, path::PathBuf};

    fn draft(text: &str) -> Draft {
        Draft { at: (0.25, 0.15), turn: 0, size: 12, text: text.into() }
    }

    #[test]
    fn unicode_text_survives_save_as_edit_and_removal() {
        let _one = PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let api = Api::load(&root.join("vendor/pdfium")).unwrap();
        let base = std::env::temp_dir().join(format!("skyleaf-text-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let (src, dst) = (base.join("original.pdf"), base.join("copy.pdf"));
        fs::write(&src, tiny_pdf()).unwrap();
        let mut pdf = Document::open(&api, &src, None).unwrap();
        let pixels = |pdf: &mut Document<'_>| pdf.render_page(0, 800, 400, 0, false).unwrap();
        let original = pixels(&mut pdf);
        let text = "Čć Šž Đđ\nПримјер (1)";
        pdf.change_note(&Change { page: 0, before: None, after: Some(draft(text)) }).unwrap();
        let ink = pixels(&mut pdf);
        assert!(ink != original);
        let key = TileKey { doc: 1, page: 0, page_w: 800, page_h: 400, tx: 0, ty: 0, look: 0 };
        assert!(pdf.render_tile(&TileReq { key, x: 0, y: 0, w: 800, h: 400 }).unwrap() == ink);
        pdf.save(&SaveTarget::Chosen { path: dst.clone(), expected: None }).unwrap();
        drop(pdf);
        assert_eq!(fs::read(&src).unwrap(), tiny_pdf());
        let mut pdf = Document::open(&api, &dst, None).unwrap();
        assert!(pixels(&mut pdf) == ink, "saved appearance");
        let layer = pdf.layer(0);
        let old = layer.note_at(0.26, 0.16).unwrap().clone();
        assert_eq!(old.text, text);
        assert_eq!(old.size, 12);
        let mut edit = Change { page: 0, before: Some(old.clone()), after: Some(draft(&"W".repeat(250))) };
        assert!(pdf.change_note(&edit).is_err());
        assert!(pixels(&mut pdf) == ink, "a rejected edit leaves the previous note intact");
        edit.after = Some(Draft { size: 16, at: (0.99, 0.96), ..draft("New") });
        pdf.change_note(&edit).unwrap();
        assert!(pdf.change_note(&edit).is_err(), "a stale index cannot replace the new note");
        pdf.save(&SaveTarget::Current).unwrap();
        drop(pdf);
        let mut pdf = Document::open(&api, &dst, None).unwrap();
        let layer = pdf.layer(0);
        assert_eq!(layer.notes.len(), 1);
        let new = layer.note_at(0.99, 0.96).unwrap();
        assert_eq!((&*new.text, new.size), ("New", 16));
        pdf.change_note(&Change { page: 0, before: Some(new.clone()), after: None }).unwrap();
        assert!(pixels(&mut pdf) == original);
        pdf.save(&SaveTarget::Current).unwrap();
        drop(pdf);
        let mut pdf = Document::open(&api, &dst, None).unwrap();
        assert!(pdf.layer(0).notes.is_empty());
        assert!(pixels(&mut pdf) == original);
        drop(pdf);
        fs::remove_file(&dst).unwrap();
        fs::remove_file(&src).unwrap();
        fs::remove_dir(&base).unwrap();
    }

    #[test]
    fn turned_text_prints_with_interactive_fields() {
        let _one = PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let api = Api::load(&root.join("vendor/pdfium")).unwrap();
        let src = root.join("target/testpdf/form.pdf");
        fixtures(&src);
        for turn in 0..4 {
            let mut pdf = Document::open(&api, &src, None).unwrap();
            let (w, h) = if turn % 2 == 0 { (595, 842) } else { (842, 595) };
            let print = |pdf: &mut Document<'_>| pdf.printable().unwrap().render_page(0, w, h, turn as i32, false).unwrap();
            // Opening the page registers its widgets and generates their initial appearances.
            // Do that for both snapshots, as a reader does before a click on the page.
            pdf.page(0).unwrap();
            let before = print(&mut pdf);
            let new = Draft { turn, at: (0.4, 0.60), ..draft("Šuma 25") };
            let change = Change { page: 0, before: None, after: Some(new) };
            pdf.change_note(&change).unwrap();
            let after = print(&mut pdf);
            let mut n = 0;
            for i in 0..w*h {
                let at = i as usize * 4;
                if after[at] != before[at] {
                    let (x, y) = (i % w, i / w);
                    assert!((x - 2*w/5).abs() < 65 && (y - 3*h/5).abs() < 19, "{turn} {x} {y}: {} -> {}",before[at],after[at]);
                    n += 1;
                }
            }
            assert!(n > 50, "the form's print snapshot must include the text at turn {turn}");
            let layer = pdf.layer(0);
            assert_eq!(layer.fields.len(), 5);
            let mut fake = layer.notes[0].clone();
            fake.index = 0;
            assert!(pdf.change_note(&Change { page: 0, before: Some(fake), after: None }).is_err());
            assert_eq!(layer, pdf.layer(0));
            pdf.can_annotate = false;
            assert!(pdf.change_note(&change).is_err());
            pdf.can_annotate = true;
            assert_eq!(layer, pdf.layer(0));
        }
    }

    #[test]
    fn shifted_crop_with_native_rotation_respects_every_view_rotation() {
        let _one = PDFIUM.lock().unwrap_or_else(|e| e.into_inner());
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let api = Api::load(&root.join("vendor/pdfium")).unwrap();
        let file = std::env::temp_dir().join(format!("skyleaf-crop-{}.pdf", std::process::id()));
        fs::write(&file, crate::pdf::tests::tiny_pdf_with_boxes(
            "/MediaBox [0 0 400 500] /CropBox [100 200 300 300] /Rotate 90"
        )).unwrap();
        for turn in 0..4 {
            let mut pdf = Document::open(&api, &file, None).unwrap();
            let (w, h) = if turn % 2 == 0 { (400, 800) } else { (800, 400) };
            let render = |d: &mut Document<'_>| d.render_page(0, w, h, turn as i32, false).unwrap();
            let blank = render(&mut pdf);
            let note = Draft { turn, ..draft("Žig") };
            pdf.change_note(&Change { page: 0, before: None, after: Some(note) }).unwrap();
            let sheet = render(&mut pdf);
            let mut ink = 0;
            for i in 0..w*h {
                let offset = i as usize * 4;
                if sheet[offset] == blank[offset] { continue; }
                let (x, y) = (i % w - w/4, i / w - 3*h/20);
                assert!((-1..95).contains(&x) && (-1..66).contains(&y), "turn {turn}, offset {x} {y}");
                ink += 1;
            }
            assert!(ink > 200);
            let old = pdf.layer(0).notes.pop().unwrap();
            pdf.change_note(&Change { page: 0, before: Some(old), after: None }).unwrap();
            assert!(render(&mut pdf) == blank);
        }
        fs::remove_file(file).unwrap();
    }

    #[test]
    fn bounds_text_before_native_calls() {
        assert!(valid("Čšđ\nЗдраво"));
        for s in ["\n ", "x\0y", &"x".repeat(MAX_UNITS + 1), &"a\n".repeat(MAX_LINES)] {
            assert!(!valid(s));
        }
    }
}
