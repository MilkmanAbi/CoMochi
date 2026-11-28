//! Clients and the daemon talk over a named pipe: one request per line, one
//! response per line, in order.
//!
//! The pipe accepts the current user only, never a remote computer, and a client
//! checks that the other end runs as the same user before saying anything.

#![cfg(windows)]

mod client;
mod server;
mod spawn;
mod user;

pub use client::{connect_or_start, CallError, Client};
pub use server::{Connection, Listener};
pub use spawn::{sibling, start_detached};

use std::path::Path;

/// Longer lines than this are refused: screenshots are the largest messages.
const LINE_LIMIT: u64 = 24 * 1024 * 1024;

/// The pipe of the daemon that uses this data folder. A different folder, as
/// tests use, means a different daemon.
pub fn pipe_name(home: &Path) -> std::io::Result<String> {
    let user = user::current_sid()?;
    // FNV-1a: stable across versions, which a standard hasher is not. The
    // same folder written with / or \ is the same daemon.
    let folder = home
        .to_string_lossy()
        .to_lowercase()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        });
    Ok(format!(r"\\.\pipe\comochi-{user}-{folder:016x}"))
}

/// The pipe of the worker inside the separate desktop of the daemon on `pipe`.
pub fn worker_pipe(pipe: &str) -> String {
    format!("{pipe}-worker")
}

/// Reads one line as a message; `None` when the other end has closed.
fn receive<T: serde::de::DeserializeOwned>(
    reader: &mut impl std::io::BufRead,
) -> std::io::Result<Option<T>> {
    use std::io::{BufRead as _, Read as _};
    let mut line = Vec::new();
    let read = reader.take(LINE_LIMIT).read_until(b'\n', &mut line)?;
    if read == 0 {
        return Ok(None);
    }
    if line.last() != Some(&b'\n') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "the message was cut off or too long",
        ));
    }
    serde_json::from_slice(&line)
        .map(Some)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

fn send(writer: &mut impl std::io::Write, message: &impl serde::Serialize) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    writer.write_all(&line)?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use comochi_proto::{Request, Response};
    use serde_json::json;

    fn name(tag: &str) -> String {
        format!(r"\\.\pipe\comochi-test-{tag}-{}", std::process::id())
    }

    #[test]
    fn a_call_goes_there_and_back_and_only_one_daemon_can_listen() {
        let name = name("roundtrip");
        let mut listener = Listener::bind(&name).unwrap();
        assert!(Listener::bind(&name).is_err(), "second listener");
        let server = std::thread::spawn(move || {
            let mut connection = listener.accept().unwrap();
            assert_eq!(connection.client_pid(), std::process::id());
            while let Some(request) = connection.receive().unwrap() {
                let text = format!("{} {}", request.method, request.params);
                connection.send(&Response::ok(request.id, text)).unwrap();
            }
        });
        let mut client = Client::connect(&name, "s", std::time::Duration::from_secs(5)).unwrap();
        for n in 0..3 {
            let reply = client.call("ping", json!({ "n": n })).unwrap();
            assert_eq!(reply.joined_text(), format!("ping {{\"n\":{n}}}"));
        }
        // Large replies, as pictures are, arrive whole.
        let big = "x".repeat(3_000_000);
        let reply = client.call("echo", json!({ "big": big })).unwrap();
        assert!(reply.joined_text().len() > 3_000_000);
        drop(client);
        server.join().unwrap();
        let _unused: Option<Request> = None;
    }

    #[test]
    fn one_folder_written_two_ways_is_one_daemon() {
        let a = super::pipe_name(std::path::Path::new(r"C:\Users\x\AppData\Local\Temp\home"));
        let b = super::pipe_name(std::path::Path::new("C:/Users/x/AppData/Local/Temp/home/"));
        let c = super::pipe_name(std::path::Path::new(r"C:\Users\x\AppData\Local\Temp/Home\"));
        assert_eq!(a.as_ref().unwrap(), b.as_ref().unwrap());
        assert_eq!(a.as_ref().unwrap(), c.as_ref().unwrap());
    }

    #[test]
    fn nobody_listening_is_an_error_not_a_hang() {
        let start = std::time::Instant::now();
        assert!(
            Client::connect(&name("absent"), "s", std::time::Duration::from_millis(200)).is_err()
        );
        assert!(start.elapsed() < std::time::Duration::from_secs(3));
    }

    #[test]
    fn data_folders_get_their_own_pipes() {
        let a = pipe_name(Path::new(r"C:\a")).unwrap();
        assert_eq!(a, pipe_name(Path::new(r"c:\A\")).unwrap());
        assert_ne!(a, pipe_name(Path::new(r"C:\b")).unwrap());
    }
}
