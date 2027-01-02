//! One colour choice for the whole app. Native editors live as long as their
//! tabs, so a theme change must not replace the text or its undo history.
use super::*;
use crate::settings::Settings;
use windows::Win32::UI::Controls::EM_GETMODIFY;

pub(super) const REFRESH: usize = 305;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Appearance {
    pub(super) ui_size: u8,
    pub(super) choice: theme::Choice,
    pub(super) kind: Kind,
    pub(super) glass: bool,
}

/// Whether a contrast theme is on in Windows, and if so whether its windows are light.
fn high_contrast() -> Option<bool> {
    use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    let mut info = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    let size = info.cbSize;
    unsafe {
        let flags = SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0);
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            size,
            Some((&mut info as *mut HIGHCONTRASTW).cast()),
            flags,
        )
        .ok()?;
        if !info.dwFlags.contains(HCF_HIGHCONTRASTON) {
            return None;
        }
        let c = GetSysColor(COLOR_WINDOW);
        Some((c & 255) + (c >> 8 & 255) + (c >> 16 & 255) > 382)
    }
}

pub(super) fn reload() {
    Appearance::new(&Settings::load()).apply_all();
}

impl Appearance {
    pub(super) fn new(settings: &Settings) -> Self {
        let (choice, ui_size) = (settings.theme, settings.ui_size);
        if let Some(light) = high_contrast() {
            // A contrast theme of Windows comes first: solid black or white, as its own windows.
            return Self {
                choice,
                ui_size,
                kind: if light { Kind::Light } else { Kind::Oled },
                glass: false,
            };
        }
        let kind = theme::kind_for(choice, crate::backdrop::system_light());
        Self {
            choice,
            ui_size,
            kind,
            glass: crate::backdrop::transparency_on(),
        }
    }
    pub(super) fn apply_all(self) {
        for note in all() {
            let old = note.appearance.replace(self);
            if self == old {
                continue;
            }
            if self.ui_size != old.ui_size {
                note.layout();
            }
            if self.kind == old.kind && self.glass == old.glass {
                note.repaint();
                continue;
            }
            note.paper.take();
            if self.kind != old.kind {
                chrome::frame(note.hwnd.get(), self.kind);
                note.recolour(note.edit);
                note.recolour(note.find);
            }
            note.redraw_all();
            note.schedule_paper();
        }
    }
}

impl Appearance {
    pub(super) fn palette(self) -> &'static tokens::Palette {
        match self.kind {
            Kind::Light => &tokens::LIGHT,
            Kind::Dark => &tokens::DARK,
            Kind::Oled => &tokens::OLED,
        }
    }
}

impl Note {
    pub(super) fn palette(&self) -> &'static tokens::Palette {
        self.appearance.get().palette()
    }
    fn recolour(&self, hwnd: HWND) {
        let p = self.palette();
        let format = CHARFORMATW {
            cbSize: size_of::<CHARFORMATW>() as u32,
            dwMask: CFM_COLOR,
            crTextColor: chrome::rgb(p.text),
            ..Default::default()
        };
        let send = |msg, w, l| unsafe { SendMessageW(hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l))).0 };
        let modified = send(EM_GETMODIFY, 0, 0);
        let mask = send(EM_SETEVENTMASK, 0, 0);
        // In plain-text mode the default character format applies to all text.
        send(EM_SETCHARFORMAT, 0, &format as *const _ as isize);
        send(EM_SETMODIFY, modified as usize, 0);
        send(EM_SETEVENTMASK, 0, mask);
    }

    pub(super) fn schedule_paper(&self) {
        if self.selected.get() && self.alpha.get() < 100 && self.appearance.get().glass && self.paper.borrow().is_none() {
            unsafe {
                SetTimer(Some(self.hwnd.get()), REFRESH_GLASS, 80, None);
            }
        }
    }
}
