//! The in-memory layout from the design doc: one entry per file or folder,
//! struct-of-arrays, all names in one arena, no full paths stored.

use std::collections::HashMap;

pub const NONE: u32 = u32::MAX;
pub const SEP: char = std::path::MAIN_SEPARATOR;

/// Collects raw records (from the MFT, a folder walk or the generator),
/// keyed by whatever id the source uses, and links parents at the end.
#[derive(Default)]
pub struct Builder {
    keys: Vec<u64>,
    parent_keys: Vec<u64>,
    names: String,
    name_off: Vec<u32>,
    name_len: Vec<u16>,
    is_dir: Vec<bool>,
}

impl Builder {
    pub fn with_capacity(n: usize) -> Self {
        Builder {
            keys: Vec::with_capacity(n),
            parent_keys: Vec::with_capacity(n),
            names: String::with_capacity(n * 20),
            name_off: Vec::with_capacity(n),
            name_len: Vec::with_capacity(n),
            is_dir: Vec::with_capacity(n),
        }
    }

    pub fn push(&mut self, key: u64, parent_key: u64, name: &str, is_dir: bool) {
        self.keys.push(key);
        self.parent_keys.push(parent_key);
        self.name_off.push(self.names.len() as u32);
        self.name_len.push(name.len().min(u16::MAX as usize) as u16);
        self.names.push_str(name);
        self.is_dir.push(is_dir);
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Links parents, folds names to lower case, and builds the character
    /// masks and the folded folder paths used for matching.
    pub fn finish(self) -> Index {
        let n = self.keys.len();
        let mut by_key: HashMap<u64, u32> = HashMap::with_capacity(n);
        for (i, k) in self.keys.iter().enumerate() {
            by_key.insert(*k, i as u32);
        }
        let parent: Vec<u32> = self
            .parent_keys
            .iter()
            .enumerate()
            .map(|(i, pk)| match by_key.get(pk) {
                Some(&p) if p as usize != i => p,
                _ => NONE,
            })
            .collect();
        drop(by_key);

        let mut folded = String::with_capacity(self.names.len());
        let mut fold_off = Vec::with_capacity(n);
        let mut fold_len = Vec::with_capacity(n);
        let mut mask = Vec::with_capacity(n);
        for i in 0..n {
            let s = self.name_off[i] as usize;
            let name = &self.names[s..s + self.name_len[i] as usize];
            fold_off.push(folded.len() as u32);
            let before = folded.len();
            for c in name.chars() {
                folded.extend(c.to_lowercase());
            }
            let f = &folded[before..];
            fold_len.push(f.len().min(u16::MAX as usize) as u16);
            mask.push(char_mask(f.as_bytes()));
        }

        let mut idx = Index {
            parent,
            name_off: self.name_off,
            name_len: self.name_len,
            is_dir: self.is_dir,
            names: self.names,
            fold_off,
            fold_len,
            folded,
            mask,
            parent_mask: vec![0; n],
            dir_slot: vec![NONE; n],
            dir_path_off: Vec::new(),
            dir_path_len: Vec::new(),
            dir_paths: String::new(),
        };
        idx.build_dir_paths();
        idx
    }
}

pub struct Index {
    pub parent: Vec<u32>,
    name_off: Vec<u32>,
    name_len: Vec<u16>,
    pub is_dir: Vec<bool>,
    names: String,
    fold_off: Vec<u32>,
    fold_len: Vec<u16>,
    folded: String,
    /// Which characters the folded name contains.
    pub mask: Vec<u64>,
    /// Which characters the folded path of the entry's folder contains.
    pub parent_mask: Vec<u64>,
    /// For folders: slot in `dir_path_*`. NONE for files.
    dir_slot: Vec<u32>,
    dir_path_off: Vec<u32>,
    dir_path_len: Vec<u32>,
    /// Folded full path of every folder, without a trailing separator.
    dir_paths: String,
}

impl Index {
    pub fn len(&self) -> usize {
        self.parent.len()
    }

    pub fn name(&self, i: u32) -> &str {
        let s = self.name_off[i as usize] as usize;
        &self.names[s..s + self.name_len[i as usize] as usize]
    }

    pub fn folded_name(&self, i: u32) -> &[u8] {
        let s = self.fold_off[i as usize] as usize;
        &self.folded.as_bytes()[s..s + self.fold_len[i as usize] as usize]
    }

    /// Folded path of the folder that holds entry `i` (empty at the root).
    pub fn folded_parent_path(&self, i: u32) -> &[u8] {
        let p = self.parent[i as usize];
        if p == NONE {
            return b"";
        }
        let slot = self.dir_slot[p as usize];
        if slot == NONE {
            return b"";
        }
        let s = self.dir_path_off[slot as usize] as usize;
        &self.dir_paths.as_bytes()[s..s + self.dir_path_len[slot as usize] as usize]
    }

    /// The full path with original letter case, rebuilt by walking parents.
    pub fn display_path(&self, i: u32, root: &str) -> String {
        let mut parts = vec![self.name(i)];
        let mut p = self.parent[i as usize];
        let mut guard = 0;
        while p != NONE && guard < 512 {
            parts.push(self.name(p));
            p = self.parent[p as usize];
            guard += 1;
        }
        parts.reverse();
        let mut out = root.to_string();
        for (k, part) in parts.iter().enumerate() {
            if k > 0 {
                out.push(SEP);
            }
            out.push_str(part);
        }
        out
    }

    /// Bytes held by the index arrays and arenas.
    pub fn heap_bytes(&self) -> usize {
        let n = self.len();
        n * (4 + 4 + 2 + 1 + 4 + 2 + 8 + 8 + 4)
            + self.names.len()
            + self.folded.len()
            + self.dir_path_off.len() * 8
            + self.dir_paths.len()
    }

    pub fn dir_count(&self) -> usize {
        self.dir_path_off.len()
    }

    fn build_dir_paths(&mut self) {
        let n = self.len();
        // Folder paths need their parent's path first: visit folders so that
        // every parent comes before its children.
        let mut order: Vec<u32> = Vec::new();
        let mut state = vec![0u8; n]; // 0 new, 1 on stack, 2 done
        for start in 0..n as u32 {
            if !self.is_dir[start as usize] || state[start as usize] != 0 {
                continue;
            }
            let mut chain = Vec::new();
            let mut cur = start;
            while cur != NONE && state[cur as usize] == 0 && chain.len() < 512 {
                state[cur as usize] = 1;
                chain.push(cur);
                cur = self.parent[cur as usize];
            }
            for &c in chain.iter().rev() {
                state[c as usize] = 2;
                order.push(c);
            }
        }

        let mut dir_mask = vec![0u64; n];
        for &d in &order {
            let p = self.parent[d as usize];
            let mut path = Vec::new();
            let mut pm = 0;
            if p != NONE && self.dir_slot[p as usize] != NONE {
                let slot = self.dir_slot[p as usize] as usize;
                let s = self.dir_path_off[slot] as usize;
                path.extend_from_slice(
                    &self.dir_paths.as_bytes()[s..s + self.dir_path_len[slot] as usize],
                );
                path.push(SEP as u8);
                pm = dir_mask[p as usize];
            }
            path.extend_from_slice(self.folded_name(d));
            dir_mask[d as usize] = pm | self.mask[d as usize] | char_mask(&[SEP as u8]);
            self.dir_slot[d as usize] = self.dir_path_off.len() as u32;
            self.dir_path_off.push(self.dir_paths.len() as u32);
            self.dir_path_len.push(path.len() as u32);
            // Built only from valid UTF-8 pieces joined by an ASCII separator.
            self.dir_paths
                .push_str(std::str::from_utf8(&path).unwrap_or(""));
        }
        for i in 0..n {
            let p = self.parent[i];
            if p != NONE {
                self.parent_mask[i] = dir_mask[p as usize];
            }
        }
    }
}

/// One bit per character class: a–z, 0–9, a few symbols, anything else.
pub fn char_mask(bytes: &[u8]) -> u64 {
    let mut m = 0u64;
    for &b in bytes {
        m |= 1 << bit(b);
    }
    m
}

fn bit(b: u8) -> u32 {
    match b {
        b'a'..=b'z' => (b - b'a') as u32,
        b'0'..=b'9' => 26 + (b - b'0') as u32,
        b'.' => 36,
        b'_' => 37,
        b'-' => 38,
        b' ' => 39,
        b'\\' | b'/' => 40,
        128.. => 41,
        _ => 42,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_parents_and_builds_paths() {
        let mut b = Builder::default();
        b.push(10, 1, "Starfall", true);
        b.push(11, 10, "Notes", true);
        b.push(12, 11, "Moonforge Report.PDF", false);
        let idx = b.finish();
        assert_eq!(idx.parent, vec![NONE, 0, 1]);
        let want = format!("starfall{SEP}notes");
        assert_eq!(idx.folded_parent_path(2), want.as_bytes());
        assert_eq!(idx.folded_name(2), b"moonforge report.pdf");
        assert_eq!(
            idx.display_path(2, ""),
            format!("Starfall{SEP}Notes{SEP}Moonforge Report.PDF")
        );
        assert_eq!(idx.parent_mask[2] & char_mask(b"n"), char_mask(b"n"));
        assert_eq!(idx.dir_count(), 2);
    }
}
