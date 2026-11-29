//! What `apps open` may pass to a program, and how programs are kept apart on
//! the separate desktop.
//!
//! Arguments are an allowlist per kind of app, never a denylist: browsers alone
//! have flags that run any program (`--utility-cmd-prefix`, `--gpu-launcher`,
//! `--browser-subprocess-path`), and a path handed to an arbitrary program may
//! be read as a script. So only known programs take arguments at all, only the
//! flags listed here, and only web addresses or plain documents as operands.
//!
//! Browsers and editors that run once per user would hand a start on the
//! separate desktop to the copy on the person's desktop. There they get a
//! profile folder of their own, which makes them a separate program instance.

use std::path::{Path, PathBuf};

/// Most arguments in one `open`.
pub const MAX_ARGS: usize = 8;
const MAX_ARG_LEN: usize = 2048;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// Edge, Chrome and their kin.
    Chromium,
    Firefox,
    /// Visual Studio Code.
    Code,
    /// Takes documents of these kinds, no flags.
    Documents(&'static [&'static str]),
    /// File Explorer: a folder to show, nothing else (a file would be run).
    Folders,
    /// Takes no arguments.
    Other,
}

const IMAGES: &[&str] = &[
    "png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "ico", "webp", "heic",
];
/// Any extension except those that run something.
const ANY_DOCUMENT: &[&str] = &[];

/// Extensions that run code when opened, never accepted as an operand.
const RUNS_SOMETHING: &[&str] = &[
    "exe",
    "com",
    "bat",
    "cmd",
    "ps1",
    "psm1",
    "psd1",
    "vbs",
    "vbe",
    "js",
    "jse",
    "wsf",
    "wsh",
    "msi",
    "msp",
    "mst",
    "lnk",
    "scr",
    "cpl",
    "hta",
    "jar",
    "py",
    "pyw",
    "pyz",
    "reg",
    "url",
    "appref-ms",
    "application",
    "gadget",
    "pif",
    "inf",
    "scf",
    "sct",
    "msc",
    "settingcontent-ms",
    "library-ms",
    "search-ms",
    "xbap",
    "website",
    "diagcab",
    "ade",
    "adp",
    "chm",
];

pub fn family(app: &str) -> Family {
    match app.to_ascii_lowercase().as_str() {
        "msedge.exe" | "chrome.exe" | "brave.exe" | "vivaldi.exe" | "chromium.exe" => {
            Family::Chromium
        }
        "firefox.exe" => Family::Firefox,
        "code.exe" | "code - insiders.exe" => Family::Code,
        "mspaint.exe" => Family::Documents(IMAGES),
        "notepad.exe" | "wordpad.exe" | "write.exe" => Family::Documents(ANY_DOCUMENT),
        "explorer.exe" => Family::Folders,
        _ => Family::Other,
    }
}

fn flags(family: Family) -> &'static [&'static str] {
    match family {
        Family::Chromium => &["--inprivate", "--incognito", "--new-window", "--guest"],
        Family::Firefox => &[
            "-private-window",
            "--private-window",
            "-new-window",
            "--new-window",
            "-new-tab",
            "--new-tab",
        ],
        Family::Code => &["-n", "--new-window", "-r", "--reuse-window"],
        Family::Documents(_) | Family::Folders | Family::Other => &[],
    }
}

/// A web address a browser may open: http or https only.
fn web_address(arg: &str) -> bool {
    let lower = arg.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        && arg.len() > "http://".len()
        && !arg.chars().any(char::is_whitespace)
}

/// A full path on a local drive, with no way to climb out of it.
fn local_path(arg: &str) -> Result<&Path, String> {
    let bytes = arg.as_bytes();
    let on_a_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    if !on_a_drive || arg.contains("..") {
        return Err(format!(
            "`{arg}` is not a full local path such as C:\\folder\\file.txt"
        ));
    }
    Ok(Path::new(arg))
}

/// An existing local folder, for File Explorer to show.
fn folder(arg: &str) -> Result<(), String> {
    if !local_path(arg)?.is_dir() {
        return Err(format!(
            "`{arg}` is not an existing folder; File Explorer opens folders only"
        ));
    }
    Ok(())
}

/// A plain local file: an absolute path on a drive, that exists, is a file,
/// and does not run anything when opened.
fn document(arg: &str, kinds: &[&str]) -> Result<(), String> {
    let path = local_path(arg)?;
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if RUNS_SOMETHING.contains(&extension.as_str()) || arg.to_ascii_lowercase().ends_with('.') {
        return Err(format!(
            "`{arg}` would run something; only documents can be opened"
        ));
    }
    if !kinds.is_empty() && !kinds.contains(&extension.as_str()) {
        return Err(format!(
            "this program opens only {} files here",
            kinds.join(", ")
        ));
    }
    if !path.is_file() {
        return Err(format!("`{arg}` is not an existing file"));
    }
    Ok(())
}

/// Checks the arguments for `open` of `app` (its lower-case `.exe` name).
pub fn check_args(app: &str, args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Ok(());
    }
    let family = family(app);
    if family == Family::Other {
        return Err(format!(
            "{app} takes no arguments here; arguments are for browsers, VS Code, Notepad, Paint and File Explorer"
        ));
    }
    if args.len() > MAX_ARGS {
        return Err(format!("at most {MAX_ARGS} arguments"));
    }
    let allowed = flags(family);
    for arg in args {
        if arg.is_empty()
            || arg.len() > MAX_ARG_LEN
            || arg.chars().any(|c| c.is_control() || c == '"' || c == '%')
        {
            return Err(
                "arguments cannot be empty, or hold quotes, % or control characters".into(),
            );
        }
        if arg.starts_with('-') || arg.starts_with('/') && !arg.contains(':') {
            if !allowed.iter().any(|f| f.eq_ignore_ascii_case(arg)) {
                let list = if allowed.is_empty() {
                    "none".to_string()
                } else {
                    allowed.join(" ")
                };
                return Err(format!(
                    "`{arg}` is not allowed; allowed flags for {app}: {list}"
                ));
            }
            continue;
        }
        match family {
            Family::Chromium | Family::Firefox => {
                if !web_address(arg) {
                    return Err(format!("`{arg}` is not an http or https address"));
                }
            }
            Family::Code => document(arg, ANY_DOCUMENT)?,
            Family::Documents(kinds) => document(arg, kinds)?,
            Family::Folders => folder(arg)?,
            Family::Other => unreachable!("refused above"),
        }
    }
    Ok(())
}

/// The folder that keeps an app apart from the person's copy on the separate
/// desktop, if it needs one.
pub fn separate_profile(app: &str, home: &Path) -> Option<PathBuf> {
    match family(app) {
        Family::Chromium | Family::Firefox | Family::Code => {
            let stem = app.trim_end_matches(".exe").replace(' ', "-");
            Some(home.join("separate").join("profiles").join(stem))
        }
        _ => None,
    }
}

/// The arguments that start `app` with its own profile in `dir`. Put before
/// the caller's own.
pub fn profile_args(app: &str, dir: &Path) -> Vec<String> {
    let dir = dir.to_string_lossy().trim_end_matches('\\').to_string();
    match family(app) {
        Family::Chromium => vec![
            format!("--user-data-dir={dir}"),
            "--no-first-run".into(),
            "--no-default-browser-check".into(),
        ],
        Family::Firefox => vec!["-no-remote".into(), "-profile".into(), dir],
        // Extensions too: the person's would bring their sign-ins along.
        Family::Code => vec![
            format!("--user-data-dir={dir}"),
            format!("--extensions-dir={dir}\\extensions"),
        ],
        _ => Vec::new(),
    }
}

/// Apps that run once per user and cannot be given a profile of their own: on
/// the separate desktop they would open on the person's desktop instead while
/// they run there.
pub fn single_instance(app: &str) -> bool {
    matches!(
        app.to_ascii_lowercase().as_str(),
        "notepad.exe"
            | "spotify.exe"
            | "ms-teams.exe"
            | "msteams.exe"
            | "whatsapp.exe"
            | "onenote.exe"
            | "olk.exe"
            | "outlook.exe"
            | "slack.exe"
            | "discord.exe"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn browsers_take_private_windows_and_web_addresses() {
        assert!(check_args(
            "msedge.exe",
            &args(&["--inprivate", "https://example.com/a?b=c"])
        )
        .is_ok());
        assert!(check_args("chrome.exe", &args(&["--incognito", "http://x.org"])).is_ok());
        assert!(check_args("firefox.exe", &args(&["-private-window", "https://x.org"])).is_ok());
        assert!(check_args("msedge.exe", &args(&["--INPRIVATE"])).is_ok());
    }

    #[test]
    fn flags_that_run_programs_or_open_a_back_door_are_refused() {
        for bad in [
            "--utility-cmd-prefix=calc.exe",
            "--renderer-cmd-prefix=cmd /c calc",
            "--gpu-launcher=calc",
            "--browser-subprocess-path=C:\\evil.exe",
            "--remote-debugging-port=9222",
            "--load-extension=C:\\ext",
            "--user-data-dir=C:\\Users\\x\\AppData\\Local\\Microsoft\\Edge\\User Data",
            "--inprivate=1",
            "/inprivate",
            "--no-sandbox",
        ] {
            assert!(check_args("msedge.exe", &args(&[bad])).is_err(), "{bad}");
        }
        assert!(check_args("firefox.exe", &args(&["-profile"])).is_err());
    }

    #[test]
    fn operands_are_web_addresses_or_documents_only() {
        for bad in [
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "data:text/html,hi",
            "\\\\server\\share\\x.html",
            "C:\\Windows\\System32\\calc.exe",
            "https://exa mple.com",
            "\"https://x.org\"",
            "https://x.org/%TEMP%",
            "edge://settings",
        ] {
            assert!(check_args("msedge.exe", &args(&[bad])).is_err(), "{bad}");
        }
        let folder = std::env::temp_dir().join(format!("comochi-launch-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let note = folder.join("note.txt");
        let script = folder.join("run.bat");
        let picture = folder.join("p.png");
        for file in [&note, &script, &picture] {
            std::fs::write(file, "x").unwrap();
        }
        let s = |p: &PathBuf| p.to_string_lossy().to_string();
        assert!(check_args("notepad.exe", &[s(&note)]).is_ok());
        assert!(check_args(
            "code.exe",
            &args(&["-n"])
                .into_iter()
                .chain([s(&note)])
                .collect::<Vec<_>>()
        )
        .is_ok());
        assert!(check_args("notepad.exe", &[s(&script)]).is_err());
        assert!(check_args("code.exe", &[s(&script)]).is_err());
        assert!(check_args("mspaint.exe", &[s(&picture)]).is_ok());
        assert!(check_args("mspaint.exe", &[s(&note)]).is_err());
        // A folder would open a workspace, which can run its tasks.
        assert!(check_args("code.exe", &[s(&folder)]).is_err());
        assert!(check_args("notepad.exe", &args(&["note.txt"])).is_err());
        assert!(check_args("notepad.exe", &args(&["C:\\a\\..\\b.txt"])).is_err());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn file_explorer_opens_folders_only() {
        let folder = std::env::temp_dir().join(format!("comochi-folder-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("tool.exe");
        std::fs::write(&file, "x").unwrap();
        let s = |p: &Path| p.to_string_lossy().to_string();
        assert!(check_args("explorer.exe", &[s(&folder)]).is_ok());
        assert!(check_args("explorer.exe", &args(&["C:\\"])).is_ok());
        // A file given to File Explorer is run, whatever it is.
        assert!(check_args("explorer.exe", &[s(&file)]).is_err());
        assert!(check_args("explorer.exe", &args(&["shell:AppsFolder"])).is_err());
        assert!(check_args("explorer.exe", &args(&[r"/select,C:\x"])).is_err());
        assert!(check_args("explorer.exe", &args(&[r"\\server\share"])).is_err());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn other_programs_take_no_arguments() {
        assert!(check_args("calc.exe", &args(&["1+1"])).is_err());
        assert!(check_args("calc.exe", &[]).is_ok());
        assert!(check_args("msedge.exe", &vec!["--inprivate".to_string(); MAX_ARGS + 1]).is_err());
    }

    #[test]
    fn browsers_and_editors_get_their_own_profile_on_the_separate_desktop() {
        let home = Path::new("C:\\home");
        let edge = separate_profile("msedge.exe", home).unwrap();
        assert_eq!(edge, Path::new("C:\\home\\separate\\profiles\\msedge"));
        assert_eq!(
            profile_args("msedge.exe", &edge)[0],
            "--user-data-dir=C:\\home\\separate\\profiles\\msedge"
        );
        assert_eq!(profile_args("firefox.exe", &edge)[0], "-no-remote");
        assert!(separate_profile("mspaint.exe", home).is_none());
        assert!(single_instance("Notepad.exe"));
        assert!(!single_instance("mspaint.exe"));
    }
}
