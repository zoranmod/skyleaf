# Notes and reader review after 0.15.0

See [Plain-text notes](manual.md#plain-text-notes) for the controls. This describes changes in the working build, ahead of the next published release.

## Design

- Notes, photos and PDF controls share vector drawings. The floating commands draw a small highlight or contrasting edge on the glyph. The hit areas remain larger than the visible ink. A note caches at most 48 tinted glyphs per UI thread. Document pixels are unchanged.
- A title underline marks the active note tab. Moving a tab keeps the actual text control alive, including the undo history. Minimize hides the selected window in the tray. Inactive tabs stay hidden when the tray is unavailable.
- The menu uses Windows keyboard navigation and dismissal with themed rows. F6 moves to the note controls. Tab advances focus and Esc returns to the editor. The opacity thumb is round. A narrow scrollbar expands under the pointer and fades after scrolling.
- Clean notes use a blurred snapshot refreshed after moving or resizing. OLED, disabled transparency and unavailable capture use a solid surface. The snapshot does not continuously track video behind the note. Low opacity can still reduce text contrast. Full Narrator navigation of the custom toolbar and touch targets on physical hardware need separate testing.

## Review of the thirteen reported items

| Item | Result and remaining limits |
|---|---|
| 1. Publisher identity | Open. A SHA-256 file from the same release cannot independently authenticate the publisher. Choose a signing identity and distribution process before requiring signatures in the updater. |
| 2. Alternate feed | The loopback test feed and IPC channel overrides require an explicit test harness build. Keep that feature out of releases. |
| 3. ZIP extraction | The updater reads the packaging script’s ZIP format directly. It validates names, sizes, offsets and CRCs, with limits of 256 entries, 64 MiB per file and 128 MiB total unpacked. A new archive layout requires a compatibility check. |
| 4. Redirects | The downloader checks each destination against its HTTPS allowlist. A new GitHub asset host may require an update. |
| 5. Password lifetime | The PDF worker clears its password buffers on drop and rejects embedded NUL. Fillable documents can retain a copy that is cleared on drop for a separate print snapshot. PDFium and Windows may make their own copies. |
| 6. Page links | Limits include 4,096 links, 512 KiB of targets and 8,192 web-link rectangles per page. Excess targets can be skipped. |
| 7. Form timers | Each document accepts up to 64 concurrent form timers. |
| 8. IPC | Notes use a separate channel. The receiver rejects network paths and malformed requests. A direct file launch remains possible. The sending program check alone cannot authenticate the sender. |
| 9. Process failures | Worker creation and incomplete image buffers now have error paths. Release builds still abort on a Rust panic. Internal lock invariants and third-party libraries remain outside this guarantee. |
| 10. Note size | The editor caps UTF-16 units and the writer checks the actual encoded byte count against 4 MiB. A multibyte file can reach that limit earlier. Incomplete insertion pauses autosave. |
| 11. Sign-out | Pending text is saved before session end. A failed save or an open modal dialog may still delay sign-out to protect the text. Existing file edits are automatic. Keep a separate copy when an untouched original matters. |
| 12. HTTP | Existing HTTP links remain available for compatibility. An HTTP destination can be unencrypted. |
| 13. Thumbnails | Existing PDFium behavior stands. A document permitting reading without a password can produce a thumbnail. A document requiring a password to open cannot. |

## Manual checks before distribution

- In a real Explorer session check the tray icon, including after Explorer restarts. Confirm the separate PDF and photo windows retain their ordinary taskbar buttons.
- Enable one disposable reminder, sign out and back in and then disable it. Verify that another foreground application remains usable. Try monitors at different scales.
- Check Win+H with a live microphone and a supported input language. The isolated check opens the microphone menu and cancels before audio capture.
- Use Settings → General → Set defaults to check the Windows app page. Manually choose the desired file types.
- Exercise a password-protected form print and a physical touchpad. Native printer and shell state changes are excluded from isolated tests.
