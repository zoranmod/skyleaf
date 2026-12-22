# Building Skyleaf

Needs Rust (MSVC toolchain), Visual Studio 2022 Build Tools and the Windows 10/11 SDK.

```powershell
cargo build --release
.\target\release\skyleaf.exe some.pdf
```

The build copies `vendor\pdfium\pdfium.dll` next to the exe; Explorer support also uses the generated `skyleaf_thumbnail.dll` and `skyleaf-thumbnail-worker.exe`.
`pdfium.dll` is not in git (7.8 MB): get `pdfium-win-x64.tgz` from
[bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases) (chromium/8179,
the build without V8/XFA) and put `bin\pdfium.dll` into `vendor\pdfium\`.

Generate the sample documents with `python tools\make_test_pdf.py target\testpdf` before
running `cargo test --release`. Run `python -B tools\test_pdfium.py` to compare the viewer
and Explorer worker imports with the bundled PDFium headers. `python -B tools\test_package.py`
checks the package contents and replacement behaviour without publishing a release.

Measure fresh process starts with `.\tools\bench.ps1 -File file.jpg -Exe target\release\skyleaf.exe`.
The same command accepts PDFs, the previous `-Pdf` spelling and an optional `-Clean` switch.
Each run uses a temporary profile. The output separates the first complete viewport, the next
frame callback, process exit and memory after two seconds. The photo viewport may still use a
scaled preview. Repeated runs generally have a warm file cache.

For a large image that fits the native texture budget, add `-FullPhoto`. The output
includes the time the full bitmap reached the viewer and the first frame with the
whole texture ready. The viewer opens real windows. For unattended tests use an isolated
Windows desktop. Compare the time to the first preview with the time to full resolution
when zooming immediately after opening.

The app icon is drawn by `cargo run --example make_icon`.

## How it is fast

- WIC starts the first photo while the window opens. Buffered reads cut small JPEG and PNG requests.
  On machines with enough memory and CPU capacity, the two photo workers prepare a screen
  preview and the full-resolution bitmap in parallel for large interleaved JPEGs and
  non-interlaced 8-bit PNGs. The preview appears as soon as it is ready, independently
  of the folder list and neighbouring photos.
- PDFium loads and the file is parsed on the PDF thread while GPUI is still creating the window.
  Files are read lazily (only what is shown), not loaded whole.
- Pages are cut into tiles of at most 1024 × 1024 device pixels, rendered at exactly the screen's
  pixels for the current zoom and DPI and shown 1:1 — sharp at every zoom, and 800 % renders only
  what is on screen. While new tiles come, the previous size is shown stretched instead of blank.
- Tabs share one PDF thread and one tile cache (about three screens of pages for the whole window);
  a tab not shown costs only its parsed document, and two side by side ask for their tiles in one
  list, nearest first.
- `vendor/gpui` is GPUI 0.2.2 with one fix: it created its Direct3D device twice at start-up
  (~90 ms each on this PC's NVIDIA driver). See `vendor/gpui/SKYLEAF-PATCH.md`.
