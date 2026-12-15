//! `pixie --quit`: asks a running Pixie to quit and waits until it has, so
//! the installer can replace `pixie.exe` while Pixie runs.
//!
//! A running Pixie holds the named mutex `Local\PixieRunning` for as long as
//! it lives and waits on the named event `Local\PixieQuit`. `--quit` sets the
//! event and then waits for the mutex, which Windows hands over when the last
//! Pixie has exited. "Local" names belong to the signed-in session, so a
//! Pixie in another user's session is left alone.

/// The argument that asks a running Pixie to quit.
pub const QUIT: &str = "--quit";

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        CreateEventW, CreateMutexW, OpenEventW, OpenMutexW, ResetEvent, SetEvent,
        WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE, SYNCHRONIZATION_SYNCHRONIZE,
    };

    const EVENT: &str = r"Local\PixieQuit";
    const MUTEX: &str = r"Local\PixieRunning";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Marks this process as a running Pixie and calls `on_quit` (on another
    /// thread) when `pixie --quit` asks it to quit.
    pub fn listen(on_quit: impl FnOnce() + Send + 'static) {
        let (event, mutex) = (wide(EVENT), wide(MUTEX));
        // SAFETY: null-terminated names, no security attributes. The handles
        // are never closed: they belong to the process until it ends, and
        // the mutex is released by Windows then.
        let (ev, _running) = unsafe {
            (
                CreateEventW(std::ptr::null(), 1, 0, event.as_ptr()),
                CreateMutexW(std::ptr::null(), 1, mutex.as_ptr()),
            )
        };
        if ev.is_null() {
            return;
        }
        // A quit left over from an earlier run is not for this one.
        // SAFETY: a valid event handle.
        unsafe { ResetEvent(ev) };
        let ev = ev as usize;
        std::thread::spawn(move || {
            // SAFETY: the handle stays open for the life of the process.
            if unsafe { WaitForSingleObject(ev as _, INFINITE) } == WAIT_OBJECT_0 {
                on_quit();
            }
        });
    }

    /// Asks every Pixie in this session to quit and waits up to `secs`
    /// seconds until they have. True when none is running any more.
    pub fn quit_running(secs: u32) -> bool {
        let (event, mutex) = (wide(EVENT), wide(MUTEX));
        // SAFETY: null-terminated names; handles are closed below.
        unsafe {
            let running = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, mutex.as_ptr());
            if running.is_null() {
                return true;
            }
            let ev = OpenEventW(EVENT_MODIFY_STATE, 0, event.as_ptr());
            if !ev.is_null() {
                SetEvent(ev);
                CloseHandle(ev);
            }
            // Owned once the Pixie holding it has exited.
            let w = WaitForSingleObject(running, secs * 1000);
            CloseHandle(running);
            w == WAIT_OBJECT_0 || w == WAIT_ABANDONED
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn listen(_on_quit: impl FnOnce() + Send + 'static) {}

    pub fn quit_running(_secs: u32) -> bool {
        true
    }
}

pub use imp::{listen, quit_running};
