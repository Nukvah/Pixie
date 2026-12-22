//! Offering to remove Wisp, the app the clipboard history began as. Both
//! want Alt+V, so with Wisp still running Pixie's clips hotkey can't work.
//!
//! This is done by Pixie and not by its installer: Wisp is installed for one
//! user, while Pixie's setup runs as administrator (maybe as another
//! account) and, in an update, without asking anything. Pixie runs as the
//! signed-in user, and by the time Wisp goes its clips have been copied.

/// The setting that remembers the question was answered: it is asked once.
const ASKED: &str = "wisp_asked";

/// An installed Wisp.
pub struct Wisp {
    uninstaller: std::path::PathBuf,
}

/// Asks once whether to remove an installed Wisp. After a yes Wisp has been
/// closed, so its history can be copied whole, and the caller removes it
/// with [`Wisp::uninstall`].
pub fn offer() -> Option<Wisp> {
    if crate::config::has_setting(ASKED) {
        return None;
    }
    let wisp = imp::find()?;
    let yes = imp::ask();
    if let Err(e) = crate::config::save_all(&[(ASKED, "on".to_string())]) {
        eprintln!("pixie: could not save the answer about Wisp: {e}");
    }
    if !yes {
        return None;
    }
    imp::quit(&wisp);
    Some(wisp)
}

impl Wisp {
    /// Runs Wisp's own uninstaller. Silent, it leaves Wisp's clips and
    /// settings folder in place.
    pub fn uninstall(&self) -> Result<(), String> {
        imp::uninstall(self)
    }
}

/// The program in an `UninstallString`: a quoted path, maybe with arguments.
#[cfg(any(windows, test))]
fn program(command: &str) -> Option<&str> {
    let command = command.trim();
    let path = match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => command,
    };
    (!path.is_empty()).then_some(path)
}

#[cfg(windows)]
mod imp {
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDYES, MB_ICONQUESTION, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO,
    };

    use super::Wisp;

    /// Where Wisp's setup (Inno Setup, per user) registers its uninstaller.
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{6F1C2B7E-4A3D-4E8B-9C51-2D7A9E0B5F14}_is1";

    const QUESTION: &str = "Wisp's clipboard history is now part of Pixie, and both apps use the same hotkey.\n\n\
        Uninstall Wisp now? If Pixie has no clipboard history yet, it copies your clips, clip sets and settings \
        from Wisp first. Wisp's own data folder is kept.";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn find() -> Option<Wisp> {
        let (key, name) = (wide(KEY), wide("UninstallString"));
        let mut buf = [0u16; 1024];
        let mut bytes = std::mem::size_of_val(&buf) as u32;
        // SAFETY: null-terminated strings, and the buffer's size in bytes.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let command = String::from_utf16_lossy(&buf[..len]);
        let uninstaller = PathBuf::from(super::program(&command)?);
        uninstaller.is_file().then_some(Wisp { uninstaller })
    }

    pub fn ask() -> bool {
        let (text, title) = (wide(QUESTION), wide("Pixie"));
        // SAFETY: null-terminated strings, no owner window.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND | MB_TOPMOST,
            ) == IDYES
        }
    }

    /// Closes a running Wisp and waits until it has (10 s at most).
    pub fn quit(wisp: &Wisp) {
        let exe = wisp.uninstaller.with_file_name("wisp.exe");
        if let Err(e) = Command::new(exe).arg("--quit").status() {
            eprintln!("pixie: could not close Wisp: {e}");
        }
    }

    pub fn uninstall(wisp: &Wisp) -> Result<(), String> {
        let status = Command::new(&wisp.uninstaller)
            .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
            .status()
            .map_err(|e| e.to_string())?;
        // The uninstaller works from a copy of itself; it is done when
        // Windows no longer lists Wisp.
        let start = Instant::now();
        while find().is_some() {
            if !status.success() || start.elapsed() > Duration::from_secs(30) {
                return Err("its uninstaller didn't finish".into());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Wisp;

    pub fn find() -> Option<Wisp> {
        None
    }

    pub fn ask() -> bool {
        false
    }

    pub fn quit(_: &Wisp) {}

    pub fn uninstall(wisp: &Wisp) -> Result<(), String> {
        Err(format!("{} can't run here", wisp.uninstaller.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::program;

    #[test]
    fn finds_the_uninstaller_in_its_command() {
        let path = r"C:\Apps\Wisp\unins000.exe";
        assert_eq!(program(&format!("\"{path}\"")), Some(path));
        assert_eq!(program(&format!("\"{path}\" /SILENT")), Some(path));
        assert_eq!(program(path), Some(path));
        assert_eq!(program(""), None);
        assert_eq!(program("\"\""), None);
    }
}
