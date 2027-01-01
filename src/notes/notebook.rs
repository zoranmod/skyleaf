//! The notebook is a small index, not another copy of the text. Drafts have
//! independent atomic saves and remain available through Open drafts even if
//! the index is lost. Exiting a window is distinct from closing a tab.
use super::*;
use crate::forms::same_path;
use std::io;

#[derive(Clone, Debug, PartialEq)]
struct Tab {
    state: Item,
    active: bool,
    title: usize,
}

type Group = Vec<Tab>;

fn decode(text: &str) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for line in text.lines() {
        let Some((header, data)) = line.split_once(' ') else { continue };
        let Some((marker, number)) = header.split_once(':') else { continue };
        let Ok(title) = number.parse::<usize>() else { continue };
        if !matches!(marker, "A" | "B" | "a" | "b") {
            continue;
        }
        if matches!(marker, "A" | "B") {
            groups.push(Vec::new());
        }
        if let Some(group) = groups.last_mut()
            && let Some(state) = parse(data).pop()
        {
            group.push(Tab { state, title, active: matches!(marker, "A" | "a") });
        }
    }
    groups.retain(|g| !g.is_empty());
    groups
}

fn serialize(groups: &[Group]) -> String {
    let mut text = String::new();
    for group in groups {
        for (i, tab) in group.iter().enumerate() {
            // Uppercase begins a window. 'a' denotes its active tab.
            let marker = if tab.active { 'a' } else { 'b' };
            text.push(if i == 0 { marker.to_ascii_uppercase() } else { marker });
            text.push(':');
            text.push_str(&tab.title.to_string());
            text.push(' ');
            text.push_str(&encode(std::slice::from_ref(&tab.state)));
        }
    }
    text
}

fn merge(
    mut groups: Vec<Group>,
    mut updated: Group,
    remove: Option<&Path>,
    is_open: impl Fn(&Path) -> bool,
) -> Vec<Group> {
    // At sign-in only opted-in siblings load. Preserve the slot of a tab
    // which hasn't been opened, but respect a real tear into another window.
    let mut deferred = Vec::new();
    for group in &mut groups {
        let included = |t: &Tab| updated.iter().any(|u| same_path(&u.state.file, &t.state.file));
        let shared = group.iter().any(included);
        let mut slot = 0;
        group.retain(|t| {
            slot += 1;
            if remove.is_some_and(|p| same_path(p, &t.state.file)) || included(t) {
                return false;
            }
            if shared && !is_open(&t.state.file) {
                let mut sibling = t.clone();
                sibling.active = false;
                deferred.push((slot - 1, sibling));
                return false;
            }
            true
        });
    }
    for (slot, sibling) in deferred {
        updated.insert(slot.min(updated.len()), sibling);
    }
    groups.retain(|g| !g.is_empty());
    if !updated.is_empty() {
        groups.push(updated);
    }
    groups
}

fn index() -> io::Result<PathBuf> {
    profile::path("notebook.txt").ok_or_else(|| io::Error::other("Missing profile"))
}

fn update(group: Group, remove: Option<&Path>) -> io::Result<()> {
    profile::update(&index()?, |old| (serialize(&merge(decode(old), group, remove, |p| opened(p).is_some())), ()))
}

pub(in crate::notes) fn forget(path: &Path) {
    let _ = update(Vec::new(), Some(path));
}

fn read_groups() -> Vec<Group> {
    index().and_then(std::fs::read_to_string).map_or_else(|_| vec![], |s| decode(&s))
}

fn opened(path: &Path) -> Option<Rc<Note>> {
    all().into_iter().find(|n| n.path.borrow().as_ref().is_some_and(|p| same_path(p, path)))
}

// Only the Notes command resumes the notebook. Opening an arbitrary .txt,
// PDF or photo should not put someone's private notes on screen.
pub(in crate::notes) fn open() -> Result<(), String> {
    let mut last = None;
    for group in read_groups() {
        if let Some(n) = resume(group) {
            last = Some(n);
        }
    }
    if let Some(note) = last {
        note.activate_tab();
    } else if let Some(note) = all().into_iter().find(|n| n.selected.get() && n.path.borrow().is_none()) {
        note.activate_tab();
    } else {
        create(None, None, false)?;
    }
    Ok(())
}

// At sign-in load only files individually opted into startup, even if other
// tabs in the same window would normally be resumed.
pub(in crate::notes) fn startup(files: &mut Vec<PathBuf>) {
    for mut group in read_groups() {
        group.retain(|t| files.iter().any(|p| same_path(p, &t.state.file)));
        if !group.is_empty() {
            resume(group);
        }
    }
    files.retain(|p| opened(p).is_none());
}

fn resume(group: Group) -> Option<Rc<Note>> {
    let existing = group.iter().find_map(|t| opened(&t.state.file));
    let id = existing.as_ref().map_or_else(tabs::new_id, |n| n.group.get());
    let mut active = existing.and_then(|n| n.members().into_iter().find(|m| m.selected.get()));
    let mut new = Vec::new();
    for t in group {
        let p = &t.state.file;
        if opened(p).is_some() || !local(p) || !p.is_file() {
            continue;
        }
        // A missing, invalid, or externally locked file must not prevent the
        // others opening. Keep its entry so the next launch can retry.
        if let Ok(n) = build_note(Some(p.clone()), t.title) {
            n.group.set(id);
            n.selected.set(false);
            n.kept.set(true);
            n.apply_state(&t.state);
            new.push((n, t.active));
        }
    }
    if let Some(n) = &active {
        n.repaint();
    } else if let Some((n, _)) = new.iter().find(|(_, active)| *active).or(new.first()) {
        n.selected.set(true);
        n.show_note(false);
        active = Some(n.clone());
    }
    active
}

impl Note {
    pub(in crate::notes) fn remember_tabs(&self) {
        if !self.selected.get() {
            return;
        }
        let members = self.members();
        // A standalone text document stays a regular file until pinned or
        // grouped with a note. Never reopen a network path in the background.
        if !self.pinned.get()
            && members.len() == 1
            && !members.iter().any(|n| n.kept.get() || n.draft_saved.get() || n.path.borrow().is_none())
        {
            return;
        }
        let mut group = Vec::new();
        for n in &members {
            if n.path.borrow().is_none() {
                if members.len() == 1 && !self.pinned.get() && !n.dirty.get() {
                    continue;
                }
                if n.ensure_draft().is_err() {
                    continue;
                }
            }
            let Some(path) = n.path.borrow().clone() else { continue };
            if !local(&path) {
                continue;
            }
            let Some(mut state) = self.current_state(path) else { return };
            state.zoom = n.zoom.get();
            group.push(Tab { state, title: n.untitled, active: n.selected.get() });
        }
        if group.is_empty() {
            return;
        }
        if update(group, None).is_ok() {
            self.index_failed.set(false);
            for n in members {
                n.kept.set(true);
            }
        } else if !self.index_failed.replace(true) {
            let modal = self.modal.replace(true);
            error(Some(self.hwnd), "Couldn't remember the open tabs. Use Open drafts to find saved notes.");
            self.modal.set(modal);
        }
    }

    pub(in crate::notes) fn remove_tab(&self) -> bool {
        let Some(file) = self.path.borrow().clone() else { return true };
        if !self.kept.get() && !self.draft_saved.get() && !self.is_reminder() {
            return true;
        }
        let reminder = self.is_reminder();
        if !self.confirm_remove(reminder) {
            return false;
        }
        if reminder && let Err(e) = change(&file, None, true) {
            error(Some(self.hwnd), &e);
            return false;
        }
        if update(vec![], Some(&file)).is_err() {
            error(Some(self.hwnd), "Couldn't update the list of open tabs. Your note is still saved.");
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: usize, active: bool) -> Tab {
        let line = format!("23 -42 840 634 75 130 1 144 1\tC:\\Notes\\Čaj {id}.txt\n");
        Tab { state: parse(&line).pop().unwrap(), active, title: id }
    }

    #[test]
    fn reopen_windows_with_order_active_tab_and_pin() {
        let windows = vec![vec![tab(1, false), tab(2, true)], vec![tab(3, true)]];
        assert_eq!(decode(&serialize(&windows)), windows);
        assert_eq!(decode(&format!("A broken\n{}b invalid", serialize(&windows))), windows);
    }

    #[test]
    fn updating_a_sign_in_reminder_keeps_the_other_tabs_in_its_window() {
        let groups = vec![vec![tab(1, true), tab(2, false), tab(3, false)]];
        let updated = merge(groups, vec![tab(2, true)], None, |_| false);
        assert_eq!(updated, vec![vec![tab(1, false), tab(2, true), tab(3, false)]]);
    }

    #[test]
    fn detach_rejoin_and_forget_do_not_discard_other_windows() {
        let groups = vec![vec![tab(1, false), tab(2, true)], vec![tab(3, true)]];
        let groups = merge(groups, vec![tab(2, true)], None, |_| true);
        assert_eq!(groups.len(), 3);
        let groups = merge(groups, vec![tab(1, true), tab(2, false)], None, |_| true);
        assert_eq!(groups.len(), 2);
        let groups = merge(groups, vec![], Some(&tab(1, true).state.file), |_| true);
        assert_eq!(groups, vec![vec![tab(3, true)], vec![tab(2, false)]]);
    }
}
