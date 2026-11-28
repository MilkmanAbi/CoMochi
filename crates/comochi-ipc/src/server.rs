//! The daemon's end of the pipe.

use crate::user;
use comochi_proto::{Request, Response};
use std::fs::File;
use std::io::{self, BufReader};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_PIPE_CONNECTED, HANDLE};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};

const BUFFER: u32 = 64 * 1024;

fn raw(handle: &impl AsRawHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

pub struct Listener {
    name: Vec<u16>,
    /// Allows the current user and nobody else.
    descriptor: PSECURITY_DESCRIPTOR,
    /// The instance waiting for the next client.
    waiting: OwnedHandle,
}

// SAFETY: the descriptor is read-only memory owned by this value.
unsafe impl Send for Listener {}

impl Listener {
    /// Fails if anything already listens under this name.
    pub fn bind(name: &str) -> io::Result<Listener> {
        let sddl: Vec<u16> = format!("D:P(A;;GA;;;{})", user::current_sid()?)
            .encode_utf16()
            .chain([0])
            .collect();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )?;
        }
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        let waiting = instance(&name, descriptor, true)?;
        Ok(Listener {
            name,
            descriptor,
            waiting,
        })
    }

    /// Blocks until a client connects.
    pub fn accept(&mut self) -> io::Result<Connection> {
        if let Err(e) = unsafe { ConnectNamedPipe(raw(&self.waiting), None) } {
            // The client got in between creating the pipe and waiting on it.
            if e.code() != ERROR_PIPE_CONNECTED.to_hresult() {
                // Replace an instance whose client vanished.
                self.waiting = instance(&self.name, self.descriptor, false)?;
                return Err(e.into());
            }
        }
        let next = instance(&self.name, self.descriptor, false)?;
        let handle = std::mem::replace(&mut self.waiting, next);
        let mut pid = 0;
        unsafe { GetNamedPipeClientProcessId(raw(&handle), &mut pid) }?;
        Ok(Connection {
            stream: BufReader::new(File::from(handle)),
            pid,
        })
    }
}

fn instance(
    name: &[u16],
    descriptor: PSECURITY_DESCRIPTOR,
    first: bool,
) -> io::Result<OwnedHandle> {
    let security = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    let mut mode = PIPE_ACCESS_DUPLEX;
    if first {
        mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    let handle = unsafe {
        CreateNamedPipeW(
            PCWSTR(name.as_ptr()),
            mode,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            BUFFER,
            BUFFER,
            0,
            Some(&security),
        )
    };
    if handle.is_invalid() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a fresh handle that nothing else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle.0) })
}

/// One connected client.
pub struct Connection {
    stream: BufReader<File>,
    pid: u32,
}

impl Connection {
    /// The process on the other end, as Windows reports it.
    pub fn client_pid(&self) -> u32 {
        self.pid
    }

    /// The next request, or `None` once the client has closed.
    pub fn receive(&mut self) -> io::Result<Option<Request>> {
        match crate::receive(&mut self.stream) {
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(None),
            result => result,
        }
    }

    pub fn send(&mut self, response: &Response) -> io::Result<()> {
        crate::send(self.stream.get_mut(), response)
    }
}
