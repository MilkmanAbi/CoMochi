//! Newer versions: the icon asks GitHub at most once a day (unless the person
//! turned it off with `"updates": false`), says when one is out, and offers it
//! in the menu. Installing is `mochictl update`'s job.

use comochi_core::config::Config;
use comochi_proto::paths;
use comochi_proto::update::{newer, State, CURRENT, STATE_FILE};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::HWND;

/// One check at a time.
static CHECKING: AtomicBool = AtomicBool::new(false);

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn load(home: &Path) -> State {
    std::fs::read(home.join(STATE_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn save(home: &Path, state: &State) {
    let _ = std::fs::create_dir_all(home);
    if let Ok(text) = serde_json::to_vec_pretty(state) {
        let _ = std::fs::write(home.join(STATE_FILE), text);
    }
}

/// Whether the person lets the icon ask GitHub.
fn allowed(home: &Path) -> bool {
    Config::load(&home.join(paths::CONFIG_FILE)).map_or(true, |c| c.updates)
}

/// A newer version the last check found.
pub fn available(home: &Path) -> Option<String> {
    load(home).available().map(str::to_string)
}

/// When the icon starts: says if CoMochi was just updated.
pub fn started(home: &Path) -> Option<String> {
    let mut state = load(home);
    let previous = state.ran.replace(CURRENT.to_string());
    save(home, &state);
    match previous {
        Some(previous) if newer(CURRENT, &previous) => {
            Some(format!("CoMochi is now version {CURRENT}."))
        }
        _ => None,
    }
}

/// Asks GitHub if a check is due (or `asked`, when the person chose it), off
/// the window's thread. `tell` receives what the person should hear.
pub fn check(window: HWND, home: &Path, asked: bool, tell: fn(HWND, String)) {
    if !asked && (!allowed(home) || !load(home).due(now())) {
        return;
    }
    if CHECKING.swap(true, Ordering::SeqCst) {
        return;
    }
    let home = home.to_path_buf();
    let window = window.0 as isize;
    std::thread::spawn(move || {
        let result = comochi_win::update::latest();
        let mut state = load(&home);
        state.checked = now();
        let note = match result {
            Ok(release) => {
                let note = if newer(&release.version, CURRENT) {
                    // Each version is announced once, unless asked about.
                    (asked || state.announced.as_deref() != Some(&release.version)).then(|| {
                        format!(
                            "CoMochi {} is available. Choose \"Update to {}\" in this icon's menu.",
                            release.version, release.version
                        )
                    })
                } else {
                    asked.then(|| format!("CoMochi {CURRENT} is the latest version."))
                };
                if note.is_some() && newer(&release.version, CURRENT) {
                    state.announced = Some(release.version.clone());
                }
                state.latest = Some(release.version);
                note
            }
            Err(e) => {
                eprintln!("tray: update check: {e}");
                asked.then(|| format!("Could not check for updates: {e}"))
            }
        };
        save(&home, &state);
        CHECKING.store(false, Ordering::SeqCst);
        if let Some(note) = note {
            tell(HWND(window as *mut _), note);
        }
    });
}

/// Runs `mochictl update`. The installer closes this icon and starts the new
/// one, which says when it is done; only a failure comes back here.
pub fn install(window: HWND, tell: fn(HWND, String)) {
    let window = window.0 as isize;
    std::thread::spawn(move || {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let result = comochi_ipc::sibling("mochictl")
            .map_err(|e| e.to_string())
            .and_then(|program| {
                std::process::Command::new(program)
                    .arg("update")
                    .creation_flags(CREATE_NO_WINDOW)
                    .output()
                    .map_err(|e| e.to_string())
            });
        let problem = match result {
            Ok(output) if output.status.success() => None,
            Ok(output) => Some(
                String::from_utf8_lossy(&output.stderr)
                    .trim()
                    .trim_start_matches("mochictl: ")
                    .to_string(),
            ),
            Err(e) => Some(e),
        };
        if let Some(problem) = problem {
            tell(
                HWND(window as *mut _),
                format!("Could not update: {problem}"),
            );
        }
    });
}
