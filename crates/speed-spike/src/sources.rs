//! Other ways to fill the index, for machines without NTFS:
//! a plain folder walk, and a generator of made-up names.

use std::path::Path;

use crate::index::Builder;

/// Walks `root` with the standard library, one folder at a time.
/// Unreadable folders are skipped. Symlinks are not followed.
pub fn walk(root: &Path, b: &mut Builder) {
    let mut next_key = 1u64;
    let mut stack = vec![(root.to_path_buf(), 0u64)];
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
            b.push(k, key, &name, ft.is_dir());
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
pub fn synthetic(n: usize, b: &mut Builder) {
    let mut rng = 0x9e37_79b9_7f4a_7c15u64;
    let mut rand = move |m: usize| {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        (rng % m as u64) as usize
    };
    // Folder keys and depths; real drives are rarely more than ~12 deep.
    let mut dirs: Vec<u64> = vec![0];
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
        b.push(k, parent, &name, is_dir);
        if is_dir {
            dirs.push(k);
            depth.push(depth[d] + 1);
            parent_of.push(d);
        }
    }
}

/// The most memory the process has held so far, in bytes, if the OS says.
pub fn peak_memory() -> Option<usize> {
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Default)]
        struct Counters {
            cb: u32,
            page_faults: u32,
            peak_working_set: usize,
            working_set: usize,
            other: [usize; 6],
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn K32GetProcessMemoryInfo(p: isize, c: *mut Counters, cb: u32) -> i32;
        }
        let mut c = Counters {
            cb: std::mem::size_of::<Counters>() as u32,
            ..Default::default()
        };
        // SAFETY: `c` is a correctly sized PROCESS_MEMORY_COUNTERS.
        let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
        (ok != 0).then_some(c.peak_working_set)
    }
    #[cfg(not(windows))]
    {
        let s = std::fs::read_to_string("/proc/self/status").ok()?;
        let line = s.lines().find(|l| l.starts_with("VmHWM:"))?;
        let kb: usize = line.split_whitespace().nth(1)?.parse().ok()?;
        Some(kb * 1024)
    }
}
