//! One wrong letter: finding `raport` in `report.pdf`, `invocie` in
//! `invoice.pdf` and `lumne` in `Lumen`.
//!
//! Fuzzy matching already forgives a missing letter (`reprt` is in
//! `report`), so a word that does not match at all has a letter too many,
//! a letter wrong or two letters swapped. Such a word matches a name when
//! some part of the name is one of those edits away from it.
//!
//! A typed letter never stands for a space, dot, dash or other mark in the
//! name: `mainrs` is `main.rs` with the dot left out, not `main_s` with
//! a wrong letter.
//!
//! Words are compared as bytes. Both sides are folded the same way (case
//! and accents, see pixie-index `fold`), so `Résumé` is `resume` and a
//! wrong ASCII letter is one edit.

/// Shorter words are left alone: with one letter free, three letters
/// would match two-letter pieces of almost every name.
pub const MIN_LEN: usize = 4;
/// Longer words don't fit the 64-bit state and are left alone too.
pub const MAX_LEN: usize = 63;

/// A typed word, ready to be looked for with one wrong letter.
///
/// The search is bit-parallel (Wu and Manber's `agrep`, with Hyyrö's step
/// for swapped letters): one pass over the name, a few bit operations per
/// byte, so millions of names can be checked per keystroke.
#[derive(Clone)]
pub struct Typo {
    word: Vec<u8>,
    /// Per byte value, the positions in the word that hold it.
    masks: Box<[u64; 256]>,
}

impl Typo {
    /// `None` for words outside [`MIN_LEN`]`..=`[`MAX_LEN`]. `word` must be
    /// folded (lower case).
    pub fn new(word: &[u8]) -> Option<Typo> {
        if !(MIN_LEN..=MAX_LEN).contains(&word.len()) {
            return None;
        }
        let mut masks = Box::new([0u64; 256]);
        for (j, &b) in word.iter().enumerate() {
            masks[b as usize] |= 1 << j;
        }
        Some(Typo {
            word: word.to_vec(),
            masks,
        })
    }

    pub fn word(&self) -> &[u8] {
        &self.word
    }

    /// Is the word somewhere in `hay` with at most one wrong letter?
    /// When `fold_ascii` is set, ASCII letters in `hay` match either case
    /// (`hay` was not folded).
    pub fn is_in(&self, hay: &[u8], fold_ascii: bool) -> bool {
        let last = 1u64 << (self.word.len() - 1);
        // Bit j of r0 (r1): the word's first j+1 letters end here with no
        // (at most one) mistake. Before the first byte, the word's first
        // letter may already be the extra one.
        let (mut r0, mut r1) = (0u64, 1u64);
        // r0 one byte earlier, and the byte before this one.
        let (mut r0_prev, mut prev) = (0u64, 0u64);
        for &b in hay {
            let b = if fold_ascii {
                b.to_ascii_lowercase()
            } else {
                b
            };
            let m = self.masks[b as usize];
            let n0 = ((r0 << 1) | 1) & m;
            let n1 = (((r1 << 1) | 1) & m)
                // This byte replaces the word's next letter.
                | if is_letter(b) { (r0 << 1) | 1 } else { 0 }
                // This byte is extra in the name.
                | r0
                // The word's next letter is extra.
                | (n0 << 1) | 1
                // This byte and the one before are the word's next two
                // letters, swapped.
                | ((((r0_prev << 1) | 1) & m) << 1) & prev;
            r0_prev = r0;
            r0 = n0;
            r1 = n1;
            prev = m;
            if r1 & last != 0 {
                return true;
            }
        }
        false
    }

    /// The part of `hay` the word stands for, as a byte range on character
    /// boundaries: the first place it is found with the fewest mistakes
    /// (at most one). Slower than [`Typo::is_in`]; meant for the few names
    /// that are shown.
    pub fn locate(&self, hay: &[u8], fold_ascii: bool) -> Option<(usize, usize)> {
        let w = &self.word;
        let (m, n) = (w.len(), hay.len());
        let at = |k: usize| {
            if fold_ascii {
                hay[k].to_ascii_lowercase()
            } else {
                hay[k]
            }
        };
        // Optimal string alignment distance of w[..i] to the best piece of
        // hay ending at j, and where that piece starts. Three rows suffice.
        let mut rows = vec![vec![(0u32, 0usize); n + 1]; 3];
        for (j, cell) in rows[0].iter_mut().enumerate() {
            *cell = (0, j);
        }
        for i in 1..=m {
            let (cur, prev, prev2) = (i % 3, (i + 2) % 3, (i + 1) % 3);
            rows[cur][0] = (i as u32, 0);
            for j in 1..=n {
                let p = &rows[prev];
                let h = at(j - 1);
                let step = if w[i - 1] == h {
                    0
                } else if is_letter(h) {
                    1
                } else {
                    2
                };
                // Ties keep the earlier option: matching or replacing
                // before skipping, so `xeport` names all of `report`.
                let mut best = (p[j - 1].0 + step, p[j - 1].1);
                for c in [
                    (p[j].0 + 1, p[j].1),
                    (rows[cur][j - 1].0 + 1, rows[cur][j - 1].1),
                ] {
                    if c.0 < best.0 {
                        best = c;
                    }
                }
                if i > 1 && j > 1 && w[i - 1] == at(j - 2) && w[i - 2] == at(j - 1) {
                    let t = rows[prev2][j - 2];
                    if t.0 + 1 < best.0 {
                        best = (t.0 + 1, t.1);
                    }
                }
                rows[cur][j] = best;
            }
        }
        let last = &rows[m % 3];
        // Among equally good places, one that ends a word and is as long
        // as the word: `reporx` names `Report`, not `Repor`, and `reportt`
        // names `report`, not `report.`.
        let (cost, end) = (1..=n).map(|j| (last[j].0, j)).min_by_key(|&(c, j)| {
            let len = j - last[j].1;
            (c, !at(j - 1).is_ascii_alphanumeric(), len.abs_diff(m), j)
        })?;
        if cost > 1 {
            return None;
        }
        let (mut s, mut e) = (last[end].1, end);
        // Widen to whole characters.
        while s > 0 && (hay[s] & 0xC0) == 0x80 {
            s -= 1;
        }
        while e < n && (hay[e] & 0xC0) == 0x80 {
            e += 1;
        }
        Some((s, e))
    }
}

/// Letters and digits, of any script; a wrong letter may only stand for
/// one of these.
fn is_letter(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b >= 128
}

/// Is every byte of the folded `needle` in `hay`, in order?
pub fn is_subseq(needle: &[u8], hay: &[u8], fold_ascii: bool) -> bool {
    let mut it = hay.iter();
    needle.iter().all(|&b| {
        it.any(|&h| {
            let h = if fold_ascii {
                h.to_ascii_lowercase()
            } else {
                h
            };
            h == b
        })
    })
}

/// The words as they are written in `hay`: words that already match
/// (their letters in order) are kept, a word with one wrong letter is
/// replaced by the part of `hay` it stands for. `None` when a word does
/// not match even so, or when no word needed fixing.
///
/// `typos[k]` is `words[k]` made into a [`Typo`], if it is long enough.
pub fn corrected(
    words: &[&[u8]],
    typos: &[Option<Typo>],
    hay: &[u8],
    fold_ascii: bool,
) -> Option<String> {
    let mut out = Vec::new();
    let mut fixed = false;
    for (w, t) in words.iter().zip(typos) {
        if !out.is_empty() {
            out.push(b' ');
        }
        if is_subseq(w, hay, fold_ascii) {
            out.extend_from_slice(w);
            continue;
        }
        let (s, e) = t.as_ref()?.locate(hay, fold_ascii)?;
        out.extend(hay[s..e].iter().map(|b| b.to_ascii_lowercase()));
        fixed = true;
    }
    if !fixed {
        return None;
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(w: &str) -> Typo {
        Typo::new(w.as_bytes()).unwrap()
    }

    fn found(w: &str, hay: &str) -> Option<String> {
        let typo = t(w);
        let quick = typo.is_in(hay.as_bytes(), true);
        let at = typo.locate(hay.as_bytes(), true);
        assert_eq!(quick, at.is_some(), "{w} in {hay}");
        at.map(|(s, e)| hay[s..e].to_string())
    }

    #[test]
    fn one_wrong_letter_of_each_kind() {
        // Replaced, swapped, one too many, at the start, middle and end.
        assert_eq!(found("raport", "report-q3.pdf").as_deref(), Some("report"));
        assert_eq!(found("xeport", "report").as_deref(), Some("report"));
        assert_eq!(found("reporx", "Report.pdf").as_deref(), Some("Report"));
        assert_eq!(
            found("invocie", "invoice 2026.pdf").as_deref(),
            Some("invoice")
        );
        assert_eq!(found("lumne", "Lumen Viewer").as_deref(), Some("Lumen"));
        assert_eq!(found("rpeort", "report").as_deref(), Some("report"));
        assert_eq!(found("reportt", "report.txt").as_deref(), Some("report"));
        assert_eq!(found("starrfall", "Starfall").as_deref(), Some("Starfall"));
        assert_eq!(found("xstarfall", "Starfall").as_deref(), Some("Starfall"));
    }

    #[test]
    fn two_mistakes_are_too_many() {
        assert_eq!(found("rapotr", "report"), None);
        assert_eq!(found("raporx", "report"), None);
        assert_eq!(found("abcd", "dcba"), None);
        assert_eq!(found("moonforge", "Starfall notes"), None);
        // A letter typed for a mark in the name.
        assert_eq!(found("mainrs", "main_serp.cfg"), None);
        assert_eq!(found("mainrs", "main.swift"), None);
    }

    /// The quick check and the slow one agree on many small random cases.
    #[test]
    fn quick_check_agrees_with_alignment() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = |k: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % k
        };
        for _ in 0..20_000 {
            let word: Vec<u8> = (0..4 + next(3)).map(|_| b'a' + next(3) as u8).collect();
            let hay: Vec<u8> = (0..next(9))
                .map(|_| match next(4) {
                    3 => b'.',
                    k => b'a' + k as u8,
                })
                .collect();
            let typo = Typo::new(&word).unwrap();
            assert_eq!(
                typo.is_in(&hay, false),
                typo.locate(&hay, false).is_some(),
                "{:?} in {:?}",
                String::from_utf8_lossy(&word),
                String::from_utf8_lossy(&hay)
            );
        }
    }

    #[test]
    fn short_and_huge_words_are_left_alone() {
        assert!(Typo::new(b"rpt").is_none());
        assert!(Typo::new(&[b'a'; 64]).is_none());
    }

    #[test]
    fn folded_names_are_compared_as_they_are() {
        // Upper case in an already folded name is a different letter.
        let typo = t("resume");
        assert!(typo.is_in("résumé".replace('é', "e").as_bytes(), false));
        assert!(!typo.is_in(b"RESUMX", false));
        assert!(typo.is_in(b"RESUMX", true));
    }

    #[test]
    fn ranges_stay_on_character_boundaries() {
        // `q` stands in for the second byte of `ž`.
        let hay = "Mirelle žurnal.txt";
        let (s, e) = t("qurnal").locate(hay.as_bytes(), true).unwrap();
        assert!(hay.is_char_boundary(s) && hay.is_char_boundary(e));
    }

    #[test]
    fn corrects_only_the_wrong_word() {
        let words: Vec<&[u8]> = vec![b"moon", b"raport"];
        let typos: Vec<Option<Typo>> = words.iter().map(|w| Typo::new(w)).collect();
        assert_eq!(
            corrected(&words, &typos, b"Moonforge report.pdf", true).as_deref(),
            Some("moon report")
        );
        // Nothing to fix, or not fixable.
        assert_eq!(
            corrected(&words[..1], &typos[..1], b"Moonforge", true),
            None
        );
        assert_eq!(corrected(&words, &typos, b"Moonforge.pdf", true), None);
    }
}
