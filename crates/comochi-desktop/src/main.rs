//! `comochi-desktop`: the parts of CoMochi a person sees.
//!
//! ```text
//! comochi-desktop                     the notification-area icon
//! comochi-desktop app [controls|connect|chat]  the app window (and the icon, if it is not there)
//! comochi-desktop viewer [--check]    the window onto the separate desktop
//! comochi-desktop buddy --pictures <folder>   every mood of the mochi, as files
//! comochi-desktop app --picture <file> [--tab T] [--dark|--light] [--zoom N] [--say <json file>]
//! ```

#![windows_subsystem = "windows"]

mod app;
mod buddy;
mod tray;
mod viewer;

use comochi_proto::paths;
use comochi_win::logging;
use std::path::PathBuf;
use std::process::ExitCode;

fn picture(home: &std::path::Path, file: &str, rest: &[&str]) -> Result<(), String> {
    let (mut tab, mut look, mut extra) = (app::Tab::default(), app::Look::default(), None);
    let mut rest = rest.iter();
    while let Some(word) = rest.next() {
        let mut value = || rest.next().copied().ok_or(format!("{word} what?"));
        match *word {
            "--dark" => look.dark = Some(true),
            "--light" => look.dark = Some(false),
            "--tab" => tab = app::Tab::named(value()?).ok_or("no such tab")?,
            "--zoom" => look.zoom = Some(value()?.parse().map_err(|_| "zoom: a number")?),
            "--say" => {
                let text = std::fs::read_to_string(value()?).map_err(|e| e.to_string())?;
                extra = Some(serde_json::from_str(&text).map_err(|e| e.to_string())?);
            }
            other => return Err(format!("unknown: {other}")),
        }
    }
    app::picture(home, std::path::Path::new(file), tab, look, extra)
}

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
    // A daemon this starts uses the same folder.
    std::env::set_var(paths::HOME_ENV, &home);
    let result = match args.as_slice() {
        [] => {
            logging::to_file(&home, "tray.log");
            tray::run(home, None)
        }
        ["app", "--picture", file, rest @ ..] => picture(&home, file, rest),
        ["app", rest @ ..] => {
            logging::to_file(&home, "tray.log");
            let tab = rest.first().and_then(|t| app::Tab::named(t));
            tray::run(home, Some(tab.unwrap_or_default()))
        }
        ["viewer"] => {
            logging::to_file(&home, "viewer.log");
            viewer::run(home, false)
        }
        ["buddy", "--pictures", folder] => buddy::pictures(std::path::Path::new(folder)),
        ["viewer", "--check"] => viewer::run(home, true),
        _ => Err("usage: comochi-desktop [app [controls|connect|chat] | viewer [--check]]".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("comochi-desktop: {message}");
            ExitCode::FAILURE
        }
    }
}
