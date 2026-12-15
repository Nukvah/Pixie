//! Pixie's indexer: keeps every file and folder name on the computer's
//! drives in memory, keeps it current as files change, and answers the
//! launcher's searches over a local pipe.
//!
//! Usage:
//!   pixie-indexer install            Windows, as Administrator: install and start the service
//!   pixie-indexer uninstall          Windows, as Administrator: stop and remove the service
//!   pixie-indexer run [C: D: …]      run in this terminal instead of as a service
//!                                    (Windows, as Administrator; default: every fixed NTFS drive)
//!   pixie-indexer run --dir PATH     index one folder with a plain walk, no live updates (any OS)
//!   pixie-indexer status             ask the running indexer how it is doing
//!   pixie-indexer query [--recent] TEXT
//!                                    search through the running indexer, as the launcher does
//!                                    (--recent: favour files changed lately)
//!   pixie-indexer bench [C: | --dir PATH | --synthetic N] [--queries "a b;c"] [--rounds N] [--show] [--recent]
//!                                    time search per keystroke without starting a server

mod bench;
mod log;
#[cfg(windows)]
mod ntfs;
mod server;
#[cfg(windows)]
mod service;
mod shared;
mod sources;
mod usn;

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

use pixie_index::client::Client;
use pixie_index::index::Batch;
use pixie_index::proto::{Request, Response};
use pixie_index::Index;

use shared::Shared;

pub enum Source {
    Drive(char),
    Dir(PathBuf),
    Synthetic(usize),
}

fn usage() -> String {
    include_str!("main.rs")
        .lines()
        .skip_while(|l| !l.starts_with("//! Usage:"))
        .take_while(|l| l.starts_with("//!"))
        .map(|l| l.trim_start_matches("//!").trim_start_matches(' '))
        .collect::<Vec<_>>()
        .join("\n")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("");
    let rest = args.get(1..).unwrap_or(&[]);
    let result = match cmd {
        "run" => parse_sources(rest).and_then(|s| {
            let shared = start(s)?;
            server::serve(shared).map_err(|e| e.to_string())
        }),
        "status" => status(),
        "query" => query(rest),
        "bench" => parse_bench(rest).and_then(bench::run),
        #[cfg(windows)]
        "install" => service::install(),
        #[cfg(windows)]
        "uninstall" => service::uninstall(),
        #[cfg(windows)]
        "service" => service::run(),
        "-h" | "--help" | "help" | "" => {
            println!("{}", usage());
            Ok(())
        }
        other => Err(format!("unknown command: {other}\n\n{}", usage())),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn drive_arg(a: &str) -> Option<char> {
    let b = a.as_bytes();
    (matches!(b.len(), 2 | 3)
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && b.get(2).is_none_or(|&c| c == b'\\'))
    .then(|| b[0].to_ascii_uppercase() as char)
}

fn parse_sources(args: &[String]) -> Result<Vec<Source>, String> {
    let mut out = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--dir" {
            let p = it.next().ok_or("--dir needs a folder")?;
            out.push(Source::Dir(PathBuf::from(p)));
        } else if let Some(d) = drive_arg(a) {
            out.push(Source::Drive(d));
        } else {
            return Err(format!("unknown argument: {a} (try --help)"));
        }
    }
    if out.is_empty() {
        #[cfg(windows)]
        out.extend(ntfs::ntfs_drives().into_iter().map(Source::Drive));
        #[cfg(not(windows))]
        return Err("say which folder to index: pixie-indexer run --dir PATH".into());
    }
    if out.is_empty() {
        return Err("no fixed NTFS drives found".into());
    }
    Ok(out)
}

fn parse_bench(args: &[String]) -> Result<bench::BenchArgs, String> {
    let mut b = bench::BenchArgs {
        source: if cfg!(windows) {
            Source::Drive('C')
        } else {
            Source::Synthetic(1_500_000)
        },
        queries: bench::default_queries(),
        rounds: 3,
        show: false,
        recent: false,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--dir" => b.source = Source::Dir(PathBuf::from(value("--dir")?)),
            "--synthetic" => {
                let v = value("--synthetic")?.replace(['_', ','], "");
                b.source = Source::Synthetic(v.parse().map_err(|_| "--synthetic needs a number")?);
            }
            "--queries" => {
                b.queries = value("--queries")?
                    .split(';')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            "--rounds" => {
                b.rounds = value("--rounds")?
                    .parse::<usize>()
                    .map_err(|_| "--rounds needs a number")?
                    .max(1)
            }
            "--show" => b.show = true,
            "--recent" => b.recent = true,
            d => match drive_arg(d) {
                Some(c) => b.source = Source::Drive(c),
                None => return Err(format!("unknown argument: {d} (try --help)")),
            },
        }
    }
    Ok(b)
}

/// Name shown at the start of paths under a walked folder.
pub fn dir_volume_name(p: &Path) -> String {
    let s = p.to_string_lossy();
    let t = s.trim_end_matches(['/', '\\']);
    if t.is_empty() {
        s.into_owned()
    } else {
        t.to_string()
    }
}

/// Adds every source as a volume and starts reading them in the
/// background. Searches are answered meanwhile, from what is read so far.
pub fn start(sources: Vec<Source>) -> Result<Arc<Shared>, String> {
    let mut ix = Index::new();
    let mut jobs = Vec::new();
    for s in sources {
        match s {
            Source::Drive(d) => jobs.push((
                ix.add_volume(&format!("{d}:"), usn::ROOT_RECORD),
                Source::Drive(d),
            )),
            Source::Dir(p) => {
                let v = ix.add_volume(&dir_volume_name(&p), sources::WALK_ROOT);
                jobs.push((v, Source::Dir(p)));
            }
            Source::Synthetic(_) => return Err("made-up names are for bench only".into()),
        }
    }
    let shared = Arc::new(Shared::new(ix, jobs.len()));
    #[cfg(windows)]
    if jobs.iter().any(|(_, s)| matches!(s, Source::Drive(_))) {
        ntfs::store::spawn_saver(shared.clone());
    }
    for (vol, src) in jobs {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name(format!("pixie-volume-{vol}"))
            .spawn(move || match src {
                #[cfg(windows)]
                Source::Drive(d) => ntfs::run_volume(&shared, vol, d),
                #[cfg(not(windows))]
                Source::Drive(d) => {
                    log!("{d}: reading drives works on Windows only");
                    shared.pending.fetch_sub(1, Ordering::AcqRel);
                }
                Source::Dir(p) => {
                    let t = Instant::now();
                    let mut b = Batch::default();
                    sources::walk(&p, &mut b);
                    let n = b.len();
                    shared.write().load(vol, b);
                    shared.pending.fetch_sub(1, Ordering::AcqRel);
                    log!(
                        "{}: {} names in {:.1} s (folder walk, no live updates)",
                        p.display(),
                        bench::thousands(n as u64),
                        t.elapsed().as_secs_f64()
                    );
                }
                Source::Synthetic(_) => {}
            })
            .map_err(|e| e.to_string())?;
    }
    Ok(shared)
}

fn connect() -> Result<Client, String> {
    Client::connect().map_err(|e| {
        format!(
            "No indexer is answering at {} ({e}). Start it with `pixie-indexer run` or install the service.",
            pixie_index::client::address().display()
        )
    })
}

fn status() -> Result<(), String> {
    let mut c = connect()?;
    match c.request(&Request::Status).map_err(|e| e.to_string())? {
        Response::Status(s) => {
            println!(
                "{}: {} files and folders on {} — index uses {} MB",
                if s.ready {
                    "ready"
                } else {
                    "still reading drives"
                },
                bench::thousands(s.entries),
                s.volumes.join(" "),
                s.memory_bytes / 1_000_000
            );
            Ok(())
        }
        other => Err(format!("unexpected answer: {other:?}")),
    }
}

fn query(args: &[String]) -> Result<(), String> {
    let mut ext = None;
    let mut recent = false;
    let mut words = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--ext" {
            ext = it.next().cloned();
        } else if a == "--recent" {
            recent = true;
        } else {
            words.push(a.as_str());
        }
    }
    let mut c = connect()?;
    let req = Request::Search {
        gen: 1,
        limit: 20,
        query: words.join(" "),
        ext,
        recent,
    };
    // The first search warms up the connection; time the second.
    c.request(&req).map_err(|e| e.to_string())?;
    let t = Instant::now();
    let resp = c.request(&req).map_err(|e| e.to_string())?;
    let took = t.elapsed();
    match resp {
        Response::Results {
            hits,
            entries,
            ready,
            ..
        } => {
            for h in &hits {
                let sep = if h.location.ends_with(['\\', '/']) {
                    ""
                } else {
                    std::path::MAIN_SEPARATOR_STR
                };
                println!(
                    "{:>4}  {}{sep}{}{}",
                    h.score,
                    h.location,
                    h.name,
                    if h.dir {
                        std::path::MAIN_SEPARATOR_STR
                    } else {
                        ""
                    }
                );
            }
            println!(
                "{} results from {} names in {:.1} ms (round trip){}",
                hits.len(),
                bench::thousands(entries),
                took.as_secs_f64() * 1000.0,
                if ready {
                    ""
                } else {
                    " — still reading drives"
                }
            );
            Ok(())
        }
        Response::Error(e) => Err(e),
        other => Err(format!("unexpected answer: {other:?}")),
    }
}
