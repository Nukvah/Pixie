//! State shared by the drive readers and the connections: the index behind
//! a read-write lock, and how one connection is answered.

use std::io::{Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::Instant;

use pixie_index::index::Stamp;
use pixie_index::proto::{read_frame, write_frame, Request, Response, Status, WireHit};
use pixie_index::search::Options;
use pixie_index::{EntryId, Index, Searcher};

/// Where a drive's entries stand in its change journal, and when they were
/// last saved.
#[derive(Clone, Copy, Debug)]
pub struct Position {
    pub letter: char,
    pub stamp: Stamp,
    /// The journal position last saved to disk, and when.
    pub saved: Option<(i64, Instant)>,
}

pub struct Shared {
    pub index: RwLock<Index>,
    /// Drives still being read for the first time.
    pub pending: AtomicUsize,
    /// One slot per volume, filled once a drive is read and following its
    /// journal. Changed only while the index write lock is held (or with
    /// the index untouched), so under the read lock it agrees with the
    /// index. Lock order: index, then this.
    pub positions: Mutex<Vec<Option<Position>>>,
}

impl Shared {
    pub fn new(index: Index, pending: usize) -> Self {
        let volumes = index.volume_names().len();
        Shared {
            index: RwLock::new(index),
            pending: AtomicUsize::new(pending),
            positions: Mutex::new(vec![None; volumes]),
        }
    }

    pub fn positions(&self) -> std::sync::MutexGuard<'_, Vec<Option<Position>>> {
        self.positions.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn ready(&self) -> bool {
        self.pending.load(Ordering::Acquire) == 0
    }

    pub fn read(&self) -> std::sync::RwLockReadGuard<'_, Index> {
        self.index.read().unwrap_or_else(|e| e.into_inner())
    }

    pub fn write(&self) -> std::sync::RwLockWriteGuard<'_, Index> {
        self.index.write().unwrap_or_else(|e| e.into_inner())
    }

    pub fn status(&self) -> Status {
        let ix = self.read();
        Status {
            ready: self.ready(),
            entries: ix.len() as u64,
            volumes: ix.volume_names(),
            memory_bytes: ix.heap_bytes() as u64,
        }
    }
}

/// Folders a client must not see: the other user profiles next to its own
/// (`C:\Users\<someone else>`). Public stays visible.
pub fn other_profiles(ix: &Index, own_profile: &str) -> Vec<EntryId> {
    let Some(own) = ix.find_path(own_profile) else {
        return Vec::new();
    };
    let users = ix.parent(own);
    if users == pixie_index::NONE {
        return Vec::new();
    }
    ix.children(users)
        .into_iter()
        .filter(|&c| c != own && ix.is_dir(c) && !ix.name(c).eq_ignore_ascii_case("Public"))
        .collect()
}

/// Answers one connection until the client hangs up. `identify` runs once,
/// after the first message arrives, and returns the client's profile
/// folder when it can be told.
pub fn serve_client<S: Read + Write>(
    shared: &Shared,
    stream: &mut S,
    identify: impl FnOnce(&mut S) -> Option<String>,
) -> std::io::Result<()> {
    let mut searcher = Searcher::new();
    let mut identify = Some(identify);
    let mut profile: Option<String> = None;
    let mut hidden: Vec<EntryId> = Vec::new();
    // Recomputed whenever entry ids may have been renumbered.
    let mut hidden_epoch = u64::MAX;
    while let Some(payload) = read_frame(stream)? {
        if let Some(f) = identify.take() {
            profile = f(stream);
        }
        let resp = match Request::decode(&payload) {
            Err(e) => Response::Error(e.to_string()),
            Ok(Request::Status) => Response::Status(shared.status()),
            Ok(Request::Search {
                gen,
                limit,
                query,
                ext,
                recent,
            }) => {
                let ix = shared.read();
                if hidden_epoch != ix.epoch() {
                    hidden = profile
                        .as_deref()
                        .map(|p| other_profiles(&ix, p))
                        .unwrap_or_default();
                    hidden_epoch = ix.epoch();
                    searcher.reset();
                }
                let opts = Options {
                    limit: limit as usize,
                    ext,
                    hidden: hidden.clone(),
                    recent: recent.then(pixie_index::index::now_secs),
                };
                let (hits, _) = searcher.search(&ix, &query, &opts);
                let to_u16 = |v: Vec<u32>| {
                    v.into_iter()
                        .map(|x| x.min(u16::MAX as u32) as u16)
                        .collect()
                };
                let hits = hits
                    .into_iter()
                    .map(|h| WireHit {
                        score: h.score,
                        dir: ix.is_dir(h.id),
                        name: ix.name(h.id).to_string(),
                        location: ix.parent_path(h.id),
                        name_hits: to_u16(h.name_hits),
                        location_hits: to_u16(h.path_hits),
                    })
                    .collect();
                Response::Results {
                    gen,
                    ready: shared.ready(),
                    entries: ix.len() as u64,
                    hits,
                }
            }
        };
        write_frame(stream, &resp.encode())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixie_index::index::{Attrs, Batch};
    use pixie_index::proto::read_frame;

    /// An in-memory connection: reads the given requests, collects replies.
    struct Pipe {
        input: std::io::Cursor<Vec<u8>>,
        output: Vec<u8>,
    }
    impl Read for Pipe {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            self.input.read(b)
        }
    }
    impl Write for Pipe {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.output.write(b)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn shared() -> Shared {
        let mut ix = Index::new();
        let v = ix.add_volume("C:", 5);
        let mut b = Batch::default();
        b.push(10, 5, "Users", Attrs::DIR);
        b.push(11, 10, "Mirelle", Attrs::DIR);
        b.push(12, 10, "Cobalt", Attrs::DIR);
        b.push(13, 10, "Public", Attrs::DIR);
        b.push(14, 11, "starfall-notes.txt", Attrs::FILE);
        b.push(15, 12, "starfall-plan.txt", Attrs::FILE);
        b.push(16, 13, "starfall-poster.png", Attrs::FILE);
        ix.load(v, b);
        Shared::new(ix, 0)
    }

    fn talk(shared: &Shared, reqs: &[Request], profile: Option<&str>) -> Vec<Response> {
        let mut input = Vec::new();
        for r in reqs {
            write_frame(&mut input, &r.encode()).unwrap();
        }
        write_frame(&mut input, &[0xde, 0xad]).unwrap();
        let mut pipe = Pipe {
            input: std::io::Cursor::new(input),
            output: Vec::new(),
        };
        let p = profile.map(str::to_string);
        serve_client(shared, &mut pipe, |_| p).unwrap();
        let mut out = &pipe.output[..];
        let mut resps = Vec::new();
        while let Some(f) = read_frame(&mut out).unwrap() {
            resps.push(Response::decode(&f).unwrap());
        }
        resps
    }

    #[test]
    fn answers_searches_and_hides_other_profiles() {
        let s = shared();
        let search = Request::Search {
            gen: 9,
            limit: 10,
            query: "starfall".into(),
            ext: None,
            recent: true,
        };
        let resps = talk(&s, &[Request::Status, search], Some(r"C:\Users\Mirelle"));
        assert_eq!(resps.len(), 3, "status, results, and an error for garbage");
        let Response::Status(st) = &resps[0] else {
            panic!("{resps:?}")
        };
        assert!(st.ready);
        assert_eq!(st.entries, 8);
        let Response::Results { gen, hits, .. } = &resps[1] else {
            panic!("{resps:?}")
        };
        assert_eq!(*gen, 9);
        let mut names: Vec<&str> = hits.iter().map(|h| h.name.as_str()).collect();
        names.sort();
        assert_eq!(names, vec!["starfall-notes.txt", "starfall-poster.png"]);
        let notes = hits
            .iter()
            .find(|h| h.name == "starfall-notes.txt")
            .unwrap();
        assert_eq!(
            notes.location,
            format!("C:{0}Users{0}Mirelle", std::path::MAIN_SEPARATOR)
        );
        assert!(matches!(resps[2], Response::Error(_)));
    }

    #[test]
    fn without_a_known_profile_nothing_is_hidden() {
        let s = shared();
        let search = Request::Search {
            gen: 1,
            limit: 10,
            query: "starfall".into(),
            ext: None,
            recent: true,
        };
        let resps = talk(&s, &[search], None);
        let Response::Results { hits, .. } = &resps[0] else {
            panic!()
        };
        assert_eq!(hits.len(), 3);
    }
}
