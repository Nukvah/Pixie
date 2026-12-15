//! Fuzzy matching and ranking.
//!
//! Each entry is matched on its name first. If the name alone does not
//! contain the query, or contains it only weakly (a word's letters spread
//! thin across it), it is matched on its full path instead, so that
//! `dwnld rpt` still finds `Downloads/report.pdf`, at a lower score.
//! Only files and folders fall back to the path; for apps and commands the
//! location is a description, and matching it would only add noise.
//! A word of four letters or more with one wrong letter (`lumne`) also
//! matches, scored as the word typed right minus a penalty (see
//! [`crate::typo`]).
//! Final score = fuzzy score + type boost + frecency boost − depth penalty.

use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use nucleo_matcher::chars::{normalize, to_lower_case};
use nucleo_matcher::pattern::{AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::Utf32Str as Hay;
use nucleo_matcher::{Config, Matcher, Utf32Str};

use crate::item::{Item, ItemKind};
use crate::query::Query;
use crate::typo::{self, Typo};

/// A ranked result, pointing into [`Index::items`].
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub idx: usize,
    pub score: u32,
    /// Character positions in the item's name that matched, sorted.
    pub name_hits: Vec<usize>,
    /// Character positions in the item's location that matched, sorted.
    pub location_hits: Vec<usize>,
}

/// All searchable items plus what Pixie has learned about which ones get opened.
pub struct Index {
    items: Vec<Item>,
    /// `location + separator + name`, built once so matching never allocates.
    full: Vec<String>,
    frecency: Frecency,
    name_matcher: Matcher,
    path_matcher: Matcher,
    buf: Vec<char>,
}

/// Which items a query may return at all (commands only, one extension…).
type Filter = Box<dyn Fn(&Item) -> bool>;

const SEP: char = std::path::MAIN_SEPARATOR;
/// Bonus for matching in the name rather than only in the path.
const NAME_BONUS: u32 = 40;
/// A word scoring below this many points per letter matched with its
/// letters spread thin. (A letter matched alone scores 16; runs and word
/// starts add more.) pixie-index uses the same rule.
const WEAK_PER_LETTER: u32 = 18;
const WEAK_PENALTY: u32 = 60;
/// A name found only by forgiving a wrong letter ranks below the same name
/// typed right, as far as a weak match does. pixie-index uses the same.
const TYPO_PENALTY: u32 = WEAK_PENALTY;

/// How an item matched, which decides the letters that light up.
#[derive(Clone, Debug, PartialEq)]
enum By {
    Name,
    Path,
    /// The query as the name writes it, with a wrong letter fixed.
    Typo(String),
}

impl Index {
    pub fn new(items: Vec<Item>) -> Self {
        let full = items.iter().map(full_text).collect();
        Index {
            items,
            full,
            frecency: Frecency::default(),
            name_matcher: Matcher::new(Config::DEFAULT),
            path_matcher: Matcher::new(Config::DEFAULT.match_paths()),
            buf: Vec::new(),
        }
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Adds items, for example when a background scan finishes.
    pub fn extend(&mut self, more: impl IntoIterator<Item = Item>) {
        for it in more {
            self.full.push(full_text(&it));
            self.items.push(it);
        }
    }

    pub fn frecency(&self) -> &Frecency {
        &self.frecency
    }

    pub fn set_frecency(&mut self, f: Frecency) {
        self.frecency = f;
    }

    /// Remembers that the user opened this item, so it ranks higher next time.
    pub fn record_open(&mut self, idx: usize) {
        if let Some(it) = self.items.get(idx) {
            let key = frecency_key(it);
            self.frecency.record(&key, now_secs());
        }
    }

    /// Remembers that the user opened an item that may not be in this
    /// index (a file found by the indexer service), and adds it so it is
    /// listed among recent items.
    pub fn record_open_item(&mut self, item: &Item) {
        let key = frecency_key(item);
        self.frecency.record(&key, now_secs());
        if !self
            .items
            .iter()
            .any(|i| i.target == item.target && i.kind == item.kind)
        {
            self.extend([item.clone()]);
        }
    }

    /// A file or folder was renamed from `from` to `to`: its entry and its
    /// history follow it.
    pub fn renamed(&mut self, from: &Path, to: &Path) {
        let name = to
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        for k in 0..self.items.len() {
            if self.items[k].target == from {
                self.items[k].target = to.to_path_buf();
                self.items[k].name = name.clone();
                self.full[k] = full_text(&self.items[k]);
            }
        }
        self.frecency
            .rename(&from.to_string_lossy(), &to.to_string_lossy());
    }

    /// The boost frecency gives an item now. Lets results ranked elsewhere
    /// (by the indexer) be merged with this index's results.
    pub fn boost_for(&self, item: &Item) -> u32 {
        self.frecency_boost(item, now_secs())
    }

    /// Returns up to `limit` results for the query, best first.
    /// Calculator queries return nothing here; the UI evaluates them.
    pub fn search(&mut self, query: &Query, limit: usize) -> Vec<Hit> {
        let now = now_secs();
        let (text, keep): (&str, Filter) = match query {
            Query::Calc(_) => return Vec::new(),
            Query::Empty => return self.recent(limit, now),
            Query::Commands(t) => (t, Box::new(|i: &Item| i.kind == ItemKind::Command)),
            Query::Search {
                text,
                ext: Some(ext),
            } => {
                let ext = ext.clone();
                (
                    text,
                    Box::new(move |i: &Item| i.extension().as_deref() == Some(ext.as_str())),
                )
            }
            Query::Search { text, ext: None } => (text, Box::new(|_: &Item| true)),
        };

        let pattern = Pattern::parse(text, CaseMatching::Ignore, Normalization::Smart);
        let first_word = text.split_whitespace().next().unwrap_or("").to_lowercase();
        // Words that may have a wrong letter. Words with search syntax in
        // them (`^`, `$`, `!`, `'`) mean exactly what they say.
        let words: Vec<Vec<u8>> = text
            .split_whitespace()
            .map(|w| fold(w).into_bytes())
            .collect();
        let plain = !text.contains(['^', '$', '!', '\'', '\\', '/']);
        let typos: Vec<Option<Typo>> = words
            .iter()
            .map(|w| plain.then(|| Typo::new(w)).flatten())
            .collect();
        let any_typo = typos.iter().any(Option::is_some);
        let mut scored: Vec<(u32, usize, By)> = Vec::new();
        for (idx, item) in self.items.iter().enumerate() {
            if !keep(item) {
                continue;
            }
            let by_name = if text.is_empty() {
                Some((0, false))
            } else {
                score_words(
                    &pattern,
                    Utf32Str::new(&item.name, &mut self.buf),
                    &mut self.name_matcher,
                )
                .map(|(s, weak)| {
                    let s = s + NAME_BONUS + start_bonus(&item.name, &first_word);
                    (if weak { s - WEAK_PENALTY.min(s) } else { s }, weak)
                })
            };
            let by_path = || {
                pattern.score(
                    Utf32Str::new(&self.full[idx], &mut self.buf),
                    &mut self.path_matcher,
                )
            };
            let has_path = matches!(item.kind, ItemKind::File | ItemKind::Folder);
            let mut found = match by_name {
                Some((s, false)) => Some((s, By::Name)),
                Some((s, true)) => match has_path.then(by_path).flatten() {
                    Some(p) if p > s => Some((p, By::Path)),
                    _ => Some((s, By::Name)),
                },
                None => has_path.then(by_path).flatten().map(|p| (p, By::Path)),
            };
            // A wrong letter, unless the name already matches well.
            if any_typo && !matches!(by_name, Some((_, false))) {
                let fixed = typo_score(
                    &words,
                    &typos,
                    &item.name,
                    &mut self.name_matcher,
                    &mut self.buf,
                );
                if let Some((s, fix)) = fixed {
                    if found.as_ref().is_none_or(|(raw, _)| s > *raw) {
                        found = Some((s, By::Typo(fix)));
                    }
                }
            }
            let Some((raw, by)) = found else {
                continue;
            };
            let score = raw + item.kind.boost() + self.frecency_boost(item, now)
                - depth_penalty(&item.location).min(raw + item.kind.boost());
            scored.push((score, idx, by));
        }

        top_k(&mut scored, limit);
        scored
            .into_iter()
            .map(|(score, idx, by)| self.hit(&pattern, idx, score, by))
            .collect()
    }

    /// With an empty query, show what was opened recently.
    fn recent(&self, limit: usize, now: u64) -> Vec<Hit> {
        let mut scored: Vec<(u32, usize, By)> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(idx, it)| {
                let b = self.frecency_boost(it, now);
                (b > 0).then_some((b, idx, By::Name))
            })
            .collect();
        top_k(&mut scored, limit);
        scored
            .into_iter()
            .map(|(score, idx, _)| Hit {
                idx,
                score,
                name_hits: vec![],
                location_hits: vec![],
            })
            .collect()
    }

    fn frecency_boost(&self, item: &Item, now: u64) -> u32 {
        if self.frecency.is_empty() {
            return 0;
        }
        let w = self.frecency.weight(&frecency_key(item), now);
        (w * 12.0).min(120.0) as u32
    }

    fn hit(&mut self, pattern: &Pattern, idx: usize, score: u32, by: By) -> Hit {
        let mut idxs = Vec::new();
        let item = &self.items[idx];
        let fixed;
        let pattern = match &by {
            By::Typo(fix) => {
                fixed = Pattern::new(
                    fix,
                    CaseMatching::Ignore,
                    Normalization::Smart,
                    AtomKind::Fuzzy,
                );
                &fixed
            }
            _ => pattern,
        };
        let (name_hits, location_hits) = if by != By::Path {
            pattern.indices(
                Utf32Str::new(&item.name, &mut self.buf),
                &mut self.name_matcher,
                &mut idxs,
            );
            (
                sorted(idxs.into_iter().map(|i| i as usize).collect()),
                Vec::new(),
            )
        } else {
            pattern.indices(
                Utf32Str::new(&self.full[idx], &mut self.buf),
                &mut self.path_matcher,
                &mut idxs,
            );
            // Split positions in "location<SEP>name" back into the two parts.
            let loc_len = item.location.chars().count() as u32;
            let mut name = Vec::new();
            let mut loc = Vec::new();
            for i in idxs {
                if i < loc_len {
                    loc.push(i as usize);
                } else if i > loc_len {
                    name.push((i - loc_len - 1) as usize);
                }
            }
            (sorted(name), sorted(loc))
        };
        Hit {
            idx,
            score,
            name_hits,
            location_hits,
        }
    }
}

/// The fuzzy score of every word, summed, and whether any word matched
/// weakly. `None` when a word does not match.
fn score_words(pattern: &Pattern, hay: Hay<'_>, m: &mut Matcher) -> Option<(u32, bool)> {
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

/// The score of a name that matches only with a wrong letter in a word,
/// and the query as the name writes it.
fn typo_score(
    words: &[Vec<u8>],
    typos: &[Option<Typo>],
    name: &str,
    m: &mut Matcher,
    buf: &mut Vec<char>,
) -> Option<(u32, String)> {
    let folded;
    let (hay, ascii) = if name.is_ascii() {
        (name.as_bytes(), true)
    } else {
        folded = fold(name);
        (folded.as_bytes(), false)
    };
    // The quick check first: most names have no such word at all.
    if !typos.iter().flatten().any(|t| t.is_in(hay, ascii)) {
        return None;
    }
    let refs: Vec<&[u8]> = words.iter().map(Vec::as_slice).collect();
    let fix = typo::corrected(&refs, typos, hay, ascii)?;
    let pattern = Pattern::new(
        &fix,
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let (s, weak) = score_words(&pattern, Utf32Str::new(name, buf), m)?;
    let first = fix.split(' ').next().unwrap_or("");
    let s = s + NAME_BONUS + start_bonus(name, first);
    let minus = TYPO_PENALTY + if weak { WEAK_PENALTY } else { 0 };
    Some((s - minus.min(s), fix))
}

/// Case and accents, one character for one, as nucleo and pixie-index do.
fn fold(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii() {
                c.to_ascii_lowercase()
            } else {
                to_lower_case(normalize(c))
            }
        })
        .collect()
}

/// Typing the start of a name, or of a word in it, should beat letters
/// scattered across a long name, even when the long name is an app.
fn start_bonus(name: &str, first_word: &str) -> u32 {
    if first_word.is_empty() {
        return 0;
    }
    let lower = name.to_lowercase();
    if lower.starts_with(first_word) {
        60
    } else if lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| w.starts_with(first_word))
    {
        30
    } else {
        0
    }
}

fn full_text(i: &Item) -> String {
    if i.location.is_empty() {
        i.name.clone()
    } else {
        format!("{}{SEP}{}", i.location, i.name)
    }
}

fn sorted(mut v: Vec<usize>) -> Vec<usize> {
    v.sort_unstable();
    v.dedup();
    v
}

/// Keeps the `k` best entries, sorted best first, ties broken by shorter index
/// (earlier items, which are apps and commands, win ties).
fn top_k(v: &mut Vec<(u32, usize, By)>, k: usize) {
    let cmp = |a: &(u32, usize, By), b: &(u32, usize, By)| b.0.cmp(&a.0).then(a.1.cmp(&b.1));
    if v.len() > k && k > 0 {
        v.select_nth_unstable_by(k - 1, cmp);
        v.truncate(k);
    }
    v.truncate(k);
    v.sort_unstable_by(cmp);
}

/// Deep paths and hidden folders sink.
fn depth_penalty(location: &str) -> u32 {
    let depth = location.chars().filter(|&c| c == '/' || c == '\\').count() as u32;
    let hidden = location
        .split(['/', '\\'])
        .any(|seg| seg.starts_with('.') && seg.len() > 1) as u32;
    (depth * 2).min(24) + hidden * 30
}

fn frecency_key(i: &Item) -> String {
    if i.target.as_os_str().is_empty() {
        format!("cmd:{}", i.name)
    } else {
        i.target.to_string_lossy().into_owned()
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// How often and how recently each item was opened. Each open adds 1 to a
/// weight that halves every two weeks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frecency {
    entries: HashMap<String, (f64, u64)>,
}

const HALF_LIFE_SECS: f64 = 14.0 * 24.0 * 3600.0;

impl Frecency {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn weight(&self, key: &str, now: u64) -> f64 {
        match self.entries.get(key) {
            Some(&(w, at)) => w * decay(now.saturating_sub(at)),
            None => 0.0,
        }
    }

    /// Keys with the highest weight now, best first.
    pub fn top_keys(&self, n: usize, now: u64) -> Vec<String> {
        let mut v: Vec<(f64, &String)> = self
            .entries
            .keys()
            .map(|k| (self.weight(k, now), k))
            .collect();
        v.sort_by(|a, b| b.0.total_cmp(&a.0));
        v.into_iter().take(n).map(|(_, k)| k.clone()).collect()
    }

    /// Moves the history of `from` to `to`.
    pub fn rename(&mut self, from: &str, to: &str) {
        if let Some(e) = self.entries.remove(from) {
            self.entries.insert(to.to_string(), e);
        }
    }

    pub fn record(&mut self, key: &str, now: u64) {
        let w = self.weight(key, now) + 1.0;
        self.entries.insert(key.to_string(), (w, now));
    }

    /// One `weight<TAB>unix-seconds<TAB>key` line per entry.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for (k, (w, at)) in &self.entries {
            out.push_str(&format!("{w:.4}\t{at}\t{k}\n"));
        }
        out
    }

    /// Reads what [`Frecency::to_text`] wrote, skipping lines it can't parse.
    pub fn from_text(text: &str) -> Self {
        let mut entries = HashMap::new();
        for line in text.lines() {
            let mut parts = line.splitn(3, '\t');
            if let (Some(w), Some(at), Some(k)) = (parts.next(), parts.next(), parts.next()) {
                if let (Ok(w), Ok(at)) = (w.parse(), at.parse()) {
                    entries.insert(k.to_string(), (w, at));
                }
            }
        }
        Frecency { entries }
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .map(|t| Self::from_text(&t))
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, self.to_text())
    }
}

fn decay(age_secs: u64) -> f64 {
    0.5f64.powf(age_secs as f64 / HALF_LIFE_SECS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(parts: &[&str]) -> String {
        parts.join(&SEP.to_string())
    }

    fn index() -> Index {
        Index::new(vec![
            Item::new(
                "Report Viewer",
                "Start Menu",
                p(&["apps", "Report Viewer.lnk"]),
                ItemKind::App,
            ),
            Item::new("Sleep", "Put the computer to sleep", "", ItemKind::Command),
            Item::new("Lock", "Lock the screen", "", ItemKind::Command),
            Item::new(
                "report-2026-q3.pdf",
                p(&["home", "Downloads"]),
                p(&["home", "Downloads", "report-2026-q3.pdf"]),
                ItemKind::File,
            ),
            Item::new(
                "Reports",
                p(&["work", "Starfall"]),
                p(&["work", "Starfall", "Reports"]),
                ItemKind::Folder,
            ),
            Item::new(
                "reply-template.txt",
                p(&["home", "Documents"]),
                p(&["home", "Documents", "reply-template.txt"]),
                ItemKind::File,
            ),
            Item::new(
                "moonforge.toml",
                p(&["home", ".config", "moonforge"]),
                p(&["home", ".config", "moonforge", "moonforge.toml"]),
                ItemKind::File,
            ),
        ])
    }

    fn names(ix: &mut Index, q: &str) -> Vec<String> {
        let hits = ix.search(&Query::parse(q), 10);
        hits.iter()
            .map(|h| ix.items()[h.idx].name.clone())
            .collect()
    }

    #[test]
    fn apps_rank_first_for_equal_matches() {
        let mut ix = index();
        let n = names(&mut ix, "rep");
        assert_eq!(n[0], "Report Viewer");
        assert!(n.contains(&"report-2026-q3.pdf".to_string()));
        assert!(n.contains(&"Reports".to_string()));
    }

    #[test]
    fn name_starts_beat_scattered_app_matches() {
        let mut ix = index();
        ix.extend([Item::new(
            "Image Tool (color depth)",
            "Start Menu",
            "img.lnk",
            ItemKind::App,
        )]);
        let n = names(&mut ix, "rep");
        let scattered = n.iter().position(|x| x.starts_with("Image Tool")).unwrap();
        let folder = n.iter().position(|x| x == "Reports").unwrap();
        assert!(folder < scattered, "{n:?}");
    }

    #[test]
    fn skipped_letters_match_across_path() {
        let mut ix = index();
        let hits = ix.search(&Query::parse("dwnld rpt"), 10);
        assert!(!hits.is_empty());
        let top = &hits[0];
        assert_eq!(ix.items()[top.idx].name, "report-2026-q3.pdf");
        assert!(
            !top.location_hits.is_empty(),
            "path letters are highlighted"
        );
        assert!(!top.name_hits.is_empty(), "name letters are highlighted");
    }

    #[test]
    fn thin_name_matches_lose_to_the_folder_they_abbreviate() {
        let mut ix = index();
        ix.extend([Item::new(
            "RedpWinStelHelperd.dll",
            p(&["sys"]),
            p(&["sys", "RedpWinStelHelperd.dll"]),
            ItemKind::File,
        )]);
        let n = names(&mut ix, "dwnld rpt");
        assert_eq!(n[0], "report-2026-q3.pdf", "{n:?}");
    }

    #[test]
    fn name_hits_point_at_matched_letters() {
        let mut ix = index();
        let hits = ix.search(&Query::parse("rv"), 10);
        let h = hits
            .iter()
            .find(|h| ix.items()[h.idx].name == "Report Viewer")
            .unwrap();
        assert_eq!(h.name_hits, vec![0, 7]);
    }

    #[test]
    fn forgives_one_wrong_letter() {
        let mut ix = index();
        ix.extend([Item::new(
            "Moonforge Studio",
            "Start Menu",
            "moonforge.lnk",
            ItemKind::App,
        )]);
        let hits = ix.search(&Query::parse("moonfroge"), 10);
        assert_eq!(ix.items()[hits[0].idx].name, "Moonforge Studio");
        // The letters of the name light up, as if typed right.
        assert_eq!(hits[0].name_hits, (0..9).collect::<Vec<_>>());
        let n = names(&mut ix, "raport");
        assert!(n.contains(&"report-2026-q3.pdf".to_string()), "{n:?}");
        // Typed right, the same name scores more.
        let typed = ix.search(&Query::parse("report"), 10);
        let fixed = ix.search(&Query::parse("raport"), 10);
        let score = |hits: &[Hit], n: &str| {
            hits.iter()
                .find(|h| ix.items()[h.idx].name == n)
                .unwrap()
                .score
        };
        assert_eq!(
            score(&typed, "report-2026-q3.pdf"),
            score(&fixed, "report-2026-q3.pdf") + TYPO_PENALTY
        );
        // Search syntax means exactly what it says; short words and two
        // wrong letters are not forgiven.
        assert!(names(&mut ix, "'raport").is_empty());
        assert!(names(&mut ix, "slep").contains(&"Sleep".to_string()));
        assert!(names(&mut ix, "slxp").is_empty());
        assert!(names(&mut ix, "rapirx").is_empty());
    }

    #[test]
    fn command_prefix_only_returns_commands() {
        let mut ix = index();
        assert_eq!(names(&mut ix, "> sl"), vec!["Sleep"]);
        assert_eq!(names(&mut ix, ">").len(), 2);
    }

    #[test]
    fn extension_filter() {
        let mut ix = index();
        assert_eq!(names(&mut ix, "ext:pdf"), vec!["report-2026-q3.pdf"]);
        assert_eq!(names(&mut ix, "ext:txt rep"), vec!["reply-template.txt"]);
    }

    #[test]
    fn hidden_folders_sink() {
        let mut ix = index();
        ix.extend([Item::new(
            "moonforge.toml",
            p(&["work", "moonforge"]),
            p(&["work", "moonforge", "moonforge.toml"]),
            ItemKind::File,
        )]);
        let hits = ix.search(&Query::parse("moonforge"), 10);
        assert!(ix.items()[hits[0].idx].location.contains("work"));
    }

    #[test]
    fn opening_an_item_raises_it_and_lists_it_as_recent() {
        let mut ix = index();
        assert!(ix.search(&Query::Empty, 10).is_empty());
        let reports = ix.items().iter().position(|i| i.name == "Reports").unwrap();
        for _ in 0..5 {
            ix.record_open(reports);
        }
        assert_eq!(names(&mut ix, "rep")[0], "Reports");
        let recent = ix.search(&Query::Empty, 10);
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].idx, reports);
    }

    #[test]
    fn items_opened_from_elsewhere_are_remembered() {
        let mut ix = index();
        let found = Item::new(
            "Lumen.txt",
            p(&["data", "Cobalt"]),
            p(&["data", "Cobalt", "Lumen.txt"]),
            ItemKind::File,
        );
        assert_eq!(ix.boost_for(&found), 0);
        ix.record_open_item(&found);
        ix.record_open_item(&found);
        assert!(ix.boost_for(&found) > 0);
        assert_eq!(
            ix.items().iter().filter(|i| i.name == "Lumen.txt").count(),
            1
        );
        let recent = ix.search(&Query::Empty, 10);
        assert_eq!(ix.items()[recent[0].idx].name, "Lumen.txt");
        assert_eq!(
            ix.frecency().top_keys(5, now_secs()),
            vec![found.target.to_string_lossy().into_owned()]
        );
    }

    #[test]
    fn renamed_items_keep_their_history() {
        let mut ix = index();
        let from = std::path::PathBuf::from(p(&["work", "Starfall", "Reports"]));
        let to = std::path::PathBuf::from(p(&["work", "Starfall", "Archive"]));
        let k = ix.items().iter().position(|i| i.target == from).unwrap();
        ix.record_open(k);
        ix.renamed(&from, &to);
        assert_eq!(ix.items()[k].name, "Archive");
        assert_eq!(names(&mut ix, "archive"), vec!["Archive"]);
        assert!(ix.boost_for(&ix.items()[k].clone()) > 0);
    }

    #[test]
    fn frecency_decays_and_round_trips() {
        let mut f = Frecency::default();
        f.record("starfall", 0);
        f.record("starfall", 0);
        assert!((f.weight("starfall", 0) - 2.0).abs() < 1e-9);
        let two_weeks = HALF_LIFE_SECS as u64;
        assert!((f.weight("starfall", two_weeks) - 1.0).abs() < 1e-6);
        let back = Frecency::from_text(&f.to_text());
        assert!((back.weight("starfall", 0) - 2.0).abs() < 1e-3);
        assert_eq!(Frecency::from_text("garbage\n1\tx\ty"), Frecency::default());
    }
}
