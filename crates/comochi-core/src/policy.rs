//! Which apps may be read or driven.
//!
//! Rules come from the person (the approval dialog, `policy.json`, `config.json`)
//! and are checked again on every call.

use crate::approval::{Answer, Approvals, Question};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Deny,
    View,
    Full,
}

impl Tier {
    fn parse(text: &str) -> Option<Tier> {
        match text {
            "deny" => Some(Tier::Deny),
            "view" => Some(Tier::View),
            "full" => Some(Tier::Full),
            _ => None,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Tier::Deny => "deny",
            Tier::View => "view",
            Tier::Full => "full",
        }
    }
}

/// Security prompts, secret stores, agent hosts and CoMochi itself: driving
/// any of these would let an agent approve itself or read secrets. Off limits
/// whatever the settings say.
const NEVER: &[&str] = &[
    "1password.exe",
    "bitwarden.exe",
    "claude.exe",
    "codex.exe",
    "comochi-desktop.exe",
    "consent.exe",
    "credentialuibroker.exe",
    "keepass.exe",
    "keepassxc.exe",
    "lockapp.exe",
    "logonui.exe",
    "mochictl.exe",
    "mochid.exe",
    "sechealthui.exe",
    "securityhealthsystray.exe",
];

/// Shells, terminals and script hosts: allowed unless `config.json` says
/// `"shells": false`.
const SHELLS: &[&str] = &[
    "alacritty.exe",
    "bash.exe",
    "cmd.exe",
    "conhost.exe",
    "cscript.exe",
    "forfiles.exe",
    "mintty.exe",
    "mmc.exe",
    "msiexec.exe",
    "mshta.exe",
    "openconsole.exe",
    "powershell.exe",
    "pwsh.exe",
    "regedit.exe",
    "regsvr32.exe",
    "rundll32.exe",
    "schtasks.exe",
    "wezterm-gui.exe",
    "windowsterminal.exe",
    "wmic.exe",
    "wscript.exe",
    "wsl.exe",
    "wslhost.exe",
    "wt.exe",
];

/// Shell surfaces that can start any program. Driven when `launchers` is on
/// (the default), else view only unless the policy file says `full`.
const VIEW_ONLY_BY_DEFAULT: &[&str] = &[
    "explorer.exe",
    "searchapp.exe",
    "searchhost.exe",
    "shellexperiencehost.exe",
    "startmenuexperiencehost.exe",
    "taskmgr.exe",
];

/// Who is asking, and the limits that apply to them.
pub struct Caller<'a> {
    pub session: &'a str,
    /// The agent's own process tree.
    pub host: &'a [u32],
    /// Every list that is set must contain the app.
    pub only: [Option<&'a [String]>; 2],
    /// Ask before first use of an app; otherwise allow.
    pub ask: bool,
    /// Programs that start other programs (File Explorer and the like) may be
    /// driven without `full` in the policy file.
    pub launchers: bool,
    /// Shells, terminals and script hosts may be used.
    pub shells: bool,
}

/// Grants made while the daemon runs, plus the saved ones in `policy.json`.
pub struct Policy {
    file: PathBuf,
    /// By (session, app).
    grants: HashMap<(String, String), Tier>,
}

impl Policy {
    pub fn new(file: PathBuf) -> Self {
        Policy {
            file,
            grants: HashMap::new(),
        }
    }

    /// A rule that no approval can override.
    pub fn blocked(caller: &Caller<'_>, app: &str, pid: Option<u32>) -> Option<&'static str> {
        let app = normalize(app);
        if pid.is_some_and(|p| caller.host.contains(&p)) {
            return Some("this is the agent's own host");
        }
        if !listed(caller, &app) {
            return Some(NOT_LISTED);
        }
        if NEVER.contains(&app.as_str()) {
            return Some("security prompts, secret stores, agents and CoMochi are off limits");
        }
        if !caller.shells && SHELLS.contains(&app.as_str()) {
            return Some("shells are off in config.json (\"shells\": false)");
        }
        None
    }

    fn read_file(&self) -> Option<Result<Value, ()>> {
        match std::fs::read_to_string(&self.file) {
            Ok(text) => {
                Some(serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| ()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => Some(Err(())),
        }
    }

    fn stored(&self, app: &str) -> Option<Tier> {
        // An unreadable policy must not silently become "allow".
        let Ok(value) = self.read_file()? else {
            return Some(Tier::Deny);
        };
        value["apps"][app]
            .as_str()
            .map(|t| Tier::parse(t).unwrap_or(Tier::Deny))
    }

    /// Saves one entry, keeping the rest of the file. A file that cannot be
    /// understood is left alone for the person to fix.
    fn remember(&self, change: impl FnOnce(&mut Value)) -> Result<(), String> {
        let mut value = match self.read_file() {
            None => json!({}),
            Some(Ok(value)) if value.is_object() => value,
            Some(_) => return Err("policy.json is not valid".into()),
        };
        change(&mut value);
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
        std::fs::write(&self.file, text).map_err(|e| e.to_string())
    }

    /// Allows the call or explains the rule that stops it.
    pub fn check(
        &mut self,
        caller: &Caller<'_>,
        approvals: &mut Approvals,
        app: &str,
        pid: u32,
        need: Tier,
    ) -> Result<(), String> {
        let app = normalize(app);
        if let Some(reason) = Policy::blocked(caller, &app, Some(pid)) {
            return Err(format!("denied: {app}: {reason}"));
        }
        let stored = self.stored(&app);
        let view_only = VIEW_ONLY_BY_DEFAULT.contains(&app.as_str()) && !caller.launchers;
        if need > Tier::View && view_only && stored != Some(Tier::Full) {
            return Err(format!(
                "denied: {app} can start other programs, so it is view only unless \
                 the user gives it `full` in policy.json"
            ));
        }
        let key = (caller.session.to_string(), app.clone());
        let granted = match stored.or_else(|| self.grants.get(&key).copied()) {
            Some(tier) => tier,
            None if !caller.ask => Tier::Full,
            None => {
                let question = Question::App {
                    app: app.clone(),
                    view_only,
                };
                let asked = format!("app\n{}\n{app}", caller.session);
                let Some(answer) = approvals.ask(&asked, question) else {
                    return Err(format!(
                        "waiting: the user has not answered the approval dialog for {app}; \
                         tell them, then try again"
                    ));
                };
                // A dialog answer never lifts the view-only default.
                let most = if view_only { Tier::View } else { Tier::Full };
                let tier = match answer {
                    Answer::Deny => Tier::Deny,
                    Answer::Session => most,
                    Answer::Always => {
                        if let Err(e) = self.remember(|v| v["apps"][&app] = json!(most.name())) {
                            eprintln!("comochi: could not save approval: {e}");
                        }
                        most
                    }
                };
                self.grants.insert(key, tier);
                tier
            }
        };
        if granted >= need {
            Ok(())
        } else if granted == Tier::View {
            Err(format!("denied: {app} is view only"))
        } else {
            Err(format!("denied: the user does not allow {app}"))
        }
    }

    /// True if the person has saved permission to change power settings.
    pub fn power_allowed(&self) -> bool {
        matches!(self.read_file(), Some(Ok(v)) if v["power"] == "allow")
    }

    pub fn allow_power_always(&self) {
        if let Err(e) = self.remember(|v| v["power"] = json!("allow")) {
            eprintln!("comochi: could not save approval: {e}");
        }
    }

    pub fn forget_session(&mut self, session: &str) {
        self.grants.retain(|(s, _), _| s != session);
    }
}

pub const NOT_LISTED: &str = "not in the allowed list";

fn listed(caller: &Caller<'_>, app: &str) -> bool {
    caller
        .only
        .iter()
        .flatten()
        .all(|list| list.iter().any(|entry| normalize(entry) == app))
}

/// `C:\x\Notepad.EXE`, `notepad` and `notepad.exe` are the same app.
pub fn normalize(app: &str) -> String {
    let name = app
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(app)
        .trim()
        .to_lowercase();
    if name.ends_with(".exe") {
        name
    } else {
        format!("{name}.exe")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    fn answering(answer: Answer) -> (Approvals, Arc<AtomicUsize>) {
        let asked = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&asked);
        let approvals = Approvals::new(
            Arc::new(move |_| {
                count.fetch_add(1, Ordering::SeqCst);
                answer
            }),
            Duration::from_secs(5),
        );
        (approvals, asked)
    }

    fn caller(ask: bool) -> Caller<'static> {
        Caller {
            session: "s",
            host: &[42],
            only: [None, None],
            ask,
            launchers: false,
            shells: false,
        }
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("comochi-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn programs_that_launch_programs_are_view_only_until_the_file_says_full() {
        let dir = folder("launcher");
        let file = dir.join("policy.json");
        let (mut approvals, asked) = answering(Answer::Always);
        for ask in [false, true] {
            let c = caller(ask);
            let mut p = Policy::new(file.clone());
            let mut check = |app: &str, need| p.check(&c, &mut approvals, app, 1, need);
            assert!(check("explorer.exe", Tier::View).is_ok(), "ask={ask}");
            assert!(check("explorer.exe", Tier::Full).is_err(), "ask={ask}");
            assert!(check("Taskmgr.exe", Tier::Full).is_err(), "ask={ask}");
        }
        // "Always allow" in the dialog saved view access only.
        let saved = std::fs::read_to_string(&file).unwrap();
        assert!(saved.contains("view") && !saved.contains("full"), "{saved}");
        std::fs::write(&file, r#"{"apps":{"explorer.exe":"full"}}"#).unwrap();
        let before = asked.load(Ordering::SeqCst);
        let mut p = Policy::new(file.clone());
        assert!(p
            .check(&caller(true), &mut approvals, "explorer.exe", 1, Tier::Full)
            .is_ok());
        assert_eq!(asked.load(Ordering::SeqCst), before);

        // On the separate desktop launchers are driven too, unless the file
        // says otherwise; shells stay off limits.
        std::fs::write(&file, r#"{"apps":{"taskmgr.exe":"view"}}"#).unwrap();
        let mut p = Policy::new(file);
        let open = Caller {
            launchers: true,
            ..caller(false)
        };
        assert!(p
            .check(&open, &mut approvals, "explorer.exe", 1, Tier::Full)
            .is_ok());
        assert!(p
            .check(&open, &mut approvals, "taskmgr.exe", 1, Tier::Full)
            .is_err());
        assert!(p
            .check(&open, &mut approvals, "cmd.exe", 1, Tier::View)
            .is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn shells_follow_the_setting_and_the_never_list_holds_regardless() {
        let dir = folder("shells");
        let mut p = Policy::new(dir.join("policy.json"));
        let (mut approvals, asked) = answering(Answer::Session);
        let strict = caller(false);
        for app in ["cmd.exe", r"C:\x\PowerShell.EXE", "wt"] {
            assert!(
                p.check(&strict, &mut approvals, app, 1, Tier::View)
                    .is_err(),
                "{app}"
            );
        }
        let open = Caller {
            shells: true,
            launchers: true,
            ..caller(false)
        };
        for app in ["cmd.exe", r"C:\x\PowerShell.EXE", "wt", "notepad.exe"] {
            assert!(
                p.check(&open, &mut approvals, app, 1, Tier::Full).is_ok(),
                "{app}"
            );
        }
        for app in [
            "mochictl",
            "mochid.exe",
            "consent.exe",
            "keepassxc.exe",
            "claude.exe",
        ] {
            assert!(
                p.check(&open, &mut approvals, app, 1, Tier::View).is_err(),
                "{app}"
            );
        }
        assert_eq!(asked.load(Ordering::SeqCst), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn host_processes_and_every_only_list_win_over_approval() {
        let dir = folder("only");
        let mut p = Policy::new(dir.join("policy.json"));
        let (mut approvals, _) = answering(Answer::Session);
        let wide = ["a".to_string(), "b".to_string()];
        let narrow = ["a.exe".to_string()];
        let c = Caller {
            only: [Some(&wide), Some(&narrow)],
            ..caller(false)
        };
        let mut check = |app: &str, pid| p.check(&c, &mut approvals, app, pid, Tier::Full);
        assert!(check("a.exe", 42).is_err());
        assert!(check("b.exe", 1).is_err());
        assert!(check("a.exe", 1).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_answer_is_remembered_per_session_without_asking_twice() {
        let dir = folder("sessions");
        let mut p = Policy::new(dir.join("policy.json"));
        let (mut approvals, asked) = answering(Answer::Session);
        let first = caller(true);
        let second = Caller {
            session: "other",
            ..caller(true)
        };
        for _ in 0..3 {
            assert!(p
                .check(&first, &mut approvals, "x.exe", 1, Tier::Full)
                .is_ok());
        }
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        assert!(p
            .check(&second, &mut approvals, "x.exe", 1, Tier::Full)
            .is_ok());
        assert_eq!(asked.load(Ordering::SeqCst), 2);
        p.forget_session("s");
        assert!(p
            .check(&first, &mut approvals, "x.exe", 1, Tier::Full)
            .is_ok());
        assert_eq!(asked.load(Ordering::SeqCst), 3);
        assert!(!dir.join("policy.json").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unanswered_question_is_waited_on_not_repeated() {
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let gate = std::sync::Mutex::new(gate);
        let asked = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&asked);
        let mut approvals = Approvals::new(
            Arc::new(move |_| {
                count.fetch_add(1, Ordering::SeqCst);
                let _ = gate.lock().unwrap().recv();
                Answer::Deny
            }),
            Duration::from_millis(30),
        );
        let dir = folder("pending");
        let mut p = Policy::new(dir.join("policy.json"));
        for _ in 0..2 {
            let error = p
                .check(&caller(true), &mut approvals, "x.exe", 1, Tier::View)
                .unwrap_err();
            assert!(error.starts_with("waiting:"), "{error}");
        }
        assert!(approvals.waiting());
        release.send(()).unwrap();
        let start = std::time::Instant::now();
        loop {
            let error = p
                .check(&caller(true), &mut approvals, "x.exe", 1, Tier::View)
                .unwrap_err();
            if error.starts_with("denied:") {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(5), "{error}");
        }
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stored_rules_apply_and_a_broken_file_denies_and_is_not_overwritten() {
        let dir = folder("stored");
        let file = dir.join("policy.json");
        std::fs::write(&file, r#"{"apps":{"v.exe":"view","t.exe":"typo"}}"#).unwrap();
        let mut p = Policy::new(file.clone());
        let (mut approvals, _) = answering(Answer::Always);
        let c = caller(false);
        assert!(p.check(&c, &mut approvals, "v.exe", 1, Tier::View).is_ok());
        assert!(p.check(&c, &mut approvals, "v.exe", 1, Tier::Full).is_err());
        assert!(p.check(&c, &mut approvals, "t.exe", 1, Tier::View).is_err());
        assert!(!p.power_allowed());
        p.allow_power_always();
        assert!(p.power_allowed());
        assert!(p.check(&c, &mut approvals, "v.exe", 1, Tier::View).is_ok());
        std::fs::write(&file, "{not json").unwrap();
        assert!(p
            .check(&c, &mut approvals, "other.exe", 1, Tier::View)
            .is_err());
        p.allow_power_always();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{not json");
        let _ = std::fs::remove_dir_all(dir);
    }
}
