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

    /// Writes what has changed. An error means the text is not where it belongs: it may still be
    /// safe in a separate note (`recovery`).
    fn keep(&self) -> Result<(), String> {
        let text = self.text()?;
        if self.recovery.borrow().is_some() {
            return self.recover(&text);
        }
        let Err(reason) = self.write_note(&text) else {
            self.dirty.set(false);
            self.send(EM_SETMODIFY, 0, 0);
            self.title();
            if !self.kept.get() && (self.draft_saved.get() || self.pinned.get()) {
                self.remember_tabs();
            }
            return Ok(());
        };
        self.recover(&text).map_err(|e| format!("{reason}\n\n{e}"))?;
        Err(format!(
            "{reason}\n\nYour edits are safe: choose Find a note to see them, or Save a copy to put them in another file."
        ))
    }

    /// Saves now if there is anything to save. Failures stay visible at the foot of the note and
    /// are tried again; `aloud` also explains the first one in a message.
    pub(super) fn flush_note(&self, aloud: bool) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), AUTOSAVE);
            let _ = KillTimer(Some(self.hwnd), CHECKPOINT);
        }
        if !self.dirty.get() || self.auto_blocked.get() {
            return;
        }
        let result = self.keep();
        let first = self.settle(&result);
        match result {
            // Seldom, and only once the writing pauses: a word that it is kept.
            Ok(()) if aloud && !self.dirty.get() => {
                if self.said_saved.get().is_none_or(|t| t.elapsed().as_secs() > 60) {
                    self.said_saved.set(Some(std::time::Instant::now()));
                    self.say(chrome::Said::Saved);
                }
            }
            Err(reason) if aloud && first && !self.modal.replace(true) => {
                error(Some(self.hwnd), &format!("{reason}\n\nSkyleaf will keep trying. Ctrl+S tries at once."));
                self.modal.set(false);
            }
            _ => {}
        }
    }

    /// Ctrl+S on a note of the notebook: tries whatever stopped the automatic saves, and says
    /// plainly when it did not work. (`command` holds the modal flag, so it asks for no message.)
    pub(super) fn save_now(&self) -> Result<(), String> {
        self.auto_blocked.set(false);
        if !self.dirty.get() {
            return Ok(());
        }
        let result = self.keep();
        self.settle(&result);
        result
    }

    /// Shows or clears "Not saved" and plans the next try. True for the first failure in a row.
    fn settle(&self, result: &Result<(), String>) -> bool {
        let failing = result.is_err() || self.dirty.get();
        let first = !self.failed.replace(failing) && failing;
        if failing && self.recovery.borrow().is_none() {
            unsafe {
                SetTimer(Some(self.hwnd), AUTOSAVE, 5000, None);
            }
        }
        if first || !failing {
            self.repaint();
        }
        first
    }
}
