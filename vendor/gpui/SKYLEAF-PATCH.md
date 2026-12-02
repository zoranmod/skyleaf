# GPUI 0.2.2 (crates.io), patched for Skyleaf

Unchanged upstream source (Apache-2.0, https://github.com/zed-industries/zed) except:

- `src/platform/windows/directx_devices.rs`: the Direct3D 11 device created while choosing the GPU
  is kept, instead of being thrown away and created again. On this PC (NVIDIA RTX 3060 Ti) each
  device costs about 90-100 ms, so this saves roughly a third of Skyleaf's start-up.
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
