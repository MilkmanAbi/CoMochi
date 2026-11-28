//! A client's end of the pipe.

use crate::{spawn, user};
use comochi_proto::{Request, Response};
use serde_json::Value;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_PIPE_BUSY, HANDLE};
use windows::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;

const START_WAIT: Duration = Duration::from_secs(10);

/// Why a call has no answer.
#[derive(Debug)]
pub enum CallError {
    /// The daemon never got it; it is safe to try again.
    NotSent(io::Error),
    /// The daemon may have done it.
    Lost(io::Error),
}

impl fmt::Display for CallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CallError::NotSent(e) => write!(f, "could not reach the daemon: {e}"),
            CallError::Lost(e) => write!(
                f,
                "the daemon stopped during the call, which may or may not have happened: {e}"
            ),
        }
    }
}

impl std::error::Error for CallError {}

pub struct Client {
    stream: BufReader<File>,
    session: String,
    next: u64,
}

impl Client {
    /// Connects to a listening daemon, waiting up to `wait` for it to be free.
    pub fn connect(name: &str, session: &str, wait: Duration) -> io::Result<Client> {
        let start = Instant::now();
        let pipe = loop {
            let opened = OpenOptions::new()
                .read(true)
                .write(true)
                // The other end may identify us but never act as us.
                .security_qos_flags(SECURITY_IDENTIFICATION.0)
                .open(name);
            match opened {
                Ok(pipe) => break pipe,
                Err(e) => {
                    let busy = e.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32);
                    let absent = e.kind() == io::ErrorKind::NotFound;
                    if !(busy || absent) || start.elapsed() >= wait {
                        return Err(e);
                    }
                    std::thread::sleep(Duration::from_millis(30));
                }
            }
        };
        verify(&pipe)?;
        Ok(Client {
            stream: BufReader::new(pipe),
            session: session.to_string(),
            next: 0,
        })
    }

    pub fn session(&self) -> &str {
        &self.session
    }

    /// Calls a method for this client's session.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Response, CallError> {
        self.next += 1;
        let request = Request {
            id: self.next,
            session: self.session.clone(),
            method: method.to_string(),
            params,
        };
        self.forward(&request)
    }

    /// Sends a request as it is, which a daemon relaying for others does.
    pub fn forward(&mut self, request: &Request) -> Result<Response, CallError> {
        crate::send(self.stream.get_mut(), request).map_err(CallError::NotSent)?;
        let response: Option<Response> =
            crate::receive(&mut self.stream).map_err(CallError::Lost)?;
        let response = response.ok_or_else(|| {
            CallError::Lost(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the connection closed",
            ))
        })?;
        if response.id != request.id {
            return Err(CallError::Lost(io::Error::new(
                io::ErrorKind::InvalidData,
                "the answer was for another request",
            )));
        }
        Ok(response)
    }
}

/// Refuses a pipe that another user is serving.
fn verify(pipe: &File) -> io::Result<()> {
    let mut pid = 0;
    unsafe { GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut pid) }?;
    let theirs = user::sid_of(pid)?;
    if theirs != user::current_sid()? {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "another user is serving the CoMochi pipe",
        ));
    }
    Ok(())
}

/// Connects to the daemon for `home`, starting it first if it is not running.
pub fn connect_or_start(home: &Path, daemon: &Path, session: &str) -> io::Result<Client> {
    let name = crate::pipe_name(home)?;
    match Client::connect(&name, session, Duration::ZERO) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        // Busy: it is running, so wait for it.
        Err(_) => return Client::connect(&name, session, START_WAIT),
        connected => return connected,
    }
    spawn::start_detached(daemon, &[])
        .map_err(|e| io::Error::new(e.kind(), format!("cannot start {}: {e}", daemon.display())))?;
    Client::connect(&name, session, START_WAIT)
}
