//! Screen size, scale and a one-shot copy of a screen rectangle.

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, SRCCOPY,
    };
    use windows_sys::Win32::UI::HiDpi::{
        GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows_sys::Win32::System::ProcessStatus::EmptyWorkingSet;
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SetWindowDisplayAffinity, SM_CXSCREEN, SM_CYSCREEN, WDA_EXCLUDEFROMCAPTURE,
    };

    /// Leaves the window out of every screen capture (its own included), so
    /// live copies show what is behind it. `raw` is the HWND.
    pub fn exclude_from_capture(raw: u64) -> bool {
        unsafe { SetWindowDisplayAffinity(raw as usize as _, WDA_EXCLUDEFROMCAPTURE) != 0 }
    }

    /// Hands this process's resident pages back to Windows. Task Manager's
    /// number drops; pages touched again come back from the standby list.
    pub fn trim_working_set() {
        unsafe { EmptyWorkingSet(GetCurrentProcess()) };
    }

    pub fn make_dpi_aware() {
        // winit asks for the same awareness later; whoever is first wins.
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    }

    pub fn scale() -> f32 {
        unsafe { GetDpiForSystem() as f32 / 96.0 }
    }

    pub fn size() -> (u32, u32) {
        unsafe { (GetSystemMetrics(SM_CXSCREEN) as u32, GetSystemMetrics(SM_CYSCREEN) as u32) }
    }

    /// Copies a rectangle of the primary screen as RGBA.
    pub fn capture(x: i32, y: i32, width: u32, height: u32) -> Vec<u8> {
        let mut out = vec![0u8; (width * height * 4) as usize];
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            let dc = CreateCompatibleDC(screen);
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if !bitmap.is_null() && !bits.is_null() {
                let old = SelectObject(dc, bitmap);
                BitBlt(dc, 0, 0, width as i32, height as i32, screen, x, y, SRCCOPY | CAPTUREBLT);
                let src = std::slice::from_raw_parts(bits as *const u8, out.len());
                for (o, s) in out.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                    o.copy_from_slice(&[s[2], s[1], s[0], 255]);
                }
                SelectObject(dc, old);
                DeleteObject(bitmap);
            }
            DeleteDC(dc);
            ReleaseDC(std::ptr::null_mut(), screen);
        }
        out
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn make_dpi_aware() {}

    pub fn exclude_from_capture(_raw: u64) -> bool {
        true
    }

    pub fn trim_working_set() {}

    pub fn scale() -> f32 {
        1.0
    }

    pub fn size() -> (u32, u32) {
        (1920, 1080)
    }

    /// No screen copy here: a test pattern instead.
    pub fn capture(_x: i32, _y: i32, width: u32, height: u32) -> Vec<u8> {
        liquid_glass::test_pattern(width, height)
    }
}

pub use imp::*;
