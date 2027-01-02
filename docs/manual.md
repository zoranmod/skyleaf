# Skyleaf manual

Everything Skyleaf does, with its keys. The short tour is on the [front page](../README.md).

## Window controls

Move the pointer anywhere inside a PDF, photo or note to show its controls. They appear inside the window without moving the content. On a PDF or photo they sit on small pieces of glass. In a note the text under them steps back until they hide again. Scroll one more step at the beginning or end to bring the first or last line clear of them, or click where the first line is to write there.

The controls stay visible while you point at a button or use the keyboard to navigate them. Otherwise they hide when you move the pointer out, start typing or leave the pointer still for 3.5 seconds. With Windows animations on, they fade in over 120 ms and out over 200 ms.

- Press **F6** to show and focus the controls, or right-click and choose **Show controls**. **Tab** and **Shift+Tab** move between them, **Enter** or **Space** activates one and **Esc** hides them. **F10** opens the ⋯ menu. Look there for zoom and page commands in narrow windows.
- The **+** after the last tab opens a blank note in this window, even next to a PDF or photo. **Ctrl+Shift+T** pins or unpins the window. The glass slider works independently. Use **← / →** for 5% steps, **Home / End** for 10% or 100%, or **Ctrl+Shift+O** to cycle through 75%, 50%, 25% and 100%.
- On a PDF or photo the slider changes the whole view. It returns to full opacity while you select text, search or edit. Glass has no effect on copies or prints.
- **Ctrl+Shift+F** or **⋯ → Fit window to content** sizes a free window around the page, photo or text. Press it again to return to the previous size. For a PDF or photo, **Ctrl+9** fits the content inside the window.
- Drag an empty spot along the top to move the window, even when the controls are hidden. Double-click there to maximize or restore it. In a note you can also drag an empty margin. Drag an edge or corner to resize.
- Drag a tab along the row to reorder it. Drop it on another Skyleaf window to join that group, or drag it out to the desktop to give it a window of its own. To move a single document into a group, drag its title onto the other window’s title row.
- Before a move, Skyleaf saves the note or draft. The new editor keeps your selection and reading position. Undo history starts over. Save PDF edits before dragging. If a file has changed elsewhere or the other window cannot open it, the original tab stays open.
- Each group has one taskbar button. Its title follows the document in front. Minimize sends the window to the taskbar. To put it beside the Windows clock instead, choose **⋯ → Hide to tray** when available. Right-click the leaf there and choose a title to bring it back.

Press **Ctrl+,** or choose **⋯ → Settings…**. Settings opens in its own window, even from a note. Drag the leaf, the title or any empty space to move it. Press **Esc** to close it.

In **Appearance**, **Control size** scales the menus and
window controls from 50% to 150% in 5% steps. **Shortcuts** groups the keys under Files, Reading, Editing and Notes.
Changes take effect immediately and are saved in `%APPDATA%\Skyleaf\settings.txt`.
Move the viewer to choose where the next image or PDF opens. Skyleaf remembers the
upper-left corner in `%APPDATA%\Skyleaf\window.txt` and adjusts the position when a
larger page or photo needs more room. Maximizing the window keeps your saved position.

## Plain-text notes

Press **Ctrl+N** for a blank note. Choose **Notes** on the start screen to resume your notebook or **Show all notes** in the notes tray menu to bring your note windows back. You can close the PDF or photo and keep the note open. A note is called by its first line.

### The glass

![A note on clear glass: the words stay solid, the picture behind shows through](images/notes-glass.png)

- The text is always solid. The slider at the foot of a note changes only the glass under it, from 100% down to 10%, so you can read a note and see what is behind it at the same time. What shows through is live.
- Over a bright or busy background Skyleaf keeps enough glass for the text to stay readable, whatever the slider says. A small mark on the slider shows where that begins. The letters also get a soft ground of their own as the glass thins out.
- The blurred part is a picture taken when you move or resize the note, bring another window to the front, or the light just outside its edges changes. A change only behind the middle of a note waits for one of these. A resting note takes next to no processor time.
- If **Transparency effects** are off or a contrast theme is on in Windows, notes have a solid background. In the OLED theme the glass is black.

### Windows and tabs

- A blank note keeps its size as you type. Text files open sized to the text, with room to scroll through long files. Skyleaf remembers the last size and position you chose by dragging an edge or corner. It keeps up to 128 file paths and window positions in `%APPDATA%\Skyleaf\text-windows.txt`. This does not reopen those files at sign-in.
- **Ctrl+N** opens a new tab. **Ctrl+Tab** and **Ctrl+Shift+Tab** switch tabs. **Ctrl+Shift+N** moves the current tab to a new window.
- As you move or resize a window, its edges snap to other Skyleaf windows, to their height or width, and to the edges and corners of the screen. Hold **Shift** to bypass snapping.
- After an update, or when Windows brings notes back at sign-in, notes that shared a window with a PDF or photo open in a window of their own.
- Click the pin or press **Ctrl+Shift+T** to keep a note above other windows. Pinning leaves the glass as it is. **Ctrl+Shift+O** steps through four strengths of glass.

### Writing

- **Ctrl+Enter** turns a line into a task. Click its box, or press Ctrl+Enter again, to check it. **Enter** goes on with the list, and on an empty task ends it. Markdown files use `- [ ]` and `- [x]`. **Ctrl+Z** undoes each of these.
- **Ctrl+F** finds text in this note. **Enter** or **F3** goes forward, **Shift+Enter** or **Shift+F3** back.
- **Ctrl+Shift+P** finds a note by any words in it, without regard to case or accents. It lists all your notes, open or closed, and the files you kept with them, newest first. Use the arrow keys, **Page Down** or the wheel to go through them. If nothing fits, **Enter** starts a note with what you typed.
- **Ctrl++**, **Ctrl+−** and **Ctrl+0** change the text size, as does **Text size** in the menu.

![The Find a note window with two notes](images/notes-find.png)

### Saving

- Notes save by themselves, about 0.4 seconds after you stop typing and every 3 seconds while you go on. No file name is needed. **Ctrl+S** saves at once. **Ctrl+Shift+S**, **F12** or **⋯ → Save a copy…** puts a copy in a file of your choice.
- **Editing a text file you opened updates that file automatically**, usually after 0.9 seconds and at least every 3 seconds while you go on. Use **F12** first if you want to keep the original as it is.
- **Ctrl+W**, a middle click or the **×** on a tab closes a note. **Undo** stays at the foot of the window for five seconds. After the last note an empty one stays just as long, then closes by itself if you don't write in it. Find the closed note again with **Ctrl+Shift+P**.
- Closing a window with the upper-right **×** keeps its tabs for next time.
- Open a `.txt`, `.md` or `.log` file with **Ctrl+O**, drop it onto the reader or use **Open with** in Explorer. Skyleaf reads UTF-8 with or without a BOM and UTF-16 with a BOM, up to 4 MiB per file, and keeps a file's encoding and line endings. If the original changed elsewhere, your edits go to a separate note.
- If a note can't be saved, **Not saved yet** stays at its foot while Skyleaf keeps trying. **Kept as a separate note** means that your edits are safe in a note of their own, which **Ctrl+Shift+P** finds.
- Everything is in `%APPDATA%\Skyleaf`: the text in `Drafts`, the windows and tabs in `notebook.txt`. Keep a backup of that folder.

### At sign-in

- **Settings → General → Bring notes back at sign-in** opens all your notes where you left them, without taking the keyboard.
- To bring back only some, choose **⋯ → Open at sign-in** in each of them (up to 24). **Single notes at sign-in → Show list** in Settings shows and stops them.

### Voice typing

- Right-click the text and choose **Voice typing…** or press **Win+H**, wait until Windows shows **Listening**, and stop it on the Windows panel before you change tabs.
- [Windows voice typing](https://support.microsoft.com/en-us/accessibility/windows/use-voice-typing-to-talk-instead-of-type-on-your-pc) uses online speech recognition. Windows manages the microphone; Skyleaf does not receive or store the audio. Use **Win+Space** to switch input languages. Windows 11 lists Croatian (Croatia) as supported. Recognition of Bosnian or Serbian using that setting can vary.

**Settings → General → Default apps → Set defaults…** opens Windows Settings, where you choose which PDFs, images and text formats open with Skyleaf. Run `skyleaf.exe --note` to resume your notebook or `skyleaf.exe --new-note` for a blank note.

## Photos

![A lake at dusk with a strip of photos from the same folder](images/photo-light.png)

Open a photo with **Ctrl+O**, drop it onto the window, or use Explorer’s **Open with** menu. Photos, PDFs and notes can share the same tabs. Photos and PDFs can also sit side by side. Skyleaf reads JPEG, PNG, GIF (first frame), BMP, TIFF, WebP and ICO using Windows codecs. HEIC, HEIF and AVIF require a compatible installed codec. Camera orientation is applied automatically.

- Use **Left / Right** or the arrows in the controls to browse the folder in Explorer name order. **Home / End** jump to the first or last photo. The controls show the current photo’s place in the folder when space allows.
- Turn the wheel to zoom around the pointer by 10% per notch. The − and + controls and **Ctrl + / Ctrl −** glide through the zoom steps. **Ctrl+9** (or Ctrl+2) fits the photo up to 100%, keeping smaller images centred at their original size. **Ctrl+0** (or Ctrl+1) displays one photo pixel per screen pixel. Double-click switches between the two.
- **Ctrl+R / Ctrl+Shift+R** rotate right or left. Skyleaf remembers the view. To change the file, choose **Save rotation** in the right-click or ⋯ menu after turning it, or press **Ctrl+S**.
- **JPEG** keeps its original compressed image and stores the turn in EXIF. **PNG** rotates the pixels, preserving supported 8-bit and 16-bit samples and transparency. If Skyleaf cannot safely keep the file’s format or metadata, it leaves the original alone.
- **Ctrl+Shift+S** or **F12** exports a PNG copy at full resolution with the rotation applied to the pixels. Use this for other formats or apps that ignore EXIF. The copy is an 8-bit PNG without the original metadata. It is limited to 16,384 pixels per side and 224 MiB of decoded RGBA. Choose a different filename from the original.
- **Ctrl+C** copies the displayed orientation, and **Ctrl+P** opens the print preview. Right-click for **Show in folder**. **Delete** asks before moving the photo to the Recycle Bin.
- **Ctrl+Shift+F** fits the window around the photo. Drag a fitted photo to move its window and **Shift+drag** to pan. **F9** toggles folder thumbnails. **Image sidebar** in Settings → Reading controls the strip.

To list Skyleaf among Windows’ available apps for PDFs, photos and plain-text files, run `tools/register.ps1 -Exe <path-to-skyleaf.exe>`. Use `-Remove` to undo the per-user registration.

## PDFs

![A PDF in Dark theme with thumbnails beside the page](images/pdf-dark.png)

- **Open** a PDF with Ctrl+O, drop it on the window or use "Open with → Skyleaf"
  in Explorer. The command line also accepts a PDF path, e.g. `skyleaf.exe file.pdf`. Images and PDFs open in separate windows by default.
  In **Settings > General**, choose **New window** or **New tab** independently for each.
  Files passed together in one command or drop stay together as tabs, text files too. Files opened
  later get their window from the Skyleaf already running, which is faster and takes less memory.
- **Tabs** appear on the title row when you open a second document. Ctrl+Tab / Ctrl+Shift+Tab switch tabs.
  Ctrl+W, a middle click or the × closes a tab. In tab mode, reopening a file in the same window selects its tab.
  Drag a tab to change its place or press Ctrl+Shift+N to give it a window of its own. Save PDF edits before moving a tab to another window. PDFs, photos and notes can share a window.
- **Side by side** shows two tabs together. Press **Ctrl+\\** or choose **⋯ → Side by side**.
  Drag the divider to share the width. Click a pane, then a tab to put it in that pane.
  **Ctrl+Shift+L** links scrolling page for page, keeping the lead one had when you linked them.
- **Move around:** mouse wheel or touchpad, drag an empty part of the page, the scroll bar on the
  right, Page Up / Page Down / Space, arrow keys (← → jump a page), Home / End. Click the page
  number in the controls (or press Ctrl+G) to type the page to go to. Each PDF reopens where you left
  it (`%APPDATA%\Skyleaf\positions.txt`).
- **Faster long scrolls:** keep turning the mouse wheel and it speeds up (up to six times), back to
  normal as soon as it pauses or turns the other way. Settings → Reading turns it off.
- **Fit window to content** (Ctrl+Shift+F) wraps the window around the page. Drag an edge or corner to scale the paper. Drag the top of the window or use **Alt+drag** to move it. Tall pages scroll into the next page.
  In **Settings → Reading**, set **Fit window to photos** and **Fit window to PDFs** independently.
  Small photos stay at their native size.
- **Snap** the window with Win+Arrow or choose a Snap Layout with Win+Z on Windows 11.
  In a snapped or maximized fitted window, pages fill the width in one continuous column.
  Drag out of the zone or restore the window to return to the paper shape.
- **Thumbnails** open beside the window. Pause at the left edge to peek when there is space outside.
  The strip opens on the left, or on the right if only that side fits. **F9** toggles thumbnails even
  when there is no room outside, making space inside the window in that case.
  In Settings → Reading, choose **Edge + F9**, **F9 only** or **Off**.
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
  Ctrl+S saves the file and Ctrl+Shift+S or F12 saves a copy. The text is a printable FreeText annotation.
  It leaves the underlying content intact and cannot be used to redact information.
  Skyleaf skips this tool for digitally signed PDFs and files that disallow annotations.
- **Forms:** a PDF with a form (AcroForm) shows its fields tinted blue; click a field and type
  (any keyboard layout), Tab moves to the next one, check boxes and lists work as usual. Ctrl+S
  saves into the same file, F12 saves a copy under another name; a tab with unsaved changes shows a
  dot, and closing it asks first. (XFA forms and form JavaScript are not supported.)
- **Rotate** with Ctrl+R for a quarter turn clockwise or Ctrl+Shift+R to turn back. Right-click for both directions. Skyleaf remembers the rotation per file and leaves the PDF unchanged.
- **Night pages:** Ctrl+I (or ⋯ → Night pages) draws pages dark with light text, colours kept, in
  the theme's own shades; printing is never affected.
- **Recent files** lists images and PDFs on the start screen. Press Up or Down to select a file,
  Enter to open it, or Delete to remove it from the list without touching the file. Tab moves
  between the actions. **Clear** empties the list. **Show recent files** in Settings → General turns it on again.
- **Size** changes around the pointer with Ctrl + wheel, a tenth per notch. Ctrl + / Ctrl − and
  the − and + controls glide through the zoom steps. Click the percentage for actual size.
  Ctrl+0 (or Ctrl+1) shows actual size. Ctrl+9 (or Ctrl+2) fits the page. Right-click and choose **Fit width** to fill the width. Page Up,
  Page Down and Space go from page to page where a whole page fits.
- **Default PDF zoom:** choose **Fit page**, **Fit width** or **As last time** in Settings →
  Reading. The first two also apply to the current PDF when the window is not fitted to the page.
- **Find** with Ctrl+F or **⋯ → Find…**. Results come as you type, all of them highlighted, the current
  one in orange; Enter / F3 next, Shift+Enter / Shift+F3 previous, Esc closes. Case, accents and
  line breaks don't matter ("sta" finds "Šta", "fast reader" finds it across a line break). The
  text is read once in the background (about 1 ms a page), after that each search over the whole
  document takes about a millisecond.
- **Print** with Ctrl+P or **⋯ → Print…**. Choose a printer, page range, number of copies and colour or black and white.
  Print all pages, the current one or a range such as `1-3, 5`. Use **Printer settings…** for paper, quality and two-sided printing.
  A preview shows each sheet as it
  will print (Page Up / Page Down or the arrows step through it). Pages are drawn straight to the
  printer at its resolution, landscape pages turned to fit, oversized pages shrunk. A PDF whose
  author forbids printing or copying text is respected.
- **Updates** — Choose **Settings → About → Check for updates**. On an automatic offer,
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
