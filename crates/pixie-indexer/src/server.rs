//! Listening for the launcher: a named pipe on Windows (in `pipe`), a Unix
//! socket elsewhere. Each connection gets its own thread.

#[cfg(windows)]
pub use crate::ntfs::pipe::serve;

#[cfg(unix)]
pub fn serve(shared: std::sync::Arc<crate::shared::Shared>) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;

    let path = pixie_index::client::address();
    // A socket left by an indexer that is no longer running.
    if std::os::unix::net::UnixStream::connect(&path).is_err() {
        let _ = std::fs::remove_file(&path);
    }
    let listener = UnixListener::bind(&path)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    crate::log!("listening on {}", path.display());
    for conn in listener.incoming() {
        let Ok(mut stream) = conn else { continue };
        let shared = shared.clone();
        std::thread::spawn(move || {
            if let Err(e) = crate::shared::serve_client(&shared, &mut stream, |_| None) {
                crate::log!("connection ended: {e}");
            }
        });
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
pub fn serve(_shared: Arc<Shared>) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "no IPC on this platform",
    ))
}

#[cfg(all(test, unix))]
mod tests {
    use pixie_index::client::Client;
    use pixie_index::index::{Attrs, Batch};
    use pixie_index::proto::{Request, Response};
    use pixie_index::Index;

    #[test]
    fn launcher_talks_to_the_indexer_over_its_socket() {
        let dir = std::env::temp_dir().join(format!("pixie-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Only this test sets it, so the client and server agree.
        std::env::set_var("XDG_RUNTIME_DIR", &dir);
        let mut ix = Index::new();
        let v = ix.add_volume("/data", 0);
        let mut b = Batch::default();
        b.push(1, 0, "Moonforge", Attrs::DIR);
        b.push(2, 1, "lumen-notes.md", Attrs::FILE);
        ix.load(v, b);
        let shared = std::sync::Arc::new(crate::shared::Shared::new(ix, 0));
        std::thread::spawn(move || super::serve(shared));
        let mut client = None;
        for _ in 0..100 {
            if let Ok(c) = Client::connect() {
                client = Some(c);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let mut c = client.expect("the indexer never started listening");
        let resp = c
            .request(&Request::Search {
                gen: 5,
                limit: 10,
                query: "lmn".into(),
                ext: None,
                recent: false,
            })
            .unwrap();
        let Response::Results { gen, hits, .. } = resp else {
            panic!("{resp:?}")
        };
        assert_eq!(gen, 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "lumen-notes.md");
        assert_eq!(hits[0].location, "/data/Moonforge");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
