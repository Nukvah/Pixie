//! File results from the indexer service. A worker thread owns the
//! connection; the UI hands it the latest query and gets the answer back on
//! the UI thread a few milliseconds later. Older queries still waiting are
//! skipped, so fast typing never queues up searches.

use std::path::PathBuf;
use std::sync::mpsc;

use pixie_core::{Item, ItemKind};
use pixie_index::client::Client;
use pixie_index::proto::{Request, Response, WireHit};

pub struct Query {
    pub gen: u32,
    pub text: String,
    pub ext: Option<String>,
    pub limit: u16,
}

#[derive(Clone, Debug)]
pub enum Answer {
    Hits {
        gen: u32,
        hits: Vec<WireHit>,
        /// Every drive has been read once.
        ready: bool,
        entries: u64,
    },
    /// No indexer is answering.
    Unavailable { gen: u32 },
}

pub struct Remote {
    tx: mpsc::Sender<Query>,
}

/// True when an indexer is running right now.
pub fn available() -> bool {
    Client::connect().is_ok()
}

impl Remote {
    /// Starts the worker. `recent` asks the indexer to favour files changed
    /// lately. `deliver` runs on the worker thread and must pass the answer
    /// on to the UI thread.
    pub fn start(recent: bool, deliver: impl Fn(Answer) + Send + 'static) -> Remote {
        let (tx, rx) = mpsc::channel::<Query>();
        std::thread::Builder::new()
            .name("pixie-files".into())
            .spawn(move || {
                let mut client: Option<Client> = None;
                while let Ok(mut q) = rx.recv() {
                    // Only the newest query matters.
                    while let Ok(newer) = rx.try_recv() {
                        q = newer;
                    }
                    let mut req = Request::Search {
                        gen: q.gen,
                        limit: q.limit,
                        query: q.text,
                        ext: q.ext,
                        recent,
                    };
                    // One retry: the indexer may have restarted since.
                    let mut answer = None;
                    for _ in 0..3 {
                        if client.is_none() {
                            client = Client::connect().ok();
                        }
                        let Some(c) = client.as_mut() else { break };
                        match c.request(&req) {
                            Ok(Response::Results {
                                gen,
                                ready,
                                entries,
                                hits,
                            }) => {
                                answer = Some(Answer::Hits {
                                    gen,
                                    hits,
                                    ready,
                                    entries,
                                });
                                break;
                            }
                            // An indexer older than the "recent" option
                            // refuses the request: ask again without it.
                            Ok(Response::Error(_)) if without_recent(&mut req) => {}
                            Ok(_) => break,
                            Err(_) => client = None,
                        }
                    }
                    deliver(answer.unwrap_or(Answer::Unavailable { gen: q.gen }));
                }
            })
            .expect("failed to start the file search thread");
        Remote { tx }
    }

    pub fn search(&self, q: Query) {
        let _ = self.tx.send(q);
    }
}

/// Turns the "recent" option off in `req`; false when it already was.
fn without_recent(req: &mut Request) -> bool {
    match req {
        Request::Search { recent, .. } if *recent => {
            *recent = false;
            true
        }
        _ => false,
    }
}

/// The launcher's item for a file the indexer found.
pub fn item(h: &WireHit) -> Item {
    let target = PathBuf::from(&h.location).join(&h.name);
    let location = h.location.trim_end_matches(['\\', '/']);
    // Keep `C:\` rather than `C:` for files at the top of a drive.
    let location = if location.ends_with(':') {
        h.location.clone()
    } else {
        location.to_string()
    };
    let kind = if h.dir {
        ItemKind::Folder
    } else {
        ItemKind::File
    };
    Item::new(h.name.clone(), location, target, kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_become_items() {
        let sep = std::path::MAIN_SEPARATOR;
        let h = WireHit {
            score: 1,
            dir: false,
            name: "Starfall.txt".into(),
            location: format!("{sep}data{sep}Cobalt"),
            name_hits: vec![],
            location_hits: vec![],
        };
        let it = item(&h);
        assert_eq!(it.kind, ItemKind::File);
        assert_eq!(it.location, format!("{sep}data{sep}Cobalt"));
        assert_eq!(
            it.target,
            PathBuf::from(format!("{sep}data{sep}Cobalt{sep}Starfall.txt"))
        );
    }
}
