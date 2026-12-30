//! `comochi-desktop`: the parts of CoMochi a person sees.
//!
//! ```text
//! comochi-desktop                     the notification-area icon
//! comochi-desktop viewer [--check]    the window onto the separate desktop
//! comochi-desktop buddy --pictures <folder>   every mood of the mochi, as files
//! ```

#![windows_subsystem = "windows"]

mod buddy;
mod tray;
mod viewer;

use comochi_proto::paths;
use comochi_win::logging;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
    // The daemon passes its data folder, which may differ from the default.
    let mut home = paths::home();
    if let Some(at) = args.iter().position(|a| *a == "--home") {
        if at + 1 < args.len() {
            home = Some(PathBuf::from(args[at + 1]));
            args.drain(at..=at + 1);
        }
    }
    let Some(home) = home else {
        return ExitCode::FAILURE;
    };
    let result = match args.as_slice() {
        [] => {
            logging::to_file(&home, "tray.log");
            tray::run(home)
        }
        ["viewer"] => {
            logging::to_file(&home, "viewer.log");
            viewer::run(home, false)
        }
        ["buddy", "--pictures", folder] => buddy::pictures(std::path::Path::new(folder)),
        ["viewer", "--check"] => viewer::run(home, true),
        _ => Err("usage: comochi-desktop [viewer [--check]]".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("comochi-desktop: {message}");
            ExitCode::FAILURE
        }
    }
}
