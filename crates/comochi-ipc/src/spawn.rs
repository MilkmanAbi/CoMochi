//! Starting a program that outlives whoever started it.

use std::io;
use std::path::{Path, PathBuf};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED};
use windows::Win32::System::Threading::{
    CreateProcessW, CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
    PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOW,
};

/// The program of that name next to this one.
pub fn sibling(program: &str) -> io::Result<PathBuf> {
    let mut path = std::env::current_exe()?;
    path.set_file_name(format!("{program}.exe"));
    Ok(path)
}

/// Starts `program` on its own: no console, no inherited handles (an agent's
/// pipes would otherwise stay open), and outside the caller's job where allowed,
/// so it is not killed along with the caller.
///
/// Arguments are passed as they are; none may contain quotes or end in `\`.
pub fn start_detached(program: &Path, arguments: &[&str]) -> io::Result<u32> {
    let mut line = format!("\"{}\"", program.display());
    for argument in arguments {
        line.push_str(&format!(" \"{argument}\""));
    }
    let application: Vec<u16> = program
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain([0])
        .collect();
    let create = |flags: PROCESS_CREATION_FLAGS| {
        let mut line: Vec<u16> = line.encode_utf16().chain([0]).collect();
        let startup = STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut process = PROCESS_INFORMATION::default();
        unsafe {
            CreateProcessW(
                PCWSTR(application.as_ptr()),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                flags,
                None,
                PCWSTR::null(),
                &startup,
                &mut process,
            )?;
            let _ = CloseHandle(process.hProcess);
            let _ = CloseHandle(process.hThread);
        }
        windows::core::Result::Ok(process.dwProcessId)
    };
    let flags = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP;
    match create(flags | CREATE_BREAKAWAY_FROM_JOB) {
        // The caller's job does not let processes leave it.
        Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => Ok(create(flags)?),
        result => Ok(result?),
    }
}
