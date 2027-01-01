//! Read just the deterministic ZIP profile written by tools/package.py.
//! No directory names are taken from the archive. Validate all names and
//! bounds before creating anything, then stream into new files in staging.
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use flate2::{Decompress, FlushDecompress, Status};

use super::{MAX_ZIP, PACKAGE};

const MAX_FILES: usize = 256;
const MAX_FILE: usize = 64 << 20;
const MAX_TOTAL: usize = 128 << 20;
const INVALID: &str = "The update package is invalid or incomplete. Nothing was installed.";
const LARGE: &str = "The unpacked update would be larger than expected.";

struct Entry<'a> {
    name: &'a str,
    data: &'a [u8],
    size: usize,
    crc: u32,
}

// These offsets are constants into previously checked fixed-length headers.
fn short(header: &[u8], at: usize) -> usize {
    u16::from_le_bytes([header[at], header[at + 1]]) as usize
}

fn long(header: &[u8], at: usize) -> usize {
    u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]]) as usize
}

fn take<'a>(cursor: &mut &'a [u8], n: usize) -> Result<&'a [u8], &'static str> {
    let (head, rest) = cursor.split_at_checked(n).ok_or(INVALID)?;
    *cursor = rest;
    Ok(head)
}

/// Only PDFium's additional license names vary between releases. Allow
/// simple ASCII leaf names and avoid Windows device names and aliases.
fn allowed(name: &str) -> bool {
    if PACKAGE.lines().any(|known| known == name) {
        return true;
    }
    let Some(leaf) = name.strip_prefix("licenses/pdfium/") else {
        return false;
    };
    if !matches!(leaf.rsplit_once('.'), Some((_, "txt" | "md" | "ijg")))
        || !leaf.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        || !leaf.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-+.".contains(&c))
    {
        return false;
    }
    let base = leaf.split('.').next().unwrap_or_default().to_ascii_lowercase();
    !matches!(base.as_str(), "con" | "prn" | "aux" | "nul")
        && !matches!(base.as_bytes(), [b'c', b'o', b'm', b'0'..=b'9'] | [b'l', b'p', b't', b'0'..=b'9'])
}

fn inventory(zip: &[u8]) -> Result<Vec<Entry<'_>>, &'static str> {
    if zip.len() > MAX_ZIP {
        return Err(LARGE);
    }
    let (content, end) = zip.split_last_chunk::<22>().ok_or(INVALID)?;
    let count = short(end, 10);
    // Single disk, ordinary 32-bit offsets, no archive comment.
    if &end[..8] != b"PK\x05\x06\0\0\0\0"
        || short(end, 8) != count
        || short(end, 20) != 0
        || !(1..=MAX_FILES).contains(&count)
    {
        return Err(INVALID);
    }
    let (mut body, mut directory) = content.split_at_checked(long(end, 16)).ok_or(INVALID)?;
    if directory.len() != long(end, 12) {
        return Err(INVALID);
    }
    let body_len = body.len();
    let mut entries = Vec::<Entry>::with_capacity(count);
    let mut remaining = MAX_TOTAL;
    for _ in 0..count {
        let header = take(&mut directory, 46)?;
        let len = short(header, 28);
        // DOS regular archive files, unencrypted DEFLATE, no extra fields,
        // data descriptors, links, permissions, disk numbers or comments.
        if &header[..4] != b"PK\x01\x02"
            || short(header, 4) != 20
            || short(header, 6) != 20
            || short(header, 8) != 0
            || short(header, 10) != 8
            || !(1..=192).contains(&len)
            || header[30..38] != [0; 8]
            || long(header, 38) != 0x20
            || long(header, 42) != body_len - body.len()
        {
            return Err(INVALID);
        }
        let raw = take(&mut directory, len)?;
        let name = std::str::from_utf8(raw).ok().and_then(|s| s.strip_prefix("Skyleaf/")).ok_or(INVALID)?;
        if !allowed(name) || entries.iter().any(|e| e.name.eq_ignore_ascii_case(name)) {
            return Err(INVALID);
        }
        let size = long(header, 24);
        if size == 0 || size > MAX_FILE || size > remaining {
            return Err(LARGE);
        }
        remaining -= size;
        let local = take(&mut body, 30)?;
        if &local[..4] != b"PK\x03\x04" || local[4..] != header[6..32] || take(&mut body, len)? != raw {
            return Err(INVALID);
        }
        let data = take(&mut body, long(header, 20))?;
        entries.push(Entry { name, data, size, crc: long(header, 16) as u32 });
    }
    if !body.is_empty()
        || !directory.is_empty()
        || PACKAGE.lines().any(|required| !entries.iter().any(|e| e.name == required))
    {
        return Err(INVALID);
    }
    Ok(entries)
}

fn io_error(err: std::io::Error) -> String {
    format!("Couldn't unpack the update ({err})")
}

fn inflate(entry: &Entry, mut out: impl Write, buffer: &mut [u8]) -> Result<(), String> {
    let mut crc = crc32fast::Hasher::new();
    let mut stream = Decompress::new(false);
    loop {
        let used = stream.total_in() as usize;
        let written = stream.total_out() as usize;
        let status = stream.decompress(&entry.data[used..], buffer, FlushDecompress::None).map_err(|_| INVALID)?;
        let end = stream.total_out() as usize;
        if end > entry.size {
            return Err(LARGE.into());
        }
        let chunk = &buffer[..end - written];
        crc.update(chunk);
        out.write_all(chunk).map_err(io_error)?;
        if status == Status::StreamEnd {
            if stream.total_in() as usize != entry.data.len() || end != entry.size || crc.finalize() != entry.crc {
                return Err(INVALID.into());
            }
            return Ok(());
        }
        if used == stream.total_in() as usize && written == end {
            return Err(INVALID.into());
        }
    }
}

pub(super) fn unpack(zip: &[u8], stage: &Path) -> Result<(), String> {
    let entries = inventory(zip)?;
    let root = stage.join("Skyleaf");
    // All directories and files must be fresh. The Download guard cleans
    // the whole stage if any member fails validation or a write fails.
    fs::create_dir(&root).map_err(io_error)?;
    for folder in ["licenses", "licenses/pdfium", "tools"] {
        fs::create_dir(root.join(folder)).map_err(io_error)?;
    }
    let mut buffer = vec![0; 64 * 1024];
    for entry in entries {
        let file = File::create_new(root.join(entry.name)).map_err(io_error)?;
        inflate(&entry, file, &mut buffer)?;
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn names_are_fixed_assets_or_plain_pdfium_notices() {
        assert!(PACKAGE.lines().all(allowed));
        assert!(allowed("licenses/pdfium/dragonbox-Apache2-LLVM.txt"));
        for name in [
            "",
            "other.exe",
            "licenses/pdfium.txt",
            "licenses/pdfium/NUL.txt",
            "licenses/pdfium/new/license.md",
            "licenses/pdfium/folder\\license.txt",
            "licenses/pdfium/notes.txt:copy.txt",
        ] {
            assert!(!allowed(name));
        }
    }

    #[test]
    fn streams_exact_content_with_a_checked_size_and_crc() {
        use flate2::{Compression, write::DeflateEncoder};
        let data = b"Skyleaf note\n".repeat(10_000);
        let mut encoded = DeflateEncoder::new(Vec::new(), Compression::default());
        encoded.write_all(&data).unwrap();
        let bytes = encoded.finish().unwrap();
        let mut entry = Entry { name: "README.txt", data: &bytes, size: data.len(), crc: crc32fast::hash(&data) };
        let mut buffer = [0; 1024];
        let mut out = Vec::new();
        inflate(&entry, &mut out, &mut buffer).unwrap();
        assert_eq!(out, data);
        entry.size -= 1;
        out.clear();
        assert!(inflate(&entry, &mut out, &mut buffer).is_err());
        assert!(out.len() <= entry.size);
        entry.size += 1;
        entry.crc ^= 1;
        assert!(inflate(&entry, std::io::sink(), &mut buffer).is_err());
        entry.crc ^= 1;
        entry.data = &bytes[..bytes.len() - 1];
        assert!(inflate(&entry, std::io::sink(), &mut buffer).is_err());
    }

    #[test]
    fn verify_local_release_if_provided() {
        let Some(path) = std::env::var_os("SKYLEAF_TEST_RELEASE_ZIP") else {
            return;
        };
        verify_contents(&fs::read(path).unwrap());
    }

    pub(in crate::update) fn verify_contents(zip: &[u8]) {
        let entries = inventory(zip).unwrap();
        let stage = std::env::temp_dir().join(format!(
            "skyleaf-package-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir(&stage).unwrap();
        let result = unpack(zip, &stage);
        let root = stage.join("Skyleaf");
        let verified = result.is_ok()
            && super::super::validate_package(&root).is_ok()
            && entries.iter().all(|e| {
                fs::read(root.join(e.name)).is_ok_and(|bytes| bytes.len() == e.size && crc32fast::hash(&bytes) == e.crc)
            });
        fs::remove_dir_all(&stage).unwrap();
        assert!(verified, "release extraction: {result:?}");
    }
}
