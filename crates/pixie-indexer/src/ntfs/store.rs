//! The index saved to disk, one file per drive, so a restart only has to
//! catch up on the changes made since, from the change journal, instead of
//! reading every drive again.
//!
//! The files list every file name on the drive, other users' included, so
//! they live in `%ProgramData%\Pixie\index`, a folder only SYSTEM and
//! Administrators can open. A file not owned by one of them is ignored.

use std::fs::File;
use std::io::{self, BufReader, BufWriter};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pixie_index::index::{read_volume, Batch, Stamp};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetNamedSecurityInfoW, SDDL_REVISION_1,
    SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    IsWellKnownSid, SetFileSecurityW, WinBuiltinAdministratorsSid, WinLocalSystemSid,
    DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
    PSECURITY_DESCRIPTOR, PSID,
};

use crate::log;
use crate::shared::Shared;
use crate::usn::ROOT_RECORD;

/// SYSTEM and Administrators only, inherited by the files inside.
const SDDL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";

/// A drive that changed is saved at most this often while running; it is
/// always saved when the service stops.
const SAVE_EVERY: Duration = Duration::from_secs(3600);

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain(Some(0)).collect()
}

pub fn dir() -> PathBuf {
    std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
        .join("Pixie")
        .join("index")
}

fn file(letter: char) -> PathBuf {
    dir().join(format!("{letter}.pixie-index"))
}

/// Creates the folder if needed and (re)applies its SYSTEM-and-Administrators
/// access list, so a folder someone else made first gets locked down too.
fn private_dir() -> io::Result<PathBuf> {
    let d = dir();
    std::fs::create_dir_all(&d)?;
    let sddl: Vec<u16> = SDDL.encode_utf16().chain(Some(0)).collect();
    let path = wide(d.as_os_str());
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: valid NUL-terminated strings; `sd` is freed below.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let ok = SetFileSecurityW(
            path.as_ptr(),
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            sd,
        );
        let e = io::Error::last_os_error();
        LocalFree(sd);
        if ok == 0 {
            return Err(e);
        }
    }
    Ok(d)
}

/// True if SYSTEM or the Administrators group owns `path`.
fn trusted_owner(path: &std::path::Path) -> bool {
    let p = wide(path.as_os_str());
    let mut owner: PSID = std::ptr::null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: valid path; `owner` points into `sd`, which is freed last.
    unsafe {
        let err = GetNamedSecurityInfoW(
            p.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut sd,
        );
        if err != 0 {
            return false;
        }
        let ok = !owner.is_null()
            && (IsWellKnownSid(owner, WinLocalSystemSid) != 0
                || IsWellKnownSid(owner, WinBuiltinAdministratorsSid) != 0);
        LocalFree(sd);
        ok
    }
}

/// The saved entries of drive `letter`, if there is a sound file for it.
pub fn load(letter: char) -> Option<(Stamp, Batch)> {
    let path = file(letter);
    if !path.exists() {
        return None;
    }
    if !trusted_owner(&path) {
        log!(
            "{letter}: ignoring {}: not owned by SYSTEM or Administrators",
            path.display()
        );
        return None;
    }
    let read = File::open(&path)
        .and_then(|f| read_volume(BufReader::with_capacity(1 << 20, f), ROOT_RECORD));
    match read {
        Ok(r) => Some(r),
        Err(e) => {
            log!("{letter}: could not use the saved index ({e})");
            None
        }
    }
}

/// Saves every drive whose entries moved on since its last save: all of
/// them when `force` (the service is stopping), else only drives never
/// saved or last saved over [`SAVE_EVERY`] ago.
pub fn save_due(shared: &Shared, force: bool) {
    let d = match private_dir() {
        Ok(d) => d,
        Err(e) => {
            log!(
                "could not prepare {} for the saved index: {e}",
                dir().display()
            );
            return;
        }
    };
    let count = shared.positions().len();
    for vol in 0..count {
        let t = Instant::now();
        // Lock order: index, then positions. The read lock keeps the
        // journal reader from changing the drive (and its position) while
        // it is written out; searches go on. The write goes to the file
        // cache; flushing to disk happens after the locks are let go.
        let (letter, stamp, written) = {
            let ix = shared.read();
            let positions = shared.positions();
            let Some(p) = positions[vol] else { continue };
            let due = match p.saved {
                None => true,
                Some((usn, _)) if usn == p.stamp.position => false,
                Some((_, at)) => force || at.elapsed() >= SAVE_EVERY,
            };
            if !due {
                continue;
            }
            let tmp = d.join(format!("{}.pixie-index.new", p.letter));
            let written = File::create(&tmp).and_then(|f| {
                let mut w = BufWriter::with_capacity(1 << 20, f);
                ix.save_volume(vol as u8, p.stamp, &mut w)?;
                w.into_inner().map_err(|e| e.into_error())
            });
            (p.letter, p.stamp, written.map(|f| (f, tmp)))
        };
        let done = written.and_then(|(f, tmp)| {
            let r = f
                .sync_all()
                .and_then(|()| std::fs::rename(&tmp, file(letter)));
            if r.is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
            r
        });
        match done {
            Ok(()) => {
                let size = std::fs::metadata(file(letter)).map_or(0, |m| m.len());
                log!(
                    "{letter}: index saved ({} MB) in {:.1} s",
                    size / 1_000_000,
                    t.elapsed().as_secs_f64()
                );
                if let Some(p) = shared.positions()[vol].as_mut() {
                    // Unless the drive was read again from scratch meanwhile.
                    if p.stamp.id == stamp.id {
                        p.saved = Some((stamp.position, Instant::now()));
                    }
                }
            }
            Err(e) => log!("{letter}: could not save the index: {e}"),
        }
    }
}

/// Checks once a minute for drives to save.
pub fn spawn_saver(shared: Arc<Shared>) {
    let _ = std::thread::Builder::new()
        .name("pixie-save".into())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_secs(60));
            save_due(&shared, false);
        });
}

/// Deletes the saved index (when the service is uninstalled).
pub fn remove_all() {
    let _ = std::fs::remove_dir_all(dir());
}
