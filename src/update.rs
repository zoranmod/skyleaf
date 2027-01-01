//! Updates from Skyleaf's own GitHub releases.
//!
//! Checking asks GitHub's public API for the latest release; nothing about the user is sent, only
//! "Skyleaf/<version>" as the client name. Installing downloads that release's zip, checks it
//! against the SHA-256 published next to it (`<zip>.sha256`), unpacks it beside the app and swaps
//! the files in: a running exe and a loaded DLL may be renamed on Windows, so the old ones step
//! into a private staging directory, and the new ones take their names. If any
//! step fails, what was swapped is put back. Settings and positions live in %APPDATA% and are never
//! touched. Then Skyleaf starts again with the same files open.
//!
//! Everything here blocks: it runs on a thread of its own.

mod archive;

use std::ffi::c_void;
use std::path::{Path, PathBuf};

use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR};

pub const REPO: &str = "zoranmod/skyleaf";
/// The releases page (opened when Skyleaf can't install by itself).
pub const PAGE: &str = "https://github.com/zoranmod/skyleaf/releases/latest";
pub const STAGE: &str = ".skyleaf-maintenance";
/// Fixed release assets shared with the packager. PDFium can add new notices.
const PACKAGE: &str = include_str!("../tools/package-files.txt");

fn managed(rel: &Path) -> bool {
    PACKAGE.lines().any(|name| rel == Path::new(name))
        || (rel.parent() == Some(Path::new("licenses/pdfium"))
            && matches!(rel.extension().and_then(|s| s.to_str()), Some("txt" | "ijg" | "md")))
}
const OWNER: &[u8] = b"Skyleaf update workspace v1";
/// The most a release zip may be (it is about 7 MB).
const MAX_ZIP: usize = 64 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// What's new, as plain lines (Markdown marks taken out).
    pub notes: String,
    pub page: String,
    pub zip_url: String,
    pub sha_url: String,
}

/// Where releases are looked up: GitHub, or (for tests only) a server on this computer named in
/// SKYLEAF_UPDATE_FEED ("http://127.0.0.1:<port>"), laid out the same way.
struct Feed {
    api: String,
    page: String,
    downloads: String,
}

#[cfg(any(test, feature = "test-harness"))]
fn test_origin(base: &str) -> Option<String> {
    let port = base.trim_end_matches('/').strip_prefix("http://127.0.0.1:")?.parse::<u16>().ok()?;
    (port != 0).then(|| format!("http://127.0.0.1:{port}"))
}

fn feed() -> Feed {
    #[cfg(feature = "test-harness")]
    if let Some(base) = std::env::var("SKYLEAF_UPDATE_FEED").ok().and_then(|s| test_origin(&s)) {
        return Feed {
            api: format!("{base}/api/latest"),
            page: format!("{base}/latest"),
            downloads: format!("{base}/download/"),
        };
    }
    Feed {
        api: format!("https://api.github.com/repos/{REPO}/releases/latest"),
        page: PAGE.into(),
        downloads: format!("https://github.com/{REPO}/releases/download/"),
    }
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn parse_version(s: &str) -> Option<Vec<u32>> {
    let s = s.strip_prefix('v').unwrap_or(s);
    let parts: Option<Vec<u32>> = s.split('.').take(5).map(|p| {
        if p.is_empty() || p.len() > 6 || !p.bytes().all(|b| b.is_ascii_digit()) { None } else { p.parse().ok() }
    }).collect();
    parts.filter(|p| (2..=4).contains(&p.len()))
}

pub fn is_newer(candidate: &str, than: &str) -> bool {
    match (parse_version(candidate), parse_version(than)) {
        (Some(mut a), Some(mut b)) => {
            a.resize(4, 0);
            b.resize(4, 0);
            a > b
        }
        _ => false,
    }
}

fn release_version(tag: &str) -> Option<String> {
    let version = tag.strip_prefix('v')?;
    parse_version(tag)?;
    Some(version.to_owned())
}

fn zip_name(version: &str) -> String {
    format!("Skyleaf-{version}-win-x64.zip")
}

// ---- checking ------------------------------------------------------------------------------

/// The latest published release (whatever its version), or why it couldn't be found.
pub fn latest() -> Result<Release, String> {
    let f = feed();
    match get(&f.api, 4 << 20, true, &mut |_, _| true) {
        Ok(r) if r.status == 200 => from_api(&f, &r.body),
        // GitHub limits how often one address may ask its API: the releases page then tells the
        // latest version (without its notes)
        Ok(r) if r.status == 403 || r.status == 429 => from_page(&f),
        Ok(r) => Err(format!("GitHub answered {}", r.status)),
        Err(e) => Err(e),
    }
}

fn from_api(f: &Feed, body: &[u8]) -> Result<Release, String> {
    let text = std::str::from_utf8(body).map_err(|_| "GitHub's answer wasn't readable")?;
    let v = json::parse(text).ok_or("GitHub's answer wasn't readable")?;
    let tag = v.get("tag_name").and_then(|t| t.str()).unwrap_or_default();
    let version = release_version(tag).ok_or("The latest release has no version number")?;
    if v.get("draft").and_then(|d| d.bool()) == Some(true) || v.get("prerelease").and_then(|d| d.bool()) == Some(true) {
        return Err("The latest release isn't final".into());
    }
    // only this release's own files, at their own addresses
    let base = format!("{}{tag}/", f.downloads);
    let zip = zip_name(&version);
    let (zip_url, sha_url) = (format!("{base}{zip}"), format!("{base}{zip}.sha256"));
    let mut has = (false, false);
    for a in v.get("assets").and_then(|a| a.arr()).unwrap_or(&[]) {
        let url = a.get("browser_download_url").and_then(|u| u.str()).unwrap_or_default();
        has.0 |= url == zip_url;
        has.1 |= url == sha_url;
    }
    // (an older or the same version needs no files: it is only compared)
    if !(has.0 && has.1) && is_newer(&version, current()) {
        return Err(format!("Skyleaf {version} is published, but its download isn't complete yet. Try again later."));
    }
    let page = v
        .get("html_url")
        .and_then(|u| u.str())
        .filter(|u| u.starts_with(&format!("https://github.com/{REPO}/releases/")))
        .map(String::from)
        .unwrap_or_else(|| f.page.clone());
    let notes = plain_notes(v.get("body").and_then(|b| b.str()).unwrap_or_default());
    Ok(Release { version, notes, page, zip_url, sha_url })
}

fn from_page(f: &Feed) -> Result<Release, String> {
    let r = get(&f.page, 1 << 20, false, &mut |_, _| true)?;
    let tag = r
        .location
        .as_deref()
        .and_then(|l| l.rsplit_once("/releases/tag/").map(|(_, t)| t.to_string()))
        .ok_or("GitHub is busy. Try again in a while.")?;
    let version = release_version(&tag).ok_or("GitHub is busy. Try again in a while.")?;
    let base = format!("{}{tag}/", f.downloads);
    let zip = zip_name(&version);
    Ok(Release {
        page: format!("https://github.com/{REPO}/releases/tag/{tag}"),
        zip_url: format!("{base}{zip}"),
        sha_url: format!("{base}{zip}.sha256"),
        notes: String::new(),
        version,
    })
}

/// Release notes as plain lines: headings, bold marks, links and the download part go.
pub fn plain_notes(md: &str) -> String {
    let mut out: Vec<String> = vec![];
    let mut skipping = false;
    for line in md.lines() {
        let l = line.trim_end();
        let t = l.trim_start();
        if t.starts_with('#') {
            let title = t.trim_start_matches('#').trim();
            skipping = title.to_lowercase().starts_with("download") || title.to_lowercase().starts_with("install");
            if skipping || title.is_empty() {
                continue;
            }
            out.push(strip_marks(title));
            continue;
        }
        if skipping || t == "---" {
            continue;
        }
        let t = if let Some(rest) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) { format!("•  {}", strip_marks(rest)) } else { strip_marks(t) };
        if t.is_empty() && out.last().is_none_or(|l| l.is_empty()) {
            continue;
        }
        out.push(t);
    }
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    out.join("\n")
}

fn strip_marks(s: &str) -> String {
    // [text](link) → text; **bold**, `code` → their text
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('[') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find("](").and_then(|j| after[j..].find(')').map(|k| (j, j + k))) {
            Some((j, k)) => {
                out.push_str(&after[..j]);
                rest = &after[k + 1..];
            }
            None => {
                out.push('[');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "")
}

// ---- installing ----------------------------------------------------------------------------

/// The folder Skyleaf runs from, if it may write there (else the release page is offered).
pub fn app_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    if !dir.join("pdfium.dll").is_file() {
        return None;
    }
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
    let probe = dir.join(format!(".skyleaf-write-test-{}", std::process::id()));
    // Windows removes only this newly created file when the probe handle closes.
    std::fs::OpenOptions::new().write(true).create_new(true).share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0).open(probe).ok()?;
    Some(dir)
}

fn is_redirect(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    metadata.file_attributes() & windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
}

/// The marker doubles as an exclusive lock for update and cleanup, including across processes.
fn maintenance(dir: &Path, create: bool) -> std::io::Result<std::fs::File> {
    use std::io::{Read, Write};
    use std::os::windows::fs::OpenOptionsExt;
    let stage = dir.join(STAGE);
    let fresh = create && match std::fs::create_dir(&stage) {
        Ok(()) => true,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
        Err(e) => return Err(e),
    };
    if is_redirect(&std::fs::symlink_metadata(&stage)?) {
        return Err(std::io::Error::other("redirected update directory"));
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).share_mode(0);
    let mut file = opts.create_new(fresh).open(stage.join("owner"))?;
    if fresh {
        file.write_all(OWNER)?;
    } else {
        let mut magic = [0; OWNER.len()];
        file.read_exact(&mut magic)?;
        if magic != OWNER { return Err(std::io::Error::other("unrecognized update directory")); }
    }
    Ok(file)
}

pub struct Download {
    root: PathBuf,
    _lock: std::fs::File,
    preserve: bool,
}

impl Drop for Download {
    fn drop(&mut self) {
        if !self.preserve { let _ = std::fs::remove_dir_all(&self.root); }
    }
}

/// Downloads, checks and unpacks `rel` beside the app; `progress(done, total)` returns false to
/// stop. Gives the unpacked folder (with skyleaf.exe in it).
pub fn download(rel: &Release, dir: &Path, progress: &mut dyn FnMut(u64, u64) -> bool) -> Result<Download, String> {
    let lock = maintenance(dir, true).map_err(|e| format!("Update directory is unavailable ({e})"))?;
    let sha = get(&rel.sha_url, 4096, true, &mut |_, _| true)?;
    if sha.status != 200 {
        return Err(format!("The checksum couldn't be downloaded ({})", sha.status));
    }
    let expected = String::from_utf8_lossy(&sha.body).split_whitespace().next().unwrap_or_default().to_lowercase();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("The release's checksum isn't readable".into());
    }
    let zip = get(&rel.zip_url, MAX_ZIP, true, progress)?;
    if zip.status != 200 {
        return Err(format!("The update couldn't be downloaded ({})", zip.status));
    }
    if sha256_hex(&zip.body) != expected {
        return Err("The download doesn't match its checksum, so it wasn't installed".into());
    }
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let stage = dir.join(STAGE).join(format!("update-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&stage).map_err(|e| format!("Couldn't create the update directory ({e})"))?;
    let download = Download { root: stage.clone(), _lock: lock, preserve: false };
    archive::unpack(&zip.body, &stage)?;
    let new = stage.join("Skyleaf");
    validate_package(&new)?;
    Ok(download)
}

/// Every file under `dir`, as paths relative to it.
fn files(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    if is_redirect(&std::fs::symlink_metadata(dir)?) {
        return Err(std::io::Error::other("redirected package directory"));
    }
    let mut out = vec![];
    let mut todo = vec![PathBuf::new()];
    while let Some(rel) = todo.pop() {
        for e in std::fs::read_dir(dir.join(&rel))? {
            let e = e?;
            let r = rel.join(e.file_name());
            let metadata = std::fs::symlink_metadata(e.path())?;
            if is_redirect(&metadata) { return Err(std::io::Error::other("redirected file in update")); }
            if metadata.is_dir() {
                todo.push(r);
            } else {
                out.push(r);
            }
        }
    }
    Ok(out)
}

fn validate_package(new: &Path) -> Result<(), String> {
    let list = files(new).map_err(|e| format!("Couldn't read the update ({e})"))?;
    if list.iter().any(|p| !managed(p)) {
        return Err("The update contains unexpected files. Open the release page to review the package.".into());
    }
    for name in PACKAGE.lines() {
        let path = Path::new(name);
        if !list.iter().any(|p| p == path) || !std::fs::metadata(new.join(path)).is_ok_and(|m| m.len() > 0) {
            return Err(format!("The update is missing {name}."));
        }
    }
    Ok(())
}

pub fn install(mut download: Download, dir: &Path) -> Result<(), String> {
    let backup = download.root.join("previous");
    download.preserve = true;
    swap(&download.root.join("Skyleaf"), dir, &backup)?;
    // A missing completion marker preserves backups if the process dies during a swap.
    let _ = std::fs::write(download.root.join("complete"), OWNER);
    // Cleanup retries on the next launch, after the old mapped binaries are released.
    Ok(())
}

fn swap(new: &Path, dir: &Path, backup: &Path) -> Result<(), String> {
    let list = files(new).map_err(|e| format!("Couldn't install the update ({e})"))?;
    // A portable installation can contain junctions into an unrelated folder.
    for rel in &list {
        if !managed(rel) {
            return Err(format!("Unexpected file in update: {}", rel.display()));
        }
        for component in rel.ancestors().filter(|p| !p.as_os_str().is_empty()) {
            match std::fs::symlink_metadata(dir.join(component)) {
                Ok(m) if is_redirect(&m) => return Err(format!("Update path is redirected: {}", component.display())),
                Ok(_) => (),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(format!("Cannot inspect update destination: {e}")),
            }
        }
    }
    // the program itself last: if anything before it fails, the old one still runs as it was
    let mut list = list;
    list.sort_by_key(|p| p.as_os_str().eq_ignore_ascii_case("skyleaf.exe"));
    // (each file swapped, and where its old one went)
    let mut done: Vec<(PathBuf, Option<PathBuf>)> = vec![];
    let mut fail = None;
    for rel in &list {
        let (from, to) = (new.join(rel), dir.join(rel));
        let old = if to.exists() {
            let old = backup.join(rel);
            if !to.is_file() || old.exists() {
                fail = Some(std::io::Error::other("the update destination is occupied"));
                break;
            }
            if let Err(e) = std::fs::create_dir_all(old.parent().unwrap_or(backup)) {
                fail = Some(e);
                break;
            }
            if let Err(e) = std::fs::rename(&to, &old) {
                fail = Some(e);
                break;
            }
            Some(old)
        } else {
            None
        };
        if let Some(parent) = to.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = std::fs::rename(&from, &to) {
            if let Some(old) = &old {
                let _ = std::fs::rename(old, &to);
            }
            fail = Some(e);
            break;
        }
        done.push((to, old));
    }
    if let Some(e) = fail {
        for (to, old) in done.into_iter().rev() {
            let _ = std::fs::remove_file(&to);
            if let Some(old) = old {
                let _ = std::fs::rename(old, &to);
            }
        }
        return Err(format!("Couldn't install the update ({e}); any remaining backups are in {}", backup.display()));
    }
    Ok(())
}

pub fn clean_up() {
    let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)) else { return };
    legacy_cleanup(&dir);
    cleanup_in(&dir);
}

/// Updaters up to 0.9.0 set the old files aside beside the new ones as `<name>.skyleaf-old`
/// (or `.skyleaf-old2`..`9`). Only such a file whose own `<name>` is there beside it goes, in
/// Skyleaf's own folders: a user's file that merely has that ending in its name stays.
fn legacy_cleanup(dir: &Path) {
    for sub in ["", "licenses", "licenses/pdfium", "tools"] {
        if Path::new(sub).ancestors().any(|part| {
            !std::fs::symlink_metadata(dir.join(part)).is_ok_and(|m| m.is_dir() && !is_redirect(&m))
        }) { continue; }
        let folder = dir.join(sub);
        let Ok(list) = std::fs::read_dir(&folder) else { continue };
        for entry in list.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(i) = name.rfind(".skyleaf-old") else { continue };
            let tail = &name[i + ".skyleaf-old".len()..];
            if !(tail.is_empty() || matches!(tail.as_bytes(), [b'2'..=b'9'])) {
                continue;
            }
            let path = entry.path();
            let plain = folder.join(&name[..i]);
            let regular = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && !is_redirect(&m));
            if managed(&Path::new(sub).join(&name[..i])) && regular(&plain) && regular(&path) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    // Older stages have no ownership receipt. Only reclaim a complete old
    // package with a recognizable inventory, never a folder by name alone.
    let old = dir.join(".skyleaf-update");
    if let Ok(list) = files(&old)
        && list.iter().any(|p| p == Path::new("Skyleaf/skyleaf.exe"))
        && list.iter().any(|p| p == Path::new("Skyleaf/pdfium.dll"))
        && list.iter().all(|p| p.strip_prefix("Skyleaf").is_ok_and(managed))
    {
        for file in list { let _ = std::fs::remove_file(old.join(file)); }
        for sub in ["Skyleaf/licenses/pdfium", "Skyleaf/licenses", "Skyleaf/tools", "Skyleaf", ""] {
            let _ = std::fs::remove_dir(old.join(sub));
        }
    }
}

fn cleanup_in(dir: &Path) {
    let Ok(_lock) = maintenance(dir, false) else { return };
    if let Ok(list) = std::fs::read_dir(dir.join(STAGE)) {
        for entry in list.flatten() {
            if entry.file_name().to_string_lossy().starts_with("update-")
                && std::fs::symlink_metadata(entry.path()).is_ok_and(|m| m.is_dir() && !is_redirect(&m))
                && std::fs::read(entry.path().join("complete")).is_ok_and(|s| s == OWNER)
            {
                let path = entry.path();
                // Keep the receipt until every mapped DLL or executable can be removed.
                for name in ["previous", "Skyleaf"] {
                    let _ = std::fs::remove_dir_all(path.join(name));
                }
                if !path.join("previous").exists() && !path.join("Skyleaf").exists() {
                    let _ = std::fs::remove_file(path.join("complete"));
                    let _ = std::fs::remove_dir(path);
                }
            }
        }
    }
}

/// Starts the (new) Skyleaf with these files; it waits for this one to exit first.
pub fn restart(paths: &[PathBuf]) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(format!("--after-update={}", std::process::id()));
    cmd.args(paths);
    cmd.env_remove("SKYLEAF_NEW_WINDOW");
    cmd.spawn().is_ok()
}

/// Starts the new version's notes with these files, once this process is gone.
pub fn start_notes(shown: &[PathBuf], hidden: &[PathBuf]) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--notes-again").arg(std::process::id().to_string()).args(shown).arg("--hidden").args(hidden);
    cmd.spawn().is_ok()
}

/// Called first thing by a Skyleaf started by `restart`: waits (at most 20 s) for the old one to
/// be gone, so the files go to this one and the old one's settings are saved.
pub fn wait_for(pid: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(h, 20_000);
            let _ = CloseHandle(h);
        }
    }
}

// ---- SHA-256 -------------------------------------------------------------------------------

pub fn sha256_hex(data: &[u8]) -> String {
    use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    let mut out = [0u8; 32];
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    if status.0 != 0 {
        return String::new();
    }
    out.iter().map(|b| format!("{b:02x}")).collect()
}

// ---- HTTP (WinHTTP: the system's own, with its proxy settings and certificate checks) ------

struct Response {
    status: u32,
    body: Vec<u8>,
    location: Option<String>,
}

struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

const BAD_SOURCE: &str = "GitHub returned an unexpected update address.";
const MAX_URL: usize = 16 * 1024;

/// Connect to the exact host we checked. Keep the signed request path and
/// query intact. Only explicit test builds know the loopback feed.
fn endpoint(url: &str) -> Option<(&str, u16, &str)> {
    if url.len() > MAX_URL || !url.is_ascii() || url.bytes().any(|b| b <= b' ' || matches!(b, 127 | b'\\' | b'#')) {
        return None;
    }
    if let Some(rest) = url.strip_prefix("https://") {
        let (host, path) = rest.split_at(rest.find('/')?);
        let allowed = match host {
            "api.github.com" => path.starts_with("/repos/zoranmod/skyleaf/releases/"),
            "github.com" => path.starts_with("/zoranmod/skyleaf/releases/"),
            "release-assets.githubusercontent.com" | "objects.githubusercontent.com"
                | "github-releases.githubusercontent.com" => true,
            _ => false,
        };
        return allowed.then_some((host, 443, path));
    }
    #[cfg(feature = "test-harness")]
    if let Some(origin) = std::env::var("SKYLEAF_UPDATE_FEED").ok().and_then(|s| test_origin(&s)) {
        let path = url.strip_prefix(origin.as_str())?;
        let port = origin.rsplit_once(':')?.1.parse().ok()?;
        return path.starts_with('/').then_some(("127.0.0.1", port, path));
    }
    None
}

fn redirected(base: &str, location: &str) -> Option<String> {
    let (_, _, path) = endpoint(base)?;
    let target = if location.starts_with('/') && !location.starts_with("//") {
        format!("{}{location}", base.strip_suffix(path)?)
    } else {
        location.to_owned()
    };
    if base.starts_with("https://") != target.starts_with("https://") { return None; }
    endpoint(&target)?;
    Some(target)
}

fn get(url: &str, max: usize, follow: bool, progress: &mut dyn FnMut(u64, u64) -> bool) -> Result<Response, String> {
    let mut url = url.to_owned();
    for _ in 0..=4 {
        let response = request(&url, max, progress)?;
        if !follow || response.location.is_none() { return Ok(response); }
        url = response.location.ok_or(BAD_SOURCE)?;
    }
    Err("Too many redirects while checking for updates.".into())
}

fn request(url: &str, max: usize, progress: &mut dyn FnMut(u64, u64) -> bool) -> Result<Response, String> {
    let offline = || "Couldn't reach GitHub. Check the connection and try again.".to_string();
    let (host, port, path) = endpoint(url).ok_or(BAD_SOURCE)?;
    let secure = url.starts_with("https://");
    unsafe {
        let agent = HSTRING::from(format!("Skyleaf/{}", current()));
        let session = Handle(WinHttpOpen(&agent, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() {
            return Err(offline());
        }
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 30_000);
        let conn = Handle(WinHttpConnect(session.0, &HSTRING::from(host), port, 0));
        if conn.0.is_null() {
            return Err(offline());
        }
        let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let req = Handle(WinHttpOpenRequest(conn.0, &HSTRING::from("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags));
        if req.0.is_null() {
            return Err(offline());
        }
        // Validate each redirect before sending a new request, including
        // when the releases endpoint is used to read only a Location header.
        let v = WINHTTP_DISABLE_REDIRECTS.to_le_bytes();
        WinHttpSetOption(Some(req.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&v)).map_err(|_| offline())?;
        let headers: Vec<u16> = "Accept: application/vnd.github+json\r\n".encode_utf16().collect();
        WinHttpSendRequest(req.0, Some(&headers), None, 0, 0, 0).map_err(|_| offline())?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut()).map_err(|_| offline())?;
        let status = query_number(req.0, WINHTTP_QUERY_STATUS_CODE).unwrap_or(0);
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let header = query_text(req.0, WINHTTP_QUERY_LOCATION).ok_or(BAD_SOURCE)?;
            let location = redirected(url, &header).ok_or(BAD_SOURCE)?;
            return Ok(Response {status, body:Vec::new(), location:Some(location)});
        }
        if status != 200 {
            return Ok(Response {status, body:Vec::new(), location:None});
        }
        let total = query_number(req.0, WINHTTP_QUERY_CONTENT_LENGTH).unwrap_or(0) as u64;
        if total > max as u64 {
            return Err("The download is larger than expected".into());
        }
        let mut body = Vec::with_capacity(total as usize);
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            let mut n = 0u32;
            WinHttpReadData(req.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut n).map_err(|_| "The connection broke off. Try again.".to_string())?;
            if n == 0 {
                break;
            }
            if n as usize > max - body.len() {
                return Err("The download is larger than expected".into());
            }
            body.extend_from_slice(&buf[..n as usize]);
            if !progress(body.len() as u64, total) {
                return Err(String::new()); // (stopped)
            }
        }
        Ok(Response { status, body, location: None })
    }
}

unsafe fn query_number(req: *mut c_void, what: u32) -> Option<u32> {
    let mut v = 0u32;
    let mut len = 4u32;
    unsafe { WinHttpQueryHeaders(req, what | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut v as *mut u32 as *mut c_void), &mut len, std::ptr::null_mut()) }.ok()?;
    Some(v)
}

unsafe fn query_text(req: *mut c_void, what: u32) -> Option<String> {
    // Signed asset URLs can exceed 1 KiB. Reserve space for the terminator.
    let mut buf = vec![0u16; MAX_URL + 1];
    let mut len = (buf.len() * 2) as u32;
    unsafe { WinHttpQueryHeaders(req, what, PCWSTR::null(), Some(buf.as_mut_ptr() as *mut c_void), &mut len, std::ptr::null_mut()) }.ok()?;
    String::from_utf16(buf.get(..len as usize / 2)?).ok()
}

// ---- a small JSON reader (enough for GitHub's release answer) ------------------------------

pub mod json {
    #[derive(Debug, Clone, PartialEq)]
    pub enum Value {
        Null,
        Bool(bool),
        Num(f64),
        Str(String),
        Arr(Vec<Value>),
        Obj(Vec<(String, Value)>),
    }

    impl Value {
        pub fn get(&self, key: &str) -> Option<&Value> {
            match self {
                Value::Obj(m) => m.iter().find(|(k, _)| k == key).map(|(_, v)| v),
                _ => None,
            }
        }
        pub fn str(&self) -> Option<&str> {
            if let Value::Str(s) = self { Some(s) } else { None }
        }
        pub fn bool(&self) -> Option<bool> {
            if let Value::Bool(b) = self { Some(*b) } else { None }
        }
        pub fn arr(&self) -> Option<&[Value]> {
            if let Value::Arr(a) = self { Some(a) } else { None }
        }
    }

    pub fn parse(s: &str) -> Option<Value> {
        let mut p = P { b: s.as_bytes(), i: 0, depth: 0 };
        let v = p.value()?;
        p.ws();
        (p.i == p.b.len()).then_some(v)
    }

    struct P<'a> {
        b: &'a [u8],
        i: usize,
        depth: u32,
    }

    impl P<'_> {
        fn ws(&mut self) {
            while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
                self.i += 1;
            }
        }
        fn eat(&mut self, c: u8) -> bool {
            self.ws();
            if self.b.get(self.i) == Some(&c) {
                self.i += 1;
                true
            } else {
                false
            }
        }
        fn lit(&mut self, word: &str, v: Value) -> Option<Value> {
            if self.b[self.i..].starts_with(word.as_bytes()) {
                self.i += word.len();
                Some(v)
            } else {
                None
            }
        }
        fn value(&mut self) -> Option<Value> {
            self.ws();
            self.depth += 1;
            if self.depth > 64 {
                return None;
            }
            let v = match *self.b.get(self.i)? {
                b'{' => {
                    self.i += 1;
                    let mut m = vec![];
                    if !self.eat(b'}') {
                        loop {
                            self.ws();
                            let k = self.string()?;
                            if !self.eat(b':') {
                                return None;
                            }
                            m.push((k, self.value()?));
                            if self.eat(b'}') {
                                break;
                            }
                            if !self.eat(b',') {
                                return None;
                            }
                        }
                    }
                    Value::Obj(m)
                }
                b'[' => {
                    self.i += 1;
                    let mut a = vec![];
                    if !self.eat(b']') {
                        loop {
                            a.push(self.value()?);
                            if self.eat(b']') {
                                break;
                            }
                            if !self.eat(b',') {
                                return None;
                            }
                        }
                    }
                    Value::Arr(a)
                }
                b'"' => Value::Str(self.string()?),
                b't' => self.lit("true", Value::Bool(true))?,
                b'f' => self.lit("false", Value::Bool(false))?,
                b'n' => self.lit("null", Value::Null)?,
                _ => {
                    let start = self.i;
                    while self.i < self.b.len() && matches!(self.b[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
                        self.i += 1;
                    }
                    Value::Num(std::str::from_utf8(&self.b[start..self.i]).ok()?.parse().ok()?)
                }
            };
            self.depth -= 1;
            Some(v)
        }
        fn hex4(&mut self) -> Option<u32> {
            let h = std::str::from_utf8(self.b.get(self.i..self.i + 4)?).ok()?;
            self.i += 4;
            u32::from_str_radix(h, 16).ok()
        }
        fn string(&mut self) -> Option<String> {
            if self.b.get(self.i) != Some(&b'"') {
                return None;
            }
            self.i += 1;
            let mut out: Vec<u8> = vec![];
            loop {
                let c = *self.b.get(self.i)?;
                self.i += 1;
                match c {
                    b'"' => break,
                    b'\\' => {
                        let e = *self.b.get(self.i)?;
                        self.i += 1;
                        let ch = match e {
                            b'n' => '\n',
                            b't' => '\t',
                            b'r' => '\r',
                            b'b' => '\u{8}',
                            b'f' => '\u{c}',
                            b'u' => {
                                let hi = self.hex4()?;
                                let code = if (0xD800..0xDC00).contains(&hi) && self.b.get(self.i..self.i + 2) == Some(b"\\u") {
                                    self.i += 2;
                                    let lo = self.hex4()?;
                                    0x10000 + ((hi - 0xD800) << 10) + (lo.wrapping_sub(0xDC00) & 0x3FF)
                                } else {
                                    hi
                                };
                                char::from_u32(code).unwrap_or('\u{FFFD}')
                            }
                            other => other as char,
                        };
                        let mut tmp = [0u8; 4];
                        out.extend_from_slice(ch.encode_utf8(&mut tmp).as_bytes());
                    }
                    _ => out.push(c),
                }
            }
            String::from_utf8(out).ok()
        }
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn old_updaters_leftovers_go_but_user_files_stay() {
        let root = std::env::temp_dir().join(format!("skyleaf-legacy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("licenses")).unwrap();
        for f in ["skyleaf.exe", "skyleaf.exe.skyleaf-old", "pdfium.dll", "pdfium.dll.skyleaf-old2",
                  "licenses/gpui-LICENSE.txt", "licenses/gpui-LICENSE.txt.skyleaf-old", "lonely.skyleaf-old", "x.pdf", "x.pdf.skyleaf-old", "x.pdf.skyleaf-old copy"] {
            std::fs::write(root.join(f), b"1").unwrap();
        }
        legacy_cleanup(&root);
        for gone in ["skyleaf.exe.skyleaf-old", "pdfium.dll.skyleaf-old2", "licenses/gpui-LICENSE.txt.skyleaf-old"] {
            assert!(!root.join(gone).exists(), "{gone}");
        }
        for kept in ["skyleaf.exe", "pdfium.dll", "licenses/gpui-LICENSE.txt", "lonely.skyleaf-old", "x.pdf.skyleaf-old copy"] {
            assert!(root.join(kept).exists(), "{kept}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
    use super::*;

    #[test]
    fn test_feed_is_confined_to_loopback() {
        assert_eq!(test_origin("http://127.0.0.1:5000/").as_deref(), Some("http://127.0.0.1:5000"));
        for bad in ["http://localhost:5000", "http://127.0.0.1:0", "http://127.0.0.1:65536",
                    "http://127.0.0.1:5000/path", "http://127.0.0.1:5000@other.invalid"] {
            assert!(test_origin(bad).is_none());
        }
    }

    #[test]
    fn validates_each_update_location_and_preserves_signed_queries() {
        let asset = format!("https://release-assets.githubusercontent.com/download?token={}%2F", "a".repeat(2500));
        assert_eq!(redirected(PAGE, &asset), Some(asset.clone()));
        assert_eq!(endpoint(&asset).unwrap().1, 443);
        assert_eq!(redirected(PAGE, "/zoranmod/skyleaf/releases/tag/v1.2.3").as_deref(),
            Some("https://github.com/zoranmod/skyleaf/releases/tag/v1.2.3"));
        for other in ["https://example.invalid/file", "//example.invalid/file", "http://github.com/",
            "https://github.com/other/file", "https://release-assets.githubusercontent.com.invalid/file",
            "https://github.com:443/zoranmod/skyleaf/releases/latest", "https://github.com@other.invalid/file"] {
            assert_eq!(redirected(PAGE, other), None);
        }
    }

    #[cfg(not(feature = "test-harness"))]
    #[test]
    fn production_endpoints_are_https_only() {
        assert!(endpoint("http://127.0.0.1:9000/api/latest").is_none());
        let source = feed();
        for url in [source.api, source.page, source.downloads] {
            assert!(url.starts_with("https://") && endpoint(&url).is_some());
        }
    }

    // Opt-in end-to-end verification of the public asset hosts. Only a
    // fresh temporary staging directory is used. Never install or launch.
    #[test]
    fn check_published_download_if_requested() {
        let Ok(version) = std::env::var("SKYLEAF_TEST_DOWNLOAD") else { return };
        assert!(parse_version(&version).is_some() && !version.starts_with('v'));
        let name = zip_name(&version);
        let url = format!("https://github.com/{REPO}/releases/download/v{version}/{name}");
        let sha = get(&format!("{url}.sha256"), 4096, true, &mut |_, _| true).unwrap();
        assert_eq!(sha.status, 200);
        let zip = get(&url, MAX_ZIP, true, &mut |_, _| true).unwrap();
        assert_eq!(zip.status, 200);
        let hash = sha256_hex(&zip.body);
        assert_eq!(hash.len(), 64);
        assert_eq!(String::from_utf8(sha.body).unwrap().split_whitespace().next(), Some(hash.as_str()));
        println!("{name} SHA-256 {hash}");
        archive::tests::verify_contents(&zip.body);
    }

    #[test]
    fn versions_compare() {
        assert!(!is_newer("0.7.0.0", "0.7"));
        assert!(is_newer("0.7.0.1", "0.7"));
        assert!(parse_version("1.+1").is_none());
        for bad in ["1.2", "vv1.2", "v 1.2", "v1.2 ", "v1.2.3.4.5"] {
            assert!(release_version(bad).is_none());
        }
        assert!(is_newer("0.7.1", "0.7.0"));
        assert!(is_newer("v0.10.0", "0.9.9"));
        assert!(!is_newer("0.7.0", "0.7.0"));
        assert!(!is_newer("0.6.9", "0.7.0"));
        assert!(!is_newer("0.8.0-beta", "0.7.0"));
        assert!(parse_version("1").is_none() && parse_version("").is_none());
    }

    #[test]
    fn reads_a_release_answer() {
        let f = Feed { api: String::new(), page: PAGE.into(), downloads: format!("https://github.com/{REPO}/releases/download/") };
        let body = r###"{"tag_name":"v99.0.1","draft":false,"prerelease":false,
            "html_url":"https://github.com/zoranmod/skyleaf/releases/tag/v99.0.1",
            "body":"## What's new\r\n- **Updates**: Skyleaf checks \u010dnevno \ud83d\ude00\r\n\r\n## Download\r\nUnzip it.",
            "assets":[{"name":"Skyleaf-99.0.1-win-x64.zip","browser_download_url":"https://github.com/zoranmod/skyleaf/releases/download/v99.0.1/Skyleaf-99.0.1-win-x64.zip","size":1.5e6},
                      {"name":"Skyleaf-99.0.1-win-x64.zip.sha256","browser_download_url":"https://github.com/zoranmod/skyleaf/releases/download/v99.0.1/Skyleaf-99.0.1-win-x64.zip.sha256"}]}"###;
        let r = from_api(&f, body.as_bytes()).unwrap();
        assert_eq!(r.version, "99.0.1");
        assert_eq!(r.notes, "What's new\n•  Updates: Skyleaf checks čnevno 😀");
        assert!(r.zip_url.ends_with("/v99.0.1/Skyleaf-99.0.1-win-x64.zip"));
        // a file from somewhere else is refused
        let bad = body.replace("download/v99.0.1/Skyleaf-99.0.1-win-x64.zip.sha256", "download/v0.7.0/x.sha256");
        assert!(from_api(&f, bad.as_bytes()).is_err());
        assert!(json::parse("{\"a\":[1,2,{}]} x").is_none());
        assert!(json::parse(&"[".repeat(200)).is_none());
    }

    #[test]
    fn notes_lose_their_marks() {
        assert_eq!(strip_marks("see [the page](https://x) and **this** `code`"), "see the page and this code");
        assert_eq!(strip_marks("[not a link"), "[not a link");
    }

    #[test]
    fn hashes() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn only_known_complete_packages_can_be_installed_or_cleaned() {
        let root = std::env::temp_dir().join(format!("skyleaf-inventory-{}", std::process::id()));
        let stage = root.join(".skyleaf-update/Skyleaf");
        std::fs::create_dir_all(&stage).unwrap();
        for name in PACKAGE.lines() {
            let p = stage.join(name);
            assert!(managed(Path::new(name)));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"test").unwrap();
        }
        validate_package(&stage).unwrap();
        let stray = stage.join("notes.pdf");
        std::fs::write(&stray, b"owner").unwrap();
        assert!(validate_package(&stage).is_err());
        legacy_cleanup(&root);
        assert_eq!(std::fs::read(&stray).unwrap(), b"owner");
        std::fs::remove_file(&stray).unwrap();
        std::fs::remove_file(stage.join("tools/register.ps1")).unwrap();
        assert!(validate_package(&stage).is_err());
        legacy_cleanup(&root);
        assert!(!stage.exists());
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn cleanup_only_reclaims_completed_updates_while_idle() {
        let root = std::env::temp_dir().join(format!("skyleaf-clean-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let user_file = root.join("drawing.skyleaf-old copy.pdf");
        std::fs::write(&user_file, b"keep").unwrap();
        let stage = root.join(STAGE);
        let lock = maintenance(&root, true).unwrap();
        let active = stage.join("update-active");
        let completed = stage.join("update-done");
        std::fs::create_dir_all(&active).unwrap();
        std::fs::create_dir_all(&completed).unwrap();
        std::fs::write(completed.join("complete"), OWNER).unwrap();
        cleanup_in(&root);
        assert!(completed.exists());
        drop(lock);
        cleanup_in(&root);
        assert!(!completed.exists());
        assert!(active.exists());
        assert_eq!(std::fs::read(user_file).unwrap(), b"keep");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn swaps_files_in_and_back() {
        let root = std::env::temp_dir().join(format!("skyleaf-upd-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (app, new) = (root.join("app"), root.join("new"));
        std::fs::create_dir_all(app.join("licenses")).unwrap();
        std::fs::create_dir_all(new.join("licenses")).unwrap();
        std::fs::write(app.join("skyleaf.exe"), "old exe").unwrap();
        std::fs::write(app.join("licenses").join("gpui-LICENSE.txt"), "old a").unwrap();
        std::fs::write(new.join("skyleaf.exe"), "new exe").unwrap();
        std::fs::write(new.join("licenses").join("gpui-LICENSE.txt"), "new a").unwrap();
        std::fs::write(new.join("licenses").join("rust-crates.txt"), "new b").unwrap();
        swap(&new, &app, &root.join("backup")).unwrap();
        assert_eq!(std::fs::read_to_string(app.join("skyleaf.exe")).unwrap(), "new exe");
        assert_eq!(std::fs::read_to_string(app.join("licenses").join("rust-crates.txt")).unwrap(), "new b");
        assert_eq!(std::fs::read_to_string(root.join("backup/skyleaf.exe")).unwrap(), "old exe");
        // a swap that fails half way puts everything back
        std::fs::create_dir_all(new.join("tools")).unwrap();
        std::fs::write(new.join("skyleaf.exe"), "newer exe").unwrap();
        std::fs::write(new.join("tools").join("register.ps1"), "x").unwrap();
        std::fs::write(app.join("tools"), "a file where a folder goes").unwrap();
        std::fs::write(new.join("licenses").join("gpui-LICENSE.txt"), "newer a").unwrap();
        assert!(swap(&new, &app, &root.join("backup2")).is_err());
        assert_eq!(std::fs::read_to_string(app.join("skyleaf.exe")).unwrap(), "new exe");
        assert_eq!(std::fs::read_to_string(app.join("licenses").join("gpui-LICENSE.txt")).unwrap(), "new a");
        let _ = std::fs::remove_dir_all(&root);
    }
}
