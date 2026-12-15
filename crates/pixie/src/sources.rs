//! Where the launcher's own results come from: built-in commands, settings
//! pages, installed apps and recently opened files.
//!
//! Files on the drives come from the indexer service (see `files`). When it
//! is not running, a background scan of the home folder stands in for it.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use pixie_core::rank::Frecency;
use pixie_core::{Item, ItemKind};

/// Built-in system commands. Their names are matched like anything else,
/// and the `>` prefix lists only these.
pub fn commands() -> Vec<Item> {
    let c = |name: &str, about: &str| Item::new(name, about, "", ItemKind::Command);
    vec![
        c("Lock", "Lock the screen"),
        c("Sleep", "Put the computer to sleep"),
        c("Restart", "Restart the computer now"),
        c("Shut down", "Turn the computer off now"),
        c("Sign out", "Sign out and close all apps"),
        c("Pixie Settings", "Change the hotkey and start-up"),
        c("Quit Pixie", "Stop Pixie until you start it again"),
    ]
}

/// Settings pages that can be opened directly.
pub fn settings() -> Vec<Item> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let s = |name: &str, uri: &str| Item::new(name, "Settings", uri, ItemKind::Setting);
    vec![
        s("Display", "ms-settings:display"),
        s("Sound", "ms-settings:sound"),
        s("Bluetooth & devices", "ms-settings:bluetooth"),
        s("Wi-Fi", "ms-settings:network-wifi"),
        s("Power & sleep", "ms-settings:powersleep"),
        s("Personalization", "ms-settings:personalization"),
        s("Installed apps", "ms-settings:appsfeatures"),
        s("Default apps", "ms-settings:defaultapps"),
        s("Windows Update", "ms-settings:windowsupdate"),
        s("Repair & recovery", "ms-settings:recovery"),
        s("Date & time", "ms-settings:dateandtime"),
        s("Mouse", "ms-settings:mousetouchpad"),
    ]
}

/// Installed apps: Start Menu shortcuts on Windows, `.desktop` files elsewhere.
pub fn apps() -> Vec<Item> {
    let mut out = Vec::new();
    if cfg!(windows) {
        let roots = [
            std::env::var_os("APPDATA").map(PathBuf::from),
            std::env::var_os("ProgramData").map(PathBuf::from),
        ];
        for root in roots.into_iter().flatten() {
            let dir = root.join(r"Microsoft\Windows\Start Menu\Programs");
            walk_files(&dir, 6, &mut |p| {
                let ext = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(str::to_lowercase);
                if !matches!(ext.as_deref(), Some("lnk" | "url")) {
                    return;
                }
                let Some(name) = p.file_stem().and_then(|s| s.to_str()) else {
                    return;
                };
                let lower = name.to_lowercase();
                if lower.contains("uninstall") || lower.starts_with("readme") {
                    return;
                }
                out.push(Item::new(name, "Start Menu", p, ItemKind::App));
            });
        }
    } else {
        let mut dirs: Vec<PathBuf> = vec![
            "/usr/share/applications".into(),
            "/usr/local/share/applications".into(),
            "/var/lib/flatpak/exports/share/applications".into(),
        ];
        if let Some(d) = dirs::data_dir() {
            dirs.push(d.join("applications"));
        }
        for dir in dirs {
            walk_files(&dir, 3, &mut |p| {
                if p.extension().and_then(|e| e.to_str()) != Some("desktop") {
                    return;
                }
                if let Some(name) = fs::read_to_string(p)
                    .ok()
                    .and_then(|t| desktop_entry_name(&t))
                {
                    out.push(Item::new(name, "Application", p, ItemKind::App));
                }
            });
        }
    }
    // The same app is often installed for the user and for everyone.
    out.sort_by_key(|a| a.name.to_lowercase());
    out.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    out
}

/// The visible name of a `.desktop` application, or `None` when it is hidden.
pub fn desktop_entry_name(text: &str) -> Option<String> {
    let mut in_entry = false;
    let mut name = None;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        match line.split_once('=') {
            Some(("Name", v)) => name = Some(v.trim().to_string()),
            Some(("Type", v)) if v.trim() != "Application" => return None,
            Some(("NoDisplay" | "Hidden", v)) if v.trim() == "true" => return None,
            _ => {}
        }
    }
    name.filter(|n| !n.is_empty())
}

/// Files and folders opened before that still exist, so that an empty
/// query lists them and they rank by use. Skips anything already in `known`.
pub fn recent_files(f: &Frecency, known: &[Item]) -> Vec<Item> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut out = Vec::new();
    for key in f.top_keys(300, now) {
        let p = Path::new(&key);
        if !p.is_absolute() || known.iter().any(|i| i.target == p) {
            continue;
        }
        let (Ok(md), Some(name)) = (fs::metadata(p), p.file_name()) else {
            continue;
        };
        let location = p
            .parent()
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default();
        let kind = if md.is_dir() {
            ItemKind::Folder
        } else {
            ItemKind::File
        };
        out.push(Item::new(name.to_string_lossy(), location, p, kind));
    }
    out
}

/// Folders the home scan never walks. (The indexer keeps them but ranks
/// them low.)
const SKIP: &[&str] = &[
    "node_modules",
    "AppData",
    "$Recycle.Bin",
    "__pycache__",
    "target",
    "Library",
    "snap",
];

/// Scans the home folder on a background thread, sending files and folders
/// in batches. Hidden folders and `SKIP` are left out; the walk stops after
/// `limit` entries so a huge home folder can't eat memory.
pub fn scan_home(tx: Sender<Vec<Item>>, limit: usize) {
    let Some(home) = dirs::home_dir() else { return };
    std::thread::Builder::new()
        .name("pixie-scan".into())
        .spawn(move || {
            let mut batch = Vec::with_capacity(4096);
            let mut seen = 0usize;
            let mut queue = VecDeque::from([home]);
            while let Some(dir) = queue.pop_front() {
                let Ok(entries) = fs::read_dir(&dir) else {
                    continue;
                };
                let location = dir.to_string_lossy().into_owned();
                for e in entries.flatten() {
                    let name = e.file_name().to_string_lossy().into_owned();
                    if name.starts_with('.') || name.starts_with('~') {
                        continue;
                    }
                    let Ok(ft) = e.file_type() else { continue };
                    if ft.is_symlink() {
                        continue;
                    }
                    let path = e.path();
                    let kind = if ft.is_dir() {
                        if SKIP.contains(&name.as_str()) {
                            continue;
                        }
                        queue.push_back(path.clone());
                        ItemKind::Folder
                    } else {
                        ItemKind::File
                    };
                    batch.push(Item::new(name, location.clone(), path, kind));
                    seen += 1;
                    if batch.len() >= 4096 && tx.send(std::mem::take(&mut batch)).is_err() {
                        return;
                    }
                    if seen >= limit {
                        let _ = tx.send(batch);
                        return;
                    }
                }
            }
            let _ = tx.send(batch);
        })
        .expect("failed to start the scan thread");
}

fn walk_files(dir: &Path, depth: usize, f: &mut impl FnMut(&Path)) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() && depth > 0 => walk_files(&p, depth - 1, f),
            Ok(t) if !t.is_dir() => f(&p),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_entries() {
        let shown = "[Desktop Entry]\nType=Application\nName=Moonforge Editor\nExec=moonforge %U\n[Desktop Action new]\nName=New Window\n";
        assert_eq!(
            desktop_entry_name(shown).as_deref(),
            Some("Moonforge Editor")
        );
        assert_eq!(
            desktop_entry_name("[Desktop Entry]\nName=Starfall\nNoDisplay=true\n"),
            None
        );
        assert_eq!(
            desktop_entry_name("[Desktop Entry]\nType=Link\nName=Starfall\n"),
            None
        );
        assert_eq!(desktop_entry_name("Name=Outside\n"), None);
    }
}
