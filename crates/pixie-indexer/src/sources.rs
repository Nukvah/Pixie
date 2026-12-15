//! Ways to fill the index besides the NTFS file table: a plain folder walk
//! (any OS) and a generator of made-up names (for benchmarks).

use std::path::Path;

use pixie_index::index::{Attrs, Batch};

/// Key of the walk root. Entries below it are numbered from 1.
pub const WALK_ROOT: u64 = 0;

/// Walks `root` with the standard library, one folder at a time.
/// Unreadable folders are skipped. Symlinks are not followed. Files
/// modified in the last weeks are noted as recent.
pub fn walk(root: &Path, b: &mut Batch) {
    let now = pixie_index::index::now_secs();
    let mut next_key = 1u64;
    let mut stack = vec![(root.to_path_buf(), WALK_ROOT)];
    while let Some((dir, key)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name();
            let name = name.to_string_lossy();
            let k = next_key;
            next_key += 1;
            // On Windows this comes with the folder listing, at no cost.
            let meta = if cfg!(windows) || !ft.is_dir() {
                e.metadata().ok()
            } else {
                None
            };
            let attrs = Attrs {
                dir: ft.is_dir(),
                hidden: name.starts_with('.'),
                system: false,
            };
            #[cfg(windows)]
            let attrs = {
                use std::os::windows::fs::MetadataExt;
                let a = meta.as_ref().map_or(0, |m| m.file_attributes());
                Attrs {
                    hidden: attrs.hidden || a & 0x2 != 0,
                    system: a & 0x4 != 0,
                    ..attrs
                }
            };
            b.push(k, key, &name, attrs);
            if !ft.is_dir() {
                if let Some(m) = meta.and_then(|m| m.modified().ok()) {
                    b.changed_at(pixie_index::index::unix_secs(m), now);
                }
            }
            if ft.is_dir() {
                stack.push((e.path(), k));
            }
        }
    }
}

const WORDS: &[&str] = &[
    "report",
    "invoice",
    "budget",
    "notes",
    "draft",
    "backup",
    "photo",
    "summary",
    "archive",
    "config",
    "module",
    "assets",
    "render",
    "export",
    "starfall",
    "moonforge",
    "mirelle",
    "lumen",
    "cobalt",
    "setup",
    "readme",
    "project",
    "meeting",
    "travel",
    "receipt",
    "scan",
    "screenshot",
    "build",
    "cache",
    "index",
    "main",
    "test",
    "utils",
    "client",
    "server",
    "theme",
    "icon",
    "sprite",
    "level",
    "save",
    "music",
    "video",
    "lesson",
    "chapter",
    "contract",
    "letter",
    "plan",
    "schedule",
    "data",
    "sample",
];
const EXTS: &[&str] = &[
    "txt", "pdf", "png", "jpg", "rs", "dll", "exe", "json", "md", "docx", "xlsx", "mp3", "mp4",
    "zip", "log", "toml", "js", "html", "css", "dat",
];

/// Builds `n` entries in a made-up folder tree, about one folder per ten files,
/// with names in the shapes real drives have (words, numbers, dates, extensions).
pub fn synthetic(n: usize, b: &mut Batch) {
    let mut rng = 0x9e37_79b9_7f4a_7c15u64;
    let mut rand = move |m: usize| {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng % m as u64) as usize
    };
    // Folder keys and depths; real drives are rarely more than ~12 deep.
    let mut dirs: Vec<u64> = vec![WALK_ROOT];
    let mut depth: Vec<usize> = vec![0];
    let mut parent_of: Vec<usize> = vec![0];
    let mut name = String::new();
    for k in 1..=n as u64 {
        let is_dir = rand(10) == 0;
        let mut d = rand(dirs.len());
        let max_depth = 2 + rand(10);
        while depth[d] > max_depth {
            d = parent_of[d];
        }
        let parent = dirs[d];
        name.clear();
        let words = 1 + rand(3);
        for w in 0..words {
            if w > 0 {
                name.push([' ', '_', '-'][rand(3)]);
            }
            let word = WORDS[rand(WORDS.len())];
            if rand(4) == 0 {
                let mut c = word.chars();
                if let Some(f) = c.next() {
                    name.extend(f.to_uppercase());
                    name.push_str(c.as_str());
                }
            } else {
                name.push_str(word);
            }
        }
        match rand(4) {
            0 => name.push_str(&format!("-{}", rand(1000))),
            1 => name.push_str(&format!(" 20{:02}-{:02}", 10 + rand(17), 1 + rand(12))),
            _ => {}
        }
        if !is_dir {
            name.push('.');
            name.push_str(EXTS[rand(EXTS.len())]);
        }
        b.push(
            k,
            parent,
            &name,
            if is_dir { Attrs::DIR } else { Attrs::FILE },
        );
        if is_dir {
            dirs.push(k);
            depth.push(depth[d] + 1);
            parent_of.push(d);
        }
    }
}

/// Memory the process holds now and at most so far, in bytes, if the OS says.
pub fn memory() -> Option<(usize, usize)> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        // SAFETY: a zeroed PROCESS_MEMORY_COUNTERS with its size set is
        // what the call expects.
        unsafe {
            let mut c: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            (GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) != 0)
                .then_some((c.WorkingSetSize, c.PeakWorkingSetSize))
        }
    }
    #[cfg(not(windows))]
    {
        let s = std::fs::read_to_string("/proc/self/status").ok()?;
        let kb = |key: &str| -> Option<usize> {
            let line = s.lines().find(|l| l.starts_with(key))?;
            Some(line.split_whitespace().nth(1)?.parse::<usize>().ok()? * 1024)
        };
        Some((kb("VmRSS:")?, kb("VmHWM:")?))
    }
}
