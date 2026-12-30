//! What the page can ask for, and what it shows.

use super::connect;
use super::startup::{self, Startup};
use crate::buddy;
use comochi_core::access;
use comochi_core::config::Config;
use comochi_ipc::{connect_or_start, Client};
use comochi_proto::{method, paths, Pulse};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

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
        "tools": tools.as_ref().is_ok_and(|t| t.on),
        "leader": tools.as_ref().map(|t| t.leader.clone()).unwrap_or_default(),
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
        "ready" => Ok(String::new()),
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
        "connect" => done(connect::set(text("app"), on, &sibling("mochictl.exe"))),
        "chat" => call(home, method::ACCESS, json!({ "chat": text("text") })),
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
}
