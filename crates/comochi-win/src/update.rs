//! Asking GitHub for a newer CoMochi, and fetching and running its installer.
//!
//! WinHTTP is the system's own HTTP client: it uses the PC's proxy settings and
//! certificate store, and adds nothing to the programs.

use comochi_proto::update::{self, Installer, Release, INSTALLER_ID};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};
use windows::Win32::System::Registry::{
    RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
};

/// Larger answers are refused: no release description or installer is near it.
const MOST: usize = 64 << 20;
const TIMEOUT_MS: i32 = 30_000;

pub(crate) struct Handle(pub(crate) *mut c_void);

impl Handle {
    pub(crate) fn new(raw: *mut c_void, what: &str) -> Result<Handle, String> {
        if raw.is_null() {
            Err(format!(
                "{what}: {}",
                windows::core::Error::from_thread().message()
            ))
        } else {
            Ok(Handle(raw))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// `https://host/path` as its host and path. Nothing but HTTPS is fetched.
fn split(url: &str) -> Result<(&str, &str), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| format!("not an https address: {url}"))?;
    let (host, path) = rest.find('/').map_or((rest, "/"), |at| rest.split_at(at));
    if host.is_empty() || host.contains(['@', ':']) {
        return Err(format!("not an address CoMochi fetches from: {url}"));
    }
    Ok((host, path))
}

/// Fetches a page, following redirects (GitHub sends downloads elsewhere).
fn get(url: &str, accept: Option<&str>) -> Result<Vec<u8>, String> {
    let (host, path) = split(url)?;
    let failed = |what: &str, e: windows::core::Error| format!("{what}: {}", e.message());
    unsafe {
        let agent = HSTRING::from(format!("CoMochi/{}", update::CURRENT));
        let session = Handle::new(
            WinHttpOpen(
                &agent,
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ),
            "cannot start WinHTTP",
        )?;
        WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS)
            .map_err(|e| failed("cannot set timeouts", e))?;
        let connection = Handle::new(
            WinHttpConnect(
                session.0,
                &HSTRING::from(host),
                INTERNET_DEFAULT_HTTPS_PORT,
                0,
            ),
            &format!("cannot reach {host}"),
        )?;
        let request = Handle::new(
            WinHttpOpenRequest(
                connection.0,
                w!("GET"),
                &HSTRING::from(path),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            ),
            "cannot make the request",
        )?;
        let headers: Vec<u16> = accept
            .map(|a| format!("Accept: {a}\r\nX-GitHub-Api-Version: 2022-11-28\r\n"))
            .unwrap_or_default()
            .encode_utf16()
            .collect();
        WinHttpSendRequest(
            request.0,
            (!headers.is_empty()).then_some(headers.as_slice()),
            None,
            0,
            0,
            0,
        )
        .map_err(|e| failed(&format!("cannot reach {host}"), e))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|e| failed(&format!("no answer from {host}"), e))?;
        let mut status = 0u32;
        let mut length = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut c_void),
            &mut length,
            std::ptr::null_mut(),
        )
        .map_err(|e| failed("no status", e))?;
        match status {
            200 => {}
            404 => return Err("GitHub has no CoMochi release there yet".into()),
            403 | 429 => {
                return Err(
                    "GitHub refused for now (too many requests from this network); try again later"
                        .into(),
                )
            }
            other => return Err(format!("GitHub answered {other}")),
        }
        let mut body = Vec::new();
        let mut buffer = vec![0u8; 64 << 10];
        loop {
            let mut read = 0u32;
            WinHttpReadData(
                request.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut read,
            )
            .map_err(|e| failed("the download broke off", e))?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&buffer[..read as usize]);
            if body.len() > MOST {
                return Err("the answer is far too large".into());
            }
        }
        Ok(body)
    }
}

/// The latest release and its installer for this PC.
pub fn latest() -> Result<Release, String> {
    let body = get(update::LATEST_URL, Some("application/vnd.github+json"))?;
    let release: serde_json::Value =
        serde_json::from_slice(&body).map_err(|e| format!("GitHub's answer is not JSON: {e}"))?;
    update::parse(&release, update::arch())
}

/// SHA-256 as lowercase hex.
pub fn sha256(bytes: &[u8]) -> Result<String, String> {
    let mut digest = [0u8; 32];
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut digest) };
    if status.is_err() {
        return Err(format!("cannot compute SHA-256 ({:#x})", status.0));
    }
    Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
}

/// Downloads an installer into `folder` and checks it is the file GitHub
/// described. Older downloads there are removed.
pub fn download(installer: &Installer, folder: &Path) -> Result<PathBuf, String> {
    let bytes = get(&installer.url, None)?;
    if bytes.len() as u64 != installer.size {
        return Err(format!(
            "the download is {} bytes, not the {} GitHub lists",
            bytes.len(),
            installer.size
        ));
    }
    if let Some(expected) = &installer.sha256 {
        let actual = sha256(&bytes)?;
        if &actual != expected {
            return Err(format!(
                "the download's SHA-256 is {actual}, not the {expected} GitHub lists"
            ));
        }
    }
    std::fs::create_dir_all(folder)
        .map_err(|e| format!("cannot make {}: {e}", folder.display()))?;
    if let Ok(entries) = std::fs::read_dir(folder) {
        for entry in entries.flatten() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let path = folder.join(&installer.name);
    std::fs::write(&path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(path)
}

/// Where the installer put CoMochi, and whether for everyone (rather than for
/// this user only).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub folder: PathBuf,
    pub everyone: bool,
}

fn install_location(root: HKEY) -> Option<PathBuf> {
    let key = HSTRING::from(format!(
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{INSTALLER_ID}_is1"
    ));
    let mut buffer = vec![0u16; 1024];
    let mut size = (buffer.len() * 2) as u32;
    let result = unsafe {
        RegGetValueW(
            root,
            &key,
            w!("InstallLocation"),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if result.is_err() {
        return None;
    }
    let text = String::from_utf16_lossy(&buffer[..(size as usize / 2)]);
    let text = text.trim_end_matches('\0').trim_end_matches('\\');
    (!text.is_empty()).then(|| PathBuf::from(text))
}

/// The installed CoMochi, if the installer has put one on this PC.
pub fn installed() -> Option<Installed> {
    if let Some(folder) = install_location(HKEY_CURRENT_USER) {
        return Some(Installed {
            folder,
            everyone: false,
        });
    }
    install_location(HKEY_LOCAL_MACHINE).map(|folder| Installed {
        folder,
        everyone: true,
    })
}

/// The installer's switches for an update with no questions. `quiet` hides its
/// progress window too.
pub fn installer_switches(quiet: bool, everyone: bool) -> Vec<&'static str> {
    vec![
        if quiet { "/VERYSILENT" } else { "/SILENT" },
        "/SUPPRESSMSGBOXES",
        "/NORESTART",
        if everyone {
            "/ALLUSERS"
        } else {
            "/CURRENTUSER"
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_https_addresses_are_fetched() {
        assert_eq!(
            split("https://api.github.com/repos/x/y").unwrap(),
            ("api.github.com", "/repos/x/y")
        );
        assert_eq!(split("https://github.com").unwrap(), ("github.com", "/"));
        assert!(split("http://github.com/x").is_err());
        assert!(split("https://user@evil.example/x").is_err());
        assert!(split("https://github.com:8443/x").is_err());
        assert!(split("https:///x").is_err());
    }

    #[test]
    fn sha256_matches_a_known_digest() {
        assert_eq!(
            sha256(b"abc").unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn updates_ask_nothing_and_keep_the_install_kind() {
        let switches = installer_switches(false, false);
        assert!(switches.contains(&"/SILENT") && switches.contains(&"/CURRENTUSER"));
        let switches = installer_switches(true, true);
        assert!(switches.contains(&"/VERYSILENT") && switches.contains(&"/ALLUSERS"));
    }

    #[test]
    #[ignore = "asks GitHub"]
    fn the_latest_release_can_be_read() {
        let release = latest().unwrap();
        assert!(release.installer.is_some(), "{release:?}");
    }

    #[test]
    #[ignore = "downloads the latest installer from GitHub"]
    fn the_latest_installer_downloads_and_matches_its_digest() {
        let installer = latest().unwrap().installer.unwrap();
        assert!(installer.sha256.is_some(), "{installer:?}");
        let folder = std::env::temp_dir().join(format!("comochi-update-{}", std::process::id()));
        let path = download(&installer, &folder).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), installer.size);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
