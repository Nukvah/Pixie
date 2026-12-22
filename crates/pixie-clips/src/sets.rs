//! Clip sets: named copies of all clips, to switch between (one set of
//! snippets per project, say). Each set is a `.wisp` file in the sets
//! folder (see [`crate::backup`]). Loading a set replaces the current clips;
//! the clips from before are kept first as a "previous clips" snapshot in a
//! subfolder, the newest [`backup::KEEP_SNAPSHOTS`] of them, so a switch can
//! be undone.

use std::path::{Path, PathBuf};

use crate::backup::{self, BackupInfo};
use crate::clip::relative_time;
use crate::store::Store;

/// The sets folder and its "Previous clips" subfolder.
#[derive(Clone, Debug)]
pub struct Sets {
    dir: PathBuf,
}

/// One set (or snapshot) as the sets page lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct SetRow {
    pub name: String,
    /// "12 clips · saved 5 min ago".
    pub detail: String,
    pub path: PathBuf,
    /// The current clips are exactly this set's (same clips, same pins).
    pub active: bool,
}

/// What an action did, to show on the sets page.
pub type Outcome = Result<String, String>;

impl Sets {
    /// `dir` is the sets folder: `Clip sets` in the clips folder.
    pub fn new(dir: PathBuf) -> Sets {
        Sets { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn snapshots_dir(&self) -> PathBuf {
        self.dir.join("Previous clips")
    }

    /// Saved sets and previous-clips snapshots, newest first.
    pub fn rows(&self, store: &Store, now: i64) -> (Vec<SetRow>, Vec<SetRow>) {
        let current = store.fingerprint().ok();
        let rows = |list: Vec<BackupInfo>| -> Vec<SetRow> {
            list.into_iter()
                .map(|b| {
                    let same = current == Some(b.fingerprint);
                    SetRow {
                        detail: format!(
                            "{} · saved {}{}",
                            clips_label(b.clips as usize),
                            saved_ago(b.created_at, now),
                            if same { " · same as now" } else { "" }
                        ),
                        name: b.name,
                        path: b.path,
                        active: same,
                    }
                })
                .collect()
        };
        (
            rows(backup::list(&self.dir)),
            rows(backup::list(&self.snapshots_dir())),
        )
    }

    /// Saves all clips under `name`, replacing a set of the same name.
    pub fn save(&self, store: &Store, name: &str, now: i64) -> Outcome {
        let name = name.trim();
        let Some(stem) = backup::file_stem_for(name) else {
            return Err("Type a name for the set first.".into());
        };
        let path = self.dir.join(format!("{stem}.{}", backup::EXTENSION));
        write(store, &path, name, now)
    }

    /// Replaces a set with the current clips, keeping its name.
    pub fn update(&self, store: &Store, path: &Path, now: i64) -> Outcome {
        let Some(info) = backup::info(path) else {
            return Err(unreadable());
        };
        // Sets from early builds move to the current extension.
        let new = path.with_extension(backup::EXTENSION);
        let done = write(store, &new, &info.name, now)?;
        if new != path {
            let _ = std::fs::remove_file(path);
        }
        Ok(done)
    }

    /// Loads a set (or a snapshot): the current clips are kept as a
    /// snapshot first, then replaced. Nothing changes if either step fails.
    pub fn load(&self, store: &Store, path: &Path, now: i64) -> Outcome {
        let Some(info) = backup::info(path) else {
            return Err(unreadable());
        };
        let current = store.fingerprint().ok();
        if current == Some(info.fingerprint) {
            return Ok(format!("The clips are already “{}”.", info.name));
        }
        // Name the snapshot after the set the clips match, if any.
        let matching = backup::list(&self.dir)
            .into_iter()
            .find(|b| Some(b.fingerprint) == current)
            .map(|b| b.name);
        let snapshot_name = match matching {
            Some(n) => format!("{n}, before loading {}", info.name),
            None => format!("Before loading {}", info.name),
        };
        let snapshot = self
            .snapshots_dir()
            .join(format!("before-{now}.{}", backup::EXTENSION));
        if let Err(e) = store.backup_to(&snapshot, &snapshot_name, now) {
            return Err(format!(
                "Nothing changed: saving the current clips failed ({e})."
            ));
        }
        let result = match store.restore_from(path) {
            Ok(n) => Ok(format!("Loaded {} from “{}”.", clips_label(n), info.name)),
            Err(e) => {
                let _ = std::fs::remove_file(&snapshot);
                Err(format!("Nothing changed: {e}"))
            }
        };
        // Pruned after loading, so loading the oldest snapshot works.
        backup::prune(&self.snapshots_dir(), backup::KEEP_SNAPSHOTS);
        result
    }

    /// Whether a switch can be undone (there is a snapshot).
    pub fn can_undo(&self) -> bool {
        !backup::list(&self.snapshots_dir()).is_empty()
    }

    /// Back to the clips from before the last switch.
    pub fn undo(&self, store: &Store, now: i64) -> Outcome {
        let Some(newest) = backup::list(&self.snapshots_dir()).into_iter().next() else {
            return Err("There is no switch to undo.".into());
        };
        self.load(store, &newest.path, now)
    }

    /// Deletes a set or snapshot file; only files in the sets folders.
    pub fn delete(&self, path: &Path) -> Outcome {
        let parent = path.parent().map(Path::to_path_buf);
        if parent.as_deref() != Some(self.dir.as_path()) && parent != Some(self.snapshots_dir()) {
            return Err("That file is not in the clip sets folder.".into());
        }
        std::fs::remove_file(path)
            .map(|_| "Set deleted.".to_string())
            .map_err(|e| format!("Couldn't delete the set: {e}"))
    }
}

fn write(store: &Store, path: &Path, name: &str, now: i64) -> Outcome {
    store
        .backup_to(path, name, now)
        .map(|n| format!("Saved {} as “{name}”.", clips_label(n)))
        .map_err(|e| format!("Couldn't save the set: {e}"))
}

fn unreadable() -> String {
    "That set can't be read. It may have been moved or damaged.".into()
}

pub fn clips_label(n: usize) -> String {
    if n == 1 {
        "1 clip".into()
    } else {
        format!("{n} clips")
    }
}

/// "just now", "5 min ago", "yesterday", "4 days ago".
fn saved_ago(then: i64, now: i64) -> String {
    match relative_time(then, now).as_str() {
        "now" => "just now".into(),
        "Yesterday" => "yesterday".into(),
        t => format!("{t} ago"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Captured, ClipContent};

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pixie-sets-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn add(store: &Store, text: &str, at: i64) {
        store
            .insert(
                &Captured {
                    content: ClipContent::Text(text.into()),
                    source_app: None,
                },
                at,
            )
            .unwrap();
    }

    fn texts(store: &Store) -> Vec<String> {
        let mut t: Vec<String> = store
            .recent(50)
            .unwrap()
            .into_iter()
            .map(|c| c.text)
            .collect();
        t.sort();
        t
    }

    #[test]
    fn save_load_undo_and_delete() {
        let root = temp("flow");
        let store = Store::open(&root.join("clips")).unwrap();
        let sets = Sets::new(root.join("clips").join("Clip sets"));
        add(&store, "Starfall notes", 10);
        add(&store, "Moonforge plan", 11);

        assert!(sets.save(&store, "  ", 20).is_err());
        assert_eq!(
            sets.save(&store, "Starfall", 20).unwrap(),
            "Saved 2 clips as “Starfall”."
        );
        let (saved, snaps) = sets.rows(&store, 30);
        assert_eq!(saved.len(), 1);
        assert!(saved[0].active, "the clips are the set's");
        assert!(snaps.is_empty());
        assert!(!sets.can_undo());

        // Change the clips, then load the set back.
        add(&store, "Mirelle invoice", 40);
        assert!(!sets.rows(&store, 41).0[0].active);
        let msg = sets.load(&store, &saved[0].path, 50).unwrap();
        assert_eq!(msg, "Loaded 2 clips from “Starfall”.");
        assert_eq!(texts(&store), ["Moonforge plan", "Starfall notes"]);
        assert!(sets.can_undo());
        let (_, snaps) = sets.rows(&store, 51);
        assert_eq!(snaps.len(), 1);
        assert!(snaps[0].name.starts_with("Before loading Starfall"));

        // Loading it again changes nothing.
        assert!(sets
            .load(&store, &saved[0].path, 52)
            .unwrap()
            .starts_with("The clips are already"));

        // Undo brings the three clips back.
        sets.undo(&store, 60).unwrap();
        assert_eq!(texts(&store).len(), 3);

        // Update replaces the set's clips.
        sets.update(&store, &saved[0].path, 70).unwrap();
        assert!(sets.rows(&store, 71).0[0].active);
        assert!(sets.rows(&store, 71).0[0].detail.starts_with("3 clips"));

        // Only files in the sets folders can be deleted.
        let outside = root.join("other.wisp");
        std::fs::write(&outside, b"x").unwrap();
        assert!(sets.delete(&outside).is_err());
        assert!(outside.exists());
        sets.delete(&saved[0].path).unwrap();
        assert!(sets.rows(&store, 80).0.is_empty());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn labels() {
        assert_eq!(clips_label(1), "1 clip");
        assert_eq!(clips_label(0), "0 clips");
        assert_eq!(saved_ago(100, 100), "just now");
        assert_eq!(saved_ago(0, 100_000), "yesterday");
        assert_eq!(saved_ago(0, 600), "10 min ago");
    }
}
