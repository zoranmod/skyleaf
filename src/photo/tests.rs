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
fn printing_bands_share_the_displayed_file_and_reject_a_replacement() {
    let unique = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
    let path = std::env::temp_dir().join(format!("skyleaf-print-{}-{unique}.tif", std::process::id()));
    let moved = path.with_extension("moved");
    fs::write(&path, tiff(1)).unwrap();
    let expected = stamp(&path).unwrap();
    let image = PrintImage::open(&path, expected).unwrap();
    let row = Region { x: 0, y: 0, width: 3, height: 1 };
    let mut pixels = image.region(0, row, (3, 1)).unwrap().2;
    fs::rename(&path, &moved).unwrap();
    fs::write(&path, tiff(2)).unwrap();
    let second = image.region(0, Region { y: 1, ..row }, (3, 1)).unwrap();
    pixels.extend(second.2);
    assert_eq!(pixels, decode_shown(&moved, 0, Some(expected)).unwrap().2);
    assert!(PrintImage::open(&path, expected).is_err());
    assert!(crate::print::batch::inspect(None, None, vec![path.clone()], 0, Some(expected)).is_err());
    drop(image);
    fs::remove_file(path).unwrap();
    fs::remove_file(moved).unwrap();
}

#[test]
fn navigation_reuses_order_and_activation_refreshes_it() {
    let dir = std::env::temp_dir().join(format!("skyleaf-folder-{}-{}", std::process::id(),
        SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos()));
    fs::create_dir(&dir).unwrap();
    let paths = ["photo 1.jpg", "photo 2.jpg", "photo 10.jpg"].map(|name| dir.join(name));
    for p in &paths { fs::write(p, []).unwrap(); }
    let mut cached = None;
    let (list, i) = folder(&paths[0], &mut cached, false);
    assert_eq!(i, 0);
    assert_eq!(&**list, &paths);
    let (next, i) = folder(&paths[1], &mut cached, false);
    assert_eq!(i, 1);
    assert!(Arc::ptr_eq(&list, &next));
    fs::remove_file(&paths[2]).unwrap();
    let (fresh, _) = folder(&paths[0], &mut cached, true);
    assert_eq!(fresh.len(), 2);
    assert!(!Arc::ptr_eq(&list, &fresh));
    drop(fresh);
    assert!(cached.unwrap().paths.upgrade().is_none());
    for p in &paths[..2] { fs::remove_file(p).unwrap(); }
    fs::remove_dir(dir).unwrap();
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

/// Windows orders "2²" and "10" in a circle. The standard sort may panic on that.
#[test]
fn names_that_windows_orders_in_a_circle_are_only_sorted() {
    let mut paths: Vec<_> = (1..=40).map(|i| PathBuf::from(format!("x{i}.png"))).collect();
    paths.extend(["x².png", "x2².png", "x①.png", "x½.png"].map(PathBuf::from));
    let mut seed = 11u64;
    for _ in 0..400 {
        for i in (1..paths.len()).rev() {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            paths.swap(i, (seed >> 33) as usize % (i + 1));
        }
        let mut sorted = sort_print_paths(paths.clone());
        assert_eq!(sorted.len(), paths.len());
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), paths.len());
    }
}

fn tiff(tag: u16) -> Vec<u8> {
    tiff_size(tag, 3, 2)
}

fn tiff_size(tag: u16, width: u32, height: u32) -> Vec<u8> {
    let n = 10u16;
    let bits = 8 + 2 + u32::from(n) * 12 + 4;
    let pixels = bits + 6;
    let mut out = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
    out.extend(n.to_le_bytes());
    for (key, format, count, value) in [
        (256u16, 4u16, 1u32, width),
        (257, 4, 1, height),
        (258, 3, 3, bits),
        (259, 3, 1, 1),
        (262, 3, 1, 2),
        (273, 4, 1, pixels),
        (274, 3, 1, u32::from(tag)),
        (277, 3, 1, 3),
        (278, 4, 1, height),
        (279, 4, 1, 3 * width * height),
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
    for v in 1..=width * height {
        out.extend([v as u8, (v >> 8) as u8, (v >> 16) as u8]);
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
        let whole = wic.native(&frame, 0, || true).unwrap();
        for turns in 1..=3 {
            let rotated = wic.decode(&frame, None, None, turns).unwrap();
            let copied = wic.native(&frame, turns, || true).unwrap();
            assert_eq!((copied.width, copied.height, copied.bytes), (rotated.width, rotated.height, rotated.bytes));
        }
        let region = Region { x: 1, y: 0, width: 1, height: 2 };
        let direct = wic.decode(&frame, Some(region), None, 0).unwrap();
        drop(frame);
        fs::remove_file(&path).unwrap();
        assert_eq!(shown.bytes.as_chunks::<4>().0.iter().map(|b| b[2]).collect::<Vec<_>>(), colors, "orientation {}", i + 1);
        assert_eq!((whole.width, whole.height, &whole.bytes), (shown.width, shown.height, &shown.bytes), "whole for orientation {}", i + 1);
        let crop: Vec<u8> = (0..2).flat_map(|y| shown.bytes[(y * shown.width as usize + 1) * 4..][..4].to_vec()).collect();
        assert_eq!(crop, direct.bytes, "crop for orientation {}", i + 1);
        assert_eq!(shown.width, if i < 4 { 3 } else { 2 });
    }
}

#[test]
fn native_orientation_matches_wic_across_partial_bands_and_can_be_cancelled() {
    let codec = wic::Codec::new().unwrap();
    for (w, h) in [(1, 513), (521, 1), (525, 539), (2061, 275)] {
        for tag in 1..=8 {
            let frame = codec.open_bytes(&tiff_size(tag, w, h)).unwrap();
            let shown = codec.decode(&frame, None, None, 0).unwrap();
            let full = codec.native(&frame, 0, || true).unwrap();
            assert_eq!((full.width, full.height), (shown.width, shown.height));
            assert!(full.bytes == shown.bytes, "{w}x{h} EXIF {tag}");
            if h > 256 {
                let checks = std::cell::Cell::new(0);
                let result = codec.native(&frame, 0, || {
                    checks.set(checks.get() + 1);
                    checks.get() <= 2
                });
                assert!(result.is_err());
                assert_eq!(checks.get(), 3);
            }
        }
    }
}

/// Whole-image readiness, separate from the screen preview shown during startup.
#[test]
#[ignore = "set SKYLEAF_BENCH_PHOTO to a disposable image"]
fn native_decode_speed() {
    let path = PathBuf::from(std::env::var_os("SKYLEAF_BENCH_PHOTO").expect("SKYLEAF_BENCH_PHOTO"));
    let codec = wic::Codec::new().unwrap();
    let started = std::time::Instant::now();
    let (frame, buffered) = stream::open_noting(&codec, &path, std::fs::File::open(&path).unwrap()).unwrap();
    let interleaved = frame.interleaved_jpeg();
    assert!(whole_fits(frame.size()));
    let pixels = codec.native(&frame, 0, || true).unwrap();
    let elapsed = started.elapsed().as_secs_f64() * 1000.;
    assert_eq!((pixels.width, pixels.height), frame.size());
    println!("{}x{} {:.2} ms {:?}", pixels.width, pixels.height, elapsed, frame.orientation);
    // Keep this benchmark useful for future changes to the buffered path:
    // require the original Windows decoder's exact preview and native output.
    let native_hash = crate::update::sha256_hex(&pixels.bytes);
    println!("pixel hash {native_hash}");
    drop(pixels);
    drop(frame);
    for max in [(3533, 2112), (1920, 1080)] {
        let direct = codec.decode(&codec.open(&path).unwrap(), None, Some(max), 0).unwrap();
        let (f, _) = stream::open_noting(&codec, &path, std::fs::File::open(&path).unwrap()).unwrap();
        let actual = codec.decode(&f, None, Some(max), 0).unwrap();
        assert_eq!((actual.width, actual.height), (direct.width, direct.height));
        assert!(actual.bytes == direct.bytes, "preview differs at {max:?}");
    }
    let direct = codec.native(&codec.open(&path).unwrap(), 0, || true).unwrap();
    assert_eq!(crate::update::sha256_hex(&direct.bytes), native_hash);
    println!("Two preview sizes and native pixels match. Buffered: {buffered}, interleaved: {interleaved}");
}

#[test]
fn parking_cancels_refinements_but_keeps_open_and_folder_work() {
    let mut state = State::default();
    let request = DetailRequest { region: Region { x: 0, y: 0, width: 400, height: 300 }, max_size: (160, 100) };
    assert_eq!(request.output(), (133, 100));
    for id in [1, 2] {
        let job = Job { id, epoch: id, path: "test".into(), viewport: (1024, 768) };
        state.live.insert(id, job.clone());
        state.opens.push_back(job.clone());
        state.folders.push_back((job.clone(), false));
        state.wholes.push_back((job.clone(), false));
        state.wanted_detail.insert(id, request);
        state.details.push_back((job.clone(), request));
        state.preload.push_back((job.clone(), "next".into()));
        state.thumbs.push_back((job, "next".into(), 80));
    }
    state.latest = Some((2, 2));
    state.cancel_refinements(2);
    assert_eq!(state.latest, None);
    assert_eq!((state.live.len(), state.opens.len(), state.folders.len()), (2, 2, 2));
    assert_eq!((state.wholes.len(), state.preload.len(), state.thumbs.len(), state.details.len()), (1, 1, 1, 1));
    assert_eq!(state.wanted_detail.get(&1), Some(&request));
    assert!(!state.wanted_detail.contains_key(&2));
}

fn noise(bytes: u32) -> Vec<u8> {
    let mut random = 1u32;
    (0..bytes).map(|_| {
        random = random.wrapping_mul(1664525).wrapping_add(1013904223);
        (random >> 24) as u8
    }).collect()
}

#[test]
fn buffered_png_preserves_transparency_crops_and_full_pixels() {
    use image::ImageEncoder;
    let path = std::env::temp_dir().join(format!("skyleaf-reader-{}.PnG", std::process::id()));
    let (w, h) = (1207, 885);
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(&noise(w*h*4), w, h, image::ExtendedColorType::Rgba8).unwrap();
    assert!(bytes.len() >= 2 * 1024 * 1024);
    fs::write(&path, bytes).unwrap();
    check_streamed_image(&path, (w, h), true);
    fs::remove_file(path).unwrap();
}

#[test]
fn buffered_jpeg_matches_wic_and_misnamed_files_still_open() {
    let path = std::env::temp_dir().join(format!("skyleaf-jpeg-{}.JpG", std::process::id()));
    let (w, h) = (1253u32, 1217u32);
    let pixels = noise(w*h*3);
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 98)
        .encode(&pixels, w, h, image::ExtendedColorType::Rgb8).unwrap();
    assert!(bytes.len() >= 2 * 1024 * 1024);
    // A minimal EXIF orientation IFD with no thumbnails.
    let mut meta = b"Exif\0\0II\x2a\x00\x08\x00\x00\x00\x01\x00\x12\x01\x03\x00\x01\x00\x00\x00\x06\x00\x00\x00\x00\x00\x00\x00".to_vec();
    let mut segment = vec![0xff, 0xe1];
    segment.extend(((meta.len() + 2) as u16).to_be_bytes());
    segment.append(&mut meta);
    bytes.splice(2..2, segment);
    fs::write(&path, bytes).unwrap();
    check_streamed_image(&path, (h, w), false);
    let codec = wic::Codec::new().unwrap();
    let mut renamed = tiff(1);
    renamed.resize(2 * 1024 * 1024, 0);
    fs::write(&path, renamed).unwrap();
    let (frame, fast) = stream::open_noting(&codec, &path, std::fs::File::open(&path).unwrap()).unwrap();
    assert!(!fast);
    assert_eq!(frame.size(), (3, 2));
    assert_eq!(codec.decode(&frame, None, None, 0).unwrap().bytes.len(), 24);
    drop(frame);
    fs::remove_file(path).unwrap();
}

fn check_streamed_image(path: &Path, size: (u32, u32), png: bool) {
    let codec = wic::Codec::new().unwrap();
    let direct = codec.open(path).unwrap();
    let (buffered, fast) = stream::open_noting(&codec, path, std::fs::File::open(path).unwrap()).unwrap();
    assert!(fast);
    assert_eq!(buffered.sequential_png, png);
    assert_eq!(buffered.interleaved_jpeg(), !png);
    assert_eq!(direct.size(), size);
    assert_eq!(buffered.size(), direct.size());
    assert_eq!(file_stamp(&direct.file), file_stamp(&buffered.file));
    let region = Region { x: 92, y: 301, width: 880, height: 327 };
    let expected = codec.decode(&direct, Some(region), Some((620, 400)), 0).unwrap();
    let actual = codec.decode(&buffered, Some(region), Some((620, 400)), 0).unwrap();
    assert!(actual.bytes == expected.bytes);
    for max in [(97, 164), (711, 640)] {
        let expected = codec.decode(&direct, None, Some(max), 0).unwrap();
        let actual = codec.decode(&buffered, None, Some(max), 0).unwrap();
        assert!(actual.bytes == expected.bytes);
    }
    let expected = codec.native(&direct, 0, || true).unwrap();
    let actual = codec.native(&buffered, 0, || true).unwrap();
    assert!(actual.bytes == expected.bytes);
}

#[test]
fn early_replies_follow_the_right_preview_or_are_discarded() {
    let (tx, rx) = flume::unbounded();
    let shared = Shared {
        first_size: Default::default(),
        state: Mutex::new(State::default()),
        fg: Condvar::new(),
        bg: Condvar::new(),
        tx,
    };
    let stamp = stamp(&std::env::current_exe().unwrap()).unwrap();
    let pixel = || Pixels { width: 1, height: 1, bytes: vec![255; 4] }.image().unwrap();
    let job = |epoch| Job { id: 1, epoch, path: format!("photo{epoch}.jpg").into(), viewport: (1, 1) };
    for epoch in 1..=4 {
        let j = job(epoch);
        {
            let mut s = shared.state();
            s.remove(1);
            s.live.insert(1, j.clone());
            s.latest = Some((1, epoch));
            assert!(s.begin_early(&j, stamp));
        }
        // A neighbouring photo never gets the native worker ahead of the open.
        assert!(matches!(shared.background(), Some(Background::Folder(_, false))));
        shared.state().preload.push_back((j.clone(), "next.jpg".into()));
        assert!(matches!(shared.background(), Some(Background::Whole(_, Some(f))) if f == stamp));
        {
            let mut s = shared.state();
            let pending = s.early.as_mut().unwrap();
            pending.folder = Some(Msg::Folder { id: 1, path: j.path.clone(), paths: Arc::new(vec![j.path.clone()]), index: 0 });
            pending.whole = Some(Msg::Whole { id: 1, path: j.path.clone(), image: pixel() });
        }
        match epoch {
            1 => {
                shared.finish_open(j, Ok(((2, 2), pixel(), Some(stamp))));
                assert!(matches!(rx.try_recv(), Ok(Msg::Opened { whole: true, .. })));
                assert!(matches!(rx.try_recv(), Ok(Msg::Folder { .. })));
                assert!(matches!(rx.try_recv(), Ok(Msg::Whole { .. })));
                assert!(shared.state().wholes.is_empty());
            }
            2 => {
                shared.finish_open(j, Err(("changed".into(), Some(stamp))));
                assert!(matches!(rx.try_recv(), Ok(Msg::Failed { .. })));
                assert!(matches!(rx.try_recv(), Ok(Msg::Folder { .. })));
                assert!(!shared.state().seen.contains_key(&1));
            }
            3 => {
                shared.state().cancel_refinements(1);
                shared.finish_open(j, Ok(((2, 2), pixel(), Some(stamp))));
                assert!(matches!(rx.try_recv(), Ok(Msg::Opened { whole: false, .. })));
            }
            _ => {
                let mut s = shared.state();
                s.remove(1);
                s.live.insert(1, job(5));
                s.latest = Some((1, 5));
                assert!(!s.begin_early(&j, stamp));
                drop(s);
                shared.finish_open(j, Ok(((2, 2), pixel(), Some(stamp))));
            }
        }
        assert!(shared.state().early.is_none());
        assert!(rx.is_empty());
    }
}

#[test]
fn slow_folder_and_hidden_reload_never_delay_or_cancel_the_visible_native_pass() {
    let (tx, rx) = flume::unbounded();
    let shared = Arc::new(Shared {
        first_size: Default::default(), state: Mutex::new(State::default()),
        fg: Condvar::new(), bg: Condvar::new(), tx,
    });
    let worker = Worker { shared: shared.clone(), rx };
    worker.open(1, "first.jpg".into(), (100, 100), true);
    let Some(Foreground::Open(j)) = shared.foreground() else { panic!() };
    let stamp = stamp(&std::env::current_exe().unwrap()).unwrap();
    assert!(shared.state().begin_early(&j, stamp));
    assert!(matches!(shared.background(), Some(Background::Folder(_, false))));
    worker.open(2, "saved.png".into(), (100, 100), false);
    assert!(shared.state().current(&j));
    let pixel = || Pixels { width: 1, height: 1, bytes: vec![255; 4] }.image().unwrap();
    shared.finish_open(j.clone(), Ok(((8000, 6000), pixel(), Some(stamp))));
    assert!(matches!(worker.rx.try_recv(), Ok(Msg::Opened { whole: true, .. })));
    shared.state().preload.push_back((j, "next.jpg".into()));
    assert!(matches!(shared.background(), Some(Background::Whole(Job { id: 1, .. }, _))));
    assert!(matches!(shared.background(), Some(Background::Preload(_, _))));
    let Some(Foreground::Open(saved)) = shared.foreground() else { panic!() };
    assert_eq!(saved.id, 2);
    shared.finish_open(saved, Ok(((4000, 3000), pixel(), Some(stamp))));
    assert!(matches!(worker.rx.try_recv(), Ok(Msg::Opened { whole: false, .. })));
    worker.refresh_folder(2);
    worker.refresh_folder(2);
    assert_eq!(shared.state().folders.len(), 1);
    assert!(matches!(shared.background(), Some(Background::Folder(Job { id: 2, .. }, true))));
    let mut s = shared.state();
    for (name, pixels) in [("keep", (2000, 1000)), ("oversize", (5120, 5120))] {
        s.cache(Preview { path: name.into(), stamp, size: pixels, pixels, image: pixel() });
    }
    assert_eq!(s.previews.len(), 1);
    assert_eq!(s.previews[0].path, Path::new("keep"));
}

#[test]
fn reject_invalid_image_buffers_before_rendering() {
    for (width, height, len) in [(0, 1, 0), (2, 1, 4), (1, 1, 8), (u32::MAX, u32::MAX, 4)] {
        assert!(Pixels { width, height, bytes: vec![0; len] }.image().is_none());
    }
}
