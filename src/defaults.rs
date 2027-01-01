//! Register only Skyleaf's per-user capabilities. Windows owns the user's choices.
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

const TYPES: &[(&str, &str, &[&str])] = &[
    ("Skyleaf.PDF", "PDF Document", &["pdf"]),
    (
        "Skyleaf.Image",
        "Image",
        &[
            "jpg", "jpeg", "jpe", "jfif", "png", "gif", "bmp", "dib", "tif", "tiff", "webp", "ico", "heic", "heif",
            "avif",
        ],
    ),
    ("Skyleaf.Text", "Text Document", &["txt", "md", "log"]),
];
const CAP: &str = r"Software\Skyleaf\Capabilities";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "Skyleaf Reminders";

fn exe() -> Result<String, String> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.into_os_string().into_string().ok())
        .filter(|s| !s.contains('"'))
        .ok_or_else(|| "Move Skyleaf to a local folder and try again.".into())
}

fn set(key: &str, name: &str, value: &str) -> Result<(), String> {
    let data = HSTRING::from(value);
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            REG_SZ.0,
            Some(data.as_ptr().cast()),
            ((data.len() + 1) * 2) as u32,
        )
    }
    .ok()
    .map_err(|_| "Windows couldn’t save this setting for your account.".to_string())
}

fn register(exe: &str, mut write: impl FnMut(&str, &str, &str) -> Result<(), String>) -> Result<(), String> {
    let icon = format!("\"{exe}\",0");
    for &(id, title, extensions) in TYPES {
        let root = format!(r"Software\Classes\{id}");
        write(&root, "", title)?;
        write(&root, "FriendlyTypeName", title)?;
        write(&format!(r"{root}\Application"), "ApplicationName", "Skyleaf")?;
        write(&format!(r"{root}\Application"), "ApplicationIcon", &icon)?;
        write(&format!(r"{root}\DefaultIcon"), "", &icon)?;
        write(&format!(r"{root}\shell\open\command"), "", &format!(r#""{exe}" "%1""#))?;
        for ext in extensions {
            write(&format!(r"Software\Classes\.{ext}\OpenWithProgids"), id, "")?;
            write(&format!(r"{CAP}\FileAssociations"), &format!(".{ext}"), id)?;
        }
    }
    write(CAP, "ApplicationName", "Skyleaf")?;
    write(CAP, "ApplicationDescription", "PDFs, photos and notes")?;
    write(CAP, "ApplicationIcon", &icon)?;
    write(r"Software\RegisteredApplications", "Skyleaf", CAP)
}

pub fn open() -> Result<(), String> {
    #[cfg(feature = "test-harness")]
    if testing() {
        let mut keys = String::new();
        register(&exe()?, |key, name, value| {
            keys.push_str(&format!("{key} {name} {value}\n"));
            Ok(())
        })?;
        return std::fs::write(crate::profile::path("test-defaults.txt").ok_or("Test profile unavailable")?, keys)
            .map_err(|e| e.to_string());
    }
    let _com = crate::dialog::ComScope::new();
    register(&exe()?, set)?;
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        for target in [w!("ms-settings:defaultapps?registeredAppUser=Skyleaf"), w!("ms-settings:defaultapps")] {
            if ShellExecuteW(None, w!("open"), target, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL).0 as isize > 32 {
                return Ok(());
            }
        }
    }
    Err("Open Windows Settings → Apps → Default apps → Skyleaf.".into())
}

/// Whether a startup command belongs to a copy that is gone: the folder was moved or deleted.
fn abandoned(command: &str) -> bool {
    command
        .strip_prefix('"')
        .and_then(|c| c.split_once('"'))
        .is_some_and(|(exe, _)| std::path::Path::new(exe).try_exists().is_ok_and(|there| !there))
}

/// Called only after an explicit choice on a saved note. No file names on the command line.
pub(crate) fn at_login(enable: bool) -> Result<(), String> {
    let command = format!("\"{}\" --reminders", exe()?);
    if command.encode_utf16().count() >= 260 && enable {
        return Err("Move Skyleaf to a shorter path first.".into());
    }
    #[cfg(feature = "test-harness")]
    if testing() {
        return std::fs::write(
            crate::profile::path("test-startup.txt").ok_or("Test profile unavailable")?,
            if enable { command } else { String::new() },
        )
        .map_err(|e| e.to_string());
    }
    let mut buf = [0u16; 512];
    let mut bytes = size_of_val(&buf) as u32;
    let key = HSTRING::from(RUN);
    let name = HSTRING::from(NAME);
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    if status != ERROR_FILE_NOT_FOUND {
        status.ok().map_err(|_| "Windows couldn’t read Startup apps.")?;
        let current = String::from_utf16_lossy(&buf[..(bytes as usize / 2).saturating_sub(1)]);
        let ours = current.eq_ignore_ascii_case(&command);
        if !ours && !abandoned(&current) {
            return Err("Another Skyleaf copy manages these reminders. Use that copy to change them.".into());
        }
        if !enable {
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, &name) }
                .ok()
                .map_err(|_| "Windows couldn’t turn off startup.")?;
        } else if !ours {
            set(RUN, NAME, &command)?;
        }
    } else if enable {
        set(RUN, NAME, &command)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_missing_copy_gives_up_its_reminders() {
        let here = std::env::current_exe().unwrap();
        assert!(!abandoned(&format!("\"{}\" --reminders", here.display())));
        let gone = here.with_file_name("moved away").join("skyleaf.exe");
        assert!(abandoned(&format!("\"{}\" --reminders", gone.display())));
        assert!(!abandoned("something else"));
    }

    #[test]
    fn defaults_are_choices_only_and_arguments_are_quoted() {
        let mut associations = Vec::new();
        register(r"C:\App Folder\skyleaf.exe", |key, name, value| {
            assert!(!key.contains("UserChoice") && !key.contains("Print") && !key.contains("shellex") && key != RUN);
            if key.ends_with(r"\command") {
                assert_eq!(value, r#""C:\App Folder\skyleaf.exe" "%1""#);
            }
            if key.ends_with("FileAssociations") {
                associations.push(name.to_owned());
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(associations.len(), 19);
        for ext in [".pdf", ".txt", ".md", ".log", ".jpg", ".heic"] {
            assert!(associations.iter().any(|x| x == ext));
        }
    }
}

#[cfg(feature = "test-harness")]
fn testing() -> bool {
    std::env::var("SKYLEAF_NEW_WINDOW").as_deref() == Ok("1")
        && std::env::var("SKYLEAF_NO_TRAY").as_deref() == Ok("simulate")
}
