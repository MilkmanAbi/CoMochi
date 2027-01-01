//! What the page can ask for, and what it shows.

use super::connect;
use super::pages;
use super::startup::{self, Startup};
use super::tasks;
use crate::buddy;
use comochi_core::access::{self, needs};
use comochi_core::config::Config;
use comochi_ipc::{connect_or_start, Client};
use comochi_proto::{method, paths, Pulse};
use comochi_win::ai;
use comochi_win::http::Address;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Says that first-time setup was finished. A file of its own: older versions
/// refuse a `config.json` with settings they do not know.
const SETUP: &str = "setup.json";

/// How the mochi works with this person, and where they were. Only the page
/// knows what is in it.
const MOCHI: &str = "mochi.json";
/// Far more than it ever holds.
const MOCHI_MOST: usize = 16 * 1024;

/// The tray's name: its calls are the person's, not an agent at work.
const SESSION: &str = "tray";

fn sibling(name: &str) -> PathBuf {
    std::env::current_exe()
        .unwrap_or_default()
        .with_file_name(name)
}

fn call(home: &Path, name: &str, params: Value) -> Result<String, String> {
    let reply = connect_or_start(home, &sibling("mochid.exe"), SESSION)
        .map_err(|e| e.to_string())?
        .call(name, params)
        .map_err(|e| e.to_string())?;
    if reply.ok {
        Ok(reply.joined_text())
    } else {
        Err(reply.joined_text())
    }
}

/// How the daemon is, over a connection that is kept.
#[derive(Default)]
pub struct Daemon {
    client: Option<Client>,
}

pub enum Health {
    Running(Pulse),
    /// One from before this app, which does not know what it is asked.
    Old,
    Absent,
}

impl Daemon {
    /// With `wait`, answers when something has changed, or after some seconds.
    pub fn health(&mut self, home: &Path, wait: bool) -> Health {
        if self.client.is_none() {
            self.client = comochi_ipc::pipe_name(home)
                .ok()
                .and_then(|pipe| Client::connect(&pipe, SESSION, Duration::ZERO).ok());
        }
        let Some(client) = &mut self.client else {
            return Health::Absent;
        };
        match client.call(method::PULSE, json!({ "wait": wait })) {
            Ok(reply) if reply.ok => {
                serde_json::from_str(&reply.joined_text()).map_or(Health::Old, Health::Running)
            }
            Ok(_) => Health::Old,
            Err(_) => {
                self.client = None;
                Health::Absent
            }
        }
    }
}

pub fn setup_done(home: &Path) -> bool {
    std::fs::read_to_string(home.join(SETUP))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .is_some_and(|v| v["setup_done"] == true)
}

/// Whether the mochi may do things. One who pressed Esc earlier and now asks for
/// something wants it.
fn may_help(home: &Path) -> Result<(), String> {
    if let Ok(config) = Config::load(&home.join(paths::CONFIG_FILE)) {
        if !config.agents {
            return Err(
                "Helping is switched off. Turn on \u{201C}Agents can use this PC\u{201D} under \
                 All settings."
                    .into(),
            );
        }
        let _ = call(home, method::MODE, json!({ "set": config.mode }));
    }
    Ok(())
}

/// Whether the person wants to hear it.
pub fn speaks(home: &Path) -> bool {
    mochi(home)["voice"] == true
}

/// Keeps whether they want to hear it.
pub fn speak(home: &Path, on: bool) -> Result<(), String> {
    let mut now = mochi(home);
    now["voice"] = json!(on);
    keep_mochi(home, &now)
}

/// The mochi has asked what would help.
pub fn setup_finished(home: &Path) -> Result<(), String> {
    std::fs::create_dir_all(home)
        .and_then(|()| std::fs::write(home.join(SETUP), r#"{"setup_done": true}"#))
        .map_err(|e| format!("cannot write {SETUP}: {e}"))
}

/// Chooses who answers questions.
pub fn use_assistant(home: &Path, which: access::Assistant) -> Result<(), String> {
    call(
        home,
        method::ACCESS,
        json!({"set": "assistant", "to": which}),
    )
    .map(drop)
}

/// The AI choices, for the page. Never the key itself, only whether there is one.
fn ai_state(home: &Path, which: access::Assistant) -> Value {
    use access::Assistant::{Claude, Codex};
    let chosen = ai::Chosen::load(home);
    let here = |which| ai::program(which).is_some();
    json!({
        "name": ai::name(home, which),
        "url": chosen.url,
        "model": chosen.model,
        "command": chosen.command,
        "key": Address::parse(&chosen.url).is_ok_and(|a| ai::key(&a).is_some()),
        "services": ai::SERVICES,
        "here": {"claude": here(Claude), "codex": here(Codex)},
    })
}

pub fn chat(home: &Path, question: &str) -> Result<String, String> {
    may_help(home)?;
    call(home, method::ACCESS, json!({ "chat": question }))
}

pub fn stop_chat(home: &Path) {
    let _ = call(home, method::ACCESS, json!({"run": "hush"}));
}

/// How the mochi on the desktop sees the window with this title.
pub fn eyes(home: &Path, title: &str, handle: isize) -> pages::Window {
    let allowed = may_help(home);
    let (home, its) = (home.to_path_buf(), home.to_path_buf());
    pages::Window::new(
        Box::new(move |name, params| {
            allowed.clone()?;
            call(&home, name, params)
        }),
        its,
        title,
        handle,
    )
}

fn mochi(home: &Path) -> Value {
    std::fs::read_to_string(home.join(MOCHI))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn keep_mochi(home: &Path, what: &Value) -> Result<(), String> {
    let text = what.to_string();
    if !what.is_object() || text.len() > MOCHI_MOST {
        return Err("that is not how the mochi works".into());
    }
    std::fs::create_dir_all(home)
        .and_then(|()| std::fs::write(home.join(MOCHI), text))
        .map_err(|e| format!("cannot write {MOCHI}: {e}"))
}

/// What setup would turn on for the needs the page names.
fn setup_plan(home: &Path, chosen: &Value) -> Result<needs::Plan, String> {
    let chosen: Vec<needs::Need> =
        serde_json::from_value(chosen.clone()).map_err(|e| e.to_string())?;
    let now = access::Settings::load(&home.join(access::FILE))?;
    Ok(needs::plan(
        &chosen,
        comochi_win::speech::screen_reader(),
        &now,
    ))
}

/// Turns on what the person kept. The page only names settings: their values
/// come from the plan. `set` is `access set`, and everything it refuses is
/// told, never hidden.
fn setup_apply(
    home: &Path,
    request: &Value,
    mut set: impl FnMut(&str, &str) -> Result<String, String>,
) -> Result<String, String> {
    let plan = setup_plan(home, &request["needs"])?;
    let listed = |list: &str, name: &str| {
        request[list]
            .as_array()
            .is_some_and(|names| names.iter().any(|n| n == name))
    };
    let kept = plan
        .changes
        .iter()
        .filter(|c| !listed("removed", c.part_of.unwrap_or(c.name)));
    let asked = plan.offers.iter().filter(|c| listed("added", c.name));
    let mut wanted: Vec<(&str, &str, &str)> = kept
        .chain(asked)
        .map(|c| (c.name, c.value, c.says))
        .collect();
    // "Not now" sends nothing, so a helper chosen earlier stays.
    match request["assistant"].as_str() {
        Some("claude") => wanted.push(("assistant", "claude", "AI helper: Claude Code.")),
        Some("codex") => wanted.push(("assistant", "codex", "AI helper: Codex.")),
        Some("local") => wanted.push(("assistant", "local", "AI helper: a model on this PC.")),
        _ => {}
    }
    let (mut done, mut failed) = (Vec::new(), Vec::new());
    for (name, value, says) in &wanted {
        match set(name, value) {
            Ok(reply) => {
                done.push((*says).to_string());
                // Kept, but something beside it does not work.
                if let Some((_, trouble)) = reply.split_once("\nnot everything works: ") {
                    failed.push(format!("{says} But not everything works: {trouble}"));
                }
            }
            Err(problem) => failed.push(format!("Not turned on: {says} ({problem})")),
        }
    }
    // When nothing at all worked, offer setup again next time.
    let finished = wanted.is_empty() || !done.is_empty();
    if finished {
        std::fs::create_dir_all(home)
            .and_then(|()| std::fs::write(home.join(SETUP), r#"{"setup_done": true}"#))
            .map_err(|e| format!("cannot write {SETUP}: {e}"))?;
    }
    Ok(
        json!({"done": done, "failed": failed, "finished": finished, "tips": plan.tips})
            .to_string(),
    )
}

/// The voices to choose from, by a short name. Windows lists some twice.
fn voices() -> Vec<Value> {
    let mut found: Vec<Value> = Vec::new();
    for (full, _) in comochi_win::speech::voices() {
        let (name, language) = full.split_once(" - ").unwrap_or((&full, ""));
        let name = name.trim_start_matches("Microsoft ");
        let name = name.trim_end_matches(" Desktop");
        let same = |v: &Value| v["name"] == name && v["language"] == language;
        if !found.iter().any(same) {
            found.push(json!({"name": name, "language": language, "full": full}));
        }
    }
    found
}

/// Everything the page shows.
pub fn state(home: &Path, health: &Health) -> Value {
    let config = Config::load(&home.join(paths::CONFIG_FILE));
    let tools = access::Settings::load(&home.join(access::FILE));
    let ctl = sibling("mochictl.exe");
    let (daemon, pulse) = match health {
        Health::Running(pulse) => ("running", pulse.clone()),
        Health::Old => ("old", Pulse::default()),
        Health::Absent => ("none", Pulse::default()),
    };
    let everyday = paths::default_home().is_some_and(|d| d == home);
    json!({
        "daemon": daemon,
        "mode": pulse.mode.or(config.as_ref().ok().map(|c| c.mode)),
        "working": pulse.working,
        "stopped": pulse.stopped,
        "asking": pulse.asking,
        "thinking": pulse.thinking,
        "problem": config.as_ref().err().or(tools.as_ref().err()),
        "config": config.unwrap_or_default(),
        "setup_done": setup_done(home),
        "mochi": mochi(home),
        "tasks": tasks::list(),
        "reader": comochi_win::speech::screen_reader(),
        "voices": voices(),
        "voice": tools.as_ref().map(|t| json!({"name": t.voice, "speed": t.speed})).unwrap_or_default(),
        "tools": tools.as_ref().is_ok_and(|t| t.on),
        "leader": tools.as_ref().map(|t| t.leader.clone()).unwrap_or_default(),
        "ai": ai_state(home, tools.as_ref().map(|t| t.assistant).unwrap_or_default()),
        "assistant": tools.map(|t| t.assistant).unwrap_or_default(),
        "buddy": buddy::is_shown(),
        "startup": everyday.then(|| {
            let program = Startup::default().program();
            let ours = std::env::current_exe().unwrap_or_default();
            let on = program.as_deref().is_some_and(|p| startup::same(p, &ours));
            json!({"on": on, "other": program.filter(|_| !on)})
        }),
        "apps": connect::list(&ctl),
        "copy": connect::config(&ctl),
        "version": env!("CARGO_PKG_VERSION"),
    })
}

/// Carries out what the page asked for. May take minutes (a question).
pub fn perform(home: &Path, request: &Value) -> Result<String, String> {
    let text = |name: &str| request[name].as_str().unwrap_or_default();
    let on = request["to"] == true;
    let done = |result: Result<(), String>| result.map(|()| String::new());
    match text("do") {
        "ready" | "front" => Ok(String::new()),
        "mochi" => done(keep_mochi(home, &request["to"])),
        "task" => {
            may_help(home)?;
            let practice = sibling("comochi-practice.exe");
            tasks::start(
                &|name, params| call(home, name, params),
                &practice.to_string_lossy(),
                request,
            )
        }
        what if what.starts_with("page-") => {
            may_help(home)?;
            pages::perform(&|name, params| call(home, name, params), request)
        }
        "task-check" => tasks::check(request),
        "task-now" => call(home, method::GUIDE, json!({ "id": request["guide"] })),
        "task-stop" => call(
            home,
            method::GUIDE,
            json!({ "id": request["guide"], "stop": true }),
        ),
        "say" => call(
            home,
            method::ASSIST,
            json!({ "steps": [["speak", text("text")]] }),
        ),
        "quit" => {
            let _ = call(home, method::SHUTDOWN, json!({}));
            crate::tray::quit(home);
            Ok(String::new())
        }
        "setup-plan" => setup_plan(home, &request["needs"])
            .and_then(|plan| serde_json::to_string(&plan).map_err(|e| e.to_string())),
        "setup-apply" => setup_apply(home, request, |name, value| {
            call(home, method::ACCESS, json!({"set": name, "to": value}))
        }),
        "config" => {
            let _ = std::fs::create_dir_all(home);
            let file = home.join(paths::CONFIG_FILE);
            done(Config::change(&file, text("name"), request["to"].clone()))
        }
        "mode" => {
            let wanted = &request["to"];
            call(home, method::MODE, json!({ "set": wanted }))?;
            // The separate desktop is opened when asked for, not at every start.
            if wanted != "separate" {
                Config::change(&home.join(paths::CONFIG_FILE), "mode", wanted.clone())?;
            }
            Ok(String::new())
        }
        // Setting a mode again asks to resume.
        "continue" => call(home, method::MODE, json!({ "set": request["mode"] })),
        "access" => call(
            home,
            method::ACCESS,
            json!({"set": text("name"), "to": text("to")}),
        ),
        "buddy" => {
            if on {
                buddy::show(home.to_path_buf());
            } else {
                buddy::hide();
            }
            let begun = Instant::now();
            while buddy::is_shown() != on && begun.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(String::new())
        }
        "startup" => {
            let program = std::env::current_exe().map_err(|e| e.to_string())?;
            done(Startup::default().set(on, &program))
        }
        "ai-models" => ai::models(text("url"), text("key"))
            .and_then(|all| serde_json::to_string(&all).map_err(|e| e.to_string())),
        "ai-online" => done(
            ai::use_online(home, text("url"), text("model"), text("key"))
                .and_then(|()| use_assistant(home, access::Assistant::Online)),
        ),
        "ai-forget" => {
            ai::forget_key(&Address::parse(text("url"))?);
            done(use_assistant(home, access::Assistant::None))
        }
        "ai-other" => {
            let command = text("command").trim();
            if command.is_empty() || command.contains(['\r', '\n']) {
                return Err("Write the command of your program first, in one line.".into());
            }
            let chosen = ai::Chosen {
                command: command.into(),
                ..ai::Chosen::load(home)
            };
            done(
                chosen
                    .save(home)
                    .and_then(|()| use_assistant(home, access::Assistant::Other)),
            )
        }
        "connect" => done(connect::set(text("app"), on, &sibling("mochictl.exe"))),
        "chat" => call(home, method::ACCESS, json!({ "chat": text("text") })),
        "recent" => call(home, method::ACCESS, json!({ "recent": text("what") })),
        "chat-stop" => call(home, method::ACCESS, json!({"run": "hush"})),
        "open" => {
            let _ = std::fs::create_dir_all(home);
            // SAFETY: the strings live through the call.
            unsafe {
                ShellExecuteW(
                    None,
                    w!("open"),
                    &HSTRING::from(home.as_os_str()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                );
            }
            Ok(String::new())
        }
        "restart" => {
            if let Ok(pipe) = comochi_ipc::pipe_name(home) {
                if let Ok(mut old) = Client::connect(&pipe, SESSION, Duration::ZERO) {
                    let _ = old.call(method::SHUTDOWN, json!({}));
                }
                // It answers before it has gone.
                let begun = Instant::now();
                while Client::connect(&pipe, SESSION, Duration::ZERO).is_ok()
                    && begun.elapsed() < Duration::from_secs(5)
                {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            call(home, method::PING, json!({}))
        }
        other => Err(format!("the page asked for something unknown: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_page_changes_is_what_it_shows() {
        let home = std::env::temp_dir().join(format!("comochi-app-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let ask = |request: Value| perform(&home, &request);
        let shown = || state(&home, &Health::Absent);
        assert_eq!(shown()["config"]["agents"], true);
        // Not the everyday folder: starting with Windows would start that one.
        assert_eq!(shown()["startup"], Value::Null);
        ask(json!({"do": "config", "name": "agents", "to": false})).unwrap();
        ask(json!({"do": "config", "name": "notify.sound", "to": false})).unwrap();
        assert_eq!(shown()["config"]["agents"], false);
        assert_eq!(shown()["config"]["notify"]["sound"], false);
        assert!(ask(json!({"do": "config", "name": "agents", "to": "x"})).is_err());
        assert!(ask(json!({"do": "format the disk"})).is_err());
        std::fs::write(home.join(paths::CONFIG_FILE), "{").unwrap();
        assert!(shown()["problem"].as_str().unwrap().contains("not valid"));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn the_mochi_remembers_what_the_page_gives_it() {
        let home = std::env::temp_dir().join(format!("comochi-ways-{}", std::process::id()));
        let shown = || state(&home, &Health::Absent);
        assert_eq!(shown()["mochi"], json!({}));
        perform(&home, &json!({"do": "mochi", "to": {"voice": true}})).unwrap();
        assert_eq!(shown()["mochi"]["voice"], true);
        assert!(perform(&home, &json!({"do": "mochi", "to": "x"})).is_err());
        assert_eq!(shown()["tasks"].as_array().unwrap().len(), 4);
        std::fs::write(home.join(MOCHI), "{").unwrap();
        assert_eq!(shown()["mochi"], json!({}));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn setup_is_offered_once_and_writes_what_was_kept() {
        let home = std::env::temp_dir().join(format!("comochi-setup-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let file = home.join(access::FILE);
        let offered = || state(&home, &Health::Absent)["setup_done"] == false;
        assert!(offered());
        // Looking at the plan, and going no further, changes nothing.
        perform(
            &home,
            &json!({"do": "setup-plan", "needs": ["read", "move"]}),
        )
        .unwrap();
        assert!(offered() && !file.exists() && !home.join(SETUP).exists());

        let request = json!({"needs": ["read", "move", "hear"], "removed": ["speed"]});
        // Nothing worked: setup is offered again.
        let report = setup_apply(&home, &request, |_, _| Err("no daemon".into())).unwrap();
        assert!(report.contains("no daemon") && offered());

        // Stands in for the daemon.
        let report = setup_apply(&home, &request, |name, value| {
            let mut now = serde_json::to_value(access::Settings::load(&file)?).unwrap();
            if now.get(name).is_none() {
                return Err(format!("no setting {name}"));
            }
            now[name] = match (name, value) {
                (_, "on") => json!(true),
                ("filter", word) => json!(word),
                (_, number) => json!(number.parse::<i32>().unwrap()),
            };
            let now: access::Settings = serde_json::from_value(now).unwrap();
            now.save(&file).map(|()| String::new())
        })
        .unwrap();
        assert!(!report.contains("Not turned on"), "{report}");
        let written = access::Settings::load(&file).unwrap();
        assert!(written.on && written.alerts && !written.dwell);
        assert_eq!(
            (written.scan_ms, written.strength, written.speed),
            (1800, 30, 0)
        );
        assert!(!offered());
        // Removing the tint removes its strength with it.
        let without = json!({"needs": ["read"], "removed": ["filter"]});
        let mut sent = Vec::new();
        setup_apply(&home, &without, |name, _| {
            sent.push(name.to_string());
            Ok(String::new())
        })
        .unwrap();
        assert_eq!(sent, ["on", "speed"]);
        // The flag is not in config.json.
        assert!(!home.join(paths::CONFIG_FILE).exists());
        std::fs::remove_dir_all(home).unwrap();
    }
}
