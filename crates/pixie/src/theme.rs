//! Picking light or dark colours from the Theme setting.
//!
//! With "Follow system" on Windows, the app mode in Personalization >
//! Colours decides: the `AppsUseLightTheme` registry value. It is read again
//! each time the search bar is shown or Settings gets focus, so a change
//! made while Pixie runs shows up the next time it is opened. Elsewhere iced
//! reports the system's colour scheme.

use iced::Task;

use crate::config::Theme;
use crate::{ui, App, Message};

/// Whether the theme setting asks for light colours now.
pub fn is_light(theme: Theme, system_light: bool) -> bool {
    match theme {
        Theme::Dark => false,
        Theme::Light => true,
        Theme::System => system_light,
    }
}

/// Whether the system's apps use light colours; `None` when unknown.
#[cfg(windows)]
pub fn system_light() -> Option<bool> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = wide("AppsUseLightTheme");
    let mut value: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: null-terminated strings and a DWORD-sized out buffer whose
    // size is passed along.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    (status == ERROR_SUCCESS).then_some(value != 0)
}

#[cfg(not(windows))]
pub fn system_light() -> Option<bool> {
    None
}

/// Re-reads the system's mode (on Windows) and switches colours if the
/// result differs from what is drawn now. Re-tints the blur when it does.
pub fn refresh(app: &mut App) -> Task<Message> {
    if app.theme == Theme::System {
        if let Some(light) = system_light() {
            app.system_light = light;
        }
    }
    apply(app)
}

/// Draws with the colours the setting asks for; re-tints the search bar's
/// blur when they change.
pub fn apply(app: &mut App) -> Task<Message> {
    let light = is_light(app.theme, app.system_light);
    if light == ui::is_light() {
        return Task::none();
    }
    ui::set_light(light);
    iced::window::run(app.window, ui::setup_window).map(Message::Ready)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follow_system_uses_the_system_mode() {
        assert!(!is_light(Theme::Dark, true));
        assert!(is_light(Theme::Light, false));
        assert!(is_light(Theme::System, true));
        assert!(!is_light(Theme::System, false));
    }
}
