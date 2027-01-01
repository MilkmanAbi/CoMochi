//! One engine per desktop. It owns the platform backend, what each session has
//! been told, and the rules. Every call arrives here as an API request.
//!
//! | File | Calls |
//! |---|---|
//! | `apps.rs` | `apps` |
//! | `observe.rs` | `state`, `look` |
//! | `act.rs` | `act` |
//! | `control.rs` | `mode`, `awake`, `status`, `hello`, `desktop` |
//! | `assist.rs` | `assist` |
//! | `plain.rs` | `do`, `screen` |
//! | `waiting.rs` | `state` with `wait` |
//! | `notify.rs` | `notify`, and CoMochi's own notices |

mod act;
mod apps;
mod assist;
mod control;
mod guide;
mod notify;
mod observe;
mod page;
mod plain;
mod waiting;

use crate::approval::{Approvals, Prompt};
use crate::audit::{self, Entry};
use crate::awake::{Keeper, Power};
use crate::config::{Approval, Config};
use crate::memory::Memory;
use crate::platform::{Elements, Platform, Point, WindowId, WindowInfo};
use crate::policy::{Caller, Policy, Tier};
use crate::present::{Overlay, Presenter};
use crate::separate::SeparateDesktop;
use crate::steps::whole;
use comochi_proto::{method, paths, Content, Mode, Request, Response};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
pub use waiting::Waiting;

/// Old sessions are dropped beyond this many.
const MAX_SESSIONS: usize = 64;

pub struct Backends {
    pub platform: Box<dyn Platform>,
    pub power: Box<dyn Power>,
    /// Absent inside a separate desktop.
    pub separate: Option<Box<dyn SeparateDesktop>>,
    pub prompt: Prompt,
    pub presenter: Box<dyn Presenter>,
}

pub struct Setup {
    /// Where `config.json`, `policy.json` and the logs are.
    pub home: PathBuf,
    /// This engine runs inside a separate desktop, on behalf of the main one.
    pub worker: bool,
    /// How long a call waits for a dialog before asking to be retried.
    pub answer_wait: Duration,
}

/// A successful reply, or a failed one that still carries what happened.
struct Reply {
    ok: bool,
    content: Vec<Content>,
}

impl Reply {
    fn text(text: impl Into<String>) -> Self {
        Reply {
            ok: true,
            content: vec![Content::text(text)],
        }
    }
}

/// What is known about the call being handled.
#[derive(Clone)]
struct Call {
    session: String,
    config: Config,
}

/// Whether a dialog or menu is up.
type Signature = (bool, Vec<WindowId>);

/// A session's live view of one window.
#[derive(Default)]
struct View {
    /// Elements behind the node handles of the latest read.
    elements: Option<Box<dyn Elements>>,
    /// Dialog state at that read.
    signature: Signature,
    /// Origin and scale of the last picture, for pixel clicks.
    picture: Option<((i32, i32), f64)>,
}

struct Session {
    /// What this caller has been told.
    memory: Memory,
    views: HashMap<u64, View>,
    /// The caller's own process tree.
    host: Vec<u32>,
    /// A narrower app list the caller asked for.
    only: Option<Vec<String>>,
    release_on_disconnect: bool,
    /// When a session that keeps its drawings went: they go a while after.
    departed: Option<Instant>,
    /// The window plain calls are about when they name none.
    current: Option<u64>,
    last_used: Instant,
}

/// Window numbers, shared by all sessions so they mean the same to everyone.
#[derive(Default)]
struct WindowIds {
    by_window: HashMap<WindowId, u64>,
    by_number: HashMap<u64, WindowId>,
}

impl WindowIds {
    fn number(&mut self, window: WindowId) -> u64 {
        if let Some(&number) = self.by_window.get(&window) {
            return number;
        }
        let number = self.by_window.len() as u64 + 1;
        self.by_window.insert(window, number);
        self.by_number.insert(number, window);
        number
    }
}

pub struct Engine {
    platform: Box<dyn Platform>,
    presenter: Box<dyn Presenter>,
    /// What each session has drawn on screen.
    overlays: HashMap<String, Vec<Overlay>>,
    /// The magnification set with `assist`, to put back after real input.
    zoom: (f64, Option<Point>),
    notices: crate::notify::Board,
    /// The card shown while a Windows permission prompt is open.
    uac_notice: Option<u64>,
    /// The guide on screen, if any, and the number of the last one.
    guide: Option<guide::Guide>,
    next_guide: u64,
    /// The session whose lens is up.
    lens: Option<String>,
    /// "What's this?" presses not yet passed to an agent.
    asked: Vec<(Point, Instant)>,
    /// How long a call waits for the person.
    answer_wait: Duration,
    separate: Option<Box<dyn SeparateDesktop>>,
    keeper: Keeper,
    approvals: Approvals,
    policy: Policy,
    home: PathBuf,
    worker: bool,
    /// `None` until a readable settings file has named the starting mode.
    chosen: Option<Mode>,
    /// Set when the person pressed the stop key.
    stopped: bool,
    /// Carrying out the person's own wish, not an agent's call.
    person: bool,
    /// The person has just agreed to the press being carried out.
    vouched: Option<String>,
    /// What was done lately, for the person to look back on.
    ledger: crate::ledger::Shared,
    sessions: HashMap<String, Session>,
    windows: WindowIds,
    /// Makes version ids differ from those of an earlier run.
    seed: u64,
}

impl Engine {
    /// Starts even if the settings file cannot be understood: calls then fail
    /// until it is fixed, but keep-awake changes can still be undone.
    pub fn new(backends: Backends, setup: Setup) -> Engine {
        let config = Config::load(&setup.home.join(paths::CONFIG_FILE));
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64 ^ u64::from(std::process::id()))
            .unwrap_or(0);
        // A worker leaves the machine's power settings to the main daemon.
        let journal = setup.home.join(if setup.worker {
            "power-journal.worker.json"
        } else {
            paths::POWER_JOURNAL_FILE
        });
        Engine {
            platform: backends.platform,
            presenter: backends.presenter,
            overlays: HashMap::new(),
            zoom: (1.0, None),
            notices: Default::default(),
            uac_notice: None,
            guide: None,
            next_guide: 0,
            lens: None,
            asked: Vec::new(),
            answer_wait: setup.answer_wait,
            separate: backends.separate,
            keeper: Keeper::new(backends.power, journal),
            approvals: Approvals::new(backends.prompt, setup.answer_wait),
            policy: Policy::new(setup.home.join(paths::POLICY_FILE)),
            home: setup.home,
            worker: setup.worker,
            chosen: config.ok().map(|c| c.mode),
            stopped: false,
            person: false,
            vouched: None,
            ledger: Default::default(),
            sessions: HashMap::new(),
            windows: WindowIds::default(),
            seed,
        }
    }

    /// Whether the person stopped the agents and has not let them go on.
    pub fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// What was done lately. For the person's own tools: no call reads it.
    pub fn ledger(&self) -> crate::ledger::Shared {
        std::sync::Arc::clone(&self.ledger)
    }

    pub fn mode(&self) -> Mode {
        if self.worker {
            Mode::Separate
        } else if self.person {
            // It is their screen, whatever an agent may do with it.
            Mode::Takeover
        } else {
            self.chosen.unwrap_or_default()
        }
    }

    /// Whether the person has switched agents off. Their own tools go on.
    fn off(&self, config: &Config) -> Result<(), String> {
        if config.agents || self.person {
            return Ok(());
        }
        Err(control::OFF.into())
    }

    /// The starting mode and a lock both come from the person's settings.
    fn follow_settings(&mut self, config: &Config) {
        if config.lock_mode || self.chosen.is_none() {
            self.chosen = Some(config.mode);
        }
    }

    /// Records the processes that belong to a session's caller. The daemon works
    /// these out itself; a client cannot choose them.
    pub fn introduce(&mut self, session: &str, host: Vec<u32>) {
        self.session(session).host = host;
    }

    pub fn handle(&mut self, request: &Request) -> Response {
        match self.dispatch(request) {
            Ok(Dispatched::Local(reply)) => Response {
                id: request.id,
                ok: reply.ok,
                content: reply.content,
            },
            Ok(Dispatched::Forwarded(response)) => Response {
                id: request.id,
                ..response
            },
            Err(message) => Response::error(request.id, message),
        }
    }

    /// Carries out what the person asked for with their own tools: `params` as
    /// for `do`, about the window they were in. An agent's mode, or its being
    /// stopped, does not hold them back, and is as it was afterwards. Only the
    /// daemon calls this; no client can.
    pub fn wish(&mut self, params: Value, window: WindowId) -> Response {
        let number = self
            .platform
            .window(window)
            .map(|w| self.windows.number(w.id));
        self.session(method::PERSON).current = number;
        let stopped = std::mem::replace(&mut self.stopped, false);
        self.person = true;
        let response = catch_unwind(AssertUnwindSafe(|| {
            self.handle(&Request {
                id: 0,
                session: method::PERSON.into(),
                method: method::DO.into(),
                params,
            })
        }));
        self.person = false;
        self.stopped = stopped;
        response.unwrap_or_else(|_| Response::error(0, "Something went wrong inside CoMochi"))
    }

    /// A client connection closed.
    pub fn disconnected(&mut self, session: &str) {
        let Some(state) = self.sessions.get_mut(session) else {
            return;
        };
        if !state.release_on_disconnect {
            // What it drew stays a while, for the person to see; the screen
            // under it may change, so not for ever.
            state.departed = Some(Instant::now());
        } else {
            self.keeper.abandon(session, Instant::now());
            self.clear_overlays_of(session);
            self.drop_cards_of(session);
            self.drop_guide_of(session);
            if self.lens.as_deref() == Some(session) {
                let _ = self.presenter.lens(None);
                self.lens = None;
            }
            self.sessions.remove(session);
            self.policy.forget_session(session);
        }
    }

    /// Call every few seconds.
    pub fn tick(&mut self) {
        self.tick_at(Instant::now());
    }

    /// `tick`, as at a given time.
    pub fn tick_at(&mut self, now: Instant) {
        self.keeper.tick(now);
        self.fade_marks(now);
        self.collect_replies();
        self.drive_guide();
        self.watch_prompts();
        if let Some(separate) = &mut self.separate {
            separate.tick();
        }
    }

    /// Takes down what departed sessions drew, once it has had its time.
    fn fade_marks(&mut self, now: Instant) {
        if self.sessions.values().all(|s| s.departed.is_none()) {
            return;
        }
        // An unreadable file must not leave marks up for ever.
        let seconds = Config::load(&self.home.join(paths::CONFIG_FILE))
            .unwrap_or_default()
            .marks_seconds;
        if seconds > 0 {
            let kept = Duration::from_secs(seconds.into());
            self.clear_departed(|went| now >= went + kept);
        }
    }

    fn clear_departed(&mut self, due: impl Fn(Instant) -> bool) {
        let gone: Vec<String> = self
            .sessions
            .iter_mut()
            .filter(|(_, s)| s.departed.is_some_and(&due))
            .map(|(name, s)| {
                s.departed = None;
                name.clone()
            })
            .collect();
        for name in gone {
            self.clear_overlays_of(&name);
        }
    }

    /// True while stopping the daemon would drop something the user relies on.
    pub fn busy(&mut self) -> bool {
        self.keeper.active()
            || self.approvals.waiting()
            || self.separate.as_mut().is_some_and(|s| s.is_open())
    }

    /// Releases everything held. Call once before exiting.
    pub fn shutdown(&mut self) {
        self.keeper.shutdown();
        self.presenter.reset();
        if let Some(separate) = &mut self.separate {
            if separate.is_open() {
                if let Err(e) = separate.close() {
                    eprintln!("comochi: could not close the separate desktop: {e}");
                }
            }
        }
    }

    fn dispatch(&mut self, request: &Request) -> Result<Dispatched, String> {
        // One yes is for one press, whatever became of it.
        self.vouched = None;
        let method = request.method.as_str();
        if method == method::PING {
            return Ok(Dispatched::Local(Reply::text("pong")));
        }
        if request.session.is_empty() || request.session.len() > 128 {
            return Err("a request needs a session name".into());
        }
        if request.session == method::PERSON && !self.person {
            return Err("denied: that session name is the person's own".into());
        }
        let config = Config::load(&self.home.join(paths::CONFIG_FILE));
        let params = &request.params;
        // Releasing and looking at status work even if the settings are broken.
        let releasing = method == method::STATUS
            || (method == method::AWAKE && flag(&params["on"]) == Some(false));
        let broken = config.is_err();
        let config = match config {
            Ok(config) => config,
            Err(_) if releasing => Config::default(),
            Err(e) => return Err(format!("config: {e}")),
        };
        let call = Call {
            session: request.session.clone(),
            config,
        };
        // Defaults standing in for a broken file must not decide the mode.
        if !broken {
            self.follow_settings(&call.config);
        }
        self.session(&call.session).last_used = Instant::now();
        // A Stop pressed on a card counts before anything else happens.
        self.collect_replies();

        let forwarded = [
            method::APPS,
            method::STATE,
            method::LOOK,
            method::ACT,
            method::ASSIST,
            method::DO,
            method::SCREEN,
            method::PAGE,
        ];
        if forwarded.contains(&method) || [method::NOTIFY, method::GUIDE].contains(&method) {
            self.off(&call.config)?;
        }
        if self.mode() == Mode::Separate && forwarded.contains(&method) {
            if let Some(separate) = &mut self.separate {
                let only = self
                    .sessions
                    .get(&call.session)
                    .and_then(|s| s.only.clone());
                let response = separate.call(request, &json!({ "only": only }));
                self.prompt_elsewhere(&response);
                return Ok(Dispatched::Forwarded(response));
            }
            if !self.worker {
                return Err("the separate desktop is not available here".into());
            }
        }
        let reply = match method {
            method::APPS => self.apps(&call, params),
            method::STATE => self.state(&call, params),
            method::LOOK => self.look(&call, params),
            method::ACT => self.act(&call, params),
            method::ASSIST => self.assist(&call, params),
            method::DO => self.plain(&call, params),
            method::SCREEN => self.screen(&call, params),
            method::PAGE => self.page(&call, params),
            method::NOTIFY => self.notify(&call, params),
            method::GUIDE => self.guide(&call, params),
            method::MODE => self.mode_call(&call, params),
            method::AWAKE => self.awake(&call, params),
            method::STATUS => self.status(params),
            method::HELLO => self.hello(&call, params),
            method::DESKTOP => self.desktop(&call, params),
            other => Err(format!("unknown method {other}")),
        }?;
        // The person's "what's this?" reaches the next agent to call.
        let mut reply = reply;
        if self.person {
            return Ok(Dispatched::Local(reply));
        }
        if let Some(question) = self.question_for(&call, method) {
            reply.content.push(Content::text(question));
        }
        Ok(Dispatched::Local(reply))
    }

    fn session(&mut self, name: &str) -> &mut Session {
        if !self.sessions.contains_key(name) && self.sessions.len() >= MAX_SESSIONS {
            let oldest = self
                .sessions
                .iter()
                .min_by_key(|(_, s)| s.last_used)
                .map(|(name, _)| name.clone());
            if let Some(oldest) = oldest {
                // Nothing could take its marks down once it is forgotten.
                self.clear_overlays_of(&oldest);
                self.sessions.remove(&oldest);
                self.policy.forget_session(&oldest);
            }
        }
        // Different for every session, so versions are not mistaken across them.
        let seed = name.bytes().fold(self.seed, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        });
        let session = self
            .sessions
            .entry(name.to_string())
            .or_insert_with(|| Session {
                memory: Memory::new(seed),
                views: HashMap::new(),
                host: Vec::new(),
                only: None,
                release_on_disconnect: false,
                departed: None,
                current: None,
                last_used: Instant::now(),
            });
        // Back again: it is there to clear its own drawings.
        session.departed = None;
        session
    }

    /// Applies policy for an app and the access the call needs.
    fn allow(&mut self, call: &Call, app: &str, pid: u32, need: Tier) -> Result<(), String> {
        let session = self.sessions.get(&call.session);
        let caller = Caller {
            session: &call.session,
            host: session.map_or(&[][..], |s| &s.host),
            only: [
                call.config.only.as_deref(),
                session.and_then(|s| s.only.as_deref()),
            ],
            // The separate desktop is the agent's own, so it is open by
            // default; the person's own settings for it still apply.
            ask: if self.worker {
                call.config.separate.approval == Approval::Ask
            } else {
                call.config.approval == Approval::Ask
            },
            launchers: if self.worker {
                call.config.separate.launchers
            } else {
                call.config.launchers
            },
            shells: call.config.shells,
        };
        self.policy
            .check(&caller, &mut self.approvals, app, pid, need)
    }

    /// Resolves `w` and applies policy.
    fn window(
        &mut self,
        call: &Call,
        params: &Value,
        need: Tier,
    ) -> Result<(u64, WindowInfo), String> {
        let w = &params["w"];
        let number = whole(w)
            .or_else(|| {
                w.as_str()?
                    .trim()
                    .trim_start_matches(['w', 'W'])
                    .parse()
                    .ok()
            })
            .ok_or("missing w (a window number from apps)")?;
        let window = *self
            .windows
            .by_number
            .get(&number)
            .ok_or_else(|| format!("no window w{number}; call apps"))?;
        let Some(info) = self.platform.window(window) else {
            self.forget(&call.session, number);
            return Err(format!("w{number} has closed; call apps"));
        };
        self.allow(call, &info.app, info.pid, need)?;
        Ok((number, info))
    }

    fn forget(&mut self, session: &str, number: u64) {
        let session = self.session(session);
        session.memory.forget(number);
        session.views.remove(&number);
    }

    fn log(&self, call: &Call, app: &str, op: &str, r: Option<u32>, rung: &str, ok: bool) {
        if !call.config.audit {
            return;
        }
        audit::record(
            &self.home.join(paths::AUDIT_FILE),
            Entry {
                time: 0,
                session: &call.session,
                mode: self.mode().name(),
                app,
                op,
                r,
                rung,
                ok,
            },
        );
    }
}

enum Dispatched {
    Local(Reply),
    Forwarded(Response),
}

/// A yes or no, also accepted as a string.
fn flag(value: &Value) -> Option<bool> {
    value.as_bool().or_else(|| match value.as_str()? {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    })
}
