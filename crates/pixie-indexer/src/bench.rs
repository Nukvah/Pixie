//! `pixie-indexer bench`: the M0 speed spike, now run against the real
//! index and search. Reads every name, then types queries one keystroke at
//! a time and reports time per keystroke and memory.

use std::time::{Duration, Instant};

use pixie_index::index::Batch;
use pixie_index::search::{Options, Timing};
use pixie_index::{Index, Searcher};

use crate::sources;
use crate::Source;

const DEFAULT_QUERIES: &[&str] = &[
    "report",
    "invoice 2024",
    "readme",
    "setup exe",
    "mainrs",
    "screenshot png",
    "budget xlsx",
    "mtg notes",
    "cfg json",
    "zq",
    // One wrong letter each.
    "raport",
    "invocie pdf",
    "screnshot",
];
const GATE_MS: f64 = 16.0;

pub struct BenchArgs {
    pub source: Source,
    pub queries: Vec<String>,
    pub rounds: usize,
    pub show: bool,
    /// Favour recently changed files, as the launcher's option does.
    pub recent: bool,
}

pub fn default_queries() -> Vec<String> {
    DEFAULT_QUERIES.iter().map(|s| s.to_string()).collect()
}

pub fn run(args: BenchArgs) -> Result<(), String> {
    let mut ix = Index::new();
    let (label, vol) = match &args.source {
        Source::Drive(d) => (
            format!("NTFS file table of {d}:"),
            ix.add_volume(&format!("{d}:"), crate::usn::ROOT_RECORD),
        ),
        Source::Dir(p) => (
            "folder walk (not the file table)".to_string(),
            ix.add_volume(&crate::dir_volume_name(p), sources::WALK_ROOT),
        ),
        Source::Synthetic(n) => (
            format!("{} made-up names", thousands(*n as u64)),
            ix.add_volume("~", sources::WALK_ROOT),
        ),
    };
    eprintln!("Reading names ({label})…");
    let start = Instant::now();
    let mut batch = Batch::default();
    #[allow(unused_mut)]
    let mut recent_from_journal: Vec<(u64, u32)> = Vec::new();
    match &args.source {
        #[cfg(windows)]
        Source::Drive(d) => {
            let vol =
                crate::ntfs::Volume::open(*d).map_err(|e| format!("Could not open {d}: {e}"))?;
            vol.read_mft(&mut batch)
                .map_err(|e| format!("Could not read the file table of {d}: {e}"))?;
            if args.recent {
                let j = vol.journal().map_err(|e| e.to_string())?;
                let n = vol.read_history(&j, &mut recent_from_journal);
                eprintln!(
                    "{} recent changes in the change journal",
                    thousands(n as u64)
                );
            }
        }
        #[cfg(not(windows))]
        Source::Drive(_) => {
            return Err(
                "reading a drive's file table works on Windows only; use --dir or --synthetic"
                    .into(),
            )
        }
        Source::Dir(p) => sources::walk(p, &mut batch),
        Source::Synthetic(n) => sources::synthetic(*n, &mut batch),
    }
    let read_time = start.elapsed();
    eprintln!(
        "Building the index for {} names…",
        thousands(batch.len() as u64)
    );
    let start = Instant::now();
    ix.load(vol, batch);
    for (frn, t) in recent_from_journal {
        ix.touch(vol, frn, t);
    }
    let build_time = start.elapsed();
    let mem_after_build = sources::memory();

    let threads = rayon::current_num_threads();
    let opts = Options {
        limit: 50,
        recent: args.recent.then(pixie_index::index::now_secs),
        ..Default::default()
    };
    let mut fresh = Searcher::new();
    let mut typing = Searcher::new();
    for q in &args.queries {
        fresh.reset();
        fresh.search(&ix, q, &opts);
    }

    let mut fresh_t: Vec<(String, Timing)> = Vec::new();
    let mut typing_t: Vec<(String, Timing)> = Vec::new();
    for _ in 0..args.rounds {
        for q in &args.queries {
            typing.reset();
            let mut typed = String::new();
            for c in q.chars() {
                typed.push(c);
                if typed.trim().is_empty() || c == ' ' {
                    continue;
                }
                fresh.reset();
                let (_, t) = fresh.search(&ix, &typed, &opts);
                fresh_t.push((typed.clone(), t));
                let (_, t) = typing.search(&ix, &typed, &opts);
                typing_t.push((typed.clone(), t));
            }
        }
    }

    let mb = |b: usize| format!("{} MB", b / 1_000_000);
    let per_million = ix.heap_bytes() as f64 / (ix.len().max(1) as f64 / 1e6) / 1e6;
    println!("== Pixie index benchmark ==");
    println!("source:        {label}");
    println!("entries:       {}", thousands(ix.len() as u64));
    println!("read names:    {}", secs(read_time));
    println!("build index:   {}", secs(build_time));
    println!(
        "index memory:  {} ({per_million:.0} MB per million entries)",
        mb(ix.heap_bytes())
    );
    match mem_after_build {
        Some((now, peak)) => println!(
            "process:       {} after build (peak {} while reading)",
            mb(now),
            mb(peak)
        ),
        None => println!("process:       unknown"),
    }
    println!("threads:       {threads}");
    if args.recent {
        println!(
            "recent:        favoured ({} entries changed in the last {} days)",
            thousands(ix.recent_count() as u64),
            pixie_index::index::RECENT_DAYS
        );
    }
    println!(
        "keystrokes:    {} per mode ({} queries x {} rounds)",
        typing_t.len(),
        args.queries.len(),
        args.rounds
    );
    println!();
    report("every keystroke scans all names", &fresh_t);
    report("while typing (reuses last survivors)", &typing_t);

    let p99 = percentile(&typing_t, 0.99);
    println!(
        "gate (p99 while typing < {GATE_MS} ms): {}  ({p99:.1} ms)",
        if p99 < GATE_MS { "PASS" } else { "FAIL" }
    );

    if args.show {
        println!();
        let mut s = Searcher::new();
        for q in &args.queries {
            let (hits, t) = s.search(&ix, q, &opts);
            println!(
                "{q:?}  ({} name matches{})",
                thousands(t.survivors as u64),
                if t.path_survivors > 0 {
                    format!(", {} by folder path", thousands(t.path_survivors as u64))
                } else {
                    String::new()
                } + &if t.typo_survivors > 0 {
                    format!(
                        ", {} with a wrong letter",
                        thousands(t.typo_survivors as u64)
                    )
                } else {
                    String::new()
                }
            );
            for h in hits.iter().take(if args.recent { 5 } else { 3 }) {
                let age = match (opts.recent, ix.changed_at(h.id)) {
                    (Some(now), Some(t)) => format!("  (changed {})", ago(now.saturating_sub(t))),
                    _ => String::new(),
                };
                println!("    {:>4}  {}{age}", h.score, ix.path(h.id));
            }
        }
    }
    Ok(())
}

fn ago(secs: u32) -> String {
    match secs {
        s if s < 3600 => format!("{} min ago", s / 60),
        s if s < 86_400 => format!("{} h ago", s / 3600),
        s => format!("{} days ago", s / 86_400),
    }
}

fn report(title: &str, ts: &[(String, Timing)]) {
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let med = |f: &dyn Fn(&Timing) -> f64| {
        let mut v: Vec<f64> = ts.iter().map(|(_, t)| f(t)).collect();
        v.sort_by(|a, b| a.total_cmp(b));
        v.get(v.len() / 2).copied().unwrap_or(0.0)
    };
    println!("{title}:");
    println!(
        "  total   median {:.1} ms   p99 {:.1} ms   max {:.1} ms",
        percentile(ts, 0.5),
        percentile(ts, 0.99),
        percentile(ts, 1.0)
    );
    println!(
        "  median by stage: prefilter {:.1} ms, scoring {:.1} ms, wrong letter {:.1} ms, folder paths {:.1} ms",
        med(&|t| ms(t.filter)),
        med(&|t| ms(t.score)),
        med(&|t| ms(t.typo)),
        med(&|t| ms(t.path))
    );
    let mut worst: Vec<&(String, Timing)> = ts.iter().collect();
    worst.sort_by_key(|w| std::cmp::Reverse(w.1.total()));
    let mut seen = std::collections::HashSet::new();
    worst.retain(|(q, _)| seen.insert(q.as_str()));
    println!("  slowest keystrokes:");
    for (q, t) in worst.iter().take(4) {
        println!(
            "    {:<18} {:>6.1} ms  ({} survivors{}{}; prefilter {:.1}, scoring {:.1}, wrong letter {:.1}, paths {:.1})",
            format!("{q:?}"),
            ms(t.total()),
            thousands(t.survivors as u64),
            if t.pre_ranked { ", pre-ranked" } else { "" },
            if t.path_survivors > 0 {
                format!(", {} by path", thousands(t.path_survivors as u64))
            } else {
                String::new()
            },
            ms(t.filter),
            ms(t.score),
            ms(t.typo),
            ms(t.path)
        );
    }
    println!();
}

fn percentile(ts: &[(String, Timing)], p: f64) -> f64 {
    let mut v: Vec<f64> = ts
        .iter()
        .map(|(_, t)| t.total().as_secs_f64() * 1000.0)
        .collect();
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let k = ((v.len() as f64 * p).ceil() as usize).clamp(1, v.len()) - 1;
    v[k]
}

fn secs(d: Duration) -> String {
    format!("{:.2} s", d.as_secs_f64())
}

pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
