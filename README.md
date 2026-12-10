# Skyleaf

A small, fast PDF reader and photo viewer for Windows. Rust + GPUI
(Zed's GPU UI framework) for the window, PDFium for documents and Windows Imaging Component for photos. Same design
family as Skyfold: Light, Dark and OLED themes, Windows' acrylic material, thin line icons.

![Skyleaf, Dark theme](docs/screenshot-dark.png)

## Download and install

Get `Skyleaf-<version>-win-x64.zip` from [Releases](https://github.com/zoranmod/skyleaf/releases)
and unzip it to a folder that stays put, for example
`%LOCALAPPDATA%\Programs\Skyleaf`. That's all: Skyleaf is portable — `skyleaf.exe` and
`pdfium.dll` are the whole app, no installer, nothing in the registry. It needs Windows 10 1703 or
later (the see-through material on Windows 11 22H2 and later).

**Open files with Skyleaf by default:** right-click a PDF or photo → **Open with** → **Choose another app**
→ **Choose an app on your PC** → pick `skyleaf.exe` → **Always**. (Windows only lets you, not an
app, choose the default.)

The exe is not code-signed yet, so Windows SmartScreen or Defender may warn the first time
("More info" → "Run anyway").

**Updates:** from 0.7.1 Skyleaf looks for a new version once a day and offers it in a card with
what's new; "Install and restart" downloads it, checks it against the SHA-256 published with the
release, swaps the files and opens Skyleaf again with the same PDFs (a filled-in form is offered
for saving first). ⋯ → Check for updates checks right away; ⋯ → Check daily turns the daily look
off. Only GitHub is asked, and only "Skyleaf/<version>" is sent. Installing needs Windows 10 1803
or later; in a folder Skyleaf can't write to, the download page opens instead.

## Use

### Photos

Open a photo with **Ctrl+O**, drop it onto the window, or use Explorer’s **Open with** menu. Photos and PDFs can share the same tabs or sit side by side. Skyleaf reads JPEG, PNG, GIF (first frame), BMP, TIFF, WebP and ICO using Windows codecs. HEIC, HEIF and AVIF require a compatible installed codec. Camera orientation is applied automatically.

- Use **Left / Right** or the arrows at the sides to browse the folder in Explorer name order. **Home / End** jump to the first or last photo. The size bar shows the current photo’s place in the folder.
- Turn the wheel to zoom around the pointer, a tenth a notch, at once; drag to pan. The − and + buttons and **Ctrl + / Ctrl −** glide through the zoom steps. **Ctrl+9** (or Ctrl+2) fits the photo up to 100%, keeping smaller images centred at their original size. **Ctrl+0** (or Ctrl+1) displays one photo pixel per screen pixel. Double-click switches between the two.
- **Ctrl+R / Ctrl+Shift+R** rotate the view. **Ctrl+C** copies the displayed orientation, and **Ctrl+P** opens the print preview. Right-click for **Show in folder**. **Delete** asks before moving the photo to the Recycle Bin.
- **Ctrl+Shift+F** wraps the clean window around the photo. Pin and fade work here too. **Show page thumbnails** also controls the folder thumbnail strip.

To list Skyleaf among Windows’ available apps for PDFs and photos, run `tools/register.ps1 -Exe <path-to-skyleaf.exe>`. Use `-Remove` to undo the per-user registration.

### PDFs

- **Open:** the folder button or Ctrl+O, drop PDFs on the window, or "Open with → Skyleaf"
  (any PDF path on the command line: `skyleaf.exe file.pdf`). With Skyleaf already open, a PDF
  opened from Explorer comes to that window in a new tab instead of a second window
  (`SKYLEAF_NEW_WINDOW=1` turns this off).
- **Tabs:** each PDF opens in its own tab in the title bar (a file already open just comes to the
  front). Ctrl+Tab / Ctrl+Shift+Tab switch, Ctrl+W, a middle click or the × closes one.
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
  normal as soon as it pauses or turns the other way; ⋯ → Faster long scrolls turns it off.
- **Clean view** — Press Ctrl+Shift+F or choose **Clean view** from ⋯. The window closes around
  the page. Drag an edge or corner to scale the paper as you resize. A tall page scrolls
  inside the monitor's working height, and you can keep scrolling into the next page.
  Press Esc or Ctrl+Shift+F to return to the previous window. Choose **Start in clean view**
  from ⋯ to open documents this way.
- **Clean view controls** — Move to the top for the grip. Drag the file name or Alt+drag the
  page to move the window. The right edge reveals a draggable scroll thumb. At the left edge,
  small sheets appear beside the paper, or over it when there is no room outside. A thin
  outline marks the page you are reading. Hover a sheet for its number or choose **Contents**
  to open a document's outline.
- **Snap a clean window** — Drag it to a screen edge or press Win+Arrow. On Windows 11,
  hover over the grip's maximize button or press Win+Z to choose a Snap Layout. In a zone
  or a maximized window, every page fills the width. Scroll through the pages in one
  continuous column. Drag out of the zone or restore the window to return to the paper shape.
- **Pin on top** — Press Ctrl+Shift+T, click the pin on the grip, or choose **Pin on top**
  from ⋯. Turn on **Fade when pinned** to fade the paper when the pointer leaves. It returns
  to full opacity when you point to the paper or thumbnails, move or resize the reader,
  or open a dialog.
- **Side panel:** move the pointer to the left edge and small pages slide in, the current one
  marked; click one to go there. If the PDF has an outline, a Contents tab lists its chapters.
  The panel slides away a moment after the pointer leaves it. Turn off **Show page thumbnails**
  in ⋯ to disable the left-edge panel in both views. Ctrl+G and the page number still let you
  jump to a page.
- **Text:** drag over text to select it (across pages too), double-click a word, triple-click a
  line, Ctrl+A for everything; Ctrl+C or right-click → Copy. Scanned pages have no text to select.
- **Links:** a table of contents and other links inside the PDF jump to their page; web and e-mail
  links open in your browser or mail app (other kinds, such as files or programs, never open).
  The pointer shows a hand over a link and its address appears bottom left.
- **Passwords:** a protected PDF asks for its password in a small card.
- **Forms:** a PDF with a form (AcroForm) shows its fields tinted blue; click a field and type
  (any keyboard layout), Tab moves to the next one, check boxes and lists work as usual. Ctrl+S
  saves into the same file, F12 saves a copy under another name; a tab with unsaved changes shows a
  dot, and closing it asks first. (XFA forms and form JavaScript are not supported.)
- **Rotate:** Ctrl+R turns the view a quarter clockwise, Ctrl+Shift+R back (also in the ⋯ menu and
  the right-click menu); remembered per file, never written into the PDF.
- **Night pages:** Ctrl+I (or ⋯ → Night pages) draws pages dark with light text, colours kept, in
  the theme's own shades; printing is never affected.
- **Recent files:** the empty window lists the last PDFs opened; × takes one off the list, Clear
  empties it, ⋯ → Show recent files turns the list off (or on again).
- **Size:** Ctrl + wheel zooms around the pointer, a tenth a notch, at once. Ctrl + / Ctrl − and
  the "− 100% +" bar at the bottom glide through the zoom steps (a click on the percentage =
  actual size). Ctrl+0 (or Ctrl+1) actual size, Ctrl+9 (or Ctrl+2) fit page. A PDF opens with its
  whole first page in view, in a window sized to it the first time.
- **Sidebar:** F9 opens the page thumbnails in a column beside the pages, which move aside for it.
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
- **Updates:** ⋯ → Check for updates; a new version is also offered by itself once a day (⋯ →
  Check daily turns that off). "Skip this version" leaves that one alone.
- **Theme:** the half-circle button cycles System → Light → Dark → OLED. Remembered, with the
  window size and zoom, in `%APPDATA%\Skyleaf\settings.txt`.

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

Tests: `cargo test` (layout and tile maths, settings, print placement, and real PDFium rendering of
a generated PDF into a bitmap and into a GDI device context).

Start-up measurements: `.\tools\bench.ps1 -Pdf file.pdf -Exe target\release\skyleaf.exe`
(test PDFs: `python tools\make_test_pdf.py target\testpdf`). The app icon is drawn by
`cargo run --example make_icon`.

## How it is fast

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
