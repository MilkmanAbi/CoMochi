//! Connecting an AI app with one click. Each app's own command makes the change;
//! its settings files are only read, to show what is connected.

use comochi_win::access::on_path;
use serde_json::{json, Value};
use std::fmt::Write as _;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const NO_WINDOW: u32 = 0x0800_0000;
/// These commands take about a second.
const PATIENCE: Duration = Duration::from_secs(40);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum App {
    Claude,
    Codex,
    Code,
}

const APPS: [(App, &str, &str); 3] = [
    (App::Claude, "claude", "Claude Code"),
    (App::Codex, "codex", "Codex"),
    (App::Code, "code", "VS Code (Copilot)"),
];

/// Where the apps keep their settings.
struct Places {
    /// Set when it is not the usual one.
    claude: Option<PathBuf>,
    codex: Option<PathBuf>,
    code: Option<PathBuf>,
    user: PathBuf,
}

impl Places {
    fn real() -> Places {
        let folder = |name: &str| std::env::var_os(name).map(PathBuf::from);
        Places {
            claude: folder("CLAUDE_CONFIG_DIR"),
            codex: folder("CODEX_HOME"),
            code: None,
            user: folder("USERPROFILE").unwrap_or_default(),
        }
    }

    /// The program an app starts for `comochi`, if it is connected.
    fn connected(&self, app: App) -> Option<String> {
        let read = |file: PathBuf| std::fs::read_to_string(file).ok();
        let in_json = |file: PathBuf, servers: &str| {
            let all: Value = serde_json::from_str(&read(file)?).ok()?;
            let command = &all.get(servers)?.get("comochi")?["command"];
            Some(command.as_str().unwrap_or_default().to_string())
        };
        match app {
            App::Claude => {
                let folder = self.claude.as_ref().unwrap_or(&self.user);
                in_json(folder.join(".claude.json"), "mcpServers")
            }
            App::Code => {
                let folder = match &self.code {
                    Some(folder) => folder.clone(),
                    None => PathBuf::from(std::env::var_os("APPDATA")?).join("Code"),
                };
                in_json(folder.join(r"User\mcp.json"), "servers")
            }
            App::Codex => {
                let folder = match &self.codex {
                    Some(folder) => folder.clone(),
                    None => self.user.join(".codex"),
                };
                let text = read(folder.join("config.toml"))?;
                let mut lines = text
                    .lines()
                    .map(str::trim)
                    .skip_while(|l| *l != "[mcp_servers.comochi]");
                lines.next()?;
                let command = lines
                    .take_while(|l| !l.starts_with('['))
                    .find_map(|l| l.strip_prefix("command"))
                    .unwrap_or_default();
                let command = command.trim_matches(|c| " ='\"".contains(c));
                Some(command.replace(r"\\", r"\"))
            }
        }
    }

    fn command(&self, app: App) -> Option<Command> {
        let mut command = Command::new(program(app)?);
        if let Some(folder) = &self.claude {
            command.env("CLAUDE_CONFIG_DIR", folder);
        }
        if let Some(folder) = &self.codex {
            command.env("CODEX_HOME", folder);
        }
        if let (App::Code, Some(folder)) = (app, &self.code) {
            command.arg("--user-data-dir").arg(folder);
        }
        command
            // Left over when an agent of the same kind started CoMochi.
            .env_remove("CLAUDECODE")
            .current_dir(&self.user);
        Some(command)
    }

    fn set(&self, app: App, on: bool, ctl: &Path) -> Result<(), String> {
        let missing = "That app was not found on this PC.";
        let run = |arguments: &[&str]| {
            let mut command = self.command(app).ok_or(missing)?;
            command.args(arguments);
            finish(command)
        };
        let ctl = ctl.to_string_lossy();
        let old = self.connected(app).is_some();
        match app {
            App::Claude | App::Codex => {
                let scope: &[&str] = if app == App::Claude {
                    &["--scope", "user"]
                } else {
                    &[]
                };
                if old {
                    run(&[&["mcp", "remove"], scope, &["comochi"]].concat())?;
                }
                if on {
                    run(&[&["mcp", "add"], scope, &["comochi", "--", &ctl, "mcp"]].concat())?;
                }
            }
            App::Code if on => {
                let server = json!({"name": "comochi", "command": ctl, "args": ["mcp"]});
                let mut command = self.command(app).ok_or(missing)?;
                command.arg("--add-mcp").raw_arg(for_script(&server));
                finish(command)?;
            }
            App::Code => {
                return Err("In VS Code, run \"MCP: List Servers\" to remove it.".into());
            }
        }
        // What counts is what the app will read.
        if self.connected(app).is_some() == on {
            Ok(())
        } else {
            Err("The app's command ran, but nothing changed.".into())
        }
    }
}

/// JSON as one argument for a program behind a `.cmd` file. The usual quoting
/// for such files loses the quotes inside, and characters the command prompt
/// acts on are written the way JSON can spell them.
fn for_script(value: &Value) -> String {
    let mut text = String::from("\"");
    for c in value.to_string().chars() {
        match c {
            '"' => text.push_str("\\\""),
            c if c.is_ascii_alphanumeric() || " {}[]:,.\\_-".contains(c) => text.push(c),
            c => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    let _ = write!(text, "\\u{unit:04x}");
                }
            }
        }
    }
    text.push('"');
    text
}

fn program(app: App) -> Option<PathBuf> {
    match app {
        App::Claude => on_path(&["claude.exe", "claude.cmd"]),
        App::Codex => on_path(&["codex.exe", "codex.cmd"]),
        App::Code => on_path(&["code.cmd"]).or_else(|| {
            let local = std::env::var_os("LOCALAPPDATA")?;
            let usual = Path::new(&local).join(r"Programs\Microsoft VS Code\bin\code.cmd");
            usual.is_file().then_some(usual)
        }),
    }
}

fn finish(mut command: Command) -> Result<(), String> {
    let mut child = command
        .creation_flags(NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let begun = Instant::now();
    // What these print fits in the pipe.
    while child.try_wait().map_err(|e| e.to_string())?.is_none() {
        if begun.elapsed() > PATIENCE {
            let _ = child.kill();
            return Err("It took too long.".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let done = child.wait_with_output().map_err(|e| e.to_string())?;
    if done.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&done.stderr);
    Err(why.lines().last().unwrap_or("It did not work.").to_string())
}

/// For the page: the apps found here and whether each is connected.
pub fn list(ctl: &Path) -> Value {
    let places = Places::real();
    APPS.iter()
        .filter(|(app, ..)| program(*app).is_some())
        .map(|(app, id, name)| {
            let command = places.connected(*app);
            let skill = *app == App::Claude
                && places
                    .claude
                    .clone()
                    .unwrap_or_else(|| places.user.join(".claude"))
                    .join(r"skills\comochi\SKILL.md")
                    .is_file();
            json!({
                "id": id,
                "name": name,
                "on": command.is_some(),
                // Connected to a CoMochi somewhere else.
                "elsewhere": command.filter(|c| !Path::new(c).as_os_str().eq_ignore_ascii_case(ctl)),
                "skill": skill,
                "removable": *app != App::Code,
            })
        })
        .collect()
}

pub fn set(id: &str, on: bool, ctl: &Path) -> Result<(), String> {
    let app = APPS
        .iter()
        .find(|(_, i, _)| *i == id)
        .ok_or("no such app")?;
    Places::real().set(app.0, on, ctl)
}

/// What to paste into any other MCP app.
pub fn config(ctl: &Path) -> String {
    let all = json!({"mcpServers": {"comochi": {"command": ctl, "args": ["mcp"]}}});
    serde_json::to_string_pretty(&all).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> Places {
        let user = std::env::temp_dir().join(format!("comochi-{name}-{}", std::process::id()));
        for folder in ["claude", "codex", r"code\User"] {
            std::fs::create_dir_all(user.join(folder)).unwrap();
        }
        Places {
            claude: Some(user.join("claude")),
            codex: Some(user.join("codex")),
            code: Some(user.join("code")),
            user,
        }
    }

    #[test]
    fn what_is_connected_is_read_from_each_apps_settings() {
        let places = scratch("connected");
        for (app, ..) in APPS {
            assert_eq!(places.connected(app), None);
        }
        let write = |name: &str, text: &str| std::fs::write(places.user.join(name), text).unwrap();
        write(
            r"claude\.claude.json",
            r#"{"mcpServers": {"other": {}, "comochi": {"command": "C:\\a b\\mochictl.exe"}}}"#,
        );
        write(
            r"codex\config.toml",
            "[mcp_servers.other]\ncommand = \"x\"\n\n[mcp_servers.comochi]\n\
             command = \"C:\\\\a b\\\\mochictl.exe\"\nargs = [\"mcp\"]\n",
        );
        write(
            r"code\User\mcp.json",
            r#"{"servers": {"comochi": {"command": "C:\\a b\\mochictl.exe"}}}"#,
        );
        for (app, ..) in APPS {
            let found = places.connected(app);
            assert_eq!(found.as_deref(), Some(r"C:\a b\mochictl.exe"), "{app:?}");
        }
        write(r"claude\.claude.json", "{ half");
        assert_eq!(places.connected(App::Claude), None);
        std::fs::remove_dir_all(&places.user).unwrap();
    }

    /// With the apps installed here, on settings made for the test.
    #[test]
    #[ignore = "needs Claude Code, Codex or VS Code"]
    fn the_real_apps_connect_and_let_go() {
        let places = scratch("connect-real");
        let ctl = Path::new(r"C:\some folder\it's 100% (é) & here^\mochictl.exe");
        for (app, _, name) in APPS {
            if program(app).is_none() {
                eprintln!("{name}: not here");
                continue;
            }
            // Twice: an old connection is replaced.
            places
                .set(app, true, Path::new(r"C:\old\mochictl.exe"))
                .unwrap();
            places.set(app, true, ctl).unwrap();
            assert_eq!(places.connected(app).as_deref(), ctl.to_str(), "{name}");
            if app != App::Code {
                places.set(app, false, ctl).unwrap();
                assert_eq!(places.connected(app), None, "{name}");
            }
            eprintln!("{name}: works");
        }
        let _ = std::fs::remove_dir_all(&places.user);
    }
}
