# Photo and page zoom: how it works, what was measured, what is open

Status on 2026-12-10. The stutter and the artifacts described here before (a sharp patch over a
blurry preview, shimmer when small, a pop when the sharp version arrived) are gone in the build
measured below. The targets are in `docs/preview-zoom-mac.md`.

## What was wrong
Frame pacing was never the problem: the old glide already drew a frame every refresh. What the eye
took for stutter was the picture itself changing in steps:
- zooming out, the sharp detail patch sat over the blurrier preview with a visible edge;
- 60-85 ms after every zoom a new patch popped in;
- at rest the patch (decoded at a quarter-octave size) was resampled, and at fit the 1600 x 1067
  preview was drawn into 1599 x 1066: sharp and soft bands across the photo.

## Photos now
- The whole photo is one GPU texture with all its mip levels. The worker decodes it at its own
  size after the first preview (`Background::Whole` in `src/photo.rs`, up to 56 MP and 16384 px a
  side) and hands it over as `RenderImage::photo()`. GPUI uploads it in slices of about 1.5 ms a
  frame (`upload_photo` in `vendor/gpui/src/platform/windows/directx_atlas.rs`), builds the mips,
  and the copy in memory is let go (`stand_in()`).
- It is drawn by `photo()` in `shaders.hlsl`: smaller than its pixels, each screen pixel is the
  exact average of the texels it covers (nine samples from the level with 2-4 texels per pixel);
  larger, bilinear turning into a cubic B-spline. The same picture at rest and in motion, so
  there is nothing to swap in after a zoom: no patch, no seam, no pop.
- Until the whole photo is with the GPU (about 40 ms after it is decoded; 0.3 s after start for
  19 MP) the preview is shown.
- A photo over the budget keeps the old way: preview plus a part decoded by WIC. The part is
  hidden during a glide when it no longer fills the view, and asked for after the glide lands
  (it comes about 180 ms later).
- `ZoomGlide` in `src/app/photos.rs`: 180 ms, ease-out `1-(1-t)^2` on the visible rectangle (so
  linear in 1/zoom), painted at sub-pixel positions, its clock counted in whole refreshes. A new
  target takes over from where the glide is (wheel notches become one glide); a wheel that turns by
  less than a notch (a touchpad) moves the photo directly and counts as at rest 250 ms later.
- Clean view, while the window grows with the photo (`zoom_paper`), still does not glide.

## Pages (PDF) now
- `PageGlide` in `src/app.rs`: the same curve on 1/zoom round a fixed anchor. The tiles of where
  it lands are asked for from the first frame (`tile_wishes`); on the way the tiles there are are
  stretched. New tiles go to the GPU two a frame (`WARM_PER_FRAME`, about 0.4 ms each at 4K) and
  the sharp page is drawn once all of it in view is there (`tiles_hold`, 400 ms at most).
- Ctrl + a touchpad's wheel zooms directly; sharp tiles are asked for 250 ms after the last move.
- A fit that follows the window or the sidebar scales the pages and renders 120 ms after rest.
- Anything else that moves the pages (a scroll, a link, the scroll bar) lands a running glide
  first.

## Measured
Two screens, same PC (RTX 3060 Ti): 2560 x 1440 at 125 % and 240 Hz, and 3840 x 2160 at 200 % and
144 Hz. A 19.4 MP photo of noise with three markers, a zone plate, a 300-page text PDF.
- Glide frames: 44 in 179 ms at 240 Hz (spacing 3.9 / 4.17 / 4.5 ms min / median / max), 26 in
  180 ms at 144 Hz (median 6.9, at most 7.6-8.3 ms). No frame later than 1.5 refreshes in any run,
  photos or pages (about 250 glide frames a run, four runs for pages after the last change).
- Evenness of sharpness over the photo, zooming out: lowest tenth of the cells 7.8 against a median
  of 40 before, 41.6 / 42.6 / 43.5 (tenth, median, ninetieth) now. At rest: 42.7 at fit, 69.5 at 50 %.
- Zone plate (lower is less moire): 4.0-4.5 in motion with jumps before, 4.04 falling evenly to
  3.11 now; 3.2 at 20 %, 2.6 at 15 % (as WIC's own high-quality scaling).
- The point under the pointer stays within about 1 px over five wheel notches, 0.7 px with a
  touchpad-like turn.
- Pages: sharpness 40-45 on the way, 62 in one step at landing; no blank frame.
- Memory for the 19.4 MP photo at 4K: working set 187-219 MB before, 144 MB falling to 97 MB now;
  GPU memory 80-102 MB before, 184 MB now (pixels x 4 bytes x 1.33).

## How to measure again
- `SKYLEAF_ZOOM_TRACE=<file>` writes one line a frame (`frame N`, with milliseconds since launch)
  and the events round a zoom: `glide to`, `glide ends`, `pages glide ...`, `touchpad zoom`,
  `whole photo came / shown / to the GPU`, `part asked / in`, `tiles to the GPU ahead`,
  `pages painted in` (only when over 1 ms). Frame spacing inside a glide is the smoothness.
- For the picture: PrintWindow (client only, full content) in a loop while WM_MOUSEWHEEL and clicks
  are posted to the window (MK_CONTROL in the message counts as Ctrl). Three coloured markers in
  the test photo give scale and fixed point per frame; a Laplacian gives sharpness, per cell of a
  grid for evenness. A capture run slows the frames: time and picture are measured in separate runs.
- Test windows: `SKYLEAF_NEW_WINDOW=1` and an `APPDATA` of their own.

## Open
- Not tried: a real touchpad (its messages were imitated), 60 Hz, Intel or AMD graphics, a GPU
  that cannot build mips for the format (the photo then has one level: it shimmers when small),
  a lost device (the texture is read again from the file).
- Very close to an even ratio (49.8 %, 99.9 %) an exact average beats with the pixel grid: on a
  noise photo sharpness differs by a fifth in broad bands, for the last frame or two of a glide,
  and at rest if a touchpad zoom stops just there.
- GPU memory grows with the photo (a 50 MP photo: about 270 MB). The 56 MP budget is a guess.
