//! Where each PDF was left (page, and how far down it), so it reopens there:
//! %APPDATA%\Skyleaf\positions.txt, one "page<TAB>fraction<TAB>path" line per file, the most
//! recent first, at most 500.

use std::path::{Path, PathBuf};

const MAX: usize = 500;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Positions {
    entries: Vec<(String, u32, f32)>,
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase() // (Windows paths ignore case)
}

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Skyleaf").join("positions.txt"))
}

impl Positions {
    pub fn parse(text: &str) -> Positions {
        let entries = text
            .lines()
            .filter_map(|l| {
                let mut it = l.splitn(3, '\t');
                let page = it.next()?.parse().ok()?;
                let frac: f32 = it.next()?.parse().ok()?;
                let path = it.next()?.trim();
                (!path.is_empty() && frac.is_finite()).then(|| (path.to_lowercase(), page, frac.clamp(0.0, 1.0)))
            })
            .take(MAX)
            .collect();
        Positions { entries }
    }

    pub fn text(&self) -> String {
        self.entries.iter().map(|(p, page, f)| format!("{page}\t{f:.4}\t{p}\n")).collect()
    }

    pub fn get(&self, path: &Path) -> Option<(u32, f32)> {
        let k = key(path);
        self.entries.iter().find(|e| e.0 == k).map(|e| (e.1, e.2))
    }

    pub fn set(&mut self, path: &Path, page: u32, frac: f32) {
        let k = key(path);
        self.entries.retain(|e| e.0 != k);
        self.entries.insert(0, (k, page, frac.clamp(0.0, 1.0)));
        self.entries.truncate(MAX);
    }

    pub fn load() -> Positions {
        file().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| Positions::parse(&t)).unwrap_or_default()
    }

    /// Writes the file, keeping entries another Skyleaf window saved meanwhile.
    pub fn save(&self) {
        let Some(f) = file() else { return };
        let mut merged = self.clone();
        for (k, page, frac) in Positions::load().entries.into_iter().rev() {
            if !merged.entries.iter().any(|e| e.0 == k) {
                merged.entries.push((k, page, frac));
            }
        }
        merged.entries.truncate(MAX);
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(f, merged.text());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_newest_first_and_ignores_case() {
        let mut p = Positions::default();
        p.set(Path::new(r"C:\Docs\A.pdf"), 3, 0.25);
        p.set(Path::new(r"C:\Docs\B.pdf"), 7, 0.5);
        p.set(Path::new(r"c:\docs\a.PDF"), 4, 0.75);
        assert_eq!(p.get(Path::new(r"C:\DOCS\A.pdf")), Some((4, 0.75)));
        assert_eq!(p.entries.len(), 2);
        assert_eq!(p.entries[0].0, r"c:\docs\a.pdf");
        assert_eq!(Positions::parse(&p.text()), p);
        let q = Positions::parse("x\ty\tz\n2\t9\tC:\\f.pdf\n\n");
        assert_eq!(q.get(Path::new(r"C:\f.pdf")), Some((2, 1.0)));
        assert_eq!(q.entries.len(), 1);
    }
}
