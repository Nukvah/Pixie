//! Opening, revealing and running results. Every OS call the UI makes goes
//! through here, one function per action, so porting means changing only
//! this file.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use pixie_core::{Item, ItemKind};

#[cfg(windows)]
pub const REVEAL_LABEL: &str = "Reveal in Explorer";
#[cfg(not(windows))]
pub const REVEAL_LABEL: &str = "Show in folder";

/// Ctrl+Enter pastes on Windows, so showing a result in its folder moves to
/// Alt+Enter there.
#[cfg(windows)]
pub const REVEAL_KEY: &str = "Alt Enter";
#[cfg(not(windows))]
pub const REVEAL_KEY: &str = "Ctrl Enter";

/// Set by the "Quit Pixie" command; the window checks it after running a
/// result and leaves the event loop.
static QUIT: AtomicBool = AtomicBool::new(false);

/// True once "Quit Pixie" ran.
pub fn quit_requested() -> bool {
    QUIT.load(Ordering::Relaxed)
}

/// Set by the "Pixie Settings" command; the window opens Settings.
static SETTINGS: AtomicBool = AtomicBool::new(false);

/// True once after "Pixie Settings" ran.
pub fn take_settings_request() -> bool {
    SETTINGS.swap(false, Ordering::Relaxed)
}

/// Set by the "Update Pixie to …" command; the window installs the update.
static UPDATE: AtomicBool = AtomicBool::new(false);

/// True once after "Update Pixie to …" ran.
pub fn take_update_request() -> bool {
    UPDATE.swap(false, Ordering::Relaxed)
}

/// The name of the command that installs a downloaded update.
pub fn update_command(version: &str) -> String {
    format!("Update Pixie to {}", crate::update::short(version))
}

/// What the action panel (Tab) offers for a result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Open,
    /// Paste the file into the app that was in front; the window does it.
    Paste,
    RunAsAdmin,
    OpenWith,
    Reveal,
    Rename,
    CopyPath,
    Trash,
}

impl Act {
    pub fn label(self) -> &'static str {
        match self {
            Act::Open => "Open",
            Act::Paste => "Paste into the app",
            Act::RunAsAdmin => "Run as administrator",
            Act::OpenWith => "Open with…",
            Act::Reveal => REVEAL_LABEL,
            Act::Rename => "Rename",
            Act::CopyPath => "Copy full path",
            Act::Trash => "Move to Recycle Bin",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Act::Open => "Enter",
            Act::RunAsAdmin => "Shift Enter",
            Act::Paste => "Ctrl Enter",
            Act::Reveal => REVEAL_KEY,
            Act::Rename => "F2",
            Act::CopyPath => "Ctrl C",
            Act::OpenWith | Act::Trash => "",
        }
    }
}

pub fn actions_for(item: &Item) -> Vec<Act> {
    match item.kind {
        ItemKind::File => {
            let mut v = vec![Act::Open];
            if cfg!(windows) {
                v.extend([Act::Paste, Act::RunAsAdmin, Act::OpenWith]);
            }
            v.extend([Act::Reveal, Act::Rename, Act::CopyPath, Act::Trash]);
            v
        }
        ItemKind::Folder => {
            let mut v = vec![Act::Open];
            if cfg!(windows) {
                v.push(Act::Paste);
            }
            v.extend([Act::Reveal, Act::Rename, Act::CopyPath, Act::Trash]);
            v
        }
        ItemKind::App => {
            let mut v = vec![Act::Open];
            if cfg!(windows) {
                v.extend([Act::RunAsAdmin, Act::Paste]);
            }
            v.extend([Act::Reveal, Act::CopyPath]);
            v
        }
        ItemKind::Setting | ItemKind::Command => vec![Act::Open],
    }
}

pub fn run(act: Act, item: &Item) -> Result<(), String> {
    match act {
        Act::Open => open(item),
        Act::RunAsAdmin => run_as_admin(&item.target),
        Act::OpenWith => open_with(&item.target),
        Act::Reveal => opener::reveal(&item.target).map_err(|e| e.to_string()),
        Act::CopyPath => copy_text(&item.target.to_string_lossy()),
        Act::Trash => trash::delete(&item.target).map_err(|e| e.to_string()),
        // The window asks for the new name first; see `rename`. Pasting
        // needs the window too.
        Act::Rename | Act::Paste => Ok(()),
    }
}

/// Can this result run elevated? Apps and files can; on Windows only.
pub fn can_run_as_admin(item: &Item) -> bool {
    actions_for(item).contains(&Act::RunAsAdmin)
}

/// Can this result be renamed from the launcher? Files and folders can.
pub fn can_rename(item: &Item) -> bool {
    actions_for(item).contains(&Act::Rename)
}

/// Shift+Enter: open an app or file as administrator, after the system's
/// consent prompt. Cancelling the prompt is not an error worth a message,
/// but the window says it did nothing.
#[cfg(windows)]
pub fn run_as_admin(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_CANCELLED};
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<u16>>();
    let verb = wide("runas".as_ref());
    let file = wide(path.as_os_str());
    // Start in the file's own folder, as Explorer does.
    let dir = path.parent().map(|d| wide(d.as_os_str()));
    // SAFETY: every pointer is to a NUL-terminated UTF-16 buffer that lives
    // until the call returns; the others are null, which the call allows.
    let code = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            dir.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
            SW_SHOWNORMAL,
        )
    } as isize;
    if code > 32 {
        return Ok(());
    }
    // SAFETY: no other call came in between on this thread.
    match unsafe { GetLastError() } {
        ERROR_CANCELLED => Err("Not run: the administrator prompt was cancelled.".into()),
        e => Err(format!(
            "Couldn't run as administrator: {}",
            std::io::Error::from_raw_os_error(e as i32)
        )),
    }
}

#[cfg(not(windows))]
pub fn run_as_admin(_: &Path) -> Result<(), String> {
    Err("Run as administrator is only available on Windows".into())
}

/// The characters a file name may not hold, besides control characters.
#[cfg(windows)]
const NOT_IN_NAMES: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
#[cfg(not(windows))]
const NOT_IN_NAMES: &[char] = &['/'];

/// Checks a new name for `path` and returns where the file will be.
pub fn rename_target(path: &Path, new_name: &str) -> Result<PathBuf, String> {
    let name = new_name.trim();
    if name.is_empty() || name == "." || name == ".." {
        return Err("Type a name.".into());
    }
    if let Some(c) = name
        .chars()
        .find(|&c| NOT_IN_NAMES.contains(&c) || c.is_control())
    {
        return Err(format!("A name can't contain {c}"));
    }
    // Windows drops a trailing dot or space without a word, so the file
    // would not get the name that was typed.
    if cfg!(windows) && name.ends_with('.') {
        return Err("On Windows a name can't end with a dot.".into());
    }
    let dir = path.parent().ok_or("This can't be renamed.")?;
    Ok(dir.join(name))
}

/// Renames `path` to `new_name` in the same folder. Changing only the
/// letter case is allowed; taking the name of another file is not.
pub fn rename(path: &Path, new_name: &str) -> Result<PathBuf, String> {
    let to = rename_target(path, new_name)?;
    if to == path {
        return Ok(to);
    }
    let case_only = cfg!(windows)
        && to.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase();
    if !case_only && std::fs::symlink_metadata(&to).is_ok() {
        return Err(format!(
            "There's already something named “{}” here.",
            new_name.trim()
        ));
    }
    std::fs::rename(path, &to).map_err(|e| format!("Couldn't rename: {e}"))?;
    Ok(to)
}

/// Enter on a result: open files, folders, apps and settings with the
/// system's default handler, or run a built-in command.
pub fn open(item: &Item) -> Result<(), String> {
    match item.kind {
        ItemKind::Command => run_command(&item.name),
        #[cfg(not(windows))]
        ItemKind::App => launch_desktop_file(&item.target),
        _ => opener::open(&item.target).map_err(|e| e.to_string()),
    }
}

pub fn copy_text(text: &str) -> Result<(), String> {
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_text(text.to_string()))
        .map_err(|e| e.to_string())
}

pub fn web_search(text: &str) -> Result<(), String> {
    let url = format!("https://duckduckgo.com/?q={}", percent_encode(text));
    opener::open_browser(url).map_err(|e| e.to_string())
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(windows)]
fn open_with(path: &Path) -> Result<(), String> {
    spawn(
        "rundll32.exe",
        &["shell32.dll,OpenAs_RunDLL", &path.to_string_lossy()],
    )
}

#[cfg(not(windows))]
fn open_with(_: &Path) -> Result<(), String> {
    Err("Open with… is only available on Windows for now".into())
}

#[cfg(not(windows))]
fn launch_desktop_file(path: &Path) -> Result<(), String> {
    let p = path.to_string_lossy();
    if spawn("gio", &["launch", &p]).is_ok() {
        return Ok(());
    }
    let id = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    spawn("gtk-launch", &[&id])
}

fn run_command(name: &str) -> Result<(), String> {
    if name == "Quit Pixie" {
        QUIT.store(true, Ordering::Relaxed);
        return Ok(());
    }
    if name == "Pixie Settings" {
        SETTINGS.store(true, Ordering::Relaxed);
        return Ok(());
    }
    if name.starts_with("Update Pixie to ") {
        UPDATE.store(true, Ordering::Relaxed);
        return Ok(());
    }
    #[cfg(windows)]
    let (prog, args): (&str, &[&str]) = match name {
        "Lock" => ("rundll32.exe", &["user32.dll,LockWorkStation"]),
        "Sleep" => ("rundll32.exe", &["powrprof.dll,SetSuspendState", "0,1,0"]),
        "Restart" => ("shutdown.exe", &["/r", "/t", "0"]),
        "Shut down" => ("shutdown.exe", &["/s", "/t", "0"]),
        "Sign out" => ("shutdown.exe", &["/l"]),
        _ => return Err(format!("unknown command {name}")),
    };
    #[cfg(not(windows))]
    let session = std::env::var("XDG_SESSION_ID").unwrap_or_default();
    #[cfg(not(windows))]
    let (prog, args): (&str, &[&str]) = match name {
        "Lock" => ("loginctl", &["lock-session"]),
        "Sleep" => ("systemctl", &["suspend"]),
        "Restart" => ("systemctl", &["reboot"]),
        "Shut down" => ("systemctl", &["poweroff"]),
        "Sign out" => ("loginctl", &["terminate-session", session.as_str()]),
        _ => return Err(format!("unknown command {name}")),
    };
    spawn(prog, args)
}

fn spawn(prog: &str, args: &[&str]) -> Result<(), String> {
    Command::new(prog)
        .args(args)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("{prog}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_queries() {
        assert_eq!(
            percent_encode("moonforge tide tables"),
            "moonforge+tide+tables"
        );
        assert_eq!(percent_encode("a&b=ü"), "a%26b%3D%C3%BC");
    }

    #[test]
    fn renames_in_place() {
        let dir = std::env::temp_dir().join(format!("pixie-rename-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let from = dir.join("Starfall notes.txt");
        std::fs::write(&from, "x").unwrap();
        std::fs::write(dir.join("Moonforge.txt"), "y").unwrap();
        assert!(rename(&from, "Moonforge.txt")
            .unwrap_err()
            .contains("already"));
        assert!(rename(&from, "  ").is_err());
        assert!(rename(&from, "a/b.txt").is_err());
        let to = rename(&from, " Starfall plan.txt ").unwrap();
        assert_eq!(to, dir.join("Starfall plan.txt"));
        assert!(to.exists() && !from.exists());
        // Only the letter case changes.
        if cfg!(windows) {
            let up = rename(&to, "STARFALL plan.txt").unwrap();
            let listed: Vec<String> = std::fs::read_dir(&dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            assert!(
                listed.contains(&"STARFALL plan.txt".to_string()),
                "{listed:?}"
            );
            assert!(up.exists());
            assert!(rename(&up, "plan.").is_err());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn commands_only_open() {
        let c = Item::new("Lock", "Lock the screen", "", ItemKind::Command);
        assert_eq!(actions_for(&c), vec![Act::Open]);
        let f = Item::new(
            "starfall.txt",
            "notes",
            "notes/starfall.txt",
            ItemKind::File,
        );
        assert!(actions_for(&f).contains(&Act::Trash));
    }
}
