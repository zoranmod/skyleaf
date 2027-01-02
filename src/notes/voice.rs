//! Hand off a user-initiated dictation session to Windows Voice Typing.
//! No microphone capture, audio files, account or model downloads in Skyleaf.
use super::*;
use windows::Win32::UI::Shell::ShellExecuteW;

/// Bosnian and Serbian share a primary LANGID with Croatian. Croatian
/// (Croatia) is the input locale supported by Windows 11 Voice Typing.
pub(super) fn suggest_croatian(lang: u16) -> bool {
    lang & 0x03ff == 0x1a && lang != 0x041a
}

fn shortcut() -> [INPUT; 4] {
    let key = |vk, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: flags, ..Default::default() } },
    };
    [
        key(VK_LWIN, KEYEVENTF_EXTENDEDKEY),
        key(VK_H, KEYBD_EVENT_FLAGS::default()),
        key(VK_H, KEYEVENTF_KEYUP),
        key(VK_LWIN, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP),
    ]
}

impl Note {
    pub(super) fn voice_typing(&self) {
        if self.finding.get() {
            self.show_find(false);
        }
        match self.voice_menu() {
            LANGUAGES => unsafe {
                if ShellExecuteW(
                    Some(self.hwnd.get()),
                    w!("open"),
                    w!("ms-settings:regionlanguage"),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                )
                .0 as isize
                    <= 32
                {
                    error(Some(self.hwnd.get()), "Open Windows Settings → Time & language → Language & region.");
                }
            },
            SPEAK => self.start_voice(),
            _ => {}
        }
    }

    fn start_voice(&self) {
        // The Windows shortcut is global. Never send it after an activation
        // change or while another modifier would change its meaning.
        unsafe {
            if GetForegroundWindow() != self.hwnd.get() || !self.active_tab() {
                return;
            }
            let _ = SetFocus(Some(self.edit));
            let keys = shortcut();
            let busy = [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_H]
                .iter()
                .any(|v| GetAsyncKeyState(v.0 as i32) < 0);
            if GetForegroundWindow() != self.hwnd.get() || GetFocus() != self.edit {
                return;
            }
            if !busy {
                let sent = SendInput(&keys, size_of::<INPUT>() as i32);
                if sent == 4 {
                    self.rails().hide();
                    return;
                }
                // Release only the keys left down after a partial send.
                if sent > 0 {
                    let up = if sent == 2 { &keys[2..] } else { &keys[3..] };
                    SendInput(up, size_of::<INPUT>() as i32);
                }
            }
        }
        error(
            Some(self.hwnd.get()),
            "Release the modifier keys, click in the note and press Windows+H to start voice typing.",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcut_is_balanced_without_sending_any_input() {
        let keys = shortcut();
        for (key, (vk, up)) in keys.iter().zip([(VK_LWIN, false), (VK_H, false), (VK_H, true), (VK_LWIN, true)]) {
            assert_eq!(key.r#type, INPUT_KEYBOARD);
            let k = unsafe { key.Anonymous.ki };
            assert_eq!(k.wVk, vk);
            assert_eq!(k.dwFlags.contains(KEYEVENTF_KEYUP), up);
            assert_eq!(k.dwFlags.contains(KEYEVENTF_EXTENDEDKEY), vk == VK_LWIN);
        }
    }
    #[test]
    fn only_suggest_a_related_supported_input_language() {
        assert!(suggest_croatian(0x141a));
        assert!(suggest_croatian(0x241a));
        assert!(!suggest_croatian(0x041a));
        assert!(!suggest_croatian(0x0409));
    }
}
