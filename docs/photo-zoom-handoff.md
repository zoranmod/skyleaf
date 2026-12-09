# Photo zoom: stutter and artifacts (open)

Status on 2026-12-09, after commit 28c4034. The user still sees stutter ("cjepkanje") and artifacts while
zooming a photo, and wants it as smooth as possible (as macOS Preview).

## What is there now
- `src/app/photos.rs`: `ZoomGlide` (0.16 s, ease-out, log interpolation). `photo_zoom` / `photo_fit`
  start a glide; `step_zoom_glide` runs from `prepare()` in `src/app.rs` each frame and requests the
  next animation frame.
- While gliding, `prepare_photo` returns before asking for a new detail patch. The old patch
  (`p.detail`) stays painted at its source region, scaled.
- Clean view, while the window grows with the photo (`zoom_paper`), does not glide yet.
- Painting is `PhotoPaint::draw`: the preview image fills the photo's box, then a matte quad plus the
  sharp detail patch on top of its region.

## Suspects, most likely first
1. **Seams between patch and preview.** Mid-glide (and while a new patch decodes) the sharp patch
   sits over a blurrier preview, so a sharp rectangle with a visible edge shows. Zooming out, the
   viewport outgrows the patch, which makes the seam obvious.
2. **Minification without mipmaps.** The preview can be up to ~4096 px. GPUI samples it bilinearly,
   so at small zooms it shimmers and aliases while moving. Fix ideas: a mip chain (2x halvings) and
   paint the level nearest the zoom, or decode a preview no larger than about 2x the view.
3. **Pop on decode.** When the glide stops, a new patch is decoded (WIC, can be 100+ ms for 32 MP).
   The swap from scaled-old to new can jump. Fix idea: cross-fade the new patch in over about 80 ms.
4. **Frame pacing.** Check that frames arrive every vsync during a glide (trace timestamps in
   `step_zoom_glide`). A wheel burst restarts the glide from the current zoom; consider velocity
   continuity (keep the current speed instead of re-easing from zero).
5. The matte quad under the patch, painted in rounded device pixels, can leave 1 px lines at the
   patch edge at fractional positions.

## How to look
Use a recording, not PrintWindow snapshots: snapshots cannot show motion. Test windows need
SKYLEAF_NEW_WINDOW=1 and their own APPDATA. A large detailed test photo (4000x3000 of text lines)
shows both problems well.
