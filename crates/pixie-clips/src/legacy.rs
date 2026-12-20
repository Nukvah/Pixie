//! Reading what the standalone Wisp app left behind, so its users keep their
//! clips and settings when they move to Pixie.
//!
//! Wisp kept everything in `%APPDATA%\Wisp`: `settings.json`, the clip
//! history `wisp.db` with an `images` folder, and clip sets in `Clip sets`.
//! [`plan_import`] lists what to copy into Pixie's clips folder; the folder
//! Wisp used is never changed, so going back to Wisp still works.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::placement::PopupStyle;

/// The settings Wisp saved, as far as Pixie uses them. Unknown or missing
/// fields fall back to Wisp's defaults.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct WispSettings {
    pub popup_style: PopupStyle,
    pub hotkey: String,
    pub start_with_windows: bool,
    pub keep_days: u32,
    pub max_clips: u32,
    pub capture_images: bool,
    pub capture_files: bool,
}

impl Default for WispSettings {
    fn default() -> Self {
        Self {
            popup_style: PopupStyle::default(),
            hotkey: "Alt+V".into(),
            start_with_windows: true,
            keep_days: 30,
            max_clips: 5000,
            capture_images: true,
            capture_files: true,
        }
    }
}

impl WispSettings {
    /// Parses Wisp's `settings.json`; `None` when it isn't JSON at all.
    pub fn parse(text: &str) -> Option<WispSettings> {
        serde_json::from_str(text).ok()
    }
}

/// Wisp's data folder: `%APPDATA%\Wisp` on Windows; `$XDG_CONFIG_HOME/wisp`
/// or `~/.config/wisp` elsewhere, as Wisp had it.
pub fn wisp_dir() -> PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        return PathBuf::from(appdata).join("Wisp");
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(xdg).join("wisp");
    }
    let home = std::env::var_os("HOME").unwrap_or_default();
    PathBuf::from(home).join(".config").join("wisp")
}

/// One file to copy: from Wisp's folder to Pixie's clips folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copy {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// The files to copy from Wisp's folder `wisp` into Pixie's clips folder
/// `clips`, or nothing when there is nothing to import: no Wisp history, or
/// a clips folder that already holds a history (imported before, or Pixie
/// recorded clips itself).
///
/// The database goes to `clips.db` (with its WAL files, in case Wisp was
/// not closed cleanly), and `images` and `Clip sets` keep their names.
pub fn plan_import(wisp: &Path, clips: &Path) -> Vec<Copy> {
    let db = wisp.join("wisp.db");
    if !db.is_file() || clips.join("clips.db").exists() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (from, to) in [
        ("wisp.db", "clips.db"),
        ("wisp.db-wal", "clips.db-wal"),
        ("wisp.db-shm", "clips.db-shm"),
    ] {
        let from = wisp.join(from);
        if from.is_file() {
            out.push(Copy {
                from,
                to: clips.join(to),
            });
        }
    }
    for folder in ["images", "Clip sets"] {
        collect(&wisp.join(folder), &clips.join(folder), &mut out);
    }
    out
}

fn collect(from: &Path, to: &Path, out: &mut Vec<Copy>) {
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let path = e.path();
        let target = to.join(e.file_name());
        if path.is_dir() {
            collect(&path, &target, out);
        } else if path.is_file() {
            out.push(Copy {
                from: path,
                to: target,
            });
        }
    }
}

/// Copies the planned files. The database is copied last, so an import cut
/// short is tried again from the start next time (no `clips.db` yet).
pub fn run_import(plan: &[Copy]) -> std::io::Result<usize> {
    let (db, rest): (Vec<&Copy>, Vec<&Copy>) = plan.iter().partition(|c| {
        c.to.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("clips.db"))
    });
    // The main database file goes very last; its WAL files just before it.
    let mut db = db;
    db.sort_by_key(|c| c.to.extension().is_some_and(|e| e == "db"));
    for c in rest.iter().chain(db.iter()) {
        if let Some(dir) = c.to.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::copy(&c.from, &c.to)?;
    }
    Ok(plan.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pixie-legacy-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn reads_wisp_settings_with_defaults() {
        let s = WispSettings::parse(
            r#"{"popup-style":"drawer","hotkey":"Ctrl+Shift+V","glass-effect":true}"#,
        )
        .unwrap();
        assert_eq!(s.popup_style, PopupStyle::Drawer);
        assert_eq!(s.hotkey, "Ctrl+Shift+V");
        assert_eq!(s.keep_days, 30);
        assert!(s.capture_images);
        assert!(WispSettings::parse("not json").is_none());
        assert_eq!(WispSettings::parse("{}").unwrap(), WispSettings::default());
    }

    #[test]
    fn plans_and_copies_history_images_and_sets() {
        let root = temp("import");
        let (wisp, clips) = (root.join("Wisp"), root.join("pixie").join("clips"));
        std::fs::create_dir_all(wisp.join("images")).unwrap();
        std::fs::create_dir_all(wisp.join("Clip sets").join("Previous clips")).unwrap();
        std::fs::write(wisp.join("wisp.db"), b"db").unwrap();
        std::fs::write(wisp.join("settings.json"), b"{}").unwrap();
        std::fs::write(wisp.join("images").join("1.png"), b"png").unwrap();
        std::fs::write(wisp.join("Clip sets").join("Starfall.wisp"), b"set").unwrap();
        std::fs::write(
            wisp.join("Clip sets").join("Previous clips").join("a.wisp"),
            b"old",
        )
        .unwrap();

        let plan = plan_import(&wisp, &clips);
        assert_eq!(plan.len(), 4);
        assert_eq!(run_import(&plan).unwrap(), 4);
        assert_eq!(std::fs::read(clips.join("clips.db")).unwrap(), b"db");
        assert_eq!(
            std::fs::read(clips.join("images").join("1.png")).unwrap(),
            b"png"
        );
        assert!(clips
            .join("Clip sets")
            .join("Previous clips")
            .join("a.wisp")
            .is_file());
        assert!(wisp.join("wisp.db").is_file(), "Wisp's own files stay");

        // Once imported, never again.
        assert!(plan_import(&wisp, &clips).is_empty());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn nothing_to_import_without_a_wisp_history() {
        let root = temp("none");
        assert!(plan_import(&root.join("Wisp"), &root.join("clips")).is_empty());
        std::fs::remove_dir_all(root).ok();
    }
}
