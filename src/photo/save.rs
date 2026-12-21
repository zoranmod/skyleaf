//! A rotation is a view preference until the reader explicitly asks to save.
//! Work from the *opened version* of the photo, never a GPU preview. Validate
//! the result with the same Windows decoder used to display it before replacing.
use super::{jpeg_turn, png_turn, whole_fits, wic};
use crate::forms::{self, FileStamp, SaveError, SaveTarget, file_stamp, map_io};
use std::fs::{File, OpenOptions};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ};

fn png(path: &Path) -> bool {
    path.extension().is_some_and(|s| s.eq_ignore_ascii_case("png"))
}

pub(crate) fn can_save_rotation(path: &Path) -> bool {
    png(path) || super::stream::is_jpeg(path)
}

fn problem(text: &str) -> SaveError {
    SaveError::Other(text.into())
}

/// Export is explicitly a new, flat 8-bit rendering of the displayed frame.
/// It is also the way to share with programs that ignore JPEG orientation.
fn export(codec: &wic::Codec, frame: &wic::Frame, turns: u8, dest: &mut File) -> Result<(), SaveError> {
    use std::io::{BufWriter, Write};
    if !whole_fits(frame.raw_size) {
        return Err(problem("This image is too large to export at full resolution."));
    }
    let mut pixels = codec
        .native(frame, turns, || true)
        .map_err(|_| problem("Couldn’t read all the pixels."))?;
    for pixel in pixels.bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2); // WIC straight BGRA to PNG straight RGBA.
    }
    let mut out = BufWriter::new(dest);
    png_turn::encode(
        &pixels.bytes,
        (pixels.width, pixels.height),
        image::ColorType::Rgba8,
        &mut out,
        (&[], &[]),
        false,
    )
    .map_err(SaveError::Other)?;
    out.flush().map_err(map_io)
}

fn check_target(path: &Path, expected: Option<FileStamp>) -> Result<(), SaveError> {
    if forms::destination_stamp(path)? != expected {
        return Err(SaveError::Changed);
    }
    if expected.is_some() {
        let meta = std::fs::symlink_metadata(path).map_err(map_io)?;
        if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return Err(problem("Choose a regular file or export a new PNG copy."));
        }
        forms::check_writable(path)?;
    }
    Ok(())
}

pub(crate) fn save_photo(
    path: &Path,
    opened: Option<FileStamp>,
    turns: u8,
    target: &SaveTarget,
) -> Result<FileStamp, SaveError> {
    let opened = opened.ok_or(SaveError::Changed)?;
    let dest = target.path(path);
    let copy = matches!(target, SaveTarget::Chosen { .. });
    let expected = match target {
        SaveTarget::Current => {
            if !can_save_rotation(path) || !(1..=3).contains(&turns) {
                return Err(problem("Choose Export PNG copy to save this view."));
            }
            Some(opened)
        }
        SaveTarget::Chosen { expected, .. } => {
            if !png(dest) || forms::same_path(path, dest) || *expected == Some(opened) {
                return Err(problem("Choose a different file with the .png extension."));
            }
            *expected
        }
    };
    check_target(dest, expected)?;
    // Prevent concurrent edits while the codec reads. Replacement by a
    // different file at this path is still possible, so compare both below.
    let mut input = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0)
        .open(path)
        .map_err(map_io)?;
    if file_stamp(&input) != Some(opened) {
        return Err(SaveError::Changed);
    }
    let codec = wic::Codec::new().map_err(|e| problem(&wic::message(path, e)))?;
    let frame = codec.open(path).map_err(|e| problem(&wic::message(path, e)))?;
    if file_stamp(&frame.file) != Some(opened) {
        return Err(SaveError::Changed);
    }
    let orientation = frame.orientation.turn(turns);
    let (raw, wanted) = if copy || png(path) {
        (orientation.size(frame.raw_size), wic::Orientation::exif(1))
    } else {
        (frame.raw_size, orientation)
    };
    let (mut out, tmp) = forms::create_temp(dest)?;
    let created = file_stamp(&out);
    let prepared = (|| {
        let created = created.ok_or(SaveError::Changed)?;
        if copy {
            export(&codec, &frame, turns, &mut out)?;
        } else {
            let write = if png(path) { png_turn::write } else { jpeg_turn::write };
            write(&mut input, &mut out, turns).map_err(SaveError::Other)?;
        }
        out.sync_all().map_err(map_io)?;
        drop(out);
        // Use the final extension for WIC's PNG orientation fallback. A
        // square photo or a mirror can have the right size but the wrong turn.
        let temp = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&tmp)
            .map_err(map_io)?;
        let written = file_stamp(&temp).ok_or(SaveError::Changed)?;
        if !written.same_file(created) {
            return Err(SaveError::Changed);
        }
        let check = codec
            .open_file(dest, temp)
            .map_err(|_| problem("Windows could not read the saved image."))?;
        if check.raw_size != raw || check.orientation != wanted {
            return Err(problem("Windows could not confirm the saved orientation."));
        }
        if file_stamp(&input) != Some(opened) || forms::stamp(path) != Some(opened) {
            return Err(SaveError::Changed);
        }
        Ok(written)
    })();
    drop(frame);
    drop(input);
    let verified = prepared.inspect_err(|_| {
        if created
            .zip(forms::stamp(&tmp))
            .is_some_and(|(ours, now)| ours.same_file(now))
        {
            let _ = std::fs::remove_file(&tmp);
        }
    })?;
    // After this point replace_checked owns cleanup, including recovery if
    // Windows reports a partial replacement or a competing writer won.
    forms::replace_checked(&tmp, dest, expected, Some(verified))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forms::stamp;
    use crate::photo::decode_shown;
    use image::{ExtendedColorType, ImageEncoder};
    use std::{fs, path::PathBuf, time::SystemTime};

    fn folder() -> PathBuf {
        let n = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("skyleaf-save-photo-{}-{n}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    fn sample_png(path: &Path) {
        let pixels = (0u8..60).map(|i| i.wrapping_mul(17)).collect::<Vec<_>>();
        image::codecs::png::PngEncoder::new(File::create(path).unwrap())
            .write_image(&pixels, 5, 3, ExtendedColorType::Rgba8)
            .unwrap();
    }

    #[test]
    fn saved_jpeg_has_the_same_pixels_as_wic_preview_for_every_camera_orientation() {
        let dir = folder();
        let path = dir.join("Žuta slika.JpG");
        let pixels: Vec<_> = (0u8..135).map(|i| i.wrapping_mul(37)).collect();
        let mut original = vec![];
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut original, 96)
            .encode(&pixels, 9, 5, ExtendedColorType::Rgb8)
            .unwrap();
        for tag in 0..=8 {
            let mut data = original.clone();
            if tag != 0 {
                let mut exif =
                    b"\xff\xe1\0\x22Exif\0\0II\x2a\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0"
                        .to_vec();
                exif[28] = tag;
                data.splice(2..2, exif);
            }
            fs::write(&path, &data).unwrap();
            let old = stamp(&path);
            let expected = decode_shown(&path, 1, old).unwrap();
            let new = save_photo(&path, old, 1, &SaveTarget::Current).unwrap();
            assert_eq!(stamp(&path), Some(new), "tag {tag}");
            assert_eq!(decode_shown(&path, 0, Some(new)).unwrap(), expected, "tag {tag}");
            assert_ne!(old, Some(new));
            assert_eq!(save_photo(&path, old, 1, &SaveTarget::Current), Err(SaveError::Changed));
        }
        fs::remove_file(&path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    /// `SKYLEAF_JPEGS` lists photos, one a line: copies of a few are turned, saved and compared
    /// with what was shown. The originals are only read.
    #[test]
    #[ignore]
    fn copies_of_real_photos_save_as_shown() {
        let list = fs::read_to_string(std::env::var("SKYLEAF_JPEGS").unwrap()).unwrap();
        let dir = folder();
        let path = dir.join("Copy.jpg");
        let paths: Vec<_> = list.lines().collect();
        let (mut saved, mut refused) = (0, 0);
        for source in paths.iter().step_by((paths.len() / 24).max(1)) {
            fs::write(&path, fs::read(source).unwrap()).unwrap();
            let old = stamp(&path);
            let shown = decode_shown(&path, 1, old).unwrap();
            match save_photo(&path, old, 1, &SaveTarget::Current) {
                Ok(new) => {
                    assert!(decode_shown(&path, 0, Some(new)).unwrap() == shown);
                    saved += 1;
                }
                Err(_) => refused += 1,
            }
        }
        fs::remove_file(&path).unwrap();
        fs::remove_dir(dir).unwrap();
        println!("saved as shown: {saved}, refused: {refused}");
    }

    #[test]
    fn png_export_and_save_use_native_samples_and_do_not_overwrite_stale_targets() {
        let dir = folder();
        let path = dir.join("Sample.png");
        let copy = dir.join("Copy.png");
        // Use a different spelling of the same existing file. This also
        // works on file systems which cannot create hard links.
        let alias = dir.join(r"nested\..\Sample.png");
        sample_png(&path);
        let old = stamp(&path);
        let pixels = decode_shown(&path, 3, old).unwrap();
        let export = SaveTarget::Chosen {
            path: copy.clone(),
            expected: None,
        };
        let new = save_photo(&path, old, 3, &export).unwrap();
        assert_eq!(decode_shown(&copy, 0, Some(new)).unwrap(), pixels);
        assert_eq!(old, stamp(&path));
        assert_eq!(save_photo(&path, old, 2, &export), Err(SaveError::Changed));
        assert_eq!(stamp(&copy), Some(new));
        let overwrite = SaveTarget::Chosen {
            path: copy.clone(),
            expected: Some(new),
        };
        fs::write(&copy, b"newer file").unwrap();
        assert_eq!(save_photo(&path, old, 3, &overwrite), Err(SaveError::Changed));
        assert_eq!(fs::read(&copy).unwrap(), b"newer file");
        fs::create_dir(dir.join("nested")).unwrap();
        assert_eq!(stamp(&alias), old);
        assert!(!forms::same_path(&path, &alias));
        for target in [&path, &alias] {
            let choose = SaveTarget::Chosen {
                path: target.clone(),
                expected: old,
            };
            assert!(save_photo(&path, old, 1, &choose).is_err());
        }
        fs::remove_dir(dir.join("nested")).unwrap();
        assert_eq!(
            save_photo(&path, None, 3, &SaveTarget::Current),
            Err(SaveError::Changed)
        );
        assert!(save_photo(&path, old, 0, &SaveTarget::Current).is_err());
        assert_eq!(old, stamp(&path));
        let saved = save_photo(&path, old, 3, &SaveTarget::Current).unwrap();
        assert_eq!(decode_shown(&path, 0, Some(saved)).unwrap(), pixels);
        fs::remove_file(path).unwrap();
        fs::remove_file(copy).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn replaced_temporary_image_cannot_be_installed_or_discarded() {
        let dir = folder();
        let path = dir.join("Original.png");
        let tmp = dir.join("Prepared.tmp");
        sample_png(&path);
        sample_png(&tmp);
        let seen = stamp(&path);
        let validated = stamp(&tmp);
        let moved = dir.join("Moved.tmp");
        fs::rename(&tmp, &moved).unwrap();
        sample_png(&tmp);
        assert_eq!(
            forms::replace_checked(&tmp, &path, seen, validated),
            Err(SaveError::Changed)
        );
        assert_eq!(seen, stamp(&path));
        for p in [&tmp, &moved, &path] {
            fs::remove_file(p).unwrap();
        }
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn a_read_only_original_can_still_be_exported_but_never_replaced() {
        let dir = folder();
        let path = dir.join("Read only.png");
        let copy = dir.join("Rotated.png");
        sample_png(&path);
        let before = fs::read(&path).unwrap();
        let writable = fs::metadata(&path).unwrap().permissions();
        let mut locked = writable.clone();
        locked.set_readonly(true);
        fs::set_permissions(&path, locked).unwrap();
        let old = stamp(&path);
        let initial = save_photo(&path, old, 1, &SaveTarget::Current);
        let export = SaveTarget::Chosen {
            path: copy.clone(),
            expected: None,
        };
        let saved = save_photo(&path, old, 1, &export);
        fs::set_permissions(&path, writable).unwrap();
        assert_eq!(initial, Err(SaveError::ReadOnly));
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(
            decode_shown(&copy, 0, Some(saved.unwrap())).unwrap(),
            decode_shown(&path, 1, old).unwrap()
        );
        fs::remove_file(copy).unwrap();
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn renamed_png_cannot_be_saved_as_jpeg_and_leaves_no_partial_output() {
        let dir = folder();
        let path = dir.join("Wrong.jpg");
        sample_png(&path);
        let old = stamp(&path);
        let bytes = fs::read(&path).unwrap();
        assert!(save_photo(&path, old, 1, &SaveTarget::Current).is_err());
        assert_eq!(stamp(&path), old);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        fs::remove_file(&path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
