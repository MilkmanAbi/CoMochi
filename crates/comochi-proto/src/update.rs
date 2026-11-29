//! Newer versions: what GitHub's latest release says, and which installer fits
//! this PC. Fetching and installing are the Windows backend's; this is only the
//! reading and deciding, so it can be tested anywhere.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The latest release, as GitHub's API describes it. Drafts and pre-releases
/// are never "latest".
pub const LATEST_URL: &str = "https://api.github.com/repos/MilkmanAbi/CoMochi/releases/latest";
/// Where people can read about a release.
pub const RELEASES_PAGE: &str = "https://github.com/MilkmanAbi/CoMochi/releases";
/// What the tray remembers between checks, in the data folder.
pub const STATE_FILE: &str = "update.json";
/// How often the tray asks, at most.
pub const CHECK_EVERY_SECS: u64 = 24 * 60 * 60;
/// The installer's AppId, which names its entry among installed programs.
pub const INSTALLER_ID: &str = "{8F3D2C71-5B0E-4E57-9C3A-2E6A1D4B7C90}";

/// The version of the program that includes this crate.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// The release's page, for people.
    pub page: String,
    /// The installer for this PC's processor, if the release has one.
    pub installer: Option<Installer>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installer {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// Lowercase hex, when GitHub gives one.
    pub sha256: Option<String>,
}

/// The installers' name for a processor: `x64` or `arm64`.
pub fn arch() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    }
}

/// `0.3.1`, `v0.3.1` or `0.3.1-beta` as numbers; anything else is not a version.
fn numbers(text: &str) -> Option<[u64; 3]> {
    let text = text.trim().trim_start_matches(['v', 'V']);
    let text = text.split(['-', '+']).next()?;
    let mut parts = text.split('.');
    let mut out = [0; 3];
    for slot in &mut out {
        *slot = parts.next()?.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

/// Whether `latest` is a later version than `current`. Unreadable versions are
/// never newer, so a strange tag cannot start an install.
pub fn newer(latest: &str, current: &str) -> bool {
    match (numbers(latest), numbers(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

/// Reads GitHub's description of a release and picks the installer for `arch`.
pub fn parse(release: &Value, arch: &str) -> Result<Release, String> {
    let tag = release["tag_name"]
        .as_str()
        .ok_or("the release has no tag")?;
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if numbers(&version).is_none() {
        return Err(format!("the release's tag {tag:?} is not a version"));
    }
    let page = release["html_url"]
        .as_str()
        .unwrap_or(RELEASES_PAGE)
        .to_string();
    let wanted = format!("CoMochi-Setup-{version}-{arch}.exe");
    let installer = release["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|asset| asset["name"].as_str() == Some(wanted.as_str()))
        .and_then(|asset| {
            let url = asset["browser_download_url"].as_str()?;
            // Only ever from GitHub, over HTTPS.
            if !url.starts_with("https://github.com/") {
                return None;
            }
            let sha256 = asset["digest"]
                .as_str()
                .and_then(|d| d.strip_prefix("sha256:"))
                .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_ascii_lowercase);
            Some(Installer {
                name: wanted.clone(),
                url: url.to_string(),
                size: asset["size"].as_u64()?,
                sha256,
            })
        });
    Ok(Release {
        version,
        page,
        installer,
    })
}

/// What the tray remembers: when it last asked, what it heard, and what it has
/// already told the person about.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Seconds since 1970.
    pub checked: u64,
    pub latest: Option<String>,
    /// The newer version the person has already been told about.
    pub announced: Option<String>,
    /// The version that last ran, to say when an update has happened.
    pub ran: Option<String>,
}

impl State {
    pub fn due(&self, now: u64) -> bool {
        now.saturating_sub(self.checked) >= CHECK_EVERY_SECS || now < self.checked
    }

    /// A newer version than this one, if the last check found one.
    pub fn available(&self) -> Option<&str> {
        self.latest
            .as_deref()
            .filter(|latest| newer(latest, CURRENT))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn release() -> Value {
        json!({
            "tag_name": "v0.4.0",
            "html_url": "https://github.com/MilkmanAbi/CoMochi/releases/tag/v0.4.0",
            "assets": [
                {"name": "CoMochi-Setup-0.4.0-arm64.exe", "size": 10,
                 "digest": "sha256:AA00000000000000000000000000000000000000000000000000000000000000",
                 "browser_download_url": "https://github.com/MilkmanAbi/CoMochi/releases/download/v0.4.0/CoMochi-Setup-0.4.0-arm64.exe"},
                {"name": "CoMochi-Setup-0.4.0-x64.exe", "size": 12,
                 "browser_download_url": "https://github.com/MilkmanAbi/CoMochi/releases/download/v0.4.0/CoMochi-Setup-0.4.0-x64.exe"}
            ]
        })
    }

    #[test]
    fn versions_compare_as_numbers_and_strange_ones_are_never_newer() {
        assert!(newer("0.10.0", "0.9.9"));
        assert!(newer("v0.3.1", "0.3.0"));
        assert!(newer("1.0.0", "0.99.99"));
        assert!(!newer("0.3.0", "0.3.0"));
        assert!(!newer("0.2.9", "0.3.0"));
        assert!(!newer("latest", "0.3.0"));
        assert!(!newer("0.4", "0.3.0"));
        assert!(!newer("0.4.0.1", "0.3.0"));
        assert!(newer("0.4.0-beta", "0.3.0"));
    }

    #[test]
    fn the_installer_for_this_processor_is_picked_with_its_digest() {
        let arm = parse(&release(), "arm64").unwrap();
        assert_eq!(arm.version, "0.4.0");
        let installer = arm.installer.unwrap();
        assert_eq!(installer.name, "CoMochi-Setup-0.4.0-arm64.exe");
        assert_eq!(installer.size, 10);
        assert_eq!(installer.sha256.unwrap(), format!("aa{}", "0".repeat(62)));
        let x64 = parse(&release(), "x64").unwrap().installer.unwrap();
        assert_eq!(x64.size, 12);
        assert_eq!(x64.sha256, None);
    }

    #[test]
    fn missing_or_foreign_installers_are_not_offered() {
        let mut other = release();
        other["assets"][1]["browser_download_url"] = json!("https://example.com/setup.exe");
        assert_eq!(parse(&other, "x64").unwrap().installer, None);
        other["assets"] = json!([]);
        assert_eq!(parse(&other, "arm64").unwrap().installer, None);
        assert!(parse(&json!({"tag_name": "nightly"}), "x64").is_err());
        assert!(parse(&json!({}), "x64").is_err());
    }

    #[test]
    fn the_tray_asks_once_a_day() {
        let state = State {
            checked: 1_000_000,
            ..State::default()
        };
        assert!(!state.due(1_000_000 + 60));
        assert!(state.due(1_000_000 + CHECK_EVERY_SECS));
        // A clock set back does not stop checks for good.
        assert!(state.due(10));
        let state = State {
            latest: Some("999.0.0".into()),
            ..State::default()
        };
        assert_eq!(state.available(), Some("999.0.0"));
        let state = State {
            latest: Some(CURRENT.into()),
            ..State::default()
        };
        assert_eq!(state.available(), None);
    }
}
