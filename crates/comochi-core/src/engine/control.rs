//! `mode`, `awake`, `status`, `hello` and `desktop`.

use super::{flag, Call, Engine, Reply};
use crate::approval::{Answer, Question};
use crate::awake::Wish;
use crate::behaviour::{Behaviour, HANDSOFF_IDLE};
use crate::config::Approval;
use crate::policy::normalize;
use crate::steps::whole;
use comochi_proto::{paths, Mode, Status};
use serde_json::Value;
use std::time::Instant;

pub(super) const STOPPED: &str =
    "stopped: the user pressed Esc. Ask them before going on, then call mode to resume";
pub(super) const OFF: &str =
    "off: the user has switched agents off in the CoMochi app. Only they can switch them on; ask them";
pub(super) const PAUSED: &str =
    "paused: the user is using the mouse or keyboard; wait until they stop, then retry";
pub(super) const IN_USE: &str =
    "in_use: the user is working in that window; ask them, or wait, or switch mode";

impl Engine {
    /// Whether an action may start now.
    pub(super) fn gate(&mut self, behaviour: &Behaviour) -> Result<(), String> {
        if self.stopped {
            return Err(STOPPED.into());
        }
        if self.platform.secure_prompt() {
            return Err(super::notify::UAC.into());
        }
        if behaviour.pause_on_touch && self.platform.idle() < HANDSOFF_IDLE {
            return Err(PAUSED.into());
        }
        Ok(())
    }

    pub(super) fn hello(&mut self, call: &Call, params: &Value) -> Result<Reply, String> {
        let only = match &params["only"] {
            Value::Null => None,
            Value::Array(list) => Some(
                list.iter()
                    .map(|v| {
                        v.as_str()
                            .map(normalize)
                            .ok_or("only is a list of app names")
                    })
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            _ => return Err("only is a list of app names".into()),
        };
        let ephemeral = flag(&params["ephemeral"]).unwrap_or(false);
        let session = self.session(&call.session);
        if let Some(only) = only {
            // A session can narrow what it may use, never widen it again.
            session.only = Some(match session.only.take() {
                Some(old) => old.into_iter().filter(|a| only.contains(a)).collect(),
                None => only,
            });
        }
        session.release_on_disconnect = ephemeral;
        Ok(Reply::text(format!(
            "comochi {} mode={}",
            env!("CARGO_PKG_VERSION"),
            self.mode().name()
        )))
    }

    pub(super) fn mode_call(&mut self, call: &Call, params: &Value) -> Result<Reply, String> {
        let wanted = match &params["set"] {
            Value::Null => None,
            value => Some(
                value
                    .as_str()
                    .and_then(Mode::parse)
                    .ok_or("mode is takeover, handsoff, background or separate")?,
            ),
        };
        let close = flag(&params["close"]).unwrap_or(false);
        if self.worker && (wanted.is_some() || close) {
            return Err("the mode is set from the main desktop".into());
        }
        let mut notes = Vec::new();
        if let Some(wanted) = wanted {
            if call.config.lock_mode && wanted != self.mode() {
                return Err(format!(
                    "denied: the user locked the mode to {}",
                    self.mode().name()
                ));
            }
            // That would open a desktop for an agent.
            if wanted == Mode::Separate {
                self.off(&call.config)?;
            }
            // Only the person can undo their stop.
            if self.stopped {
                match self.approvals.ask("resume", Question::Resume) {
                    None => {
                        return Err(
                            "waiting: the user has not answered whether you may continue; \
                             try again"
                                .into(),
                        )
                    }
                    Some(Answer::Deny) => {
                        return Err("denied: the user wants you to stay stopped".into())
                    }
                    Some(_) => self.stopped = false,
                }
            }
            if wanted == Mode::Separate {
                let separate = self
                    .separate
                    .as_mut()
                    .ok_or("the separate desktop is not available here")?;
                notes.push(separate.open()?);
            }
            if wanted != self.mode() {
                if matches!(wanted, Mode::Takeover | Mode::HandsOff) {
                    self.platform.notify(&format!(
                        "CoMochi: an agent switched to {} mode and may use your screen. \
                         Press Esc while it acts to stop it.",
                        wanted.name()
                    ));
                }
                if wanted == Mode::Separate || self.mode() == Mode::Separate {
                    notes.push("window numbers differ here: call apps".into());
                }
                self.chosen = Some(wanted);
                self.log(call, "-", "mode", None, wanted.name(), true);
            }
        }
        if close {
            if let Some(separate) = &mut self.separate {
                notes.push(separate.close()?);
                if self.mode() == Mode::Separate && !call.config.lock_mode {
                    self.chosen = Some(match call.config.mode {
                        Mode::Separate => Mode::Takeover,
                        other => other,
                    });
                }
            }
        }
        let mut lines = vec![format!("mode {}", self.mode().describe())];
        if call.config.lock_mode {
            lines.push("(locked by the user)".into());
        }
        if self.stopped {
            lines.push(STOPPED.into());
        }
        lines.extend(notes);
        Ok(Reply::text(lines.join("\n")))
    }

    pub(super) fn awake(&mut self, call: &Call, params: &Value) -> Result<Reply, String> {
        let now = Instant::now();
        if self.worker {
            return Err("keep the PC awake from the main desktop".into());
        }
        let on = flag(&params["on"]);
        if on == Some(false) {
            let all = flag(&params["all"]).unwrap_or(false);
            let session = (!all).then_some(call.session.as_str());
            let released = self.keeper.release(session, now);
            let first = if released {
                "released"
            } else {
                "nothing of yours to release"
            };
            return Ok(Reply::text(format!(
                "{first}\n{}",
                self.keeper.describe(now)
            )));
        }
        let number = |name: &str| match &params[name] {
            Value::Null => Ok(None),
            value => whole(value)
                .map(Some)
                .ok_or_else(|| format!("{name} is a whole number")),
        };
        let wish = Wish {
            minutes: number("minutes")?,
            display: flag(&params["display"]).unwrap_or(false),
            lid: flag(&params["lid"]).unwrap_or(false),
            floor: number("floor")?.map(|f| f.min(255) as u8),
            pid: number("pid")?.map(|p| u32::try_from(p).unwrap_or(u32::MAX)),
        };
        if on.is_none() && wish == Wish::default() {
            return Ok(Reply::text(self.keeper.describe(now)));
        }

        let mut allowed = false;
        let mut note = None;
        if let Some(detail) = self.keeper.settings_needed(&wish) {
            allowed = call.config.power_settings == Approval::Allow || self.policy.power_allowed();
            if !allowed {
                let key = format!("power\n{}", call.session);
                match self.approvals.ask(&key, Question::PowerSettings { detail }) {
                    None => {
                        return Err(
                            "waiting: the user has not answered the power settings dialog; \
                             tell them, then try again"
                                .into(),
                        )
                    }
                    Some(Answer::Deny) => {
                        note = Some("the user did not allow power setting changes");
                    }
                    Some(answer) => {
                        allowed = true;
                        if answer == Answer::Always {
                            self.policy.allow_power_always();
                        }
                    }
                }
            }
        }
        if wish.lid && !allowed && note.is_some() {
            return Err(
                "denied: staying awake with the lid closed needs the user's permission".into(),
            );
        }
        self.keeper.set(&call.session, wish, allowed, now)?;
        self.log(call, "-", "awake", None, "hold", true);
        let mut text = self.keeper.describe(now);
        if let Some(note) = note {
            text.push('\n');
            text.push_str(note);
        }
        Ok(Reply::text(text))
    }

    pub(super) fn status(&mut self, params: &Value) -> Result<Reply, String> {
        let config = self.home.join(paths::CONFIG_FILE);
        if flag(&params["json"]) == Some(true) {
            let status = Status {
                version: env!("CARGO_PKG_VERSION").into(),
                mode: self.mode(),
                locked: crate::config::Config::load(&config).is_ok_and(|c| c.lock_mode),
                stopped: self.stopped,
                awake: self.keeper.active(),
                separate_open: self.separate.as_mut().is_some_and(|s| s.is_open()),
            };
            let text = serde_json::to_string(&status).map_err(|e| e.to_string())?;
            return Ok(Reply::text(text));
        }
        let mut mode = format!("mode: {}", self.mode().name());
        match crate::config::Config::load(&config) {
            Ok(c) if c.lock_mode => mode.push_str(" (locked)"),
            Ok(_) => {}
            Err(e) => mode.push_str(&format!("\nconfig problem: {e}")),
        }
        if self.stopped {
            mode.push_str(" - stopped by the user");
        }
        let mut lines = vec![
            format!("CoMochi {}", env!("CARGO_PKG_VERSION")),
            mode,
            self.keeper.describe(Instant::now()),
        ];
        if let Some(separate) = &mut self.separate {
            lines.push(format!("separate desktop: {}", separate.status()));
        }
        if self.approvals.waiting() {
            lines.push("a dialog is waiting for an answer".into());
        }
        lines.push(format!("data: {}", self.home.display()));
        Ok(Reply::text(lines.join("\n")))
    }

    pub(super) fn desktop(&mut self, call: &Call, params: &Value) -> Result<Reply, String> {
        let command = params["command"].as_str().unwrap_or("status");
        if ["enable", "open"].contains(&command) {
            self.off(&call.config)?;
        }
        let separate = self
            .separate
            .as_mut()
            .ok_or("the separate desktop is not available here")?;
        let text = match command {
            "status" => separate.status(),
            "enable" => separate.enable(true)?,
            "disable" => separate.enable(false)?,
            "open" => separate.open()?,
            "show" => separate.show(true)?,
            "hide" => separate.show(false)?,
            "close" => {
                let text = separate.close()?;
                if self.mode() == Mode::Separate && !call.config.lock_mode {
                    self.chosen = Some(match call.config.mode {
                        Mode::Separate => Mode::Takeover,
                        other => other,
                    });
                }
                text
            }
            _ => {
                return Err("desktop is status, enable, disable, open, show, hide or close".into())
            }
        };
        Ok(Reply::text(text))
    }
}
