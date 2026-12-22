//! What differs between two texts, line by line and word by word, as rows
//! of a side-by-side view.

use std::collections::HashMap;
use std::ops::Range;
use std::time::{Duration, Instant};

use similar::{capture_diff_slices_deadline, Algorithm, DiffOp};

/// Equal lines shown before and after a difference.
const CONTEXT: usize = 3;
/// Fewer equal lines than this are shown rather than folded.
const MIN_FOLD: usize = 4;
/// Most rows shown, so that huge clips don't slow the window down.
pub const MAX_ROWS: usize = 2000;
/// Longer lines are shortened where both texts agree.
const LONG_LINE: usize = 2000;
/// Characters kept on each side of a shortened stretch.
const KEEP: usize = 80;
/// Changed lines pair up when at least this much of them agrees.
const ALIKE: f32 = 0.4;
/// Larger blocks of changed lines are paired in order, not by likeness.
const MAX_PAIRING: usize = 10_000;
/// After this long the rest is compared roughly.
const TIME: Duration = Duration::from_millis(400);

/// A stretch of a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub text: String,
    /// The other text doesn't have it.
    pub changed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Its number in its text, from 1.
    pub number: usize,
    pub parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// The same line in both texts.
    Same(Line, Line),
    /// Lines that differ, or one that only one text has.
    Differ(Option<Line>, Option<Line>),
    /// This many equal lines are left out.
    Fold(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Identical,
    /// Every line is equal; only line endings or the last line break aren't.
    LineBreaks,
    /// This many rows differ.
    Differ(usize),
}

#[derive(Clone, Debug)]
pub struct Comparison {
    pub outcome: Outcome,
    /// Empty unless lines differ.
    pub rows: Vec<Row>,
    /// Rows or parts of very long lines are missing from `rows`.
    pub cut: bool,
}

/// Compares two texts. Windows and Unix line endings count as equal.
pub fn compare(left: &str, right: &str) -> Comparison {
    let done = |outcome| Comparison {
        outcome,
        rows: Vec::new(),
        cut: false,
    };
    if left == right {
        return done(Outcome::Identical);
    }
    let a: Vec<&str> = left.lines().collect();
    let b: Vec<&str> = right.lines().collect();
    if a == b {
        return done(Outcome::LineBreaks);
    }

    let deadline = Instant::now() + TIME;
    let mut out = Builder::default();
    let (mut i, mut j) = (0, 0);
    for (old, new) in equal_runs(&a, &b, deadline) {
        out.changed_block(&a, &b, i..old.start, j..new.start, deadline);
        out.equal_block(&a, old.clone(), new.start, new.end == b.len());
        (i, j) = (old.end, new.end);
    }
    out.changed_block(&a, &b, i..a.len(), j..b.len(), deadline);
    Comparison {
        outcome: Outcome::Differ(out.differing),
        rows: out.rows,
        cut: out.cut,
    }
}

/// The stretches both have, in order.
fn equal_runs(a: &[&str], b: &[&str], deadline: Instant) -> Vec<(Range<usize>, Range<usize>)> {
    capture_diff_slices_deadline(Algorithm::Myers, a, b, Some(deadline))
        .into_iter()
        .filter_map(|op| match op {
            DiffOp::Equal {
                old_index,
                new_index,
                len,
            } => Some((old_index..old_index + len, new_index..new_index + len)),
            _ => None,
        })
        .collect()
}

#[derive(Default)]
struct Builder {
    rows: Vec<Row>,
    differing: usize,
    cut: bool,
}

impl Builder {
    fn push(&mut self, row: Row) {
        if self.rows.len() < MAX_ROWS {
            self.rows.push(row);
        } else {
            self.cut = true;
        }
    }

    fn line(&mut self, index: usize, mut parts: Vec<Part>) -> Line {
        self.cut |= shorten(&mut parts);
        for p in &mut parts {
            p.text = printable(&p.text, p.changed);
        }
        Line {
            number: index + 1,
            parts,
        }
    }

    /// Lines both texts have; the middle of a long run is folded away.
    fn equal_block(&mut self, a: &[&str], old: Range<usize>, new_start: usize, last: bool) {
        let n = old.len();
        let before = if old.start == 0 && new_start == 0 {
            0
        } else {
            CONTEXT
        };
        let after = if last && old.end == a.len() {
            0
        } else {
            CONTEXT
        };
        let hidden = n.saturating_sub(before + after);
        let fold = if hidden >= MIN_FOLD {
            before..before + hidden
        } else {
            n..n
        };
        for k in (0..fold.start).chain(fold.end..n) {
            if k == fold.end && !fold.is_empty() {
                self.push(Row::Fold(hidden));
            }
            if self.rows.len() >= MAX_ROWS {
                self.cut = true;
                return;
            }
            let same = |text: &str| {
                vec![Part {
                    text: text.into(),
                    changed: false,
                }]
            };
            let text = a[old.start + k];
            let left = self.line(old.start + k, same(text));
            let right = self.line(new_start + k, same(text));
            self.push(Row::Same(left, right));
        }
        if fold.end == n && !fold.is_empty() {
            self.push(Row::Fold(hidden));
        }
    }

    /// Lines that differ between two equal runs. Lines that are alike stand
    /// side by side with their changed words marked.
    fn changed_block(
        &mut self,
        a: &[&str],
        b: &[&str],
        old: Range<usize>,
        new: Range<usize>,
        deadline: Instant,
    ) {
        let (mut i, mut j) = (old.start, new.start);
        for (x, y) in pair_up(&a[old.clone()], &b[new.clone()], deadline) {
            let (x, y) = (old.start + x, new.start + y);
            self.unlike(a, b, i..x, j..y);
            self.differing += 1;
            if self.rows.len() < MAX_ROWS {
                let (l, r) = changed_words(a[x], b[y], deadline);
                let (l, r) = (self.line(x, l), self.line(y, r));
                self.push(Row::Differ(Some(l), Some(r)));
            } else {
                self.cut = true;
            }
            (i, j) = (x + 1, y + 1);
        }
        self.unlike(a, b, i..old.end, j..new.end);
    }

    /// Lines with nothing like them in the other text, marked whole.
    fn unlike(&mut self, a: &[&str], b: &[&str], old: Range<usize>, new: Range<usize>) {
        let n = old.len().max(new.len());
        self.differing += n;
        for k in 0..n {
            if self.rows.len() >= MAX_ROWS {
                self.cut = true;
                return;
            }
            let mut side = |lines: &[&str], range: &Range<usize>| {
                let index = range.start + k;
                (index < range.end).then(|| {
                    let part = Part {
                        text: lines[index].into(),
                        changed: true,
                    };
                    self.line(index, vec![part])
                })
            };
            let row = Row::Differ(side(a, &old), side(b, &new));
            self.push(row);
        }
    }
}

/// Which lines of two changed blocks belong together, in order: the pairing
/// with the most likeness in total.
fn pair_up(a: &[&str], b: &[&str], deadline: Instant) -> Vec<(usize, usize)> {
    let (n, m) = (a.len(), b.len());
    if n == 0 || m == 0 {
        return Vec::new();
    }
    if n * m > MAX_PAIRING || Instant::now() > deadline {
        return (0..n.min(m)).map(|i| (i, i)).collect();
    }
    let a_words: Vec<_> = a.iter().map(|l| word_counts(l)).collect();
    let b_words: Vec<_> = b.iter().map(|l| word_counts(l)).collect();
    let mut like = vec![0.0f32; n * m];
    for i in 0..n {
        if Instant::now() > deadline {
            break;
        }
        for j in 0..m {
            let l = likeness(a[i], b[j], &a_words[i], &b_words[j]);
            like[i * m + j] = if l >= ALIKE { l } else { 0.0 };
        }
    }
    // best[i][j]: the most likeness lines i.. and j.. can reach.
    let w = m + 1;
    let mut best = vec![0.0f32; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let l = like[i * m + j];
            let paired = if l > 0.0 {
                l + best[(i + 1) * w + j + 1]
            } else {
                0.0
            };
            best[i * w + j] = paired.max(best[(i + 1) * w + j]).max(best[i * w + j + 1]);
        }
    }
    let mut pairs = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        let here = best[i * w + j];
        let l = like[i * m + j];
        if l > 0.0 && here == l + best[(i + 1) * w + j + 1] {
            pairs.push((i, j));
            i += 1;
            j += 1;
        } else if here == best[(i + 1) * w + j] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pairs
}

fn word_counts(line: &str) -> HashMap<&str, usize> {
    let mut counts = HashMap::new();
    for w in words(line) {
        if !w.trim().is_empty() {
            *counts.entry(w).or_insert(0) += 1;
        }
    }
    counts
}

/// From 0 (nothing in common) to 1 (equal but for spaces).
fn likeness(
    a: &str,
    b: &str,
    a_words: &HashMap<&str, usize>,
    b_words: &HashMap<&str, usize>,
) -> f32 {
    let size = |c: &HashMap<&str, usize>| c.iter().map(|(w, n)| w.len() * n).sum::<usize>();
    let total = size(a_words) + size(b_words);
    if total == 0 {
        return 1.0;
    }
    let common: usize = a_words
        .iter()
        .map(|(w, n)| w.len() * n.min(b_words.get(w).unwrap_or(&0)))
        .sum();
    let by_words = 2.0 * common as f32 / total as f32;
    let (start, end) = common_ends(a, b);
    let by_ends = (start + end) as f32 / a.len().max(b.len()) as f32;
    by_words.max(by_ends)
}

/// Bytes that two texts share at the start and, beyond those, at the end.
fn common_ends(a: &str, b: &str) -> (usize, usize) {
    let start: usize = a
        .chars()
        .zip(b.chars())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len_utf8())
        .sum();
    let end: usize = a[start..]
        .chars()
        .rev()
        .zip(b[start..].chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len_utf8())
        .sum();
    (start, end)
}

/// Splits a line into words, runs of spaces and single other characters.
fn words(line: &str) -> Vec<&str> {
    #[derive(PartialEq, Clone, Copy)]
    enum Class {
        Word,
        Space,
        Other,
    }
    let class = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            Class::Word
        } else if c.is_whitespace() {
            Class::Space
        } else {
            Class::Other
        }
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut last = None;
    for (i, c) in line.char_indices() {
        let now = class(c);
        if last.is_some_and(|l| l != now || now == Class::Other) {
            out.push(&line[start..i]);
            start = i;
        }
        last = Some(now);
    }
    if start < line.len() {
        out.push(&line[start..]);
    }
    out
}

/// Two lines with the words that differ marked.
fn changed_words(a: &str, b: &str, deadline: Instant) -> (Vec<Part>, Vec<Part>) {
    let (aw, bw) = (words(a), words(b));
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let mut changed = |old: &[&str], new: &[&str]| {
        let (old, new) = (old.concat(), new.concat());
        let (start, end) = common_ends(&old, &new);
        // Within a long word, such as an id, only what differs is marked.
        let (start, end) = if 3 * (start + end) >= 2 * old.len().max(new.len()) {
            (start, end)
        } else {
            (0, 0)
        };
        for (side, text) in [(&mut left, &old), (&mut right, &new)] {
            add(side, &text[..start], false);
            add(side, &text[start..text.len() - end], true);
            add(side, &text[text.len() - end..], false);
        }
    };
    let (mut i, mut j) = (0, 0);
    let mut runs = equal_runs(&aw, &bw, deadline);
    // A lone space between two changed words is marked with them.
    let count = runs.len();
    let mut k = 0;
    runs.retain(|(old, new)| {
        k += 1;
        let inside = k > 1 && k < count && old.start > 0 && new.start > 0;
        !(inside && aw[old.clone()].iter().all(|w| w.trim().is_empty()))
    });
    for (old, new) in runs {
        changed(&aw[i..old.start], &bw[j..new.start]);
        let same = aw[old.clone()].concat();
        changed(&[&same], &[&same]);
        (i, j) = (old.end, new.end);
    }
    changed(&aw[i..], &bw[j..]);
    (left, right)
}

fn add(parts: &mut Vec<Part>, text: &str, changed: bool) {
    if text.is_empty() {
        return;
    }
    match parts.last_mut() {
        Some(p) if p.changed == changed => p.text.push_str(text),
        _ => parts.push(Part {
            text: text.into(),
            changed,
        }),
    }
}

/// Shortens a very long line where nothing changed, then to a hard limit.
/// Whether something that differs was left out.
fn shorten(parts: &mut Vec<Part>) -> bool {
    let long = |parts: &[Part]| parts.iter().map(|p| p.text.len()).sum::<usize>() > LONG_LINE;
    if !long(parts) {
        return false;
    }
    for p in parts.iter_mut().filter(|p| !p.changed) {
        let n = p.text.chars().count();
        if n > 3 * KEEP {
            let head: String = p.text.chars().take(KEEP).collect();
            let tail: String = p.text.chars().skip(n - KEEP).collect();
            p.text = format!("{head} … {tail}");
        }
    }
    let mut room = 2 * LONG_LINE;
    let mut cut = false;
    parts.retain_mut(|p| {
        if room == 0 {
            cut |= p.changed;
            return false;
        }
        let n = p.text.chars().count();
        if n > room {
            p.text = p.text.chars().take(room).chain(['…']).collect();
            cut |= p.changed;
            room = 0;
        } else {
            room -= n;
        }
        true
    });
    cut
}

/// Tabs get a width, and an arrow where they are the difference; other
/// control characters become spaces.
fn printable(text: &str, changed: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' if changed => out.push_str("→   "),
            '\t' => out.push_str("    "),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "[x]" around what is marked; "-" where a side has no line.
    fn show(line: &Option<Line>) -> String {
        match line {
            None => "-".into(),
            Some(l) => l
                .parts
                .iter()
                .map(|p| match p.changed {
                    true => format!("[{}]", p.text),
                    false => p.text.clone(),
                })
                .collect(),
        }
    }

    fn rows(a: &str, b: &str) -> Vec<String> {
        compare(a, b)
            .rows
            .iter()
            .map(|r| match r {
                Row::Same(l, _) => show(&Some(l.clone())),
                Row::Differ(l, r) => format!("{} | {}", show(l), show(r)),
                Row::Fold(n) => format!("~{n}"),
            })
            .collect()
    }

    #[test]
    fn equal_texts_and_line_endings() {
        let outcome = |a, b| compare(a, b).outcome;
        assert_eq!(outcome("Starfall", "Starfall"), Outcome::Identical);
        assert_eq!(outcome("a\r\nb", "a\nb"), Outcome::LineBreaks);
        assert_eq!(outcome("a\n", "a"), Outcome::LineBreaks);
        assert_eq!(outcome("a", "a "), Outcome::Differ(1));
        assert_eq!(outcome("", "a"), Outcome::Differ(1));
    }

    #[test]
    fn marks_the_words_that_differ() {
        assert_eq!(
            rows(
                "Meet at noon by the old gate",
                "Meet at ten by the old gate"
            ),
            ["Meet at [noon] by the old gate | Meet at [ten] by the old gate"]
        );
        assert_eq!(
            rows("one two three four five", "one four five"),
            ["one [two three ]four five | one four five"]
        );
        assert_eq!(rows("Starfall", "Mirelle"), ["[Starfall] | [Mirelle]"]);
    }

    #[test]
    fn neighbouring_changed_words_are_marked_together() {
        assert_eq!(
            rows(
                "take the red boat to Moonforge",
                "take the big ship to Moonforge"
            ),
            ["take the [red boat] to Moonforge | take the [big ship] to Moonforge"]
        );
    }

    #[test]
    fn marks_only_the_differing_part_of_long_words() {
        assert_eq!(
            rows("id-1234567890", "id-1234507890"),
            ["id-12345[6]7890 | id-12345[0]7890"]
        );
        assert_eq!(
            rows("on Tuesday", "on Thursday"),
            ["on [Tuesday] | on [Thursday]"]
        );
        assert_eq!(rows("órák", "óráké"), ["órák | órák[é]"]);
    }

    #[test]
    fn an_added_line_does_not_shift_its_neighbours() {
        assert_eq!(
            rows(
                "name = Starfall\nport = 80",
                "size = big\nname = Moonforge\nport = 8080\nend"
            ),
            [
                "- | [size = big]",
                "name = [Starfall] | name = [Moonforge]",
                "port = [80] | port = [8080]",
                "- | [end]"
            ]
        );
    }

    #[test]
    fn numbers_follow_each_text() {
        let c = compare("a\nb", "x y z\na\nb");
        assert_eq!(c.outcome, Outcome::Differ(1));
        let Row::Same(l, r) = &c.rows[1] else {
            panic!("{:?}", c.rows)
        };
        assert_eq!((l.number, r.number), (1, 2));
    }

    #[test]
    fn long_equal_runs_fold() {
        let lines: Vec<String> = (1..=30).map(|n| format!("line {n}")).collect();
        let a = lines.join("\n");
        let b = a.replace("line 15\n", "changed\n");
        assert_eq!(
            rows(&a, &b),
            [
                "~11",
                "line 12",
                "line 13",
                "line 14",
                "[line 15] | [changed]",
                "line 16",
                "line 17",
                "line 18",
                "~12"
            ]
        );
        // A change in the first line leaves the fold at the end.
        assert_eq!(rows(&a, &format!("new\n{a}")).last().unwrap(), "~27");
    }

    #[test]
    fn spaces_and_tabs_show() {
        assert_eq!(rows("\tx = 1", "    x = 1"), ["[→   ]x = 1 | [    ]x = 1"]);
        assert_eq!(rows("end", "end  "), ["end | end[  ]"]);
    }

    #[test]
    fn long_lines_keep_the_difference() {
        let a = format!("{}noon{}", "word ".repeat(2000), " word".repeat(2000));
        let b = a.replace("noon", "ten");
        let c = compare(&a, &b);
        assert!(!c.cut);
        let Row::Differ(Some(l), Some(r)) = &c.rows[0] else {
            panic!()
        };
        assert!(l.parts.iter().any(|p| p.changed && p.text == "noon"));
        assert!(r.parts.iter().any(|p| p.changed && p.text == "ten"));
        assert!(l.parts.iter().map(|p| p.text.len()).sum::<usize>() < 500);
    }

    #[test]
    fn huge_texts_are_cut_and_stay_quick() {
        let text = |step: usize| {
            (0..60_000)
                .map(|n| format!("row {} of {step}", n * step))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let started = Instant::now();
        let c = compare(&text(3), &text(7));
        assert!(c.cut);
        assert_eq!(c.rows.len(), MAX_ROWS);
        assert!(started.elapsed() < Duration::from_secs(10));
        let one_line = |s: &str| s.repeat(100_000);
        assert!(compare(&one_line("ab cd "), &one_line("ef cd gh ")).cut);
        assert!(started.elapsed() < Duration::from_secs(20));
    }
}
