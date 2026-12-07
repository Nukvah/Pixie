//! M0 speed spike (throwaway). Reads every file name on a drive, builds the
//! in-memory index from the design doc, then replays typed queries one
//! keystroke at a time and reports how long each keystroke takes.
//!
//! Usage:
//!   speed-spike [C:]              read the NTFS MFT of a drive (Windows, as Administrator)
//!   speed-spike --dir PATH        walk a folder instead (any OS, slower to build)
//!   speed-spike --synthetic N     N made-up names (any OS)
//! Options:
//!   --queries "a b;c"   queries to type, separated by ';'
//!   --rounds N          how many times to type them all (default 3)
//!   --paths             also let a word match the folder path (slower)
//!   --show              print the top results of each query

mod index;
mod mft;
mod search;
mod sources;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use index::Builder;
use search::{Searcher, Timing};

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
];
const GATE_MS: f64 = 16.0;

enum Source {
    Drive(char),
    Dir(PathBuf),
    Synthetic(usize),
}

struct Args {
    source: Source,
    queries: Vec<String>,
    rounds: usize,
    names_only: bool,
    show: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut source = if cfg!(windows) {
        Source::Drive('C')
    } else {
        Source::Synthetic(1_500_000)
    };
    let mut queries: Vec<String> = DEFAULT_QUERIES.iter().map(|s| s.to_string()).collect();
    let mut rounds = 3;
    let mut names_only = true;
    let mut show = false;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--dir" => source = Source::Dir(PathBuf::from(value("--dir")?)),
            "--synthetic" => {
                let v = value("--synthetic")?.replace(['_', ','], "");
                source = Source::Synthetic(v.parse().map_err(|_| "--synthetic needs a number")?);
            }
            "--queries" => {
                queries = value("--queries")?
                    .split(';')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            "--rounds" => {
                rounds = value("--rounds")?
                    .parse()
                    .map_err(|_| "--rounds needs a number")?;
            }
            "--paths" => names_only = false,
            "--show" => show = true,
            "-h" | "--help" => {
                return Err(include_str!("main.rs")
                    .lines()
                    .take_while(|l| l.starts_with("//!"))
                    .map(|l| l.trim_start_matches("//!").trim_start_matches(' '))
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            d if d.len() == 2 && d.ends_with(':') && d.as_bytes()[0].is_ascii_alphabetic() => {
                source = Source::Drive(d.as_bytes()[0].to_ascii_uppercase() as char)
            }
            other => return Err(format!("unknown argument: {other} (try --help)")),
        }
    }
    Ok(Args {
        source,
        queries,
        rounds: rounds.max(1),
        names_only,
        show,
    })
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };

    let (label, root) = match &args.source {
        Source::Drive(d) => (format!("NTFS file table of {d}:"), format!("{d}:\\")),
        Source::Dir(p) => (
            "folder walk (not the MFT)".to_string(),
            p.display().to_string(),
        ),
        Source::Synthetic(n) => (
            format!("{} made-up names", thousands(*n as u64)),
            "~".into(),
        ),
    };
    let root = if root.ends_with(['/', '\\']) || matches!(args.source, Source::Drive(_)) {
        root
    } else {
        format!("{root}{}", index::SEP)
    };
    eprintln!("Reading names ({label})…");

    let start = Instant::now();
    let mut b = Builder::with_capacity(1 << 20);
    match &args.source {
        Source::Drive(d) => {
            if let Err(e) = mft::read_volume(*d, &mut b) {
                eprintln!("Could not read the drive: {e}");
                std::process::exit(1);
            }
        }
        Source::Dir(p) => sources::walk(p, &mut b),
        Source::Synthetic(n) => sources::synthetic(*n, &mut b),
    }
    let read_time = start.elapsed();
    let raw = b.len();
    eprintln!("Building the index for {} names…", thousands(raw as u64));
    let start = Instant::now();
    let idx = b.finish();
    let build_time = start.elapsed();

    let threads = rayon::current_num_threads();
    let mut fresh = Searcher::new(args.names_only);
    let mut typing = Searcher::new(args.names_only);
    // Warm up caches and the thread pool once.
    for q in &args.queries {
        fresh.search(&idx, q, false, &root);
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
                let (_, _, t) = fresh.search(&idx, &typed, false, &root);
                fresh_t.push((typed.clone(), t));
                let (_, _, t) = typing.search(&idx, &typed, true, &root);
                typing_t.push((typed.clone(), t));
            }
        }
    }

    println!("== Pixie M0 speed spike ==");
    println!("source:        {label}");
    println!(
        "entries:       {} ({} folders)",
        thousands(idx.len() as u64),
        thousands(idx.dir_count() as u64)
    );
    println!("read names:    {}", secs(read_time));
    println!("build index:   {}", secs(build_time));
    println!(
        "index memory:  {} MB (peak process memory {})",
        idx.heap_bytes() / 1_000_000,
        sources::peak_memory()
            .map(|b| format!("{} MB", b / 1_000_000))
            .unwrap_or_else(|| "unknown".into())
    );
    println!(
        "threads:       {threads}   matching: {}",
        if args.names_only {
            "names only"
        } else {
            "names, then folder paths (--paths)"
        }
    );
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
        let mut s = Searcher::new(args.names_only);
        for q in &args.queries {
            let (shown, _, t) = s.search(&idx, q, false, &root);
            println!("{q:?}  ({} matches)", thousands(t.survivors as u64));
            for p in shown.iter().take(3) {
                println!("    {p}");
            }
        }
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
        "  median by stage: prefilter {:.1} ms, scoring {:.1} ms, paths {:.2} ms",
        med(&|t| ms(t.filter)),
        med(&|t| ms(t.score)),
        med(&|t| ms(t.paths))
    );
    let mut worst: Vec<&(String, Timing)> = ts.iter().collect();
    worst.sort_by_key(|w| std::cmp::Reverse(w.1.total()));
    let mut seen = std::collections::HashSet::new();
    worst.retain(|(q, _)| seen.insert(q.as_str()));
    println!("  slowest keystrokes:");
    for (q, t) in worst.iter().take(4) {
        println!(
            "    {:<18} {:>6.1} ms  ({} survivors{}; prefilter {:.1}, scoring {:.1})",
            format!("{q:?}"),
            ms(t.total()),
            thousands(t.survivors as u64),
            if t.pre_ranked { ", pre-ranked" } else { "" },
            ms(t.filter),
            ms(t.score)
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

fn thousands(n: u64) -> String {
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
