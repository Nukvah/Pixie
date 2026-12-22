//! Win32 for the clipboard history: the clipboard listener, pasting into
//! the previous app, monitors and the text caret, and handing focus back.

pub mod clipboard;
pub mod paste;
pub mod screen;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, OpenProcess,
    OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic, IsWindow,
    SetForegroundWindow, ShowWindow, SW_RESTORE,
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
/// Windows refuses SetForegroundWindow to a process that isn't in front, so
/// this joins the input of the thread in front for the call, the usual way
/// for a hotkey app to hand focus over. True when `hwnd` is in front after.
pub fn restore_focus(hwnd: Hwnd) -> bool {
    // SAFETY: the handle is checked with IsWindow first; the input queues
    // are detached again before returning.
    unsafe {
        if hwnd == 0 || IsWindow(hwnd as _) == 0 {
            return false;
        }
        let h = hwnd as _;
        if IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        }
        let fg = GetForegroundWindow();
        let me = GetCurrentThreadId();
        let fg_tid = if fg.is_null() {
            0
        } else {
            GetWindowThreadProcessId(fg, std::ptr::null_mut())
        };
        let attach = fg_tid != 0 && fg_tid != me;
        if attach {
            AttachThreadInput(me, fg_tid, 1);
        }
        BringWindowToTop(h);
        SetForegroundWindow(h);
        if attach {
            AttachThreadInput(me, fg_tid, 0);
        }
        GetForegroundWindow() as Hwnd == hwnd
    }
}

/// True when the process behind `hwnd` runs as administrator and Pixie
/// doesn't: Windows then drops the Ctrl+V that Pixie presses there.
pub fn blocks_paste(hwnd: Hwnd) -> bool {
    fn elevated(process: HANDLE) -> Option<bool> {
        // SAFETY: a stack out-parameter of the size passed; the token is
        // closed before returning.
        unsafe {
            let mut token = std::ptr::null_mut();
            if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
                return None;
            }
            let mut info = TOKEN_ELEVATION { TokenIsElevated: 0 };
            let mut len = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                (&mut info as *mut TOKEN_ELEVATION).cast(),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            );
            CloseHandle(token);
            (ok != 0).then_some(info.TokenIsElevated != 0)
        }
    }
    if hwnd == 0 {
        return false;
    }
    // SAFETY: the pseudo handle needs no closing.
    if elevated(unsafe { GetCurrentProcess() }) != Some(false) {
        return false;
    }
    let mut pid = 0u32;
    // SAFETY: plain queries; the process handle is closed below.
    unsafe {
        GetWindowThreadProcessId(hwnd as _, &mut pid);
        if pid == 0 {
            return false;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let theirs = elevated(process);
        CloseHandle(process);
        // A token Pixie may not even read belongs to an elevated app.
        theirs != Some(false)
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

/// Presses Ctrl+V in `target` once the keys used to paste (Shift from
/// Shift+Enter, say) are up, so the app sees exactly Ctrl+V. Waits at most
/// about half a second for those keys, and as long again for `target` to be
/// in front, asking for it again meanwhile: a Ctrl+V pressed before it is
/// in front would go to whatever window Windows picked after the popup hid.
pub fn paste_soon(target: Hwnd) {
    use std::time::Duration;
    std::thread::spawn(move || {
        for _ in 0..30 {
            if !paste::modifiers_held() {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        if target != 0 {
            for _ in 0..25 {
                if foreground_window() == target || restore_focus(target) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        // A moment for the app to put its caret back.
        std::thread::sleep(Duration::from_millis(40));
        paste::send_ctrl_v();
    });
}
