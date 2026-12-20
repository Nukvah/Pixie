//! Win32 for the clipboard history: the clipboard listener, pasting into
//! the previous app, monitors and the text caret, and handing focus back.

pub mod clipboard;
pub mod paste;
pub mod screen;

use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, IsWindow, SetForegroundWindow,
};

/// A window handle passed around as an integer, so it is `Send` and `Copy`.
pub type Hwnd = isize;

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn foreground_window() -> Hwnd {
    // SAFETY: no arguments; returns a handle or null.
    unsafe { GetForegroundWindow() as Hwnd }
}

/// True when `hwnd` belongs to this process (one of Pixie's own windows).
pub fn is_own_window(hwnd: Hwnd) -> bool {
    if hwnd == 0 {
        return false;
    }
    let mut pid = 0u32;
    // SAFETY: plain query with a stack out-parameter.
    unsafe { GetWindowThreadProcessId(hwnd as _, &mut pid) };
    // SAFETY: no arguments.
    pid != 0 && pid == unsafe { GetCurrentProcessId() }
}

/// Give focus back to the window that was active before the popup opened.
pub fn restore_focus(hwnd: Hwnd) {
    // SAFETY: the handle is checked with IsWindow first.
    if hwnd != 0 && unsafe { IsWindow(hwnd as _) } != 0 {
        unsafe { SetForegroundWindow(hwnd as _) };
    }
}

/// Puts the popup where `style` says: on the monitor of the caret or the
/// pointer (at the cursor), else of the window that was in front.
pub fn place(w: &dyn iced::window::Window, style: pixie_clips::PopupStyle, previous: Hwnd) {
    use raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER};
    let Ok(RawWindowHandle::Win32(handle)) = w.window_handle().map(|h| h.as_raw()) else {
        return;
    };
    let anchor = match style {
        pixie_clips::PopupStyle::BeamCursor => screen::caret_pos().or_else(screen::cursor_pos),
        _ => None,
    };
    let monitor = anchor
        .and_then(screen::monitor_at)
        .or_else(|| screen::monitor_of_window(previous))
        .or_else(|| screen::cursor_pos().and_then(screen::monitor_at));
    let Some(m) = monitor else { return };
    let r = pixie_clips::popup_rect(style, m.bounds, m.work, anchor, m.scale);
    // SAFETY: our own window, a plain move and resize.
    unsafe {
        SetWindowPos(
            handle.hwnd.get() as _,
            std::ptr::null_mut(),
            r.x,
            r.y,
            r.w,
            r.h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// Presses Ctrl+V once the keys used to paste (Shift from Shift+Enter, say)
/// are up, so the app sees exactly Ctrl+V. Waits at most about half a
/// second, then a moment more for the app to take focus back.
pub fn paste_soon() {
    std::thread::spawn(|| {
        for _ in 0..30 {
            if !paste::modifiers_held() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
        paste::send_ctrl_v();
    });
}
