//! Waiting for another process to end.

use comochi_core::awake::Journal;
use comochi_proto::paths;
use comochi_win::WindowsPower;
use std::path::Path;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Threading::{
    OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
};

fn open(pid: &str) -> Result<Option<HANDLE>, String> {
    let pid: u32 = pid.parse().map_err(|_| "not a process id")?;
    Ok(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }.ok())
}

/// Ends this process when `parent` ends.
pub fn exit_with(parent: &str) -> Result<(), String> {
    let parent = open(parent)?.ok_or("the parent has already gone")?;
    // Handles may be waited on from any thread.
    let parent = parent.0 as isize;
    std::thread::spawn(move || {
        unsafe { WaitForSingleObject(HANDLE(parent as *mut _), INFINITE) };
        std::process::exit(0);
    });
    Ok(())
}

/// A second, idle process outlives a daemon which holds changed power settings,
/// so they are put back even if that daemon is killed.
pub fn restore_after(home: &Path, pid: &str) -> Result<(), String> {
    // If it has already gone, restore straight away.
    if let Some(daemon) = open(pid)? {
        unsafe { WaitForSingleObject(daemon, INFINITE) };
    }
    let journal = Journal::new(home.join(paths::POWER_JOURNAL_FILE));
    let problems = journal.restore(&mut WindowsPower::new(), &[]);
    match problems.is_empty() {
        true => Ok(()),
        false => Err(problems.join("; ")),
    }
}
