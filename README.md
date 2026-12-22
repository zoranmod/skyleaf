# Skyleaf

[![Downloads](https://img.shields.io/github/downloads/zoranmod/skyleaf/total?label=downloads)](https://github.com/zoranmod/skyleaf/releases)

Skyleaf is a small, fast image and PDF viewer for Windows. Open documents and photos
in tabs or separate windows, compare them side by side, or use clean view to focus on one.
Choose System, Light, Dark or OLED in Settings.

![Skyleaf 0.12.0 start screen in the Dark theme with sample files](docs/screenshot-dark.png)

## Download and install

Get `Skyleaf-<version>-win-x64.zip` from [Releases](https://github.com/zoranmod/skyleaf/releases)
and extract the entire folder to a location you can keep, such as
`%LOCALAPPDATA%\Programs\Skyleaf`. Run `skyleaf.exe`. The portable viewer uses
`pdfium.dll` for PDFs. Keep both files, the thumbnail DLL and the worker together.
Windows 10 version 1703 or later is required. The translucent effect on floating panels
requires Windows 11 22H2 or later.

**Open files with Skyleaf by default:** right-click a PDF or photo → **Open with** → **Choose another app**
→ **Choose an app on your PC** → pick `skyleaf.exe` → **Always**. (Windows only lets you, not an
app, choose the default.)

The Windows binaries are unsigned. Download them from this project's GitHub Releases.

**Updating Skyleaf** — Choose **More → Check for updates → Install and restart**.
Skyleaf downloads the ZIP, checks it against the SHA-256 file from the same GitHub release
and reopens your files after installation. It prompts you to save PDF edits first. With several
windows open, the new version starts once you have closed them all.
Automatic checks run daily. Change **Check for updates daily** in Settings → About.
Installation from the app requires Windows 10 version 1803 or later and a writable folder.
If the app cannot write to its folder, it offers the download page.

## Use

Open **Settings** with Ctrl+, or from ⋯. In **Appearance**, **Control size** scales the menus and
toolbars from 50% to 150% in 5% steps. **Shortcuts** groups the keys under Files, Reading and Editing.
Changes take effect immediately and are saved in `%APPDATA%\Skyleaf\settings.txt`.
Move the viewer to choose where the next image or PDF opens. Skyleaf remembers the
upper-left corner in `%APPDATA%\Skyleaf\window.txt` and adjusts the position when a
larger page or photo needs more room. Maximizing the window keeps your saved position.

### Photos

Open a photo with **Ctrl+O**, drop it onto the window, or use Explorer’s **Open with** menu. Photos and PDFs can share the same tabs or sit side by side. Skyleaf reads JPEG, PNG, GIF (first frame), BMP, TIFF, WebP and ICO using Windows codecs. HEIC, HEIF and AVIF require a compatible installed codec. Camera orientation is applied automatically.

- Use **Left / Right** or the arrows at the sides to browse the folder in Explorer name order. **Home / End** jump to the first or last photo. The size bar shows the current photo’s place in the folder.
- Turn the wheel to zoom around the pointer, a tenth a notch, at once; drag to pan. The − and + buttons and **Ctrl + / Ctrl −** glide through the zoom steps. **Ctrl+9** (or Ctrl+2) fits the photo up to 100%, keeping smaller images centred at their original size. **Ctrl+0** (or Ctrl+1) displays one photo pixel per screen pixel. Double-click switches between the two.
- **Ctrl+R / Ctrl+Shift+R** rotate right or left. Skyleaf remembers the view. To change the file, click **Save rotation** after turning it or press **Ctrl+S**. You can also find the action in the right-click and ⋯ menus.
- **JPEG** keeps its original compressed image and stores the turn in EXIF. **PNG** rotates the pixels, preserving supported 8-bit and 16-bit samples and transparency. If Skyleaf cannot safely keep the file’s format or metadata, it leaves the original alone.
- **F12 → Export PNG copy…** writes the displayed frame at full resolution with the rotation applied to the pixels. Use this for other formats or apps that ignore EXIF. The copy is an 8-bit PNG without the original metadata. It is limited to 16,384 pixels per side and 224 MiB of decoded RGBA. Choose a different filename from the original.
- **Ctrl+C** copies the displayed orientation, and **Ctrl+P** opens the print preview. Right-click for **Show in folder**. **Delete** asks before moving the photo to the Recycle Bin.
- **Ctrl+Shift+F** wraps the clean window around the photo. Pin and fade work here too. **Show image thumbnails** controls the folder thumbnail strip.

To list Skyleaf among Windows’ available apps for PDFs and photos, run `tools/register.ps1 -Exe <path-to-skyleaf.exe>`. Use `-Remove` to undo the per-user registration.

### PDFs

- **Open:** the folder button or Ctrl+O, drop PDFs on the window, or "Open with → Skyleaf"
  (any PDF path on the command line: `skyleaf.exe file.pdf`). Images and PDFs open in separate windows by default.
  In **Settings > General**, choose **New window** or **New tab** independently for each.
  Multiple files passed together in one command or drop stay together as tabs. Files opened
  later get their window from the Skyleaf already running, which is faster and takes less memory.
- **Tabs:** one open document shows its name in the centre of the title row. A second document
  brings up the tab strip there. Ctrl+Tab / Ctrl+Shift+Tab switch tabs. Ctrl+W, a middle click
  or the × closes a tab. In tab mode, reopening a file in the same window selects its tab.
- **Side by side:** with two or more tabs, the two-pane button (or Ctrl+Shift+S, or Ctrl+\) shows
  two of them next to each other, to compare. Drag the line between them to share the width; a
  click on a pane gives it the keyboard; clicking another tab puts it in that pane. The link
  button (Ctrl+Shift+L) scrolls both together, page for page, keeping the lead one had when you
  linked them.
- **Move around:** mouse wheel or touchpad, drag an empty part of the page, the scroll bar on the
  right, Page Up / Page Down / Space, arrow keys (← → jump a page), Home / End. Click the page
  number in the bottom bar (or Ctrl+G) to type the page to go to. Each PDF reopens where you left
  it (`%APPDATA%\Skyleaf\positions.txt`).
- **Faster long scrolls:** keep turning the mouse wheel and it speeds up (up to six times), back to
  normal as soon as it pauses or turns the other way. Settings → Reading turns it off.
- **Clean view** — Press Ctrl+Shift+F or choose **Clean view** from ⋯. The window closes around
  the page. Drag an edge or corner to scale the paper as you resize. A tall page scrolls
  inside the monitor's working height, and you can keep scrolling into the next page.
  Press Esc or Ctrl+Shift+F to return to the previous window. In **Settings > General**, set
  **Open images in clean view** and **Open PDFs in clean view** independently. A new file in a free clean window uses the
  largest complete page or photo that fits above the taskbar. Small photos stay at their native size.
- **Clean view controls** — Drag the photo to move a non-maximized window, even when zoomed.
  Shift+drag pans the photo. Alt+drag moves a PDF window. Press **F10** for the menu.
  The empty screen always shows the window controls. With a file open, move to the top-right
  corner for More, Leave clean view and Close. To show the full grip at the top, choose **Settings > Reading > Clean view controls > Top edge**. The right edge reveals a draggable scroll thumb. At the left edge,
  small sheets appear beside the paper, or over it when there is no room outside. A thin
  outline marks the page you are reading. Hover a sheet for its number or choose **Contents**
  to open a document's outline.
- **Snap a clean window** — Drag it to a screen edge or press Win+Arrow. On Windows 11,
  hover over the optional grip's maximize button or press Win+Z to choose a Snap Layout. In a zone
  or a maximized window, every page fills the width. Scroll through the pages in one
  continuous column. Drag out of the zone or restore the window to return to the paper shape.
- **Pin on top** — Press Ctrl+Shift+T, click the pin on the grip, or choose **Pin on top**
  from ⋯. Turn on **Fade when pinned** in Settings → Appearance to fade the paper when the pointer leaves. It returns
  to full opacity when you point to the paper or thumbnails, move or resize the reader,
  or open a dialog. Set **Pinned opacity** in Settings → Appearance to choose 50–90%.
- **Thumbnails:** every window starts with its column closed. Move to the left edge to peek.
  The strip opens outside the window on the left, or on the right if only that side fits.
  When it opens on the right, the right edge also reveals it. Maximized and full-screen
  windows, or windows with no space beside them, show it inside.
  Press F9 to open and close a column that pushes the page aside. In clean view F9 toggles
  the floating sheets. In Settings → Reading, choose **Edge + F9**, **F9 only** or **Off**.
  Set **PDF sidebar** and **Image sidebar** separately. **F9 only** stops the panel from opening on hover. **Off** disables it completely. Use Ctrl+G to jump to a page even with thumbnails off.
- **Text:** drag over text to select it (across pages too), double-click a word, triple-click a
  line, Ctrl+A for everything; Ctrl+C or right-click → Copy. Scanned pages have no text to select.
- **Links:** a table of contents and other links inside the PDF jump to their page; web and e-mail
  links open in your browser or mail app (other kinds, such as files or programs, never open).
  The pointer shows a hand over a link and its address appears bottom left.
- **Passwords:** a protected PDF asks for its password in a small card.
- **Add text** — Right-click a spot on a PDF and choose **Add text**, or press Ctrl+T
  and click a page. You can also press Enter to start near the centre. Type a name, date or
  short note, even on a scan. Shift+Enter adds a line. Click elsewhere on the page or
  use Alt+arrow keys to move the text. Press Enter to apply or Esc to cancel.
  Double-click your text to change or delete it, even after reopening the PDF.
  Ctrl+S saves the file and F12 saves a copy. The text is a printable FreeText annotation.
  It leaves the underlying content intact and cannot be used to redact information.
  Skyleaf skips this tool for digitally signed PDFs and files that disallow annotations.
- **Forms:** a PDF with a form (AcroForm) shows its fields tinted blue; click a field and type
  (any keyboard layout), Tab moves to the next one, check boxes and lists work as usual. Ctrl+S
  saves into the same file, F12 saves a copy under another name; a tab with unsaved changes shows a
  dot, and closing it asks first. (XFA forms and form JavaScript are not supported.)
- **Rotate:** Ctrl+R turns the view a quarter clockwise, Ctrl+Shift+R back (also in the ⋯ menu and
  the right-click menu); remembered per file, never written into the PDF.
- **Night pages:** Ctrl+I (or ⋯ → Night pages) draws pages dark with light text, colours kept, in
  the theme's own shades; printing is never affected.
- **Recent files** lists images and PDFs on the start screen. Press Up or Down to select a file,
  Enter to open it, or Delete to remove it from the list without touching the file. Tab moves
  between the actions. **Clear** empties the list. **Show recent files** in Settings → General turns it on again.
- **Size:** Ctrl + wheel zooms around the pointer, a tenth a notch, at once. Ctrl + / Ctrl − and
  the "− 100% +" bar at the bottom glide through the zoom steps (a click on the percentage =
  actual size). Ctrl+0 (or Ctrl+1) actual size, Ctrl+9 (or Ctrl+2) fit page. A window opens as
  tall as the screen, centred, as wide as the whole first page (or the photo) needs. Page Up,
  Page Down and Space go from page to page where a whole page fits.
- **Default PDF zoom:** choose **Fit page**, **Fit width** or **As last time** in Settings →
  Reading. The first two also apply to the current PDF in normal view.
- **Find:** the magnifier or Ctrl+F. Results come as you type, all of them highlighted, the current
  one in orange; Enter / F3 next, Shift+Enter / Shift+F3 previous, Esc closes. Case, accents and
  line breaks don't matter ("sta" finds "Šta", "fast reader" finds it across a line break). The
  text is read once in the background (about 1 ms a page), after that each search over the whole
  document takes about a millisecond.
- **Print:** the printer button or Ctrl+P opens Skyleaf's own print dialog: the printer (and
  "Printer settings…" for its paper, quality and two-sided printing), all pages, the current one or
  a range such as `1-3, 5`, copies, colour or black and white, and a preview of each sheet as it
  will print (Page Up / Page Down or the arrows step through it). Pages are drawn straight to the
  printer at its resolution, landscape pages turned to fit, oversized pages shrunk. A PDF whose
  author forbids printing or copying text is respected.
- **Updates** — Choose **Check for updates** in the More menu. On an automatic offer,
  **Skip this version** dismisses only that release.
- **Theme** — Use the toolbar theme button to cycle through System, Light, Dark and OLED.

## Explorer thumbnails and printing

To enable the shell features for your Windows account, run the following command with
the path to your portable copy. Keep the executable, PDFium, thumbnail DLL and worker together.

```powershell
.\tools\register.ps1 -ShellOnly -Exe C:\Apps\Skyleaf\skyleaf.exe
```

Explorer can show the first page of a PDF and thumbnails for additional image formats
supported by the installed WIC codecs. Select PDFs or photos, then choose **Print with Skyleaf**
(under **Show more options** on Windows 11). The dialog accepts a mixed selection and offers
contact sheets, standard photo sizes, crop or fit, and a preview of each sheet. Use
**Printer settings** for the paper and quality options supplied by the driver.

The classic menu uses per-extension registrations in the current user's 64-bit Classes registry.
Run registration under the same Windows account that runs Explorer. Re-run it after moving the portable folder.

Run `.\tools\register.ps1 -ShellOnly -Remove` to remove these two integrations.

## Build and run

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

## Licences

Skyleaf: Apache-2.0. GPUI: Apache-2.0. PDFium and its parts: BSD-3-Clause / Apache-2.0 and
others, see `vendor/pdfium/LICENSE` and `vendor/pdfium/licenses/`.
The Rust crates built into skyleaf.exe are all permissive (MIT, Apache-2.0, BSD, Zlib and
similar); `python tools/third_party.py <out.txt>` gathers their notices, which the release zip
carries as `licenses/rust-crates.txt`.
