<p align="center"><img src="resources/icon-256.png" width="96" alt=""></p>
<h1 align="center">Skyleaf</h1>
<p align="center"><b>Read PDFs, browse photos and keep plain-text notes on Windows.</b><br>
Free and open source. Extract the ZIP and run the app.</p>

<p align="center">
<a href="https://github.com/zoranmod/skyleaf/releases/latest"><img src="https://img.shields.io/github/v/release/zoranmod/skyleaf?label=latest" alt="Latest release"></a>
<a href="LICENSE"><img src="https://img.shields.io/badge/licence-Apache--2.0-blue" alt="Apache 2.0 licence"></a>
<img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078d4" alt="Windows 10 and 11">
</p>

<p align="center"><b><a href="https://github.com/zoranmod/skyleaf/releases/latest">Download for Windows x64</a></b> &nbsp;·&nbsp; <a href="#notes">Notes</a> &nbsp;·&nbsp; <a href="#pdfs">PDFs</a> &nbsp;·&nbsp; <a href="#photos">Photos</a> &nbsp;·&nbsp; <a href="docs/manual.md">Manual</a></p>

![A PDF page, a photo with its controls showing, and a note: three windows of one design](docs/images/clean-view.png)

**Your document fills the window.** Move the pointer inside, or press **F6**, and the controls appear on it. They fade away as you read or type. Drag the top to move the window, even when the controls are hidden.

![One window with a note, a PDF and a photo as tabs, each in front in turn](docs/images/shared-tabs.png)

**Notes, PDFs and photos share one window.** Drag a tab into another window, drop a file on it, or press **+** for a blank note. Drag a tab out to give it a window again.

**Windows click together.** Move one near another, or into a corner of the screen, and the edges meet. Resize it, and it stops at the height of its neighbour. Hold **Shift** to move freely. **Ctrl+Shift+F** fits a window to its content, **Ctrl+Shift+T** pins it above your work.

## Getting started

1. Download `Skyleaf-<version>-win-x64.zip` from the [latest release](https://github.com/zoranmod/skyleaf/releases/latest). The download is about 7 MB.
2. Extract the **whole folder** to a writable location, such as `%LOCALAPPDATA%\Programs\Skyleaf`. Keep the files together.
3. Run `skyleaf.exe`. Drop a file onto the window, press **Ctrl+O** to open one, or **Ctrl+N** to start a note.

**Already using Skyleaf?** Save your work, close other Skyleaf windows and choose **Settings → About → Check for updates → Install and restart**.

Skyleaf runs on 64-bit Windows 10 (1703 or later) and Windows 11. In-app updates require Windows 10 1803 or later. The binaries are unsigned. A SHA-256 file accompanies each ZIP so you can check the download.

## Notes

![A note on clear glass over a lake at dusk: the words stay solid, the picture behind shows through](docs/images/notes-glass.png)

**The words stay solid, only the glass fades.** Press **Ctrl+N** and write. Move the slider and the sheet turns from frosted to nearly clear, so a list can lie on your work all day without hiding it. Over a bright or busy page Skyleaf keeps enough glass for the text to be read.

<table>
<tr>
<td width="50%"><img src="docs/images/skyleaf-notes.png" alt="A note with two tabs and a checklist"><br><b>One sheet.</b> Add a tab at the top, pin the note and adjust the glass at the foot. The controls appear when you reach for them, and the glass stays as it is. <b>Ctrl+Enter</b> makes a task, a click checks it.</td>
<td width="50%"><img src="docs/images/notes-find.png" alt="The Find a note window listing notes by their first line"><br><b>Find any note.</b> Press <b>Ctrl+Shift+P</b> and type a word from it. Each note is called by its first line, no file names needed.</td>
</tr>
</table>

- **Everything saves as you type.** Choose **Notes** on the start screen to resume your notebook. **Ctrl+N** starts a fresh note. Close a tab by mistake and **Undo** brings it back.
- **Existing text files autosave in place.** Skyleaf opens `.txt`, `.md` and `.log` as plain text. Press **F12** before editing if you want to work on a copy.
- **Notes at sign-in.** Turn on **Settings → General → Bring notes back at sign-in**, or choose **⋯ → Open at sign-in** in single notes.
- **Light as a note should be.** A note opens in about 50 ms and takes next to no processor time while it rests.

[Everything notes can do](docs/manual.md#plain-text-notes)

## PDFs

Search with **Ctrl+F**, jump to a page with **Ctrl+G** or use the thumbnails. Skyleaf remembers where you stopped. **Ctrl+I** darkens pages on screen while keeping the PDF and printed page unchanged.

![The Six Ridges guide open in Dark theme with numbered thumbnails beside the page](docs/images/pdf-dark.png)

<table>
<tr>
<td width="50%"><img src="docs/images/side-by-side.png" alt="Two editions of the trail guide in a split window"><br><b>Compare editions.</b> Open two tabs and press <b>Ctrl+\</b> to see them side by side. Link their scrolling with <b>Ctrl+Shift+L</b>.</td>
<td width="50%"><img src="docs/images/add-text.png" alt="Adding a reminder to the page with the text tool"><br><b>Fill forms or add text.</b> Press <b>Ctrl+T</b> and click anywhere, even on a scan. Your text prints with the page. Double-click it to edit it later.</td>
</tr>
</table>

Use **Ctrl+S** to save a PDF or **F12** for a copy. Added text leaves the original page underneath intact. It cannot redact information.

## Photos

Open a picture and browse its folder with **←** and **→**. Turn the wheel to zoom around the pointer. Double-click to switch between fit and actual pixels.

![A lake at dusk in Light theme with folder thumbnails beside it](docs/images/photo-light.png)

- **Formats** include JPEG, PNG, WebP, GIF (first frame), BMP, TIFF and ICO. HEIC, HEIF and AVIF need a compatible Windows codec.
- **Ctrl+R** turns the view. **Save rotation** changes the file. For JPEG it updates the orientation without recompressing the photo. For supported PNGs it rotates the pixels. **F12** exports a PNG copy.
- **Ctrl+P** opens print preview. Choose a photo size or lay out a contact sheet. [Optional Explorer integration](docs/manual.md#explorer-thumbnails-and-printing) adds PDF thumbnails and **Print with Skyleaf** for mixed selections.

<details>
<summary>See the photo viewer in OLED</summary>

![A night scene in the OLED viewer with a black background](docs/images/photo-oled.png)

</details>

## Settings

Press **Ctrl+,** in a PDF, photo or note to open Settings in its own window. Choose whether photos and PDFs open in tabs or windows, whether the window fits the content and when thumbnails appear. **General → Default apps → Set defaults…** opens the Windows file association settings.

<table>
<tr>
<td width="50%"><img src="docs/images/settings-general.png" alt="General settings for photos, PDFs, default apps and startup reminders"><br><b>General</b> lets you manage startup reminders and choose how each file type opens.</td>
<td width="50%"><img src="docs/images/settings.png" alt="Appearance settings in Dark theme"><br><b>Appearance</b> controls the shared theme, control size and Night pages. Adjust the glass in each window.</td>
</tr>
</table>

Back up `%APPDATA%\Skyleaf` before moving to a new PC or removing your profile. It holds local drafts, tabs and preferences. Keep separate backups of files you opened from other folders. Update checks use GitHub and can be turned off.

## Keyboard shortcuts

| Action | Keys |
|---|---|
| Show controls · dismiss · menu · settings | **F6** · **Esc** · **F10** · **Ctrl+,** |
| Open a file · save a copy · print a PDF or photo | **Ctrl+O** · **Ctrl+Shift+S** or **F12** · **Ctrl+P** |
| New note · find a note · make or check a task | **Ctrl+N** · **Ctrl+Shift+P** · **Ctrl+Enter** |
| Fit window to content · pin on top · glass | **Ctrl+Shift+F** · **Ctrl+Shift+T** · **Ctrl+Shift+O** |
| Thumbnails · side by side · move tab to new window | **F9** · **Ctrl+\\** · **Ctrl+Shift+N** |
| Find · go to page · add text to a PDF | **Ctrl+F** · **Ctrl+G** · **Ctrl+T** |
| Fit · actual size · rotate | **Ctrl+9** · **Ctrl+0** · **Ctrl+R** |

<details>
<summary>How Skyleaf compares with other viewers</summary>

| If you use | Skyleaf gives you | Stay with it for |
|---|---|---|
| **Windows Photos** | Your PDFs in the same viewer, and a frameless photo window | [Editing](https://support.microsoft.com/en-us/windows/edit-photos-and-videos-in-windows-a3a6e711-1b70-250a-93fa-ef99048a2c86): crop, filters, enhance, and videos |
| **Microsoft Edge** for PDFs | A window that is only your document, without a browser around it, and your photos too | [Highlighting, drawing](https://learn.microsoft.com/en-us/deployedge/microsoft-edge-pdf), read aloud and translation |
| **Adobe Acrobat Reader** | A portable download of about 7 MB and a photo viewer | [Comments, highlights and signing](https://helpx.adobe.com/reader/desktop/faq.html), forms with calculations |
| **SumatraPDF** | Folder thumbnails, JPEG orientation changes and photo print sizes | [E-books, comics and more formats](https://www.sumatrapdfreader.org/docs/Supported-document-formats), [highlights and other annotations](https://www.sumatrapdfreader.org/docs/Editing-annotations) |
| **IrfanView** | PDFs and photos in one portable app, free at work too (IrfanView is [free for private use](https://www.irfanview.com/eula.htm)) | Batch conversion, effects and many more image formats |

*As of December 2026, from each app's own pages. Something wrong or out of date? Please [open an issue](https://github.com/zoranmod/skyleaf/issues).*

Skyleaf focuses on reading PDFs, browsing photos and writing quick notes. For advanced photo editing, PDF layout changes or highlighting, use a dedicated editor.

</details>

## More

- [Manual and keyboard shortcuts](docs/manual.md)
- [Building Skyleaf with Rust, GPUI and PDFium](docs/building.md)
- [Report a problem or suggest a change](https://github.com/zoranmod/skyleaf/issues)

## Licences

Skyleaf and GPUI use Apache-2.0. PDFium and its components use BSD-3-Clause, Apache-2.0 and other licences. See `vendor/pdfium/LICENSE` and `vendor/pdfium/licenses/`.
Skyleaf's text is set in [Inter](https://rsms.me/inter/), built into the app under the [SIL Open Font License](resources/fonts/Inter-OFL.txt). Nothing is installed in Windows.
Run `python tools/third_party.py <out.txt>` to collect the notices for Inter and the Rust dependencies, included in the ZIP as `licenses/rust-crates.txt`.
