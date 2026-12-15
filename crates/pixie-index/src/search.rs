//! The per-keystroke pipeline from the design doc, as measured in M0:
//!
//! 1. Bitmask prefilter and subsequence check over every name (or, while
//!    typing, only over the previous keystroke's survivors plus whatever
//!    changed on disk since).
//! 2. Pre-rank: when one or two letters leave more than 20,000 survivors, a
//!    rough score with no alignment keeps the best 2,000.
//! 3. fzf-style score (nucleo) on what is left; top 50 kept per thread.
//! 4. Folder paths only as a fallback: when names alone give fewer than
//!    about 50 good results (always the case for words with `\` or `/`),
//!    words may also match the folders an entry sits in, scored lower. A
//!    name match is weak when a word's letters are spread thin across it
//!    (`dwnld` in `QdewWinNelHelperd.dll`); weak matches rank below good
//!    ones and below folder-path matches, and don't count as good results.
//!    Words of four letters or more also match with one wrong letter
//!    (`raport`, `invocie`), scored like the word typed right minus a
//!    penalty as big as a weak match's: `raport` finds `report.pdf` before
//!    names that hold its letters spread thin, but a name that holds them
//!    well wins over a fixed one.
//! 5. Optionally, files and folders changed in the last weeks get a bonus
//!    that fades with age (see [`recent_bonus`]): enough to put the report
//!    you edited this morning above last year's copies of it, not enough to
//!    lift a poor match over a good one.
//!
//! Scores use the same scale as the launcher's own ranking (pixie-core), so
//! the launcher can merge file results with apps and commands directly.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::time::{Duration, Instant};

use memchr::{memchr, memchr2, memmem};
use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::Utf32Str as Hay;
use nucleo_matcher::{Config, Matcher, Utf32Str};
use pixie_core::typo::{self, Typo};
use rayon::prelude::*;

use crate::fold::{char_mask, fold};
use crate::index::{flag, EntryId, Index, NONE, SEP};

/// Above this many survivors a cheap pre-rank picks `PRE_RANK_KEEP`.
const PRE_RANK_LIMIT: usize = 20_000;
const PRE_RANK_KEEP: usize = 2_000;
/// Fewer good name matches than this, and folder paths are searched too.
pub const PATH_FALLBACK: usize = 50;
/// A word whose fuzzy score is below this many points per letter matched
/// with its letters spread thin: few of them start words or follow each
/// other. (A letter matched alone scores 16; runs and word starts add more.)
const WEAK_PER_LETTER: u32 = 18;
const WEAK_PENALTY: u32 = 60;
/// A name found only by forgiving a wrong letter ranks below the same
/// name typed right, as far as a weak match does.
pub const TYPO_PENALTY: u32 = WEAK_PENALTY;
/// The rest mirror pixie-core's ranking so scores can be merged.
const NAME_BONUS: u32 = 40;
const FOLDER_BOOST: u32 = 10;
const LOW_PENALTY: u32 = 30;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileHit {
    pub id: EntryId,
    pub score: u32,
    /// Matched character positions in the name.
    pub name_hits: Vec<u32>,
    /// Matched character positions in the parent folder's path.
    pub path_hits: Vec<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub limit: usize,
    /// Only files with this extension (folded, without the dot).
    pub ext: Option<String>,
    /// Folders whose contents are never returned (other users' profiles).
    pub hidden: Vec<EntryId>,
    /// Favour recently changed entries; the time is "now" in seconds since
    /// 1970.
    pub recent: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Timing {
    pub filter: Duration,
    pub score: Duration,
    pub path: Duration,
    pub typo: Duration,
    pub survivors: usize,
    pub path_survivors: usize,
    pub typo_survivors: usize,
    pub pre_ranked: bool,
    pub reused: bool,
}

impl Timing {
    pub fn total(&self) -> Duration {
        self.filter + self.score + self.path + self.typo
    }
}

/// Remembers the last keystroke's survivors so the next one, when it only
/// adds letters, checks those instead of the whole index.
#[derive(Default)]
pub struct Searcher {
    prev_query: String,
    prev_ext: Option<String>,
    prev_gen: u64,
    prev: Option<Vec<EntryId>>,
}

type Heap = BinaryHeap<Reverse<(u32, Reverse<EntryId>)>>;

impl Searcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.prev = None;
        self.prev_query.clear();
    }

    pub fn search(&mut self, idx: &Index, query: &str, opts: &Options) -> (Vec<FileHit>, Timing) {
        let mut t = Timing::default();
        let mut folded = fold(query);
        if SEP == '\\' {
            folded = folded.replace('/', "\\");
        }
        let tokens: Vec<&[u8]> = folded.split_whitespace().map(str::as_bytes).collect();
        let limit = opts.limit.clamp(1, 500);
        if tokens.is_empty() {
            self.reset();
            return (Vec::new(), t);
        }
        let ext: Option<Vec<u8>> = opts
            .ext
            .as_ref()
            .map(|e| format!(".{}", fold(e)).into_bytes());
        let qmask = tokens.iter().fold(0, |m, t| m | char_mask(t));

        // 1. Prefilter and subsequence check on names.
        let start = Instant::now();
        let check = |i: EntryId| -> bool {
            let f = idx.flags(i);
            if f & (flag::DELETED | flag::ROOT) != 0 || idx.mask(i) & qmask != qmask {
                return false;
            }
            let (name, folded) = idx.match_name(i);
            if let Some(e) = &ext {
                if f & flag::DIR != 0 || !ends_with_ci(name, e, folded) {
                    return false;
                }
            }
            tokens.iter().all(|tok| is_subseq(tok, name, folded))
        };
        let changed = (self.prev.is_some()
            && !self.prev_query.is_empty()
            && folded.starts_with(&self.prev_query)
            && self.prev_ext == opts.ext)
            .then(|| idx.changed_since(self.prev_gen))
            .flatten();
        let survivors: Vec<EntryId> = match (self.prev.take(), changed) {
            (Some(prev), Some(mut ch)) => {
                t.reused = true;
                ch.retain(|&i| (i as usize) < idx.slots());
                let mut all = prev;
                all.retain(|&i| (i as usize) < idx.slots());
                all.extend(ch);
                all.sort_unstable();
                all.dedup();
                all.into_par_iter().filter(|&i| check(i)).collect()
            }
            _ => (0..idx.slots() as EntryId)
                .into_par_iter()
                .filter(|&i| check(i))
                .collect(),
        };
        t.filter = start.elapsed();
        t.survivors = survivors.len();

        // 2–3. Pre-rank, then fzf-style score.
        let start = Instant::now();
        let pattern = Pattern::new(
            &folded,
            CaseMatching::Ignore,
            Normalization::Smart,
            AtomKind::Fuzzy,
        );
        let first = tokens[0];
        let shortlist;
        let to_score: &[EntryId] = if survivors.len() > PRE_RANK_LIMIT {
            t.pre_ranked = true;
            shortlist = pre_rank(&survivors, |i| {
                // Recent files must make the shortlist to be favoured at all.
                cheap_name_score(idx, i, &tokens) + 5 * recent_points(idx, i, opts.recent) as i32
            });
            &shortlist
        } else {
            &survivors
        };
        let (name_top, mut good) = to_score
            .par_chunks(256)
            .map_init(
                || (Matcher::new(Config::DEFAULT), Vec::<char>::new()),
                |(m, buf), chunk| {
                    let mut heap = Heap::with_capacity(limit + 1);
                    let mut good = 0;
                    for &i in chunk {
                        let Some(place) = placement(idx, i, &opts.hidden) else {
                            continue;
                        };
                        if !place.visible {
                            continue;
                        }
                        let Some((raw, weak)) =
                            score_words(&pattern, Utf32Str::new(idx.name(i), buf), m)
                        else {
                            continue;
                        };
                        let (name, f) = idx.match_name(i);
                        let raw = raw + NAME_BONUS + start_bonus(name, first, f);
                        let raw = if weak {
                            raw - WEAK_PENALTY.min(raw)
                        } else {
                            good += 1;
                            raw
                        };
                        let s = final_score(idx, i, raw, &place, opts.recent);
                        push_top(&mut heap, limit, s, i);
                    }
                    (heap, good)
                },
            )
            .reduce(
                || (Heap::new(), 0),
                |(a, ga), (b, gb)| (merge(a, b, limit), ga + gb),
            );
        t.score = start.elapsed();

        // One wrong letter. Pre-ranked lists hold thousands of names that
        // match as typed.
        let start = Instant::now();
        let mut top = name_top;
        let mut fixes: Vec<(EntryId, String)> = Vec::new();
        let wanted = !t.pre_ranked && tokens.len() <= 8;
        let typos: Vec<Option<Typo>> = tokens
            .iter()
            .map(|w| {
                // A word with a separator in it is about folders.
                (!w.contains(&(SEP as u8))).then(|| Typo::new(w)).flatten()
            })
            .collect();
        if wanted && typos.iter().any(Option::is_some) {
            let found = typo_survivors(idx, &tokens, &typos, ext.as_deref());
            t.typo_survivors = found.len();
            let shortlist = if found.len() > PRE_RANK_KEEP {
                pre_rank(&found, |i| -(idx.name(i).len() as i32))
            } else {
                found
            };
            let (typo_top, found_fixes, typo_good) = shortlist
                .par_chunks(64)
                .map_init(
                    || (Matcher::new(Config::DEFAULT), Vec::<char>::new()),
                    |(m, buf), chunk| {
                        let mut heap = Heap::with_capacity(limit + 1);
                        let mut fixes = Vec::new();
                        let mut good = 0;
                        for &i in chunk {
                            let Some(place) = placement(idx, i, &opts.hidden) else {
                                continue;
                            };
                            if !place.visible {
                                continue;
                            }
                            let (name, f) = idx.match_name(i);
                            let Some(fix) = typo::corrected(&tokens, &typos, name, !f) else {
                                continue;
                            };
                            let pattern = Pattern::new(
                                &fix,
                                CaseMatching::Ignore,
                                Normalization::Smart,
                                AtomKind::Fuzzy,
                            );
                            let Some((raw, weak)) =
                                score_words(&pattern, Utf32Str::new(idx.name(i), buf), m)
                            else {
                                continue;
                            };
                            let first = fix.split(' ').next().unwrap_or("").as_bytes();
                            let raw = raw + NAME_BONUS + start_bonus(name, first, f);
                            let minus = TYPO_PENALTY + if weak { WEAK_PENALTY } else { 0 };
                            let s = final_score(idx, i, raw - minus.min(raw), &place, opts.recent);
                            push_top(&mut heap, limit, s, i);
                            fixes.push((i, fix));
                            good += !weak as usize;
                        }
                        (heap, fixes, good)
                    },
                )
                .reduce(
                    || (Heap::new(), Vec::new(), 0),
                    |(a, mut fa, ga), (b, fb, gb)| {
                        fa.extend(fb);
                        (merge(a, b, limit), fa, ga + gb)
                    },
                );
            fixes = found_fixes;
            good += typo_good;
            top = merge(top, typo_top, limit);
        }
        t.typo = start.elapsed();
        // Names found with a wrong letter are not looked for again in
        // their folders.
        let with_fixes;
        let matched: &[EntryId] = if fixes.is_empty() {
            &survivors
        } else {
            let mut v = survivors.clone();
            v.extend(fixes.iter().map(|(i, _)| *i));
            v.sort_unstable();
            with_fixes = v;
            &with_fixes
        };

        // 4. Folder paths, when names alone give few results.
        let start = Instant::now();
        let mut path_ids = Vec::new();
        // Pre-ranked lists hold thousands of names; enough of them are good.
        if !t.pre_ranked
            && good < PATH_FALLBACK
            && tokens.len() <= 8
            && tokens.iter().all(|t| t.len() < 255)
        {
            let found = path_survivors(idx, &tokens, ext.as_deref(), matched);
            t.path_survivors = found.len();
            let shortlist = if found.len() > PRE_RANK_KEEP {
                pre_rank(&found, |i| cheap_path_score(idx, i, &tokens))
            } else {
                found
            };
            let path_top = shortlist
                .par_chunks(64)
                .map_init(
                    || {
                        (
                            Matcher::new(Config::DEFAULT.match_paths()),
                            Vec::<char>::new(),
                            String::new(),
                        )
                    },
                    |(m, buf, full), chunk| {
                        let mut heap = Heap::with_capacity(limit + 1);
                        for &i in chunk {
                            let Some(place) = placement(idx, i, &opts.hidden) else {
                                continue;
                            };
                            if !place.visible {
                                continue;
                            }
                            full.clear();
                            full.push_str(&idx.path(i));
                            let Some(raw) = pattern.score(Utf32Str::new(full, buf), m) else {
                                continue;
                            };
                            let s = final_score(idx, i, raw, &place, opts.recent);
                            push_top(&mut heap, limit, s, i);
                        }
                        heap
                    },
                )
                .reduce(Heap::new, |a, b| merge(a, b, limit));
            path_ids = path_top.iter().map(|Reverse((_, Reverse(i)))| *i).collect();
            top = merge(top, path_top, limit);
        }
        t.path = start.elapsed();

        let mut ranked: Vec<(u32, EntryId)> = top
            .into_iter()
            .map(|Reverse((s, Reverse(i)))| (s, i))
            .collect();
        ranked.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let hits = highlight(idx, &pattern, &ranked, &path_ids, &fixes);

        self.prev_query = folded;
        self.prev_ext = opts.ext.clone();
        self.prev_gen = idx.generation();
        self.prev = Some(survivors);
        (hits, t)
    }
}

/// The fuzzy score of every word, summed, and whether any word matched
/// weakly. `None` when a word does not match.
pub fn score_words(pattern: &Pattern, hay: Hay<'_>, m: &mut Matcher) -> Option<(u32, bool)> {
    let mut total = 0;
    let mut weak = false;
    for atom in &pattern.atoms {
        let s = atom.score(hay, m)? as u32;
        let letters = atom.needle_text().len() as u32;
        weak |= s < letters * WEAK_PER_LETTER;
        total += s;
    }
    Some((total, weak))
}

/// Fills in which letters matched, for the rows that will be shown.
fn highlight(
    idx: &Index,
    pattern: &Pattern,
    ranked: &[(u32, EntryId)],
    by_path: &[EntryId],
    fixes: &[(EntryId, String)],
) -> Vec<FileHit> {
    let mut name_m = Matcher::new(Config::DEFAULT);
    let mut path_m = Matcher::new(Config::DEFAULT.match_paths());
    let mut buf = Vec::new();
    let mut ix = Vec::new();
    ranked
        .iter()
        .map(|&(score, id)| {
            ix.clear();
            let mut hit = FileHit {
                id,
                score,
                ..Default::default()
            };
            if by_path.contains(&id) {
                let loc = idx.parent_path(id);
                let full = idx.path(id);
                // `full` is the parent path, a separator (unless the parent
                // is a root that already ends in one), then the name.
                let loc_chars = loc.trim_end_matches(SEP).chars().count() as u32;
                pattern.indices(Utf32Str::new(&full, &mut buf), &mut path_m, &mut ix);
                for &k in ix.iter() {
                    if k < loc_chars {
                        hit.path_hits.push(k);
                    } else if k > loc_chars {
                        hit.name_hits.push(k - loc_chars - 1);
                    }
                }
            } else if let Some((_, fix)) = fixes.iter().find(|(i, _)| *i == id) {
                // The letters of the word as it is written in the name.
                let fixed = Pattern::new(
                    fix,
                    CaseMatching::Ignore,
                    Normalization::Smart,
                    AtomKind::Fuzzy,
                );
                fixed.indices(Utf32Str::new(idx.name(id), &mut buf), &mut name_m, &mut ix);
                hit.name_hits.extend(ix.iter().copied());
            } else {
                pattern.indices(Utf32Str::new(idx.name(id), &mut buf), &mut name_m, &mut ix);
                hit.name_hits.extend(ix.iter().copied());
            }
            hit.name_hits.sort_unstable();
            hit.name_hits.dedup();
            hit.path_hits.sort_unstable();
            hit.path_hits.dedup();
            hit
        })
        .collect()
}

/// Top-level folders whose files change all day without anyone working on
/// them (updates, logs, app data).
const SYSTEM_TOP: &[&str] = &[
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
];
/// The same, anywhere on the path. AppData is often not even hidden.
const APP_DATA: &str = "appdata";

struct Placement {
    /// Depth and hidden-folder penalty.
    penalty: u32,
    /// May be shown at all.
    visible: bool,
    /// Could be a file a person works on: not hidden, not in a cache, temp
    /// or build folder, not in the system's own folders. Only these get
    /// the recency bonus, or app caches and logs would take it.
    user: bool,
}

/// Where an entry sits, from one walk up its folders. `None` for entries
/// with no volume.
fn placement(idx: &Index, i: EntryId, hidden: &[EntryId]) -> Option<Placement> {
    let mut low = idx.flags(i) & (flag::HIDDEN | flag::SYSTEM) != 0 || idx.name(i).starts_with('.');
    let mut depth = 0u32;
    let mut visible = true;
    // The folder at the top of the drive this entry is under.
    let mut top = i;
    let mut app_data = false;
    let mut p = idx.parent(i);
    while p != NONE && depth < 512 {
        if idx.parent(p) != NONE {
            top = p;
            app_data |= idx.name(p).eq_ignore_ascii_case(APP_DATA);
        }
        if hidden.contains(&p) {
            visible = false;
        }
        let f = idx.flags(p);
        if f & flag::ROOT == 0
            && (f & (flag::HIDDEN | flag::SYSTEM | flag::EXCLUDED) != 0
                || idx.name(p).starts_with('.'))
        {
            low = true;
        }
        depth += 1;
        p = idx.parent(p);
    }
    // pixie-core counts separators in the parent path: one fewer than the
    // number of folders above the entry, roots included.
    let seps = depth.saturating_sub(1);
    let system = SYSTEM_TOP
        .iter()
        .any(|t| idx.name(top).eq_ignore_ascii_case(t));
    Some(Placement {
        penalty: (seps * 2).min(24) + low as u32 * LOW_PENALTY,
        visible,
        user: !low && !system && !app_data,
    })
}

fn final_score(idx: &Index, i: EntryId, raw: u32, place: &Placement, now: Option<u32>) -> u32 {
    let now = now.filter(|_| place.user);
    let boost = if idx.is_dir(i) { FOLDER_BOOST } else { 0 } + recent_points(idx, i, now);
    raw + boost - place.penalty.min(raw + boost)
}

fn recent_points(idx: &Index, i: EntryId, now: Option<u32>) -> u32 {
    match (now, idx.changed_at(i)) {
        (Some(now), Some(t)) => recent_bonus(now.saturating_sub(t)),
        _ => 0,
    }
}

/// Points for an entry changed `age` seconds ago. The top step is a little
/// less than typing the start of a word is worth (30 to 60 points), so a
/// fresh file wins between names that match about as well, and a weak
/// match (-60) stays below a good one.
pub fn recent_bonus(age: u32) -> u32 {
    const HOUR: u32 = 3600;
    const DAY: u32 = 24 * HOUR;
    match age {
        a if a < HOUR => 40,
        a if a < DAY => 34,
        a if a < 3 * DAY => 26,
        a if a < 7 * DAY => 18,
        a if a < 14 * DAY => 10,
        a if a < 30 * DAY => 4,
        _ => 0,
    }
}

/// Typing the start of a name, or of a word in it, beats scattered letters.
fn start_bonus(name: &[u8], first: &[u8], folded: bool) -> u32 {
    if starts_with_ci(name, first, folded) {
        return 60;
    }
    let word_start = (1..name.len()).any(|k| {
        !name[k - 1].is_ascii_alphanumeric()
            && name[k - 1] < 128
            && starts_with_ci(&name[k..], first, folded)
    });
    if word_start {
        30
    } else {
        0
    }
}

fn starts_with_ci(hay: &[u8], needle: &[u8], folded: bool) -> bool {
    hay.len() >= needle.len()
        && if folded {
            hay.starts_with(needle)
        } else {
            hay[..needle.len()].eq_ignore_ascii_case(needle)
        }
}

fn ends_with_ci(hay: &[u8], needle: &[u8], folded: bool) -> bool {
    hay.len() >= needle.len()
        && if folded {
            hay.ends_with(needle)
        } else {
            hay[hay.len() - needle.len()..].eq_ignore_ascii_case(needle)
        }
}

/// Are the bytes of the folded `needle` in `hay`, in order? When `hay` is
/// not folded, ASCII letters match either case.
pub fn is_subseq(needle: &[u8], hay: &[u8], folded: bool) -> bool {
    let mut pos = 0;
    for &b in needle {
        let rest = &hay[pos..];
        let found = if !folded && b.is_ascii_lowercase() {
            memchr2(b, b.to_ascii_uppercase(), rest)
        } else {
            memchr(b, rest)
        };
        match found {
            Some(k) => pos += k + 1,
            None => return false,
        }
    }
    true
}

/// Greedy subsequence progress: how far into `token` we are after `hay`.
fn advance(mut state: usize, token: &[u8], hay: &[u8], folded: bool) -> usize {
    for &b in hay {
        if state >= token.len() {
            break;
        }
        let b = if folded { b } else { b.to_ascii_lowercase() };
        if b == token[state] {
            state += 1;
        }
    }
    state
}

/// Entries whose words are all found in "folder path + separator + name",
/// but not all in the name alone. A word with a separator in it, like
/// `proj\\rep`, means "folders matching `proj`, then a name matching `rep`".
///
/// Works per folder first, so no path is ever built: each folder's
/// progress through each word continues from its parent's.
fn path_survivors(
    idx: &Index,
    tokens: &[&[u8]],
    ext: Option<&[u8]>,
    name_survivors: &[EntryId],
) -> Vec<EntryId> {
    let sep = [SEP as u8];
    let sep_mask = char_mask(&sep);
    // (part matched along the folders, part the name must match itself)
    let parts: Vec<(&[u8], &[u8])> = tokens
        .iter()
        .map(|t| match memchr::memrchr(SEP as u8, t) {
            Some(k) => (&t[..k], &t[k + 1..]),
            None => (*t, &[][..]),
        })
        .collect();
    let spanning: Vec<bool> = tokens.iter().map(|t| !t.contains(&(SEP as u8))).collect();
    // Characters an entry's own name must contain, and all it must contain
    // between its name and its folders.
    let name_mask = parts.iter().fold(0, |m, (_, n)| m | char_mask(n));
    let qmask = tokens.iter().fold(0, |m, t| m | char_mask(t)) & !sep_mask;

    let k = tokens.len();
    let dirs = idx.dir_order();
    let (order, pos) = (&dirs.order, &dirs.pos);
    // Per folder (by position in `order`): progress through each word's
    // folder part, and which characters its path contains.
    let mut state = vec![0u8; order.len() * k];
    let mut path_mask = vec![0u64; order.len()];
    for w in dirs.levels.windows(2) {
        let (lo, hi) = (w[0], w[1]);
        let (done_state, level_state) = state.split_at_mut(lo * k);
        let (done_mask, level_mask) = path_mask.split_at_mut(lo);
        level_state[..(hi - lo) * k]
            .par_chunks_mut(k)
            .zip(level_mask[..hi - lo].par_iter_mut())
            .zip(order[lo..hi].par_iter())
            .for_each(|((st, pm), &d)| {
                let p = idx.parent(d);
                let pp = if p == NONE { NONE } else { pos[p as usize] };
                let (name, folded) = idx.match_name(d);
                // Parents sit at the depth above, already done.
                let parent_ok = pp != NONE && (pp as usize) < lo;
                *pm = idx.mask(d) | if parent_ok { done_mask[pp as usize] } else { 0 };
                for (t, (along, _)) in parts.iter().enumerate() {
                    let s = if parent_ok {
                        advance(done_state[pp as usize * k + t] as usize, along, &sep, true)
                    } else {
                        0
                    };
                    st[t] = advance(s, along, name, folded) as u8;
                }
            });
    }
    let (state, path_mask) = (&state, &path_mask);
    (0..idx.slots() as EntryId)
        .into_par_iter()
        .filter(|&i| {
            let f = idx.flags(i);
            let p = idx.parent(i);
            if f & (flag::DELETED | flag::ROOT) != 0 || p == NONE {
                return false;
            }
            let p = pos[p as usize];
            if p == NONE {
                return false;
            }
            let m = idx.mask(i);
            if m & name_mask != name_mask || (m | path_mask[p as usize]) & qmask != qmask {
                return false;
            }
            let (name, folded) = idx.match_name(i);
            if let Some(e) = ext {
                if f & flag::DIR != 0 || !ends_with_ci(name, e, folded) {
                    return false;
                }
            }
            let all = parts.iter().enumerate().all(|(t, (along, own))| {
                let s = state[p as usize * k + t] as usize;
                if spanning[t] {
                    let s = advance(s, along, &sep, true);
                    advance(s, along, name, folded) == along.len()
                } else {
                    s == along.len() && is_subseq(own, name, folded)
                }
            });
            all && name_survivors.binary_search(&i).is_err()
        })
        .collect()
}

/// Entries whose names match every word, at least one of them only with
/// one wrong letter (see [`pixie_core::typo`]). Such names never match all
/// words as typed, so none of them is a name survivor already.
fn typo_survivors(
    idx: &Index,
    tokens: &[&[u8]],
    typos: &[Option<Typo>],
    ext: Option<&[u8]>,
) -> Vec<EntryId> {
    // Every character of a word that can't be forgiven must be there; of
    // the others, all but one.
    let exact = tokens
        .iter()
        .zip(typos)
        .filter(|(_, t)| t.is_none())
        .fold(0, |m, (w, _)| m | char_mask(w));
    let loose: Vec<u64> = tokens
        .iter()
        .zip(typos)
        .filter(|(_, t)| t.is_some())
        .map(|(w, _)| char_mask(w))
        .collect();
    (0..idx.slots() as EntryId)
        .into_par_iter()
        .filter(|&i| {
            let f = idx.flags(i);
            let m = idx.mask(i);
            if f & (flag::DELETED | flag::ROOT) != 0
                || m & exact != exact
                || loose.iter().any(|l| (l & !m).count_ones() > 1)
            {
                return false;
            }
            let (name, folded) = idx.match_name(i);
            if let Some(e) = ext {
                if f & flag::DIR != 0 || !ends_with_ci(name, e, folded) {
                    return false;
                }
            }
            let mut fixed = false;
            for (w, t) in tokens.iter().zip(typos) {
                if is_subseq(w, name, folded) {
                    continue;
                }
                match t {
                    Some(t) if t.is_in(name, !folded) => fixed = true,
                    _ => return false,
                }
            }
            fixed
        })
        .collect()
}

/// Keeps the `PRE_RANK_KEEP` entries with the highest rough score.
fn pre_rank(ids: &[EntryId], score: impl Fn(EntryId) -> i32 + Sync) -> Vec<EntryId> {
    let keep_best = |mut v: Vec<(i32, EntryId)>| {
        if v.len() > PRE_RANK_KEEP {
            v.select_nth_unstable(PRE_RANK_KEEP);
            v.truncate(PRE_RANK_KEEP);
        }
        v
    };
    ids.par_chunks(16_384)
        .map(|chunk| keep_best(chunk.iter().map(|&i| (-score(i), i)).collect()))
        .reduce(Vec::new, |mut a, b| {
            a.extend(b);
            keep_best(a)
        })
        .into_iter()
        .map(|(_, i)| i)
        .collect()
}

/// A rough score that needs no alignment: the first word at the start of
/// the name beats it at a word start, which beats it anywhere; every other
/// word found whole adds a little; shorter names win ties.
fn cheap_name_score(idx: &Index, i: EntryId, tokens: &[&[u8]]) -> i32 {
    let (name, folded) = idx.match_name(i);
    let mut score = -(name.len() as i32);
    for (k, tok) in tokens.iter().enumerate() {
        let Some(at) = find_ci(name, tok, folded) else {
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

/// For folder-path matches: words found whole in the name count most,
/// then words whose letters are in the name with the first one starting a
/// word, then shorter names win. (Depth is left to the real score: walking
/// every survivor's folders here costs more than it sorts out.)
fn cheap_path_score(idx: &Index, i: EntryId, tokens: &[&[u8]]) -> i32 {
    let (name, folded) = idx.match_name(i);
    let mut score = -(name.len() as i32).min(80);
    for tok in tokens {
        if find_ci(name, tok, folded).is_some() {
            score += 100;
        } else if is_subseq(tok, name, folded) && word_starts_with(name, tok[0], folded) {
            score += 40;
        }
    }
    score
}

/// Does a word in `name` start with the (folded) byte `b`?
fn word_starts_with(name: &[u8], b: u8, folded: bool) -> bool {
    let eq = |c: u8| {
        if folded {
            c == b
        } else {
            c.to_ascii_lowercase() == b
        }
    };
    name.first().is_some_and(|&c| eq(c))
        || name
            .windows(2)
            .any(|w| !w[0].is_ascii_alphanumeric() && w[0] < 128 && eq(w[1]))
}

/// Finds the folded `needle` in `hay`; ASCII letters in a not-folded `hay`
/// match either case. No allocation: this runs on up to a million names.
fn find_ci(hay: &[u8], needle: &[u8], folded: bool) -> Option<usize> {
    if folded {
        return memmem::find(hay, needle);
    }
    let (&first, rest) = needle.split_first()?;
    let mut pos = 0;
    while pos + needle.len() <= hay.len() {
        let window = &hay[pos..=hay.len() - needle.len()];
        let k = if first.is_ascii_lowercase() {
            memchr2(first, first.to_ascii_uppercase(), window)
        } else {
            memchr(first, window)
        }?;
        let at = pos + k;
        if hay[at + 1..at + needle.len()].eq_ignore_ascii_case(rest) {
            return Some(at);
        }
        pos = at + 1;
    }
    None
}

/// Keeps the best `limit`; ties go to the lower id so runs are repeatable.
fn push_top(heap: &mut Heap, limit: usize, score: u32, i: EntryId) {
    let item = Reverse((score, Reverse(i)));
    if heap.len() < limit {
        heap.push(item);
    } else if let Some(min) = heap.peek() {
        if item < *min {
            heap.pop();
            heap.push(item);
        }
    }
}

fn merge(mut a: Heap, b: Heap, limit: usize) -> Heap {
    for Reverse((s, Reverse(i))) in b {
        push_top(&mut a, limit, s, i);
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{Attrs, Batch};

    fn sample() -> (Index, u8) {
        let mut ix = Index::new();
        let v = ix.add_volume("C:", 5);
        let mut b = Batch::default();
        b.push(10, 5, "Downloads", Attrs::DIR);
        b.push(11, 10, "report-q3.pdf", Attrs::FILE);
        b.push(12, 10, "Starfall notes.txt", Attrs::FILE);
        b.push(13, 5, "Reports", Attrs::DIR);
        b.push(14, 13, "summary.txt", Attrs::FILE);
        b.push(15, 5, "Résumé Mirelle.docx", Attrs::FILE);
        b.push(16, 5, "node_modules", Attrs::DIR);
        b.push(17, 16, "report-lib.js", Attrs::FILE);
        ix.load(v, b);
        (ix, v)
    }

    fn opts() -> Options {
        Options {
            limit: 50,
            ..Default::default()
        }
    }

    fn names(ix: &Index, hits: &[FileHit]) -> Vec<String> {
        hits.iter().map(|h| ix.name(h.id).to_string()).collect()
    }

    #[test]
    fn subsequences_ignore_ascii_case() {
        assert!(is_subseq(b"rpt", b"RePorT", false));
        assert!(!is_subseq(b"rpt", b"RePorT", true));
        assert!(!is_subseq(b"rpx", b"report", false));
        assert_eq!(advance(0, b"dwn", b"Downloads", false), 3);
        assert_eq!(advance(1, b"dwn", b"own", true), 3);
    }

    #[test]
    fn finds_names_case_and_accent_insensitively() {
        let (ix, _) = sample();
        let mut s = Searcher::new();
        let (hits, _) = s.search(&ix, "REPORT", &opts());
        let n = names(&ix, &hits);
        assert!(
            n.contains(&"report-q3.pdf".into()) && n.contains(&"Reports".into()),
            "{n:?}"
        );
        // Inside node_modules ranks below the same match elsewhere.
        let lib = n.iter().position(|x| x == "report-lib.js").unwrap();
        let q3 = n.iter().position(|x| x == "report-q3.pdf").unwrap();
        assert!(q3 < lib, "{n:?}");
        let (hits, _) = s.search(&ix, "resume", &opts());
        assert_eq!(names(&ix, &hits), vec!["Résumé Mirelle.docx"]);
        assert_eq!(hits[0].name_hits, vec![0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn falls_back_to_folder_paths() {
        let (ix, _) = sample();
        let mut s = Searcher::new();
        let (hits, t) = s.search(&ix, "dwnld rpt", &opts());
        assert_eq!(names(&ix, &hits), vec!["report-q3.pdf"]);
        assert_eq!(t.survivors, 0);
        assert!(!hits[0].path_hits.is_empty() && !hits[0].name_hits.is_empty());
        // A separator in a word means "folder, then name".
        let q = format!("down{SEP}sum");
        assert!(s.search(&ix, &q, &opts()).0.is_empty());
        let q = format!("rep{SEP}sum");
        let (hits, _) = s.search(&ix, &q, &opts());
        assert_eq!(names(&ix, &hits), vec!["summary.txt"]);
    }

    #[test]
    fn forgives_one_wrong_letter() {
        let (mut ix, v) = sample();
        let mut s = Searcher::new();
        let (hits, t) = s.search(&ix, "raport", &opts());
        let n = names(&ix, &hits);
        // Ranked as "report" would be: folders first, node_modules last.
        assert_eq!(n, ["Reports", "report-q3.pdf", "report-lib.js"]);
        assert_eq!(t.typo_survivors, 3);
        // The letters of "report" light up, not those of "raport".
        assert_eq!(hits[1].name_hits, vec![0, 1, 2, 3, 4, 5]);
        // Swapped letters, in the second word.
        let (hits, _) = s.search(&ix, "starfall ntoes", &opts());
        assert_eq!(names(&ix, &hits), vec!["Starfall notes.txt"]);
        // A name typed right comes before one found by forgiving a letter.
        ix.upsert(v, 40, 10, "raport.txt", Attrs::FILE);
        let (hits, _) = Searcher::new().search(&ix, "raport", &opts());
        let n = names(&ix, &hits);
        assert_eq!(n[0], "raport.txt", "{n:?}");
        assert!(hits[0].score > hits[1].score + TYPO_PENALTY / 2, "{hits:?}");
        // Two wrong letters, or a short word, are not forgiven.
        assert!(s.search(&ix, "rapirx", &opts()).0.is_empty());
        assert!(s.search(&ix, "rqz", &opts()).0.is_empty());
        // Nor is a word that names folders.
        assert!(s
            .search(&ix, &format!("raport{SEP}sum"), &opts())
            .0
            .is_empty());
    }

    #[test]
    fn extension_filter() {
        let (ix, _) = sample();
        let mut s = Searcher::new();
        let o = Options {
            ext: Some("PDF".into()),
            ..opts()
        };
        let (hits, _) = s.search(&ix, "rep", &o);
        assert_eq!(names(&ix, &hits), vec!["report-q3.pdf"]);
    }

    #[test]
    fn hidden_folders_are_not_returned() {
        let (ix, _) = sample();
        let mut s = Searcher::new();
        let dl = ix.find_path("C:/Downloads").unwrap();
        let o = Options {
            hidden: vec![dl],
            ..opts()
        };
        let (hits, _) = s.search(&ix, "report", &o);
        assert!(!names(&ix, &hits).contains(&"report-q3.pdf".into()));
    }

    #[test]
    fn incremental_sees_live_changes() {
        let (mut ix, v) = sample();
        let mut a = Searcher::new();
        let (_, t) = a.search(&ix, "st", &opts());
        assert!(!t.reused);
        ix.upsert(v, 30, 10, "Starfall plan.md", Attrs::FILE);
        ix.remove(v, 12);
        let (hits, t) = a.search(&ix, "star", &opts());
        assert!(t.reused);
        assert_eq!(names(&ix, &hits), vec!["Starfall plan.md"]);
        let mut fresh = Searcher::new();
        assert_eq!(fresh.search(&ix, "star", &opts()).0, hits);
    }

    /// A drive's worth of names whose letters happen to contain the query,
    /// spread thin, must not bury the file the query abbreviates.
    #[test]
    fn scattered_name_matches_lose_to_a_folder_match() {
        let mut ix = Index::new();
        let v = ix.add_volume("C:", 5);
        let mut b = Batch::default();
        b.push(6, 5, "Users", Attrs::DIR);
        b.push(7, 6, "Mirelle", Attrs::DIR);
        b.push(8, 7, "Downloads", Attrs::DIR);
        b.push(9, 8, "report-q3.pdf", Attrs::FILE);
        b.push(20, 5, "System", Attrs::DIR);
        b.push(21, 7, "Music", Attrs::DIR);
        for k in 0..3_000u64 {
            // Every letter of "dwnld" and "rpt" in order, few at word starts.
            b.push(
                100 + k,
                20,
                &format!("RedpWinStelHelperd{k}.dll"),
                Attrs::FILE,
            );
            b.push(
                10_000 + k,
                7,
                &format!("remote-file-download-parts{k}.json"),
                Attrs::FILE,
            );
            // Under Downloads, with "rpt" loosely in the name.
            b.push(
                20_000 + k,
                8,
                &format!("Morepower Moonforge part {k}.mkv"),
                Attrs::FILE,
            );
            b.push(
                30_000 + k,
                21,
                &format!("Starfall Dawn Lullaby Drift {k}.flac"),
                Attrs::FILE,
            );
        }
        ix.load(v, b);
        let mut s = Searcher::new();
        let (hits, _) = s.search(&ix, "dwnld rpt", &opts());
        let n = names(&ix, &hits);
        assert_eq!(n[0], "report-q3.pdf", "{:?}", &n[..5]);

        // A long name is not cut by the rough pre-rank of folder matches.
        ix.upsert(
            v,
            50_000,
            8,
            "Moonforge quarterly report final 2026.pdf",
            Attrs::FILE,
        );
        let (hits, _) = Searcher::new().search(&ix, "dwnld rpt", &opts());
        let n = names(&ix, &hits);
        assert!(
            n[..3].contains(&"Moonforge quarterly report final 2026.pdf".to_string()),
            "{:?}",
            &n[..5]
        );
    }

    #[test]
    fn many_survivors_are_pre_ranked() {
        let mut ix = Index::new();
        let v = ix.add_volume("C:", 5);
        let mut b = Batch::default();
        for k in 0..30_000u64 {
            b.push(10 + k, 5, &format!("lumen archive {k}.dat"), Attrs::FILE);
        }
        b.push(9, 5, "a.txt", Attrs::FILE);
        ix.load(v, b);
        let mut s = Searcher::new();
        let (hits, t) = s.search(&ix, "a", &opts());
        assert!(t.pre_ranked);
        assert_eq!(ix.name(hits[0].id), "a.txt");
        assert_eq!(hits.len(), 50);
    }

    #[test]
    fn recently_changed_files_come_first_when_asked() {
        let now = 2_000_000_000;
        let mut ix = Index::new();
        let v = ix.add_volume("C:", 5);
        let mut b = Batch::default();
        b.push(10, 5, "Moonforge", Attrs::DIR);
        b.push(11, 10, "budget 2019.xlsx", Attrs::FILE);
        b.changed_at(now - 25 * 86_400, now);
        b.push(12, 10, "budget 2026.xlsx", Attrs::FILE);
        b.push(13, 10, "old budget notes.txt", Attrs::FILE);
        // A thin match edited a minute ago.
        b.push(14, 10, "rebuild-ring-sheet.log", Attrs::FILE);
        b.changed_at(now - 60, now);
        ix.load(v, b);
        let off = Searcher::new().search(&ix, "budget", &opts()).0;
        assert_eq!(
            names(&ix, &off)[0],
            "budget 2019.xlsx",
            "ties go to the lower id"
        );
        // Edited this morning: now first.
        ix.touch(v, 12, now - 3 * 3600);
        let on = Options {
            recent: Some(now),
            ..opts()
        };
        let n = names(&ix, &Searcher::new().search(&ix, "budget", &on).0);
        assert_eq!(n[..2], ["budget 2026.xlsx", "budget 2019.xlsx"], "{n:?}");
        // Recency does not lift a scattered match over real ones.
        assert_eq!(n.last().unwrap(), "rebuild-ring-sheet.log", "{n:?}");
        // The folder it sits in counts as recent too.
        let n = names(&ix, &Searcher::new().search(&ix, "moon", &on).0);
        assert_eq!(n[0], "Moonforge");
        assert!(ix
            .changed_at(ix.find_path("C:/Moonforge").unwrap())
            .is_some());
        // Off by default.
        let n = names(&ix, &Searcher::new().search(&ix, "budget", &opts()).0);
        assert_eq!(n[0], "budget 2019.xlsx");
    }

    #[test]
    fn caches_and_system_folders_get_no_recency() {
        let now = 2_000_000_000;
        let mut ix = Index::new();
        let v = ix.add_volume("C:", 5);
        let mut b = Batch::default();
        b.push(10, 5, "Windows", Attrs::DIR);
        b.push(11, 10, "Logs", Attrs::DIR);
        b.push(12, 11, "Lumen.log", Attrs::FILE);
        b.changed_at(now - 60, now);
        b.push(13, 5, "Users", Attrs::DIR);
        b.push(14, 13, "Mirelle", Attrs::DIR);
        b.push(15, 14, "cache", Attrs::DIR);
        b.push(16, 15, "Lumen.dat", Attrs::FILE);
        b.changed_at(now - 60, now);
        b.push(19, 14, "AppData", Attrs::DIR);
        b.push(20, 19, "Lumen.json", Attrs::FILE);
        b.changed_at(now - 60, now);
        b.push(17, 14, "Lumen.txt", Attrs::FILE);
        b.push(18, 14, "Lumen.md", Attrs::FILE);
        b.changed_at(now - 5 * 86_400, now);
        ix.load(v, b);
        let on = Options {
            recent: Some(now),
            ..opts()
        };
        let (hits, _) = Searcher::new().search(&ix, "lumen", &on);
        let (off, _) = Searcher::new().search(&ix, "lumen", &opts());
        let score =
            |hits: &[FileHit], n: &str| hits.iter().find(|h| ix.name(h.id) == n).unwrap().score;
        assert_eq!(score(&hits, "Lumen.log"), score(&off, "Lumen.log"));
        assert_eq!(score(&hits, "Lumen.dat"), score(&off, "Lumen.dat"));
        assert_eq!(score(&hits, "Lumen.json"), score(&off, "Lumen.json"));
        assert_eq!(
            score(&hits, "Lumen.md"),
            score(&off, "Lumen.md") + recent_bonus(5 * 86_400)
        );
        assert_eq!(names(&ix, &hits)[0], "Lumen.md");
    }

    #[test]
    fn recent_files_survive_the_pre_rank() {
        let now = 2_000_000_000;
        let mut ix = Index::new();
        let v = ix.add_volume("C:", 5);
        let mut b = Batch::default();
        for k in 0..30_000u64 {
            b.push(10 + k, 5, &format!("lumen archive {k}.dat"), Attrs::FILE);
        }
        b.push(9, 5, "Cobalt lumen sketch.png", Attrs::FILE);
        b.changed_at(now - 600, now);
        ix.load(v, b);
        let on = Options {
            recent: Some(now),
            ..opts()
        };
        let (hits, t) = Searcher::new().search(&ix, "lu", &on);
        assert!(t.pre_ranked);
        assert!(
            names(&ix, &hits).contains(&"Cobalt lumen sketch.png".to_string()),
            "a fresh file was cut before scoring"
        );
    }

    #[test]
    fn recent_bonus_fades() {
        let b: Vec<u32> = [
            0,
            7200,
            86_400 * 2,
            86_400 * 5,
            86_400 * 10,
            86_400 * 20,
            86_400 * 31,
        ]
        .iter()
        .map(|&a| recent_bonus(a))
        .collect();
        assert!(b.windows(2).all(|w| w[0] > w[1]), "{b:?}");
        assert_eq!(b.last(), Some(&0));
    }
}
