# Brief for Fable: Skyleaf polish before 0.11.0

Skyleaf is a Rust + GPUI (vendored 0.2.2, patched) + PDFium + WIC PDF reader and photo viewer for
Windows. The goal is to feel like macOS Preview before the user shares it with colleagues. The design
reference is `docs/preview-spec.md`. Newer measurements from the Mac, if any, are in
`docs/preview-zoom-mac.md`.

Rules: build with `cargo build --release --target-dir target/work`. Test windows need
`SKYLEAF_NEW_WINDOW=1` and their own `APPDATA`, so they never touch the user's running Skyleaf. Don't
push or publish without the user's yes. Talk to the user in Bosnian, informal; the app UI is English.

## Task 1: photo zoom stutter and artifacts (main task)
Read `docs/photo-zoom-handoff.md` and `docs/preview-zoom-mac.md` (Preview measured at 120 fps on
the Mac). The aim is zoom as smooth as Preview's: no seams, no shimmer, no pop when the sharp version
arrives.

Targets from the measurements:
- Every discrete zoom (+/−, Ctrl+0/9, double-click, a mouse-wheel notch) is a ~170 ms ease-out,
  whatever the ratio. Interpolate the **visible rectangle (1/zoom)**, not the zoom; our `ZoomGlide`
  interpolates zoom in log space over 0.16 s.
- No decoding or rendering in an animation frame. Motion scales the bitmap already there. Re-render
  ~40 ms after a key zoom stops (~250 ms after a touchpad gesture), and swap the whole view in one
  frame: no tiles, no sharp patch over a blurry preview.
- A mip chain for photos (2x box/area steps), so 15–25 % shows no moiré or shimmer.
- Touchpad Ctrl+wheel / pinch: direct 1:1 under the pointer, no smoothing. Mouse-wheel notches: one
  animated step each, coalesced into one retargeted animation, not queued.
- Pace to vsync. Measure Skyleaf the same way as the Mac did: a 120 fps capture, markers for scale
  and fixed point, and a sharpness value per frame.

## Task 1b: look, toward Preview (ask the user before changing the design)
From `docs/preview-zoom-mac.md` section 3:
- Dark background #1F1F1F, sidebar 197 pt #262626 (light #EDEDED).
- Selected thumbnail is a filled plate #3C4F69 (light #9CADC7), 6 pt beyond the thumbnail, ~8 pt
  radius, with the page number on it.
- Square page corners; the gap between pages scales with zoom (17 pt at 100 %).
- Overlay scrollbars that fade after ~1 s.
- "Page X of N" under the file name, and no zoom percentage shown.

Where we differ on purpose, keep ours unless the user says otherwise:
- Preview opens at the full screen height; we open at 2/3.
- Preview's wheel never zooms; ours zooms photos, as Windows Photos does.

## Task 2: review the unreleased work (8 commits after origin/main, 0e2e76c..be2499a)
The diff is `git diff origin/main..HEAD`. Look at these places in particular:

1. **Window fitted to the first page/photo** (`fit_window_to_doc` in `src/app/sidebar.rs`).
   - The width is clamped twice: in logical px on the UI thread, and to 92 % of the work area on a
     helper thread. If they disagree, `opened_size` differs from the real size, and `save_window`
     wrongly marks the size as the user's (`settings.sized`).
   - For photos, the folder (and so `sidebar_docked()`) can arrive after `Opened`, so the sidebar
     column may be missing from the width.
   - When `hwnd == 0` it is skipped, and the flag stays set for the next document.
   - Check a 4K screen (scale 1.5/2), a very wide panorama, and a tall receipt.
2. **Dragging the grey round the pages moves the window** (`on_doc_down` in `src/app.rs`).
   - The gaps between pages count as grey too. Is that wanted?
   - A text selection that starts just off the page now moves the window instead.
   - A double-click on the grey falls through to pan.
3. **Sidebar that pushes the document** (`src/app/sidebar.rs`, `thumbnail_strip.rs`).
   - `step_sidebar` forces `side.t = 1` and clears `self.wanted` on every animation frame of the slide.
   - The thumbnail request condition now also covers the docked case. Check that it doesn't fire
     twice with the clean-view flyout.
   - Check: switching to clean view and back while docked; the Contents/Pages switch inside the
     column; a single-page PDF (no button); F9 while a menu is open; the left photo arrow 8 px from
     the column.
4. **Zoom ladder** (`layout::ladder_step`, `zoom_step`).
   - The fit level is a stop, and stops within 2 % of fit give way to it.
   - Ctrl+0 and Ctrl+1 are both actual size. Is that wanted?
   - With PDFs, does + from fit always go up?
5. **Zoom glide** (`ZoomGlide` in `src/app/photos.rs`).
   - Interplay with rotate during a glide, `clean_zone`, key repeat on +/−, switching photos
     mid-glide (cleared in `set_photo`), and `photo_fit_now` when already at fit.
6. **Clean view and pin.**
   - `GHOST = 230` (about 10 % see-through; the user found 200 too strong).
   - `zoom_paper` keeps the window centred.
   - A whole photo can be dragged to move the window, now in the normal view too.
7. **Never opens maximized**, even when settings say `maximized=1`. Check that restoring a maximized
   session isn't expected anywhere.

Report problems with file:line and a concrete scenario. Fix the clear ones, and ask about the
design choices.

## Task 3: before a release (only on the user's yes)
Follow the release routine in the user's notes. Version 0.11.0 is suggested.
- Bump Cargo.toml, resources/skyleaf.rc, resources/skyleaf.manifest.xml and
  dist/stage/Skyleaf/README.txt.
- Do a clean build with path remapping.
- Run `tools/third_party.py` and `tools/package.py`.
- Run `gh release create`, then re-download and check the hash.
