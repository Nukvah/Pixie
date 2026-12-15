//! Opening, revealing and running results. Every OS call the UI makes goes
//! through here, one function per action, so porting means changing only
//! this file.

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use pixie_core::{Item, ItemKind};

#[cfg(windows)]
pub const REVEAL_LABEL: &str = "Reveal in Explorer";
#[cfg(not(windows))]
pub const REVEAL_LABEL: &str = "Show in folder";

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

/// What the action panel (Tab) offers for a result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Open,
    OpenWith,
    Reveal,
    CopyPath,
    Trash,
}

impl Act {
    pub fn label(self) -> &'static str {
        match self {
            Act::Open => "Open",
            Act::OpenWith => "Open with…",
            Act::Reveal => REVEAL_LABEL,
            Act::CopyPath => "Copy full path",
            Act::Trash => "Move to Recycle Bin",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Act::Open => "Enter",
            Act::Reveal => "Ctrl Enter",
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
                v.push(Act::OpenWith);
            }
            v.extend([Act::Reveal, Act::CopyPath, Act::Trash]);
            v
        }
        ItemKind::Folder => vec![Act::Open, Act::Reveal, Act::CopyPath, Act::Trash],
        ItemKind::App => vec![Act::Open, Act::Reveal, Act::CopyPath],
        ItemKind::Setting | ItemKind::Command => vec![Act::Open],
    }
}

pub fn run(act: Act, item: &Item) -> Result<(), String> {
    match act {
        Act::Open => open(item),
        Act::OpenWith => open_with(&item.target),
        Act::Reveal => opener::reveal(&item.target).map_err(|e| e.to_string()),
        Act::CopyPath => copy_text(&item.target.to_string_lossy()),
        Act::Trash => trash::delete(&item.target).map_err(|e| e.to_string()),
    }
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
