//! Case and accent folding, shared by the index and the query so that
//! `resume` finds `Résumé` and `REPORT` finds `report`.
//!
//! Folding maps one character to one character (the same simple folding
//! nucleo uses), so character positions in a folded name match positions in
//! the original.

use nucleo_matcher::chars::{normalize, to_lower_case};

pub fn fold_char(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_lowercase()
    } else {
        to_lower_case(normalize(c))
    }
}

/// Folds `s` into `out` (cleared first).
pub fn fold_into(s: &str, out: &mut String) {
    out.clear();
    out.extend(s.chars().map(fold_char));
}

pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    fold_into(s, &mut out);
    out
}

/// True when folding `s` changes more than ASCII letter case. Only such
/// names need a stored folded copy; for all others an ASCII
/// case-insensitive comparison on the original bytes is exact.
pub fn needs_folded_copy(s: &str) -> bool {
    !s.is_ascii() && s.chars().any(|c| !c.is_ascii() && fold_char(c) != c)
}

/// One bit per character class: a–z, 0–9, a few symbols, anything else.
/// Computed on folded bytes; ASCII upper case counts as lower case.
pub fn char_mask(bytes: &[u8]) -> u64 {
    let mut m = 0u64;
    for &b in bytes {
        m |= 1 << bit(b.to_ascii_lowercase());
    }
    m
}

fn bit(b: u8) -> u32 {
    match b {
        b'a'..=b'z' => (b - b'a') as u32,
        b'0'..=b'9' => 26 + (b - b'0') as u32,
        b'.' => 36,
        b'_' => 37,
        b'-' => 38,
        b' ' => 39,
        b'\\' | b'/' => 40,
        128.. => 41,
        _ => 42,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_case_and_accents() {
        assert_eq!(fold("Résumé MOONFORGE.txt"), "resume moonforge.txt");
        assert!(needs_folded_copy("Résumé"));
        assert!(!needs_folded_copy("Starfall Notes.PDF"));
        // Already-folded non-ASCII text needs no copy.
        assert!(!needs_folded_copy("星の手帳"));
        assert_eq!(fold("Ärger").chars().count(), "Ärger".chars().count());
    }

    #[test]
    fn mask_ignores_ascii_case() {
        assert_eq!(char_mask(b"ABC"), char_mask(b"abc"));
        assert_ne!(char_mask(b"a"), char_mask(b"b"));
    }
}
