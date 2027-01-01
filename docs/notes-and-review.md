# How the notes and the floating controls work

See [Plain-text notes](manual.md#plain-text-notes) for the controls.

## Design, from 0.17.0

- **Text is always solid.** A note is a native RichEdit in a window with per-pixel transparency. `src/notes/canvas.rs` has the editor and the controls draw twice, on black and on white. The difference is how much ink a pixel has, and the ink is laid over as much glass as the slider says. The editor asks for its whole area at every letter, so the ink of each row is compared with the last one and only rows that differ, and those their soft ground reaches, are finished.
- **Readable on anything.** `glass::least_glass` measures how bright and how busy the background is and returns the least glass that keeps a contrast of 4.5 over nearly all of it. The slider cannot go below that. Around the letters a soft ground of the glass's own colour grows as the glass thins out.
- **Almost nothing is polled.** The blurred part is taken again after a move or resize and when Windows reports another window in front or moved. Only a note on thin glass also looks at four thin lines round itself every 1.5 seconds, to notice a film or a page that turns bright behind it. The caret is the note's own (Windows would invert its transparency too) and stops blinking when it is left alone.
- **One floating bar.** The zoom bar, the clean view's controls and the pinned opacity share `widgets::capsule`: a dense tint with a hairline, not a picture of what is under it, because the page scrolls. Signs on it are plain.
- **One quiet tile** marks the chosen row in every menu. Blue is for what is on, red for deleting and closing.
- **Search runs on its own thread.** `src/notes/finder.rs` shows names from the first bytes of each file, then reads the texts to their end, newest first, and drops a query for the next one between two files.
- The theme stands in one place, Settings.
- **Inter for words, Cascadia Mono for numbers** (from 0.17.1). `src/typeface.rs` holds Inter Regular and SemiBold inside the exe and lends them to DirectWrite and GDI for this process only. Its licence is appended to `licenses/rust-crates.txt`: installed versions refuse an update that holds a file name they don't know.
- Full Narrator navigation of a note's controls and touch targets on physical hardware need separate testing.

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

## Checks that need a live Windows session

- In a real Explorer session check the tray icon, including after Explorer restarts. Confirm the separate PDF and photo windows retain their ordinary taskbar buttons.
- Enable one disposable reminder, sign out and back in and then disable it. Verify that another foreground application remains usable. Try monitors at different scales.
- Check Win+H with a live microphone and a supported input language. The isolated check opens the microphone menu and cancels before audio capture.
- Use Settings → General → Set defaults to check the Windows app page. Manually choose the desired file types.
- Exercise a password-protected form print and a physical touchpad. Native printer and shell state changes are excluded from isolated tests.
