//! The command line, and how each command becomes an API call.

use crate::connect::Agent;
use clap::{Parser, Subcommand, ValueEnum};
use comochi_proto::method;
use serde_json::{json, Map, Value};
use std::io::Read as _;
use std::path::PathBuf;

/// Seconds an `act` batch may run from the command line, which, unlike agent
/// clients, has no tool timeout of its own to stay inside.
const CLI_LIMIT: u64 = 300;

#[derive(Parser)]
#[command(
    name = "mochictl",
    version,
    about = "Drive desktop apps through CoMochi",
    after_help = "Agents: run `mochictl guide` first. Typical use:\n  \
                  mochictl apps\n  mochictl state 1\n  \
                  mochictl act 1 \"set 2 'hello'\" \"click 3\""
)]
pub struct Cli {
    /// Element refs and versions are remembered per session [default: cli]
    #[arg(long, global = true, env = "COMOCHI_SESSION")]
    pub session: Option<String>,
    /// Limit this session to these apps, for example notepad,mspaint
    #[arg(long, global = true, value_delimiter = ',')]
    pub only: Vec<String>,
    /// Print the reply as JSON
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Daemon {
    Start,
    Stop,
    Status,
}

#[derive(Subcommand)]
pub enum Command {
    /// List open windows, or start a program
    Apps {
        /// Only windows whose title or program contains this
        #[arg(long)]
        q: Option<String>,
        /// Start this program
        #[arg(long)]
        open: Option<String>,
        /// An argument for the program started with --open (repeat for more):
        /// browser flags such as --inprivate, web addresses, documents
        #[arg(long = "arg", value_name = "ARG", allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Start a program, with arguments after it: open msedge --inprivate https://example.com
    Open {
        program: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
        /// Print what is in the new window too (put it before the program)
        #[arg(long)]
        follow: bool,
    },
    /// Read a window as text
    State {
        /// Window number from `apps`
        w: String,
        /// Only what changed since this version
        #[arg(long)]
        since: Option<String>,
        /// Find elements containing this
        #[arg(long)]
        q: Option<String>,
        /// Only this element and its contents
        #[arg(long)]
        at: Option<u32>,
        /// What Tab reaches, with presses from the focus
        #[arg(long)]
        tabs: bool,
        /// Roughly how many tokens to print
        #[arg(long)]
        budget: Option<u32>,
        /// Answer when something changes (with --q: when that text is there),
        /// or after this many seconds (up to 60)
        #[arg(long)]
        wait: Option<u64>,
    },
    /// Take a picture of a window and print the file's path
    Look {
        w: String,
        /// Crop to this element
        #[arg(long)]
        at: Option<u32>,
        /// s, m or l
        #[arg(long)]
        size: Option<String>,
        /// Label elements with their refs
        #[arg(long)]
        marks: bool,
        /// The text in the picture (read on this computer) instead of the picture
        #[arg(long)]
        text: bool,
        /// Save here
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Run steps such as "click 3" "type 4 'text'" "key ctrl+s"
    Act {
        w: String,
        /// One step per argument
        steps: Vec<String>,
        /// Steps as a JSON array instead; @file reads a file, - reads input
        #[arg(long = "steps", value_name = "JSON")]
        steps_json: Option<String>,
        /// What to print afterwards: delta, state or none
        #[arg(long)]
        obs: Option<String>,
        /// Seconds the batch may run before later steps are left undone
        #[arg(long, default_value_t = CLI_LIMIT)]
        limit: u64,
        /// If a window opens, print what is in it too
        #[arg(long)]
        follow: bool,
    },
    /// Do something in plain words: do "click save", do "type hi into Name"
    Do {
        /// What to do; join several with "then"
        #[arg(required = true, num_args = 1.., allow_hyphen_values = true)]
        words: Vec<String>,
        /// A window or program name [default: the last one used, or in front]
        #[arg(long)]
        window: Option<String>,
    },
    /// The current window as a short numbered list, for use with `do`
    Screen {
        window: Option<String>,
        /// Only what contains this
        #[arg(long)]
        find: Option<String>,
    },
    /// Let a model on this PC do a task: run "open notepad and write a poem"
    Run {
        #[arg(required = true, num_args = 1..)]
        task: Vec<String>,
        /// The window to start in [default: the one in front]
        #[arg(long)]
        window: Option<String>,
        /// Its OpenAI-compatible address [default: Ollama, LM Studio or
        /// llama.cpp, whichever is running]
        #[arg(long)]
        url: Option<String>,
        /// The model's name [default: the first the server lists]
        #[arg(long)]
        model: Option<String>,
        /// Most turns before giving up
        #[arg(long, default_value_t = 25)]
        turns: u32,
        /// Allow an address outside this PC: what is on screen is sent there
        #[arg(long)]
        remote: bool,
    },
    /// Tools for you rather than an agent: hear a window, press things without a
    /// mouse, colour filters. Alone, lists them; `access on` turns the keys on
    ///
    /// access sounds | access read "Paint" | access set filter amber |
    /// access set hints j | access save settings.wav "Settings"
    Access {
        /// on, off, set, save, or one of the tools
        what: Option<String>,
        /// For set: name and value. For save: file and window. Else: a window
        rest: Vec<String>,
    },
    /// Click an element (ref) or a pixel of the last picture (@x,y)
    Click {
        w: String,
        target: String,
        /// left or right
        button: Option<String>,
    },
    /// Type text, into an element or whatever has focus
    Type {
        w: String,
        #[arg(allow_hyphen_values = true)]
        text: String,
        /// The element to type into
        #[arg(long)]
        into: Option<u32>,
    },
    /// Replace an element's value
    Set {
        w: String,
        r: u32,
        #[arg(allow_hyphen_values = true)]
        value: String,
    },
    /// Press a key or shortcut, such as enter or ctrl+s
    Key { w: String, combo: String },
    /// Scroll an element
    Scroll {
        w: String,
        r: u32,
        /// up, down, left or right
        #[arg(default_value = "down")]
        direction: String,
        #[arg(default_value_t = 1)]
        pages: u32,
    },
    /// Show and tell the person things: "arrow 5 'Click here'", "speak 'Hello'"
    Assist {
        /// The window the steps are about
        #[arg(long)]
        w: Option<String>,
        /// One step per argument
        #[arg(required = true)]
        steps: Vec<String>,
    },
    /// Message the person; with no text, list recent notices and replies
    Notify {
        text: Option<String>,
        /// info, progress, done, stuck, attention or ask
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        percent: Option<u8>,
        /// A button for a question (repeat for more)
        #[arg(long = "option")]
        options: Vec<String>,
        /// Get the answer to an earlier question
        #[arg(long)]
        id: Option<u64>,
    },
    /// Walk the person through steps they do themselves:
    /// walk --w 1 "button:Save 'Press Save'" ...; then walk --id 1 --wait 20
    Walk {
        steps: Vec<String>,
        #[arg(long)]
        w: Option<String>,
        #[arg(long)]
        title: Option<String>,
        /// Say each step aloud
        #[arg(long)]
        speak: bool,
        /// Dim everything but the control
        #[arg(long)]
        focus: bool,
        #[arg(long)]
        id: Option<u64>,
        /// Seconds to wait for news (up to 20)
        #[arg(long)]
        wait: Option<u64>,
        #[arg(long)]
        stop: bool,
    },
    /// Show or set how the PC is shared: takeover, handsoff, background, separate
    Mode {
        set: Option<String>,
        /// End the separate desktop
        #[arg(long)]
        close: bool,
    },
    /// Keep the PC awake: `awake on`, `awake off`; alone it shows status
    Awake {
        #[arg(value_parser = ["on", "off"])]
        state: Option<String>,
        /// Stop after this long
        #[arg(long)]
        minutes: Option<u64>,
        /// Keep the screen on too
        #[arg(long)]
        display: bool,
        /// Keep running with the lid closed (asks the person)
        #[arg(long)]
        lid: bool,
        /// Stop below this battery percentage (default 10, 0 never)
        #[arg(long)]
        floor: Option<u8>,
        /// Stop when this process exits
        #[arg(long)]
        pid: Option<u32>,
        /// With off: release every session's hold
        #[arg(long)]
        all: bool,
    },
    /// Mode, keep-awake and separate desktop status
    Status,
    /// Manage the separate desktop
    Desktop {
        #[arg(value_parser = ["status", "enable", "disable", "open", "show", "hide", "close"])]
        command: String,
    },
    /// Start, stop or check the background daemon
    Daemon { action: Daemon },
    /// How an agent should use CoMochi
    Guide,
    /// The agent skill: when to use the command line or MCP, and how; save it
    /// as an agent's skill (for example ~/.claude/skills/comochi/SKILL.md)
    Skill,
    /// Show how to connect an agent
    Connect {
        #[arg(default_value = "other")]
        agent: Agent,
    },
    /// Update CoMochi to the latest release on GitHub
    Update {
        /// Only say whether a newer version exists
        #[arg(long)]
        check: bool,
        /// Hide the installer's progress window too
        #[arg(long)]
        quiet: bool,
    },
    /// Serve the Model Context Protocol over input and output
    Mcp {
        /// Two simple tools instead of nine, for small models
        #[arg(long)]
        simple: bool,
        /// Leave what it drew, and a guide it started, after it ends: for an
        /// assistant that answers and goes. Its next start, under the same
        /// --session, can clear them
        #[arg(long)]
        keep: bool,
    },
}

/// An API call.
pub struct Plan {
    pub method: &'static str,
    pub params: Value,
}

/// An object of the entries that were given.
fn given(entries: Vec<(&str, Option<Value>)>) -> Value {
    let map: Map<String, Value> = entries
        .into_iter()
        .filter_map(|(key, value)| Some((key.to_string(), value?)))
        .collect();
    Value::Object(map)
}

fn on(flag: bool) -> Option<Value> {
    flag.then_some(Value::Bool(true))
}

fn act(w: &str, step: Value) -> Plan {
    Plan {
        method: method::ACT,
        params: json!({ "w": w, "steps": [step] }),
    }
}

/// The `--steps` value: literal JSON, `@file`, or `-` for standard input.
fn json_steps(source: &str) -> Result<Value, String> {
    let text = if source == "-" {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        text
    } else if let Some(file) = source.strip_prefix('@') {
        std::fs::read_to_string(file).map_err(|e| format!("cannot read {file}: {e}"))?
    } else {
        source.to_string()
    };
    let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("--steps is not valid JSON: {e}"))?;
    if value.is_array() {
        Ok(value)
    } else {
        Err("--steps must be a JSON array of steps".into())
    }
}

impl Command {
    /// The call this command stands for.
    pub fn plan(&self) -> Result<Plan, String> {
        let plan = |method, params| Ok(Plan { method, params });
        match self {
            Command::Apps { q, open, args } => plan(
                method::APPS,
                given(vec![
                    ("q", q.clone().map(Value::from)),
                    ("open", open.clone().map(Value::from)),
                    ("args", (!args.is_empty()).then(|| json!(args))),
                ]),
            ),
            Command::Open {
                program,
                args,
                follow,
            } => plan(
                method::APPS,
                given(vec![
                    ("open", Some(json!(program))),
                    ("args", (!args.is_empty()).then(|| json!(args))),
                    ("follow", on(*follow)),
                ]),
            ),
            Command::State {
                w,
                since,
                q,
                at,
                tabs,
                budget,
                wait,
            } => plan(
                method::STATE,
                given(vec![
                    ("w", Some(json!(w))),
                    ("since", since.clone().map(Value::from)),
                    ("q", q.clone().map(Value::from)),
                    ("at", at.map(Value::from)),
                    ("tabs", on(*tabs)),
                    ("budget", budget.map(Value::from)),
                    ("wait", wait.map(Value::from)),
                ]),
            ),
            Command::Look {
                w,
                at,
                size,
                marks,
                text,
                out: _,
            } => plan(
                method::LOOK,
                given(vec![
                    ("w", Some(json!(w))),
                    ("at", at.map(Value::from)),
                    ("size", size.clone().map(Value::from)),
                    ("marks", on(*marks)),
                    ("text", on(*text)),
                ]),
            ),
            Command::Act {
                w,
                steps,
                steps_json,
                obs,
                limit,
                follow,
            } => {
                let steps = match (steps.is_empty(), steps_json) {
                    (false, None) => json!(steps),
                    (true, Some(source)) => json_steps(source)?,
                    (true, None) => return Err("act needs steps, for example \"click 3\"".into()),
                    (false, Some(_)) => return Err("give steps or --steps, not both".into()),
                };
                plan(
                    method::ACT,
                    given(vec![
                        ("w", Some(json!(w))),
                        ("steps", Some(steps)),
                        ("obs", obs.clone().map(Value::from)),
                        ("limit", Some(json!(limit))),
                        ("follow", on(*follow)),
                    ]),
                )
            }
            Command::Do { words, window } => plan(
                method::DO,
                given(vec![
                    ("text", Some(json!(words.join(" ")))),
                    ("window", window.clone().map(Value::from)),
                ]),
            ),
            Command::Screen { window, find } => plan(
                method::SCREEN,
                given(vec![
                    ("window", window.clone().map(Value::from)),
                    ("find", find.clone().map(Value::from)),
                ]),
            ),
            Command::Access { what, rest } => {
                let nth = |i: usize| rest.get(i).cloned().map(Value::from);
                let params = match what.as_deref() {
                    None => json!({}),
                    Some(flag @ ("on" | "off")) => json!({ "set": "on", "to": flag }),
                    Some("set") if rest.len() == 2 => json!({ "set": rest[0], "to": rest[1] }),
                    Some("set") => return Err("set needs a name and a value".into()),
                    Some("save") => {
                        let file = rest.first().ok_or("save needs a file name")?;
                        // The daemon works in another folder.
                        let file = std::path::absolute(file).map_err(|e| e.to_string())?;
                        given(vec![
                            ("save", Some(json!(file.to_string_lossy()))),
                            ("window", nth(1)),
                        ])
                    }
                    Some(tool) => given(vec![("run", Some(json!(tool))), ("window", nth(0))]),
                };
                plan(method::ACCESS, params)
            }
            Command::Click { w, target, button } => {
                let mut step = vec![json!("click"), json!(target)];
                step.extend(button.clone().map(Value::from));
                Ok(act(w, Value::Array(step)))
            }
            Command::Type { w, text, into } => Ok(act(w, json!(["type", into, text]))),
            Command::Set { w, r, value } => Ok(act(w, json!(["set", r, value]))),
            Command::Key { w, combo } => Ok(act(w, json!(["key", combo]))),
            Command::Scroll {
                w,
                r,
                direction,
                pages,
            } => Ok(act(w, json!(["scroll", r, direction, pages]))),
            Command::Assist { w, steps } => plan(
                method::ASSIST,
                given(vec![
                    ("w", w.clone().map(Value::from)),
                    ("steps", Some(json!(steps))),
                ]),
            ),
            Command::Notify {
                text,
                kind,
                percent,
                options,
                id,
            } => plan(
                method::NOTIFY,
                given(vec![
                    ("text", text.clone().map(Value::from)),
                    ("kind", kind.clone().map(Value::from)),
                    ("percent", percent.map(Value::from)),
                    ("options", (!options.is_empty()).then(|| json!(options))),
                    ("id", id.map(Value::from)),
                ]),
            ),
            Command::Walk {
                steps,
                w,
                title,
                speak,
                focus,
                id,
                wait,
                stop,
            } => plan(
                method::GUIDE,
                given(vec![
                    ("w", w.clone().map(Value::from)),
                    ("steps", (!steps.is_empty()).then(|| json!(steps))),
                    ("title", title.clone().map(Value::from)),
                    ("speak", on(*speak)),
                    ("focus", on(*focus)),
                    ("id", id.map(Value::from)),
                    ("wait", wait.map(Value::from)),
                    ("stop", on(*stop)),
                ]),
            ),
            Command::Mode { set, close } => plan(
                method::MODE,
                given(vec![
                    ("set", set.clone().map(Value::from)),
                    ("close", on(*close)),
                ]),
            ),
            Command::Awake {
                state,
                minutes,
                display,
                lid,
                floor,
                pid,
                all,
            } => plan(
                method::AWAKE,
                given(vec![
                    ("on", state.as_deref().map(|s| json!(s == "on"))),
                    ("minutes", minutes.map(Value::from)),
                    ("display", on(*display)),
                    ("lid", on(*lid)),
                    ("floor", floor.map(Value::from)),
                    ("pid", pid.map(Value::from)),
                    ("all", on(*all)),
                ]),
            ),
            Command::Status => plan(method::STATUS, json!({})),
            Command::Desktop { command } => plan(method::DESKTOP, json!({ "command": command })),
            Command::Daemon { .. }
            | Command::Guide
            | Command::Skill
            | Command::Connect { .. }
            | Command::Update { .. }
            | Command::Run { .. }
            | Command::Mcp { .. } => Err("not a daemon call".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn plan(line: &[&str]) -> Plan {
        Cli::try_parse_from(std::iter::once("mochictl").chain(line.iter().copied()))
            .unwrap_or_else(|e| panic!("{e}"))
            .command
            .plan()
            .unwrap()
    }

    #[test]
    fn the_command_definition_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn commands_become_the_same_calls_mcp_makes() {
        let p = plan(&["act", "w1", "click 3", "type 4 'a b'"]);
        assert_eq!(p.method, "act");
        // The command line has no tool timeout, so its batches may run longer.
        assert_eq!(
            p.params,
            json!({"w": "w1", "steps": ["click 3", "type 4 'a b'"], "limit": CLI_LIMIT})
        );
        assert_eq!(
            plan(&["act", "1", "click 3", "--limit", "60"]).params["limit"],
            json!(60)
        );
        assert_eq!(
            plan(&["open", "msedge", "--inprivate", "https://example.com"]).params,
            json!({"open": "msedge", "args": ["--inprivate", "https://example.com"]})
        );
        assert_eq!(
            plan(&["apps", "--open", "msedge", "--arg", "--inprivate"]).params,
            json!({"open": "msedge", "args": ["--inprivate"]})
        );
        assert_eq!(
            plan(&["act", "1", "--steps", r#"[["type",4,"a\nb"]]"#]).params["steps"],
            json!([["type", 4, "a\nb"]])
        );
        assert_eq!(
            plan(&["type", "1", "-5 degrees"]).params["steps"],
            json!([["type", null, "-5 degrees"]])
        );
        assert_eq!(
            plan(&["type", "1", "-x", "--into", "4"]).params["steps"],
            json!([["type", 4, "-x"]])
        );
        assert_eq!(
            plan(&["state", "2", "--since", "abc"]).params,
            json!({"w": "2", "since": "abc"})
        );
        assert_eq!(plan(&["awake"]).params, json!({}));
        assert_eq!(
            plan(&["awake", "off", "--all"]).params,
            json!({"on": false, "all": true})
        );
        assert_eq!(
            plan(&["mode", "background"]).params,
            json!({"set": "background"})
        );
    }

    #[test]
    fn mistakes_are_refused() {
        for bad in [
            &["act", "1"][..],
            &["act", "1", "click 1", "--steps", "[]"],
            &["act", "1", "--steps", "{}"],
        ] {
            let cli = Cli::try_parse_from(std::iter::once("mochictl").chain(bad.iter().copied()));
            assert!(cli.map_or(true, |c| c.command.plan().is_err()), "{bad:?}");
        }
        assert!(Cli::try_parse_from(["mochictl", "awake", "maybe"]).is_err());
    }
}
