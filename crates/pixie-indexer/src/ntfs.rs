//! Windows: read each NTFS drive's file table once, then follow its change
//! journal so the index stays current without rescanning.

pub mod pipe;
pub mod store;

use std::ffi::c_void;
use std::io::{self, Error, ErrorKind};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use pixie_index::index::{now_secs, Attrs, Batch, Stamp, RECENT_DAYS};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, ERROR_HANDLE_EOF, ERROR_JOURNAL_NOT_ACTIVE,
    GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Ioctl::{
    CREATE_USN_JOURNAL_DATA, FSCTL_CREATE_USN_JOURNAL, FSCTL_ENUM_USN_DATA,
    FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_USN_JOURNAL, MFT_ENUM_DATA_V0, READ_USN_JOURNAL_DATA_V0,
    USN_JOURNAL_DATA_V0,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

use crate::bench::thousands;
use crate::log;
use crate::shared::{Position, Shared};
use crate::usn::{apply, parse_records, REASON_WORKED_ON};

const DRIVE_FIXED: u32 = 3;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Letters of the fixed drives formatted as NTFS.
pub fn ntfs_drives() -> Vec<char> {
    // SAFETY: plain queries with valid, NUL-terminated inputs and owned buffers.
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| (b'A' + i) as char)
        .filter(|d| {
            let root = wide(&format!("{d}:\\"));
            if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_FIXED {
                return false;
            }
            let mut fs = [0u16; 32];
            let ok = unsafe {
                GetVolumeInformationW(
                    root.as_ptr(),
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    fs.as_mut_ptr(),
                    fs.len() as u32,
                )
            };
            let end = fs.iter().position(|&c| c == 0).unwrap_or(fs.len());
            ok != 0 && String::from_utf16_lossy(&fs[..end]) == "NTFS"
        })
        .collect()
}

pub struct Volume {
    h: HANDLE,
    pub letter: char,
}

// The handle is only used for synchronous DeviceIoControl calls.
unsafe impl Send for Volume {}

impl Drop for Volume {
    fn drop(&mut self) {
        // SAFETY: we own the handle.
        unsafe { CloseHandle(self.h) };
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Journal {
    pub id: u64,
    /// The oldest change the journal still holds.
    pub first_usn: i64,
    pub next_usn: i64,
}

fn last_error() -> Error {
    // SAFETY: reads the calling thread's last-error value.
    Error::from_raw_os_error(unsafe { GetLastError() } as i32)
}

impl Volume {
    pub fn open(letter: char) -> io::Result<Volume> {
        let path = wide(&format!(r"\\.\{letter}:"));
        // SAFETY: valid NUL-terminated path; the handle is owned by Volume.
        let h = unsafe {
            CreateFileW(
                path.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            let e = last_error();
            if e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
                return Err(Error::new(
                    ErrorKind::PermissionDenied,
                    "access denied: run this from a terminal opened with \"Run as administrator\"",
                ));
            }
            return Err(e);
        }
        Ok(Volume { h, letter })
    }

    /// One DeviceIoControl call; returns the bytes written to `out`.
    fn ioctl<T>(&self, code: u32, input: &T, out: &mut [u64]) -> io::Result<usize> {
        let mut got = 0u32;
        // SAFETY: `input` is a plain #[repr(C)] struct of the size given,
        // `out` is an owned, 8-byte-aligned buffer of the size given.
        let ok = unsafe {
            DeviceIoControl(
                self.h,
                code,
                input as *const T as *const c_void,
                std::mem::size_of::<T>() as u32,
                out.as_mut_ptr() as *mut c_void,
                (out.len() * 8) as u32,
                &mut got,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(last_error());
        }
        Ok(got as usize)
    }

    /// The change journal's id and next USN, creating the journal if the
    /// volume has none yet (Windows keeps one on the system drive anyway).
    pub fn journal(&self) -> io::Result<Journal> {
        let mut out = vec![0u64; 16];
        match self.ioctl(FSCTL_QUERY_USN_JOURNAL, &(), &mut out) {
            Ok(_) => {}
            Err(e) if e.raw_os_error() == Some(ERROR_JOURNAL_NOT_ACTIVE as i32) => {
                log!(
                    "{}: no change journal yet, creating one (32 MB)",
                    self.letter
                );
                let create = CREATE_USN_JOURNAL_DATA {
                    MaximumSize: 32 << 20,
                    AllocationDelta: 4 << 20,
                };
                self.ioctl(FSCTL_CREATE_USN_JOURNAL, &create, &mut [])?;
                self.ioctl(FSCTL_QUERY_USN_JOURNAL, &(), &mut out)?;
            }
            Err(e) => return Err(e),
        }
        // SAFETY: the call filled a USN_JOURNAL_DATA_V0 at the start of `out`.
        let data = unsafe { &*(out.as_ptr() as *const USN_JOURNAL_DATA_V0) };
        Ok(Journal {
            id: data.UsnJournalID,
            first_usn: data.FirstUsn,
            next_usn: data.NextUsn,
        })
    }

    /// Every file and folder record in the file table. No folder walk.
    pub fn read_mft(&self, b: &mut Batch) -> io::Result<()> {
        let mut med = MFT_ENUM_DATA_V0 {
            StartFileReferenceNumber: 0,
            LowUsn: 0,
            HighUsn: i64::MAX,
        };
        let mut out = vec![0u64; 1 << 17]; // 1 MiB
        loop {
            let got = match self.ioctl(FSCTL_ENUM_USN_DATA, &med, &mut out) {
                Ok(n) => n,
                Err(e) if e.raw_os_error() == Some(ERROR_HANDLE_EOF as i32) => return Ok(()),
                Err(e) => return Err(e),
            };
            if got <= 8 {
                return Ok(());
            }
            let bytes = as_bytes(&out, got);
            med.StartFileReferenceNumber = u64::from_le_bytes(bytes[..8].try_into().unwrap());
            parse_records(&bytes[8..], |r| {
                b.push(
                    r.frn,
                    r.parent_frn,
                    &r.name,
                    Attrs::from_windows(r.attributes),
                )
            });
        }
    }

    /// Reads the journal from its oldest change up to `j.next_usn` and adds
    /// to `out` every file worked on (written, created or renamed) in the
    /// last [`RECENT_DAYS`] days, as (file reference, time). The journal
    /// usually reaches back days to weeks. Returns how many were added; a
    /// read error ends the read early, keeping what was found so far.
    pub fn read_history(&self, j: &Journal, out: &mut Vec<(u64, u32)>) -> usize {
        let cutoff = now_secs().saturating_sub(RECENT_DAYS * 86_400);
        let before = out.len();
        let mut buf = vec![0u64; 1 << 16]; // 512 KiB
        let mut usn = j.first_usn;
        while usn < j.next_usn {
            let input = READ_USN_JOURNAL_DATA_V0 {
                StartUsn: usn,
                ReasonMask: REASON_WORKED_ON,
                ReturnOnlyOnClose: 0,
                Timeout: 0,
                BytesToWaitFor: 0,
                UsnJournalID: j.id,
            };
            let got = match self.ioctl(FSCTL_READ_USN_JOURNAL, &input, &mut buf) {
                Ok(n) => n,
                Err(e) => {
                    log!("{}: reading past changes stopped: {e}", self.letter);
                    break;
                }
            };
            if got < 8 {
                break;
            }
            let bytes = as_bytes(&buf, got);
            let next = i64::from_le_bytes(bytes[..8].try_into().unwrap());
            parse_records(&bytes[8..], |r| {
                if r.reason & REASON_WORKED_ON != 0 && r.time >= cutoff {
                    out.push((r.frn, r.time));
                }
            });
            if next <= usn {
                break;
            }
            usn = next;
        }
        out.len() - before
    }

    /// Waits for the next changes after `usn` and returns them with the
    /// USN to continue from. Blocks until something changes on the drive.
    pub fn read_journal(
        &self,
        j: &Journal,
        usn: i64,
        out: &mut [u64],
        mut each: impl FnMut(crate::usn::Record),
    ) -> io::Result<i64> {
        let input = READ_USN_JOURNAL_DATA_V0 {
            StartUsn: usn,
            ReasonMask: u32::MAX,
            ReturnOnlyOnClose: 0,
            Timeout: 0,
            BytesToWaitFor: 1,
            UsnJournalID: j.id,
        };
        let got = self.ioctl(FSCTL_READ_USN_JOURNAL, &input, out)?;
        if got < 8 {
            return Ok(usn);
        }
        let bytes = as_bytes(out, got);
        parse_records(&bytes[8..], &mut each);
        Ok(i64::from_le_bytes(bytes[..8].try_into().unwrap()))
    }
}

fn as_bytes(buf: &[u64], len: usize) -> &[u8] {
    let len = len.min(buf.len() * 8);
    // SAFETY: `len` bytes of `buf` were written by the call; u8 has no
    // alignment needs.
    unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, len) }
}

/// Reads drive `letter` into volume `vol`, then follows its change journal
/// for as long as the process runs. If the journal is lost (wrapped,
/// deleted or reset), the drive is read again from scratch.
pub fn run_volume(shared: &Shared, vol: u8, letter: char) {
    let mut first = true;
    loop {
        match read_and_follow(shared, vol, letter, &mut first) {
            Ok(()) => return,
            Err(e) => {
                log!("{letter}: {e}; reading the drive again in 10 s");
                if first {
                    // Do not keep the launcher waiting on a drive that fails.
                    shared.pending.fetch_sub(1, Ordering::AcqRel);
                    first = false;
                }
                std::thread::sleep(Duration::from_secs(10));
            }
        }
    }
}

fn read_and_follow(shared: &Shared, vol: u8, letter: char, first: &mut bool) -> io::Result<()> {
    let v = Volume::open(letter)?;
    // Note the journal position before reading the table, so changes made
    // while reading are replayed afterwards.
    let j = v.journal()?;
    let restored = if *first {
        restore(shared, vol, &v, &j)
    } else {
        None
    };
    let usn = match restored {
        Some(usn) => {
            shared.pending.fetch_sub(1, Ordering::AcqRel);
            *first = false;
            usn
        }
        None => read_whole(shared, vol, &v, &j, first)?,
    };
    follow(shared, vol, &v, &j, usn)
}

/// Loads the drive's saved index and replays the journal from where it was
/// saved up to now. Returns the USN to follow on from, or `None` when the
/// drive must be read whole: no saved index, or its changes are no longer
/// all in the journal (the journal was deleted, reset or wrapped around).
fn restore(shared: &Shared, vol: u8, v: &Volume, j: &Journal) -> Option<i64> {
    let letter = v.letter;
    let t = Instant::now();
    let (stamp, batch) = store::load(letter)?;
    if stamp.id != j.id || stamp.position < j.first_usn || stamp.position > j.next_usn {
        log!(
            "{letter}: the saved index is out of date (the change journal was reset or has moved past it); reading the drive"
        );
        return None;
    }
    let n = batch.len();
    shared.write().load(vol, batch);
    let loaded = t.elapsed();
    let t = Instant::now();
    let mut usn = stamp.position;
    let mut out = vec![0u64; 1 << 16]; // 512 KiB
    let mut records = Vec::new();
    let mut caught_up = 0usize;
    while usn < j.next_usn {
        records.clear();
        match v.read_journal(j, usn, &mut out, |r| records.push(r)) {
            Ok(next) if next > usn => usn = next,
            Ok(_) => break,
            Err(e) => {
                log!(
                    "{letter}: catching up from the change journal failed ({e}); reading the drive"
                );
                shared.write().clear_volume(vol);
                return None;
            }
        }
        caught_up += records.len();
        let mut ix = shared.write();
        for r in &records {
            apply(&mut ix, vol, r);
        }
    }
    {
        let _ix = shared.write();
        shared.positions()[vol as usize] = Some(Position {
            letter,
            stamp: Stamp {
                id: j.id,
                position: usn,
            },
            // The file on disk is still good to restart from.
            saved: Some((stamp.position, Instant::now())),
        });
    }
    log!(
        "{letter}: {} names from the saved index in {:.1} s, {} changes caught up from the change journal in {:.1} s",
        thousands(n as u64),
        loaded.as_secs_f64(),
        thousands(caught_up as u64),
        t.elapsed().as_secs_f64()
    );
    Some(usn)
}

/// Reads the drive's whole file table, then when files were last worked
/// on. Returns the USN to follow on from.
fn read_whole(
    shared: &Shared,
    vol: u8,
    v: &Volume,
    j: &Journal,
    first: &mut bool,
) -> io::Result<i64> {
    let letter = v.letter;
    let t = Instant::now();
    let mut batch = Batch::default();
    v.read_mft(&mut batch)?;
    let n = batch.len();
    let read = t.elapsed();
    let t = Instant::now();
    {
        let mut ix = shared.write();
        if !*first {
            ix.clear_volume(vol);
        }
        ix.load(vol, batch);
        // Not worth saving until the change times below are in.
        shared.positions()[vol as usize] = None;
    }
    log!(
        "{letter}: {} names, read in {:.1} s, indexed in {:.1} s",
        thousands(n as u64),
        read.as_secs_f64(),
        t.elapsed().as_secs_f64()
    );
    if *first {
        shared.pending.fetch_sub(1, Ordering::AcqRel);
        *first = false;
    }

    // When files were last worked on, for "favour recent files". Searches
    // already run meanwhile; this only adds a time to some entries.
    let t = Instant::now();
    let mut recent = Vec::new();
    let found = v.read_history(j, &mut recent);
    {
        let mut ix = shared.write();
        for (frn, secs) in recent {
            ix.touch(vol, frn, secs);
        }
        shared.positions()[vol as usize] = Some(Position {
            letter,
            stamp: Stamp {
                id: j.id,
                position: j.next_usn,
            },
            saved: None,
        });
    }
    log!(
        "{letter}: {} recent changes read from the change journal in {:.1} s",
        thousands(found as u64),
        t.elapsed().as_secs_f64()
    );
    Ok(j.next_usn)
}

/// Follows the change journal from `usn` for as long as the process runs.
fn follow(shared: &Shared, vol: u8, v: &Volume, j: &Journal, mut usn: i64) -> io::Result<()> {
    let mut last_prune = Instant::now();
    let mut out = vec![0u64; 1 << 13]; // 64 KiB
    let mut records = Vec::new();
    loop {
        records.clear();
        usn = v.read_journal(j, usn, &mut out, |r| records.push(r))?;
        let mut ix = shared.write();
        // Under the write lock, so a save sees the position and the
        // entries agree.
        if let Some(p) = shared.positions()[vol as usize].as_mut() {
            p.stamp.position = usn;
        }
        if records.is_empty() {
            continue;
        }
        for r in &records {
            apply(&mut ix, vol, r);
        }
        ix.compact_if_worth_it();
        if last_prune.elapsed() > Duration::from_secs(3600) {
            ix.forget_old_changes(now_secs());
            last_prune = Instant::now();
        }
    }
}
