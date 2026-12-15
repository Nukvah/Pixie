//! Starting Pixie when the user signs in.
//!
//! On Windows this is a value named `Pixie` under the user's
//! `Software\Microsoft\Windows\CurrentVersion\Run` registry key; on Linux a
//! `pixie.desktop` file in `~/.config/autostart`. Either way it starts this
//! program with `--background`, so nothing pops up at sign-in.

/// The argument that starts Pixie hidden.
pub const BACKGROUND: &str = "--background";

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "Pixie";

    pub fn enabled() -> bool {
        let (key, name) = (wide(RUN), wide(NAME));
        // SAFETY: null-terminated strings; no data buffer is asked for.
        unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) == ERROR_SUCCESS
        }
    }

    pub fn set(on: bool) -> Result<(), String> {
        let (key, name) = (wide(RUN), wide(NAME));
        let status = if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let command = wide(&format!("\"{}\" {}", exe.display(), super::BACKGROUND));
            // SAFETY: null-terminated strings; the size is in bytes and
            // includes the terminating zero.
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    REG_SZ,
                    command.as_ptr().cast(),
                    (command.len() * 2) as u32,
                )
            }
        } else {
            // SAFETY: null-terminated strings.
            let s = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
            // Already gone is fine.
            if s == windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND {
                ERROR_SUCCESS
            } else {
                s
            }
        };
        if status == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(std::io::Error::from_raw_os_error(status as i32).to_string())
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::PathBuf;

    fn file() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("autostart")
            .join("pixie.desktop")
    }

    pub fn enabled() -> bool {
        file().is_file()
    }

    pub fn set(on: bool) -> Result<(), String> {
        let path = file();
        if !on {
            return match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            };
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=Pixie\nComment=Keyboard-first launcher\nExec=\"{}\" {}\nX-GNOME-Autostart-enabled=true\n",
            exe.display(),
            super::BACKGROUND
        );
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, text).map_err(|e| e.to_string())
    }
}

/// Whether Pixie starts when the user signs in.
pub fn enabled() -> bool {
    imp::enabled()
}

/// Turns starting at sign-in on or off.
pub fn set(on: bool) -> Result<(), String> {
    imp::set(on)
}
