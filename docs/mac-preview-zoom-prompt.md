# Prompt for the Mac session (paste as is)

We are making Skyleaf (a Windows PDF and photo viewer) feel like macOS Preview. Zoom in our photo
viewer still stutters and shows artifacts. Please measure Preview on this Mac and write what you find
into the Preview spec doc as a new section, "Zoom fluidity and look". Use numbers where you can. Use
screenshots or a screen recording (QuickTime or Cmd+Shift+5) and step through it frame by frame. Use
one large photo (12+ MP, fine detail such as text or foliage) and one text PDF.

## 1. Zoom motion (photos first, then PDF)
For each of: pinch on the trackpad, Cmd+ and Cmd− (menu or keys), double-tap, Cmd+0, Cmd+9,
Option+scroll (if it zooms):
- Is the zoom animated or instant? How long does it take (ms)? Count frames in the recording.
- What is the curve: linear, ease-out, or spring? Does it overshoot?
- Does a pinch follow the fingers 1:1, with momentum after release?
- What point stays fixed: the pointer, the pinch centre, or the window centre?
- Does pressing Cmd+ several times fast queue up steps, skip ahead, or restart the animation?

## 2. Sharpness during zoom
- Mid-zoom, is the image blurry and then sharp? How long after the motion stops does it go sharp?
  Is there a fade, or a hard swap?
- Do you ever see tiles, seams, a sharp rectangle over a blurry area, or shimmer/aliasing on fine
  detail when zoomed out (for example at 15–25 %)?
- For a PDF: does the text stay crisp while zooming, or blur and refresh?

## 3. Look (light and dark mode)
- Window background behind the photo/page: colour (hex), and is it a material/blur?
- Page shadow: offset, blur and opacity, estimated. Corner radius of the page and of thumbnails.
- Sidebar: width (px) in Thumbnails mode, background, selected-thumbnail style (colour, ring
  thickness, radius), page number style and position.
- Toolbar: height; the zoom control and how the percentage is shown; whether "Page X of N" is shown.
- Margins between pages in Continuous scroll; margin round a photo at fit.
- Scrollbars: overlay or not, width, and when they appear and fade.

## 4. Window
- When opening a photo or a PDF: how is the window size chosen (aspect of the content, a remembered
  size, a cap)? Where does it appear?
- When zooming a photo, does the window ever resize itself?

Write it as a short table per section, then a "Top 5 things that make Preview feel smooth" list.
Attach 3–4 screenshots (light and dark, sidebar open, mid-zoom frame) if the doc allows.
