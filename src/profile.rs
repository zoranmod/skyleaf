//! Profile updates shared by independent Skyleaf windows. Keep the lock across
//! read, merge and replace. A failed read must never turn into an empty profile.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub fn path(name: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("Skyleaf").join(name))
}

pub fn update<T>(file: &Path, merge: impl FnOnce(&str) -> (String, T)) -> io::Result<T> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let lock = OpenOptions::new().read(true).write(true).create(true).truncate(false)
        .open(file.with_extension("lock"))?;
    lock.lock()?;
    let old = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let (new, result) = merge(&old);
    if new != old {
        replace(file, new.as_bytes())?;
    }
    Ok(result)
}

fn replace(file: &Path, bytes: &[u8]) -> io::Result<()> {
    for i in 0..32 {
        let tmp = file.with_extension(format!("txt.{}.{i}", std::process::id()));
        let mut out = match File::create_new(&tmp) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let written = out.write_all(bytes);
        drop(out);
        let result = written.and_then(|_| fs::rename(&tmp, file));
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        return result;
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_updates_keep_all_changes_and_leave_existing_files_alone() {
        let dir = std::env::temp_dir().join(format!("skyleaf-profile-{}-{}",
            std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir(&dir).unwrap();
        let f = dir.join("positions.txt");
        let other = f.with_extension(format!("txt.{}.0", std::process::id()));
        fs::write(&other, "other").unwrap();
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| update(&f, |old| (format!("{old}a"), ())).unwrap());
            }
        });
        assert_eq!(fs::read_to_string(&f).unwrap(), "aaaaaaaa");
        assert_eq!(fs::read_to_string(&other).unwrap(), "other");
        // An unreadable profile is never overwritten with defaults.
        fs::write(&f, [0xff]).unwrap();
        assert!(update(&f, |_| ("lost".into(), ())).is_err());
        assert_eq!(fs::read(&f).unwrap(), [0xff]);
        for p in [f.with_extension("lock"), f, other] { fs::remove_file(p).unwrap(); }
        fs::remove_dir(dir).unwrap();
    }
}
