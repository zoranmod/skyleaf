# Skyleaf manual

Everything Skyleaf does, with its keys. The short tour is on the [front page](../README.md).

Open **Settings** with Ctrl+, or from ⋯. In **Appearance**, **Control size** scales the menus and
toolbars from 50% to 150% in 5% steps. **Shortcuts** groups the keys under Files, Reading and Editing.
Changes take effect immediately and are saved in `%APPDATA%\Skyleaf\settings.txt`.
Move the viewer to choose where the next image or PDF opens. Skyleaf remembers the
upper-left corner in `%APPDATA%\Skyleaf\window.txt` and adjusts the position when a
larger page or photo needs more room. Maximizing the window keeps your saved position.

## Plain-text notes

Press **Ctrl+N** or choose **Notes** on the start screen or in the ⋯ menu. Skyleaf brings back your notes, or opens an empty one the first time. You can close the PDF or photo and keep the note open. A note is called by its first line.

### The glass

![A note on clear glass: the words stay solid, the picture behind shows through](images/notes-glass.png)

- The text is always solid. The slider at the foot of a note changes only the glass under it, from 100% down to 10%, so you can read a note and see what is behind it at the same time. What shows through is live.
- Over a bright or busy background Skyleaf keeps enough glass for the text to stay readable, whatever the slider says. A small mark on the slider shows where that begins. The letters also get a soft ground of their own as the glass thins out.
- The blurred part is a picture taken when you move or resize the note, bring another window to the front, or the light just outside its edges changes. A change only behind the middle of a note waits for one of these. A resting note takes next to no processor time.
- If **Transparency effects** are off or a contrast theme is on in Windows, notes have a solid background. In the OLED theme the glass is black.

### Windows and tabs

- Move the pointer over the title row or the foot to see the controls: **+** for a new note, the pin, and the glass. They leave by themselves. **Esc** hides them at once, **F10** opens the menu, and **F6** puts the keyboard on them: **Tab** moves, **Enter** presses, the arrow keys change the glass.
- **Ctrl+N** opens a new tab, **Ctrl+Tab** and **Ctrl+Shift+Tab** switch. Drag a tab along the row to move it, or out of the row to give it a window (**Ctrl+Shift+N**). Drop its title on another note's title row to join them. When the tabs don't fit, **+6** at the end of the row lists them all.
- Edges snap together as you move notes. Hold **Shift** to bypass it.
- Click the pin or press **Ctrl+Shift+T** to keep a note above other windows. Pinning leaves the glass as it is. **Ctrl+Shift+O** steps through four strengths of glass.

### Writing

- **Ctrl+Enter** turns a line into a task. Click its box, or press Ctrl+Enter again, to check it. **Enter** goes on with the list, and on an empty task ends it. Markdown files use `- [ ]` and `- [x]`. **Ctrl+Z** undoes each of these.
- **Ctrl+F** finds text in this note. **Enter** or **F3** goes forward, **Shift+Enter** or **Shift+F3** back.
- **Ctrl+P** finds a note by any words in it, without regard to case or accents. It lists all your notes, open or closed, and the files you kept with them, newest first. Use the arrow keys, **Page Down** or the wheel to go through them. If nothing fits, **Enter** starts a note with what you typed.
- **Ctrl++**, **Ctrl+−** and **Ctrl+0** change the text size, as does **Text size** in the menu.

![The Find a note window with two notes](images/notes-find.png)

### Saving

- Notes save by themselves, about 0.4 seconds after you stop typing and every 3 seconds while you go on. No file name is needed. **Ctrl+S** saves at once and says so, **F12** or **⋯ → Save a copy…** puts a copy in a file of your choice.
- **Editing a text file you opened updates that file automatically**, usually after 0.9 seconds and at least every 3 seconds while you go on. Use **F12** first if you want to keep the original as it is.
- **Ctrl+W**, a middle click or the **×** on a tab closes a note at once. **Undo** stands at the foot of the window for five seconds. After the last note an empty one stays just as long, and then closes by itself if you don't write in it. The text stays on disk either way: find it again with Ctrl+P.
- Closing a window with the upper-right **×** keeps its tabs for next time. Minimize hides the note beside the Windows clock: click the leaf to bring the notes back, or right-click it for the list.
- Open a `.txt`, `.md` or `.log` file with **Ctrl+O**, drop it onto the reader or use **Open with** in Explorer. Skyleaf reads UTF-8 with or without a BOM and UTF-16 with a BOM, up to 4 MiB per file, and keeps a file's encoding and line endings. If the original changed elsewhere, your edits go to a separate note.
- If a note can't be saved, **Not saved yet** stays at its foot while Skyleaf keeps trying. **Kept as a separate note** means that your edits are safe in a note of their own, which **Ctrl+P** finds.
- Everything is in `%APPDATA%\Skyleaf`: the text in `Drafts`, the windows and tabs in `notebook.txt`. Keep a backup of that folder.

### At sign-in

- **Settings → General → Bring notes back at sign-in** opens all your notes where you left them, without taking the keyboard.
- To bring back only some, choose **⋯ → Open at sign-in** in each of them (up to 24). **Single notes at sign-in → Show list** in Settings shows and stops them.

### Voice typing

- Choose **⋯ → Voice typing…** or press **Win+H**, wait until Windows shows **Listening**, and stop it on the Windows panel before you change tabs.
- [Windows voice typing](https://support.microsoft.com/en-us/accessibility/windows/use-voice-typing-to-talk-instead-of-type-on-your-pc) uses online speech recognition. Windows manages the microphone; Skyleaf does not receive or store the audio. Use **Win+Space** to switch input languages. Windows 11 lists Croatian (Croatia) as supported. Recognition of Bosnian or Serbian using that setting can vary.

In the reader, **Settings → General → Default apps → Set defaults…** opens Windows Settings, where you choose which PDFs, images and text formats open with Skyleaf. You can also run `skyleaf.exe --note` to open your notes directly.

## Photos

![A lake at dusk with a strip of photos from the same folder](images/photo-light.png)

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

![A PDF in Dark theme with thumbnails beside the page and the glass bar below](images/pdf-dark.png)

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
  actual size). The first sign on the bar fits the page; a second click fits the width. Ctrl+0 (or
  Ctrl+1) actual size, Ctrl+9 (or Ctrl+2) fit page. A window opens as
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
- **Theme** — Choose **System**, **Light**, **Dark** or **OLED** in Settings → Appearance. The reader and the notes share it.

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
