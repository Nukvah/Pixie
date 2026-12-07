//! USN_RECORD_V2, the record format both the file-table enumeration
//! (FSCTL_ENUM_USN_DATA) and the change journal (FSCTL_READ_USN_JOURNAL)
//! return, and how a journal record changes the index.

#![cfg_attr(not(windows), allow(dead_code))]

use pixie_index::index::Attrs;
use pixie_index::Index;

#[derive(Debug, PartialEq)]
pub struct Record {
    pub frn: u64,
    pub parent_frn: u64,
    pub reason: u32,
    pub attributes: u32,
    pub name: String,
}

#[cfg(test)]
pub const REASON_FILE_CREATE: u32 = 0x0000_0100;
/// The root folder's record number on every NTFS volume.
pub const ROOT_RECORD: u64 = 5;

pub const REASON_FILE_DELETE: u32 = 0x0000_0200;
pub const REASON_RENAME_OLD_NAME: u32 = 0x0000_1000;
pub const REASON_RENAME_NEW_NAME: u32 = 0x0000_2000;

/// Parses the records in one output buffer (after its leading 8-byte
/// "next file reference" or "next USN" field). Stops at the first record
/// that does not fit, rather than trusting its length.
pub fn parse_records(mut buf: &[u8], mut out: impl FnMut(Record)) {
    let u16_at = |b: &[u8], o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
    let u32_at = |b: &[u8], o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    let u64_at = |b: &[u8], o: usize| {
        let mut a = [0u8; 8];
        a.copy_from_slice(&b[o..o + 8]);
        u64::from_le_bytes(a)
    };
    while buf.len() >= 60 {
        let len = u32_at(buf, 0) as usize;
        if len < 60 || len > buf.len() {
            break;
        }
        let rec = &buf[..len];
        if u16_at(rec, 4) == 2 {
            let name_len = u16_at(rec, 56) as usize;
            let name_off = u16_at(rec, 58) as usize;
            if name_off + name_len <= len {
                let units: Vec<u16> = rec[name_off..name_off + name_len]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .collect();
                out(Record {
                    frn: u64_at(rec, 8),
                    parent_frn: u64_at(rec, 16),
                    reason: u32_at(rec, 40),
                    attributes: u32_at(rec, 52),
                    name: String::from_utf16_lossy(&units),
                });
            }
        }
        buf = &buf[len..];
    }
}

/// Applies one change-journal record. Returns true if the index changed.
pub fn apply(ix: &mut Index, vol: u8, r: &Record) -> bool {
    if r.reason & REASON_FILE_DELETE != 0 {
        return ix.remove(vol, r.frn).is_some();
    }
    // The old name of a rename is followed by a record with the new one.
    if r.reason & REASON_RENAME_OLD_NAME != 0 && r.reason & REASON_RENAME_NEW_NAME == 0 {
        return false;
    }
    // Anything else (create, new name, data or attribute change) carries
    // the current name and folder: make the index agree with it.
    ix.upsert(
        vol,
        r.frn,
        r.parent_frn,
        &r.name,
        Attrs::from_windows(r.attributes),
    )
    .is_some()
}

#[cfg(test)]
pub fn record_bytes(frn: u64, parent: u64, reason: u32, attrs: u32, name: &str) -> Vec<u8> {
    let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let len = (60 + units.len()).next_multiple_of(8);
    let mut r = vec![0u8; len];
    r[0..4].copy_from_slice(&(len as u32).to_le_bytes());
    r[4..6].copy_from_slice(&2u16.to_le_bytes());
    r[8..16].copy_from_slice(&frn.to_le_bytes());
    r[16..24].copy_from_slice(&parent.to_le_bytes());
    r[40..44].copy_from_slice(&reason.to_le_bytes());
    r[52..56].copy_from_slice(&attrs.to_le_bytes());
    r[56..58].copy_from_slice(&(units.len() as u16).to_le_bytes());
    r[58..60].copy_from_slice(&60u16.to_le_bytes());
    r[60..60 + units.len()].copy_from_slice(&units);
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixie_index::index::Batch;

    const DIR: u32 = 0x10;
    const ROOT: u64 = 0x0005_0000_0000_0005;

    #[test]
    fn parses_records() {
        let mut buf = record_bytes(0x1_0000_0000_0041, ROOT, 0, DIR, "Mirelle");
        buf.extend(record_bytes(
            0x2_0000_0000_0042,
            0x1_0000_0000_0041,
            0,
            0x20,
            "Lumen é.txt",
        ));
        let mut got = Vec::new();
        parse_records(&buf, |r| got.push(r));
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].name, "Mirelle");
        assert_eq!(got[1].parent_frn, got[0].frn);
        assert_eq!(got[1].name, "Lumen é.txt");
        assert_eq!(got[1].attributes, 0x20);
    }

    #[test]
    fn stops_on_a_truncated_or_lying_record() {
        let mut buf = record_bytes(7, ROOT, 0, 0, "Cobalt");
        buf.truncate(buf.len() - 4);
        let mut n = 0;
        parse_records(&buf, |_| n += 1);
        assert_eq!(n, 0);
        let mut buf = record_bytes(7, ROOT, 0, 0, "Cobalt");
        buf[58] = 0xff; // name offset past the end
        parse_records(&buf, |_| n += 1);
        assert_eq!(n, 0);
    }

    #[test]
    fn journal_records_patch_the_index() {
        let mut ix = Index::new();
        let v = ix.add_volume("C:", ROOT);
        let mut b = Batch::default();
        b.push(0x1_0000_0000_0010, ROOT, "Starfall", Attrs::DIR);
        ix.load(v, b);
        let mut events = Vec::new();
        for bytes in [
            record_bytes(
                0x1_0000_0000_0020,
                0x1_0000_0000_0010,
                REASON_FILE_CREATE,
                0x20,
                "draft.txt",
            ),
            record_bytes(
                0x1_0000_0000_0020,
                0x1_0000_0000_0010,
                REASON_RENAME_OLD_NAME,
                0x20,
                "draft.txt",
            ),
            record_bytes(
                0x1_0000_0000_0020,
                ROOT,
                REASON_RENAME_NEW_NAME,
                0x20,
                "Moonforge.txt",
            ),
        ] {
            parse_records(&bytes, |r| events.push(r));
        }
        let changed: Vec<bool> = events.iter().map(|r| apply(&mut ix, v, r)).collect();
        assert_eq!(changed, vec![true, false, true]);
        let id = ix.find_path(r"C:\Moonforge.txt").unwrap();
        assert_eq!(ix.name(id), "Moonforge.txt");
        let del = Record {
            frn: 0x1_0000_0000_0020,
            parent_frn: ROOT,
            reason: REASON_FILE_DELETE,
            attributes: 0x20,
            name: "Moonforge.txt".into(),
        };
        assert!(apply(&mut ix, v, &del));
        assert_eq!(ix.find_path(r"C:\Moonforge.txt"), None);
    }
}
