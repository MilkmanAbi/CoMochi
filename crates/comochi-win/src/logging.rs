//! Programs without a console send what they print to a log file.

use std::os::windows::io::IntoRawHandle;
use std::path::Path;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Console::{SetStdHandle, STD_ERROR_HANDLE};

const LIMIT: u64 = 1024 * 1024;

/// Sends `eprintln!` and panic messages to `logs/<name>`. Best effort.
pub fn to_file(home: &Path, name: &str) {
    let folder = home.join(comochi_proto::paths::LOG_DIR);
    let _ = std::fs::create_dir_all(&folder);
    let path = folder.join(name);
    let big = std::fs::metadata(&path).is_ok_and(|m| m.len() > LIMIT);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(!big)
        .write(true)
        .truncate(big)
        .open(path);
    if let Ok(file) = file {
        // The handle stays open for the life of the process.
        let handle = HANDLE(file.into_raw_handle());
        unsafe {
            let _ = SetStdHandle(STD_ERROR_HANDLE, handle);
        }
    }
}
