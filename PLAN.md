# Plan — a tiny, fast PDF reader (working name SkyPDF)

Status: draft for the owner's OK (2026-11-28). Nothing is published; this repository is local only.

## What it is

A Windows 11 PDF reader that only reads and prints. Open (file dialog, drag and drop, "Open with" /
command-line path), scroll, zoom (Ctrl+wheel, Ctrl + / − / 0, fit width, fit page, a "− 100% +" size
bar like Skyfold's), print. Nothing else: no editing, no annotations, no accounts, no network.

Priorities, in order: 1. time to the first page, 2. sharp pages at every zoom and DPI, 3. small
install and low memory.

## Name

"SkyPDF" is already taken: SkyPDF is an established PDF product line from Skycom (Japan), with a
free SkyPDF Viewer. Shipping a PDF viewer under the same name invites confusion and a trademark
problem. Proposal: **Skyleaf** — "Sky" ties it to Skyfold, a *leaf* is a page of a book (and
"leafing through" is what a reader does); short, easy to say in English and Bosnian, no PDF product
by that name found. Fallbacks: Skypage, Skyread. The code keeps a neutral crate name until the owner
picks.

## Rendering engine — compared

| Engine | Added size | Open / render speed | Quality | License | Verdict |
|---|---|---|---|---|---|
| **PDFium** (Chrome's engine), prebuilt `pdfium.dll` (no V8/XFA) | ~5–6 MB dll | Very fast; lazy parsing, loads from memory | Excellent; the same as Chrome/Edge-Chromium | BSD-3 / Apache-2.0 | **Chosen** |
| MuPDF | ~15–40 MB static (fonts can be trimmed) | Fastest | Excellent | **AGPL-3.0** (or paid licence) — the whole app would have to be AGPL | No |
| hayro (pure Rust) | ~2–3 MB | Author says no performance work yet; CPU only | Good, still young | MIT/Apache | Not yet |
| Windows.Data.Pdf (built into Windows) | 0 MB | OK; WinRT async, file broker adds latency | Older engine, weaker on complex files; no print path | System | No |

PDFium is the honest best for "fast + sharp": it is what Chrome uses on billions of PDFs, it can
render any rectangle of a page at any scale (needed for sharp deep zoom), and on Windows it can
render straight into a printer's device context, so printing is vector-sharp at the printer's DPI.

We call PDFium through ~18 C functions loaded at runtime (`LoadLibraryW`), not through the large
`pdfium-render` wrapper: less code, nothing unused, and a missing DLL becomes a clear message
instead of a crash. The DLL comes from the widely used `bblanchon/pdfium-binaries` builds
(download needs the owner's OK).

## UI framework

GPUI 0.2.2 (Zed's framework, crates.io, Apache-2.0), DirectX 11 + DirectComposition on Windows.
Checked: it builds with this PC's toolchain (Rust 1.100.1 MSVC, VS 2022 Build Tools, Windows SDK
10.0.26100). GPUI draws everything on the GPU at the screen's real pixel density.

## Architecture

```
main.rs        start: read the path, start the PDF thread at once, then open the window
pdf/ffi.rs     the ~18 PDFium functions (LoadLibraryW + GetProcAddress)
pdf/worker.rs  one thread owns PDFium (it is not thread-safe): open, page sizes, render tiles,
               newest request first, stale requests dropped
view/doc.rs    the document view: one canvas that paints page shadows, white pages and tiles;
               own scrolling and zoom-around-the-cursor; works the same for 3 or 3,000 pages
view/tiles.rs  which tiles are visible, cache with a memory cap, frees GPU textures on eviction
ui/            title bar (Windows' caption buttons with snap layouts), toolbar, size bar, empty
               state, themes, line icons (Skyfold's 20×20 / 1.6 px set), glass material
print.rs       Windows print dialog → PDFium renders each page into the printer DC (vector)
settings.rs    theme and window size in %APPDATA%\SkyPDF\settings.txt
```

**Fast open.** The PDF thread starts before the window: it maps the file into memory, loads
`pdfium.dll` and parses the document while GPUI creates the window and the GPU device, so the two
costs overlap. The first page is rendered as soon as the window knows its size and DPI.

**Sharp at every zoom and DPI.** Pages are rendered at exactly the screen's device pixels (zoom ×
DPI scale), placed on whole device pixels, and shown 1:1 — never a stretched bitmap. Pages are cut
into tiles of at most 1024 × 1024 device pixels, so 800 % zoom renders only what is on screen.
While a zoom gesture is in progress, the previous tiles are shown scaled and the sharp ones replace
them within a few frames.

**Design** (from Skyfold): Light, Dark and OLED (nearly black, apart from Dark) plus "System";
Windows 11 acrylic material behind the window with Skyfold's tint (solid colour when Windows'
"Transparency effects" are off); 12 px window corners by Windows, 8 px cards, 6 px controls;
Segoe UI Variable for text, Cascadia Mono for numbers (page "12 / 340", "100%"); gradient accent
buttons; thin line icons. App icon: Skyfold's dark rounded tile (#1e293b → #0b1220) with a blue
(#3b82f6) line mark — a page with a folded corner and a small cloud.

## Budgets and targets (measured on this PC, release build)

| What | Target |
|---|---|
| Install size (exe + pdfium.dll) | ≤ 15 MB, zipped ≤ 7 MB |
| Window on screen after launch | ≤ 150 ms |
| First sharp page (typical 1–20 MB PDF, warm disk cache) | ≤ 250 ms |
| Memory, typical document, fit width | ≤ 100 MB working set |
| Scrolling | 60+ fps (monitor refresh), no blank pages on ordinary scrolling |

Release profile: `opt-level=3`, fat LTO, one codegen unit, `panic=abort`, symbols stripped. No exe
packer (UPX makes antivirus false positives worse). Note: unsigned builds may be flagged by
Defender's machine-learning heuristics like Skyfold's ("Bearfoos.A!ml"); code signing is the real
fix, later.

## Not in this version

Text selection/search, bookmarks sidebar, thumbnails, tabs, file association installer (use
"Open with → Choose another app" for now), password-protected PDFs (shows a clear message).

## Tests

Unit tests for the zoom/fit maths, tile grid, visible-range and scroll logic; an integration test
that opens and renders a generated PDF through PDFium; a `--bench` mode that prints timings
(DLL load, parse, first tile, first frame) for repeatable measurements.
