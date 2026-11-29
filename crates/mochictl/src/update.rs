//! `mochictl update`: installs the latest release from GitHub over this one.
//!
//! The installer stops CoMochi, replaces its programs (moving aside any still
//! running, such as this one or an agent's `mochictl mcp`), and starts the icon
//! again if it was running.

use crate::say;
use comochi_proto::update::{self, newer, CURRENT};
use comochi_win::update as win;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

type Failure = (u8, String);

/// What Inno Setup's exit codes mean.
fn installer_failure(code: i32) -> String {
    match code {
        2 | 5 => "the update was cancelled".into(),
        7 => "the installer could not stop CoMochi to replace it".into(),
        8 => "the update needs Windows to restart to finish".into(),
        other => format!("the installer failed (exit code {other})"),
    }
}

fn same_folder(a: &Path, b: &Path) -> bool {
    let a = a.canonicalize().unwrap_or_else(|_| a.to_path_buf());
    let b = b.canonicalize().unwrap_or_else(|_| b.to_path_buf());
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

pub fn run(check: bool, quiet: bool, home: Option<PathBuf>) -> Result<(), Failure> {
    let release = win::latest().map_err(|e| (1, format!("cannot check for updates: {e}")))?;
    if !newer(&release.version, CURRENT) {
        say(&format!("CoMochi {CURRENT} is the latest version"));
        return Ok(());
    }
    let Some(installer) = release.installer else {
        return Err((
            1,
            format!(
                "CoMochi {} is out, but has no installer for {} PCs; see {}",
                release.version,
                update::arch(),
                release.page
            ),
        ));
    };
    if check {
        say(&format!(
            "CoMochi {} is available (this is {CURRENT}): {}\nRun `mochictl update` to install it.",
            release.version, release.page
        ));
        return Ok(());
    }

    let folder = home
        .unwrap_or_else(std::env::temp_dir)
        .join("updates");
    say(&format!(
        "downloading {} ({:.1} MB)",
        installer.name,
        installer.size as f64 / (1024.0 * 1024.0)
    ));
    let setup = win::download(&installer, &folder).map_err(|e| (1, e))?;
    if installer.sha256.is_some() {
        say("the download matches GitHub's SHA-256");
    }

    let before = win::installed();
    let here = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    if let (Some(here), Some(installed)) = (&here, &before) {
        if !same_folder(here, &installed.folder) {
            say(&format!(
                "note: this mochictl is in {}, not the installed CoMochi in {}; the update goes there",
                here.display(),
                installed.folder.display()
            ));
        }
    } else if before.is_none() {
        say("note: CoMochi was not installed with its installer before; it will be now, for this user");
    }

    say(&format!("installing CoMochi {}", release.version));
    let everyone = before.as_ref().is_some_and(|i| i.everyone);
    // No inherited input or output: the icon the installer starts again would
    // hold them open, and a caller reading this command's output would wait
    // for it to exit.
    let status = Command::new(&setup)
        .args(win::installer_switches(quiet, everyone))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| (1, format!("cannot start {}: {e}", setup.display())))?;
    let _ = std::fs::remove_file(&setup);
    match status.code() {
        Some(0) => {}
        Some(code) => return Err((1, installer_failure(code))),
        None => return Err((1, "the installer stopped unexpectedly".into())),
    }
    let folder = win::installed()
        .map(|i| i.folder.display().to_string())
        .unwrap_or_else(|| "the usual folder".into());
    say(&format!(
        "CoMochi {} is installed in {folder}. Agents connected over MCP use it once they restart.",
        release.version
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installer_failures_are_explained() {
        assert!(installer_failure(5).contains("cancelled"));
        assert!(installer_failure(7).contains("stop CoMochi"));
        assert!(installer_failure(42).contains("42"));
    }
}
