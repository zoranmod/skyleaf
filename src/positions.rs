//! Where each PDF was left (page, how far down it, how it was turned), so it reopens there:
//! %APPDATA%\Skyleaf\positions.txt, one "page<TAB>fraction<TAB>path" line per file (the fraction
//! written "0.5000@90" when the view was turned: older Skyleafs skip such a line rather than
//! misread it), the most recent first, at most 500. The files above a "-" line are the recent
//! files listed in the empty window; those below are only remembered. Turned
//! photos can append a file version to the angle, e.g. @90:volume.id.time.len.
use crate::forms::FileStamp;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

const MAX: usize = 500;

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    key: String,
    page: u32,
    frac: f32,
    /// Quarter turns clockwise.
    rot: u8,
    photo_version: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Positions {
    entries: Vec<Entry>,
    /// How many of the entries (from the top) are listed as recent.
    listed: usize,
    /// Files whose place this window set since it last saved.
    changed: HashSet<String>,
    /// Files this window took off the recent list.
    unlisted: HashSet<String>,
}

impl PartialEq for Positions {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries && self.listed == other.listed
    }
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase() // (Windows paths ignore case)
}

fn file() -> Option<PathBuf> {
    crate::profile::path("positions.txt")
}

impl Positions {
    pub fn parse(text: &str) -> Positions {
        let mut entries = vec![];
        let mut listed = None;
        for l in text.lines() {
            if l.trim() == "-" {
                listed.get_or_insert(entries.len());
                continue;
            }
            let mut it = l.splitn(3, '\t');
            let (Some(page), Some(frac), Some(path)) = (it.next(), it.next(), it.next()) else { continue };
            let (frac, rot, photo_version) = match frac.split_once('@') {
                Some((f, angle)) => {
                    let (deg, tag) = angle.split_once(':').map_or((angle, None), |(d, v)| (d, Some(v)));
                    let turns = deg.trim().parse::<u32>().map(|d| ((d / 90) % 4) as u8).unwrap_or(0);
                    (f, turns, tag.map(str::to_owned))
                }
                None => (frac, 0, None),
            };
            let (Ok(page), Ok(frac)) = (page.parse::<u32>(), frac.parse::<f32>()) else { continue };
            let path = path.trim();
            if !path.is_empty() && frac.is_finite() && entries.len() < MAX {
                entries.push(Entry { key: path.to_lowercase(), page, frac: frac.clamp(0.0, 1.0), rot, photo_version });
            }
        }
        let listed = listed.unwrap_or(entries.len()).min(entries.len());
        Positions { entries, listed, changed: Default::default(), unlisted: Default::default() }
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        for (i, e) in self.entries.iter().enumerate() {
            if i == self.listed {
                out.push_str("-\n");
            }
            let mut rot = if e.rot == 0 { String::new() } else { format!("@{}", e.rot as u32 * 90) };
            if e.rot != 0 && let Some(tag) = &e.photo_version {
                rot.push(':');
                rot.push_str(tag);
            }
            out.push_str(&format!("{}\t{:.4}{rot}\t{}\n", e.page, e.frac, e.key));
        }
        out
    }

    pub fn get(&self, path: &Path) -> Option<(u32, f32)> {
        let k = key(path);
        self.entries.iter().find(|e| e.key == k).map(|e| (e.page, e.frac))
    }

    /// How the file's view was turned (quarter turns clockwise).
    pub fn rot(&self, path: &Path) -> u8 {
        let k = key(path);
        self.entries.iter().find(|e| e.key == k).map_or(0, |e| e.rot)
    }

    pub fn photo_rot(&self, path: &Path, stamp: Option<FileStamp>) -> u8 {
        let k = key(path);
        let Some(entry) = self.entries.iter().find(|e| e.key == k) else { return 0 };
        match &entry.photo_version {
            Some(tag) if stamp.is_none_or(|s| s.version_tag() != *tag) => 0,
            _ => entry.rot, // includes earlier versions of positions.txt
        }
    }

    pub fn set_photo(&mut self, path: &Path, rot: u8, stamp: Option<FileStamp>) {
        self.set(path, 0, 0., rot);
        if rot & 3 != 0 { self.entries[0].photo_version = stamp.map(FileStamp::version_tag); }
    }

    fn take(&mut self, k: &str) -> Option<Entry> {
        let i = self.entries.iter().position(|e| e.key == k)?;
        if i < self.listed {
            self.listed -= 1;
        }
        Some(self.entries.remove(i))
    }

    /// Puts a file first (and on the recent list).
    fn put_first(&mut self, e: Entry) {
        self.take(&e.key);
        self.entries.insert(0, e);
        self.listed += 1;
        self.entries.truncate(MAX);
        self.listed = self.listed.min(self.entries.len());
    }

    /// Takes a file off the recent list (its place is still remembered).
    fn put_unlisted(&mut self, k: &str) {
        if let Some(e) = self.take(k) {
            self.entries.insert(self.listed, e);
        }
    }

    pub fn set(&mut self, path: &Path, page: u32, frac: f32, rot: u8) {
        let k = key(path);
        self.put_first(Entry { key: k.clone(), page, frac: frac.clamp(0.0, 1.0), rot: rot & 3, photo_version: None });
        self.unlisted.remove(&k);
        self.changed.insert(k);
    }

    /// The recent files (keys: lower-case paths), newest first.
    pub fn recent(&self) -> Vec<(String, u32)> {
        self.entries[..self.listed].iter().map(|e| (e.key.clone(), e.page)).collect()
    }

    pub fn unlist(&mut self, k: &str) {
        self.put_unlisted(k);
        self.unlisted.insert(k.to_string());
    }

    pub fn clear_recent(&mut self) {
        self.unlisted.extend(self.entries[..self.listed].iter().map(|e| e.key.clone()));
        self.listed = 0;
    }

    pub fn load() -> Positions {
        Self::read().unwrap_or_default()
    }

    fn read() -> Option<Positions> {
        std::fs::read_to_string(file()?).ok().map(|t| Positions::parse(&t))
    }

    pub fn pending(&self) -> bool {
        !self.changed.is_empty() || !self.unlisted.is_empty()
    }

    /// Another reader may have moved the place of a file or added it to Recents.
    pub fn refresh(&mut self) {
        if !self.pending() && let Some(latest) = Self::read() {
            *self = latest;
        }
    }

    /// What is on disk with this window's changes on top (another Skyleaf's newer places for other
    /// files stay; an old copy of them here never overwrites them).
    pub fn merged_into(&self, disk: Positions) -> Positions {
        // Keep the two sections in order. Clearing a list must not erase a
        // position set just before it, or hide a different window's new file.
        let mut result = Self::default();
        let mut hidden = Vec::new();
        for (i, e) in self.entries.iter().enumerate() {
            if self.changed.contains(&e.key) {
                if i < self.listed { result.entries.push(e.clone()); } else { hidden.push(e.clone()); }
            }
        }
        for (i, e) in disk.entries.into_iter().enumerate() {
            if self.changed.contains(&e.key) { continue; }
            if i < disk.listed && !self.unlisted.contains(&e.key) {
                result.entries.push(e);
            } else {
                hidden.push(e);
            }
        }
        result.listed = result.entries.len().min(MAX);
        result.entries.extend(hidden);
        result.entries.truncate(MAX);
        result
    }

    pub fn save(&mut self) {
        if !self.pending() { return; }
        let Some(f) = file() else { return };
        if let Ok(merged) = crate::profile::update(&f, |old| {
            let merged = self.merged_into(Self::parse(old));
            (merged.text(), merged)
        }) {
            *self = merged;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stale_window_cannot_apply_its_view_turn_again_to_a_saved_photo() {
        let path = Path::new(r"C:\Photos\Old.jpg");
        let old = crate::forms::stamp(&std::env::current_exe().unwrap()).unwrap();
        let new = crate::forms::stamp(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml").as_path()).unwrap();
        let mut previous = Positions::default();
        previous.set_photo(path, 1, Some(old));
        let mut saved = Positions::default();
        saved.set_photo(path, 0, Some(new));
        let merged = Positions::parse(&previous.merged_into(saved).text());
        assert_eq!(merged.photo_rot(path, Some(old)), 1);
        assert_eq!(merged.photo_rot(path, Some(new)), 0);
        assert_eq!(merged.photo_rot(path, None), 0);
        let legacy = Positions::parse("0\t0.00@270\tC:\\Photos\\Old.jpg\n");
        assert_eq!(legacy.photo_rot(path, Some(new)), 3);
    }

    #[test]
    fn remembers_newest_first_and_ignores_case() {
        let mut p = Positions::default();
        p.set(Path::new(r"C:\Docs\A.pdf"), 3, 0.25, 0);
        p.set(Path::new(r"C:\Docs\B.pdf"), 7, 0.5, 1);
        p.set(Path::new(r"c:\docs\a.PDF"), 4, 0.75, 0);
        assert_eq!(p.get(Path::new(r"C:\DOCS\A.pdf")), Some((4, 0.75)));
        assert_eq!(p.rot(Path::new(r"C:\Docs\B.pdf")), 1);
        assert_eq!(p.entries.len(), 2);
        assert_eq!(p.entries[0].key, r"c:\docs\a.pdf");
        assert_eq!(Positions::parse(&p.text()), p);
        // what another window saved for other files stays; only this one's changes go on top
        let mut disk = Positions::default();
        disk.set(Path::new(r"C:\Docs\B.pdf"), 9, 0.1, 0);
        disk.set(Path::new(r"C:\Docs\C.pdf"), 1, 0.0, 0);
        let mut mine = Positions::parse(&disk.text());
        mine.set(Path::new(r"C:\Docs\A.pdf"), 2, 0.5, 2);
        disk.set(Path::new(r"C:\Docs\C.pdf"), 5, 0.5, 0); // (the other window, meanwhile)
        let m = mine.merged_into(Positions::parse(&disk.text()));
        assert_eq!(m.get(Path::new(r"C:\Docs\A.pdf")), Some((2, 0.5)));
        assert_eq!(m.rot(Path::new(r"C:\Docs\A.pdf")), 2);
        assert_eq!(m.get(Path::new(r"C:\Docs\C.pdf")), Some((5, 0.5)));
        assert_eq!(m.get(Path::new(r"C:\Docs\B.pdf")), Some((9, 0.1)));
        let q = Positions::parse("x\ty\tz\n2\t9\tC:\\f.pdf\n\n");
        assert_eq!(q.get(Path::new(r"C:\f.pdf")), Some((2, 1.0)));
        assert_eq!(q.entries.len(), 1);
    }

    #[test]
    fn clearing_preserves_unsaved_places_and_other_windows_new_entries() {
        let a = Path::new("a.pdf");
        let mut mine = Positions::parse("1\t0\tb.pdf\n");
        mine.set(a, 7, 0.25, 2);
        mine.clear_recent();
        let disk = Positions::parse("2\t0\tc.pdf\n3\t0\tb.pdf\n");
        let merged = Positions::parse(&mine.merged_into(disk).text());
        assert_eq!(merged.recent(), [("c.pdf".to_string(), 2)]);
        assert_eq!(merged.get(a), Some((7, 0.25)));
        assert_eq!(merged.rot(a), 2);
        assert_eq!(merged.get(Path::new("b.pdf")), Some((3, 0.)));
        mine.set(a, 9, 0., 0);
        mine.unlist("a.pdf");
        assert_eq!(mine.merged_into(merged).get(a), Some((9, 0.)));
    }

    #[test]
    fn the_recent_list_and_what_is_only_remembered() {
        let mut p = Positions::default();
        for (n, f) in ["a", "b", "c"].iter().enumerate() {
            p.set(Path::new(&format!(r"C:\{f}.pdf")), n as u32, 0.0, 0);
        }
        let names = |p: &Positions| p.recent().into_iter().map(|(k, _)| k).collect::<Vec<_>>();
        assert_eq!(names(&p), vec![r"c:\c.pdf", r"c:\b.pdf", r"c:\a.pdf"]);
        p.unlist(r"c:\b.pdf");
        assert_eq!(names(&p), vec![r"c:\c.pdf", r"c:\a.pdf"]);
        assert_eq!(p.get(Path::new(r"C:\b.pdf")), Some((1, 0.0)), "still remembered");
        let again = Positions::parse(&p.text());
        assert_eq!(names(&again), vec![r"c:\c.pdf", r"c:\a.pdf"]);
        p.clear_recent();
        assert!(p.recent().is_empty());
        p.set(Path::new(r"C:\b.pdf"), 4, 0.0, 0);
        assert_eq!(names(&p), vec![r"c:\b.pdf"]);
        // an old file (no "-" line): everything is listed
        assert_eq!(Positions::parse("1\t0.0\tc:\\x.pdf\n").recent().len(), 1);
        // a turned view survives the round trip; a broken angle doesn't break the line
        let r = Positions::parse("1\t0.5000@270\tc:\\y.pdf\n2\t0.1@x\tc:\\z.pdf\n");
        assert_eq!(r.rot(Path::new(r"c:\y.pdf")), 3);
        assert_eq!(r.rot(Path::new(r"c:\z.pdf")), 0);
    }
}
