//! `state` with `wait`: answer when the window changes, not before. The daemon
//! keeps these aside and polls them, so a caller that waits holds up nobody.

use super::{Call, Engine};
use crate::config::Config;
use crate::memory::{Query, DEFAULT_BUDGET};
use crate::platform::WindowInfo;
use crate::policy::Tier;
use crate::steps::whole;
use comochi_proto::{method, paths, Mode, Request, Response};
use std::time::{Duration, Instant};

/// Longest one call waits; waiting longer is another call.
pub const MAX_WAIT_SECONDS: u64 = 60;
/// Apps that report no changes are read this often instead.
const RE_READ: Duration = Duration::from_millis(1000);
/// A change is reported once the app has been quiet this long, so a caller
/// sees the finished page and not its first line...
const QUIET: Duration = Duration::from_millis(120);
/// ...or when it has been changing for this long.
const PATIENCE: Duration = Duration::from_millis(1500);

/// A caller waiting for a window to change.
pub struct Waiting {
    request: Request,
    call: Call,
    number: u64,
    info: WindowInfo,
    query: Query,
    before: u64,
    deadline: Instant,
    seconds: u64,
    activity: Option<u64>,
    read_at: Instant,
    /// When the first difference was seen, and the last sign of activity.
    changed: Option<Instant>,
    busy_at: Instant,
}

impl Waiting {
    pub fn id(&self) -> u64 {
        self.request.id
    }
}

impl Engine {
    /// Takes a `state` call that asks to wait. `None` when this request is not
    /// one; an error response when it cannot be waited for.
    pub fn begin_wait(&mut self, request: &Request) -> Option<Result<Waiting, Response>> {
        if request.method != method::STATE {
            return None;
        }
        let seconds = whole(&request.params["wait"]).filter(|s| *s > 0)?;
        let begun = self.start_wait(request, seconds.min(MAX_WAIT_SECONDS));
        Some(begun.map_err(|e| Response::error(request.id, e)))
    }

    fn start_wait(&mut self, request: &Request, seconds: u64) -> Result<Waiting, String> {
        if request.session.is_empty() || request.session.len() > 128 {
            return Err("a request needs a session name".into());
        }
        if self.mode() == Mode::Separate && !self.worker {
            return Err(
                "unsupported: state cannot wait on the separate desktop; use an act step such \
                 as \"wait text 'Saved' 10\" there"
                    .into(),
            );
        }
        let config = Config::load(&self.home.join(paths::CONFIG_FILE))
            .map_err(|e| format!("config: {e}"))?;
        self.off(&config)?;
        self.follow_settings(&config);
        let call = Call {
            session: request.session.clone(),
            config,
        };
        self.session(&call.session).last_used = Instant::now();
        let params = &request.params;
        let (number, info) = self.window(&call, params, Tier::View)?;
        // Noted before the read: a change during it is not missed.
        let activity = self.platform.activity(info.pid);
        let given = params["since"].as_str().map(str::to_string);
        let mut query = Query {
            q: params["q"]
                .as_str()
                .filter(|q| !q.is_empty())
                .map(str::to_string),
            budget: whole(&params["budget"])
                .map_or(DEFAULT_BUDGET, |b| b.clamp(100, 8000) as usize),
            ..Default::default()
        };
        if query.q.is_none() {
            let session = &call.session;
            if given.is_none() && self.session(session).memory.latest(number).is_none() {
                // Nothing to compare with yet: from here on.
                self.observe(session, number, &info, &Query::default())?;
            }
            query.since = given.or_else(|| {
                self.session(session)
                    .memory
                    .latest(number)
                    .map(str::to_string)
            });
        }
        // What the caller was last told, which may already be out of date.
        let before = match &query.since {
            Some(v) => self.session(&call.session).memory.print_of(number, v),
            None => None,
        };
        let before = match before {
            Some(print) => print,
            None => self.glance(&call.session, number, &info)?,
        };
        let now = Instant::now();
        Ok(Waiting {
            request: request.clone(),
            call,
            number,
            info,
            query,
            before,
            deadline: now + Duration::from_secs(seconds),
            seconds,
            activity,
            // Look once at the first poll, whatever the app reports.
            read_at: now.checked_sub(RE_READ).unwrap_or(now),
            changed: None,
            busy_at: now,
        })
    }

    /// Reads the window again; stands for what the caller would see of it.
    fn glance(&mut self, session: &str, number: u64, info: &WindowInfo) -> Result<u64, String> {
        let (signature, reading) = self.read(info.id)?;
        let session = self.session(session);
        let print = session.memory.refresh_print(number, &reading.root);
        let view = session.views.entry(number).or_default();
        view.elements = Some(reading.elements);
        view.signature = signature;
        Ok(print)
    }

    /// The answer, once there is one. Cheap while nothing happens.
    pub fn poll_wait(&mut self, wait: &mut Waiting) -> Option<Response> {
        match self.check_wait(wait) {
            Ok(None) => None,
            Ok(Some(text)) => Some(Response::ok(wait.request.id, text)),
            Err(e) => Some(Response::error(wait.request.id, e)),
        }
    }

    fn check_wait(&mut self, wait: &mut Waiting) -> Result<Option<String>, String> {
        let now = Instant::now();
        let session = wait.call.session.clone();
        let Some(info) = self.platform.window(wait.info.id) else {
            self.forget(&session, wait.number);
            return Ok(Some("window closed".into()));
        };
        let activity = self.platform.activity(info.pid);
        let stirred = activity != wait.activity;
        if stirred {
            wait.activity = activity;
            wait.busy_at = now;
        }
        let out_of_time = now >= wait.deadline;
        let due = now.duration_since(wait.read_at) >= RE_READ;
        if stirred || due || out_of_time {
            // Settings can change while a caller waits.
            if let Ok(config) = Config::load(&self.home.join(paths::CONFIG_FILE)) {
                self.off(&config)?;
            }
            self.allow(&wait.call, &info.app, info.pid, Tier::View)?;
            let print = self.glance(&session, wait.number, &info)?;
            wait.read_at = Instant::now();
            let met = match &wait.query.q {
                Some(q) => self.session(&session).memory.contains_text(wait.number, q),
                None => print != wait.before,
            };
            wait.changed = met.then(|| wait.changed.unwrap_or(now));
        }
        if let Some(since) = wait.changed {
            let quiet = now.duration_since(wait.busy_at) >= QUIET;
            if quiet || now.duration_since(since) >= PATIENCE || out_of_time {
                let query = wait.query.clone();
                return self.observe(&session, wait.number, &info, &query).map(Some);
            }
            return Ok(None);
        }
        if out_of_time {
            return Ok(Some(match &wait.query.q {
                Some(q) => format!(
                    "waited {} s: nothing here contains \"{}\"",
                    wait.seconds,
                    crate::render::clean(q, 60)
                ),
                None => format!("waited {} s: no change", wait.seconds),
            }));
        }
        Ok(None)
    }
}
