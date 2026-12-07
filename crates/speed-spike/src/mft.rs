//! Reads every file and folder name of an NTFS volume straight from its
//! Master File Table with FSCTL_ENUM_USN_DATA. No folder walk.
//! Needs an elevated (Administrator) process.

#![cfg_attr(not(windows), allow(dead_code))]

use crate::index::Builder;

/// One USN_RECORD_V2 as the enumeration returns it.
#[derive(Debug, PartialEq)]
pub struct Record {
    pub frn: u64,
    pub parent_frn: u64,
    pub attributes: u32,
    pub name: String,
}

pub const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

/// Parses the records in one output buffer of FSCTL_ENUM_USN_DATA
/// (after its leading 8-byte "next file reference" field).
pub fn parse_records(mut buf: &[u8], mut out: impl FnMut(Record)) {
    let u16_at = |b: &[u8], o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
    let u32_at = |b: &[u8], o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let u64_at = |b: &[u8], o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
    while buf.len() >= 60 {
        let len = u32_at(buf, 0) as usize;
        if len < 60 || len > buf.len() {
            break;
        }
        let rec = &buf[..len];
        if u16_at(rec, 4) == 2 {
            let name_len = u16_at(rec, 56) as usize;
            let name_off = u16_at(rec, 58) as usize;
            if name_off + name_len <= len {
                let units: Vec<u16> = rec[name_off..name_off + name_len]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .collect();
                out(Record {
                    frn: u64_at(rec, 8),
                    parent_frn: u64_at(rec, 16),
                    attributes: u32_at(rec, 52),
                    name: String::from_utf16_lossy(&units),
                });
            }
        }
        buf = &buf[len..];
    }
}

#[cfg(windows)]
pub fn read_volume(drive: char, b: &mut Builder) -> std::io::Result<()> {
    use std::ffi::c_void;
    use std::io::{Error, ErrorKind};

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            security: *mut c_void,
            disposition: u32,
            flags: u32,
            template: isize,
        ) -> isize;
        fn DeviceIoControl(
            handle: isize,
            code: u32,
            in_buf: *const c_void,
            in_size: u32,
            out_buf: *mut c_void,
            out_size: u32,
            returned: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn CloseHandle(handle: isize) -> i32;
    }
    const GENERIC_READ: u32 = 0x8000_0000;
    const FILE_SHARE_READ_WRITE: u32 = 0x1 | 0x2;
    const OPEN_EXISTING: u32 = 3;
    const FSCTL_ENUM_USN_DATA: u32 = 0x0009_00b3;
    const ERROR_HANDLE_EOF: i32 = 38;
    const ERROR_ACCESS_DENIED: i32 = 5;

    #[repr(C)]
    struct MftEnumDataV0 {
        start_frn: u64,
        low_usn: i64,
        high_usn: i64,
    }

    let path: Vec<u16> = format!(r"\\.\{drive}:")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // SAFETY: plain Win32 calls with valid, NUL-terminated input and owned buffers.
    let h = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ_WRITE,
            std::ptr::null_mut(),
            OPEN_EXISTING,
            0,
            0,
        )
    };
    if h == -1 {
        let e = Error::last_os_error();
        if e.raw_os_error() == Some(ERROR_ACCESS_DENIED) {
            return Err(Error::new(
                ErrorKind::PermissionDenied,
                "access denied: run this from a terminal opened with \"Run as administrator\"",
            ));
        }
        return Err(e);
    }

    let mut med = MftEnumDataV0 {
        start_frn: 0,
        low_usn: 0,
        high_usn: i64::MAX,
    };
    let mut out = vec![0u64; 1 << 17]; // 1 MiB, 8-byte aligned
    let result = loop {
        let mut got = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                h,
                FSCTL_ENUM_USN_DATA,
                &med as *const _ as *const c_void,
                std::mem::size_of::<MftEnumDataV0>() as u32,
                out.as_mut_ptr() as *mut c_void,
                (out.len() * 8) as u32,
                &mut got,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            let e = Error::last_os_error();
            if e.raw_os_error() == Some(ERROR_HANDLE_EOF) {
                break Ok(());
            }
            break Err(e);
        }
        if got <= 8 {
            break Ok(());
        }
        // SAFETY: `out` holds `got` initialised bytes written by the call.
        let bytes = unsafe { std::slice::from_raw_parts(out.as_ptr() as *const u8, got as usize) };
        med.start_frn = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        parse_records(&bytes[8..], |r| {
            b.push(
                r.frn,
                r.parent_frn,
                &r.name,
                r.attributes & FILE_ATTRIBUTE_DIRECTORY != 0,
            )
        });
    };
    unsafe { CloseHandle(h) };
    result
}

#[cfg(not(windows))]
pub fn read_volume(_drive: char, _b: &mut Builder) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "reading the MFT works on Windows only; use --dir or --synthetic here",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(frn: u64, parent: u64, attrs: u32, name: &str) -> Vec<u8> {
        let units: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let len = (60 + units.len()).next_multiple_of(8);
        let mut r = vec![0u8; len];
        r[0..4].copy_from_slice(&(len as u32).to_le_bytes());
        r[4..6].copy_from_slice(&2u16.to_le_bytes());
        r[8..16].copy_from_slice(&frn.to_le_bytes());
        r[16..24].copy_from_slice(&parent.to_le_bytes());
        r[52..56].copy_from_slice(&attrs.to_le_bytes());
        r[56..58].copy_from_slice(&(units.len() as u16).to_le_bytes());
        r[58..60].copy_from_slice(&60u16.to_le_bytes());
        r[60..60 + units.len()].copy_from_slice(&units);
        r
    }

    #[test]
    fn parses_usn_records() {
        let mut buf = record(0x1_0000_0000_0041, 5, FILE_ATTRIBUTE_DIRECTORY, "Mirelle");
        buf.extend(record(
            0x2_0000_0000_0042,
            0x1_0000_0000_0041,
            0x20,
            "Lumen é.txt",
        ));
        let mut got = Vec::new();
        parse_records(&buf, |r| got.push(r));
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].name, "Mirelle");
        assert_eq!(got[1].parent_frn, got[0].frn);
        assert_eq!(got[1].name, "Lumen é.txt");
        assert_eq!(got[1].attributes, 0x20);
    }

    #[test]
    fn stops_on_a_truncated_record() {
        let mut buf = record(7, 5, 0, "Cobalt");
        buf.truncate(buf.len() - 4);
        let mut n = 0;
        parse_records(&buf, |_| n += 1);
        assert_eq!(n, 0);
    }
}
