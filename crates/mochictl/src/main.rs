//! `mochictl`: every CoMochi call as a command, for agents without MCP and for
//! people. `mochictl mcp` serves MCP clients over the same calls.
//!
//! Exit codes: 0 done, 1 the call failed, 2 wrong usage, 3 no daemon.

mod commands;
mod connect;
mod link;
#[cfg(windows)]
mod run;
#[cfg(windows)]
mod update;

use clap::Parser;
use commands::{Cli, Command, Daemon, Plan};
use comochi_ipc::{connect_or_start, sibling, Client};
use comochi_proto::{method, paths, Content, Response, GUIDE, SKILL};
use serde_json::json;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

const NO_DAEMON: u8 = 3;
const STOP_WAIT: Duration = Duration::from_secs(10);
/// Screenshots kept on disk.
const PICTURES: usize = 20;

/// Prints a line; a closed pipe (`| head`) is not an error.
fn say(text: &str) {
    let _ = writeln!(std::io::stdout(), "{text}");
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => code,
        Err((code, message)) => {
            eprintln!("mochictl: {message}");
            ExitCode::from(code)
        }
    }
}

type Failure = (u8, String);

fn usage(message: impl Into<String>) -> Failure {
    (2, message.into())
}

fn unavailable(message: impl ToString) -> Failure {
    (NO_DAEMON, message.to_string())
}

fn run(cli: Cli) -> Result<ExitCode, Failure> {
    match &cli.command {
        Command::Guide => {
            say(GUIDE);
            return Ok(ExitCode::SUCCESS);
        }
        Command::Skill => {
            say(SKILL);
            return Ok(ExitCode::SUCCESS);
        }
        Command::Connect { agent } => {
            let me = std::env::current_exe().map_err(|e| (1, e.to_string()))?;
            say(&connect::instructions(*agent, &me));
            return Ok(ExitCode::SUCCESS);
        }
        #[cfg(windows)]
        Command::Update { check, quiet } => {
            update::run(*check, *quiet, paths::home())?;
            return Ok(ExitCode::SUCCESS);
        }
        _ => {}
    }
    let home = paths::home().ok_or_else(|| unavailable("no data folder (LOCALAPPDATA)"))?;
    let daemon = sibling("mochid").map_err(unavailable)?;

    if let Command::Mcp { simple, keep } = &cli.command {
        let profile = if *simple {
            comochi_mcp::Profile::Simple
        } else {
            comochi_mcp::Profile::Full
        };
        let session = cli
            .session
            .unwrap_or_else(|| format!("mcp-{}", std::process::id()));
        let mut link = link::Link::new(home, daemon, session, cli.only).keeping(*keep);
        let input = std::io::stdin().lock();
        comochi_mcp::serve(&mut link, profile, input, std::io::stdout())
            .map_err(|e| (1, e.to_string()))?;
        return Ok(ExitCode::SUCCESS);
    }
    #[cfg(windows)]
    if let Command::Run {
        task,
        window,
        url,
        model,
        turns,
        remote,
    } = &cli.command
    {
        let session = cli
            .session
            .unwrap_or_else(|| format!("run-{}", std::process::id()));
        let mut link = link::Link::new(home, daemon, session, cli.only);
        let mut server =
            run::Server::find(url.as_deref(), model.as_deref(), *remote).map_err(|e| (1, e))?;
        // Apart from the answer, so another program can read that alone.
        let progress = |line: &str| eprintln!("{line}");
        progress(&format!("using {}", server.describe()));
        let answer = run::carry_out(
            &task.join(" "),
            window.as_deref(),
            *turns,
            &mut |body| server.chat(body),
            &mut |name, params| comochi_mcp::Daemon::call(&mut link, name, params),
            &mut |line| progress(line),
        )
        .map_err(|e| (1, e))?;
        say(&answer);
        return Ok(ExitCode::SUCCESS);
    }
    let session = cli.session.unwrap_or_else(|| "cli".into());

    if let Command::Daemon { action } = &cli.command {
        return daemon_command(*action, &home, &daemon, &session);
    }
    let out = match &cli.command {
        Command::Look { out, .. } => out.clone(),
        _ => None,
    };
    let Plan { method, params } = cli.command.plan().map_err(usage)?;

    let mut client = connect_or_start(&home, &daemon, &session).map_err(unavailable)?;
    if !cli.only.is_empty() {
        let hello = client
            .call(method::HELLO, json!({ "only": cli.only }))
            .map_err(unavailable)?;
        if !hello.ok {
            return Err((1, hello.joined_text()));
        }
    }
    let response = client.call(method, params).map_err(unavailable)?;
    report(&response, cli.json, &home, out.as_deref())?;
    Ok(if response.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    })
}

fn daemon_command(
    action: Daemon,
    home: &Path,
    daemon: &Path,
    session: &str,
) -> Result<ExitCode, Failure> {
    let running = || -> Option<Client> {
        let name = comochi_ipc::pipe_name(home).ok()?;
        Client::connect(&name, session, Duration::ZERO).ok()
    };
    // Whether a call worked, and what it said.
    let answer = |client: &mut Client, method: &str| -> Result<String, Failure> {
        let response = client.call(method, json!({})).map_err(unavailable)?;
        if response.ok {
            Ok(response.joined_text())
        } else {
            Err((1, response.joined_text()))
        }
    };
    match action {
        Daemon::Start => {
            let mut client = connect_or_start(home, daemon, session).map_err(unavailable)?;
            answer(&mut client, method::PING)?;
            say("the daemon is running");
        }
        Daemon::Stop => match running() {
            Some(mut client) => {
                let reply = answer(&mut client, method::SHUTDOWN)?;
                drop(client);
                // Only report it once nothing answers any more.
                let start = Instant::now();
                while running().is_some() {
                    if start.elapsed() > STOP_WAIT {
                        return Err((1, "the daemon is still running".into()));
                    }
                    std::thread::sleep(Duration::from_millis(30));
                }
                say(&reply);
            }
            None => say("the daemon is not running"),
        },
        Daemon::Status => match running() {
            Some(mut client) => say(&answer(&mut client, method::STATUS)?),
            None => say("the daemon is not running"),
        },
    }
    Ok(ExitCode::SUCCESS)
}
/// Prints a reply. Pictures are written to a file, and its path printed.
fn report(
    response: &Response,
    as_json: bool,
    home: &Path,
    out: Option<&Path>,
) -> Result<(), Failure> {
    if as_json {
        say(&serde_json::to_string(response).map_err(|e| (1, e.to_string()))?);
        return Ok(());
    }
    for content in &response.content {
        match content {
            Content::Text { text } => say(text),
            Content::Image { data, .. } => {
                let path = save_picture(data, home, out).map_err(|e| (1, e))?;
                say(&format!("picture: {}", path.display()));
            }
        }
    }
    Ok(())
}

fn save_picture(data: &str, home: &Path, out: Option<&Path>) -> Result<PathBuf, String> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|e| e.to_string())?;
    let path = match out {
        Some(path) => path.to_path_buf(),
        None => {
            let folder = home.join("pictures");
            std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
            let time = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            prune(&folder);
            folder.join(format!("look-{time}.jpg"))
        }
    };
    std::fs::write(&path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(path)
}

/// Screenshots can show private things, so only a few recent ones are kept.
fn prune(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let mut pictures: Vec<PathBuf> = entries
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("look-") && n.ends_with(".jpg"))
        })
        .collect();
    pictures.sort();
    for old in pictures.iter().rev().skip(PICTURES - 1) {
        let _ = std::fs::remove_file(old);
    }
}
