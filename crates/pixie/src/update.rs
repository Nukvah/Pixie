//! Updates for the installed Pixie on Windows.
//!
//! 20 seconds after start, and then once a day, Pixie fetches `latest.json`
//! and `latest.json.sig` from the newest published GitHub release
//! (packaging/update/latest.py writes them). The manifest is signed with
//! Ed25519 and its public key is built in here, so a changed manifest is
//! refused; the manifest in turn names the installer's size and SHA-256.
//! Nothing about the user is sent: the requests are plain downloads.
//!
//! A newer installer is downloaded in the background into
//! `%LOCALAPPDATA%\pixie\updates` (Pixie's setup is a few MB). When the user
//! picks "Restart to update", it runs as `setup.exe /S /RELAUNCH`: Windows
//! asks once for administrator rights (the indexer service needs them), the
//! installer replaces Pixie and the service, and starts Pixie again.
//!
//! Only a copy installed in `Program Files\Pixie` updates itself; one run
//! from a build folder has nothing to replace.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The version this program is.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where the newest published release keeps its manifest. `PIXIE_UPDATE_URL`
/// replaces the folder (test aid: a local server with a test manifest and
/// `PIXIE_UPDATE_KEY`).
#[cfg_attr(not(windows), allow(dead_code))]
const RELEASES: &str = "https://github.com/Nukvah/Pixie/releases/latest/download/";

/// Ed25519 public key of the release signing key (repository secret
/// UPDATE_SIGNING_KEY).
#[cfg_attr(not(windows), allow(dead_code))]
const PUBLIC_KEY: [u8; 32] = [
    0x06, 0xb3, 0x17, 0xce, 0x1b, 0xbf, 0xc7, 0x5a, 0xfa, 0xdd, 0x94, 0x91, 0xbe, 0x82, 0x40, 0x5f,
    0x38, 0xba, 0x5e, 0x24, 0xf1, 0x62, 0xd8, 0x0c, 0xd3, 0xee, 0xee, 0x51, 0x29, 0x55, 0x19, 0xd6,
];

/// How long after start the first check waits, and how often to check.
const FIRST_CHECK: Duration = Duration::from_secs(20);
const EVERY: u64 = 24 * 3600;

/// What the updater is doing, as Settings and the search bar show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Nothing checked yet in this run.
    Idle,
    Checking,
    Downloading {
        version: String,
        percent: u8,
    },
    /// Downloaded and checked; "Restart to update" installs it.
    Ready(Ready),
    UpToDate,
    Failed(String),
    /// This copy doesn't update itself (not installed, or not Windows).
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ready {
    pub version: String,
    pub notes: Vec<String>,
    pub path: PathBuf,
    pub sha256: String,
}

/// Whether this copy of Pixie can update itself.
pub fn supported() -> bool {
    if !cfg!(windows) {
        return false;
    }
    if std::env::var_os("PIXIE_UPDATE_URL").is_some() {
        return true;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    exe.parent().is_some_and(|d| same_dir(d, &program_dir()))
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    norm(a) == norm(b)
}

/// `C:\Program Files\Pixie`, where the installer puts Pixie.
pub fn program_dir() -> PathBuf {
    // ProgramW6432 is the 64-bit folder also when asked from a 32-bit process.
    std::env::var_os("ProgramW6432")
        .or_else(|| std::env::var_os("ProgramFiles"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"))
        .join("Pixie")
}

#[cfg(windows)]
fn downloads_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("pixie")
        .join("updates")
}

/// "1.10.2" → (1, 10, 2, true). A suffix ("-rc1") counts as older than the
/// plain version.
fn parse(v: &str) -> Option<(u64, u64, u64, bool)> {
    let v = v.trim().trim_start_matches('v');
    let (core, plain) = match v.split_once('-') {
        Some((c, _)) => (c, false),
        None => (v, true),
    };
    let mut it = core.split('.').map(|p| p.parse::<u64>().ok());
    let a = it.next()??;
    let b = it.next().unwrap_or(Some(0))?;
    let c = it.next().unwrap_or(Some(0))?;
    Some((a, b, c, plain))
}

/// `candidate` is a later version than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse(candidate), parse(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// "1.1.0" → "1.1", "1.1.2" stays: how versions are shown.
pub fn short(v: &str) -> &str {
    v.strip_suffix(".0")
        .filter(|s| s.contains('.'))
        .unwrap_or(v)
}

/// What the updater keeps between runs, in `update.txt` in Pixie's config
/// folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memo {
    /// Last successful check, Unix seconds.
    pub last_check: u64,
    /// The version that last ran, to say "Updated to …" once.
    pub seen: String,
}

impl Memo {
    fn path() -> PathBuf {
        crate::config::dir().join("update.txt")
    }

    pub fn load() -> Memo {
        Memo::parse(&std::fs::read_to_string(Memo::path()).unwrap_or_default())
    }

    fn parse(text: &str) -> Memo {
        let mut m = Memo::default();
        for line in text.lines() {
            match line.split_once('=').map(|(k, v)| (k.trim(), v.trim())) {
                Some(("last_check", v)) => m.last_check = v.parse().unwrap_or(0),
                Some(("seen", v)) => m.seen = v.to_string(),
                _ => {}
            }
        }
        m
    }

    pub fn save(&self) {
        let _ = std::fs::create_dir_all(crate::config::dir());
        let _ = std::fs::write(
            Memo::path(),
            format!("last_check = {}\nseen = {}\n", self.last_check, self.seen),
        );
    }
}

/// Run once at start: the version Pixie was just updated to, if it was.
pub fn just_updated() -> Option<String> {
    let mut memo = Memo::load();
    if memo.seen == VERSION {
        return None;
    }
    let updated = (!memo.seen.is_empty() && is_newer(VERSION, &memo.seen)).then(|| VERSION.into());
    memo.seen = VERSION.into();
    memo.save();
    updated
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The background checker. Dropping it stops nothing: the thread sleeps
/// until the program ends.
pub struct Updater {
    wake: mpsc::Sender<bool>,
    on: Arc<AtomicBool>,
}

impl Updater {
    /// Starts the checker thread; `report` is called with every new state.
    pub fn start(on: bool, report: impl Fn(State) + Send + 'static) -> Updater {
        let (wake, rx) = mpsc::channel::<bool>();
        let on = Arc::new(AtomicBool::new(on));
        let enabled = on.clone();
        std::thread::spawn(move || {
            // A first look after start, then whenever a day has passed
            // (looked at hourly, so a sleeping laptop catches up).
            let mut wait = FIRST_CHECK;
            let mut have: Option<Ready> = None;
            loop {
                let forced = match rx.recv_timeout(wait) {
                    Ok(forced) => forced,
                    Err(mpsc::RecvTimeoutError::Timeout) => false,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                };
                wait = Duration::from_secs(3600);
                let due = now().saturating_sub(Memo::load().last_check) >= EVERY;
                if !forced && !(due && enabled.load(Ordering::Relaxed)) {
                    continue;
                }
                report(State::Checking);
                let state = check(&mut have, &report);
                report(state);
            }
        });
        Updater { wake, on }
    }

    /// Check at once, whether a day has passed or not.
    pub fn check_now(&self) {
        let _ = self.wake.send(true);
    }

    /// Turns the daily check on or off; on also checks if one is due.
    pub fn set_on(&self, on: bool) {
        self.on.store(on, Ordering::Relaxed);
        if on {
            let _ = self.wake.send(false);
        }
    }
}

#[cfg(windows)]
fn check(have: &mut Option<Ready>, report: &impl Fn(State)) -> State {
    let manifest = match net::fetch() {
        Ok(m) => m,
        Err(e) => return State::Failed(e),
    };
    let mut memo = Memo::load();
    memo.last_check = now();
    memo.save();
    if !is_newer(&manifest.version, VERSION) {
        net::clean(&downloads_dir(), None);
        return State::UpToDate;
    }
    if let Some(r) = have.as_ref().filter(|r| r.version == manifest.version) {
        return State::Ready(r.clone());
    }
    let version = manifest.version.clone();
    report(State::Downloading {
        version: version.clone(),
        percent: 0,
    });
    let last = std::cell::Cell::new(0u8);
    let dir = downloads_dir();
    let got = net::download(&manifest.windows, &dir, |done, total| {
        let p = (done * 100 / total.max(1)).min(100) as u8;
        if p != last.get() {
            last.set(p);
            report(State::Downloading {
                version: version.clone(),
                percent: p,
            });
        }
    });
    match got {
        Ok(path) => {
            net::clean(&dir, Some(&path));
            let ready = Ready {
                version,
                notes: manifest.notes,
                path,
                sha256: manifest.windows.sha256,
            };
            *have = Some(ready.clone());
            State::Ready(ready)
        }
        Err(e) => State::Failed(e),
    }
}

#[cfg(not(windows))]
fn check(_: &mut Option<Ready>, _: &impl Fn(State)) -> State {
    State::Unsupported
}

/// Starts the downloaded installer silently; Windows asks for
/// administrator rights first. On success Pixie should quit at once: the
/// installer waits for it and starts the new version.
#[cfg(windows)]
pub fn install(ready: &Ready) -> Result<(), String> {
    // The file sits in a folder the user can write to: check it once more
    // right before it runs with administrator rights.
    match net::sha256_file(&ready.path) {
        Ok(h) if h.eq_ignore_ascii_case(&ready.sha256) => {}
        _ => return Err("The downloaded update changed on disk. Check again.".into()),
    }
    net::run_elevated(&ready.path, "/S /RELAUNCH")
}

#[cfg(not(windows))]
pub fn install(_: &Ready) -> Result<(), String> {
    Err("Updates are only installed on Windows".into())
}

#[cfg(windows)]
mod net {
    use std::io::{Read, Write};
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use serde::Deserialize;
    use sha2::{Digest, Sha256};

    use super::{PUBLIC_KEY, RELEASES, VERSION};

    #[derive(Debug, Deserialize)]
    pub struct Manifest {
        pub version: String,
        /// A few short lines: what's new.
        #[serde(default)]
        pub notes: Vec<String>,
        pub windows: Asset,
    }

    #[derive(Debug, Deserialize)]
    pub struct Asset {
        pub url: String,
        pub size: u64,
        pub sha256: String,
    }

    fn agent(timeout: u64) -> ureq::Agent {
        use ureq::tls::{TlsConfig, TlsProvider};
        ureq::Agent::config_builder()
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::NativeTls)
                    .build(),
            )
            .user_agent(format!("Pixie/{VERSION}"))
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_global(Some(Duration::from_secs(timeout)))
            .build()
            .into()
    }

    fn base_url() -> String {
        std::env::var("PIXIE_UPDATE_URL").unwrap_or_else(|_| RELEASES.into())
    }

    fn public_key() -> [u8; 32] {
        use base64::Engine;
        std::env::var("PIXIE_UPDATE_KEY")
            .ok()
            .and_then(|k| {
                base64::engine::general_purpose::STANDARD
                    .decode(k.trim())
                    .ok()
            })
            .and_then(|k| k.try_into().ok())
            .unwrap_or(PUBLIC_KEY)
    }

    /// Checks the manifest's signature and reads it.
    pub fn verify(json: &[u8], sig_b64: &str, key: &[u8; 32]) -> Result<Manifest, String> {
        use base64::Engine;
        use ed25519_dalek::{Signature, VerifyingKey};
        let sig = base64::engine::general_purpose::STANDARD
            .decode(sig_b64.trim())
            .map_err(|_| "the update's signature is unreadable")?;
        let sig =
            Signature::from_slice(&sig).map_err(|_| "the update's signature is unreadable")?;
        VerifyingKey::from_bytes(key)
            .and_then(|k| k.verify_strict(json, &sig))
            .map_err(|_| "the update's signature does not match")?;
        serde_json::from_slice(json)
            .map_err(|e| format!("the update's manifest is unreadable: {e}"))
    }

    fn net_error(e: ureq::Error) -> String {
        match e {
            ureq::Error::StatusCode(404) => "no release is published yet".into(),
            ureq::Error::StatusCode(c) => format!("GitHub answered {c}"),
            ureq::Error::Io(e) => format!("no connection ({e})"),
            e => e.to_string(),
        }
    }

    /// Fetches and checks the newest release's manifest. Blocks.
    pub fn fetch() -> Result<Manifest, String> {
        let base = base_url();
        let agent = agent(30);
        let get = |name: &str| -> Result<Vec<u8>, String> {
            agent
                .get(format!("{base}{name}"))
                .call()
                .map_err(net_error)?
                .body_mut()
                .read_to_vec()
                .map_err(net_error)
        };
        let json = get("latest.json")?;
        let sig = get("latest.json.sig")?;
        verify(&json, &String::from_utf8_lossy(&sig), &public_key())
    }

    /// Downloads `asset` into `dir`, checking size and SHA-256.
    /// `progress(done, total)` is called as it goes. Blocks.
    pub fn download(
        asset: &Asset,
        dir: &Path,
        progress: impl Fn(u64, u64),
    ) -> Result<PathBuf, String> {
        let name = asset
            .url
            .rsplit('/')
            .next()
            .filter(|n| !n.is_empty())
            .unwrap_or("pixie-setup.exe");
        // Only a plain file name, so a manifest can't point the download
        // outside `dir`.
        if name.contains(['\\', ':', '/']) || name.starts_with('.') || !name.ends_with(".exe") {
            return Err("odd file name in the update's manifest".into());
        }
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let path = dir.join(name);
        if sha256_file(&path).is_ok_and(|h| h.eq_ignore_ascii_case(&asset.sha256)) {
            return Ok(path);
        }
        let part = dir.join(format!("{name}.part"));
        let result = (|| {
            let resp = agent(600).get(&asset.url).call().map_err(net_error)?;
            let mut body = resp.into_body().into_reader();
            let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
            let mut buf = vec![0u8; 1 << 16];
            let mut done = 0u64;
            loop {
                let n = body.read(&mut buf).map_err(|e| e.to_string())?;
                if n == 0 {
                    break;
                }
                done += n as u64;
                if done > asset.size {
                    return Err("the download is larger than the manifest says".to_string());
                }
                file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                progress(done, asset.size);
            }
            file.sync_all().map_err(|e| e.to_string())
        })();
        if let Err(e) = result {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
        let hash = sha256_file(&part).map_err(|e| e.to_string())?;
        if !hash.eq_ignore_ascii_case(&asset.sha256) {
            let _ = std::fs::remove_file(&part);
            return Err("the download does not match the signed manifest".into());
        }
        std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
        Ok(path)
    }

    pub fn sha256_file(path: &Path) -> std::io::Result<String> {
        let mut f = std::fs::File::open(path)?;
        let mut h = Sha256::new();
        std::io::copy(&mut f, &mut h)?;
        Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
    }

    /// Removes downloads of other versions and unfinished ones.
    pub fn clean(dir: &Path, keep: Option<&Path>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            if keep != Some(e.path().as_path()) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    /// Runs a program with administrator rights; Windows asks the user.
    pub fn run_elevated(path: &Path, args: &str) -> Result<(), String> {
        use windows_sys::Win32::Foundation::{GetLastError, ERROR_CANCELLED};
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
        let (verb, file, params) = (wide("runas"), wide(&path.to_string_lossy()), wide(args));
        // SAFETY: null-terminated strings that outlive the call.
        let r = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                params.as_ptr(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        } as isize;
        if r > 32 {
            return Ok(());
        }
        // SAFETY: no arguments.
        if unsafe { GetLastError() } == ERROR_CANCELLED {
            Err("The update needs your OK in the Windows prompt. Nothing was changed.".into())
        } else {
            Err(format!("Couldn't start the update (error {r})."))
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use ed25519_dalek::{Signer, SigningKey};

        #[test]
        fn signature_is_checked() {
            let key = SigningKey::from_bytes(&[7u8; 32]);
            let json = br#"{"version":"9.0.0","notes":["Faster"],"windows":{"url":"u","size":1,"sha256":"00"}}"#;
            use base64::Engine;
            let sig = base64::engine::general_purpose::STANDARD.encode(key.sign(json).to_bytes());
            let public = key.verifying_key().to_bytes();
            let m = verify(json, &sig, &public).unwrap();
            assert_eq!(m.version, "9.0.0");
            assert_eq!(m.notes, ["Faster"]);
            let mut changed = json.to_vec();
            changed[13] = b'8';
            assert!(verify(&changed, &sig, &public).is_err());
            assert!(
                verify(json, &sig, &PUBLIC_KEY).is_err(),
                "the release key refuses it"
            );
            assert!(verify(json, "not base64!", &public).is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare() {
        assert!(is_newer("1.1.0", "1.0.0"));
        assert!(is_newer("v1.10", "1.9.9"));
        assert!(is_newer("2.0", "1.99.1"));
        assert!(!is_newer("1.0.0", "1.0.0"));
        assert!(!is_newer("1.1.0-rc1", "1.1.0"));
        assert!(is_newer("1.1.0", "1.1.0-rc1"));
        assert!(!is_newer("nonsense", "1.0.0"));
    }

    #[test]
    fn short_versions() {
        assert_eq!(short("1.0.0"), "1.0");
        assert_eq!(short("1.1.0"), "1.1");
        assert_eq!(short("1.1.2"), "1.1.2");
        assert_eq!(short("1.0"), "1.0");
    }

    #[test]
    fn memo_round_trips() {
        let m = Memo::parse("last_check = 1700000000\nseen = 1.0.0\njunk\n");
        assert_eq!(m.last_check, 1_700_000_000);
        assert_eq!(m.seen, "1.0.0");
        assert_eq!(Memo::parse(""), Memo::default());
    }
}
