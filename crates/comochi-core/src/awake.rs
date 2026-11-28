//! Keeping the computer awake, and putting back whatever that changed.
//!
//! The rules come from the Caffeinate-Everything project:
//!
//! - A *power request* asks the system not to sleep. It disappears with the
//!   process that made it, so it is always safe.
//! - On Modern Standby machines running on battery, Windows ends system requests
//!   a few minutes after the sleep timeout. Staying awake there with the screen
//!   off needs the battery sleep timeout turned off for the duration.
//! - Staying awake with the lid closed needs the lid action set to "do nothing".
//!
//! The last two write to the person's power plan, so they need permission. Each
//! write is noted in a journal first and undone afterwards; a value the person
//! changed in the meantime is left as they set it.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Holds stop at this battery level unless the caller chooses otherwise.
pub const DEFAULT_FLOOR: u8 = 10;
const MAX_MINUTES: u64 = 7 * 24 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Setting {
    /// What closing the lid does. 0 is "do nothing".
    LidAction,
    /// Idle time before sleep, in seconds. 0 is "never".
    SleepTimeout,
}

/// A power-plan value on mains and on battery.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Values {
    pub ac: u32,
    pub dc: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PowerStatus {
    pub has_battery: bool,
    pub on_battery: bool,
    /// 0-100, when known.
    pub percent: Option<u8>,
    pub modern_standby: bool,
    pub has_lid: bool,
}

/// What the operating system backend provides.
pub trait Power {
    fn status(&mut self) -> PowerStatus;
    /// Asks the system not to sleep, and the display to stay on. Both false
    /// releases the request.
    fn hold(&mut self, system: bool, display: bool) -> Result<(), String>;
    /// An id for the active power plan.
    fn plan(&mut self) -> Result<String, String>;
    fn read(&mut self, plan: &str, setting: Setting) -> Result<Values, String>;
    fn write(&mut self, plan: &str, setting: Setting, values: Values) -> Result<(), String>;
    fn process_running(&mut self, pid: u32) -> bool;
    /// Counts as user activity, waking a dimmed or dark display.
    fn wake_display(&mut self);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wish {
    pub minutes: Option<u64>,
    /// Keep the screen on too.
    pub display: bool,
    /// Keep running with the lid closed.
    pub lid: bool,
    /// Stop below this battery percentage. 0 never stops.
    pub floor: Option<u8>,
    /// Stop when this process exits.
    pub pid: Option<u32>,
}

#[derive(Clone, Debug)]
struct Hold {
    display: bool,
    lid: bool,
    /// The person allowed power-plan changes for this hold.
    settings: bool,
    floor: u8,
    pid: Option<u32>,
    until: Option<Instant>,
}

impl Hold {
    fn low(&self, status: &PowerStatus) -> bool {
        status.on_battery
            && status
                .percent
                .is_some_and(|p| p <= self.floor && self.floor > 0)
    }
}

/// One setting we changed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    plan: String,
    setting: Setting,
    before: Values,
    after: Values,
}

/// The changes not yet undone, kept on disk so they survive a crash.
pub struct Journal {
    path: PathBuf,
}

impl Journal {
    pub fn new(path: PathBuf) -> Self {
        Journal { path }
    }

    pub fn load(&self) -> Vec<Change> {
        std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn save(&self, changes: &[Change]) -> Result<(), String> {
        if changes.is_empty() {
            return match std::fs::remove_file(&self.path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            };
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(changes).map_err(|e| e.to_string())?;
        let partial = self.path.with_extension("tmp");
        std::fs::write(&partial, text).map_err(|e| e.to_string())?;
        std::fs::rename(&partial, &self.path).map_err(|e| e.to_string())
    }

    /// Notes the change, then makes it. Does nothing if it is already so.
    fn apply(
        &self,
        power: &mut dyn Power,
        plan: &str,
        setting: Setting,
        wanted: impl Fn(Values) -> Values,
    ) -> Result<(), String> {
        let current = power.read(plan, setting)?;
        let after = wanted(current);
        if after == current {
            return Ok(());
        }
        let mut changes = self.load();
        match changes
            .iter_mut()
            .find(|c| c.plan == plan && c.setting == setting)
        {
            // Keep the original value from before our first change.
            Some(change) => change.after = after,
            None => changes.push(Change {
                plan: plan.to_string(),
                setting,
                before: current,
                after,
            }),
        }
        self.save(&changes)?;
        power.write(plan, setting, after)
    }

    /// Undoes the changes for settings that `keep` does not want held. Returns
    /// what could not be undone; those stay in the journal.
    pub fn restore(&self, power: &mut dyn Power, keep: &[Setting]) -> Vec<String> {
        let changes = self.load();
        if changes.is_empty() {
            return Vec::new();
        }
        let mut left = Vec::new();
        let mut problems = Vec::new();
        for change in changes {
            if keep.contains(&change.setting) {
                left.push(change);
                continue;
            }
            let result = power.read(&change.plan, change.setting).and_then(|now| {
                // Only put back what is still as we left it.
                let back = Values {
                    ac: if now.ac == change.after.ac {
                        change.before.ac
                    } else {
                        now.ac
                    },
                    dc: if now.dc == change.after.dc {
                        change.before.dc
                    } else {
                        now.dc
                    },
                };
                if back == now {
                    Ok(())
                } else {
                    power.write(&change.plan, change.setting, back)
                }
            });
            if let Err(e) = result {
                problems.push(format!("could not restore {:?}: {e}", change.setting));
                left.push(change);
            }
        }
        if let Err(e) = self.save(&left) {
            problems.push(format!("could not update the power journal: {e}"));
        }
        problems
    }
}

/// Every active hold, and what is currently applied for them.
pub struct Keeper {
    power: Box<dyn Power>,
    journal: Journal,
    /// By session.
    holds: BTreeMap<String, Hold>,
    applied: (bool, bool),
    problems: Vec<String>,
}

impl Keeper {
    /// Also undoes anything an earlier run left changed.
    pub fn new(mut power: Box<dyn Power>, journal: PathBuf) -> Self {
        let journal = Journal::new(journal);
        let problems = journal.restore(power.as_mut(), &[]);
        Keeper {
            power,
            journal,
            holds: BTreeMap::new(),
            applied: (false, false),
            problems,
        }
    }

    /// If granting this wish means changing power settings, says which.
    pub fn settings_needed(&mut self, wish: &Wish) -> Option<String> {
        let status = self.power.status();
        let mut changes = Vec::new();
        if wish.lid && status.has_lid {
            changes.push("closing the lid will do nothing");
        }
        if status.has_battery && status.modern_standby && (!wish.display || wish.lid) {
            changes.push("the on-battery sleep timeout will be off");
        }
        (!changes.is_empty()).then(|| {
            format!(
                "While keeping this PC awake, {}. This is undone afterwards.",
                changes.join(" and ")
            )
        })
    }

    /// Adds or replaces a session's hold. `settings` says whether power-plan
    /// changes are permitted for it.
    pub fn set(
        &mut self,
        session: &str,
        wish: Wish,
        settings: bool,
        now: Instant,
    ) -> Result<(), String> {
        if wish.minutes.is_some_and(|m| m == 0 || m > MAX_MINUTES) {
            return Err(format!("minutes is 1 to {MAX_MINUTES}"));
        }
        if wish.floor.is_some_and(|f| f > 100) {
            return Err("floor is 0 to 100".into());
        }
        if let Some(pid) = wish.pid {
            if !self.power.process_running(pid) {
                return Err(format!("no process {pid}"));
            }
        }
        let status = self.power.status();
        let hold = Hold {
            display: wish.display,
            lid: wish.lid && settings,
            settings,
            floor: wish.floor.unwrap_or(DEFAULT_FLOOR),
            pid: wish.pid,
            until: wish.minutes.map(|m| now + Duration::from_secs(m * 60)),
        };
        if hold.low(&status) {
            return Err(format!(
                "the battery is at {}%, at or below the floor of {}%",
                status.percent.unwrap_or(0),
                hold.floor
            ));
        }
        let display = hold.display;
        self.holds.insert(session.to_string(), hold);
        self.problems.clear();
        self.apply(now);
        if let Some(problem) = self.problems.first() {
            let problem = problem.clone();
            self.holds.remove(session);
            self.apply(now);
            return Err(problem);
        }
        if display {
            self.power.wake_display();
        }
        Ok(())
    }

    /// Releases one session's hold, or every hold. Returns whether any ended.
    pub fn release(&mut self, session: Option<&str>, now: Instant) -> bool {
        let before = self.holds.len();
        match session {
            Some(session) => {
                self.holds.remove(session);
            }
            None => self.holds.clear(),
        }
        self.problems.clear();
        self.apply(now);
        self.holds.len() != before
    }

    /// A session went away. Holds without their own end go with it.
    pub fn abandon(&mut self, session: &str, now: Instant) {
        let open_ended = self
            .holds
            .get(session)
            .is_some_and(|h| h.until.is_none() && h.pid.is_none());
        if open_ended {
            self.release(Some(session), now);
        }
    }

    /// Ends expired holds and follows changes in power source and plan. Call
    /// every few seconds.
    pub fn tick(&mut self, now: Instant) {
        if self.holds.is_empty() && self.applied == (false, false) {
            return;
        }
        self.problems.clear();
        self.apply(now);
    }

    pub fn active(&self) -> bool {
        !self.holds.is_empty()
    }

    fn apply(&mut self, now: Instant) {
        let power = self.power.as_mut();
        self.holds.retain(|_, h| {
            h.until.is_none_or(|until| now < until)
                && h.pid.is_none_or(|pid| power.process_running(pid))
        });
        let status = power.status();
        let live: Vec<&Hold> = self.holds.values().filter(|h| !h.low(&status)).collect();
        let system = !live.is_empty();
        let display = live.iter().any(|h| h.display);
        let lid = status.has_lid && live.iter().any(|h| h.lid);
        let sleep = status.has_battery
            && status.modern_standby
            && live.iter().any(|h| h.settings && (!h.display || h.lid));

        if (system, display) != self.applied {
            match power.hold(system, display) {
                Ok(()) => self.applied = (system, display),
                Err(e) => self.problems.push(format!("cannot keep awake: {e}")),
            }
        }
        let mut keep = Vec::new();
        if lid {
            keep.push(Setting::LidAction);
        }
        if sleep {
            keep.push(Setting::SleepTimeout);
        }
        self.problems
            .extend(self.journal.restore(self.power.as_mut(), &keep));
        if keep.is_empty() {
            return;
        }
        let plan = match self.power.plan() {
            Ok(plan) => plan,
            Err(e) => {
                self.problems
                    .push(format!("cannot read the power plan: {e}"));
                return;
            }
        };
        for setting in keep {
            let result =
                self.journal
                    .apply(self.power.as_mut(), &plan, setting, |v| match setting {
                        Setting::LidAction => Values { ac: 0, dc: 0 },
                        Setting::SleepTimeout => Values { ac: v.ac, dc: 0 },
                    });
            if let Err(e) = result {
                self.problems
                    .push(format!("cannot change power settings: {e}"));
            }
        }
    }

    /// For `awake` and `status` replies.
    pub fn describe(&mut self, now: Instant) -> String {
        let status = self.power.status();
        let mut lines = Vec::new();
        if self.holds.is_empty() {
            lines.push("awake: off".to_string());
        } else {
            let (system, display) = self.applied;
            lines.push(match (system, display) {
                (true, true) => "awake: on, screen stays on".to_string(),
                (true, false) => "awake: on".to_string(),
                _ => "awake: paused (battery low)".to_string(),
            });
            for (session, hold) in &self.holds {
                let mut parts = Vec::new();
                if hold.display {
                    parts.push("screen on".into());
                }
                if hold.lid {
                    parts.push("lid may be closed".into());
                }
                match hold.until {
                    Some(until) => {
                        let left = until.saturating_duration_since(now).as_secs().div_ceil(60);
                        parts.push(format!("{left} min left"));
                    }
                    None => parts.push("until released".to_string()),
                }
                if let Some(pid) = hold.pid {
                    parts.push(format!("until process {pid} exits"));
                }
                if status.has_battery && hold.floor > 0 {
                    parts.push(format!("stops at {}% battery", hold.floor));
                }
                lines.push(format!("- {session}: {}", parts.join(", ")));
            }
            let unprotected = self.holds.values().any(|h| !h.settings && !h.display);
            if status.has_battery && status.modern_standby && unprotected {
                lines.push(
                    "note: on battery Windows may still sleep; use display or allow power settings"
                        .into(),
                );
            }
        }
        if status.has_battery {
            let source = if status.on_battery {
                "battery"
            } else {
                "mains"
            };
            match status.percent {
                Some(p) => lines.push(format!("power: {source}, battery {p}%")),
                None => lines.push(format!("power: {source}")),
            }
        }
        lines.extend(self.problems.iter().map(|p| format!("problem: {p}")));
        lines.join("\n")
    }

    /// Releases everything. The daemon calls this on the way out.
    pub fn shutdown(&mut self) {
        self.release(None, Instant::now());
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        if !self.holds.is_empty() {
            self.shutdown();
        }
    }
}
