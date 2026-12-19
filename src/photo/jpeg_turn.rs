//! Save the displayed turn in JPEG metadata without decoding or recompressing
//! the scan data. The caller owns the new temporary file, WIC verification,
//! the source identity checks and the final replacement.
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, Write};

const EXIF: &[u8] = b"Exif\0\0";
const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const BAD: &str = "This JPEG is incomplete or unsupported.";
const META: &str = "This JPEG's metadata cannot be rotated safely.";

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

// Clockwise quarter-turn in display space. A horizontal mirror reverses
// the order of the camera-space turns for EXIF values 2, 4, 5 and 7.
fn rotated(mut tag: u16, turns: u8) -> io::Result<u16> {
    if !(1..=8).contains(&tag) {
        return Err(invalid(META));
    }
    for _ in 0..turns % 4 {
        tag = [6, 7, 8, 5, 2, 3, 4, 1][tag as usize - 1];
    }
    Ok(tag)
}

#[derive(Clone, Copy)]
struct Order {
    little: bool,
}

impl Order {
    fn bytes<const N: usize>(self, mut value: [u8; N]) -> [u8; N] {
        if self.little {
            value.reverse();
        }
        value
    }

    fn word(self, src: &[u8]) -> u16 {
        u16::from_be_bytes(self.bytes([src[0], src[1]]))
    }

    fn long(self, src: &[u8]) -> u32 {
        u32::from_be_bytes(self.bytes([src[0], src[1], src[2], src[3]]))
    }

    fn entry(self, orientation: u16) -> [u8; 12] {
        let mut entry = [0; 12];
        entry[..2].copy_from_slice(&self.bytes(0x0112u16.to_be_bytes()));
        entry[2..4].copy_from_slice(&self.bytes(3u16.to_be_bytes()));
        entry[4..8].copy_from_slice(&self.bytes(1u32.to_be_bytes()));
        entry[8..10].copy_from_slice(&self.bytes(orientation.to_be_bytes()));
        entry
    }
}

/// Change two inline bytes if possible. Otherwise append a new root directory
/// and repoint only the TIFF header. Old offsets, child directories, maker
/// notes and the thumbnail data remain at their original TIFF positions.
fn update_exif(payload: &mut Vec<u8>, turns: u8) -> io::Result<()> {
    let tiff = &mut payload[EXIF.len()..];
    let order = Order {
        little: match tiff.get(..4) {
            Some(b"II*\0") => true,
            Some(b"MM\0*") => false,
            _ => return Err(invalid(META)),
        },
    };
    let root = order.long(tiff.get(4..8).ok_or_else(|| invalid(META))?) as usize;
    if root < 8 || root > tiff.len() - 2 || !root.is_multiple_of(2) {
        return Err(invalid(META));
    }
    let count = order.word(&tiff[root..]);
    let start = root + 2;
    let end = start + 12 * count as usize;
    if end + 4 > tiff.len() {
        return Err(invalid(META));
    }
    // No directory or out-of-line value referenced here may overlap the
    // header or root that we edit, or become valid only after appending data.
    let outside = |at: usize, len: usize| {
        at >= 8 && at <= tiff.len() && len <= tiff.len() - at && (at + len <= root || at >= end + 4)
    };
    let child = |at| outside(at, 6) && outside(at, 6 + 12 * order.word(&tiff[at..]) as usize);
    let thumbnail = order.long(&tiff[end..]) as usize;
    if thumbnail != 0 && !child(thumbnail) {
        return Err(invalid(META));
    }
    let mut patch = None;
    let mut insert = end;
    for pos in (start..end).step_by(12) {
        let entry = &tiff[pos..pos + 12];
        let tag = order.word(entry);
        let kind = order.word(&entry[2..]);
        let n = order.long(&entry[4..]) as usize;
        let offset = order.long(&entry[8..]) as usize;
        let unit = match kind {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 | 13 => 4,
            5 | 10 | 12 => 8,
            _ => return Err(invalid(META)),
        };
        let len = n.checked_mul(unit).ok_or_else(|| invalid(META))?;
        if (len > 4 && !outside(offset, len))
            || (matches!(tag, 0x8769 | 0x8825 | 0xa005) && (kind != 4 || n != 1 || !child(offset)))
        {
            return Err(invalid(META));
        }
        if tag > 0x0112 {
            insert = insert.min(pos);
        }
        if tag != 0x0112 {
            continue;
        }
        if patch.is_some() || kind != 3 || n != 1 {
            return Err(invalid(META));
        }
        patch = Some((pos + 8, rotated(order.word(&entry[8..]), turns)?));
    }
    if let Some((pos, value)) = patch {
        tiff[pos..pos + 2].copy_from_slice(&order.bytes(value.to_be_bytes()));
        return Ok(());
    }
    if turns.is_multiple_of(4) {
        return Ok(());
    }
    let next = tiff.len().next_multiple_of(2);
    if EXIF.len() + next + (end - root) + 12 + 4 > u16::MAX as usize - 2 {
        return Err(invalid(META));
    }
    tiff[4..8].copy_from_slice(&order.bytes((next as u32).to_be_bytes()));
    payload.resize(EXIF.len() + next, 0);
    payload.extend(order.bytes((count + 1).to_be_bytes()));
    payload.extend_from_within(EXIF.len() + start..EXIF.len() + insert);
    payload.extend(order.entry(rotated(1, turns)?));
    payload.extend_from_within(EXIF.len() + insert..EXIF.len() + end + 4);
    Ok(())
}

struct Edit {
    at: u64,
    replace: u64,
    payload: Vec<u8>,
}

fn byte(reader: &mut impl Read) -> io::Result<u8> {
    let mut b = [0];
    reader.read_exact(&mut b)?;
    Ok(b[0])
}

/// Inspect marker boundaries through EOI, including progressive scans. Bound
/// reads by the initial file size and buffers by a 16-bit JPEG segment length.
/// WIC validates the compressed pixels separately.
fn inspect(input: impl BufRead, size: u64, turns: u8) -> io::Result<Edit> {
    let mut r = input.take(size);
    if byte(&mut r)? != 0xff || byte(&mut r)? != 0xd8 {
        return Err(invalid(BAD));
    }
    let mut insert = 2;
    let mut edit = None;
    let mut segment = Vec::new();
    let (mut frame, mut scans, mut entropy, mut data) = (false, false, false, false);
    loop {
        let boundary = size - r.limit();
        if entropy {
            data |= r.skip_until(0xff)? > 1;
        } else if byte(&mut r)? != 0xff {
            return Err(invalid(BAD));
        }
        let mut marker = byte(&mut r)?;
        while marker == 0xff {
            marker = byte(&mut r)?;
        }
        if entropy {
            match marker {
                0x00 => {
                    data = true;
                    continue;
                } // stuffed FF byte
                0xd0..=0xd7 => continue, // restart
                _ if !data => return Err(invalid(BAD)),
                _ => entropy = false,
            }
        }
        match marker {
            0xd9 if scans && r.limit() == 0 => break,
            0xc0..=0xc2 | 0xc4 | 0xda | 0xdb | 0xdd | 0xe0..=0xef | 0xfe => {}
            _ => return Err(invalid(BAD)),
        }
        let at = size - r.limit() - 2;
        let len = u16::from_be_bytes([byte(&mut r)?, byte(&mut r)?]);
        segment.resize(len.checked_sub(2).ok_or_else(|| invalid(BAD))? as usize, 0);
        r.read_exact(&mut segment)?;
        match marker {
            0xc0..=0xc2 => {
                if frame
                    || segment.len() < 9
                    || segment.len() != 6 + 3 * segment[5] as usize
                    || segment[1..3] == [0, 0]
                    || segment[3..5] == [0, 0]
                {
                    return Err(invalid(BAD));
                }
                frame = true;
            }
            0xda => {
                if !frame || segment.len() < 6 || segment.len() != 4 + 2 * segment[0] as usize {
                    return Err(invalid(BAD));
                }
                (scans, entropy, data) = (true, true, false);
            }
            0xe0 if boundary == insert => insert = size - r.limit(), // JFIF stays first
            0xe1 if segment.starts_with(EXIF) => {
                if scans || edit.is_some() {
                    return Err(invalid(META));
                }
                update_exif(&mut segment, turns)?;
                edit = Some(Edit {
                    at,
                    replace: u64::from(len) + 2,
                    payload: std::mem::take(&mut segment),
                });
            }
            0xe1 => {
                // Leave independent XMP untouched. Never introduce conflicting
                // orientation tags, edit XML in place or patch extended packets.
                let xml = segment
                    .strip_prefix(XMP)
                    .and_then(|s| std::str::from_utf8(s).ok())
                    .ok_or_else(|| invalid(META))?;
                if xml.contains('\0') || xml.contains("Orientation") || xml.contains("HasExtendedXMP") {
                    return Err(invalid(META));
                }
            }
            // Multi-picture offsets and signed JUMBF containers need their own writers.
            0xe2 if segment.starts_with(b"MPF\0") => return Err(invalid(META)),
            0xeb if segment.starts_with(b"JP") => return Err(invalid(META)),
            _ => {}
        }
    }
    if let Some(edit) = edit {
        return Ok(edit);
    }
    let mut payload = b"Exif\0\0II*\0\x08\0\0\0\x01\0".to_vec();
    payload.extend(Order { little: true }.entry(rotated(1, turns)?));
    payload.extend([0; 4]);
    Ok(Edit {
        at: insert,
        replace: 0,
        payload,
    })
}

fn copy_bytes(input: &mut impl Read, output: &mut impl Write, count: u64) -> io::Result<()> {
    if io::copy(&mut input.take(count), output)? != count {
        return Err(invalid(BAD));
    }
    Ok(())
}

fn apply(mut input: impl BufRead + Seek, output: &mut impl Write, size: u64, turns: u8) -> io::Result<()> {
    let edit = inspect(&mut input, size, turns)?;
    input.rewind()?;
    if turns.is_multiple_of(4) {
        return copy_bytes(&mut input, output, size);
    }
    copy_bytes(&mut input, output, edit.at)?;
    input.seek_relative(edit.replace as i64)?;
    let len = u16::try_from(edit.payload.len() + 2).map_err(|_| invalid(META))?;
    output.write_all(&[0xff, 0xe1])?;
    output.write_all(&len.to_be_bytes())?;
    output.write_all(&edit.payload)?;
    copy_bytes(&mut input, output, size - edit.at - edit.replace)
}

pub(super) fn write(source: &mut File, destination: &mut File, turns: u8) -> Result<(), String> {
    let save = || -> io::Result<()> {
        let size = source.metadata()?.len();
        if destination.metadata()?.len() != 0 || destination.stream_position()? != 0 {
            return Err(invalid("The temporary file is already in use."));
        }
        source.rewind()?;
        apply(BufReader::with_capacity(256 * 1024, source), destination, size, turns)
    };
    save().map_err(|e| match e.kind() {
        io::ErrorKind::UnexpectedEof => BAD.to_owned(),
        _ => e.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn segment(marker: u8, content: &[u8]) -> Vec<u8> {
        let mut segment = vec![0xff, marker];
        segment.extend(u16::try_from(content.len() + 2).unwrap().to_be_bytes());
        segment.extend(content);
        segment
    }

    // Exercise marker grammar independently of WIC decoding.
    fn jpeg(metadata: &[u8]) -> Vec<u8> {
        let mut bytes = b"\xff\xd8".to_vec();
        bytes.extend(segment(0xe0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0"));
        bytes.extend(metadata);
        bytes.extend(segment(0xfe, b"keep \xff\xe1 Exif\0\0 comment"));
        bytes.extend(segment(0xc0, &[8, 0, 2, 0, 3, 1, 1, 0x11, 0]));
        bytes.extend(segment(0xda, &[1, 1, 0, 0, 63, 0]));
        bytes.extend(b"\x12\xff\x00\xe1\xff\xd0\x23\xff\xff\xd9");
        bytes
    }

    fn change(src: &[u8], turns: u8) -> io::Result<Vec<u8>> {
        let mut dst = Vec::new();
        let result = apply(
            BufReader::with_capacity(3, Cursor::new(src)),
            &mut dst,
            src.len() as u64,
            turns,
        );
        if result.is_err() {
            assert!(dst.is_empty());
        }
        result.map(|()| dst)
    }

    fn exif(little: bool, tag: u8) -> Vec<u8> {
        let mut x = match little {
            true => b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec(),
            false => b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec(),
        };
        x.extend(if little { [tag, 0] } else { [0, tag] });
        x.extend([0x76, 0x54, 0, 0, 0, 0]); // preserve non-zero padding
        x
    }

    #[test]
    fn composes_all_camera_orientations_and_changes_only_the_original_value() {
        let expected = [
            [1, 2, 3, 4, 5, 6, 7, 8],
            [6, 7, 8, 5, 2, 3, 4, 1],
            [3, 4, 1, 2, 7, 8, 5, 6],
            [8, 5, 6, 7, 4, 1, 2, 3],
        ];
        for little in [true, false] {
            let photo = |tag| jpeg(&segment(0xe1, &exif(little, tag)));
            for tag in 1..=8 {
                for turns in 0..=4 {
                    let value = expected[turns as usize % 4][tag as usize - 1];
                    assert_eq!(change(&photo(tag), turns).unwrap(), photo(value));
                }
            }
        }
    }

    #[test]
    fn inserts_once_after_jfif_without_losing_xmp_icc_or_progressive_scans() {
        let mut metadata = segment(0xe1, &[XMP, b"<rdf:Description/>"].concat());
        metadata.extend(segment(0xe2, b"ICC_PROFILE\0\x01\x01abc"));
        let progressive = |m: &[u8]| {
            let mut bytes = jpeg(m);
            let i = bytes.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
            bytes[i + 1] = 0xc2;
            bytes.truncate(bytes.len() - 3);
            bytes.extend(segment(0xda, &[1, 1, 0, 1, 63, 0]));
            bytes.extend([0xff, 0, 0xff, 0xd9]);
            bytes
        };
        let src = progressive(&metadata);
        assert_eq!(change(&src, 0).unwrap(), src);
        let first = change(&src, 1).unwrap();
        let mut tag = exif(true, 6);
        tag[26..28].fill(0);
        let mut after = segment(0xe1, &tag);
        after.extend(&metadata);
        assert_eq!(first, progressive(&after));
        assert_eq!(change(&first, 1).unwrap(), change(&src, 2).unwrap());
        let no_jfif = [&src[..2], &src[20..]].concat();
        assert_eq!(change(&no_jfif, 1).unwrap(), [&first[..2], &first[20..]].concat());
        let padded = |s: &[u8]| [&s[..2], &[0xff], &s[2..]].concat();
        assert_eq!(change(&padded(&src), 1).unwrap(), padded(&first));
    }

    #[test]
    fn relocates_only_the_root_preserving_text_and_thumbnail_offsets() {
        // Big-endian IFD0, two entries, IFD1 at 38, text at 44, odd final length.
        let mut x = b"Exif\0\0MM\0*\0\0\0\x08\0\x02".to_vec();
        x.extend(b"\x01\x0e\0\x02\0\0\0\x05\0\0\0\x2c");
        x.extend(b"\x01\x3b\0\x02\0\0\0\x05\0\0\0\x31");
        x.extend(b"\0\0\0\x26\0\0\0\0\0\0Sail\0Snow\0abc");
        let src = jpeg(&segment(0xe1, &x));
        let mut want = x.clone();
        want[13] = 58;
        want.extend([0, 0, 3]);
        want.extend(&x[16..28]);
        want.extend(b"\x01\x12\0\x03\0\0\0\x01\0\x08\0\0");
        want.extend(&x[28..44]);
        let saved = change(&src, 3).unwrap();
        assert_eq!(saved, jpeg(&segment(0xe1, &want)));
        assert_eq!(change(&saved, 2).unwrap(), change(&src, 1).unwrap());
    }

    #[test]
    fn refuses_bad_exif_offsets_tags_types_duplicates_and_full_segments() {
        let reject = |x: &[u8]| assert!(change(&jpeg(&segment(0xe1, x)), 1).is_err());
        let x = exif(true, 1);
        for n in 0..x.len() {
            reject(&x[..n]);
        }
        for (at, byte) in [
            (6, 0),
            (8, 43),
            (10, 1),
            (13, 255),
            (14, 2),
            (18, 4),
            (20, 2),
            (24, 0),
            (24, 9),
            (28, 8),
            (28, 26),
            (31, 255),
        ] {
            let mut bad = x.clone();
            bad[at] = byte;
            reject(&bad);
        }
        let mut duplicate = x.clone();
        duplicate[14] = 2;
        duplicate.splice(16..16, x[16..28].iter().copied());
        reject(&duplicate);
        // Out-of-line string overlapping the orientation, or aimed past the segment.
        duplicate[16..28].copy_from_slice(b"\x0e\x01\x02\0\x05\0\0\0\x1e\0\0\0");
        reject(&duplicate);
        duplicate[24..28].fill(255);
        reject(&duplicate);
        duplicate[16..28].copy_from_slice(b"\x69\x87\x04\0\x01\0\0\0\x08\0\0\0");
        reject(&duplicate); // EXIF subdirectory points back to IFD0
        let mut full = x;
        full[16] = 0x13;
        full.resize(65533, 0);
        reject(&full);
    }

    #[test]
    fn rejects_ambiguous_metadata_truncated_scans_and_multi_image_files() {
        let app1 = segment(0xe1, &exif(false, 1));
        let src = jpeg(&app1);
        for n in 0..src.len() {
            assert!(change(&src[..n], 1).is_err());
        }
        for extra in [
            app1.clone(),
            segment(0xe1, &[XMP, b"tiff:Orientation=\"6\""].concat()),
            segment(0xe1, &[XMP, b"HasExtendedXMP"].concat()),
            segment(0xe1, b"unknown"),
            segment(0xe2, b"MPF\0"),
            segment(0xeb, b"JP"),
            vec![0xff, 0xe2, 0, 1],
            vec![0xff, 0xd9],
        ] {
            assert!(change(&jpeg(&[app1.as_slice(), &extra].concat()), 1).is_err());
        }
        assert!(change(&[src.as_slice(), b"trailing"].concat(), 1).is_err());
        let mut empty = src;
        empty.truncate(empty.len() - 10);
        empty.extend([0xff, 0xd9]);
        assert!(change(&empty, 1).is_err());
    }
}
