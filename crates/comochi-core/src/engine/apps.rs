//! `apps`: list windows, or start a program.

use super::{Call, Engine, Reply};
use crate::behaviour;
use crate::launch;
use crate::platform::WindowInfo;
use crate::policy::{normalize, Caller, Policy, Tier, NOT_LISTED};
use crate::render::clean;
use serde_json::Value;
use std::time::{Duration, Instant};

const WAIT_FOR_WINDOW: Duration = Duration::from_secs(8);
/// Some programs hand over to another one: after this long, whatever has
/// appeared is accepted.
const ANY_WINDOW_AFTER: Duration = Duration::from_secs(3);

pub(super) fn short_app(app: &str) -> &str {
    app.strip_suffix(".exe").unwrap_or(app)
}

impl Engine {
    /// The rule that hides an app from this session altogether, if any.
    pub(super) fn hidden(&self, call: &Call, info: &WindowInfo) -> Option<&'static str> {
        let session = self.sessions.get(&call.session);
        let caller = Caller {
            session: &call.session,
            host: session.map_or(&[][..], |s| &s.host),
            only: [
                call.config.only.as_deref(),
                session.and_then(|s| s.only.as_deref()),
            ],
            ask: false,
            launchers: false,
            shells: call.config.shells,
        };
        Policy::blocked(&caller, &info.app, Some(info.pid))
    }

    pub(super) fn describe(&mut self, call: &Call, info: &WindowInfo) -> String {
        let number = self.windows.number(info.id);
        let app = short_app(&info.app);
        if self.hidden(call, info).is_some() {
            // Not even the title: it may be sensitive.
            return format!("w{number} {app} (blocked)");
        }
        let minimized = if info.minimized { " min" } else { "" };
        format!("w{number} {app} \"{}\"{minimized}", clean(&info.title, 60))
    }

    pub(super) fn apps(&mut self, call: &Call, params: &Value) -> Result<Reply, String> {
        if let Some(target) = params["open"].as_str().filter(|t| !t.is_empty()) {
            let args = match &params["args"] {
                Value::Null => Vec::new(),
                Value::Array(list) => list
                    .iter()
                    .map(|a| a.as_str().map(str::to_string))
                    .collect::<Option<Vec<_>>>()
                    .ok_or("args is a list of strings")?,
                _ => return Err("args is a list of strings".into()),
            };
            let follow = super::flag(&params["follow"]).unwrap_or(false);
            return self.open(call, target, &args, follow);
        } else if !params["args"].is_null() {
            return Err("args go with open".into());
        }
        let needle = params["q"].as_str().map(str::to_lowercase);
        let mut lines = Vec::new();
        let mut off_limits = 0;
        for info in self.platform.windows() {
            if let Some(reason) = self.hidden(call, &info) {
                if reason != NOT_LISTED {
                    off_limits += 1;
                }
                continue;
            }
            if needle
                .as_ref()
                .is_some_and(|n| !info.title.to_lowercase().contains(n) && !info.app.contains(n))
            {
                continue;
            }
            lines.push(self.describe(call, &info));
        }
        if lines.is_empty() {
            lines.push("no matching windows".into());
        }
        if off_limits > 0 {
            lines.push(format!("({off_limits} off-limits windows not listed)"));
        }
        Ok(Reply::text(lines.join("\n")))
    }

    fn open(
        &mut self,
        call: &Call,
        target: &str,
        args: &[String],
        follow: bool,
    ) -> Result<Reply, String> {
        let program = program(target)?;
        let app = normalize(&program);
        self.allow(call, &app, 0, Tier::Full)?;
        launch::check_args(&app, args).map_err(|e| format!("denied: {e}"))?;
        let behaviour = behaviour::of(self.mode());
        self.gate(&behaviour)?;

        // On the separate desktop, an app that runs once per user would open
        // on the person's desktop instead: give it a profile of its own, or
        // refuse when it cannot have one.
        let mut profile = None;
        if self.worker {
            if launch::single_instance(&app) && self.platform.running_elsewhere(&app) {
                return Err(format!(
                    "denied: {} runs once per user and is open on the user's desktop, so it \
                     would open there instead of here. Use another program on this desktop, or \
                     ask the user to close theirs",
                    short_app(&app)
                ));
            }
            if let Some(dir) = launch::separate_profile(&app, &self.home) {
                std::fs::create_dir_all(&dir)
                    .map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
                profile = Some(dir);
            }
        }

        let before: Vec<_> = self.platform.windows().iter().map(|w| w.id).collect();
        // Held while the program starts, so it cannot take the person's focus.
        let mut guard = behaviour
            .protect_focus
            .then(|| self.platform.guard_new_windows());
        self.platform.launch(&program, args, profile.as_deref())?;
        let start = Instant::now();
        let mut new: Vec<WindowInfo> = Vec::new();
        while start.elapsed() < WAIT_FOR_WINDOW {
            self.platform.sleep(Duration::from_millis(150));
            if let Some(guard) = &mut guard {
                guard.check();
            }
            new = self
                .platform
                .windows()
                .into_iter()
                .filter(|w| !before.contains(&w.id) && self.hidden(call, w).is_none())
                .collect();
            let arrived = new.iter().any(|w| w.app == app);
            if arrived || (!new.is_empty() && start.elapsed() >= ANY_WINDOW_AFTER) {
                break;
            }
        }
        new.sort_by_key(|w| w.app != app);
        if let Some(guard) = &mut guard {
            // Some programs show a window first and take focus a moment later.
            for _ in 0..4 {
                self.platform.sleep(Duration::from_millis(100));
                guard.check();
            }
        } else if let Some(first) = new.first().filter(|_| behaviour.bring_forward) {
            self.platform.bring_forward(first.id);
        }
        self.log(call, &app, "open", None, "launch", true);
        if new.is_empty() {
            if self.worker && self.platform.running_elsewhere(&app) {
                return Ok(Reply::text(format!(
                    "started, but no window appeared on this desktop. {} also runs on the user's \
                     desktop and may have opened there instead; tell the user. Call apps to check \
                     here",
                    short_app(&app)
                )));
            }
            return Ok(Reply::text(
                "started, but no new window yet (it may have reused one); call apps",
            ));
        }
        let mut lines: Vec<String> = new.iter().map(|w| self.describe(call, w)).collect();
        if profile.is_some() {
            lines.push(format!(
                "({} runs with its own profile on this desktop, apart from the user's)",
                short_app(&app)
            ));
        }
        let mut text = lines.join("\n");
        if follow {
            text.push_str(&self.follow(call, &new[0]));
        }
        Ok(Reply::text(text))
    }
}

/// Accepts only a program name or local `.exe` path. No arguments, scripts,
/// documents, links or network paths: any of those would let something run that
/// policy never saw the name of.
fn program(target: &str) -> Result<String, String> {
    let refuse = || "denied: open takes a program name or a local .exe path".to_string();
    let target = target.trim();
    if target.is_empty()
        || target.starts_with("\\\\")
        || target.starts_with("//")
        || target.contains("://")
        || target.contains(['~', '"', '|', '<', '>', '*', '?'])
    {
        return Err(refuse());
    }
    let file = target.rsplit(['\\', '/']).next().unwrap_or(target);
    match file.rsplit_once('.') {
        Some((stem, ext)) if ext.eq_ignore_ascii_case("exe") && !stem.is_empty() => {
            Ok(target.to_string())
        }
        // Never let the shell pick the extension.
        None if !file.is_empty() && !file.contains(':') => Ok(format!("{target}.exe")),
        _ => Err(refuse()),
    }
}

#[cfg(test)]
mod tests {
    use super::program;

    #[test]
    fn open_accepts_programs_only() {
        assert_eq!(program("notepad").as_deref(), Ok("notepad.exe"));
        assert_eq!(program(r" C:\a b\x.EXE ").as_deref(), Ok(r"C:\a b\x.EXE"));
        for bad in [
            "",
            "x.bat",
            "x.lnk",
            "cmd.exe.",
            r"\\host\share\x.exe",
            "https://example.com",
            "ms-settings:display",
            "POWERS~1.EXE",
            "a\\",
        ] {
            assert!(program(bad).is_err(), "{bad}");
        }
    }
}
