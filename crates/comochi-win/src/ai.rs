//! Which AI answers questions, beyond the ones that need no more than a name: an
//! online service with the person's own key, or any program of theirs.
//!
//! What was chosen is in `ai.json`. A key never is: Windows keeps it, with the
//! person's other passwords, under the address it is for. So a changed address
//! cannot take a key somewhere else.

use crate::access::on_path;
use crate::http::{self, Address};
use comochi_core::access::{Assistant, Settings, FILE as ACCESS};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
    CRED_TYPE_GENERIC,
};

const FILE: &str = "ai.json";

/// Services known to answer in the way most AIs do, and where.
pub const SERVICES: [(&str, &str); 6] = [
    ("OpenAI (ChatGPT)", "https://api.openai.com/v1"),
    (
        "Google Gemini",
        "https://generativelanguage.googleapis.com/v1beta/openai",
    ),
    ("Anthropic (Claude)", "https://api.anthropic.com/v1"),
    ("OpenRouter (many AIs)", "https://openrouter.ai/api/v1"),
    ("Mistral", "https://api.mistral.ai/v1"),
    ("Groq", "https://api.groq.com/openai/v1"),
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chosen {
    pub url: String,
    pub model: String,
    /// Started for each question, which it reads from its input.
    pub command: String,
}

impl Chosen {
    pub fn load(home: &Path) -> Chosen {
        std::fs::read_to_string(home.join(FILE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, home: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(home)
            .and_then(|()| std::fs::write(home.join(FILE), text))
            .map_err(|e| format!("cannot write {FILE}: {e}"))
    }
}

/// How the person knows it.
pub fn name(home: &Path, which: Assistant) -> String {
    match which {
        Assistant::None => "nobody".into(),
        Assistant::Claude => "Claude".into(),
        Assistant::Codex => "Codex".into(),
        Assistant::Local => "the AI on this PC".into(),
        Assistant::Other => "your own AI program".into(),
        Assistant::Online => {
            let url = Chosen::load(home).url;
            SERVICES
                .iter()
                .find(|(_, u)| *u == url)
                .map(|(name, _)| name.split(" (").next().unwrap_or(name).to_string())
                .or_else(|| Address::parse(&url).ok().map(|a| a.host))
                .unwrap_or_else(|| "your online AI".into())
        }
    }
}

pub fn chosen(home: &Path) -> Assistant {
    Settings::load(&home.join(ACCESS)).map_or(Assistant::None, |s| s.assistant)
}

/// The program of an AI that is signed in to by itself.
pub fn program(which: Assistant) -> Option<PathBuf> {
    match which {
        Assistant::Claude => on_path(&["claude.exe", "claude.cmd"]),
        Assistant::Codex => on_path(&["codex.exe", "codex.cmd"]),
        _ => None,
    }
}

/// Whether a model server listens on this PC. Quick, so it can be asked while
/// someone waits.
pub fn local_runs() -> bool {
    [11434, 1234, 8080]
        .map(|port| {
            std::thread::spawn(move || {
                let at = SocketAddr::from(([127, 0, 0, 1], port));
                TcpStream::connect_timeout(&at, Duration::from_millis(250)).is_ok()
            })
        })
        .into_iter()
        .any(|t| t.join().unwrap_or(false))
}

/// The ones that can be used at once, with nothing more to fill in.
pub fn ready(home: &Path) -> Vec<Assistant> {
    let now = chosen(home);
    let mut found: Vec<Assistant> = [Assistant::Claude, Assistant::Codex]
        .into_iter()
        .filter(|a| *a == now || program(*a).is_some())
        .collect();
    if now == Assistant::Local || local_runs() {
        found.push(Assistant::Local);
    }
    found
}

fn place(address: &Address) -> HSTRING {
    format!("CoMochi AI key: {}:{}", address.host, address.port).into()
}

/// The key kept for this address. Windows can say for a moment that there is none
/// while it writes another password, so it is asked again before that is believed.
pub fn key(address: &Address) -> Option<String> {
    (0..4).find_map(|again| {
        if again > 0 {
            std::thread::sleep(Duration::from_millis(30));
        }
        read_key(address)
    })
}

fn read_key(address: &Address) -> Option<String> {
    let mut found: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: what is found is copied, then freed once.
    unsafe {
        CredReadW(&place(address), CRED_TYPE_GENERIC, None, &mut found).ok()?;
        let c = &*found;
        let bytes =
            std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec();
        CredFree(found.cast());
        String::from_utf8(bytes).ok().filter(|k| !k.is_empty())
    }
}

pub fn keep_key(address: &Address, key: &str) -> Result<(), String> {
    let (target, user) = (place(address), HSTRING::from("CoMochi"));
    let mut bytes = key.as_bytes().to_vec();
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_ptr().cast_mut()),
        UserName: PWSTR(user.as_ptr().cast_mut()),
        CredentialBlobSize: bytes.len() as u32,
        CredentialBlob: bytes.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // SAFETY: everything it points at lives through the call.
    unsafe { CredWriteW(&credential, 0) }
        .map_err(|e| format!("Windows could not keep the key: {}", e.message()))
}

pub fn forget_key(address: &Address) {
    // SAFETY: the name lives through the call.
    let _ = unsafe { CredDeleteW(PCWSTR(place(address).as_ptr()), CRED_TYPE_GENERIC, None) };
}

/// The key to use: the one just typed, or else the one kept for that address.
fn with_key(url: &str, typed: &str) -> Result<(Address, Option<String>), String> {
    let address = Address::parse(url.trim())?;
    let typed = typed.trim();
    let key = if typed.is_empty() {
        key(&address)
    } else {
        Some(typed.to_string())
    };
    if key.is_none() && !address.is_here() {
        return Err("It needs your key for that service.".into());
    }
    Ok((address, key))
}

fn refused(status: u32, answer: &[u8]) -> String {
    let said: Value = serde_json::from_slice(answer).unwrap_or_default();
    let said = if said.is_array() { &said[0] } else { &said };
    let why = said["error"]["message"]
        .as_str()
        .or(said["message"].as_str())
        .unwrap_or_default();
    let why: String = why.chars().take(200).collect();
    match status {
        401 | 403 => format!("The service did not accept that key. {why}"),
        404 => format!("There is no such AI at that address. {why}"),
        429 => format!("The service says you have used all you may for now. {why}"),
        _ => format!("The service answered {status}. {why}"),
    }
    .trim()
    .to_string()
}

/// The models to choose from there, without those that do not hold a
/// conversation.
pub fn models(url: &str, typed: &str) -> Result<Vec<String>, String> {
    const OTHER: [&str; 13] = [
        "embed",
        "tts",
        "whisper",
        "dall-e",
        "image",
        "audio",
        "moderation",
        "realtime",
        "transcribe",
        "sora",
        "veo",
        "imagen",
        "ocr",
    ];
    let (address, key) = with_key(url, typed)?;
    let (status, answer) = http::json(&address, "/models", None, key.as_deref())?;
    if status != 200 {
        return Err(refused(status, &answer));
    }
    let list: Value = serde_json::from_slice(&answer).unwrap_or_default();
    let mut found: Vec<String> = list["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["id"].as_str())
        .filter(|id| !OTHER.iter().any(|o| id.to_lowercase().contains(o)))
        .map(str::to_string)
        .collect();
    found.sort();
    if found.is_empty() {
        return Err("That service lists no AI to choose from.".into());
    }
    Ok(found)
}

/// Asks it for one word, and only keeps what works.
pub fn use_online(home: &Path, url: &str, model: &str, typed: &str) -> Result<(), String> {
    let (address, key) = with_key(url, typed)?;
    let model = model.trim();
    if model.is_empty() {
        return Err("Choose which AI first.".into());
    }
    let hello = json!({"model": model, "messages": [{"role": "user", "content": "Say hello."}]});
    let (status, answer) = http::json(
        &address,
        "/chat/completions",
        Some(&hello.to_string()),
        key.as_deref(),
    )?;
    if status != 200 {
        return Err(refused(status, &answer));
    }
    if !typed.trim().is_empty() {
        keep_key(&address, typed.trim())?;
    }
    Chosen {
        url: url.trim().trim_end_matches('/').into(),
        model: model.into(),
        ..Chosen::load(home)
    }
    .save(home)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_kept_for_its_address_only() {
        let here = Address::parse("https://comochi-test.invalid/v1").unwrap();
        let there = Address::parse("https://elsewhere.invalid/v1").unwrap();
        keep_key(&here, "not-a-real-key").unwrap();
        assert_eq!(key(&here).as_deref(), Some("not-a-real-key"));
        assert_eq!(key(&there), None);
        assert!(with_key("https://elsewhere.invalid/v1", "").is_err());
        forget_key(&here);
        assert_eq!(key(&here), None);
    }

    #[test]
    fn an_online_one_is_listed_and_tried_before_it_is_kept() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let serve = std::thread::spawn(move || {
            let all = json!({"data": [{"id": "talks"}, {"id": "text-embedding-9"}]});
            let no = json!({"error": {"message": "Wrong key."}});
            let yes = json!({"choices": [{"message": {"content": "Hello."}}]});
            for (status, answer) in [(200, all), (401, no), (200, yes)] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut text = String::new();
                let mut buffer = [0u8; 4096];
                while !text.contains("\r\n\r\n")
                    || (text.starts_with("POST") && !text.ends_with('}'))
                {
                    let n = stream.read(&mut buffer).unwrap();
                    text.push_str(&String::from_utf8_lossy(&buffer[..n]));
                }
                assert!(text.contains("Authorization: Bearer typed"), "{text}");
                let body = answer.to_string();
                let length = body.len();
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
                )
                .unwrap();
            }
        });
        let home = std::env::temp_dir().join(format!("comochi-online-{}", std::process::id()));
        assert_eq!(models(&url, "typed").unwrap(), ["talks"]);
        let refused = use_online(&home, &url, "talks", "typed").unwrap_err();
        assert!(refused.contains("did not accept") && refused.contains("Wrong key."));
        assert_eq!(Chosen::load(&home), Chosen::default());
        use_online(&home, &url, "talks", "typed").unwrap();
        serve.join().unwrap();
        assert_eq!(Chosen::load(&home).model, "talks");
        let address = Address::parse(&url).unwrap();
        assert_eq!(key(&address).as_deref(), Some("typed"));
        forget_key(&address);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn the_file_never_holds_a_key_and_names_are_plain() {
        let home = std::env::temp_dir().join(format!("comochi-ai-{}", std::process::id()));
        let mut chosen = Chosen {
            url: SERVICES[1].1.into(),
            model: "some-model".into(),
            ..Chosen::default()
        };
        chosen.save(&home).unwrap();
        assert_eq!(Chosen::load(&home), chosen);
        assert_eq!(name(&home, Assistant::Online), "Google Gemini");
        chosen.url = "https://my.server.example/v1".into();
        chosen.save(&home).unwrap();
        assert_eq!(name(&home, Assistant::Online), "my.server.example");
        let text = std::fs::read_to_string(home.join(FILE)).unwrap();
        assert!(!text.contains("key"));
        let _ = std::fs::remove_dir_all(home);
    }
}
