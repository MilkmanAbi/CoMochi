//! The separate desktop as the main daemon manages it.
//!
//! It is a Windows child session: a second desktop of the same signed-in user.
//! Opening it takes a few steps, each of which may take a while, so it is a
//! state machine that every call and tick moves along:
//!
//! 1. child sessions enabled (once, with administrator approval);
//! 2. the viewer (`comochi-desktop viewer`) connects to the child session, and
//!    Windows may ask the person to sign in;
//! 3. once its desktop is up, a worker daemon is started inside it;
//! 4. calls are passed to that worker over its own pipe.

use comochi_core::separate::SeparateDesktop;
use comochi_ipc::Client;
use comochi_proto::{method, viewer, Request, Response};
use comochi_win::session;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW};

const SIGN_IN: Duration = Duration::from_secs(600);
/// How long the viewer may take to appear, and the worker to answer.
const VIEWER_START: Duration = Duration::from_secs(20);
const WORKER_START: Duration = Duration::from_secs(40);
/// A worker that never started is started again after this long, this many
/// times in all: the first start can be lost while signing in finishes.
const WORKER_RETRY: Duration = Duration::from_secs(10);
const WORKER_TRIES: u32 = 5;
/// The desktop's shell has been up this long before the worker is started.
const SHELL_SETTLE: Duration = Duration::from_secs(4);
/// A lost viewer is reopened at most this often.
const VIEWER_RETRY: Duration = Duration::from_secs(30);
/// A call waits this long for a desktop that is nearly ready.
const CALL_WAIT: Duration = Duration::from_secs(15);

enum State {
    Closed {
        why: Option<String>,
    },
    /// Waiting for the administrator prompt.
    Enabling {
        result: Receiver<Result<(), String>>,
        then_open: bool,
    },
    Opening {
        since: Instant,
        /// When the worker was last started.
        worker: Option<Instant>,
        /// When the desktop's shell was first seen running.
        shell: Option<Instant>,
        /// Times the worker has been started.
        tries: u32,
    },
    Ready(Client),
}

pub struct Desktop {
    home: PathBuf,
    /// The main daemon's pipe name.
    pipe: String,
    state: State,
    /// What the worker has been told about each session.
    hellos: HashMap<String, Value>,
    viewer_started: Instant,
}

impl Desktop {
    pub fn new(home: PathBuf, pipe: String) -> Self {
        Desktop {
            home,
            pipe,
            state: State::Closed { why: None },
            hellos: HashMap::new(),
            viewer_started: Instant::now(),
        }
    }

    fn viewer_window(&self) -> Option<HWND> {
        let class: Vec<u16> = viewer::window_class(&self.pipe)
            .encode_utf16()
            .chain([0])
            .collect();
        unsafe { FindWindowW(PCWSTR(class.as_ptr()), None) }.ok()
    }

    fn tell_viewer(&self, message: u32) -> bool {
        self.viewer_window().is_some_and(|window| {
            unsafe { PostMessageW(Some(window), message, WPARAM(0), LPARAM(0)) }.is_ok()
        })
    }

    fn start_viewer(&mut self) -> Result<(), String> {
        let program = comochi_ipc::sibling("comochi-desktop").map_err(|e| e.to_string())?;
        // A trailing backslash would swallow the closing quote.
        let home = self.home.to_string_lossy();
        comochi_ipc::start_detached(&program, &["viewer", "--home", home.trim_end_matches('\\')])
            .map_err(|e| format!("cannot start {}: {e}", program.display()))?;
        self.viewer_started = Instant::now();
        Ok(())
    }

    fn closed(&mut self, why: impl Into<String>) {
        let why = why.into();
        eprintln!("mochid: separate desktop: {why}");
        self.state = State::Closed { why: Some(why) };
        self.hellos.clear();
    }

    fn begin_opening(&mut self) {
        // An open viewer is kept; a desktop left running is picked up again.
        if self.viewer_window().is_none() {
            if let Err(e) = self.start_viewer() {
                return self.closed(e);
            }
        }
        self.state = State::Opening {
            since: Instant::now(),
            worker: None,
            shell: None,
            tries: 0,
        };
    }

    fn ask_to_enable(&mut self, on: bool, then_open: bool) {
        let (send, result) = mpsc::channel();
        std::thread::spawn(move || {
            let outcome = comochi_ipc::sibling("mochid")
                .map_err(|e| e.to_string())
                .and_then(|me| {
                    let argument = if on {
                        "--enable-child-sessions"
                    } else {
                        "--disable-child-sessions"
                    };
                    session::run_elevated(&me, argument)
                });
            let _ = send.send(outcome);
        });
        self.state = State::Enabling { result, then_open };
    }

    fn start_worker(&self, child: u32) -> Result<(), String> {
        let program = comochi_ipc::sibling("mochid").map_err(|e| e.to_string())?;
        let parent = std::process::id().to_string();
        let home = self.home.to_string_lossy();
        session::launch_in(
            child,
            &program.to_string_lossy(),
            &["--worker", &parent, "--home", &home],
        )
    }

    /// Moves the state along as far as it can go now.
    fn advance(&mut self) {
        match &mut self.state {
            State::Closed { .. } => {}
            State::Enabling { result, then_open } => {
                let then_open = *then_open;
                match result.try_recv() {
                    Ok(Ok(())) if then_open => self.begin_opening(),
                    Ok(Ok(())) => self.state = State::Closed { why: None },
                    Ok(Err(e)) => self.closed(e),
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => self.closed("the administrator step failed"),
                }
            }
            State::Opening {
                since,
                worker,
                shell,
                tries,
            } => {
                let (since, worker, shell, tries) = (*since, *worker, *shell, *tries);
                let Some(child) = session::child() else {
                    let late = self.viewer_started.elapsed() > VIEWER_START;
                    if late && self.viewer_window().is_none() {
                        self.closed(
                            "the viewer closed before the desktop started; see logs\\viewer.log",
                        );
                    } else if since.elapsed() > SIGN_IN {
                        self.tell_viewer(viewer::QUIT);
                        self.closed("nobody completed the sign-in in time");
                    }
                    return;
                };
                if !session::shell_running(child) {
                    if since.elapsed() > SIGN_IN {
                        self.closed("the desktop did not finish starting");
                    } else if let State::Opening { shell, .. } = &mut self.state {
                        *shell = None;
                    }
                    return;
                }
                // The shell appears while signing in is still going on; a
                // program started that early may never run.
                let shell_up = match shell {
                    Some(seen) => seen,
                    None => {
                        if let State::Opening { shell, .. } = &mut self.state {
                            *shell = Some(Instant::now());
                        }
                        return;
                    }
                };
                if shell_up.elapsed() < SHELL_SETTLE {
                    return;
                }
                let name = comochi_ipc::worker_pipe(&self.pipe);
                if let Some(started) = worker {
                    match Client::connect(&name, "daemon", Duration::ZERO) {
                        Ok(client) => {
                            self.hellos.clear();
                            self.state = State::Ready(client);
                            return;
                        }
                        Err(e) => {
                            // Still starting: a worker process is there.
                            let alive = session::running_in(child, "mochid.exe");
                            let late =
                                started.elapsed() > if alive { WORKER_START } else { WORKER_RETRY };
                            if !late {
                                return;
                            }
                            if tries >= WORKER_TRIES || since.elapsed() > SIGN_IN {
                                self.closed(format!(
                                    "the worker did not answer after {tries} tries: {e}"
                                ));
                                return;
                            }
                            eprintln!(
                                "mochid: separate desktop: worker not up after try {tries}, starting it again"
                            );
                        }
                    }
                }
                match self.start_worker(child) {
                    Ok(()) => {
                        self.state = State::Opening {
                            since,
                            worker: Some(Instant::now()),
                            shell: Some(shell_up),
                            tries: tries + 1,
                        }
                    }
                    Err(e) => self.closed(e),
                }
            }
            State::Ready(_) => {
                if session::child().is_none() {
                    self.closed("it was ended");
                } else if self.viewer_window().is_none()
                    && self.viewer_started.elapsed() > VIEWER_RETRY
                {
                    // Without a connected viewer the desktop stops drawing.
                    if let Err(e) = self.start_viewer() {
                        eprintln!("mochid: {e}");
                    }
                }
            }
        }
    }

    fn describe(&self) -> String {
        match &self.state {
            State::Closed { why } => {
                let mut text = "not open".to_string();
                if let Some(why) = why {
                    text.push_str(&format!(" ({why})"));
                }
                if session::child().is_some() {
                    text.push_str("; a desktop is still running, `desktop close` ends it");
                } else if session::enabled() == Ok(false) {
                    text.push_str("; child sessions are off, opening it will ask to enable them");
                }
                text
            }
            State::Enabling { .. } => {
                "waiting for the user to approve the administrator prompt".into()
            }
            State::Opening { .. } if session::child().is_none() => {
                "connecting; if Windows asks the user to sign in, they need to complete it".into()
            }
            State::Opening { .. } => "starting".into(),
            State::Ready(_) => match session::child() {
                Some(id) => format!("ready (session {id})"),
                None => "ending".into(),
            },
        }
    }
}

/// CoMochi's own windows, which come and go on their own.
const OWN_APPS: [&str; 3] = ["mochid.exe", "mochictl.exe", "comochi-desktop.exe"];
/// How long an app handed a launch may take to show its window here.
const HANDOVER_WAIT: Duration = Duration::from_millis(2500);

/// Apps that take over work started elsewhere: a link opens as a tab in the
/// person's browser, a file in their running editor. A new process of one of
/// these on the person's desktop shows a hand-over that opened no window.
const HANDOVER_APPS: [&str; 11] = [
    "msedge.exe",
    "chrome.exe",
    "brave.exe",
    "vivaldi.exe",
    "firefox.exe",
    "code.exe",
    "notepad.exe",
    "olk.exe",
    "outlook.exe",
    "ms-teams.exe",
    "spotify.exe",
];

/// What runs on the person's own desktop: windows (app and title) and the
/// processes of apps that take over work.
struct Own {
    windows: HashMap<i64, (String, String)>,
    /// Processes of `HANDOVER_APPS`: id and program.
    processes: Vec<(u32, String)>,
}

fn own_desktop() -> Own {
    let windows = comochi_win::win::list()
        .into_iter()
        .filter(|w| !OWN_APPS.contains(&w.app.as_str()))
        .map(|w| (w.id, (w.app, w.title)))
        .collect();
    let processes = session::of(std::process::id())
        .map(|mine| session::processes_in(mine, &HANDOVER_APPS))
        .unwrap_or_default();
    Own { windows, processes }
}

/// Apps that opened a window or started a process between `before` and
/// `now`, or (for the app just launched) changed a window, as a tab added to
/// a browser does. Sorted, without `.exe`.
fn differences(before: &Own, now: &Own, launched: Option<&str>) -> Vec<String> {
    let mut apps: Vec<String> = Vec::new();
    let mut add = |app: &str| {
        let app = app.trim_end_matches(".exe").to_string();
        if !apps.contains(&app) {
            apps.push(app);
        }
    };
    for (id, (app, title)) in &now.windows {
        let opened = !before.windows.contains_key(id);
        let changed = launched == Some(app.as_str())
            && before.windows.get(id).is_some_and(|(_, old)| old != title);
        if opened || changed {
            add(app);
        }
    }
    for (pid, app) in &now.processes {
        if !before.processes.iter().any(|(p, _)| p == pid) {
            add(app);
        }
    }
    apps.sort();
    apps
}

/// What escaped to the person's desktop since `before`. With `wait`, gives a
/// launch handed over a moment to show up.
fn escapes(before: &Own, launched: Option<&str>, wait: bool) -> Vec<String> {
    let start = Instant::now();
    loop {
        let apps = differences(before, &own_desktop(), launched);
        if !apps.is_empty() || !wait || start.elapsed() >= HANDOVER_WAIT {
            return apps;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

impl SeparateDesktop for Desktop {
    fn open(&mut self) -> Result<String, String> {
        self.advance();
        if let State::Closed { .. } = self.state {
            if session::enabled()? {
                self.begin_opening();
            } else {
                self.ask_to_enable(true, true);
            }
        }
        self.advance();
        match &self.state {
            State::Closed { why } => Err(format!(
                "the separate desktop could not start: {}",
                why.as_deref().unwrap_or("unknown reason")
            )),
            _ => Ok(format!("separate desktop: {}", self.describe())),
        }
    }

    fn close(&mut self) -> Result<String, String> {
        self.tell_viewer(viewer::QUIT);
        let ended = session::end_child()?;
        let was_open = !matches!(self.state, State::Closed { .. });
        self.state = State::Closed { why: None };
        self.hellos.clear();
        Ok(if ended || was_open {
            "separate desktop closed".into()
        } else {
            "the separate desktop was not open".into()
        })
    }

    fn show(&mut self, visible: bool) -> Result<String, String> {
        let message = if visible { viewer::SHOW } else { viewer::HIDE };
        if self.tell_viewer(message) {
            Ok(if visible { "shown" } else { "hidden" }.into())
        } else if visible && session::child().is_some() {
            self.start_viewer()?;
            Ok("opening the viewer".into())
        } else {
            Err("the separate desktop is not open".into())
        }
    }

    fn enable(&mut self, on: bool) -> Result<String, String> {
        if session::enabled()? == on {
            return Ok(format!(
                "child sessions are already {}",
                if on { "enabled" } else { "disabled" }
            ));
        }
        if !matches!(self.state, State::Closed { .. }) || (!on && session::child().is_some()) {
            return Err("close the separate desktop first".into());
        }
        self.ask_to_enable(on, false);
        Ok("approve the administrator prompt, then check `desktop status`".into())
    }

    fn status(&mut self) -> String {
        self.advance();
        self.describe()
    }

    fn is_open(&mut self) -> bool {
        !matches!(self.state, State::Closed { .. })
    }

    fn call(&mut self, request: &Request, hello: &Value) -> Response {
        let start = Instant::now();
        self.advance();
        while matches!(self.state, State::Opening { .. })
            && session::child().is_some()
            && start.elapsed() < CALL_WAIT
        {
            std::thread::sleep(Duration::from_millis(250));
            self.advance();
        }
        let client = match &mut self.state {
            State::Ready(client) => client,
            State::Closed { why } => {
                let why = why
                    .as_ref()
                    .map_or(String::new(), |why| format!(" ({why})"));
                return Response::error(
                    request.id,
                    format!("closed: the separate desktop is not open{why}; call mode separate to start it"),
                );
            }
            _ => {
                return Response::error(
                    request.id,
                    format!(
                        "waiting: separate desktop {}; try again shortly",
                        self.describe()
                    ),
                )
            }
        };
        // Something done over there (a launch, a link, a file) can be handed to
        // an app that runs once per user, which then opens over here.
        let launched = (request.method == method::APPS)
            .then(|| request.params["open"].as_str())
            .flatten()
            .map(comochi_core::policy::normalize);
        let watched = request.method == method::ACT || launched.is_some();
        let before = watched.then(own_desktop);
        let result = (|| {
            if self.hellos.get(&request.session) != Some(hello) {
                client.forward(&Request {
                    id: request.id,
                    session: request.session.clone(),
                    method: method::HELLO.into(),
                    params: hello.clone(),
                })?;
                self.hellos.insert(request.session.clone(), hello.clone());
            }
            client.forward(request)
        })();
        match result {
            Ok(mut response) => {
                if !response.ok && response.joined_text().starts_with("waiting:") {
                    // The dialog is in the other desktop: bring it into view.
                    self.tell_viewer(viewer::SHOW);
                    response.content.push(comochi_proto::Content::text(
                        "the dialog is in the separate desktop window",
                    ));
                }
                if let Some(before) = before {
                    // A launch that showed no window over there may still be
                    // showing up over here.
                    let no_window = response.joined_text().starts_with("started, but");
                    let apps = escapes(&before, launched.as_deref(), no_window);
                    if !apps.is_empty() {
                        eprintln!(
                            "mochid: separate desktop: escaped to the user's desktop: {apps:?}"
                        );
                        response.content.push(comochi_proto::Content::text(format!(
                            "warning: while this ran, {} opened or changed on the user's own \
                             desktop, not this one. If this call caused it (a launch, a link, a \
                             file), it escaped the separate desktop; you cannot see or use it \
                             from here, so tell the user",
                            apps.join(", ")
                        )));
                    }
                }
                response
            }
            Err(e) => {
                // Start over with a new worker; the desktop itself stays.
                self.hellos.clear();
                self.state = State::Opening {
                    since: Instant::now(),
                    worker: None,
                    shell: None,
                    tries: 0,
                };
                Response::error(request.id, format!("separate desktop: {e}"))
            }
        }
    }

    fn tick(&mut self) {
        self.advance();
    }
}

#[cfg(test)]
mod tests {
    use super::{differences, Own};
    use std::collections::HashMap;

    fn own(windows: &[(i64, &str, &str)], processes: &[(u32, &str)]) -> Own {
        Own {
            windows: windows
                .iter()
                .map(|&(id, app, title)| (id, (app.to_string(), title.to_string())))
                .collect::<HashMap<_, _>>(),
            processes: processes
                .iter()
                .map(|&(pid, app)| (pid, app.to_string()))
                .collect(),
        }
    }

    #[test]
    fn a_new_window_or_a_new_tab_process_counts_as_an_escape() {
        let before = own(
            &[
                (1, "msedge.exe", "Video - YouTube"),
                (2, "notepad.exe", "notes"),
            ],
            &[(10, "msedge.exe"), (11, "msedge.exe")],
        );
        // Nothing new: a video changing its title is not an escape.
        let same = own(
            &[
                (1, "msedge.exe", "Next video - YouTube"),
                (2, "notepad.exe", "notes"),
            ],
            &[(10, "msedge.exe"), (11, "msedge.exe")],
        );
        assert!(differences(&before, &same, None).is_empty());
        // A link opened as a tab: no new window, a new browser process.
        let tab = own(
            &[
                (1, "msedge.exe", "Sign in - GitHub"),
                (2, "notepad.exe", "notes"),
            ],
            &[(10, "msedge.exe"), (11, "msedge.exe"), (12, "msedge.exe")],
        );
        assert_eq!(differences(&before, &tab, None), ["msedge"]);
        // A new window of any app.
        let window = own(
            &[
                (1, "msedge.exe", "Video - YouTube"),
                (2, "notepad.exe", "notes"),
                (3, "code.exe", "x"),
            ],
            &[(10, "msedge.exe"), (11, "msedge.exe")],
        );
        assert_eq!(differences(&before, &window, None), ["code"]);
        // Just launched there, and the person's window of it changed here.
        assert_eq!(differences(&before, &same, Some("msedge.exe")), ["msedge"]);
        // Processes that ended are not escapes.
        let fewer = own(
            &[(1, "msedge.exe", "Video - YouTube")],
            &[(10, "msedge.exe")],
        );
        assert!(differences(&before, &fewer, None).is_empty());
    }
}
