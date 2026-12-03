//! Where each PDF was left (page, how far down it, how it was turned), so it reopens there:
//! %APPDATA%\Skyleaf\positions.txt, one "page<TAB>fraction<TAB>path" line per file (the fraction
//! written "0.5000@90" when the view was turned: older Skyleafs skip such a line rather than
//! misread it), the most recent first, at most 500. The files above a "-" line are the recent
//! files listed in the empty window; those below are only remembered.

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
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Skyleaf").join("positions.txt"))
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
            let (frac, rot) = match frac.split_once('@') {
                Some((f, deg)) => (f, deg.trim().parse::<u32>().map(|d| ((d / 90) % 4) as u8).unwrap_or(0)),
                None => (frac, 0),
            };
            let (Ok(page), Ok(frac)) = (page.parse::<u32>(), frac.parse::<f32>()) else { continue };
            let path = path.trim();
            if !path.is_empty() && frac.is_finite() && entries.len() < MAX {
                entries.push(Entry { key: path.to_lowercase(), page, frac: frac.clamp(0.0, 1.0), rot });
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
            let rot = if e.rot == 0 { String::new() } else { format!("@{}", e.rot as u32 * 90) };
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
        self.put_first(Entry { key: k.clone(), page, frac: frac.clamp(0.0, 1.0), rot: rot & 3 });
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
        self.changed.remove(k);
    }

    pub fn clear_recent(&mut self) {
        for (k, _) in self.recent() {
            self.unlist(&k);
        }
    }

    pub fn load() -> Positions {
        file().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| Positions::parse(&t)).unwrap_or_default()
    }

    /// What is on disk with this window's changes on top (another Skyleaf's newer places for other
    /// files stay; an old copy of them here never overwrites them).
    pub fn merged_into(&self, mut disk: Positions) -> Positions {
        for e in self.entries.iter().rev() {
            if self.changed.contains(&e.key) {
                disk.put_first(e.clone());
            }
        }
        for k in &self.unlisted {
            disk.put_unlisted(k);
        }
        disk
    }

    /// Writes the file: read again, this window's changes put in, written to a temporary file that
    /// then replaces it (never half written).
    pub fn save(&mut self) {
        let Some(f) = file() else { return };
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // Serialize the complete read/merge/replace across independent reader processes.
        let Ok(lock) = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false)
            .open(f.with_extension("lock")) else { return };
        if lock.lock().is_err() { return }
        let disk = match std::fs::read_to_string(&f) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(_) => return,
        };
        let merged = self.merged_into(disk);
        let tmp = f.with_extension(format!("txt.{}", std::process::id()));
        if std::fs::write(&tmp, merged.text()).is_ok() && std::fs::rename(&tmp, &f).is_ok() {
            *self = merged;
        } else {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
