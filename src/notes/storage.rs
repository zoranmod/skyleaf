//! Plain text only. The editor sees LF, the file keeps its encoding and line endings.
//! Reuse the document writer's guarded replacement and recovery for notes as well.

use crate::forms::{self, FileStamp, SaveError};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_READ};

pub(super) const MAX_BYTES: usize = 4 * 1024 * 1024;
const TOO_LARGE: &str = "Notes can open and save up to 4 MB of text.";
const UNSUPPORTED: &str = "Use a plain text file in UTF-8 or UTF-16 with a byte order mark.";
const CHANGED: &str = "The file changed on disk. Save your edits as a different file.";
const UTF8_BOM: &[u8] = b"\xef\xbb\xbf";

#[derive(Clone, Copy, PartialEq, Hash)]
enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

#[derive(Clone, Copy, PartialEq, Hash)]
enum Ending {
    Lf,
    Cr,
    CrLf,
}

pub(super) struct Document {
    pub(super) text: String,
    encoding: Encoding,
    endings: Vec<Ending>,
    source: Option<(PathBuf, FileStamp)>,
}

fn problem(err: SaveError) -> String {
    match err {
        SaveError::ReadOnly => "This file or folder is read-only. Choose a different location.".into(),
        SaveError::Locked => "The file is in use. Close it in the other app and try again.".into(),
        SaveError::Changed => CHANGED.into(),
        SaveError::Other(reason) => reason,
    }
}

fn io(err: std::io::Error) -> String {
    problem(forms::map_io(err))
}

fn plain(text: &str) -> bool {
    !text.bytes().any(|c| c < 32 && !matches!(c, b'\r' | b'\n' | b'\t'))
}

/// Text to search and list, whatever its encoding. Never written back.
pub(super) fn peek(bytes: &[u8]) -> String {
    let wide = |f: fn([u8; 2]) -> u16| {
        String::from_utf16_lossy(&bytes[2..].as_chunks::<2>().0.iter().map(|&c| f(c)).collect::<Vec<_>>())
    };
    match bytes {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
        _ => String::from_utf8_lossy(bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes)).into_owned(),
    }
}

impl Document {
    pub(super) fn saved(&self) -> Option<&(PathBuf, FileStamp)> {
        self.source.as_ref()
    }
    // The file identity alone cannot detect a same-length rewrite with its timestamp preserved.
    pub(super) fn revision(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        self.text.hash(&mut hash);
        self.encoding.hash(&mut hash);
        self.endings.hash(&mut hash);
        hash.finish()
    }
    pub(super) fn blank() -> Self {
        Self { text: String::new(), encoding: Encoding::Utf8, endings: Vec::new(), source: None }
    }

    pub(super) fn recovery(&self) -> Self {
        Self { text: String::new(), encoding: self.encoding, endings: self.endings.clone(), source: None }
    }

    fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_BYTES {
            return Err(TOO_LARGE.into());
        }
        let (raw, encoding) = if bytes.starts_with(b"\xff\xfe") || bytes.starts_with(b"\xfe\xff") {
            let (pairs, rest) = bytes[2..].as_chunks::<2>();
            if !rest.is_empty() {
                return Err(UNSUPPORTED.into());
            }
            let (encoding, decode): (_, fn([u8; 2]) -> u16) = if bytes[0] == 0xff {
                (Encoding::Utf16Le, u16::from_le_bytes)
            } else {
                (Encoding::Utf16Be, u16::from_be_bytes)
            };
            let text: Result<String, _> = char::decode_utf16(pairs.iter().copied().map(decode)).collect();
            (text.map_err(|_| UNSUPPORTED)?, encoding)
        } else {
            let (data, encoding) = match bytes.strip_prefix(UTF8_BOM) {
                Some(data) => (data, Encoding::Utf8Bom),
                None => (bytes, Encoding::Utf8),
            };
            (std::str::from_utf8(data).map_err(|_| UNSUPPORTED)?.to_owned(), encoding)
        };
        if !plain(&raw) {
            return Err(UNSUPPORTED.into());
        }

        let mut endings = Vec::new();
        let mut start = 0;
        let mut text = String::with_capacity(raw.len());
        for i in memchr::memchr2_iter(b'\r', b'\n', raw.as_bytes()) {
            if i < start {
                continue;
            } // already consumed the LF in CRLF
            text.push_str(&raw[start..i]);
            text.push('\n');
            start = i + 1;
            endings.push(if raw.as_bytes()[i] == b'\n' {
                Ending::Lf
            } else if raw.as_bytes().get(start) == Some(&b'\n') {
                start += 1;
                Ending::CrLf
            } else {
                Ending::Cr
            });
        }
        text.push_str(&raw[start..]);
        Ok(Self { text, encoding, endings, source: None })
    }

    pub(super) fn load(path: &Path) -> Result<Self, String> {
        let file = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0).open(path).map_err(io)?;
        let meta = file.metadata().map_err(io)?;
        if !meta.is_file() {
            return Err(UNSUPPORTED.into());
        }
        if meta.len() > MAX_BYTES as u64 {
            return Err(TOO_LARGE.into());
        }
        let stamp = forms::file_stamp(&file).ok_or("Could not identify this file.")?;
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes).map_err(io)?;
        let mut doc = Self::decode(&bytes)?;
        doc.source = Some((path.to_owned(), stamp));
        Ok(doc)
    }

    fn encode(&self, text: &str) -> Result<Vec<u8>, String> {
        // One UTF-16 code unit can take up to three UTF-8 bytes.
        if text.len() > MAX_BYTES * 3 / 2 {
            return Err(TOO_LARGE.into());
        }
        if !plain(text) || text.contains('\r') {
            return Err(UNSUPPORTED.into());
        }
        let default = self.endings.first().copied().unwrap_or(Ending::CrLf);
        let mut raw = String::with_capacity(text.len());
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                raw.push_str(match self.endings.get(i - 1).copied().unwrap_or(default) {
                    Ending::CrLf => "\r\n",
                    Ending::Cr => "\r",
                    Ending::Lf if raw.ends_with('\r') => "\r\n", // keep two breaks after deleting a line
                    Ending::Lf => "\n",
                });
            }
            raw.push_str(line);
        }
        let bytes = match self.encoding {
            Encoding::Utf8 if !raw.starts_with('\u{feff}') => raw.into_bytes(),
            Encoding::Utf8 | Encoding::Utf8Bom => [UTF8_BOM, raw.as_bytes()].concat(),
            Encoding::Utf16Le => std::iter::once(0xfeff).chain(raw.encode_utf16()).flat_map(u16::to_le_bytes).collect(),
            Encoding::Utf16Be => std::iter::once(0xfeff).chain(raw.encode_utf16()).flat_map(u16::to_be_bytes).collect(),
        };
        if bytes.len() > MAX_BYTES {
            return Err(TOO_LARGE.into());
        }
        Ok(bytes)
    }

    pub(super) fn save(&mut self, path: &Path, text: &str) -> Result<(), String> {
        let expected = self.source.as_ref().filter(|(p, _)| forms::same_path(p, path)).map(|(_, stamp)| *stamp);
        self.save_as(path, text, expected)
    }

    /// Export a snapshot. A later autosave still targets the notebook draft.
    pub(super) fn save_copy(&self, path: &Path, text: &str, expected: Option<FileStamp>) -> Result<(), String> {
        if let Some((source, stamp)) = &self.source
            && (forms::same_path(path, source) || expected.is_some_and(|id| id.same_file(*stamp)))
        {
            return Err("Choose a different file for the copy.".into());
        }
        self.recovery().save_as(path, text, expected)
    }

    /// 'expected' comes from the Save As dialog. None means never overwrite.
    pub(super) fn save_as(&mut self, path: &Path, text: &str, expected: Option<FileStamp>) -> Result<(), String> {
        if forms::destination_stamp(path).map_err(problem)? != expected {
            return Err(CHANGED.into());
        }
        if expected.is_some() {
            let meta = fs::symlink_metadata(path).map_err(io)?;
            if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
                return Err("Choose a regular file in a local folder.".into());
            }
            forms::check_writable(path).map_err(problem)?;
        }
        if let Some((opened, stamp)) = &self.source
            && (forms::same_path(path, opened) || expected.is_some_and(|id| id.same_file(*stamp)))
        {
            if expected != Some(*stamp) {
                return Err(CHANGED.into());
            }
            // A program can rewrite in place without advancing the timestamp.
            let disk = Self::load(path)?;
            if disk.text != self.text || disk.encoding != self.encoding || disk.endings != self.endings {
                return Err(CHANGED.into());
            }
        }
        let bytes = self.encode(text)?;
        let mut saved = Self::decode(&bytes)?;
        if saved.text != text {
            return Err(UNSUPPORTED.into());
        }
        let stamp = write_checked(path, &bytes, expected).map_err(problem)?;
        saved.source = Some((path.to_owned(), stamp));
        *self = saved;
        Ok(())
    }
}

fn write_checked(path: &Path, bytes: &[u8], expected: Option<FileStamp>) -> Result<FileStamp, SaveError> {
    let (mut file, tmp) = forms::create_temp(path)?;
    let created = forms::file_stamp(&file);
    let result = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    let stamp =
        forms::stamp(&tmp).filter(|now| created.is_some_and(|old| old.same_file(*now))).ok_or(SaveError::Changed)?;
    if let Err(err) = result {
        let _ = fs::remove_file(&tmp);
        return Err(forms::map_io(err));
    }
    forms::replace_checked(&tmp, path, expected, Some(stamp))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "skyleaf-notes-{}-{}",
                std::process::id(),
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn text_round_trips_bom_unicode_and_line_breaks() {
        for bom in [&[][..], UTF8_BOM, b"\xff\xfe", b"\xfe\xff"] {
            let raw = "Ćao\t🌙\r\nПрва\n第二\rthird";
            let mut input = bom.to_vec();
            match bom {
                b"\xff\xfe" => input.extend(raw.encode_utf16().flat_map(u16::to_le_bytes)),
                b"\xfe\xff" => input.extend(raw.encode_utf16().flat_map(u16::to_be_bytes)),
                _ => input.extend(raw.as_bytes()),
            }
            let doc = Document::decode(&input).unwrap();
            assert_eq!(doc.text, "Ćao\t🌙\nПрва\n第二\nthird");
            assert_eq!(doc.encode(&doc.text).unwrap(), input);
            let copy = doc.recovery();
            assert!(copy.source.is_none());
            assert_eq!(copy.encode(&doc.text).unwrap(), input);
            let edited = "Ćao\t🌙\nПрва\n第二\nthird\nmore";
            assert_eq!(Document::decode(&doc.encode(edited).unwrap()).unwrap().text, edited);
        }
        let doc = Document::decode(b"a\rb\nc").unwrap();
        assert_eq!(Document::decode(&doc.encode("a\n\nc").unwrap()).unwrap().text, "a\n\nc");
    }

    #[test]
    fn invalid_text_and_oversized_encoded_files_are_refused() {
        for bad in [&b"bin\0ary"[..], b"a\x01b", b"\xff\xfeA", b"\xff\xfe\x00\xd8", b"\xfe\xff\xdc\x00", b"\xffbroken"]
        {
            assert!(Document::decode(bad).is_err());
        }
        assert!(Document::decode(&vec![b'x'; MAX_BYTES + 1]).is_err());
        assert!(Document::blank().encode(&"\n".repeat(MAX_BYTES / 2 + 1)).is_err());
    }

    #[test]
    fn exporting_a_note_keeps_autosave_on_the_draft() {
        let folder = Folder::new();
        let draft = folder.0.join("draft.txt");
        let copy = folder.0.join("share.txt");
        let mut note = Document::blank();
        note.save(&draft, "Čaj").unwrap();
        assert!(note.save_copy(&draft, &note.text, forms::stamp(&draft)).is_err());
        note.save_copy(&copy, &note.text, None).unwrap();
        note.save(&draft, "Čaj i kafa").unwrap();
        assert_eq!(Document::load(&draft).unwrap().text, "Čaj i kafa");
        assert_eq!(Document::load(&copy).unwrap().text, "Čaj");
        assert!(note.save_copy(&copy, &note.text, None).is_err());
    }

    #[test]
    fn save_and_save_as_never_lose_other_windows_changes() {
        let folder = Folder::new();
        let path = folder.0.join("note.txt");
        let other = folder.0.join("copy.txt");
        let mut a = Document::blank();
        a.save(&path, "first\nline").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first\r\nline");
        let mut b = Document::load(&path).unwrap();
        a.save(&path, "again\nline").unwrap();
        assert!(b.save(&path, "stale").is_err());
        assert!(b.save_as(&path, "stale", forms::stamp(&path)).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"again\r\nline");
        assert_eq!(b.text, "first\nline");
        fs::write(&other, "keep").unwrap();
        assert!(b.save_as(&other, "stale", None).is_err());
        assert_eq!(fs::read(&other).unwrap(), b"keep");
        b.save_as(&other, "copy", forms::stamp(&other)).unwrap();
        b.save(&other, "edited").unwrap();
        assert_eq!(fs::read(&other).unwrap(), b"edited");
        fs::remove_file(&path).unwrap();
        assert!(a.save(&path, "missing").is_err());
        assert!(!path.exists());
    }

    #[test]
    fn read_only_file_and_changed_target_are_preserved() {
        let folder = Folder::new();
        let path = folder.0.join("readonly.txt");
        fs::write(&path, "original").unwrap();
        let mut doc = Document::load(&path).unwrap();
        let old = fs::metadata(&path).unwrap().permissions();
        let mut locked = old.clone();
        locked.set_readonly(true);
        fs::set_permissions(&path, locked).unwrap();
        let result = doc.save(&path, "bad");
        fs::set_permissions(&path, old).unwrap();
        assert!(result.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"original");
        let expected = forms::stamp(&path);
        fs::write(&path, "external!").unwrap();
        assert!(Document::blank().save_as(&path, "overwrite", expected).is_err());
        assert!(doc.save(&path, "overwrite").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"external!");
    }
}
