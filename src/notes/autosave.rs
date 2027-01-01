//! Debounced saves use the same file-identity and content checks as explicit saves.
//! Untitled notes and conflict copies live outside the installation directory.
use super::*;

pub(super) fn draft_folder() -> Option<PathBuf> {
    let p = crate::profile::path("Drafts")?;
    std::fs::create_dir_all(&p).ok()?;
    Some(p)
}

pub(super) fn is_draft(file: &Path) -> bool {
    crate::profile::path("Drafts").is_some_and(|p| file.parent() == Some(p.as_path()))
}

fn new_draft() -> Result<PathBuf, String> {
    let folder = draft_folder().ok_or("Can’t create the drafts folder.")?;
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let name = format!(
        "Note {:04}-{:02}-{:02} {:02}.{:02}.{:02}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
    );
    for i in 1..=100 {
        let file = if i == 1 { folder.join(format!("{name}.txt")) } else { folder.join(format!("{name} ({i}).txt")) };
        if !file.exists() {
            return Ok(file);
        }
    }
    Err("Couldn’t create a unique draft.".into())
}

impl Note {
    pub(super) fn ensure_draft(&self) -> Result<(), String> {
        if self.path.borrow().is_none() {
            if self.auto_blocked.get() || self.recovery.borrow().is_some() {
                return Err("Review this note before saving.".into());
            }
            self.write_note(&self.text()?)?;
            self.title();
        }
        Ok(())
    }

    fn write_note(&self, text: &str) -> Result<(), String> {
        let existing = self.path.borrow().clone();
        let file = match &existing {
            Some(p) => p.clone(),
            None => new_draft()?,
        };
        if existing.is_none() {
            self.doc.borrow_mut().save_as(&file, text, None)?;
            self.path.replace(Some(file));
            self.draft_saved.set(true);
        } else if self.doc.borrow().text != text {
            self.doc.borrow_mut().save(&file, text)?;
        }
        Ok(())
    }

    fn recover(&self, text: &str) -> Result<(), String> {
        let mut backup = self.recovery.borrow_mut();
        if let Some((file, doc)) = backup.as_mut() {
            if doc.text == text { Ok(()) } else { doc.save(file, text) }
        } else {
            let file = new_draft()?;
            let mut doc = self.doc.borrow().recovery();
            doc.save_as(&file, text, None)?;
            *backup = Some((file, doc));
            Ok(())
        }
    }

    pub(super) fn flush_note(&self, interactive: bool) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), AUTOSAVE);
            let _ = KillTimer(Some(self.hwnd), CHECKPOINT);
        }
        if !self.dirty.get() || self.auto_blocked.get() {
            return;
        }
        let first = self.recovery.borrow().is_none();
        let result = self.text().and_then(|text| {
            if first {
                match self.write_note(&text) {
                    Ok(()) => {
                        self.dirty.set(false);
                        self.send(EM_SETMODIFY, 0, 0);
                        self.title();
                        // Seldom, and only once the writing pauses: a word that it is kept.
                        if interactive && self.said_saved.get().is_none_or(|t| t.elapsed().as_secs() > 60) {
                            self.said_saved.set(Some(std::time::Instant::now()));
                            self.say(chrome::Said::Saved);
                        }
                        if !self.kept.get() && (self.draft_saved.get() || self.pinned.get()) {
                            self.remember_tabs();
                        }
                        return Ok(());
                    }
                    Err(reason) => {
                        self.recover(&text)?;
                        return Err(format!(
                            "{reason}\n\nYour edits are safe: choose Find a note to see them, or Save a copy to put them in another file."
                        ));
                    }
                }
            }
            self.recover(&text)
        });
        if interactive
            && let Err(reason) = result
            && !self.modal.replace(true)
        {
            if self.recovery.borrow().is_none() {
                self.auto_blocked.set(true);
                error(
                    Some(self.hwnd),
                    &format!("{reason}\n\nAutosave paused. Review your changes and press Ctrl+S to resume."),
                );
            } else {
                error(Some(self.hwnd), &reason);
            }
            self.modal.set(false);
        }
    }
}
