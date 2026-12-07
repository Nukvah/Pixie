//! The named pipe the launcher talks to. Only local, interactive users may
//! connect; the service reads who is asking only to hide other users'
//! profile folders from them.

use std::fs::File;
use std::os::windows::io::FromRawHandle;
use std::sync::Arc;

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    RevertToSelf, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY,
};
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, ImpersonateNamedPipeClient, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};
use windows_sys::Win32::UI::Shell::GetUserProfileDirectoryW;

use crate::log;
use crate::shared::{serve_client, Shared};

/// SYSTEM and Administrators: full control. Interactive users: read data,
/// write data, read attributes, synchronize — enough to talk, not enough
/// to create a pipe instance of their own.
const SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x00100083;;;IU)";

pub fn serve(shared: Arc<Shared>) -> std::io::Result<()> {
    let name: Vec<u16> = pixie_index::proto::PIPE_NAME
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let sddl: Vec<u16> = SDDL.encode_utf16().chain(Some(0)).collect();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: valid NUL-terminated SDDL. `sd` lives as long as the server,
    // which runs until the process ends.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error());
    }
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    let mut first = true;
    log!("listening on {}", pixie_index::proto::PIPE_NAME);
    loop {
        let open_mode = PIPE_ACCESS_DUPLEX
            | if first {
                FILE_FLAG_FIRST_PIPE_INSTANCE
            } else {
                0
            };
        // SAFETY: valid name and security attributes; the handle is owned below.
        let h = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                open_mode,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                32,
                64 * 1024,
                64 * 1024,
                0,
                &sa,
            )
        };
        if h == INVALID_HANDLE_VALUE {
            let e = std::io::Error::last_os_error();
            if first {
                // SAFETY: allocated by the conversion above.
                unsafe { LocalFree(sd) };
                return Err(std::io::Error::new(
                    e.kind(),
                    format!("could not open the pipe (is another indexer running?): {e}"),
                ));
            }
            log!("could not open another pipe instance: {e}");
            std::thread::sleep(std::time::Duration::from_secs(1));
            continue;
        }
        first = false;
        // SAFETY: `h` is a valid pipe handle; blocking call.
        let ok = unsafe { ConnectNamedPipe(h, std::ptr::null_mut()) };
        if ok == 0 && unsafe { GetLastError() } != ERROR_PIPE_CONNECTED {
            unsafe { CloseHandle(h) };
            continue;
        }
        let shared = shared.clone();
        let raw = h as usize;
        std::thread::spawn(move || {
            // SAFETY: we own the connected pipe handle; File closes it.
            let mut pipe = unsafe { File::from_raw_handle(raw as HANDLE) };
            let result = serve_client(&shared, &mut pipe, |_| client_profile(raw as HANDLE));
            if let Err(e) = result {
                log!("connection ended: {e}");
            }
        });
    }
}

/// The connected user's profile folder, e.g. `C:\Users\Mirelle`.
fn client_profile(pipe: HANDLE) -> Option<String> {
    // SAFETY: the pipe is connected and a message has been read, which
    // impersonation requires. Impersonation is undone before returning;
    // if that ever fails the process must not go on as the client.
    unsafe {
        if ImpersonateNamedPipeClient(pipe) == 0 {
            log!(
                "could not identify a client: {}",
                std::io::Error::last_os_error()
            );
            return None;
        }
        let mut token: HANDLE = std::ptr::null_mut();
        let got_token = OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token) != 0;
        if RevertToSelf() == 0 {
            std::process::abort();
        }
        if !got_token {
            log!(
                "could not read a client's identity: {}",
                std::io::Error::last_os_error()
            );
            return None;
        }
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = GetUserProfileDirectoryW(token, buf.as_mut_ptr(), &mut len) != 0;
        CloseHandle(token);
        if !ok {
            log!(
                "could not find a client's profile folder: {}",
                std::io::Error::last_os_error()
            );
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }
}
