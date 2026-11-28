//! `mochid`, the daemon. Clients start it when they need it; it leaves on its
//! own after half an hour with nothing to do. The other forms are started by the
//! daemon itself.
//!
//! ```text
//! mochid                                    serve this user's clients
//! mochid --worker <parent pid> --home <dir> serve inside the separate desktop
//! mochid --restore-after <pid>              put power settings back if it dies
//! mochid --enable-child-sessions            (as administrator)
//! mochid --disable-child-sessions           (as administrator)
//! ```

#![windows_subsystem = "windows"]

mod daemon;
mod desktop;
mod watcher;

use comochi_proto::paths;
use comochi_win::{logging, session};
use daemon::Role;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let home = || paths::home().ok_or_else(|| "no data folder (LOCALAPPDATA)".to_string());
    let result = match args.as_slice() {
        // Windows adds -Embedding when it starts the daemon for a button
        // pressed on a notification.
        [] | ["-Embedding" | "/Embedding"] => home().and_then(|home| {
            logging::to_file(&home, "mochid.log");
            daemon::serve(home, Role::Main)
        }),
        ["--worker", parent, "--home", dir] => {
            let home = PathBuf::from(dir);
            logging::to_file(&home, "worker.log");
            watcher::exit_with(parent).and_then(|()| daemon::serve(home, Role::Worker))
        }
        ["--restore-after", pid] => home().and_then(|home| {
            logging::to_file(&home, "restore.log");
            watcher::restore_after(&home, pid)
        }),
        ["--enable-child-sessions"] => session::set_enabled(true),
        ["--disable-child-sessions"] => session::set_enabled(false),
        _ => Err("unknown arguments".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("mochid: {message}");
            ExitCode::FAILURE
        }
    }
}
