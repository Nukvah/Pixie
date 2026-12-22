//! Reading text files that were copied, to compare them.

use std::io::Read;
use std::path::Path;

/// Larger files aren't compared.
const MAX_BYTES: u64 = 20 * 1024 * 1024;

/// Whether Compare is worth offering for this file: it isn't a folder and
/// doesn't look like something else than text. A file that can't be read
/// counts, so that picking Compare says why.
pub fn maybe_text(path: &Path) -> bool {
    if path.is_dir() {
        return false;
    }
    let mut start = Vec::new();
    match std::fs::File::open(path).and_then(|f| f.take(4096).read_to_end(&mut start)) {
        Ok(_) => is_text(&start),
        Err(_) => true,
    }
}

/// The file's text, or a sentence that says why there is none.
pub fn read(path: &Path) -> Result<String, String> {
    let name = name(path);
    let failed = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => {
            format!("Couldn't find “{name}”. It was moved, renamed or deleted.")
        }
        _ => format!("Couldn't read “{name}”: {e}"),
    };
    let file = std::fs::File::open(path).map_err(failed)?;
    let mut bytes = Vec::new();
    // One byte more than allowed shows that there is more.
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!(
            "“{name}” is too large to compare (more than 20 MB)."
        ));
    }
    if !is_text(&bytes) {
        return Err(format!("“{name}” isn't a text file."));
    }
    Ok(decode(&bytes))
}

pub fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Text has no zero bytes, except in UTF-16, which starts with a mark.
fn is_text(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) || !bytes.contains(&0)
}

/// UTF-8, UTF-16 with its mark, or the system's older encoding.
fn decode(bytes: &[u8]) -> String {
    let utf16 = |unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| unit(pair))
            .collect();
        String::from_utf16_lossy(&units)
    };
    if bytes.starts_with(&[0xff, 0xfe]) {
        return utf16(u16::from_le_bytes);
    }
    if bytes.starts_with(&[0xfe, 0xff]) {
        return utf16(u16::from_be_bytes);
    }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => decode_ansi(bytes),
    }
}

/// The code page Windows uses for programs without Unicode, in which older
/// text files are written.
#[cfg(windows)]
fn decode_ansi(bytes: &[u8]) -> String {
    use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_ACP};
    let len = bytes.len() as i32; // At most MAX_BYTES.
                                  // SAFETY: the input's length is passed along; without a buffer the call
                                  // only counts.
    let n = unsafe { MultiByteToWideChar(CP_ACP, 0, bytes.as_ptr(), len, std::ptr::null_mut(), 0) };
    let mut wide = vec![0u16; n.max(0) as usize];
    // SAFETY: the buffer has room for the `n` units just counted.
    let n = unsafe { MultiByteToWideChar(CP_ACP, 0, bytes.as_ptr(), len, wide.as_mut_ptr(), n) };
    String::from_utf16_lossy(&wide[..n.max(0) as usize])
}

/// Elsewhere: Latin-1.
#[cfg(not(windows))]
fn decode_ansi(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_what_notepad_writes() {
        assert_eq!(decode("Mirelle ő".as_bytes()), "Mirelle ő");
        assert_eq!(decode(b"\xef\xbb\xbfStarfall"), "Starfall");
        assert_eq!(decode(b"\xff\xfeS\0t\0"), "St");
        assert_eq!(decode(b"\xfe\xff\0S\0t"), "St");
        // An older encoding: which letter it is depends on the system.
        assert_eq!(decode(b"caf\xe9!").chars().count(), 5);
        assert!(is_text(b"\xff\xfeS\0"));
        assert!(!is_text(b"PK\x03\x04\0\0"));
    }
}
