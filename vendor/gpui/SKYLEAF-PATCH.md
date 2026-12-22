# GPUI 0.2.2 (crates.io), patched for Skyleaf

Unchanged upstream source (Apache-2.0, https://github.com/zed-industries/zed) except:

- `src/platform/windows/directx_devices.rs`: the Direct3D 11 device created while choosing the GPU
  is kept, instead of being thrown away and created again. On this PC (NVIDIA RTX 3060 Ti) each
  device costs about 90-100 ms, so this saves roughly a third of Skyleaf's start-up.
- Optional Windows work area placement uses the measured frame and client origin
  before the first show. A reader can request full client height or a centered
  smaller window. Tools, popups and other consumers keep the default placement.
- The normalized Cargo manifest makes SVG text and extra raster codecs optional.
  Skyleaf embeds vector shapes only. Its text uses DirectWrite, documents use
  PDFium and photos use WIC. GPUI keeps its GIF, WebP, PNG and JPEG support.
  Other consumers can use the upstream defaults, including SVG text.
- Removed the examples (4.8 MB of sample code and images) and their [[example]] entries.
- `src/platform/windows/directx_atlas.rs`: a large polychrome image (a page tile) gets a texture
  of its own size instead of a whole 1024 x 1024 one; GPU memory for page tiles drops to about
  40 % and the texture is freed as soon as the tile is.
- `src/window.rs` (`paint_image`): a picture's edges are rounded to whole device pixels (instead of
  the origin floored and the size rounded up), so page tiles meet exactly and keep their own size.
- `src/platform/windows/directx_renderer.rs`: the sprite sampler clamps instead of wrapping, so a
  picture's edge never blends with its opposite edge. Together these remove light lines across
  page tiles while scrolling.
- `src/platform.rs`, `src/window.rs` and `src/platform/windows/{window,events}.rs` add a Windows
  owned-popup option. The window is created as a borderless `WS_POPUP` at its physical monitor
  coordinates, with its native owner and `WS_EX_NOACTIVATE` already set. Its first show and mouse
  activation preserve the reader's keyboard focus. This lets Windows maintain z-order, hide the
  thumbnails when the reader minimizes, and destroy them when the reader closes.
- The same Windows backend revokes its registered OLE drop target while the HWND is still valid,
  including when Windows destroys an owned popup first. A deferred GPUI close then skips the
  retired handle. Failed window initialization gets the same cleanup.
- OLE file drops stay in the HWND's apartment. Drag-and-drop and clipboard file lists pass
  the original `HDROP` handle to Windows to query file names. Clipboard strings are read
  within the size reported by the clipboard, after a successful memory lock.
- A native creation failure before `WM_NCCREATE` returns a window error. Repeated
  `SIZE_MINIMIZED` notifications retain the frame callback needed to draw after restore.
- `src/window.rs`, `src/platform.rs` and `src/platform/windows/{window,events,directx_renderer}.rs`
  add opt-in synchronized sizing for the clean paper window. A native size change lays out and
  presents the new scene together. If the app is already updating, the next paint uses the latest
  client size and DPI. Ordinary windows keep their normal frame clock.
- The paper window hides the native border. Its non-maximized client starts at the
  top edge, including at fractional display scales. A posted frame recalculation on
  enter and exit also covers unchanged outer bounds, without moving or activating it.
- During synchronized sizing, DirectComposition keeps displaying the last populated swap chain
  until a larger or smaller allocation has its first populated frame. The scene occupies the
  top-left of a reusable, untransformed visual at exactly one device pixel per pixel. Windows
  clips the visual to the client. This preserves whole-pixel PDF tiles, text and paths. Capacity
  grows in 96-pixel steps, is bounded to 192 unused pixels per axis and returns to the exact
  client size when the drag ends or the reader leaves clean view.
- During a native paper resize, `WM_NCCALCSIZE` supplies the future physical client and
  `WM_SIZE` confirms it. GPUI paints the current scene at that resolution and copies the
  client pixels on the GPU into a temporary HWND flip swap chain. Windows fits its last
  complete frame to the changing HWND until the next exact-resolution frame arrives. This
  keeps the paper edges together when an ordinary DirectComposition visual and the window
  border would otherwise reach the desktop in different refreshes. The original visual covers
  the first populated flip and returns at drag end. Only those handoffs wait for DWM.
  An unsupported flip chain falls back to DirectComposition for the rest of that gesture.
- A device-recovery attempt releases the old window swap chain and back buffer once. Failed
  replacement attempts clean up their own graphics resources. The renderer keeps the latest
  client size and resumes drawing when a complete replacement is available.
- A reader opening a file in clean view can hold the last presented scene until it has
  the new sheet's visible PDF tiles or the decoded photo preview. On a cold clean open, Windows cloaks the
  native window before its first show and removes the cloak after its first successful draw.
  Window placement, DPI and resize notifications remain available throughout.
- The Windows image shader uses the sprite's existing padding word to rotate texture
  coordinates by quarter turns. Rotated photos and native-resolution crops reuse their atlas allocation.
- `Window::paint_photo` (in place of `paint_image_rotated`) draws a photo sprite with a filter
  of its own in `shaders.hlsl`. Smaller than its pixels, every screen pixel takes the average of
  the texels it covers, their shares weighed exactly (nine samples from the copy of the texture
  with two to four texels per screen pixel): no shimmer or moire at any size or while zooming,
  and at its own size the photo's pixels come through untouched. Larger, it goes from plain
  interpolation to the cubic B-spline by twice the size (samples confined to the atlas tile).
  With `snap` off the sprite is not rounded to whole device pixels, so a zoom in motion moves
  by fractions of a pixel.
- `RenderImage::photo()` marks a whole photo. `directx_atlas.rs` gives it a texture of exactly
  its size with a full mip chain (`GenerateMips`, where the format allows) and fills it in
  bands of rows, about 1.5 ms worth with each `paint_photo` call, which returns `None` until
  the last band is in: no frame carries the whole upload. `RenderImage::stand_in()` keeps the
  texture's key without the pixels, so the CPU copy can be freed once the GPU has it; after a
  lost device `paint_photo` reports the stand-in's 1 x 1 size and the app reads the photo again.
- `events.rs`: a wheel message that carries Ctrl itself (MK_CONTROL, as Windows sends for a
  touchpad's pinch, whether or not a Ctrl key is down) counts as Ctrl + wheel.

- Windows startup starts DirectWrite system font collection discovery while Direct3D creates
  its device. The UI thread still owns the device, OLE, text renderer and message window.
  Failure to start the font thread falls back to direct initialization. A failed native
  message window creation returns a contextual error instead of unwrapping an empty context.
- Grid sizing in `src/taffy.rs` uses explicit f32 literals for Rust's future type inference rules.
- WindowsWorkAreaFit accepts a saved physical client origin. Initial placement uses that
  monitor and clamps to its work area before showing the reader. Without an origin the
  window is centred as before.
- Destroying the last native window does not post WM_QUIT. `main.rs` quits once no window is
  open and none is on its way, so a file opened while the last window closes is still shown.
