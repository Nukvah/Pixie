//! The launcher's side of the connection to the indexer service: a named
//! pipe on Windows, a Unix socket elsewhere. Standard library only.

use crate::proto::{read_frame, write_frame, Request, Response};
use std::io::{self, Read, Write};

trait Stream: Read + Write + Send {}
impl<T: Read + Write + Send> Stream for T {}

pub struct Client {
    stream: Box<dyn Stream>,
}

/// Where the indexer listens on this machine.
pub fn address() -> std::path::PathBuf {
    if cfg!(windows) {
        crate::proto::PIPE_NAME.into()
    } else {
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(crate::proto::SOCKET_NAME)
    }
}

impl Client {
    /// Connects, or fails at once when no indexer is running.
    pub fn connect() -> io::Result<Client> {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // Read and write data only. Generic write access would include
            // the right to create pipe instances, which the pipe's access
            // list deliberately does not give ordinary users.
            const ACCESS: u32 = 0x0001 | 0x0002 | 0x0080 | 0x0010_0000;
            // SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION: the service
            // may read who is asking, but never act as this user.
            const IDENTIFY_ONLY: u32 = 0x0010_0000 | (1 << 16);
            let f = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .access_mode(ACCESS)
                .security_qos_flags(IDENTIFY_ONLY)
                .open(address())?;
            Ok(Client {
                stream: Box::new(f),
            })
        }
        #[cfg(unix)]
        {
            let s = std::os::unix::net::UnixStream::connect(address())?;
            s.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
            Ok(Client {
                stream: Box::new(s),
            })
        }
        #[cfg(not(any(windows, unix)))]
        {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "no indexer on this platform",
            ))
        }
    }

    pub fn request(&mut self, req: &Request) -> io::Result<Response> {
        write_frame(&mut self.stream, &req.encode())?;
        match read_frame(&mut self.stream)? {
            Some(payload) => Response::decode(&payload),
            None => Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the indexer closed the connection",
            )),
        }
    }
}
