<p align="center"><img src="resources/icon-256.png" width="104" alt=""></p>
<h1 align="center">Skyleaf</h1>
<p align="center"><b>A fast, quiet PDF reader, photo viewer and plain-text notepad for Windows.</b><br>
Free and open source. No account, no ads, nothing to install.</p>

<p align="center">
<a href="https://github.com/zoranmod/skyleaf/releases/latest"><img src="https://img.shields.io/github/v/release/zoranmod/skyleaf?label=latest" alt="Latest release"></a>
<a href="https://github.com/zoranmod/skyleaf/releases"><img src="https://img.shields.io/github/downloads/zoranmod/skyleaf/total?label=downloads" alt="Downloads"></a>
<a href="LICENSE"><img src="https://img.shields.io/badge/licence-Apache--2.0-blue" alt="Licence: Apache 2.0"></a>
<img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078d4" alt="Windows 10 and 11">
</p>

<p align="center"><b><a href="https://github.com/zoranmod/skyleaf/releases/latest">Download for Windows</a></b> &nbsp;·&nbsp; <a href="docs/manual.md">Manual</a> &nbsp;·&nbsp; <a href="#how-it-compares">How it compares</a></p>

![A PDF open in Skyleaf's Dark theme, with numbered page thumbnails beside it](docs/images/pdf-dark.png)

## Why Skyleaf

- **It is there at once.** On the PC it is made on, the first page of a PDF is on screen about a quarter of a second after Skyleaf starts. While Skyleaf is running, the next file takes about 0.05 seconds.
- **One app for PDFs, photos and notes.** Photos and PDFs share the same window, keys and look. No browser around your document, no library to import your photos into.
- **It stays out of the way.** Clean view removes everything but the page or the photo.
- **Your files stay yours.** Skyleaf opens them on your PC and sends them nowhere. The only thing it asks the internet for is whether there is a new version, and you can turn that off.
- **Small and portable.** A 7 MB download. Unzip it and run it. To remove it, delete the program folder. Back up `%APPDATA%\Skyleaf` before removing your profile. It contains your notes and settings.

## A closer look

### Keep a note beside your work

Press **Ctrl+N** to open **Notes** without leaving a document. Your tabs, positions, pin and opacity return next time. Pin a shopping list, meeting agenda or reminder above other windows, adjust its opacity and keep typing. Type or use the microphone button for [Windows voice typing](https://support.microsoft.com/en-us/accessibility/windows/use-voice-typing-to-talk-instead-of-type-on-your-pc). Use **Ctrl+Enter** to turn a line into a task or mark it done. Move to the edge to bring the controls back. Add tabs with **+**, drag a tab out to make a separate window or drop it on another note’s title to join it. Minimized notes stay in the notification area.

![Two note tabs with the microphone, pin and opacity slider visible](docs/images/skyleaf-notes.png)

Open **.txt**, **.md** and **.log** files as plain text. Edits save automatically after a short pause. New notes stay in Skyleaf. Use **Ctrl+S** to export a copy, or **⋯ → Open drafts** to recover a closed note. Files you open are edited in place. Enable **Open at sign-in** on individual reminders. Choose supported file types in **Settings → General → Set defaults**. [Read the notes guide](docs/manual.md#plain-text-notes).

### Clean view: just the page, just the photo

Press **Ctrl+Shift+F** and the window becomes the paper itself. Pin it above your other windows and let it fade while you work next to it. Good for a recipe, a plan, a reference picture.

![A PDF page and a photo in clean view, without any window around them](docs/images/clean-view.png)

### Photos

Browse a folder with the arrow keys, zoom around the pointer with the wheel, and see every pixel sharp. **Save rotation** turns a JPEG without compressing it again, including most photos from phones.

![A photo in the Light theme with the folder's pictures beside it](docs/images/photo-light.png)

### Two documents, side by side

Compare two versions, or a plan and its photo. Link them and they scroll together.

![Two PDFs next to each other in one window](docs/images/side-by-side.png)

### Write on a PDF

Fill in forms, or click anywhere and type a name, a date or a note, even on a scan. Your text prints with the page and can be changed later.

![Typing a note on a PDF page](docs/images/add-text.png)

<table>
<tr>
<td width="50%"><img src="docs/images/photo-oled.png" alt="A night photo in the OLED theme"><br><b>Four themes.</b> System, Light, Dark and OLED, which is truly black.</td>
<td width="50%"><img src="docs/images/settings.png" alt="The Appearance page of Settings"><br><b>Settings that explain themselves.</b> Changes apply at once.</td>
</tr>
</table>

## What it does

| Photos | PDFs | Both |
|---|---|---|
| JPEG, PNG, WebP, GIF, BMP, TIFF, ICO | Search as you type, accents don't matter (*sta* finds *Šta*) | Tabs or separate windows |
| HEIC and AVIF with Windows' codecs | Forms and passwords | Clean view, pin on top, fade |
| Rotation saved without quality loss | Add text, also on scans | Side by side, with linked scrolling for PDFs |
| Copy, export as PNG, Recycle Bin | Links, contents, page thumbnails | Printing with a real preview |
| Contact sheets and standard photo sizes on paper | Night pages: dark paper, light text | Keys for nearly everything |
| | Reopens where you stopped | Optional thumbnails in Explorer |

The [manual](docs/manual.md) has all of it, with the keys.

## How it compares

There are good viewers already. This is where Skyleaf differs, and where another one is the better choice.

| If you use | Skyleaf gives you | Stay with it for |
|---|---|---|
| **Windows Photos** | Your PDFs in the same viewer, and a clean view that is only the picture | [Editing](https://support.microsoft.com/en-us/windows/edit-photos-and-videos-in-windows-a3a6e711-1b70-250a-93fa-ef99048a2c86): crop, filters, enhance, and videos |
| **Microsoft Edge** for PDFs | A window that is only your document, without a browser around it, and your photos too | [Highlighting, drawing](https://learn.microsoft.com/en-us/deployedge/microsoft-edge-pdf), read aloud and translation |
| **Adobe Acrobat Reader** | A 7 MB portable folder instead of an installation, and your photos too | [Comments, highlights and signing](https://helpx.adobe.com/reader/desktop/faq.html), forms with calculations |
| **SumatraPDF** | Made for photos as much as for PDFs: the folder's pictures beside the one you see, rotation saved without recompressing, photo sizes for printing | [E-books, comics and more formats](https://www.sumatrapdfreader.org/docs/Supported-document-formats), [highlights and other annotations](https://www.sumatrapdfreader.org/docs/Editing-annotations) |
| **IrfanView** | PDFs without a plugin, and free at work too (IrfanView is [free for private use](https://www.irfanview.com/eula.htm)) | Batch conversion, effects and many more image formats |

*As of December 2026, from each app's own pages. Something wrong or out of date? Please [open an issue](https://github.com/zoranmod/skyleaf/issues).*

Skyleaf focuses on reading PDFs, browsing photos and writing quick notes. For advanced photo editing, PDF layout changes or highlighting, use a dedicated editor.

## Get it

1. Download `Skyleaf-<version>-win-x64.zip` from the [latest release](https://github.com/zoranmod/skyleaf/releases/latest).
2. Extract the whole folder to a place you can keep, such as `%LOCALAPPDATA%\Programs\Skyleaf`.
3. Run `skyleaf.exe`.

**Windows says it doesn't know the app?** The files are not signed yet. Choose **More info → Run anyway**. Each release has a SHA-256 checksum to compare with.

**Open files with Skyleaf by default:** right-click a PDF, photo or text file → **Open with** → **Choose another app** → **Choose an app on your PC** → `skyleaf.exe` → **Always**.

**Updating:** **⋯ → Check for updates → Install and restart**. Skyleaf checks the download and opens your files again. With several windows open, the new version starts once you have closed them all.

It needs Windows 10 version 1703 or later, 64-bit. Updating from the app needs version 1803.

## The keys worth knowing

| | |
|---|---|
| **Ctrl+O** open · **Ctrl+P** print · **F10** menu · **Ctrl+,** settings | **Ctrl+Shift+F** clean view · **Ctrl+Shift+T** pin on top · **F9** thumbnails |
| **← →** next photo or page · **Page Down / Space** next page | **Ctrl+F** find · **Ctrl+G** go to page · **Ctrl+T** add text |
| **Ctrl+R** rotate · **Ctrl+S** save · **F12** save a copy | **Ctrl+9** fit · **Ctrl+0** actual size · **Ctrl+I** night pages |

## More

- [Manual](docs/manual.md): every feature, and thumbnails and printing in Explorer
- [Building Skyleaf](docs/building.md): Rust, GPUI and PDFium, and how it is fast
- [Report a problem or suggest something](https://github.com/zoranmod/skyleaf/issues)

## Licences

Skyleaf: Apache-2.0. GPUI: Apache-2.0. PDFium and its parts: BSD-3-Clause / Apache-2.0 and
others, see `vendor/pdfium/LICENSE` and `vendor/pdfium/licenses/`.
The Rust crates built into skyleaf.exe are all permissive (MIT, Apache-2.0, BSD, Zlib and
similar); `python tools/third_party.py <out.txt>` gathers their notices, which the release zip
carries as `licenses/rust-crates.txt`.
