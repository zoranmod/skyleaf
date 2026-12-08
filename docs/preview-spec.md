
# Preview UX Spec for Skyleaf
2026-12-08 · Zoran Beširović

## How this was measured
Preview's core feel comes from three rules: the window is sized once at open and never moves after that, zoom snaps to a fixed ladder that includes "fit" as a stop, and the sidebar pushes the content without resizing the window.
Measurements were taken on macOS 27.2.1, MacBook Pro 14" (1512×982 pt visible screen, 2× Retina, Dock auto-hidden), Preview with default preferences. Test files: 12-page portrait Letter PDF with an outline, 6-page landscape Letter PDF, 6000×4000 and 2000×3000 JPEGs, and a 320×240 JPEG. Geometry was read through the macOS Accessibility API, so all sizes are in points (1 pt = 2 px here).
 = read directly from the running app. Marked with numbers.
 = documented Preview behaviour or long-standing behaviour that could not be timed from a script (animation durations, inertia). These are marked 
Timing is the weak spot: the Accessibility API could not sample animation frames, so durations are estimates from standard AppKit values.

## Opening
Preview sizes the window to the content once, at open: as tall as the screen allows, as wide as the content needs at its starting zoom, and never smaller than the toolbar.
| File | Window (w×h pt) | Starting zoom | Sidebar | Content at open |
| Portrait PDF, 12 pages, with outline | 1310×905 | 100% (true physical size), which here equals fit-width | Thumbnails, 197 pt | Page 1084×1403, 14 pt side margins |
| Landscape PDF, 6 pages | 1431×905 | 100% (physical) | None | Page 1402×1083, 14 pt margins (a first, fresh open came up 1476 wide with the sidebar shown) |
| Large photo 6000×4000 | 1280×905 | Fit (21%) | None | Image 1279×853, edge to edge |
| Tall photo 2000×3000 | 708×905 | Fit | None | Image 568×853, grey bars left and right |
| Small photo 320×240 | 708×344 | 100%, never upscaled | None | Image centred in grey |
| Three photos at once | 1476×905 | Fit | Thumbnails, 197 pt | Window = sidebar + photo width |

 The window takes the full usable height: top at the menu bar plus 4 pt, bottom about 40 pt above the screen edge. Content area = height − 52 pt toolbar.
 Width = content width at the starting zoom + 29 pt (PDF margins and scroller) + 197 pt if the sidebar is shown, capped at the screen width.
 "Actual Size" draws a Letter page 8.5 in wide on screen (612 pt → 1083 pt on a 127 pt-per-inch panel). If that is too wide for the screen, the page is fitted to the width instead.
 The window takes the photo's aspect ratio exactly (853/1279 = 0.667 for a 3:2 photo), so there is no letterboxing for normal photos.
 (set by the toolbar). Narrow or tiny images are centred on the grey background rather than shrinking the toolbar.
 the first window opens at the top-left of the usable screen (4 pt in, just under the menu bar). Further windows cascade 29 pt right and down.
 shown for multi-page PDFs that Preview judges long enough to need it, and for several images opened together. Not shown for a single image.

Open Recent list (File › Open Recent).
Per document: last page, zoom, view mode and sidebar state; reopening resumes where you left off.
Window restoration: windows open at quit come back on relaunch (macOS state restoration).
Not remembered: a manually chosen window size does not carry over to a different file.
 the window is the right size immediately. No resize after first paint, no "open small then jump".

## Window chrome
One 52 pt unified toolbar holds the window controls, title, page count and every tool; there is no separate title bar and no status bar.

| Order | Item | Width (pt) | Notes |
| 1 | Close / minimise / full-screen dots | 16 each | Centre y = 26 pt from window top |
| 2 | View menu button (sidebar mode + view mode) | 52 | Sits right of the dots, over the sidebar column |
| 3 | Title block | flexible (327–486) | Two lines: file name (bold) over "Page 1 of 12" or "3 documents, 3 total pages" |
| 4 | Zoom out · Actual size · Zoom in | 114 group, 36–38 each | Segmented control |
| 5 | Highlight + style menu | 74 | Split button |
| 6 | Remove Background | 40 | Images and PDFs |
| 7 | Rotate | 36 | Rotates left; Option-click rotates right |
| 8 | Form Filling | 47 | Toggle |
| 9 | Markup | 40 | Toggle; shows the markup bar |
| 10 | Inspector | 36 | Toggle; floating panel |
| 11 | Share | 41 | Menu |
| 12 | Search field | 248–333, stretches | Rounded, 38 pt tall, magnifier with options chevron |
 the file name doubles as a menu (rename, move, lock, versions). Page count updates live as you scroll.
 drag anywhere on empty toolbar space, including the title text. Double-click empty toolbar space zooms the window (system setting).
 View › Customize Toolbar; items collapse into a » overflow menu when the window is too narrow, search field first to shrink.
 ⌥⌘T removes the whole bar; content moves up.
 (fn-F or green dot): the window grows to the screen with a short zoom animation (approx. 0.5 s). The toolbar and menu bar hide and slide down when the pointer touches the top edge. Sidebar state, zoom mode and scroll position carry over; in "fit" mode the page refits to the new size. Background stays the same neutral grey.
 everything lives in one strip. The document gets all the remaining height.

## Sidebar
The sidebar is a fixed 197 pt column on the left that pushes the document aside inside the same window; the window never changes width when it opens or closes.

View menu button in the toolbar, or View › Hide/Show Sidebar ⌥⌘1.
⌥⌘2…⌥⌘6 switch mode and open the sidebar if it is closed.
Searching opens it automatically (results list); Done restores the previous mode.
Animation: the column slides in from the left edge while the document view shrinks (approx. 0.2–0.25 s, ease-in-out). In fit mode the page re-fits to the new width as part of the same animation; measured page width went 587 → 779 pt when the sidebar closed in an 800 pt window.

| Mode | Shortcut | What it shows |
| Thumbnails | ⌥⌘2 | One page per cell, page number under it |
| Table of Contents | ⌥⌘3 | PDF outline as a disclosure tree; page numbers right-aligned |
| Highlights and Notes | ⌥⌘4 | Every annotation in page order with page number and quoted text |
| Bookmarks | ⌥⌘5 | User bookmarks (⌘D) |
| Contact Sheet | ⌥⌘6 | Thumbnails fill the whole window as a grid; a size slider sets the cell size |

Column 197 pt; cells 164 pt wide, inset 16 pt from the left.
Letter page thumbnail 152×197 pt (aspect kept), with a 6 pt inset inside its cell.
Page number centred under the thumbnail, small system font (~11 pt), 16 pt line.
Vertical pitch 232 pt: 222 pt cell + 10 pt gap.
Several documents: one section per document, each with its own header; the cell height follows each image's aspect (127, 139 and 253 pt tall for 3:2, 4:3 and 2:3 images).
Current-page marker: a rounded grey selection plate behind the thumbnail and page number (accent colour when the sidebar has focus).
A small "+" menu at the bottom-left (Insert Page…) is the only footer control.
Overlay scroller appears only while scrolling.

As you scroll, the selection moves to the page that occupies most of the view, and the sidebar scrolls only when that thumbnail would leave its visible area. It does not centre on every change.
Click a thumbnail to jump; arrow keys move the selection and the document follows.
Drag thumbnails to reorder pages, drag out to make a new file, drag in a file to insert it.
 drag the divider to resize, with thumbnails scaling to fit. Dragging past a minimum snaps it closed. Width is remembered per window.
 no overlay. The page is never hidden under the sidebar, and the scroll position is preserved when it opens.

## Zoom and scrolling
Zoom moves along a fixed ladder of percentages, with the current "fit" level inserted as an extra stop; the window itself never resizes when you zoom, for PDFs or photos.

15 · 20 · 30 · 40 · 50 · 75 · 100 · 150 · 200 · 300 · 400 · 600 · 800 · 1000 %
Each ⌘+ / ⌘− goes to the next stop. Measured page widths: 1084 → 1625 → 2167 → 3251 → 4334 → 6502 → 8669 → 10837 pt going up; 812 → 541 → 433 → 325 → 216 → 162 pt going down.
 A 320 pt photo whose fit level is 121.5% went 100% → 121.5% (fit) → 150% → 200%. A 6000 pt photo went 21.3% (fit) → 30% → 40%, and on the way back 30% → 21.3% → 20%. You can always step back to "just fits".
Zooming starts from the nearest stop, so a pinch to 87% followed by ⌘+ goes to 100% (approx.; inferred from the fit-stop behaviour, not separately measured).

| Command | Shortcut | Behaviour |
| Zoom In / Out | ⌘+ / ⌘− | Next ladder stop, anchored at view centre |
| Actual Size | ⌘0 | PDF: real paper size (a Letter page measures 8.5 in on screen). Photo: 1 image pixel = 1 point |
| Zoom to Fit | ⌘9 | Continuous scroll: fit width. Single page / two pages: fit the whole page(s). Photo: fit inside the view |
| Zoom to Selection | ⇧⌘8 | Fits a rectangular selection |
| Zoom all (multi-doc) | ⌥ + any of the above | Applies to every open image |
 After Zoom to Fit, resizing the window, toggling the sidebar or entering full screen re-fits automatically. Any explicit zoom leaves fit mode.

Menu and keyboard zoom: anchored at the centre of the view. The page point under the centre stayed within 1% across five steps (1.909, 1.903, 1.90 page-heights down).
When the content becomes narrower than the view it is centred horizontally; when it grows wider, the centre point is kept.
Trackpad pinch and ⌘-scroll: anchored under the pointer (approx.; standard NSScrollView magnification).
Smart zoom (two-finger double-tap): zooms the block of text or image under the pointer to fill the width; double-tap again returns to the previous zoom. Animated, approx. 0.25 s.
 none. Measured window stayed 1280×905 from 20% to 100% on a photo and 1310×905 from 15% to 1000% on a PDF. Content smaller than the view floats centred on grey; larger content scrolls.

Native trackpad scrolling with momentum and rubber-band overscroll at the top and bottom of the document (approx. 0.3–0.4 s spring-back).
Overlay scrollbars, 6 pt thumb inside a 19 pt track, fading in on scroll and out about 1 s after.
Space / ⇧Space and Page Down/Up scroll one screen minus a little overlap; Home/End jump to the ends.
During pinch the page scales live (bitmap-scaled), then re-renders sharp when the gesture ends.
 zoom is predictable. The same ladder everywhere, fit always reachable, and nothing outside the content moves.

## View modes
Preview has three PDF layouts on ⌘1/⌘2/⌘3, all on the same neutral grey background with pages drawn as flat white sheets.
| Mode | Shortcut | Layout (measured) | Zoom to Fit means |
| Continuous Scroll | ⌘1 | One column, centred; 17 pt gap between pages; 14 pt margin left/right and about 20 pt above the first page | Fit width (page 1084 pt in a 1113 pt view) |
| Single Page | ⌘2 | One page at a time, centred both ways; scrolling past the end flips to the next page | Fit whole page (481×623 pt in a 603×648 pt view, about 12 pt margin) |
| Two Pages | ⌘3 | Facing pages, centred as a pair; no gap between the two pages (left page ends at x 598, right page starts at x 598) | Fit the spread |
 window-background grey that follows Light/Dark mode (approx. #ECECEC light, #1E1E1E dark). No texture or gradient.
 white, square corners, a very soft shadow (approx. 1–2 pt blur, low opacity) instead of a border.
 (View menu) inverts page colours for reading at night; off by default.
 ⌥⌘B shows a checkerboard behind transparent images.
Mode is remembered per document.
 the defaults are calm: one centred column, tight but visible gaps, nothing decorative.

## Photos
Several photos opened together share one window with a thumbnail sidebar, and stepping between them changes only the image: the window keeps its size and position.

Selecting 3 photos in Finder and opening them gave one window titled "big.jpg – 3 documents, 3 total pages", 1476×905 pt (197 pt sidebar + 1279 pt image area).
The window is sized for the first image. Later images fit inside that area.
Opened one at a time, each photo gets its own window (or a tab, if the system "prefer tabs" setting says so).

↓/→ next, ↑/← previous (Go › Next/Previous Item). Clicking a sidebar thumbnail does the same.
Window stayed 1476×905 for all three. The 320×240 photo appeared at 100%, centred (at 680,395); the 2:3 portrait photo fitted to height with grey on both sides.
Switch is instant (no cross-fade); the next image is already decoded.
Each image keeps its own zoom. Use ⌥ with a zoom command to apply it to all.

Same ladder and fit stop as PDFs (see Zoom). Images smaller than the view float centred; there is no snapping to edges.
Panning a zoomed image: two-finger scroll with momentum and rubber-band at the image edges. The image never drifts off-centre when it is smaller than the view on an axis.
Image is drawn with high-quality filtering when zoomed out and nearest-neighbour-like crispness only far past 100% (approx.).

| Action | Shortcut | Behaviour |
| Rotate Left / Right | ⌘L / ⌘R | 90° with a quick rotation animation (approx. 0.2 s). The window does not reshape; the image refits inside it |
| Flip Horizontal / Vertical | none | Instant |
| Crop | ⌘K | Drag a rectangle with the selection tool (dimensions shown live), then ⌘K. The view refits to the cropped image |
| Adjust Size… | none | Sheet: fit-into presets, width/height with units (pixels, %, cm, in), resolution, "Scale proportionally" lock, "Resample image", and a live "Resulting size" in MB |
| Adjust Color… | ⇧⌘C | Images only (absent from the PDF Tools menu). Floating panel with histogram and sliders, live preview |
| Remove Background | ⇧⌘K | One click, undoable |
| Export… | none | Save sheet with Format popup (HEIC, JPEG, PNG, TIFF, PDF, …), a Quality slider for lossy formats, and a live file-size estimate |
Edits change the open file and autosave; Revert To › Browse All Versions brings back earlier states.
 the image is clipped by the window, never by the toolbar. When the window is resized the fit-mode image scales with it live; at a fixed zoom the content stays centred.
 the window does not jump as you flick through a folder of mixed sizes. Only the picture changes.

## Markup
Markup is a second, slimmer toolbar (36 pt) that appears centred under the main toolbar, floating over the top of the document; the main toolbar does not change.
 Markup button in the toolbar or View › Show Markup Toolbar ⇧⌘A. It appears with a short slide/fade (approx. 0.2 s). Measured: 595 pt wide, centred over the document area (x 390–985 in a 1113 pt window), its top 52 pt below the window top.

Text Selection
Rectangular Selection
Redact
Sketch (freehand that snaps to clean shapes)
Draw (trackpad/pressure)
Shapes ▾ (line, arrow, rectangle, rounded rectangle, oval, speech bubble, star, polygon, mask, loupe)
Text (text box)
Sign ▾ (saved signatures; create from trackpad, camera or iPhone)
Note (sticky note)
Shape Style ▾ (line width, dashes, arrowheads, shadow)
Border Color well
Fill Color well
Text Style ▾ (font, size, colour, alignment)
Crop to Selection
Buttons are 27–30×22 pt with about 5 pt between them; related groups have wider gaps.
 lives in the main toolbar's Highlight split button: click to toggle highlight mode, the chevron picks colour (yellow, green, blue, pink, purple), Underline or Strikethrough. With highlight mode on, every text selection becomes a highlight immediately. Shortcuts: ⌃⌘H highlight, ⌃⌘U underline, ⌃⌘S strike, ⌃⌘N note, ⌃⌘T text, ⌃⌘R rectangle, ⌃⌘O oval, ⌃⌘A arrow, ⌃⌘L loupe.

New shapes appear selected with 8 blue square handles; drag to move, handles to resize, Shift keeps proportions.
A green dot on arrows and some shapes adjusts curvature or pointer position.
Notes collapse to a small yellow square icon at the page margin; click to open.
Everything is undoable with ⌘Z.

Annotations are written as standard PDF annotations (Highlight, Underline, StrikeOut, FreeText, Square, Circle, Line, Ink, Text/note) so they appear in Acrobat and other readers and stay editable.
Autosave: changes are saved into the file automatically, and the title shows "— Edited" until then. Revert To restores earlier versions.
Redaction and Crop permanently remove content when saved; Preview warns before the first redaction.
Highlights and notes show up in the sidebar's Highlights and Notes mode.
 highlight mode. Select text and it is highlighted: no extra click, no dialog.

## Search
Search is live: typing in the toolbar field fills a results list in the sidebar, and a 36 pt find bar appears across the top of the document.
 rounded field at the right end of the toolbar (248–333 pt wide, 38 pt tall). ⌘F focuses it and selects any existing text. The magnifier chevron offers options (match whole word / contains, case sensitivity) and recent searches.

The sidebar opens in a results mode, even if it was closed. Each result row is 77 pt tall and contains:
a 40×52 pt page thumbnail on the left,
"Page 1" (bold) and "1 match" (right-aligned, secondary colour) on the first line,
up to three lines of context with the match in bold.
Results stream in as pages are searched; the list does not wait for the whole file.

"Sort By:" with two toggle buttons, Search Rank and Page Order (100×22 pt each).
Status text: "Found on 12 pages".
Back/forward arrows (19×24 pt each) for previous/next match.
Done button (55×26 pt) or Esc closes it and restores the previous sidebar mode.

All matches on screen get a soft yellow highlight. The current match gets a stronger yellow and a brief "bounce" (it pops larger and settles, approx. 0.3 s) so the eye finds it.
Return / ⌘G = next match, ⇧Return / ⇧⌘G = previous. The view scrolls only if the match is off-screen, and then brings it to roughly the middle.
⌘E uses the current selection as the search text; ⌘J scrolls back to the selection.
 the bounce on the current match and the results list with context, which together make search scannable.

## Printing
⌘P drops a 780×691 pt sheet from under the toolbar, attached to the window, with a live page preview on the left and settings on the right.

 scrollable page previews (224 pt wide) with "Page 1 of N" under each; you can click pages here to print only those ("Select pages from the sidebar"). Updates live as settings change.
 Printer popup and Presets popup.
 Copies (field + stepper), Pages (All Pages / Range from __ to __ / Selection), Print in Color switch, Paper Size popup, Orientation (Portrait / Landscape radio buttons with icons).
 Auto Rotate (on), Scale __% vs Scale to Fit (on by default), and for images Print Entire Image / Fill Entire Paper; Copies per page.
 Media & Quality ("Media Type: Auto Select • Quality: Normal"), Layout ("1 page per sheet"), Paper Handling, Watermark ("Off"), Printer Info.
 Help · PDF split button (Save as PDF, Open in Preview, Mail) · Cancel · Print (default, accent colour).

Scale to Fit with Auto Rotate is the default, so a landscape page prints rotated onto portrait paper at the largest size that fits, with the computed scale shown in the Scale field (it read 32% for the image tested).
Typing a scale switches to Scale mode; the preview redraws within a fraction of a second.
Esc or Cancel closes the sheet; the last-used printer and preset are remembered.
 the preview is part of the dialog and reacts to every change, and the collapsed sections still show their current values, so nothing is hidden behind tabs.

## The small touches
Most of Preview's polish is restraint: short, eased animations only where something changes place, native momentum, and a keyboard path for everything.

| Event | Duration | Curve | What moves |
| Sidebar show/hide | 0.2–0.25 s | ease-in-out | Sidebar slides; document view resizes; window fixed |
| Markup bar / find bar appear | about 0.2 s | ease-out | Bar slides/fades in; document does not jump |
| Smart zoom (double-tap) | about 0.25 s | ease-in-out | Content scales around the tapped point |
| ⌘+ / ⌘− | short animated scale, under 0.2 s | ease-out | Content only |
| Rotate | about 0.2 s | ease-in-out | Image turns 90° then refits |
| Search current-match bounce | about 0.3 s | overshoot | Match highlight pops and settles |
| Overscroll spring-back | 0.3–0.4 s | spring | Content returns to the edge |
| Scrollbar fade-out | after about 1 s idle | linear | Overlay scroller only |
| Window open | none beyond system default | n/a | Window appears at final size |
 scrolling uses the system's momentum curve, with deceleration of approx. 0.998 per ms (fast flick travels several screens). Pinch zoom has no inertia; it stops when the fingers stop.

Arrow over margins and grey background.
I-beam over selectable text (Text Selection tool).
Crosshair with Rectangular Selection or a shape tool.
Open hand when the content is larger than the view and you hold Space or use the move tool; closed hand while dragging.
Resize arrows on annotation handles and on the sidebar divider.

| Action | Shortcut |
| Sidebar off / Thumbnails / TOC / Highlights & Notes / Bookmarks / Contact Sheet | ⌥⌘1 / ⌥⌘2 / ⌥⌘3 / ⌥⌘4 / ⌥⌘5 / ⌥⌘6 |
| Continuous / Single / Two Pages | ⌘1 / ⌘2 / ⌘3 |
| Actual Size / Zoom to Fit / In / Out | ⌘0 / ⌘9 / ⌘+ / ⌘− (add ⌥ for all documents) |
| Zoom to Selection | ⇧⌘8 |
| Go to Page | ⌥⌘G |
| Back / Forward (navigation history) | ⌘[ / ⌘] |
| Previous / next page or image | ↑ ↓ ← →, Page Up/Down, Space |
| Find / next / previous / use selection | ⌘F / ⌘G / ⇧⌘G / ⌘E |
| Markup toolbar | ⇧⌘A |
| Inspector | ⌘I |
| Rotate left / right | ⌘L / ⌘R |
| Crop / Remove Background | ⌘K / ⇧⌘K |
| Bookmark | ⌘D |
| Hide toolbar | ⌥⌘T |
| Slideshow | ⇧⌘F |
| Full screen | fn-F (⌃⌘F) |
| Close / close all | ⌘W / ⌥⌘W |

Launching Preview with no document shows the system Open panel instead of an empty window.
Sidebar modes with nothing to show say so in centred grey text (for example no table of contents, no highlights or notes).
Search with no results: the find bar reads "Not found" and the list stays empty; the field is not cleared.

Damaged or unsupported file: a sheet or alert says the file "could not be opened" with the file name and a one-line reason; no half-open window is left behind.
Password-protected PDF: the window opens with a lock icon and an inline password field in the document area; wrong password shakes the field.
Locked or read-only file: editing triggers an alert offering Duplicate or Unlock.
 consistency. The same shortcuts, ladder and gestures work in PDFs and photos alike.

## Top 10 for Skyleaf on Windows
In priority order, the things that most decide whether Skyleaf feels like Preview:
 Full usable height (Windows work area minus about 40 px), width from the content at its starting zoom plus margins and sidebar, minimum about 708 px. PDFs start at 100% physical size (use the monitor's real DPI), or fit-width if that does not fit; photos start at fit, never upscaled.
 Not on zoom, not on next/previous photo, not on sidebar toggle, not on rotate. Only the content changes.
 15, 20, 30, 40, 50, 75, 100, 150, 200, 300, 400, 600, 800, 1000%, plus the current fit level inserted in order. Ctrl+= / Ctrl+− / Ctrl+0 / Ctrl+9 mapped like ⌘.
 In fit mode, re-fit on window resize, sidebar toggle and full screen; any explicit zoom leaves it. Fit-width in continuous mode, fit-page in single/two-page mode.
 Keys and buttons anchor at the view centre; Ctrl+wheel and pinch anchor under the pointer; small content stays centred.
 Precision-touchpad momentum and overscroll spring, overlay scrollbars that fade, and progressive rendering: show a scaled bitmap during pinch/scroll, re-render sharp from PDFium within about 100 ms of the gesture ending.
 Thumbnails 152 px wide for Letter, page number below, a rounded selection plate on the current page, auto-follow only when the current thumbnail would leave view, about 0.2 s ease-in-out slide.
 File name over "Page X of N", draggable empty space, zoom group, highlight, rotate, markup, search on the right. No separate status bar.
 Arrow keys move through the folder or multi-selection; pre-decode the neighbours so the switch is immediate, and keep per-image zoom.
 Results in the sidebar with thumbnail, page, match count and a three-line snippet; all matches highlighted, the current one stronger with a short bounce; Enter / Shift+Enter for next/previous.
Next in line after these: highlight mode (select text and it is highlighted), and a print dialog with a live preview and Scale to Fit + Auto Rotate on by default.
