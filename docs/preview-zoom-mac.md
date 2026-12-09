# Preview zoom fluidity and look (measured on the Mac, 2026-12-09)

From the Preview UX spec doc: https://claude.ai/artifact/DFjGwPMh4QPCpLTRBgAHDs


## Zoom fluidity and look

Preview's zoom feels smooth for three reasons. Every zoom command is a fixed ~170 ms ease-out animation of the visible rectangle. While it moves, Preview shows the bitmap it already has, slightly blurred. When the motion ends, it swaps in a sharp re-render in a single frame. It never shows tiles and never resizes the window.

Method. Measured on 2026-12-09, macOS 27.2.1, MacBook Pro 14" (120 Hz ProMotion), Dark mode unless noted. A small ScreenCaptureKit tool captured the Preview window at 120 fps and Retina resolution. It posted the input itself (keys, scroll wheel, synthetic trackpad magnify) and logged the event time on the same clock as the frames. For every frame it tracked three coloured markers to get the exact zoom scale and fixed point, and measured sharpness (mean absolute Laplacian of the luma over a central 400×300 pt crop). Test files:

a 5400×3600 (19.4 MP) JPEG with a zone plate (aliasing test), 22 px text rows, and high-frequency "foliage" noise;

a 4-page Letter PDF of 9 pt Times text.

### 1. Zoom motion

| Input | Animated? | Duration (to 99.5%) | Input-to-first-motion | Curve | Fixed point | Notes |
|---|---|---|---|---|---|---|
| ⌘+ photo (23.7% → 30%) | Yes | 169 ms (20 frames at 120 Hz) | 44 ms | Ease-out, no overshoot | View centre (drift under 1 pt) | Goes to the next ladder stop |
| ⌘− photo (30% → 23.7%) | Yes | 170 ms | 39 ms | Ease-out, no overshoot | View centre | Same ladder, fit is a stop |
| ⌘0 photo (23.7% → 100%, ×4.22) | Yes | 180 ms | 45 ms | Ease-out on the visible rect | View centre | Duration barely depends on the zoom ratio |
| ⌘9 photo (100% → fit) | Yes | 161 ms | 47 ms | Ease-out on the visible rect | View centre |  |
| ⌘+ PDF (100% → 150%) | Yes | 183 ms | 55 ms | Ease-out | Near the centre (±60 pt in this test) | About 100 ms after landing, a 0.7% scale correction snaps in (1.491 → 1.501) |
| Pinch (trackpad magnify) photo and PDF | Follows the fingers 1:1, per event | Stops with the fingers | 18 ms | None (direct) | Under the pointer (computed fixed point 300,266 pt vs pointer 296,263) | No momentum after release, no snap to a ladder stop. Each event of +0.08 multiplied scale by 1.08 |
| Smart zoom (two-finger double-tap) | Yes | About 100 ms or more | 26 ms | Accelerating; not reliably measured | Under the pointer | About ×2. Synthetic event, so treat as approximate |
| ⌥/⌘/⌃ + scroll wheel | No zoom | n/a | n/a | n/a | n/a | Plain wheel and modified wheel only scroll |
| ⌘+ pressed 3×, 50 ms apart | Queued | 3 × ~180 ms = about 600 ms total |  | Each step ease-out | View centre | Steps play one after another (30% → 40% → 50%). No skip-ahead, no restart. A ~35 ms stall when the second key arrives mid-animation |

What the curve really is. The progress is linear-ish in 1/scale (the width of the visible rectangle), with an ease-out. That model fits all four key zooms within a few per cent:

Measured progress of ⌘+ on the photo at 10% steps of time (log-scale): 0.16, 0.33, 0.49, 0.63, 0.75, 0.82, 0.90, 0.96, 0.98. In practice, animate the clip rectangle, not the zoom factor. That is why a 4× jump feels as calm as a 1.27× step.

### 2. Sharpness during zoom

| Case | During motion | After motion stops | Swap style |
|---|---|---|---|
| ⌘+ / ⌘− / ⌘0 / ⌘9 on the photo | Bitmap scaled from the current resolution. Sharpness fell 40.7 → 32.4 while magnifying | Sharp frame 35–45 ms after the last moved frame (20 ms for ⌘0) | Hard swap in 1–2 frames; no fade |
| Pinch on the photo | Stays at the resolution from before the gesture, scaled (sharpness 62 vs 107 when sharp) | Sharp frame 288 ms after the last pinch event, in two separate runs | Hard swap in one frame |
| ⌘+ on the PDF | Text visibly soft (sharpness 39 → 17.6) | Crisp text about 10 ms after landing | Hard swap in one frame |
| Pinch on the PDF | Soft (26 → 18) | Crisp about 220 ms after the last event | Hard swap in one frame |
| Tiles or seams | None seen. The whole 400×300 pt crop changed in the same frame |  |  |
| Aliasing when zoomed out (15%, 20%, fit 23.7%) | Zone plate: fine rings fade to flat grey, with only faint ghost rings at the edge. No shimmer while zooming |  | Properly prefiltered (mipmapped or area-averaged) |

The blur is mild: during a key zoom the bitmap is at most one ladder step away from its native resolution. The idle delay before re-rendering is short for keys (about 40 ms) and longer for pinch (about 220–290 ms). The longer pinch delay avoids re-rendering on every pause of the fingers.

### 3. Look

| Element | Dark mode | Light mode |
|---|---|---|
| Background behind page or photo | Flat #1F1F1F, no blur or material | Flat #FFFFFF |
| Page shadow | Almost invisible: #1D1D1D for 2–3 pt next to the edge | No offset, symmetric. #EFEFEF–#F2F2F2 at the edge, fading to #FCFCFC over ~10 pt and to #FEFEFE by ~20 pt. About a 12 pt blur at 6–8% black |
| Page corners | Square | Square |
| Photo at fit | Edge to edge, no margin, no shadow (window takes the photo's aspect) | Same |
| Sidebar | 197 pt, #262626 | 197 pt, #EDEDED |
| Thumbnail | White page, corner radius about 4–5 pt, no visible border | Same |
| Selected thumbnail | Filled plate #3C4F69 (no ring), 6 pt beyond the thumbnail on each side, about 8 pt corner radius, also holds the page number | Plate #9CADC7 |
| Page number | Centred under the thumbnail, small system font; on the plate when selected | Same |
| Toolbar | 52 pt. Liquid Glass capsules over the content, which scrolls under the toolbar. Background matches the document (#1F1F1F) | Same, white |
| Zoom control | Three capsule buttons: zoom out, actual size (magnifier with "1"), zoom in. No percentage is shown anywhere | Same |
| Page X of N | Yes, under the file name, top-left of the toolbar | Same |
| Gap between pages, continuous | 17 pt at 100%, 8 pt at 50%. It scales with zoom: about 9.6 PDF points | Same |
| Side margin at fit width | 14 pt each side | Same |
| Scrollbars | Overlay, 6 pt thumb in a 19 pt track, appear while scrolling and fade after about 1 s | Same |

### 4. Window

| Question | Measured answer |
|---|---|
| Size at open | Height = full usable screen height (top at menu bar + 4 pt, ~40 pt left at the bottom). Width = content at its starting zoom + sidebar (197 pt) + PDF margins (29 pt), at least ~708 pt, at most the screen width |
| Photo aspect | The window takes the photo's aspect exactly (5400×3600 → 1280×905 window, 1279×853 image) |
| Remembered size | Not across different files; each file opens with the computed size. Per-document page, zoom and view mode are restored |
| Position | Top-left of the usable screen (4, 37); further windows cascade 29 pt |
| Window resize on zoom | Never: 1280×905 from 15% to 100% on the photo, 1310×905 from 15% to 1000% on the PDF |

### Top 5 things that make Preview feel smooth

One fixed, short ease-out animation for every discrete zoom (~170 ms, regardless of the ratio), interpolating the visible rectangle rather than the zoom factor.

Never wait for rendering to move. Motion uses the bitmap you already have; sharpness comes afterwards in one hard swap of the whole view (40 ms after keys, ~250 ms after a pinch). No tiles, no progressive fill.

Pinch is direct: 1:1 with the fingers, anchored under the pointer, no momentum, no snapping, and about 18 ms from event to frame.

Prefiltered downscaling, so photos at 15–25% show no moiré or shimmer, both at rest and while zooming.

Nothing but the content moves: the window never resizes, there is no zoom percentage display to update, and the fixed point stays put to within a point.

### Notes for Skyleaf (Rust + GPUI + PDFium)

These go beyond what was asked, taken from the measurements above.

Stutter usually means rendering is in the animation loop. Preview's frames during ⌘+ came every 8.3 ms with no drops. That only works if each animation frame is just a textured quad drawn with a new transform. Never call PDFium or decode an image inside a frame.

Keep two textures per view: the current sharp one and the one being displayed. Draw the old texture with a scale transform during motion. Render the new one on a worker thread at the final scale and swap it in when it is ready. Cancel stale renders when a new zoom target arrives.

Photos: build a mip chain once on load (box or area filter, 2× steps) and sample with trilinear filtering. That removes zoomed-out artifacts for free; Preview's zone plate result is what proper prefiltering looks like. Never sample a 19 MP texture with plain bilinear filtering at 20%.

Use a 40 ms idle timer for key zooms and about 250 ms for pinch / Ctrl+wheel, then re-render. Re-rendering on every gesture event is a common cause of stutter.

Ctrl+wheel on Windows has no Preview equivalent, since Preview's wheel never zooms. Treat high-resolution touchpad wheel deltas like a pinch (direct, pointer-anchored, no animation), and treat notched mouse-wheel clicks like ⌘+ (one ladder step with the 170 ms animation). Coalesce several notches into one retargeted animation instead of queueing them: Preview's queue made 3 presses take 600 ms.

Precision Touchpad pinch arrives on Windows as WM_POINTER or DirectManipulation events. Apply them 1:1 with no smoothing filter: smoothing adds the lag that reads as "floaty".

Pace to the display's refresh rate: at 60 Hz the 170 ms animation is about 10 frames, at 120 Hz about 20. Drive it from the compositor vsync (DXGI frame latency waitable object), not from a timer.

Measuring Skyleaf the same way: capture at the display rate (Windows Graphics Capture or OBS at 120 fps) with the same test image. Track two coloured markers to get scale and fixed point per frame, and a Laplacian sharpness value for when the sharp swap lands. The targets are the numbers in the tables above.

### Screenshots

Dark mode, sidebar open, PDF at 50%: flat #1F1F1F background, #262626 sidebar, #3C4F69 selection plate, glass toolbar capsules.

Light mode, same view: white background, with the page separated only by a soft symmetric shadow.

Photo at 159% after a pinch, 400×300 pt crop. Left: the last frame before the re-render, scaled from the old resolution. Right: the next frame, about 9 ms later, sharp. The swap happens in one frame, with no fade and no tiles.

Zone plate at 15%: high frequencies average out to flat grey, with no moiré bands.

