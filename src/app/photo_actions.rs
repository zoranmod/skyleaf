//! Native photo actions run off the window thread, including clipboard conversion and Shell I/O.
use super::*;
use std::path::Path;
use windows::Win32::Graphics::Gdi::{BI_BITFIELDS, BITMAPV5HEADER};
use windows::Win32::System::Ole::CF_DIBV5;
use windows::Win32::UI::Shell::*;
use windows::core::HSTRING;

/// GPUI actions do not carry the native key repeat bit. Confirmation must
/// require a second physical press, even if the user holds the first one.
fn delete_pressed(event: &gpui::KeyDownEvent) -> bool {
    !event.is_held && event.keystroke.key == "delete" && !event.keystroke.modifiers.modified()
}

fn recycle(path: &Path, expected: Option<crate::forms::FileStamp>) -> Result<(), String> {
    // A directory replacing the displayed file must never be recycled recursively.
    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file()) {
        return Err("This photo is no longer available as a regular file.".into());
    }
    let _com = dialog::ComScope::new();
    let perform = || -> windows::core::Result<()> {
        unsafe {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)?;
            let source: ITransferSource = item.GetParent()?.BindToHandler(None, &BHID_Transfer)?;
            let bin: IShellItem = SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)?;
            if expected.is_none() || crate::forms::stamp(path) != expected {
                return Err(windows::Win32::Foundation::ERROR_FILE_INVALID.into());
            }
            source.RecycleItem(&item, &bin, 0)?;
            Ok(())
        }
    };
    perform().map_err(|e| if e.code() == windows::Win32::Foundation::ERROR_FILE_INVALID.to_hresult() {
        "The photo on disk changed. Reopen it before moving it to the Recycle Bin.".to_string()
    } else { "Windows couldn't move this photo to the Recycle Bin.".to_string() })
}

fn show_folder(path: &Path) -> Result<(), String> {
    let _com = dialog::ComScope::new();
    unsafe {
        let pidl = ILCreateFromPathW(&HSTRING::from(path.as_os_str()));
        if pidl.is_null() {
            return Err("Windows couldn't locate this photo.".into());
        }
        let result = SHOpenFolderAndSelectItems(pidl, None, 0);
        ILFree(Some(pidl));
        result.map_err(|_| "Windows couldn't show this photo in File Explorer.".into())
    }
}

fn clipboard_dib(w: u32, h: u32, pixels: &[u8]) -> Result<crate::clipboard::Block, String> {
    let header = BITMAPV5HEADER {
        bV5Size: size_of::<BITMAPV5HEADER>() as u32,
        bV5Width: w as i32,
        bV5Height: -(h as i32),
        bV5Planes: 1,
        bV5BitCount: 32,
        bV5Compression: BI_BITFIELDS,
        bV5RedMask: 0x00ff0000,
        bV5GreenMask: 0x0000ff00,
        bV5BlueMask: 0xff,
        bV5AlphaMask: 0xff000000,
        bV5CSType: 0x73524742,
        ..Default::default()
    };
    let len = size_of_val(&header).checked_add(pixels.len()).ok_or("This photo is too large to copy.")?;
    crate::clipboard::Block::new(len, |bytes| {
        // BITMAPV5HEADER is DWORD aligned. Avoid assuming the slice's alignment.
        unsafe { bytes.as_mut_ptr().cast::<BITMAPV5HEADER>().write_unaligned(header); }
        bytes[size_of_val(&header)..].copy_from_slice(pixels);
    }).ok_or_else(|| "Not enough memory to copy this photo.".into())
}

fn clipboard(path: &Path, turns: u8, expected: Option<crate::forms::FileStamp>, owner: isize) -> Result<(), String> {
    let (w, h, pixels) = crate::photo::decode_shown(path, turns, expected)?;
    if !clipboard_dib(w, h, &pixels)?.publish(owner, CF_DIBV5.0 as u32) {
        return Err("Windows couldn't put this photo on the clipboard.".into());
    }
    Ok(())
}

impl Reader {
    fn photo_action(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> Result<(), String> + Send + 'static,
        success: &'static str,
    ) {
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { work() }).await;
            let _ = this.update(cx, |r, cx| match result {
                Ok(()) if !success.is_empty() => r.show_toast(success.into(), cx),
                Err(e) => r.show_error(e, cx),
                _ => {}
            });
        })
        .detach();
    }

    pub(super) fn copy_photo(&mut self, cx: &mut Context<Self>) {
        if !self.photo_ready() { return; }
        let Some(p) = self.t.photo.as_ref().filter(|p| p.image.is_some()) else {
            return;
        };
        // (the file that is on screen: one replaced meanwhile isn't copied in its place)
        let (path, rot, hwnd, stamp) = (p.path.clone(), self.t.rot, self.hwnd, p.stamp);
        self.photo_action(cx, move || clipboard(&path, rot, stamp, hwnd), "Photo copied");
    }

    pub(super) fn show_photo_in_folder(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &self.t.photo {
            let path = p.path.clone();
            self.photo_action(cx, move || show_folder(&path), "");
        }
    }

    pub(super) fn on_photo_delete(&mut self, ev: &gpui::KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if delete_pressed(ev) {
            self.ask_delete_photo(cx);
            cx.stop_propagation();
        }
    }

    pub(super) fn ask_delete_photo(&mut self, cx: &mut Context<Self>) {
        if self.clean_controls_blocked() || self.t.opening.is_some() || self.t.saving {
            return;
        }
        if let Some(p) = &self.t.photo {
            self.recycle_prompt = Some((self.t.doc_id, p.path.clone()));
            self.focus_save = true;
            self.close_menus();
            cx.notify();
        }
    }

    pub(super) fn recycle_photo(&mut self, cx: &mut Context<Self>) {
        let Some((id, path)) = self.recycle_prompt.take() else {
            return;
        };
        self.focus_doc = true;
        cx.notify();
        if self.t.doc_id != id || self.t.photo.as_ref().is_none_or(|p| p.path != path) {
            return;
        }
        self.asking = true;
        self.release_alpha();
        cx.notify();
        let file = path.clone();
        let expected = self.t.photo.as_ref().and_then(|p| p.stamp);
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { recycle(&file, expected) }).await;
            let _ = this.update(cx, |r, cx| {
                r.asking = false;
                if let Err(e) = result {
                    r.show_error(e, cx);
                    return;
                }
                let tab = r.tab_of(id, false);
                if let Some(i) = tab {
                    let next = r.with_tab(i, |r| {
                        let Some(p) = r.t.photo.as_mut() else { return false };
                        let list = Arc::make_mut(&mut p.folder);
                        list.retain(|entry| *entry != path);
                        r.to_drop.extend(p.image.take());
                        if r.t.opening.is_some() {
                            return true;
                        }
                        if list.is_empty() {
                            return false;
                        }
                        let next = p.index.min(list.len() - 1);
                        r.go_photo(next, cx);
                        true
                    });
                    if !next {
                        r.close_tab(i, cx);
                    }
                }
                r.positions.unlist(&path.to_string_lossy().to_lowercase());
                r.positions.save();
                r.recent_dirty = true;
                r.show_toast("Moved to Recycle Bin".into(), cx);
            });
        })
        .detach();
    }

    pub(super) fn recycle_overlay(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, path) = self.recycle_prompt.as_ref()?;
        let name = path.file_name()?.to_string_lossy().into_owned();
        // (a destructive question: the safe choice is the primary button, the destructive one
        // red words with the red hover tile, Sky design section 3 and 14)
        let button = |id: &'static str, label: &'static str| div().id(id).px(px(12.)).py(px(7.)).cursor_pointer().child(label);
        let remove = t.hover_tile(true, true);
        let on_red = if t.dark() { gpui::white() } else { t.text };
        let card = div()
            .id("recycle-card")
            .occlude()
            .track_focus(&self.save_focus)
            .key_context("RecycleCard")
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                if delete_pressed(ev) {
                    this.recycle_photo(cx);
                    cx.stop_propagation();
                }
            }))
            .w(px((self.win.0 - 16.).clamp(1., 400.)))
            .p(px(20.))
            .rounded(px(crate::theme::tokens::radius::WINDOW))
            .bg(t.pill)
            .border_1()
            .border_color(t.stroke2)
            .text_color(t.text)
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Move photo to Recycle Bin?"),
            )
            .child(div().truncate().text_color(t.text2).child(name))
            .child(div().text_size(px(12.5)).text_color(t.text3).child("Press Delete again to move it or Enter to keep it."))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(6.))
                    .child(
                        button("recycle-ok", "Move to Recycle Bin")
                            .rounded(px(crate::theme::tokens::radius::CONTROL))
                            .text_color(t.err)
                            // (on the red tile the words turn plain, so they keep their contrast)
                            .hover(move |s| remove.on(s).text_color(on_red))
                            .on_click(cx.listener(|r, _: &ClickEvent, _, cx| r.recycle_photo(cx))),
                    )
                    .child(
                        super::primary_look(button("recycle-cancel", "Keep photo"), t)
                            .on_click(cx.listener(|r, _: &ClickEvent, w, cx| r.dismiss(w, cx))),
                    ),
            );
        Some(
            div()
                .id("recycle-scrim")
                .absolute()
                .inset_0()
                .occlude()
                .bg(with_alpha(gpui::black(), 0.4))
                .flex()
                .items_center()
                .justify_center()
                .child(self.fit_clean_card("recycle-scroll", self.win.0, card))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_dib_preserves_top_down_bgra_and_transparency() {
        let pixels = [1, 2, 3, 255, 160, 90, 30, 127];
        use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
        let block = clipboard_dib(1, 2, &pixels).unwrap();
        let mem = block.handle();
        unsafe {
            let ptr = GlobalLock(mem).cast::<u8>();
            assert!(!ptr.is_null());
            let hdr = ptr.cast::<BITMAPV5HEADER>().read();
            assert_eq!((hdr.bV5Width, hdr.bV5Height, hdr.bV5BitCount), (1, -2, 32));
            assert_eq!((hdr.bV5BlueMask, hdr.bV5AlphaMask), (255, 0xff000000));
            assert_eq!(std::slice::from_raw_parts(ptr.add(hdr.bV5Size as usize), 8), pixels);
            let _ = GlobalUnlock(mem);
        }
    }

    #[test]
    fn holding_delete_never_opens_or_confirms_a_recycle_request() {
        let mut event = gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse("delete").unwrap(),
            is_held: false,
        };
        assert!(delete_pressed(&event));
        event.is_held = true;
        assert!(!delete_pressed(&event));
        event.is_held = false;
        event.keystroke.modifiers.shift = true;
        assert!(!delete_pressed(&event));
        event.keystroke = gpui::Keystroke::parse("enter").unwrap();
        assert!(!delete_pressed(&event));
    }
}
