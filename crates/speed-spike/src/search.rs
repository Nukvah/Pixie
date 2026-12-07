//! The per-keystroke pipeline from the design doc:
//! bitmask prefilter, subsequence check, fzf-style score on the survivors,
//! top 50 per shard, then full paths only for the rows on screen.
//!
//! A word of the query may match in the name or, like the launcher does
//! today, anywhere in the folder path (`dwnld rpt` finds
//! `Downloads/report.pdf`). Name matches score higher.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::time::{Duration, Instant};

use memchr::{memchr, memmem};
use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use rayon::prelude::*;

use crate::index::{char_mask, Index, SEP};

pub const TOP_K: usize = 50;
pub const VISIBLE: usize = 8;
const NAME_BONUS: u32 = 40;
/// Above this many survivors (one or two typed letters), a cheap pre-rank
/// picks the best `PRE_RANK_KEEP` before the fzf-style scorer runs.
const PRE_RANK_LIMIT: usize = 20_000;
const PRE_RANK_KEEP: usize = 2_000;
/// Set on a survivor whose words do not all match the name alone.
const PATH_BIT: u32 = 1 << 31;

#[derive(Clone, Copy, Debug, Default)]
pub struct Timing {
    pub filter: Duration,
    pub score: Duration,
    pub paths: Duration,
    pub survivors: usize,
    pub pre_ranked: bool,
    pub reused: bool,
}

impl Timing {
    pub fn total(&self) -> Duration {
        self.filter + self.score + self.paths
    }
}

pub struct Searcher {
    pub names_only: bool,
    prev_query: String,
    prev: Option<Vec<u32>>,
}

impl Searcher {
    pub fn new(names_only: bool) -> Self {
        Searcher {
            names_only,
            prev_query: String::new(),
            prev: None,
        }
    }

    pub fn reset(&mut self) {
        self.prev_query.clear();
        self.prev = None;
    }

    /// Runs one keystroke. With `incremental`, a query that extends the
    /// previous one only re-checks the previous survivors.
    pub fn search(
        &mut self,
        idx: &Index,
        query: &str,
        incremental: bool,
        root: &str,
    ) -> (Vec<String>, Vec<u32>, Timing) {
        let mut t = Timing::default();
        let folded = query.to_lowercase();
        let tokens: Vec<&[u8]> = folded.split_whitespace().map(str::as_bytes).collect();
        if tokens.is_empty() {
            self.reset();
            return (Vec::new(), Vec::new(), t);
        }
        let qmask = tokens.iter().fold(0, |m, t| m | char_mask(t));
        let names_only = self.names_only;

        let start = Instant::now();
        let check = |i: u32| -> Option<u32> {
            let i = i & !PATH_BIT;
            let m = idx.mask[i as usize];
            let pm = if names_only {
                0
            } else {
                idx.parent_mask[i as usize]
            };
            if (m | pm) & qmask != qmask {
                return None;
            }
            let name = idx.folded_name(i);
            let mut in_name = true;
            for tok in &tokens {
                if is_subseq(tok, name) {
                    continue;
                }
                if names_only || !is_subseq2(tok, idx.folded_parent_path(i), name) {
                    return None;
                }
                in_name = false;
            }
            Some(if in_name { i } else { i | PATH_BIT })
        };
        let reuse = incremental
            && self.prev.is_some()
            && !self.prev_query.is_empty()
            && folded.starts_with(&self.prev_query);
        let survivors: Vec<u32> = match (&self.prev, reuse) {
            (Some(prev), true) => prev.par_iter().filter_map(|&i| check(i)).collect(),
            _ => (0..idx.len() as u32)
                .into_par_iter()
                .filter_map(check)
                .collect(),
        };
        t.filter = start.elapsed();
        t.survivors = survivors.len();
        t.reused = reuse;

        let start = Instant::now();
        let pattern = Pattern::new(
            &folded,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );
        let shortlist: Vec<u32>;
        let to_score: &[u32] = if survivors.len() > PRE_RANK_LIMIT {
            let finders: Vec<memmem::Finder> = tokens.iter().map(memmem::Finder::new).collect();
            let keep_best = |mut v: Vec<(i32, u32)>| {
                if v.len() > PRE_RANK_KEEP {
                    v.select_nth_unstable(PRE_RANK_KEEP);
                    v.truncate(PRE_RANK_KEEP);
                }
                v
            };
            let best = survivors
                .par_chunks(16_384)
                .map(|chunk| {
                    keep_best(
                        chunk
                            .iter()
                            .map(|&s| (-cheap_score(idx, s, &finders), s))
                            .collect(),
                    )
                })
                .reduce(Vec::new, |mut a, b| {
                    a.extend(b);
                    keep_best(a)
                });
            shortlist = best.into_iter().map(|(_, s)| s).collect();
            t.pre_ranked = true;
            &shortlist
        } else {
            &survivors
        };
        let top = to_score
            .par_chunks(256)
            .map_init(
                || {
                    (
                        Matcher::new(Config::DEFAULT),
                        Matcher::new(Config::DEFAULT.match_paths()),
                        Vec::<char>::new(),
                        String::new(),
                    )
                },
                |(nm, pm, buf, full), chunk| {
                    let mut heap = BinaryHeap::with_capacity(TOP_K + 1);
                    for &s in chunk {
                        let i = s & !PATH_BIT;
                        let score = if s & PATH_BIT == 0 {
                            pattern
                                .score(Utf32Str::new(idx.name(i), buf), nm)
                                .map(|x| x + NAME_BONUS)
                        } else {
                            full.clear();
                            let p = idx.folded_parent_path(i);
                            full.push_str(std::str::from_utf8(p).unwrap_or(""));
                            full.push(SEP);
                            full.push_str(idx.name(i));
                            pattern.score(Utf32Str::new(full, buf), pm)
                        };
                        if let Some(sc) = score {
                            push_top(&mut heap, sc, i);
                        }
                    }
                    heap
                },
            )
            .reduce(BinaryHeap::new, |mut a, b| {
                for Reverse((sc, Reverse(i))) in b {
                    push_top(&mut a, sc, i);
                }
                a
            });
        let mut ranked: Vec<(u32, u32)> = top
            .into_iter()
            .map(|Reverse((sc, Reverse(i)))| (sc, i))
            .collect();
        ranked.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        t.score = start.elapsed();

        let start = Instant::now();
        let shown: Vec<String> = ranked
            .iter()
            .take(VISIBLE)
            .map(|&(_, i)| idx.display_path(i, root))
            .collect();
        t.paths = start.elapsed();

        self.prev_query = folded;
        self.prev = Some(survivors);
        (shown, ranked.into_iter().map(|(_, i)| i).collect(), t)
    }
}

/// A rough score that needs no alignment: the first word at the start of
/// the name beats it at a word start, which beats it anywhere; every other
/// word found whole adds a little; shorter names win ties.
fn cheap_score(idx: &Index, s: u32, tokens: &[memmem::Finder]) -> i32 {
    let name = idx.folded_name(s & !PATH_BIT);
    let mut score = -(name.len() as i32);
    if s & PATH_BIT != 0 {
        score -= 150;
    }
    for (k, tok) in tokens.iter().enumerate() {
        let Some(at) = tok.find(name) else {
            continue;
        };
        score += if k > 0 {
            50
        } else if at == 0 {
            300
        } else if !name[at - 1].is_ascii_alphanumeric() {
            200
        } else {
            100
        };
    }
    score
}

/// Keeps the best TOP_K; ties go to the lower index so runs are repeatable.
fn push_top(heap: &mut BinaryHeap<Reverse<(u32, Reverse<u32>)>>, score: u32, i: u32) {
    let item = Reverse((score, Reverse(i)));
    if heap.len() < TOP_K {
        heap.push(item);
    } else if let Some(min) = heap.peek() {
        if item < *min {
            heap.pop();
            heap.push(item);
        }
    }
}

/// Are the bytes of `needle` in `hay`, in order?
pub fn is_subseq(needle: &[u8], hay: &[u8]) -> bool {
    let mut pos = 0;
    for &b in needle {
        match memchr(b, &hay[pos..]) {
            Some(k) => pos += k + 1,
            None => return false,
        }
    }
    true
}

/// Like `is_subseq`, over `a`, a separator, then `b`, without joining them.
pub fn is_subseq2(needle: &[u8], a: &[u8], b: &[u8]) -> bool {
    let mut rest = needle;
    let mut pos = 0;
    while let Some((&c, tail)) = rest.split_first() {
        match memchr(c, &a[pos..]) {
            Some(k) => {
                pos += k + 1;
                rest = tail;
            }
            None => break,
        }
    }
    if rest.first() == Some(&(SEP as u8)) {
        rest = &rest[1..];
    }
    is_subseq(rest, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::Builder;

    fn sample() -> Index {
        let mut b = Builder::default();
        b.push(1, 0, "Downloads", true);
        b.push(2, 1, "report-q3.pdf", false);
        b.push(3, 1, "Starfall notes.txt", false);
        b.push(4, 0, "Reports", true);
        b.push(5, 4, "summary.txt", false);
        b.finish()
    }

    #[test]
    fn subsequences() {
        assert!(is_subseq(b"rpt", b"report"));
        assert!(!is_subseq(b"rpx", b"report"));
        assert!(is_subseq2(b"dwnrpt", b"downloads", b"report"));
        assert!(!is_subseq2(b"rptdwn", b"downloads", b"report"));
    }

    #[test]
    fn finds_by_name_and_by_path() {
        let idx = sample();
        let mut s = Searcher::new(false);
        let (shown, ids, _) = s.search(&idx, "rpt", false, "");
        assert!(ids.contains(&1) && ids.contains(&3), "{shown:?}");
        let (_, ids, _) = s.search(&idx, "dwnld rpt", false, "");
        assert_eq!(ids, vec![1]);
        let mut names = Searcher::new(true);
        let (_, ids, _) = names.search(&idx, "dwnld rpt", false, "");
        assert!(ids.is_empty());
    }

    #[test]
    fn incremental_matches_fresh() {
        let idx = sample();
        let mut a = Searcher::new(false);
        let mut b = Searcher::new(false);
        let mut last = Vec::new();
        for q in ["s", "st", "sta", "star", "star n"] {
            let fresh = a.search(&idx, q, false, "").1;
            let (_, ids, t) = b.search(&idx, q, true, "");
            assert_eq!(t.reused, q != "s");
            assert_eq!(fresh, ids, "{q}");
            last = ids;
        }
        assert_eq!(last, vec![2]);
    }
}
