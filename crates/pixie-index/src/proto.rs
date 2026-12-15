//! Messages between the launcher and the indexer service, in a compact
//! binary format. Every message is a frame: a 4-byte little-endian length,
//! then a version byte, a type byte and the fields.
//!
//! The service runs privileged, so decoding never trusts its input: every
//! length is checked, oversized frames are refused, and a bad message is an
//! error, never a panic.

use std::io::{self, Read, Write};

pub const VERSION: u8 = 1;
/// Largest frame either side accepts.
pub const MAX_FRAME: usize = 1 << 20;
/// Most results one search may ask for.
pub const MAX_LIMIT: u16 = 500;
/// Pipe name on Windows; on Linux a socket path in the runtime folder.
pub const PIPE_NAME: &str = r"\\.\pipe\pixie-indexer";
pub const SOCKET_NAME: &str = "pixie-indexer.sock";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Search {
        /// Echoed back, so the launcher can drop answers to old keystrokes.
        gen: u32,
        limit: u16,
        query: String,
        /// Only files with this extension.
        ext: Option<String>,
        /// Favour files changed recently. Sent as a trailing flags byte, and
        /// only when set, so a launcher with it off still talks to an older
        /// indexer.
        recent: bool,
    },
    Status,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireHit {
    pub score: u32,
    pub dir: bool,
    pub name: String,
    /// The folder that holds it.
    pub location: String,
    pub name_hits: Vec<u16>,
    pub location_hits: Vec<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    /// Every drive has been read once.
    pub ready: bool,
    pub entries: u64,
    pub volumes: Vec<String>,
    pub memory_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    Results {
        gen: u32,
        ready: bool,
        entries: u64,
        hits: Vec<WireHit>,
    },
    Status(Status),
    Error(String),
}

const T_SEARCH: u8 = 1;
const T_STATUS: u8 = 2;
const T_RESULTS: u8 = 0x81;
const T_STATUS_REPLY: u8 = 0x82;
const T_ERROR: u8 = 0xEE;
/// Bits of a search's trailing flags byte.
const F_RECENT: u8 = 1;

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    /// Strings longer than 64 KiB are cut on a character boundary.
    fn str(&mut self, s: &str) {
        let mut end = s.len().min(u16::MAX as usize);
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        self.u16(end as u16);
        self.0.extend_from_slice(&s.as_bytes()[..end]);
    }
    fn list(&mut self, v: &[u16]) {
        let n = v.len().min(u8::MAX as usize);
        self.u8(n as u8);
        for &x in &v[..n] {
            self.u16(x);
        }
    }
}

struct In<'a>(&'a [u8]);

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        if self.0.len() < n {
            return Err(bad("message ends early"));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> io::Result<u16> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> io::Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> io::Result<u64> {
        let mut a = [0u8; 8];
        a.copy_from_slice(self.take(8)?);
        Ok(u64::from_le_bytes(a))
    }
    fn str(&mut self) -> io::Result<String> {
        let n = self.u16()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| bad("text is not UTF-8"))
    }
    fn list(&mut self) -> io::Result<Vec<u16>> {
        let n = self.u8()? as usize;
        (0..n).map(|_| self.u16()).collect()
    }
    fn end(&self) -> io::Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(bad("extra bytes after the message"))
        }
    }
}

fn header(t: u8) -> Out {
    let mut o = Out::default();
    o.u8(VERSION);
    o.u8(t);
    o
}

fn open(payload: &[u8]) -> io::Result<(u8, In<'_>)> {
    let mut r = In(payload);
    if r.u8()? != VERSION {
        return Err(bad("the launcher and the indexer are different versions"));
    }
    let t = r.u8()?;
    Ok((t, r))
}

impl Request {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Request::Search {
                gen,
                limit,
                query,
                ext,
                recent,
            } => {
                let mut o = header(T_SEARCH);
                o.u32(*gen);
                o.u16(*limit);
                o.str(query);
                o.str(ext.as_deref().unwrap_or(""));
                if *recent {
                    o.u8(F_RECENT);
                }
                o.0
            }
            Request::Status => header(T_STATUS).0,
        }
    }

    pub fn decode(payload: &[u8]) -> io::Result<Request> {
        let (t, mut r) = open(payload)?;
        let req = match t {
            T_SEARCH => {
                let gen = r.u32()?;
                let limit = r.u16()?.min(MAX_LIMIT);
                let query = r.str()?;
                let ext = Some(r.str()?).filter(|e| !e.is_empty());
                let flags = if r.0.is_empty() { 0 } else { r.u8()? };
                Request::Search {
                    gen,
                    limit,
                    query,
                    ext,
                    recent: flags & F_RECENT != 0,
                }
            }
            T_STATUS => Request::Status,
            _ => return Err(bad("unknown request")),
        };
        r.end()?;
        Ok(req)
    }
}

impl Response {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Response::Results {
                gen,
                ready,
                entries,
                hits,
            } => {
                let mut o = header(T_RESULTS);
                o.u32(*gen);
                o.u8(*ready as u8);
                o.u64(*entries);
                let n = hits.len().min(MAX_LIMIT as usize);
                o.u16(n as u16);
                for h in &hits[..n] {
                    o.u32(h.score);
                    o.u8(h.dir as u8);
                    o.str(&h.name);
                    o.str(&h.location);
                    o.list(&h.name_hits);
                    o.list(&h.location_hits);
                }
                o.0
            }
            Response::Status(s) => {
                let mut o = header(T_STATUS_REPLY);
                o.u8(s.ready as u8);
                o.u64(s.entries);
                o.u64(s.memory_bytes);
                let n = s.volumes.len().min(64);
                o.u8(n as u8);
                for v in &s.volumes[..n] {
                    o.str(v);
                }
                o.0
            }
            Response::Error(e) => {
                let mut o = header(T_ERROR);
                o.str(e);
                o.0
            }
        }
    }

    pub fn decode(payload: &[u8]) -> io::Result<Response> {
        let (t, mut r) = open(payload)?;
        let resp = match t {
            T_RESULTS => {
                let gen = r.u32()?;
                let ready = r.u8()? != 0;
                let entries = r.u64()?;
                let n = r.u16()?.min(MAX_LIMIT) as usize;
                let mut hits = Vec::with_capacity(n);
                for _ in 0..n {
                    hits.push(WireHit {
                        score: r.u32()?,
                        dir: r.u8()? != 0,
                        name: r.str()?,
                        location: r.str()?,
                        name_hits: r.list()?,
                        location_hits: r.list()?,
                    });
                }
                Response::Results {
                    gen,
                    ready,
                    entries,
                    hits,
                }
            }
            T_STATUS_REPLY => {
                let ready = r.u8()? != 0;
                let entries = r.u64()?;
                let memory_bytes = r.u64()?;
                let n = r.u8()? as usize;
                let volumes = (0..n).map(|_| r.str()).collect::<io::Result<_>>()?;
                Response::Status(Status {
                    ready,
                    entries,
                    volumes,
                    memory_bytes,
                })
            }
            T_ERROR => Response::Error(r.str()?),
            _ => return Err(bad("unknown response")),
        };
        r.end()?;
        Ok(resp)
    }
}

/// Writes one frame.
pub fn write_frame(w: &mut impl Write, payload: &[u8]) -> io::Result<()> {
    if payload.len() > MAX_FRAME {
        return Err(bad("message too large"));
    }
    let mut buf = Vec::with_capacity(4 + payload.len());
    buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    buf.extend_from_slice(payload);
    // One write per frame: a message-mode pipe or a socket never sees half.
    w.write_all(&buf)?;
    w.flush()
}

/// Reads one frame. `Ok(None)` when the other side closed cleanly.
pub fn read_frame(r: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) if e.raw_os_error() == Some(109) => return Ok(None), // ERROR_BROKEN_PIPE
        Err(e) => return Err(e),
    }
    let n = u32::from_le_bytes(len) as usize;
    if n > MAX_FRAME {
        return Err(bad("message too large"));
    }
    let mut buf = vec![0u8; n];
    r.read_exact(&mut buf)?;
    Ok(Some(buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn results() -> Response {
        Response::Results {
            gen: 7,
            ready: true,
            entries: 1_735_863,
            hits: vec![WireHit {
                score: 182,
                dir: false,
                name: "Résumé Mirelle.docx".into(),
                location: r"C:\Starfall\Notes".into(),
                name_hits: vec![0, 1, 2],
                location_hits: vec![3],
            }],
        }
    }

    #[test]
    fn round_trips() {
        let reqs = [
            Request::Search {
                gen: 3,
                limit: 50,
                query: "dwnld rpt".into(),
                ext: Some("pdf".into()),
                recent: true,
            },
            Request::Search {
                gen: 4,
                limit: 8,
                query: "".into(),
                ext: None,
                recent: false,
            },
            Request::Status,
        ];
        for r in reqs {
            assert_eq!(Request::decode(&r.encode()).unwrap(), r);
        }
        let resps = [
            results(),
            Response::Status(Status {
                ready: false,
                entries: 12,
                volumes: vec!["C:".into(), "D:".into()],
                memory_bytes: 1 << 26,
            }),
            Response::Error("Starfall".into()),
        ];
        for r in resps {
            assert_eq!(Response::decode(&r.encode()).unwrap(), r);
        }
    }

    #[test]
    fn frames_round_trip_and_refuse_oversize() {
        let mut buf = Vec::new();
        write_frame(&mut buf, &Request::Status.encode()).unwrap();
        write_frame(&mut buf, &results().encode()).unwrap();
        let mut r = &buf[..];
        assert_eq!(
            Request::decode(&read_frame(&mut r).unwrap().unwrap()).unwrap(),
            Request::Status
        );
        assert_eq!(
            Response::decode(&read_frame(&mut r).unwrap().unwrap()).unwrap(),
            results()
        );
        assert_eq!(read_frame(&mut r).unwrap(), None);
        let huge = ((MAX_FRAME + 1) as u32).to_le_bytes();
        assert!(read_frame(&mut &huge[..]).is_err());
    }

    #[test]
    fn never_panics_on_garbage() {
        // Every prefix and every single-byte corruption of valid messages.
        let mut samples = vec![
            results().encode(),
            Request::Search {
                gen: 1,
                limit: 9,
                query: "cobalt".into(),
                ext: None,
                recent: true,
            }
            .encode(),
        ];
        let mut rng = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..2000 {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            let len = (rng % 64) as usize;
            samples.push((0..len).map(|k| (rng >> (k % 56)) as u8).collect());
        }
        for s in &samples {
            for cut in 0..=s.len() {
                let _ = Request::decode(&s[..cut]);
                let _ = Response::decode(&s[..cut]);
            }
            for k in 0..s.len() {
                let mut c = s.clone();
                c[k] ^= 0xA5;
                let _ = Request::decode(&c);
                let _ = Response::decode(&c);
            }
        }
        assert!(Request::decode(&[VERSION + 1, T_STATUS]).is_err());
        assert!(Request::decode(&[VERSION, T_STATUS, 0]).is_err());
    }
}
