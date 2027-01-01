//! Connections come in on their own threads; one thread, which owns the engine
//! and everything COM, carries their calls out in order.
//!
//! The same loop serves the main daemon and the worker inside a separate
//! desktop; [`Role`] says which.

use crate::desktop::Desktop;
use comochi_core::access::Command;
use comochi_core::approval::{Prompt, ANSWER_WAIT};
use comochi_core::platform::WindowId;
use comochi_core::separate::SeparateDesktop;
use comochi_core::{Backends, Engine, Setup};
use comochi_ipc::{Connection, Listener};
use comochi_proto::{method, paths, Pulse, Request, Response};
use comochi_win::access::{Access, Wish};
use comochi_win::{dialog, process, toast, WindowsPlatform, WindowsPower, WindowsPresenter};
use std::collections::HashSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_secs(1);
const GUIDE_TICK: Duration = Duration::from_millis(100);
const WAIT_TICK: Duration = Duration::from_millis(25);
/// With no client and nothing held, the daemon leaves after this long.
const IDLE_EXIT: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Copy, PartialEq)]
pub enum Role {
    Main,
    /// Inside the separate desktop, serving the main daemon only.
    Worker,
}

enum Job {
    Call {
        request: Request,
        /// The caller's process and those above it.
        host: Vec<u32>,
        reply: Sender<Response>,
    },
    /// The person's own tools ask, from inside this process.
    Wish {
        params: serde_json::Value,
        window: WindowId,
        reply: Sender<Response>,
    },
    /// A connection closed; these are the sessions it spoke for.
    Closed { sessions: Vec<String> },
}

/// An agent counts as at work this long after its last call.
const STILL_WORKING: Duration = Duration::from_millis(2500);
/// The longest a `pulse` waits for something to change.
const PULSE_WAIT: Duration = Duration::from_secs(5);

/// What is going on, for anyone to look at without waiting for the engine.
#[derive(Clone, Default)]
struct Signs {
    pulse: Arc<Mutex<Pulse>>,
    worked: Arc<Mutex<Option<Instant>>>,
}

impl Signs {
    fn note(&self, change: impl FnOnce(&mut Pulse)) {
        change(&mut self.pulse.lock().unwrap_or_else(PoisonError::into_inner));
    }

    /// An agent's call begins (`working`) or ends.
    fn work(&self, working: bool) {
        let mut worked = self.worked.lock().unwrap_or_else(PoisonError::into_inner);
        *worked = Some(Instant::now());
        self.note(|p| p.working = working);
    }

    fn read(&self) -> Pulse {
        let worked = *self.worked.lock().unwrap_or_else(PoisonError::into_inner);
        let mut pulse = self
            .pulse
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        pulse.working |= worked.is_some_and(|t| t.elapsed() < STILL_WORKING);
        pulse
    }
}

/// The processes that are the caller. The desktop shell starts nearly
/// everything, so it does not count.
fn host_of(pid: u32) -> Vec<u32> {
    process::ancestry(pid)
        .into_iter()
        .filter(|&p| process::exe_name(p).as_deref() != Some("explorer.exe"))
        .collect()
}

/// Set to anything, the person's tools play, speak, draw and take nothing, and
/// replies say what would have been said. For tests.
const SILENT: &str = "COMOCHI_ACCESS_SILENT";

/// Runs what the person asked for through the engine, as theirs.
fn wish(jobs: Sender<Job>) -> Wish {
    Arc::new(move |params, window| {
        let (reply, answer) = mpsc::channel();
        let job = Job::Wish {
            params,
            window: window as _,
            reply,
        };
        if jobs.send(job).is_err() {
            return "CoMochi is stopping.".into();
        }
        let said = answer
            .recv()
            .map(|r| r.joined_text())
            .unwrap_or_else(|_| "CoMochi is stopping.".into());
        // The advice after a problem is about calls, which are not for ears.
        let said: Vec<&str> = said
            .lines()
            .map(|l| l.split(" Next: ").next().unwrap_or(l))
            .filter(|l| !l.starts_with("Next:"))
            .collect();
        said.join(". ")
    })
}

/// The person's tools answer from here, on the connection's own thread, so an
/// agent's long call never holds them up.
fn access(tools: &Access, request: &Request) -> Response {
    let text = |name: &str| request.params[name].as_str().map(str::to_string);
    let window = text("window");
    let answer = if let Some(name) = text("run") {
        Command::named(&name)
            .ok_or_else(|| format!("no command {name}; see: mochictl access"))
            .and_then(|command| tools.run(command, window))
    } else if let Some(file) = text("save") {
        tools.save(file.into(), window)
    } else if let Some(question) = text("chat") {
        tools.chat(&question)
    } else if let Some(what) = text("recent") {
        match Command::named(&what) {
            Some(what @ (Command::Changed | Command::Resume)) => tools.recent(what),
            _ => Err("changed or resume".into()),
        }
    } else if let Some(name) = text("set") {
        tools.set(&name, &text("to").unwrap_or_default())
    } else {
        tools.status()
    };
    match answer {
        Ok(said) => Response::ok(request.id, said),
        Err(problem) => Response::error(request.id, problem),
    }
}

fn converse(mut connection: Connection, jobs: &Sender<Job>, tools: Option<&Access>, signs: &Signs) {
    let host = host_of(connection.client_pid());
    let mut sessions = HashSet::new();
    let mut last_pulse = None;
    loop {
        let request = match connection.receive() {
            Ok(Some(request)) => request,
            Ok(None) => break,
            Err(e) => {
                eprintln!("mochid: bad message: {e}");
                break;
            }
        };
        if request.method == method::PULSE {
            // With `wait` the answer comes when something has changed since this
            // connection's last one, or after a while.
            let until = Instant::now() + PULSE_WAIT;
            let mut pulse = signs.read();
            if request.params["wait"] == true {
                while last_pulse.as_ref() == Some(&pulse) && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(150));
                    pulse = signs.read();
                }
            }
            let response = match serde_json::to_string(&pulse) {
                Ok(pulse) => Response::ok(request.id, pulse),
                Err(e) => Response::error(request.id, e.to_string()),
            };
            last_pulse = Some(pulse);
            if connection.send(&response).is_err() {
                break;
            }
            continue;
        }
        if request.method == method::ACCESS {
            let response = match tools {
                Some(tools) => access(tools, &request),
                None => Response::error(request.id, "not on this desktop"),
            };
            if connection.send(&response).is_err() {
                break;
            }
            continue;
        }
        sessions.insert(request.session.clone());
        let id = request.id;
        let (reply, answer) = mpsc::channel();
        let job = Job::Call {
            request,
            host: host.clone(),
            reply,
        };
        if jobs.send(job).is_err() {
            break;
        }
        let response = answer
            .recv()
            .unwrap_or_else(|_| Response::error(id, "the daemon is stopping"));
        if connection.send(&response).is_err() {
            break;
        }
    }
    let _ = jobs.send(Job::Closed {
        sessions: sessions.into_iter().collect(),
    });
}

fn listen(
    mut listener: Listener,
    jobs: Sender<Job>,
    open: Arc<AtomicUsize>,
    tools: Option<Arc<Access>>,
    signs: Signs,
) {
    loop {
        match listener.accept() {
            Ok(connection) => {
                let (jobs, open, tools) = (jobs.clone(), Arc::clone(&open), tools.clone());
                let signs = signs.clone();
                open.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    converse(connection, &jobs, tools.as_deref(), &signs);
                    open.fetch_sub(1, Ordering::SeqCst);
                });
            }
            Err(e) => {
                eprintln!("mochid: accepting a client: {e}");
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

/// Starts the process that restores power settings if this one dies.
fn watch_power(home: &Path, watching: &mut bool) {
    if *watching || !home.join(paths::POWER_JOURNAL_FILE).exists() {
        return;
    }
    let pid = std::process::id().to_string();
    let started = std::env::current_exe()
        .and_then(|me| comochi_ipc::start_detached(&me, &["--restore-after", &pid]));
    match started {
        Ok(_) => *watching = true,
        Err(e) => eprintln!("mochid: no power watcher: {e}"),
    }
}

pub fn serve(home: PathBuf, role: Role) -> Result<(), String> {
    let main_pipe = comochi_ipc::pipe_name(&home).map_err(|e| e.to_string())?;
    let pipe = match role {
        Role::Main => main_pipe.clone(),
        Role::Worker => comochi_ipc::worker_pipe(&main_pipe),
    };
    // Listening first also makes sure there is only one daemon.
    let listener =
        Listener::bind(&pipe).map_err(|e| format!("already running, or the pipe is taken: {e}"))?;
    comochi_win::init().map_err(|e| e.message())?;
    let signs = Signs::default();
    let prompt: Prompt = {
        let signs = signs.clone();
        let open = AtomicUsize::new(0);
        Arc::new(move |question| {
            open.fetch_add(1, Ordering::SeqCst);
            signs.note(|p| p.asking = true);
            let answer = dialog::ask(question);
            let last = open.fetch_sub(1, Ordering::SeqCst) == 1;
            signs.note(|p| p.asking = !last);
            answer
        })
    };
    let separate: Option<Box<dyn SeparateDesktop>> = match role {
        Role::Main => Some(Box::new(Desktop::new(home.clone(), main_pipe))),
        Role::Worker => None,
    };
    let mut engine = Engine::new(
        Backends {
            platform: Box::new(WindowsPlatform::new().map_err(|e| e.message())?),
            power: Box::new(WindowsPower::new()),
            separate,
            prompt,
            presenter: Box::new(WindowsPresenter::new(&home)),
        },
        Setup {
            home: home.clone(),
            worker: role == Role::Worker,
            answer_wait: ANSWER_WAIT,
        },
    );

    let (send, jobs): (Sender<Job>, Receiver<Job>) = mpsc::channel();
    let open = Arc::new(AtomicUsize::new(0));
    // The person is at the main desktop, not at an agent's separate one.
    let tools = (role == Role::Main).then(|| {
        // Replies then hold what a window says, so never in everyday use.
        let silent = std::env::var_os(SILENT).is_some() && toast::identity(&home).is_temporary();
        Arc::new(Access::start(
            &home,
            silent,
            wish(send.clone()),
            Arc::clone(&signs.pulse),
            engine.ledger(),
        ))
    });
    {
        let (open, tools, signs) = (Arc::clone(&open), tools.clone(), signs.clone());
        std::thread::spawn(move || listen(listener, send, open, tools, signs));
    }

    // Callers waiting for a window to change. They hold up nobody else.
    let mut waiting: Vec<(Box<comochi_core::engine::Waiting>, Sender<Response>)> = Vec::new();
    let mut last_use = Instant::now();
    let mut last_tick = Instant::now();
    // A worker never touches the machine's power settings.
    let mut watching = role == Role::Worker;
    loop {
        // A guide on screen is watched closely; everything else once a second.
        let wake = if !waiting.is_empty() {
            WAIT_TICK
        } else if engine.guide_running() {
            GUIDE_TICK
        } else {
            TICK
        };
        match jobs.recv_timeout(wake) {
            Ok(Job::Call {
                request,
                host,
                reply,
            }) => {
                last_use = Instant::now();
                if request.method == method::SHUTDOWN {
                    engine.shutdown();
                    let _ = reply.send(Response::ok(request.id, "stopped"));
                    // Give the answer time to leave before the process does.
                    std::thread::sleep(Duration::from_millis(150));
                    return Ok(());
                }
                let agents = method::AGENT.contains(&request.method.as_str())
                    || method::SIMPLE.contains(&request.method.as_str());
                // The tray's own calls, such as setting the mode, are the
                // person's.
                let agents = agents && !["tray", "buddy"].contains(&request.session.as_str());
                if agents {
                    signs.work(true);
                }
                let response = catch_unwind(AssertUnwindSafe(|| {
                    // The worker's only client is the main daemon, which is in
                    // another desktop: nothing of the agent's is here.
                    if role == Role::Main {
                        engine.introduce(&request.session, host);
                    }
                    match engine.begin_wait(&request) {
                        Some(Ok(wait)) => Err(Box::new(wait)),
                        Some(Err(response)) => Ok(response),
                        None => Ok(engine.handle(&request)),
                    }
                }))
                .unwrap_or_else(|_| {
                    Ok(Response::error(
                        request.id,
                        "internal error; see the daemon log",
                    ))
                });
                if agents {
                    signs.work(false);
                }
                match response {
                    Ok(response) => {
                        let _ = reply.send(response);
                    }
                    Err(wait) => waiting.push((wait, reply)),
                }
                watch_power(&home, &mut watching);
            }
            Ok(Job::Wish {
                params,
                window,
                reply,
            }) => {
                last_use = Instant::now();
                let _ = reply.send(engine.wish(params, window));
            }
            Ok(Job::Closed { sessions }) => {
                for session in sessions {
                    engine.disconnected(&session);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if engine.guide_running() {
            engine.drive_guide();
        }
        signs.note(|p| {
            p.stopped = engine.is_stopped();
            p.mode = Some(engine.mode());
        });
        waiting.retain_mut(|(wait, reply)| {
            last_use = Instant::now();
            let polled = catch_unwind(AssertUnwindSafe(|| engine.poll_wait(wait)));
            match polled.unwrap_or_else(|_| {
                Some(Response::error(
                    wait.id(),
                    "internal error; see the daemon log",
                ))
            }) {
                Some(response) => {
                    let _ = reply.send(response);
                    false
                }
                None => true,
            }
        });
        if last_tick.elapsed() >= TICK {
            engine.tick();
            last_tick = Instant::now();
            watch_power(&home, &mut watching);
        }
        // The worker lives as long as the daemon that started it.
        if role == Role::Main
            && open.load(Ordering::SeqCst) == 0
            && last_use.elapsed() >= IDLE_EXIT
            && !engine.busy()
            && !tools.as_ref().is_some_and(|t| t.is_on())
        {
            break;
        }
    }
    engine.shutdown();
    Ok(())
}
