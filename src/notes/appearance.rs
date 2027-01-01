//! One colour choice for the whole app. Native editors live as long as their
//! tabs, so a theme change must not replace the text or its undo history.
use super::*;
use crate::settings::Settings;
use windows::Win32::UI::Controls::EM_GETMODIFY;

pub(super) const REFRESH: usize = 305;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Appearance {
    pub(super) choice: theme::Choice,
    pub(super) kind: Kind,
    pub(super) glass: bool,
}

pub(super) fn reload() {
    Appearance::new(Settings::load().theme).apply_all();
}

impl Appearance {
    pub(super) fn new(choice: theme::Choice) -> Self {
        let kind = theme::kind_for(choice, crate::backdrop::system_light());
        Self { choice, kind, glass: kind != Kind::Oled && crate::backdrop::transparency_on() }
    }
    pub(super) fn icon(self) -> usize {
        THEME_FIRST + theme::CHOICES.iter().position(|&c| c == self.choice).unwrap_or(0)
    }
    pub(super) fn apply_all(self) {
        for note in all() {
            let old = note.appearance.replace(self);
            if self == old {
                continue;
            }
            if self.kind == old.kind && self.glass == old.glass {
                note.repaint();
                continue;
            }
            note.paper.take();
            if self.kind != old.kind {
                chrome::frame(note.hwnd, self.kind);
                note.recolour(note.edit);
                note.recolour(note.find);
            }
            note.redraw_all();
            note.schedule_paper();
        }
    }
}

impl Note {
    pub(super) fn palette(&self) -> &'static tokens::Palette {
        match self.appearance.get().kind {
            Kind::Light => &tokens::LIGHT,
            Kind::Dark => &tokens::DARK,
            Kind::Oled => &tokens::OLED,
        }
    }
    pub(super) fn choose_theme(&self, choice: theme::Choice) {
        let mut prefs = Settings::load();
        prefs.theme = choice;
        if prefs.save() {
            Appearance::new(choice).apply_all();
        } else {
            error(Some(self.hwnd), "Couldn't save the app theme.");
        }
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
        send(EM_SETBKGNDCOLOR, 0, chrome::rgb(p.surface).0 as isize);
        // In plain-text mode the default character format applies to all text.
        send(EM_SETCHARFORMAT, 0, &format as *const _ as isize);
        send(EM_SETMODIFY, modified as usize, 0);
        send(EM_SETEVENTMASK, 0, mask);
    }

    pub(super) fn schedule_paper(&self) {
        if self.selected.get() && self.clean.get() && self.appearance.get().glass && self.paper.borrow().is_none() {
            unsafe {
                SetTimer(Some(self.hwnd), REFRESH_GLASS, 80, None);
            }
        }
    }
}
