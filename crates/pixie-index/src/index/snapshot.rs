//! One volume of the index saved to a file and read back, so a restart
//! does not have to read the whole drive again.
//!
//! The file holds what a [`Batch`] holds: each live entry's key, its
//! parent's key, its attributes and name, and the recent change times,
//! after a header with the source's position (for NTFS, the change
//! journal's id and the USN the entries are current up to). A checksum at
//! the end catches a torn or damaged file; a file that fails any check is
//! refused, never half-loaded.
//!
//! Layout, little-endian:
//! `PIXIEVOL`, version (u32), stamp id (u64), stamp position (i64),
//! root key (u64), entry count (u32), then per entry key (u32),
//! parent key (u32), attributes (u8), name length (u16), name (UTF-8);
//! then change count (u32) and per change entry number (u32) and time
//! (u32); then the FNV-1a hash of everything before it (u64).

use std::io::{self, BufRead, Read, Write};

use super::{flag, record_no, Attrs, Batch, EntryId, Index, MAX_KEY, NONE};

const MAGIC: &[u8; 8] = b"PIXIEVOL";
const VERSION: u32 = 1;
/// No file or folder name is this long; a larger length means damage.
const MAX_NAME: usize = 4096;

/// Where the source stood when the volume was saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    /// For NTFS, the change journal's id.
    pub id: u64,
    /// For NTFS, the USN the saved entries are current up to.
    pub position: i64,
}

fn bad(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("saved index: {why}"))
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h = (h ^ b as u64).wrapping_mul(FNV_PRIME);
    }
    h
}

struct HashWriter<W> {
    inner: W,
    hash: u64,
}

impl<W: Write> HashWriter<W> {
    fn put(&mut self, b: &[u8]) -> io::Result<()> {
        self.hash = fnv(self.hash, b);
        self.inner.write_all(b)
    }
}

struct HashReader<R> {
    inner: R,
    hash: u64,
}

impl<R: Read> HashReader<R> {
    fn take<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut a = [0u8; N];
        self.inner.read_exact(&mut a)?;
        self.hash = fnv(self.hash, &a);
        Ok(a)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take::<1>()?[0])
    }
    fn u16(&mut self) -> io::Result<u16> {
        Ok(u16::from_le_bytes(self.take()?))
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take()?))
    }
    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take()?))
    }
}

impl Index {
    /// Writes volume `vol`'s live entries and recent change times to `w`.
    /// Takes no lock itself: call it under the index's read lock, with
    /// `stamp` read under that same lock, so the two agree.
    pub fn save_volume(&self, vol: u8, stamp: Stamp, w: impl Write) -> io::Result<()> {
        let v = &self.volumes[vol as usize];
        let root_rec = record_no(v.root_key) as u32;
        // Entry to key: the volume's key table turned around.
        let mut key_of = vec![NONE; self.parent.len()];
        for (r, &id) in v.by_key.iter().enumerate() {
            if id != NONE {
                key_of[id as usize] = r as u32;
            }
        }
        key_of[v.root as usize] = root_rec;
        let saved = |i: usize| {
            let f = self.flags[i];
            f & (flag::DELETED | flag::ROOT) == 0
                && self.volume_of(i as EntryId) == vol
                && key_of[i] != NONE
        };
        let count = (0..self.parent.len()).filter(|&i| saved(i)).count();

        let mut w = HashWriter {
            inner: w,
            hash: FNV_OFFSET,
        };
        w.put(MAGIC)?;
        w.put(&VERSION.to_le_bytes())?;
        w.put(&stamp.id.to_le_bytes())?;
        w.put(&stamp.position.to_le_bytes())?;
        w.put(&v.root_key.to_le_bytes())?;
        w.put(&(count as u32).to_le_bytes())?;
        let mut changed = Vec::new();
        let mut pos = 0u32;
        let mut rec = Vec::with_capacity(16 + MAX_NAME);
        for i in 0..self.parent.len() {
            if !saved(i) {
                continue;
            }
            let p = self.parent[i];
            // An entry left under a deleted folder hangs under the root,
            // as compaction would put it.
            let pk = if p == NONE || key_of[p as usize] == NONE {
                root_rec
            } else {
                key_of[p as usize]
            };
            let f = self.flags[i];
            let attrs = (f & flag::DIR != 0) as u8
                | ((f & flag::HIDDEN != 0) as u8) << 1
                | ((f & flag::SYSTEM != 0) as u8) << 2;
            let name = self.name(i as EntryId).as_bytes();
            rec.clear();
            rec.extend_from_slice(&key_of[i].to_le_bytes());
            rec.extend_from_slice(&pk.to_le_bytes());
            rec.push(attrs);
            rec.extend_from_slice(&(name.len() as u16).to_le_bytes());
            rec.extend_from_slice(name);
            w.put(&rec)?;
            if let Some(t) = self.changed_at(i as EntryId) {
                changed.push((pos, t));
            }
            pos += 1;
        }
        w.put(&(changed.len() as u32).to_le_bytes())?;
        for (p, t) in changed {
            w.put(&p.to_le_bytes())?;
            w.put(&t.to_le_bytes())?;
        }
        let h = w.hash;
        w.inner.write_all(&h.to_le_bytes())?;
        w.inner.flush()
    }
}

/// Reads a file written by [`Index::save_volume`] for a volume whose root
/// has key `root_key`. Returns the stamp it was saved with and the entries,
/// ready for [`Index::load`]. Any damage is an error.
pub fn read_volume(r: impl BufRead, root_key: u64) -> io::Result<(Stamp, Batch)> {
    let mut r = HashReader {
        inner: r,
        hash: FNV_OFFSET,
    };
    if &r.take::<8>()? != MAGIC {
        return Err(bad("not a Pixie index file"));
    }
    if r.u32()? != VERSION {
        return Err(bad("saved by another version"));
    }
    let stamp = Stamp {
        id: r.u64()?,
        position: r.u64()? as i64,
    };
    if r.u64()? != root_key {
        return Err(bad("saved for another kind of volume"));
    }
    let n = r.u32()? as usize;
    if n >= MAX_KEY {
        return Err(bad("entry count out of range"));
    }
    let mut b = Batch::default();
    // Do not trust the count for more than a modest head start.
    let head = n.min(1 << 22);
    b.keys.reserve_exact(head);
    b.parents.reserve_exact(head);
    b.attrs.reserve_exact(head);
    b.name_end.reserve_exact(head);
    let mut name = Vec::with_capacity(MAX_NAME);
    for _ in 0..n {
        let key = r.u32()? as u64;
        let parent = r.u32()? as u64;
        let a = r.u8()?;
        let len = r.u16()? as usize;
        if len > MAX_NAME {
            return Err(bad("name too long"));
        }
        name.resize(len, 0);
        r.inner.read_exact(&mut name)?;
        r.hash = fnv(r.hash, &name);
        let s = std::str::from_utf8(&name).map_err(|_| bad("name is not UTF-8"))?;
        b.push(
            key,
            parent,
            s,
            Attrs {
                dir: a & 1 != 0,
                hidden: a & 2 != 0,
                system: a & 4 != 0,
            },
        );
    }
    let m = r.u32()? as usize;
    if m > n {
        return Err(bad("change count out of range"));
    }
    b.changed.reserve_exact(m);
    for _ in 0..m {
        let pos = r.u32()?;
        let t = r.u32()?;
        if pos as usize >= n {
            return Err(bad("change for a missing entry"));
        }
        b.changed.push((pos, t));
    }
    let want = r.hash;
    let mut h = [0u8; 8];
    r.inner.read_exact(&mut h)?;
    if u64::from_le_bytes(h) != want {
        return Err(bad("checksum does not match"));
    }
    if r.inner.fill_buf()?.is_empty() {
        Ok((stamp, b))
    } else {
        Err(bad("data after the end"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: u64 = 5;

    fn paths(ix: &Index) -> Vec<String> {
        let mut v: Vec<String> = (0..ix.slots() as EntryId)
            .filter(|&i| !ix.is_deleted(i))
            .map(|i| {
                format!(
                    "{} {} {:?}",
                    ix.path(i),
                    ix.flags(i) & (flag::DIR | flag::HIDDEN | flag::SYSTEM),
                    ix.changed_at(i)
                )
            })
            .collect();
        v.sort();
        v
    }

    fn sample() -> (Index, u8) {
        let mut ix = Index::new();
        let other = ix.add_volume("D:", ROOT);
        let v = ix.add_volume("C:", ROOT);
        let mut b = Batch::default();
        b.push(
            0x3_0000_0000_0012,
            0x1_0000_0000_0011,
            "Moonforge Report.PDF",
            Attrs::FILE,
        );
        b.push(0x1_0000_0000_0010, ROOT, "Starfall", Attrs::DIR);
        b.push(0x1_0000_0000_0011, 0x1_0000_0000_0010, "Notes", Attrs::DIR);
        b.push(
            0x2_0000_0000_0013,
            0x1_0000_0000_0010,
            "Résumé.txt",
            Attrs {
                dir: false,
                hidden: true,
                system: true,
            },
        );
        b.changed_at(1_900_000_000, 1_900_000_100);
        ix.load(v, b);
        let mut d = Batch::default();
        d.push(40, ROOT, "Cobalt", Attrs::DIR);
        ix.load(other, d);
        // Live edits after the load: a new file, a rename, a deletion,
        // and a folder deleted while a file inside it is still listed.
        ix.upsert(
            v,
            0x1_0000_0000_0020,
            0x1_0000_0000_0011,
            "Lumen.txt",
            Attrs::FILE,
        );
        ix.touch(v, 0x1_0000_0000_0020, 1_900_000_050);
        ix.upsert(v, 0x1_0000_0000_0010, ROOT, "Starfall 2", Attrs::DIR);
        ix.remove(v, 0x3_0000_0000_0012);
        ix.upsert(v, 30, ROOT, "Mirelle", Attrs::DIR);
        ix.upsert(v, 31, 30, "orphan.png", Attrs::FILE);
        ix.remove(v, 30);
        (ix, v)
    }

    fn save(ix: &Index, v: u8) -> Vec<u8> {
        let mut out = Vec::new();
        let stamp = Stamp {
            id: 77,
            position: 123_456,
        };
        ix.save_volume(v, stamp, &mut out).unwrap();
        out
    }

    #[test]
    fn round_trip_keeps_names_folders_and_times() {
        let (mut ix, v) = sample();
        let bytes = save(&ix, v);
        // Compaction hangs the orphan under the root, as the save does.
        ix.compact();
        let (stamp, batch) = read_volume(&bytes[..], ROOT).unwrap();
        assert_eq!(
            stamp,
            Stamp {
                id: 77,
                position: 123_456
            }
        );
        let mut back = Index::new();
        let _ = back.add_volume("D:", ROOT);
        let w = back.add_volume("C:", ROOT);
        back.load(w, batch);
        let want: Vec<String> = paths(&ix)
            .into_iter()
            .filter(|p| p.starts_with("C:"))
            .collect();
        let got: Vec<String> = paths(&back)
            .into_iter()
            .filter(|p| p.starts_with("C:"))
            .collect();
        assert_eq!(got, want);
        assert!(got.iter().any(|p| p.contains("orphan.png")));
        assert!(
            !got.iter().any(|p| p.contains("Cobalt")),
            "other volume left out"
        );
        // Journal records keep finding entries by their file reference.
        assert!(back.remove(w, 0x1_0000_0000_0020).is_some());
        assert!(back
            .upsert(w, 0x9_0000_0000_0011, ROOT, "Notes", Attrs::DIR)
            .is_some());
    }

    #[test]
    fn damage_is_refused() {
        let (ix, v) = sample();
        let bytes = save(&ix, v);
        for cut in [0, 7, 20, bytes.len() / 2, bytes.len() - 1] {
            assert!(read_volume(&bytes[..cut], ROOT).is_err(), "cut at {cut}");
        }
        for at in [9, 40, bytes.len() / 2, bytes.len() - 9] {
            let mut b = bytes.clone();
            b[at] ^= 0x40;
            assert!(read_volume(&b[..], ROOT).is_err(), "flip at {at}");
        }
        let mut b = bytes.clone();
        b.push(0);
        assert!(read_volume(&b[..], ROOT).is_err(), "trailing byte");
        assert!(read_volume(&bytes[..], 0).is_err(), "other root key");
    }
}
