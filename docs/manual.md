# Skyleaf manual

Everything Skyleaf does, with its keys. The short tour is on the [front page](../README.md).

Open **Settings** with Ctrl+, or from ⋯. In **Appearance**, **Control size** scales the menus and
toolbars from 50% to 150% in 5% steps. **Shortcuts** groups the keys under Files, Reading and Editing.
Changes take effect immediately and are saved in `%APPDATA%\Skyleaf\settings.txt`.
Move the viewer to choose where the next image or PDF opens. Skyleaf remembers the
upper-left corner in `%APPDATA%\Skyleaf\window.txt` and adjusts the position when a
larger page or photo needs more room. Maximizing the window keeps your saved position.

## Plain-text notes

Press **Ctrl+N** or choose **Notes** on the start screen or in the ⋯ menu. Skyleaf resumes your notes or opens an empty note the first time. You can close the PDF or photo and keep the note open. In a note, **+** or **Ctrl+N** opens a new tab with the same window size, position and opacity.

### Tabs and windows

- Move to the top or bottom edge to show the controls. Drag the top margin to move the window. Press **Esc** to leave clean view or **Ctrl+Shift+F** to toggle it. **F10** opens the menu. **F6** focuses the controls. Use **Tab** or **Shift+Tab** to move, **Enter** to activate, the arrow keys to adjust opacity and **Esc** to return to the editor.
- **Ctrl+Tab** and **Ctrl+Shift+Tab** switch notes. Drag a tab out or press **Ctrl+Shift+N** to give it a window. Drag the detached title onto another note’s title bar to join them. Edges snap together as you move notes. Hold **Shift** to bypass edge snapping.
- Click the pin or press **Ctrl+Shift+T** to keep a reminder above other windows. Drag the opacity slider from 50% to 100%. You can keep typing while the note is translucent. The slider affects every tab in the current note window. You can turn off the pin while keeping the same opacity. **Ctrl+Shift+O** cycles opacity.

### Autosave and recovery

- Notes save inside Skyleaf after about 0.4 seconds without typing, about every 3 seconds during continuous typing, and before switching or closing a tab. No file name is required. **Ctrl+S**, **F12** or **⋯ → Save a copy…** exports the current note. Later changes stay in Skyleaf.
- **Editing a text file you opened updates that file automatically**, usually after 0.9 seconds. Use **F12** to switch to another file. Pinning the file or grouping it with other tabs also adds the local file to the notebook. Opening an unrelated PDF, photo or text file does not reopen your notebook.
- Keep a backup of `%APPDATA%\Skyleaf`. The local text is in `Drafts` and `notebook.txt` records open tabs, the active tab, window positions, text zoom, pin and opacity. Use **⋯ → Open drafts…** for older drafts or a closed note.
- New notes use UTF-8. Existing files keep their encoding and line endings. If the original changed elsewhere, Skyleaf tries to keep your edits in a separate draft. Use **Save as** to choose a different file. If saving fails or a paste is incomplete, check the text and save before leaving.

![The active Note 1 tab and two file tabs after reopening Skyleaf](images/notes-restored.png)

*After reopening Notes, the photo ideas are still in the active tab beside the route and packing list.*

### Editing and finding text

- Open a `.txt`, `.md` or `.log` file with **Ctrl+O**, drop it onto the reader or use **Open with** in Explorer. Markdown stays plain text. Notes support UTF-8 with or without a BOM and UTF-16 with a BOM, up to 4 MiB per file.
- **Ctrl+Enter** adds a checkbox to a line. Press it again to check or uncheck the task. Markdown files use standard `- [ ]` and `- [x]` markers. Use **Ctrl+Z** to undo.
- **Ctrl+F** opens Find. **Enter** or **F3** goes forward, **Shift+Enter** or **Shift+F3** goes back. **Esc** closes Find. **Ctrl++**, **Ctrl+−** and **Ctrl+0** change or reset the text size.

![The Find bar at the bottom of a checklist with the word camera highlighted](images/notes-find.png)

### Voice typing

- To dictate, put the caret in a note and click **Microphone → Start voice typing** or press **Win+H**. Wait until Windows shows **Listening**. Click the microphone on the Windows panel to stop. Stop before changing apps or tabs. Text entered this way uses the same undo and autosave features as typing.
- [Windows voice typing](https://support.microsoft.com/en-us/accessibility/windows/use-voice-typing-to-talk-instead-of-type-on-your-pc) uses online speech recognition. Windows manages the microphone and recognition model. Skyleaf does not receive or store the audio. Use **Win+Space** to switch input languages, or **Microphone → Language settings…** to add one. Windows 11 lists Croatian (Croatia) as supported. Recognition of Bosnian or Serbian using that setting can vary.

### Theme and opacity

- Use the theme icon beside **⋯** to choose **System**, **Light**, **Dark** or **OLED**. The reader and all note tabs share this setting.
- Clean notes use a softly blurred background where Windows supports it. The material refreshes after moving or resizing the note. OLED and disabled transparency effects use a solid background. A small dot indicates unsaved changes while controls are hidden.

<img src="images/notes-theme.png" width="328" alt="The note theme menu with Light selected among System, Light, Dark and OLED">

### Closing, restoring and starting notes at sign-in

- **Ctrl+W** or the small tab **×** asks before removing a saved note from the notebook and stopping its sign-in reminder. The draft or original file stays on disk. Closing a window with the upper-right **×** keeps its tabs for next time. Minimize hides the note in the Windows notification area. Click the Skyleaf Notes icon to restore it or right-click for **Restore notes**, individual notes and **Exit notes**. If the tray is unavailable, each visible note window gets a taskbar button.
- Use **⋯ → Open at sign-in** on up to 24 local notes. They reopen without requesting focus and keep their last pin and opacity. Pinning alone never enables startup. Manage them in **Settings → General → Startup reminders → Show list**. Disabling a reminder leaves the file intact.

<img src="images/notes-tray.png" width="332" alt="Skyleaf Notes tray menu with Open drafts, Restore notes, three individual files and Exit notes">

*Right-click the leaf near the clock and choose a tab by name. Use **Restore notes** to bring back the group.*

- In the reader, **Settings → General → Default apps → Set defaults…** opens Windows Settings. Choose which supported PDFs, images and plain-text formats to open with Skyleaf.

You can also run `skyleaf.exe --note` to resume your notebook directly.

## Photos

Open a photo with **Ctrl+O**, drop it onto the window, or use Explorer’s **Open with** menu. Photos and PDFs can share the same tabs or sit side by side. Skyleaf reads JPEG, PNG, GIF (first frame), BMP, TIFF, WebP and ICO using Windows codecs. HEIC, HEIF and AVIF require a compatible installed codec. Camera orientation is applied automatically.

- Use **Left / Right** or the arrows at the sides to browse the folder in Explorer name order. **Home / End** jump to the first or last photo. The size bar shows the current photo’s place in the folder.
- Turn the wheel to zoom around the pointer, a tenth a notch, at once; drag to pan. The − and + buttons and **Ctrl + / Ctrl −** glide through the zoom steps. **Ctrl+9** (or Ctrl+2) fits the photo up to 100%, keeping smaller images centred at their original size. **Ctrl+0** (or Ctrl+1) displays one photo pixel per screen pixel. Double-click switches between the two.
- **Ctrl+R / Ctrl+Shift+R** rotate right or left. Skyleaf remembers the view. To change the file, click **Save rotation** after turning it or press **Ctrl+S**. You can also find the action in the right-click and ⋯ menus.
- **JPEG** keeps its original compressed image and stores the turn in EXIF. **PNG** rotates the pixels, preserving supported 8-bit and 16-bit samples and transparency. If Skyleaf cannot safely keep the file’s format or metadata, it leaves the original alone.
- **F12 → Export PNG copy…** writes the displayed frame at full resolution with the rotation applied to the pixels. Use this for other formats or apps that ignore EXIF. The copy is an 8-bit PNG without the original metadata. It is limited to 16,384 pixels per side and 224 MiB of decoded RGBA. Choose a different filename from the original.
- **Ctrl+C** copies the displayed orientation, and **Ctrl+P** opens the print preview. Right-click for **Show in folder**. **Delete** asks before moving the photo to the Recycle Bin.
- **Ctrl+Shift+F** wraps the clean window around the photo. Pin and fade work here too. **Image sidebar** in Settings → Reading controls the folder thumbnail strip.

To list Skyleaf among Windows’ available apps for PDFs, photos and plain-text files, run `tools/register.ps1 -Exe <path-to-skyleaf.exe>`. Use `-Remove` to undo the per-user registration.

## PDFs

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
  Move to the bottom centre for Notes, Pin, zoom and Fit. Move back to the page to hide the controls.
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
  or open a dialog. Use **Pinned opacity** in ⋯ while pinned, or in Settings → Appearance. Drag the slider from 50% to 100% in steps of 5%.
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
