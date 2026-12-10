use std::time::SystemTime;
use super::*;

#[test]
fn an_open_photo_can_be_renamed_while_its_decoder_reads() {
    let where_ = std::env::temp_dir();
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let first = where_.join(format!("skyleaf-wic-share-{}-{stamp}.tif", std::process::id()));
    let moved = first.with_extension("moved");
    fs::write(&first, tiff(1)).unwrap();
    let wic = wic::Codec::new().unwrap();
    let frame = wic.open(&first).unwrap();
    fs::rename(&first, &moved).unwrap();
    let image = wic.decode(&frame, None, None, 0).unwrap();
    drop(frame);
    fs::remove_file(moved).unwrap();
    assert_eq!((image.width, image.height), (3, 2));
}

#[test]
fn explorer_names_sort_by_numeric_value() {
    let mut names = ["Frame20.JPG", "frame3.jpg", "Frame100.jpg", "Frame1.JPG", "frame12.jpg"];
    names.sort_by(|a, b| natural(&wide_name(Path::new(a)), &wide_name(Path::new(b))));
    assert_eq!(names, ["Frame1.JPG", "frame3.jpg", "frame12.jpg", "Frame20.JPG", "Frame100.jpg"]);
    assert!(is_photo(Path::new("𝓟hoto.HEIC")));
    assert!(!is_photo(Path::new("image.png.pdf")));
}

#[test]
fn mixed_print_selection_sorts_by_filename_and_keeps_ties_in_shell_order() {
    let paths = ["b/Photo 10.pdf", "z/Photo 2.png", "a/Photo 3.pdf", "a/Photo 2.png"].map(PathBuf::from);
    assert_eq!(sort_print_paths(paths.to_vec()), [paths[1].clone(), paths[3].clone(), paths[2].clone(), paths[0].clone()]);
}

fn tiff(tag: u16) -> Vec<u8> {
    let n = 10u16;
    let bits = 8 + 2 + u32::from(n) * 12 + 4;
    let pixels = bits + 6;
    let mut out = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
    out.extend(n.to_le_bytes());
    for (key, format, count, value) in [
        (256u16, 4u16, 1u32, 3u32),
        (257, 4, 1, 2),
        (258, 3, 3, bits),
        (259, 3, 1, 1),
        (262, 3, 1, 2),
        (273, 4, 1, pixels),
        (274, 3, 1, u32::from(tag)),
        (277, 3, 1, 3),
        (278, 4, 1, 2),
        (279, 4, 1, 18),
    ] {
        out.extend(key.to_le_bytes());
        out.extend(format.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(value.to_le_bytes());
    }
    out.extend(0u32.to_le_bytes());
    for _ in 0..3 {
        out.extend(8u16.to_le_bytes());
    }
    for v in 1..=6 {
        out.extend([v, 0, 0]);
    }
    out
}

#[test]
fn all_eight_exif_orientations_and_native_crops_match_wic() {
    let expected = [
        [1, 2, 3, 4, 5, 6],
        [3, 2, 1, 6, 5, 4],
        [6, 5, 4, 3, 2, 1],
        [4, 5, 6, 1, 2, 3],
        [1, 4, 2, 5, 3, 6],
        [4, 1, 5, 2, 6, 3],
        [6, 3, 5, 2, 4, 1],
        [3, 6, 2, 5, 1, 4],
    ];
    let wic = wic::Codec::new().unwrap();
    let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    for (i, colors) in expected.iter().enumerate() {
        let path = std::env::temp_dir().join(format!("skyleaf-wic-{}-{stamp}-{i}.tif", std::process::id()));
        fs::write(&path, tiff(i as u16 + 1)).unwrap();
        let frame = wic.open(&path).unwrap();
        let shown = wic.decode(&frame, None, None, 0).unwrap();
        // (the whole photo for the GPU is the stored picture turned here, not by WIC)
        let whole = wic.native(&frame, || true).unwrap().oriented(frame.orientation, || true).unwrap();
        let region = Region { x: 1, y: 0, width: 1, height: 2 };
        let direct = wic.decode(&frame, Some(region), None, 0).unwrap();
        drop(frame);
        fs::remove_file(&path).unwrap();
        assert_eq!(shown.bytes.chunks_exact(4).map(|b| b[2]).collect::<Vec<_>>(), colors, "orientation {}", i + 1);
        assert_eq!((whole.width, whole.height, &whole.bytes), (shown.width, shown.height, &shown.bytes), "whole for orientation {}", i + 1);
        let crop: Vec<u8> = (0..2).flat_map(|y| shown.bytes[(y * shown.width as usize + 1) * 4..][..4].to_vec()).collect();
        assert_eq!(crop, direct.bytes, "crop for orientation {}", i + 1);
        assert_eq!(shown.width, if i < 4 { 3 } else { 2 });
    }
}
