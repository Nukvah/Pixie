//! The in-memory layout from the design doc: one entry per file or folder,
//! struct-of-arrays, all names in one arena, no full paths stored.
//!
//! Per entry: parent (4 bytes), name offset (4), name length (2), flags (2)
//! and a 64-bit character mask (8), plus the name itself in UTF-8. A folded
//! (lower-case, accent-free) copy is stored only for the few names where
//! folding changes more than ASCII case; everything else is matched
//! case-insensitively on the original bytes. That copy was most of M0's
//! memory overshoot.
//!
//! Entries are never renumbered while the index is in use, except by
//! [`Index::compact`]: a deleted entry is only marked, so ids held by a
//! running search stay valid.
//!
//! When each entry last changed is kept only for entries that changed in the
//! last [`RECENT_DAYS`] days, in a small side table: the search uses it to
//! put recently changed files first, and older times would never matter.

use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, Mutex};

use crate::fold::{char_mask, fold_char, needs_folded_copy};

mod snapshot;
pub use snapshot::{read_volume, Stamp};

pub type EntryId = u32;
pub const NONE: EntryId = u32::MAX;
pub const SEP: char = std::path::MAIN_SEPARATOR;

/// Bits of an entry's flags.
pub mod flag {
    pub const DIR: u16 = 1;
    pub const HIDDEN: u16 = 2;
    pub const SYSTEM: u16 = 4;
    /// A folder whose own name is on the default exclusion list
    /// (`node_modules`, `.git`, temp folders…). Its contents rank low.
    pub const EXCLUDED: u16 = 8;
    /// A folded copy of the name follows the name in the arena.
    pub const FOLDED: u16 = 16;
    pub const DELETED: u16 = 32;
    pub const ROOT: u16 = 64;
    pub const VOLUME_SHIFT: u16 = 12;
}

/// Folder names whose contents are kept but ranked low. Folded.
/// (`target` is Rust's build output.)
pub const DEFAULT_EXCLUDED: &[&str] = &[
    "node_modules",
    ".git",
    "$recycle.bin",
    "winsxs",
    "temp",
    "tmp",
    "cache",
    "cache2",
    "code cache",
    "gpucache",
    "__pycache__",
    ".cache",
    "system volume information",
    "target",
];

/// File attributes the index keeps, as the sources report them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attrs {
    pub dir: bool,
    pub hidden: bool,
    pub system: bool,
}

impl Attrs {
    pub const FILE: Attrs = Attrs {
        dir: false,
        hidden: false,
        system: false,
    };
    pub const DIR: Attrs = Attrs {
        dir: true,
        hidden: false,
        system: false,
    };

    /// From Windows `FILE_ATTRIBUTE_*` bits.
    pub fn from_windows(a: u32) -> Attrs {
        Attrs {
            dir: a & 0x10 != 0,
            hidden: a & 0x2 != 0,
            system: a & 0x4 != 0,
        }
    }
}

/// How far back change times are remembered.
pub const RECENT_DAYS: u32 = 30;

/// Seconds since 1970, cut to fit a `u32` (good until 2106).
pub fn unix_secs(t: std::time::SystemTime) -> u32 {
    t.duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs().min(u32::MAX as u64) as u32)
        .unwrap_or(0)
}

pub fn now_secs() -> u32 {
    unix_secs(std::time::SystemTime::now())
}

/// Entry ids are small, dense numbers: a multiply spreads them well enough
/// and costs far less than the default hasher in the search's inner loop.
#[derive(Default)]
pub struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 << 8 | b as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }
    fn write_u32(&mut self, i: u32) {
        self.0 = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

type ChangedAt = HashMap<EntryId, u32, BuildHasherDefault<IdHasher>>;

/// Records collected outside the index lock, then added in one go by
/// [`Index::load`]. Compact on purpose: a whole drive passes through it.
#[derive(Default)]
pub struct Batch {
    keys: Vec<u64>,
    parents: Vec<u64>,
    attrs: Vec<Attrs>,
    name_end: Vec<u32>,
    names: String,
    /// (position in the batch, when it last changed), recent ones only.
    changed: Vec<(u32, u32)>,
}

impl Batch {
    pub fn push(&mut self, key: u64, parent_key: u64, name: &str, attrs: Attrs) {
        self.keys.push(key);
        self.parents.push(parent_key);
        self.attrs.push(attrs);
        self.names.push_str(name);
        self.name_end.push(self.names.len() as u32);
    }

    /// When the record pushed last changed (seconds since 1970). Times
    /// older than [`RECENT_DAYS`] before `now` are not kept.
    pub fn changed_at(&mut self, secs: u32, now: u32) {
        if !self.keys.is_empty() && secs >= now.saturating_sub(RECENT_DAYS * 86_400) {
            self.changed.push((self.keys.len() as u32 - 1, secs));
        }
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
}

struct Volume {
    name: String,
    root: EntryId,
    root_key: u64,
    /// Source key (MFT record number, or a walk counter) to entry.
    by_key: Vec<EntryId>,
}

/// How many recent changes are remembered for incremental searches.
const CHANGE_LOG: usize = 100_000;

pub struct Index {
    parent: Vec<EntryId>,
    name_off: Vec<u32>,
    name_len: Vec<u16>,
    flags: Vec<u16>,
    mask: Vec<u64>,
    arena: Vec<u8>,
    /// Arena bytes no live entry points to any more.
    garbage: usize,
    deleted: usize,
    volumes: Vec<Volume>,
    generation: u64,
    /// Entries changed at each generation, oldest first.
    changes: VecDeque<(u64, EntryId)>,
    /// Changes older than this generation are no longer listed.
    changes_from: u64,
    /// Folders ordered so every parent comes before its children; built
    /// when the folder-path search first needs it after a change.
    dir_order: Mutex<Option<Arc<DirOrder>>>,
    /// When recently changed entries last changed, in seconds since 1970.
    changed_at: ChangedAt,
}

/// Live folders grouped by depth, so a pass over them can handle each
/// depth in parallel once the one above is done.
pub struct DirOrder {
    /// Folders, shallowest first.
    pub order: Vec<EntryId>,
    /// `order[levels[d]..levels[d + 1]]` are the folders at depth `d`.
    pub levels: Vec<usize>,
    /// Position in `order` of every entry that is a folder, else `NONE`.
    pub pos: Vec<u32>,
}

impl Default for Index {
    fn default() -> Self {
        Index {
            parent: Vec::new(),
            name_off: Vec::new(),
            name_len: Vec::new(),
            flags: Vec::new(),
            mask: Vec::new(),
            arena: Vec::new(),
            garbage: 0,
            deleted: 0,
            volumes: Vec::new(),
            generation: 1,
            changes: VecDeque::new(),
            changes_from: 1,
            dir_order: Mutex::new(None),
            changed_at: ChangedAt::default(),
        }
    }
}

/// Grows a vector by about 1/8 instead of doubling, so a full index does
/// not carry up to twice its size in spare capacity after a few edits.
fn grow<T>(v: &mut Vec<T>, more: usize) {
    if v.capacity() - v.len() < more {
        v.reserve_exact(more.max(v.capacity() / 8 + 1024));
    }
}

fn record_no(key: u64) -> usize {
    // The low 48 bits of an NTFS file reference are the record number;
    // the high 16 bits are a reuse counter.
    (key & 0x0000_FFFF_FFFF_FFFF) as usize
}

/// Keys this large are not record numbers; refuse them rather than
/// allocate a giant table.
const MAX_KEY: usize = 1 << 31;

impl Index {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a volume (a drive, or the root of a folder walk) and returns its
    /// id. `name` is shown as the start of every path on it, e.g. `C:`.
    pub fn add_volume(&mut self, name: &str, root_key: u64) -> u8 {
        let id = self.volumes.len() as u8;
        assert!(id < 16, "at most 16 volumes");
        let root = self.push_entry(NONE, name, Attrs::DIR, id);
        self.flags[root as usize] |= flag::ROOT;
        self.volumes.push(Volume {
            name: name.to_string(),
            root,
            root_key,
            by_key: Vec::new(),
        });
        self.bump(root);
        id
    }

    pub fn volume_names(&self) -> Vec<String> {
        self.volumes.iter().map(|v| v.name.clone()).collect()
    }

    /// Slots, including deleted entries. Ids run from 0 to `slots() - 1`.
    pub fn slots(&self) -> usize {
        self.parent.len()
    }

    /// Live files and folders, volume roots included.
    pub fn len(&self) -> usize {
        self.parent.len() - self.deleted
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Changes whenever entry ids may have been renumbered or a volume
    /// reloaded; anything holding ids from an older epoch must drop them.
    pub fn epoch(&self) -> u64 {
        self.changes_from
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Entries changed (added, renamed, moved or deleted) after generation
    /// `gen`, or `None` when that is too long ago to say.
    pub fn changed_since(&self, gen: u64) -> Option<Vec<EntryId>> {
        if gen < self.changes_from {
            return None;
        }
        let start = self.changes.partition_point(|&(g, _)| g <= gen);
        Some(self.changes.range(start..).map(|&(_, i)| i).collect())
    }

    fn bump(&mut self, id: EntryId) {
        self.generation += 1;
        if self.changes.len() >= CHANGE_LOG {
            let (g, _) = self.changes.pop_front().unwrap_or((0, 0));
            self.changes_from = g + 1;
        }
        self.changes.push_back((self.generation, id));
    }

    fn dirs_changed(&mut self) {
        *self.dir_order.get_mut().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn flags(&self, i: EntryId) -> u16 {
        self.flags[i as usize]
    }

    pub fn is_dir(&self, i: EntryId) -> bool {
        self.flags[i as usize] & flag::DIR != 0
    }

    pub fn is_deleted(&self, i: EntryId) -> bool {
        self.flags[i as usize] & flag::DELETED != 0
    }

    pub fn parent(&self, i: EntryId) -> EntryId {
        self.parent[i as usize]
    }

    pub fn mask(&self, i: EntryId) -> u64 {
        self.mask[i as usize]
    }

    pub fn name(&self, i: EntryId) -> &str {
        let s = self.name_off[i as usize] as usize;
        let bytes = &self.arena[s..s + self.name_len[i as usize] as usize];
        // Only whole `&str`s are ever written to the arena.
        std::str::from_utf8(bytes).unwrap_or("")
    }

    /// The name for matching, and whether it is already folded. When it is
    /// not, it must be compared ASCII-case-insensitively.
    pub fn match_name(&self, i: EntryId) -> (&[u8], bool) {
        let s = self.name_off[i as usize] as usize;
        let n = self.name_len[i as usize] as usize;
        if self.flags[i as usize] & flag::FOLDED == 0 {
            return (&self.arena[s..s + n], false);
        }
        let f = s + n;
        let len = u16::from_le_bytes([self.arena[f], self.arena[f + 1]]) as usize;
        (&self.arena[f + 2..f + 2 + len], true)
    }

    /// The full path with original letter case, rebuilt by walking parents.
    pub fn path(&self, i: EntryId) -> String {
        let mut parts = vec![self.name(i)];
        let mut p = self.parent[i as usize];
        while p != NONE && parts.len() < 512 {
            parts.push(self.name(p));
            p = self.parent[p as usize];
        }
        parts.reverse();
        let mut out = String::new();
        for (k, part) in parts.iter().enumerate() {
            if k > 0 {
                out.push(SEP);
            }
            out.push_str(part);
        }
        if parts.len() == 1 && self.flags[i as usize] & flag::ROOT != 0 {
            out.push(SEP);
        }
        out
    }

    /// Path of the folder holding `i` (`C:\` style for top-level entries).
    pub fn parent_path(&self, i: EntryId) -> String {
        match self.parent[i as usize] {
            NONE => String::new(),
            p => self.path(p),
        }
    }

    /// Bytes held by the arrays and the arena, counting spare capacity.
    pub fn heap_bytes(&self) -> usize {
        self.parent.capacity() * 4
            + self.name_off.capacity() * 4
            + self.name_len.capacity() * 2
            + self.flags.capacity() * 2
            + self.mask.capacity() * 8
            + self.arena.capacity()
            + self
                .volumes
                .iter()
                .map(|v| v.by_key.capacity() * 4)
                .sum::<usize>()
            + self.changes.capacity() * 16
            // Key, value and one control byte per bucket.
            + self.changed_at.capacity() * 9
    }

    /// When `i` last changed (seconds since 1970), if within the last
    /// [`RECENT_DAYS`] days as far as the index knows.
    pub fn changed_at(&self, i: EntryId) -> Option<u32> {
        if self.changed_at.is_empty() {
            return None;
        }
        self.changed_at.get(&i).copied()
    }

    /// Entries with a known recent change time.
    pub fn recent_count(&self) -> usize {
        self.changed_at.len()
    }

    /// Notes that the entry with `key` changed at `secs`, and so did the
    /// folder it is in (a folder you work in is a folder you look for).
    /// Older times than the one already known are ignored.
    pub fn touch(&mut self, vol: u8, key: u64, secs: u32) {
        let id = self.lookup(vol, key);
        if id == NONE || self.is_deleted(id) {
            return;
        }
        self.touch_id(id, secs);
        let p = self.parent[id as usize];
        if p != NONE && self.flags[p as usize] & flag::ROOT == 0 {
            self.touch_id(p, secs);
        }
    }

    fn touch_id(&mut self, id: EntryId, secs: u32) {
        let t = self.changed_at.entry(id).or_insert(secs);
        *t = (*t).max(secs);
    }

    /// Forgets change times older than [`RECENT_DAYS`] before `now`.
    pub fn forget_old_changes(&mut self, now: u32) {
        let cutoff = now.saturating_sub(RECENT_DAYS * 86_400);
        self.changed_at.retain(|_, t| *t >= cutoff);
        self.changed_at.shrink_to_fit();
    }

    fn write_name(&mut self, name: &str) -> (u32, u16, u16, u64) {
        // NTFS names are at most 255 UTF-16 units, so this never cuts one;
        // other sources are cut on a character boundary.
        let mut end = name.len().min(u16::MAX as usize / 4);
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        let name = &name[..end];
        let off = self.arena.len() as u32;
        let folded_copy = needs_folded_copy(name);
        let mut extra = 0;
        let mut folded = String::new();
        if folded_copy {
            folded.extend(name.chars().map(fold_char));
            extra = 2 + folded.len();
        }
        grow(&mut self.arena, name.len() + extra);
        self.arena.extend_from_slice(name.as_bytes());
        let mut flags = 0;
        let mask = if folded_copy {
            self.arena
                .extend_from_slice(&(folded.len() as u16).to_le_bytes());
            self.arena.extend_from_slice(folded.as_bytes());
            flags |= flag::FOLDED;
            char_mask(folded.as_bytes())
        } else {
            char_mask(name.as_bytes())
        };
        if is_excluded_name(if folded_copy { &folded } else { name }) {
            flags |= flag::EXCLUDED;
        }
        (off, name.len() as u16, flags, mask)
    }

    fn name_bytes_used(&self, i: usize) -> usize {
        let n = self.name_len[i] as usize;
        if self.flags[i] & flag::FOLDED == 0 {
            return n;
        }
        let f = self.name_off[i] as usize + n;
        n + 2 + u16::from_le_bytes([self.arena[f], self.arena[f + 1]]) as usize
    }

    fn push_entry(&mut self, parent: EntryId, name: &str, attrs: Attrs, vol: u8) -> EntryId {
        let (off, len, name_flags, mask) = self.write_name(name);
        let id = self.parent.len() as EntryId;
        for v in [&mut self.parent, &mut self.name_off] {
            grow(v, 1);
        }
        grow(&mut self.name_len, 1);
        grow(&mut self.flags, 1);
        grow(&mut self.mask, 1);
        self.parent.push(parent);
        self.name_off.push(off);
        self.name_len.push(len);
        self.flags
            .push(attr_flags(attrs, vol) | name_flags_for(attrs, name_flags));
        self.mask.push(mask);
        id
    }

    fn volume_of(&self, i: EntryId) -> u8 {
        (self.flags[i as usize] >> flag::VOLUME_SHIFT) as u8
    }

    fn lookup(&self, vol: u8, key: u64) -> EntryId {
        let v = &self.volumes[vol as usize];
        if record_no(key) == record_no(v.root_key) {
            return v.root;
        }
        v.by_key.get(record_no(key)).copied().unwrap_or(NONE)
    }

    fn set_key(&mut self, vol: u8, key: u64, id: EntryId) {
        let r = record_no(key);
        if r >= MAX_KEY {
            return;
        }
        let t = &mut self.volumes[vol as usize].by_key;
        if t.len() <= r {
            let more = r + 1 - t.len();
            grow(t, more);
            t.resize(r + 1, NONE);
        }
        t[r] = id;
    }

    /// Adds a whole volume's worth of records at once (the first read of a
    /// drive). Parents may come before or after their children.
    pub fn load(&mut self, vol: u8, batch: Batch) {
        let n = batch.len();
        let first = self.parent.len();
        self.parent.reserve_exact(n);
        self.name_off.reserve_exact(n);
        self.name_len.reserve_exact(n);
        self.flags.reserve_exact(n);
        self.mask.reserve_exact(n);
        self.arena
            .reserve_exact(batch.names.len() + batch.names.len() / 16);
        let max_key = batch
            .keys
            .iter()
            .map(|&k| record_no(k))
            .filter(|&r| r < MAX_KEY)
            .max()
            .unwrap_or(0);
        {
            let t = &mut self.volumes[vol as usize].by_key;
            if t.len() <= max_key {
                t.reserve_exact(max_key + 1 - t.len());
                t.resize(max_key + 1, NONE);
            }
        }
        let root_key = self.volumes[vol as usize].root_key;
        let mut start = 0usize;
        let mut kept = Vec::with_capacity(n);
        // Batch position to entry, for the change times below.
        let mut entry_of = vec![NONE; if batch.changed.is_empty() { 0 } else { n }];
        for k in 0..n {
            let end = batch.name_end[k] as usize;
            let name = &batch.names[start..end];
            start = end;
            let key = batch.keys[k];
            if record_no(key) == record_no(root_key) || record_no(key) >= MAX_KEY {
                continue;
            }
            // Parents are linked below, once every key is known.
            let id = self.push_entry(NONE, name, batch.attrs[k], vol);
            self.set_key(vol, key, id);
            if let Some(e) = entry_of.get_mut(k) {
                *e = id;
            }
            kept.push(k);
        }
        for (j, &k) in kept.iter().enumerate() {
            let id = first + j;
            let p = self.lookup(vol, batch.parents[k]);
            self.parent[id] = if p == NONE || p as usize == id {
                self.volumes[vol as usize].root
            } else {
                p
            };
        }
        self.break_cycles(first);
        for &(k, secs) in &batch.changed {
            let id = entry_of[k as usize];
            if id != NONE {
                self.touch_id(id, secs);
            }
        }
        self.generation += 1;
        self.changes.clear();
        self.changes_from = self.generation;
        self.dirs_changed();
    }

    /// A corrupt or racing source can link folders into a loop; such a loop
    /// would make path walks spin. Re-root any entry whose chain does not
    /// reach a root within 512 steps.
    fn break_cycles(&mut self, from: usize) {
        for i in from..self.parent.len() {
            let mut p = self.parent[i];
            let mut steps = 0;
            while p != NONE && steps < 512 {
                p = self.parent[p as usize];
                steps += 1;
            }
            if p != NONE {
                let vol = self.volume_of(i as EntryId);
                self.parent[i] = self.volumes[vol as usize].root;
            }
        }
    }

    /// Adds or updates one entry, as a live change event reports it.
    /// Returns its id, or `None` when nothing changed.
    pub fn upsert(
        &mut self,
        vol: u8,
        key: u64,
        parent_key: u64,
        name: &str,
        attrs: Attrs,
    ) -> Option<EntryId> {
        let root = self.volumes[vol as usize].root;
        if record_no(key) == record_no(self.volumes[vol as usize].root_key) {
            return None;
        }
        let mut parent = self.lookup(vol, parent_key);
        if parent == NONE {
            parent = root;
        }
        let id = self.lookup(vol, key);
        if id == NONE || self.is_deleted(id) {
            if record_no(key) >= MAX_KEY {
                return None;
            }
            let id = self.push_entry(parent, name, attrs, vol);
            self.set_key(vol, key, id);
            if attrs.dir {
                self.dirs_changed();
            }
            self.bump(id);
            return Some(id);
        }
        let i = id as usize;
        let old_attr = self.flags[i] & (flag::DIR | flag::HIDDEN | flag::SYSTEM);
        let new_attr = attr_flags(attrs, vol) & (flag::DIR | flag::HIDDEN | flag::SYSTEM);
        let renamed = self.name(id) != name;
        // A folder must not become its own ancestor.
        let moved = self.parent[i] != parent && !self.is_ancestor(id, parent);
        if !renamed && !moved && old_attr == new_attr {
            return None;
        }
        if renamed {
            self.garbage += self.name_bytes_used(i);
            let (off, len, name_flags, mask) = self.write_name(name);
            self.name_off[i] = off;
            self.name_len[i] = len;
            self.mask[i] = mask;
            self.flags[i] = (self.flags[i] & !(flag::FOLDED | flag::EXCLUDED)) | name_flags;
        }
        self.flags[i] = (self.flags[i] & !(flag::DIR | flag::HIDDEN | flag::SYSTEM)) | new_attr;
        if self.flags[i] & flag::DIR == 0 {
            self.flags[i] &= !flag::EXCLUDED;
        }
        if moved {
            self.parent[i] = parent;
        }
        if moved || old_attr & flag::DIR != new_attr & flag::DIR {
            self.dirs_changed();
        }
        self.bump(id);
        Some(id)
    }

    fn is_ancestor(&self, a: EntryId, mut of: EntryId) -> bool {
        let mut steps = 0;
        while of != NONE && steps < 512 {
            if of == a {
                return true;
            }
            of = self.parent[of as usize];
            steps += 1;
        }
        false
    }

    /// Marks an entry deleted. Returns its id if it existed.
    pub fn remove(&mut self, vol: u8, key: u64) -> Option<EntryId> {
        let id = self.lookup(vol, key);
        if id == NONE || self.is_deleted(id) || self.flags[id as usize] & flag::ROOT != 0 {
            return None;
        }
        self.mark_deleted(id);
        let r = record_no(key);
        if let Some(slot) = self.volumes[vol as usize].by_key.get_mut(r) {
            *slot = NONE;
        }
        self.bump(id);
        Some(id)
    }

    fn mark_deleted(&mut self, id: EntryId) {
        let i = id as usize;
        self.garbage += self.name_bytes_used(i);
        if self.flags[i] & flag::DIR != 0 {
            self.dirs_changed();
        }
        self.flags[i] |= flag::DELETED;
        self.mask[i] = 0;
        self.deleted += 1;
        if !self.changed_at.is_empty() {
            self.changed_at.remove(&id);
        }
    }

    /// Forgets everything on a volume but its root, before it is read again
    /// (for example after its change journal was reset).
    pub fn clear_volume(&mut self, vol: u8) {
        for i in 0..self.parent.len() {
            let f = self.flags[i];
            if f & (flag::DELETED | flag::ROOT) == 0 && self.volume_of(i as EntryId) == vol {
                self.mark_deleted(i as EntryId);
            }
        }
        let v = &mut self.volumes[vol as usize];
        v.by_key = Vec::new();
        self.generation += 1;
        self.changes.clear();
        self.changes_from = self.generation;
        self.compact_if_worth_it();
    }

    /// Renumbers entries and rewrites the arena once deleted entries and
    /// stale names take up a good share of memory. Invalidates every
    /// [`EntryId`] held from before, so only call it under a write lock.
    pub fn compact_if_worth_it(&mut self) -> bool {
        let waste_entries = self.deleted > 50_000 && self.deleted * 8 > self.parent.len();
        let waste_names = self.garbage > 4_000_000 && self.garbage * 4 > self.arena.len();
        if waste_entries || waste_names {
            self.compact();
            true
        } else {
            false
        }
    }

    pub fn compact(&mut self) {
        let n = self.parent.len();
        let live = n - self.deleted;
        let mut new_id = vec![NONE; n];
        let mut next = 0u32;
        for (i, slot) in new_id.iter_mut().enumerate() {
            if self.flags[i] & flag::DELETED == 0 {
                *slot = next;
                next += 1;
            }
        }
        let mut parent = Vec::with_capacity(live);
        let mut name_off = Vec::with_capacity(live);
        let mut name_len = Vec::with_capacity(live);
        let mut flags = Vec::with_capacity(live);
        let mut mask = Vec::with_capacity(live);
        let mut arena = Vec::with_capacity(self.arena.len() - self.garbage.min(self.arena.len()));
        for i in 0..n {
            if new_id[i] == NONE {
                continue;
            }
            let p = self.parent[i];
            let np = if p == NONE { NONE } else { new_id[p as usize] };
            // A deleted parent leaves an orphan; hang it under its volume.
            let np = if p != NONE && np == NONE {
                new_id[self.volumes[self.volume_of(i as EntryId) as usize].root as usize]
            } else {
                np
            };
            parent.push(np);
            let used = self.name_bytes_used(i);
            let s = self.name_off[i] as usize;
            name_off.push(arena.len() as u32);
            arena.extend_from_slice(&self.arena[s..s + used]);
            name_len.push(self.name_len[i]);
            flags.push(self.flags[i]);
            mask.push(self.mask[i]);
        }
        self.changed_at = self
            .changed_at
            .iter()
            .filter(|(&i, _)| new_id[i as usize] != NONE)
            .map(|(&i, &t)| (new_id[i as usize], t))
            .collect();
        for v in &mut self.volumes {
            v.root = new_id[v.root as usize];
            for slot in v.by_key.iter_mut() {
                if *slot != NONE {
                    *slot = new_id[*slot as usize];
                }
            }
        }
        self.parent = parent;
        self.name_off = name_off;
        self.name_len = name_len;
        self.flags = flags;
        self.mask = mask;
        self.arena = arena;
        self.garbage = 0;
        self.deleted = 0;
        self.generation += 1;
        self.changes.clear();
        self.changes_from = self.generation;
        self.dirs_changed();
    }

    /// Number of folders between `i` and its volume root.
    pub fn depth(&self, i: EntryId) -> u32 {
        let mut d = 0;
        let mut p = self.parent[i as usize];
        while p != NONE && d < 512 {
            d += 1;
            p = self.parent[p as usize];
        }
        d
    }

    /// Live folders, every parent before its children.
    pub fn dir_order(&self) -> Arc<DirOrder> {
        let mut cache = self.dir_order.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(o) = cache.as_ref() {
            return o.clone();
        }
        let n = self.parent.len();
        // Depth of each folder, then a counting sort by depth.
        let mut depth = vec![u16::MAX; n];
        let mut stack = Vec::new();
        let mut buckets: Vec<Vec<EntryId>> = Vec::new();
        for start in 0..n {
            let f = self.flags[start];
            if f & flag::DIR == 0 || f & flag::DELETED != 0 || depth[start] != u16::MAX {
                continue;
            }
            let mut cur = start as EntryId;
            while cur != NONE && depth[cur as usize] == u16::MAX && stack.len() < 512 {
                stack.push(cur);
                cur = self.parent[cur as usize];
            }
            // A deleted folder still on the chain counts as a missing parent.
            let mut d = if cur == NONE || stack.len() >= 512 || self.is_deleted(cur) {
                0
            } else {
                depth[cur as usize] + 1
            };
            while let Some(c) = stack.pop() {
                depth[c as usize] = d;
                if buckets.len() <= d as usize {
                    buckets.resize_with(d as usize + 1, Vec::new);
                }
                if self.flags[c as usize] & flag::DELETED == 0 {
                    buckets[d as usize].push(c);
                }
                d += 1;
            }
        }
        drop(depth);
        let mut levels = vec![0];
        let mut order = Vec::with_capacity(buckets.iter().map(Vec::len).sum());
        for b in buckets {
            order.extend(b);
            levels.push(order.len());
        }
        let mut pos = vec![NONE; n];
        for (k, &d) in order.iter().enumerate() {
            pos[d as usize] = k as u32;
        }
        let o = Arc::new(DirOrder { order, levels, pos });
        *cache = Some(o.clone());
        o
    }

    /// Finds an entry by its full path, comparing names case-insensitively.
    pub fn find_path(&self, path: &str) -> Option<EntryId> {
        let mut parts = path.split(['\\', '/']).filter(|s| !s.is_empty());
        let first = parts.next()?;
        let vol = self
            .volumes
            .iter()
            .find(|v| v.name.eq_ignore_ascii_case(first))?;
        let mut cur = vol.root;
        for part in parts {
            let want = crate::fold::fold(part);
            cur = (0..self.parent.len() as EntryId).find(|&i| {
                self.parent[i as usize] == cur
                    && !self.is_deleted(i)
                    && crate::fold::fold(self.name(i)) == want
            })?;
        }
        Some(cur)
    }

    /// Live entries directly inside `dir`.
    pub fn children(&self, dir: EntryId) -> Vec<EntryId> {
        (0..self.parent.len() as EntryId)
            .filter(|&i| self.parent[i as usize] == dir && !self.is_deleted(i))
            .collect()
    }
}

fn attr_flags(a: Attrs, vol: u8) -> u16 {
    let mut f = (vol as u16) << flag::VOLUME_SHIFT;
    if a.dir {
        f |= flag::DIR;
    }
    if a.hidden {
        f |= flag::HIDDEN;
    }
    if a.system {
        f |= flag::SYSTEM;
    }
    f
}

/// Only folders are "excluded"; a file called `temp` is just a file.
fn name_flags_for(a: Attrs, name_flags: u16) -> u16 {
    if a.dir {
        name_flags
    } else {
        name_flags & !flag::EXCLUDED
    }
}

fn is_excluded_name(name: &str) -> bool {
    DEFAULT_EXCLUDED
        .iter()
        .any(|x| x.len() == name.len() && x.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn sample() -> (Index, u8) {
        let mut ix = Index::new();
        let v = ix.add_volume("C:", 5);
        let mut b = Batch::default();
        // Children before parents, as the file table may list them.
        b.push(12, 11, "Moonforge Report.PDF", Attrs::FILE);
        b.push(10, 5, "Starfall", Attrs::DIR);
        b.push(11, 10, "Notes", Attrs::DIR);
        b.push(13, 10, "Résumé.txt", Attrs::FILE);
        b.push(5, 5, ".", Attrs::DIR);
        ix.load(v, b);
        (ix, v)
    }

    fn id_of(ix: &Index, name: &str) -> EntryId {
        (0..ix.slots() as EntryId)
            .find(|&i| ix.name(i) == name && !ix.is_deleted(i))
            .unwrap()
    }

    #[test]
    fn links_parents_and_builds_paths() {
        let (ix, _) = sample();
        assert_eq!(ix.len(), 5, "root, two folders, two files");
        let report = id_of(&ix, "Moonforge Report.PDF");
        assert_eq!(
            ix.path(report),
            format!("C:{SEP}Starfall{SEP}Notes{SEP}Moonforge Report.PDF")
        );
        assert_eq!(ix.parent_path(report), format!("C:{SEP}Starfall{SEP}Notes"));
        assert_eq!(ix.depth(report), 3);
        assert_eq!(ix.path(0), format!("C:{SEP}"));
        assert_eq!(
            ix.find_path(r"c:\starfall\NOTES"),
            Some(id_of(&ix, "Notes"))
        );
    }

    #[test]
    fn stores_a_folded_copy_only_when_needed() {
        let (ix, _) = sample();
        let (name, folded) = ix.match_name(id_of(&ix, "Moonforge Report.PDF"));
        assert_eq!((name, folded), (&b"Moonforge Report.PDF"[..], false));
        let (name, folded) = ix.match_name(id_of(&ix, "Résumé.txt"));
        assert_eq!((name, folded), ("resume.txt".as_bytes(), true));
    }

    #[test]
    fn live_edits() {
        let (mut ix, v) = sample();
        let g = ix.generation();
        // New file in Notes.
        let new = ix.upsert(v, 20, 11, "Lumen.txt", Attrs::FILE).unwrap();
        assert_eq!(
            ix.path(new),
            format!("C:{SEP}Starfall{SEP}Notes{SEP}Lumen.txt")
        );
        // The same event again changes nothing.
        assert_eq!(ix.upsert(v, 20, 11, "Lumen.txt", Attrs::FILE), None);
        // Rename and move to the root.
        let same = ix.upsert(v, 20, 5, "Cobalt.txt", Attrs::FILE).unwrap();
        assert_eq!(same, new);
        assert_eq!(ix.path(new), format!("C:{SEP}Cobalt.txt"));
        // Delete.
        assert_eq!(ix.remove(v, 20), Some(new));
        assert!(ix.is_deleted(new));
        assert_eq!(ix.remove(v, 20), None);
        assert_eq!(ix.changed_since(g), Some(vec![new, new, new]));
        assert_eq!(ix.len(), 5);
    }

    #[test]
    fn a_folder_cannot_move_into_itself() {
        let (mut ix, v) = sample();
        // Starfall (10) "moved" into its own child Notes (11).
        assert_eq!(ix.upsert(v, 10, 11, "Starfall", Attrs::DIR), None);
        assert_eq!(ix.depth(id_of(&ix, "Starfall")), 1);
    }

    #[test]
    fn compaction_keeps_paths() {
        let (mut ix, v) = sample();
        for k in 100..200u64 {
            ix.upsert(v, k, 11, &format!("Mirelle {k}.png"), Attrs::FILE);
        }
        for k in 100..199u64 {
            ix.remove(v, k);
        }
        ix.upsert(v, 12, 10, "Moonforge Final.PDF", Attrs::FILE);
        ix.compact();
        assert_eq!(ix.slots(), ix.len());
        assert_eq!(ix.len(), 6);
        let last = id_of(&ix, "Mirelle 199.png");
        assert_eq!(
            ix.path(last),
            format!("C:{SEP}Starfall{SEP}Notes{SEP}Mirelle 199.png")
        );
        let moved = id_of(&ix, "Moonforge Final.PDF");
        assert_eq!(
            ix.path(moved),
            format!("C:{SEP}Starfall{SEP}Moonforge Final.PDF")
        );
        // Keys still resolve after renumbering.
        assert_eq!(ix.remove(v, 199), Some(last));
        assert_eq!(ix.changed_since(0), None);
    }

    #[test]
    fn dir_order_puts_parents_first() {
        let (mut ix, v) = sample();
        ix.upsert(v, 30, 11, "Deep", Attrs::DIR);
        let o = ix.dir_order();
        let pos = |n: &str| o.order.iter().position(|&i| ix.name(i) == n).unwrap();
        assert_eq!(o.levels, vec![0, 1, 2, 3, 4]);
        assert_eq!(o.pos[o.order[2] as usize], 2);
        assert!(pos("C:") < pos("Starfall"));
        assert!(pos("Starfall") < pos("Notes"));
        assert!(pos("Notes") < pos("Deep"));
    }

    #[test]
    fn clearing_a_volume_keeps_its_root() {
        let (mut ix, v) = sample();
        ix.clear_volume(v);
        assert_eq!(ix.len(), 1);
        let mut b = Batch::default();
        b.push(40, 5, "Cobalt", Attrs::DIR);
        ix.load(v, b);
        assert_eq!(ix.len(), 2);
    }

    #[test]
    fn change_times_follow_entries() {
        let now = 2_000_000_000;
        let mut ix = Index::new();
        let v = ix.add_volume("C:", 5);
        let mut b = Batch::default();
        b.push(10, 5, "Starfall", Attrs::DIR);
        b.push(11, 10, "Lumen.txt", Attrs::FILE);
        b.changed_at(now - 60, now);
        b.push(12, 10, "Cobalt.txt", Attrs::FILE);
        b.changed_at(now - 40 * 86_400, now); // too old to keep
        ix.load(v, b);
        let lumen = id_of(&ix, "Lumen.txt");
        let cobalt = id_of(&ix, "Cobalt.txt");
        assert_eq!(ix.changed_at(lumen), Some(now - 60));
        assert_eq!(ix.changed_at(cobalt), None);
        // A change marks the file and its folder; older news is ignored.
        ix.touch(v, 12, now - 10);
        ix.touch(v, 12, now - 500);
        assert_eq!(ix.changed_at(cobalt), Some(now - 10));
        assert_eq!(ix.changed_at(id_of(&ix, "Starfall")), Some(now - 10));
        assert_eq!(ix.changed_at(0), None, "drive roots are never marked");
        // Renumbering keeps them; deleting drops them.
        ix.remove(v, 11);
        for k in 100..200u64 {
            ix.upsert(v, k, 10, &format!("Mirelle {k}.png"), Attrs::FILE);
            ix.remove(v, k);
        }
        ix.compact();
        assert_eq!(ix.changed_at(id_of(&ix, "Cobalt.txt")), Some(now - 10));
        assert_eq!(ix.recent_count(), 2);
        ix.forget_old_changes(now + 31 * 86_400);
        assert_eq!(ix.recent_count(), 0);
    }

    #[test]
    fn excluded_folders_are_flagged() {
        let (mut ix, v) = sample();
        let nm = ix.upsert(v, 50, 10, "node_modules", Attrs::DIR).unwrap();
        assert_ne!(ix.flags(nm) & flag::EXCLUDED, 0);
        let f = ix.upsert(v, 51, 10, "Temp", Attrs::FILE).unwrap();
        assert_eq!(ix.flags(f) & flag::EXCLUDED, 0);
    }
}
