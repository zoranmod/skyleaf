//! Opt in per saved file. A single user startup entry opens the checked list
//! without sending paths through a shell or activating any windows.
#[path = "notebook.rs"]
pub(super) mod notebook;
use super::*;
use crate::profile;
use std::path::{Component, Prefix};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
const LIMIT: usize = 24;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Item {
    file: PathBuf,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    alpha: u8,
    zoom: i32,
    dpi: u32,
    pinned: bool,
}
fn eligible(path: &Path) -> bool {
    path.is_absolute()
        && matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
        && path.to_str().is_some_and(|s| !s.contains(['\n', '\r', '\t', '\0']) && !s[2..].contains(':'))
        && is_text(path)
        && !path.components().any(|s| matches!(s, Component::ParentDir))
}
fn local(p: &Path) -> bool {
    if !eligible(p) {
        return false;
    }
    let root = p.ancestors().last().unwrap_or(p);
    // Only local disks. Never contact a share while signing in.
    unsafe { windows::Win32::Storage::FileSystem::GetDriveTypeW(&HSTRING::from(root.as_os_str())) == 3 }
}
fn parse(s: &str) -> Vec<Item> {
    s.lines()
        .filter_map(|r| {
            let (numbers, file) = r.split_once('\t')?;
            let file = PathBuf::from(file);
            if !eligible(&file) {
                return None;
            }
            let fields = numbers.split_whitespace().map(str::parse::<i32>).collect::<Result<Vec<_>, _>>().ok()?;
            let (&[x, y, w, h, a, z, _, d], pinned) = (fields.get(..8)?, fields.get(8)) else { return None };
            if fields.len() > 9 || !matches!(pinned, None | Some(0 | 1)) {
                return None;
            }
            if !(-100000..=100000).contains(&x)
                || !(-100000..=100000).contains(&y)
                || !(100..=20000).contains(&w)
                || !(80..=20000).contains(&h)
            {
                return None;
            }
            Some(Item {
                file,
                x,
                y,
                w,
                h,
                alpha: a.clamp(i32::from(crate::one_app::MIN_GLASS), 100) as u8,
                zoom: z.clamp(50, 300),
                pinned: pinned == Some(&1),
                dpi: d.clamp(72, 768) as u32,
            })
        })
        .take(LIMIT)
        .collect()
}
fn encode(items: &[Item]) -> String {
    items
        .iter()
        .map(|i| {
            format!(
                "{} {} {} {} {} {} {} {}{}\t{}\n",
                i.x,
                i.y,
                i.w,
                i.h,
                i.alpha,
                i.zoom,
                1, // (the place of a switch older versions read)
                i.dpi,
                if i.pinned { " 1" } else { "" },
                i.file.display()
            )
        })
        .collect()
}
fn load() -> Vec<Item> {
    profile::path("reminders.txt").and_then(|p| std::fs::read_to_string(p).ok()).map_or_else(Vec::new, |s| parse(&s))
}
pub(super) fn change(path: &Path, state: Option<Item>, explicit: bool) -> Result<(), String> {
    let file = profile::path("reminders.txt").ok_or("Your Windows profile is unavailable.")?;
    if !explicit && !file.is_file() {
        return Ok(());
    }
    let mut changed = false;
    let r = profile::update(&file, |old| {
        let mut items = parse(old);
        let before = !items.is_empty();
        let index = items.iter().position(|i| crate::forms::same_path(&i.file, path));
        match (index, state) {
            (Some(i), Some(item)) => items[i] = item,
            (None, Some(item)) if explicit && items.len() < LIMIT => items.push(item),
            (None, Some(_)) if explicit => {
                return (old.to_owned(), Err("You can have up to 24 startup reminders.".into()));
            }
            (Some(i), None) => {
                items.remove(i);
            }
            _ => return (old.to_owned(), Ok(())),
        }
        let after = !items.is_empty();
        if explicit && (before != after || after && index.is_none()) {
            let every = crate::settings::Settings::load().notes_login;
            if let Err(e) = crate::defaults::at_login(after || every) {
                return (old.to_owned(), Err(e));
            }
            if before != after {
                changed = true;
            }
        }
        (encode(&items), Ok(()))
    });
    match r {
        Ok(r) => r,
        Err(_) => {
            if changed {
                let _ = at_login(crate::settings::Settings::load().notes_login);
            }
            Err("Couldn’t update the reminder list.".into())
        }
    }
}

pub fn reminders() -> Vec<(String, String)> {
    load()
        .into_iter()
        .map(|i| {
            let name = i.file.to_string_lossy().into_owned();
            (name.clone(), name)
        })
        .collect()
}
pub fn remove_reminder(id: &str) -> Result<(), String> {
    change(Path::new(id), None, true)
}
/// Whether Windows starts the notes at sign-in: all of them, or those with a reminder.
pub fn at_login(every: bool) -> Result<(), String> {
    crate::defaults::at_login(every || !load().is_empty())
}
pub fn restore() {
    let every = crate::settings::Settings::load().notes_login;
    let mut files: Vec<_> = if every { notebook::files() } else { Vec::new() };
    files.extend(load().into_iter().map(|i| i.file));
    files.retain(|f| local(f) && f.is_file());
    if !files.is_empty() {
        run_files(files, true);
    }
}

fn rescaled(size: i32, from: u32, to: u32) -> i32 {
    (i64::from(size) * i64::from(to) / i64::from(from.max(1))) as i32
}

impl Note {
    pub(super) fn can_remind(&self) -> bool {
        self.path.borrow().as_ref().is_none_or(|p| local(p))
    }
    fn item(&self) -> Option<Item> {
        let file = self.path.borrow().clone()?;
        load().into_iter().find(|i| crate::forms::same_path(&i.file, &file))
    }
    pub(super) fn stop_reminder(&self, file: &Path) -> Result<Option<Item>, String> {
        let item = self.item();
        if item.is_some() {
            change(file, None, true)?;
        }
        Ok(item)
    }
    pub(super) fn is_reminder(&self) -> bool {
        self.item().is_some()
    }
    fn current_state(&self, file: PathBuf) -> Option<Item> {
        let mut r = RECT::default();
        unsafe {
            if IsIconic(self.hwnd.get()).as_bool() {
                return None;
            }
            GetWindowRect(self.hwnd.get(), &mut r).ok()?;
            Some(Item {
                file,
                x: r.left,
                y: r.top,
                w: r.right - r.left,
                h: r.bottom - r.top,
                alpha: self.alpha.get(),
                zoom: self.zoom.get(),
                dpi: GetDpiForWindow(self.hwnd.get()),
                pinned: self.pinned.get(),
            })
        }
    }
    pub(super) fn toggle_reminder(&self) -> Result<(), String> {
        if self.is_reminder() {
            return change(&self.path.borrow().clone().unwrap_or_default(), None, true);
        }
        self.flush_note(false);
        if self.dirty.get() {
            return Err("Save your edits before setting a reminder.".into());
        }
        self.ensure_draft()?;
        let file = self.path.borrow().clone().ok_or("Save your note first.")?;
        if !local(&file) {
            return Err("Save this note on a local drive to open it at sign-in.".into());
        }
        let state = self.current_state(file.clone()).ok_or("Couldn’t read this window’s position.")?;
        change(&file, Some(state), true)
    }
    // Save as gives an autosaved draft its first user-selected name.
    // Keep any sign-in reminder pointing to the user's working copy.
    pub(super) fn move_draft_reminder(&self, old: &Path, new: PathBuf) -> Result<(), String> {
        if !load().iter().any(|i| crate::forms::same_path(&i.file, old)) {
            return Ok(());
        }
        if !local(&new) {
            change(old, None, true)?;
            return Err("Saved. Sign-in reminders need a file on a local drive. This reminder was turned off.".into());
        }
        let Some(item) = self.current_state(new) else {
            return Ok(());
        };
        let file = profile::path("reminders.txt").ok_or("Your Windows profile is unavailable.")?;
        profile::update(&file, |current| {
            let mut list = parse(current);
            if let Some(idx) = list.iter().position(|i| crate::forms::same_path(&i.file, old)) {
                list.remove(idx);
                if !list.iter().any(|i| crate::forms::same_path(&i.file, &item.file)) {
                    list.push(item);
                }
            }
            (encode(&list), ())
        })
        .map_err(|_| "The file was saved. Check the original reminder in Settings.".to_owned())
    }
    pub(super) fn remember(&self) {
        if !self.selected.get() {
            return;
        }
        self.remember_tabs();
        for n in self.members() {
            if let Some(p) = n.path.borrow().clone()
                && let Some(mut state) = self.current_state(p.clone())
            {
                state.zoom = n.zoom.get();
                let _ = change(&p, Some(state), false);
            }
        }
    }
    pub(super) fn restore_state(&self) -> bool {
        let Some(i) = self.item() else {
            return false;
        };
        self.apply_state(&i);
        true
    }

    fn apply_state(&self, i: &Item) {
        self.pinned.set(i.pinned);
        self.alpha.set(i.alpha);
        if self.send(EM_SETZOOM, i.zoom as usize, 100) != 0 {
            self.zoom.set(i.zoom);
        }
        unsafe {
            let r = RECT { left: i.x, top: i.y, right: i.x + i.w, bottom: i.y + i.h };
            let m = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if GetMonitorInfoW(m, &mut info).as_bool() {
                let area = info.rcWork;
                // (the same size to the eye, if the screen's scale has changed)
                let (mut dpi, mut same) = (i.dpi, i.dpi);
                let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
                let (w, h) = (rescaled(i.w, i.dpi, dpi), rescaled(i.h, i.dpi, dpi));
                let width = w.min(area.right - area.left);
                let height = h.min(area.bottom - area.top);
                let x = i.x.clamp(area.left, area.right - width);
                let y = i.y.clamp(area.top, area.bottom - height);
                // Coming from a screen of another scale Windows resizes it once more on the way.
                for _ in 0..2 {
                    let _ = SetWindowPos(self.hwnd.get(), None, x, y, width, height, SWP_NOACTIVATE | SWP_NOZORDER);
                }
            }
        }
        self.layout();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_keeps_its_size_to_the_eye_on_another_scale() {
        assert_eq!(rescaled(660, 96, 144), 990);
        assert_eq!(rescaled(660, 192, 144), 495);
        assert_eq!(rescaled(660, 144, 144), 660);
    }

    #[test]
    fn restore_checked_local_text_only() {
        let line = "23 -42 840 634 75 130 1 144\tC:\\Notes\\Čaj 1.txt\n";
        assert_eq!(encode(&parse(line)), line);
        assert!(!parse(line)[0].pinned);
        let pinned = line.replace("144", "144 1");
        assert!(parse(&pinned)[0].pinned);
        assert_eq!(encode(&parse(&pinned)), pinned);
        assert!(parse(&line.replace("144", "144 2")).is_empty());
        for bad in ["\\\\server\\folder\\x.txt", "D:\\x.pdf", "C:\\a\\..\\x.txt", "C:\\x:other.txt"] {
            assert!(parse(&format!("0 0 640 480 100 90 1 96\t{bad}")).is_empty());
        }
        assert_eq!(parse(&line.repeat(80)).len(), LIMIT);
    }
}
