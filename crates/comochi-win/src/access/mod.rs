//! The person's own tools, on a thread of their own with their own connection
//! to the accessibility tree: an agent's long batch never makes them wait, and
//! they work with no agent at all.
//!
//! | File | Does |
//! |---|---|
//! | `hook.rs` | The leader shortcut, and the keys after it |
//! | `player.rs` | Stereo sound |
//! | `follow.rs` | Crosshair and dwell clicking |
//! | `ask.rs` | The box to type a wish into |
//! | `listen.rs` | Hearing a spoken one, dictation and questions |
//! | `assistant.rs` | Handing a question to an AI program |
//! | `hearing.rs` | Live Captions, and cards for programs that flash |
//!
//! What this reads out is for the person: it never goes into an agent's reply.

pub mod answer;
mod ask;
mod assistant;
mod follow;
mod hearing;
pub(crate) use hearing::high_contrast;
mod hook;
mod listen;
mod player;

use crate::speech::{self, Reader};
use crate::uia::{Tree, Walker};
use crate::{act, banner, capture, magnify, ocr, overlay, white, win};
pub use assistant::on_path;
use comochi_core::access::alerts;
use comochi_core::access::hear::{dictated, Dictated, Heard, Vocabulary};
use comochi_core::access::keys::{Key, Layer, Meaning};
use comochi_core::access::point::{self, Grid, Scan, Scanned};
use comochi_core::access::sound::{self, Signal};
use comochi_core::access::{colour, words, Assistant, Command, Dictation, Part, Settings, FILE};
use comochi_core::ledger;
use comochi_core::platform::InputRules;
use comochi_core::present::{Overlay, Shape};
use comochi_core::render::Line;
use comochi_core::{Actions, Flags, Node, Rect, Role};
use comochi_proto::Pulse;
pub use hearing::AlertWatch;
use hook::Keys;
use player::Player;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use windows::core::{implement, Ref};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Accessibility::{
    IUIAutomationElement, IUIAutomationFocusChangedEventHandler,
    IUIAutomationFocusChangedEventHandler_Impl,
};

/// Focus often lands somewhere for a moment on its way elsewhere.
const FOCUS_SETTLES: Duration = Duration::from_millis(40);
/// How long the microphone waits for a sentence.
const LISTENS: Duration = Duration::from_secs(8);
const MOVED: &str = "You went to another window, so dictation has stopped.";
const BUSY: &str = "Still working on the last question. Q stops it.";
/// Dictation ends by itself after this much silence.
const DICTATION_WAITS: Duration = Duration::from_secs(20);
/// A quiet tick this often while the assistant works.
const STILL_AT_IT: Duration = Duration::from_secs(5);
/// The list of keys comes up for someone who has stopped to think.
const CHEAT_SHEET: Duration = Duration::from_millis(1200);
/// The most said at once, in characters: about two minutes.
const MOST_SAID: usize = 2400;

/// Carries out a wish (what the `do` call takes) in a window, by its handle, and
/// says how it went.
pub type Wish = Arc<dyn Fn(Value, isize) -> String + Send + Sync>;

enum Event {
    Key(Key),
    Leader,
    Switch,
    Focus(Node),
    /// From the command line or the tray, about a window named or in front.
    Run(Command, Option<String>, Sender<Result<String, String>>),
    Set(String, String, Sender<Result<String, String>>),
    Status(Sender<Result<String, String>>),
    /// The receipt, or where the person was, to be read in the app.
    Recent(Command, Sender<Result<String, String>>),
    /// Writes a window's sound to a file.
    Save(PathBuf, Option<String>, Sender<Result<String, String>>),
    /// What came of a wish.
    Said(String),
    /// A sentence spoken or typed, if it was understood, and the window they were
    /// in.
    Wished(Result<Option<Heard>, String>, isize),
    /// A question for the assistant, if one was heard.
    Asked(Result<Option<String>, String>, isize),
    /// A question typed in the app, which shows the answer itself.
    Chat(String, Sender<Result<String, String>>),
    /// What the assistant said; none if it was stopped.
    Answered(Result<Option<String>, String>),
    /// A dictated sentence, for the dictation with this number.
    Dictated(u32, String),
    /// Dictation ended by itself.
    Ended(u32, Result<(), String>),
}

/// The way in for the rest of the daemon.
pub struct Access {
    events: Sender<Event>,
    on: Arc<AtomicBool>,
}

impl Access {
    /// Starts the tools. With `silent` nothing is played, spoken, drawn or
    /// taken from the keyboard: replies say what would have been.
    /// What it is doing is noted in `pulse`.
    /// What was done lately is read from `ledger`.
    pub fn start(
        home: &Path,
        silent: bool,
        wish: Wish,
        pulse: Arc<Mutex<Pulse>>,
        ledger: ledger::Shared,
    ) -> Access {
        let (events, inbox) = mpsc::channel();
        let on = Arc::new(AtomicBool::new(false));
        let (own, flag) = (events.clone(), Arc::clone(&on));
        let file = home.join(FILE);
        std::thread::spawn(move || {
            let _ = crate::init();
            match Tools::new(file, silent, wish, own, flag) {
                Ok(mut tools) => {
                    tools.pulse = pulse;
                    tools.ledger = ledger;
                    tools.run(&inbox);
                }
                Err(e) => eprintln!("comochi: the access tools did not start: {e}"),
            }
        });
        Access { events, on }
    }

    /// Whether the person has the tools on, so the daemon must stay.
    pub fn is_on(&self) -> bool {
        self.on.load(SeqCst)
    }

    fn ask(
        &self,
        event: impl FnOnce(Sender<Result<String, String>>) -> Event,
    ) -> Result<String, String> {
        let (tx, rx) = mpsc::channel();
        let gone = || "the access tools are not running; see the daemon log".to_string();
        self.events.send(event(tx)).map_err(|_| gone())?;
        rx.recv_timeout(Duration::from_secs(20))
            .unwrap_or_else(|_| Err(gone()))
    }

    pub fn run(&self, command: Command, window: Option<String>) -> Result<String, String> {
        self.ask(|tx| Event::Run(command, window, tx))
    }
    pub fn set(&self, name: &str, value: &str) -> Result<String, String> {
        self.ask(|tx| Event::Set(name.into(), value.into(), tx))
    }
    pub fn save(&self, file: PathBuf, window: Option<String>) -> Result<String, String> {
        self.ask(|tx| Event::Save(file, window, tx))
    }
    /// Asks the assistant and waits for the whole answer, which is not spoken.
    /// `Command::Hush` stops it.
    pub fn chat(&self, question: &str) -> Result<String, String> {
        let (tx, rx) = mpsc::channel();
        let gone = |_| "the access tools are not running; see the daemon log".to_string();
        self.events
            .send(Event::Chat(question.into(), tx))
            .map_err(|_| gone(()))?;
        rx.recv().map_err(|_| gone(()))?
    }
    pub fn status(&self) -> Result<String, String> {
        self.ask(Event::Status)
    }
    /// The receipt (`Command::Changed`) or where the person was, as text.
    pub fn recent(&self, what: Command) -> Result<String, String> {
        self.ask(|tx| Event::Recent(what, tx))
    }
}

#[implement(IUIAutomationFocusChangedEventHandler)]
struct FocusWatch(Sender<Event>);

impl IUIAutomationFocusChangedEventHandler_Impl for FocusWatch_Impl {
    fn HandleFocusChangedEvent(
        &self,
        sender: Ref<IUIAutomationElement>,
    ) -> windows::core::Result<()> {
        if let Some(element) = sender.as_ref() {
            let _ = self.0.send(Event::Focus(crate::uia::describe(element)));
        }
        Ok(())
    }
}

/// Something that can be pressed: what it is, and the live element.
struct Target {
    rect: Rect,
    node: Node,
    element: IUIAutomationElement,
}

/// The assistant at work.
struct Asking {
    stop: Arc<AtomicBool>,
    /// When it was last heard to be at work.
    ticked: Instant,
    /// Where the answer goes, if it was asked in the app.
    question: String,
    chat: Option<Sender<Result<String, String>>>,
}

/// Writing by voice into one window.
struct Dictating {
    number: u32,
    /// To the thread that writes, in the order said. An agent may be busy, and
    /// these tools do not wait for it.
    write: Sender<Value>,
    /// Whether something has been written, so the next words need a space.
    begun: bool,
}

fn note(pulse: &Mutex<Pulse>, change: impl FnOnce(&mut Pulse)) {
    change(&mut pulse.lock().unwrap_or_else(PoisonError::into_inner));
}

struct Tools {
    file: PathBuf,
    settings: Settings,
    silent: bool,
    wish: Wish,
    events: Sender<Event>,
    on: Arc<AtomicBool>,
    walker: Walker,
    voice: Option<Reader>,
    player: Player,
    keys: Option<Keys>,
    watch: Option<IUIAutomationFocusChangedEventHandler>,
    /// Cards for programs that flash for attention.
    alerts: Option<AlertWatch>,
    layer: Layer,
    /// When the last key came, for giving the keyboard back.
    touched: Instant,
    sheet: bool,
    targets: Vec<Target>,
    window: isize,
    grid: Option<Grid>,
    scan: Option<Scan>,
    scan_at: Instant,
    /// Scanning starts again once the last press has had its effect.
    rescan: Option<Instant>,
    /// The latest focus, not yet dealt with.
    focus: Option<(Node, Instant)>,
    focused: Option<Node>,
    /// To be said when the sound before it has ended.
    later: Option<(Instant, String)>,
    last_said: String,
    /// A part that is on but could not start.
    trouble: Option<String>,
    talk: assistant::Talk,
    asking: Option<Asking>,
    dictating: Option<Dictating>,
    /// Closes the microphone, and lets what was heard since go unused.
    listening: Option<Arc<AtomicBool>>,
    /// How many threads have the microphone open.
    microphones: Arc<AtomicUsize>,
    pulse: Arc<Mutex<Pulse>>,
    ledger: ledger::Shared,
    dictations: u32,
    white: f32,
    white_at: Instant,
}

fn describe_window() -> (isize, String, Rect) {
    let id = win::foreground();
    let info = win::info(id);
    (
        id as isize,
        info.as_ref().map(|i| i.title.clone()).unwrap_or_default(),
        info.map(|i| i.rect).unwrap_or_default(),
    )
}

fn yes(value: &str) -> Result<bool, String> {
    match value.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => Ok(true),
        "off" | "false" | "no" | "0" => Ok(false),
        other => Err(format!("on or off, not {other}")),
    }
}

impl Tools {
    fn new(
        file: PathBuf,
        silent: bool,
        wish: Wish,
        events: Sender<Event>,
        on: Arc<AtomicBool>,
    ) -> Result<Tools, String> {
        let settings = Settings::load(&file).unwrap_or_else(|e| {
            eprintln!("comochi: {e}; the access tools stay off");
            Settings::default()
        });
        let mut tools = Tools {
            file,
            settings,
            silent,
            wish,
            events,
            on,
            walker: Walker::new().map_err(|e| e.message())?,
            voice: None,
            player: Player::default(),
            keys: None,
            watch: None,
            alerts: None,
            layer: Layer::Off,
            touched: Instant::now(),
            sheet: false,
            targets: Vec::new(),
            window: 0,
            grid: None,
            scan: None,
            scan_at: Instant::now(),
            rescan: None,
            focus: None,
            focused: None,
            later: None,
            last_said: String::new(),
            trouble: None,
            talk: assistant::Talk::default(),
            asking: None,
            dictating: None,
            listening: None,
            microphones: Arc::default(),
            pulse: Arc::default(),
            ledger: Default::default(),
            dictations: 0,
            white: 0.0,
            white_at: Instant::now(),
        };
        for (_, problem) in tools.apply() {
            eprintln!("comochi: access tools: {problem}");
            tools.trouble = Some(problem);
        }
        Ok(tools)
    }

    /// Makes what runs match the settings. Returns what did not work.
    fn apply(&mut self) -> Vec<(Part, String)> {
        let on = self.settings.on;
        self.on.store(on, SeqCst);
        let mut trouble = Vec::new();
        if self.silent {
            return trouble;
        }
        if on {
            let settings = &self.settings;
            let keys = match self.keys.take() {
                Some(keys) => Ok(keys),
                None => Keys::start(self.events.clone()),
            };
            match keys {
                Ok(keys) => {
                    let set = keys.shortcuts(Some(&settings.leader), settings.switch.as_deref());
                    trouble.extend(set.err().map(|e| (Part::Keys, e)));
                    self.keys = Some(keys);
                }
                Err(e) => trouble.push((Part::Keys, e)),
            }
        } else {
            self.keys = None;
        }
        let watch = on
            && (self.settings.speak_focus || self.settings.sound_focus || self.settings.ring_focus);
        if watch && self.watch.is_none() {
            let handler: IUIAutomationFocusChangedEventHandler =
                FocusWatch(self.events.clone()).into();
            match self.walker.watch_focus(&handler) {
                Ok(()) => self.watch = Some(handler),
                Err(e) => trouble.push((Part::Focus, e.message())),
            }
        } else if !watch {
            if let Some(handler) = self.watch.take() {
                self.walker.unwatch_focus(&handler);
            }
            self.focused = None;
        }
        let dwell = (on && self.settings.dwell).then_some(self.settings.dwell_ms);
        follow::set(on && self.settings.crosshair, dwell);
        if let Some(voice) = &self.voice {
            voice.speed(self.settings.speed);
            let _ = voice.choose(&self.settings.voice);
        }
        trouble.extend(self.tint().err().map(|e| (Part::Colours, e)));
        trouble.extend(self.hear().err().map(|e| (Part::Alerts, e)));
        self.draw();
        trouble
    }

    /// Starts, changes or stops the watch for programs that flash.
    fn hear(&mut self) -> Result<(), String> {
        if !(self.settings.on && self.settings.alerts) {
            self.alerts = None;
            return Ok(());
        }
        let every = alerts::every(self.settings.alert_every_s);
        let hint = self.alert_hint();
        match &self.alerts {
            Some(watch) => watch.set(every, hint),
            None => self.alerts = Some(AlertWatch::start(every, hint)?),
        }
        Ok(())
    }

    /// What a card says about answering it without a mouse.
    fn alert_hint(&self) -> String {
        let go = "Go to the window to answer.";
        let bound = self.settings.bindings();
        match bound.iter().find(|(_, c)| *c == Command::Hush) {
            Some((key, _)) => format!(
                "{go} To dismiss by keyboard: {}, then {}.",
                self.settings.leader,
                key.to_uppercase()
            ),
            None => go.into(),
        }
    }

    /// Shows as well as says, for someone who cannot hear.
    fn show_and_say(&mut self, text: &str) {
        if !self.silent {
            banner::send(banner::Order::Notice { text: text.into() });
        }
        self.say(text);
    }

    fn tint(&mut self) -> Result<(), String> {
        self.white = white::level();
        self.white_at = Instant::now();
        let s = &self.settings;
        let effect = if s.on {
            colour::effect(s.filter, s.strength, s.deep_blacks, self.white)
        } else {
            colour::Matrix::IDENTITY
        };
        magnify::person_filter(effect)
    }

    /// Changes a setting and keeps it. Undone if what it is for does not work;
    /// trouble elsewhere is only told, once.
    fn change(&mut self, body: impl FnOnce(&mut Settings)) -> Result<(), String> {
        let before = self.settings.clone();
        body(&mut self.settings);
        let trouble = self.apply();
        let needed = trouble
            .iter()
            .find(|(part, _)| self.settings.needs(&before, *part));
        if let Some((_, problem)) = needed {
            let problem = problem.clone();
            self.settings = before;
            self.apply();
            return Err(problem);
        }
        for (_, problem) in trouble {
            eprintln!("comochi: access tools: {problem}");
            self.trouble = Some(problem);
        }
        self.settings.save(&self.file)
    }

    /// Says something that is also good to read: the assistant's part of a
    /// conversation. What windows hold is only said.
    fn tell(&mut self, text: String) {
        note(&self.pulse, |p| {
            p.told = p.told.wrapping_add(1);
            p.words.clone_from(&text);
        });
        self.say(text);
    }

    fn say(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.later = None;
        self.last_said.clone_from(&text);
        if self.silent {
            return;
        }
        if self.voice.is_none() {
            match Reader::new() {
                Ok(voice) => {
                    voice.speed(self.settings.speed);
                    // One that has been removed is no reason to be silent.
                    let _ = voice.choose(&self.settings.voice);
                    self.voice = Some(voice);
                }
                Err(e) => eprintln!("comochi: {e}"),
            }
        }
        if let Some(voice) = &self.voice {
            if let Err(e) = voice.say(&text) {
                eprintln!("comochi: {e}");
                self.voice = None;
            }
        }
    }

    fn hush(&mut self) {
        self.later = None;
        self.player.stop();
        if let Some(voice) = &self.voice {
            voice.hush();
        }
    }

    fn play(&mut self, notes: &[sound::Note]) -> Duration {
        if self.silent {
            return Duration::ZERO;
        }
        self.player.play(sound::render(notes)).unwrap_or_else(|e| {
            eprintln!("comochi: {e}");
            Duration::ZERO
        })
    }

    fn signal(&mut self, signal: Signal) {
        self.play(&sound::signal(signal));
    }

    /// Draws everything of the person's that is on now.
    fn draw(&mut self) {
        if self.silent {
            return;
        }
        let mut shapes: Vec<Shape> = Vec::new();
        if self.settings.on && self.settings.ring_focus {
            if let Some(node) = self.focused.as_ref().filter(|n| !n.rect.is_empty()) {
                shapes.push(Shape::Outline { rect: node.rect });
            }
        }
        match &self.layer {
            Layer::Command if self.sheet => {
                let (_, _, area) = describe_window();
                shapes.push(Shape::Caption {
                    near: Rect {
                        x: area.x + area.w / 4,
                        y: area.y,
                        w: 1,
                        h: 1,
                    },
                    text: self.settings.list(),
                });
            }
            Layer::Hints { labels, typed } => {
                for (label, target) in labels.iter().zip(&self.targets) {
                    if let Some(rest) = label.strip_prefix(typed.as_str()) {
                        shapes.push(Shape::Tag {
                            near: target.rect,
                            text: rest.to_uppercase(),
                        });
                    }
                }
            }
            Layer::Grid => {
                if let Some(grid) = &self.grid {
                    shapes.push(Shape::Grid { area: grid.area() });
                }
            }
            Layer::Scan => {
                if let Some(Scanned::Lit(a, b)) = self.scan.as_ref().map(Scan::now) {
                    shapes.extend(
                        self.targets[a..b]
                            .iter()
                            .map(|t| Shape::Outline { rect: t.rect }),
                    );
                }
            }
            _ => {}
        }
        let marks: Vec<Overlay> = shapes
            .into_iter()
            .map(|shape| Overlay {
                shape,
                window: None,
                frame: Rect::default(),
            })
            .collect();
        if let Err(e) = overlay::show_person(&marks, overlay::text_scale()) {
            eprintln!("comochi: {e}");
        }
    }

    fn enter(&mut self, layer: Layer) {
        self.layer = layer;
        self.touched = Instant::now();
        self.sheet = false;
        if self.layer != Layer::Scan {
            self.rescan = None;
        }
        if let Some(keys) = &self.keys {
            keys.capture(self.layer != Layer::Off);
        }
        follow::hold(self.layer != Layer::Off);
        self.draw();
    }

    fn leave(&mut self) {
        self.scan = None;
        self.grid = None;
        self.targets.clear();
        self.enter(Layer::Off);
    }

    /// The window in front, or the one named.
    fn window(&self, named: Option<&str>) -> Result<(isize, String, Rect), String> {
        let Some(name) = named else {
            let found = describe_window();
            return if found.0 == 0 {
                Err("No window is in front.".into())
            } else {
                Ok(found)
            };
        };
        let name = name.to_lowercase();
        win::list()
            .into_iter()
            .find(|w| w.title.to_lowercase().contains(&name) || w.app.starts_with(&name))
            .map(|w| (w.id as isize, w.title, w.rect))
            .ok_or_else(|| format!("No window is called {name}."))
    }

    fn read(&self, window: isize) -> Result<(Tree, Vec<Line>), String> {
        let tree = self
            .walker
            .snapshot(win::handle(window as _))
            .map_err(|_| "That window will not say what is in it.".to_string())?;
        let lines = comochi_core::access::lines(&tree.root);
        Ok((tree, lines))
    }

    /// Everything that can be pressed in a window, in reading order.
    fn find_targets(&mut self, named: Option<&str>) -> Result<usize, String> {
        let (window, _, area) = self.window(named)?;
        let (tree, lines) = self.read(window)?;
        let mut found: Vec<Target> = Vec::new();
        for line in &lines {
            let n = &line.node;
            let acts = Actions(n.actions.0 & !Actions::SCROLL.0).any();
            let (x, y) = n.rect.center();
            let inside = x >= area.x && y >= area.y && x < area.x + area.w && y < area.y + area.h;
            if line.hidden
                || !acts
                || !inside
                || n.rect.is_empty()
                || n.flags.has(Flags::DISABLED)
                || n.flags.has(Flags::OFFSCREEN)
                || matches!(
                    n.role,
                    Role::Window | Role::Dialog | Role::TitleBar | Role::ScrollBar
                )
                || found.iter().any(|t| t.rect == n.rect)
            {
                continue;
            }
            let element = n.handle.and_then(|h| tree.elements.get(h as usize));
            if let Some(element) = element {
                found.push(Target {
                    rect: n.rect,
                    node: n.clone(),
                    element: element.clone(),
                });
            }
        }
        found.sort_by_key(|t| (t.rect.center().1 / 24, t.rect.x));
        found.truncate(point::MOST_HINTS);
        self.targets = found;
        self.window = window;
        Ok(self.targets.len())
    }

    /// Presses a target, or puts the cursor in it if it is for typing.
    fn press(&mut self, at: usize) {
        let Some(target) = self.targets.get(at) else {
            return;
        };
        let name = words::control(&target.node);
        let editable = matches!(target.node.role, Role::Edit | Role::Document);
        if editable && unsafe { target.element.SetFocus() }.is_ok() {
            self.signal(Signal::Pressed);
            return;
        }
        let rules = InputRules {
            real_input: true,
            prefer_real: false,
        };
        let done = act::press(&target.element, win::handle(self.window as _), rules);
        match done {
            Ok(_) => self.signal(Signal::Pressed),
            Err(e) => {
                self.signal(Signal::Unknown);
                self.say(format!("Could not press {name}: {}", e.detail));
            }
        }
    }

    fn toggle(
        &mut self,
        what: &str,
        pick: impl Fn(&mut Settings) -> &mut bool,
    ) -> Result<(), String> {
        let mut now = false;
        self.change(|s| {
            let flag = pick(s);
            *flag = !*flag;
            now = *flag;
        })?;
        self.say(format!("{what} {}", if now { "on" } else { "off" }));
        Ok(())
    }

    /// Runs a command; problems come back to be said.
    fn command(&mut self, command: Command, named: Option<&str>) -> Result<(), String> {
        match command {
            Command::Help => {
                let keys: Vec<String> = self
                    .settings
                    .bindings()
                    .iter()
                    .map(|(key, c)| {
                        let key = match key {
                            '?' => "question mark".to_string(),
                            '-' => "minus".into(),
                            '=' => "equals".into(),
                            ',' => "comma".into(),
                            '.' => "full stop".into(),
                            k => k.to_uppercase().to_string(),
                        };
                        format!("{key}: {}", c.about())
                    })
                    .collect();
                let leader = self.settings.leader.replace('+', " ");
                self.say(format!("Press {leader}, then: {}.", keys.join(". ")));
            }
            Command::Where => {
                let (window, title, area) = self.window(named)?;
                let focus = if named.is_some() {
                    let (_, lines) = self.read(window)?;
                    lines
                        .into_iter()
                        .find(|l| l.node.flags.has(Flags::FOCUSED))
                        .map(|l| l.node)
                } else {
                    self.walker.focused().ok()
                };
                let title = if title.is_empty() {
                    "a window with no title".into()
                } else {
                    title
                };
                let text = match focus {
                    Some(n)
                        if !matches!(n.role, Role::Window | Role::Dialog | Role::Pane)
                            && !n.rect.is_empty() =>
                    {
                        format!(
                            "{title}. {}, {}.",
                            words::control(&n),
                            words::place(n.rect, area)
                        )
                    }
                    _ => format!("{title}. No control is in use."),
                };
                self.say(text);
            }
            Command::Read => {
                let (window, title, _) = self.window(named)?;
                let (_, lines) = self.read(window)?;
                let text = format!(
                    "{} {}",
                    words::summary(&title, &lines),
                    words::reading(&lines, MOST_SAID)
                );
                self.say(text);
            }
            Command::Sounds => {
                let (window, title, area) = self.window(named)?;
                let (_, lines) = self.read(window)?;
                let notes = sound::sweep(&lines, area);
                let summary = words::summary(&title, &lines);
                self.hush();
                let length = self.play(&notes);
                if self.silent {
                    self.say(format!("{} notes. {summary}", notes.len()));
                } else {
                    self.last_said.clone_from(&summary);
                    self.later = Some((Instant::now() + length, summary));
                }
            }
            Command::Pointer => {
                let (x, y) = follow::pointer();
                let node = self
                    .walker
                    .at(POINT { x, y })
                    .map_err(|_| "Nothing readable is under the pointer.".to_string())?;
                let (_, _, area) = describe_window();
                self.play(&[sound::note(node.rect, node.role, area)]);
                self.say(words::control(&node));
            }
            Command::Ocr => {
                let (window, ..) = self.window(named)?;
                let shot = capture::window(win::handle(window as _))?;
                let mut lines = ocr::read(&shot)?;
                lines.sort_by_key(|(_, r)| (r.y / 12, r.x));
                let text: Vec<String> = lines.into_iter().map(|(t, _)| t).collect();
                let text: String = text.join(". ").chars().take(MOST_SAID).collect();
                self.say(if text.is_empty() {
                    "No text found in the picture.".into()
                } else {
                    text
                });
            }
            Command::Hints => {
                let count = self.find_targets(named)?;
                if count == 0 {
                    return Err("Nothing to press here.".into());
                }
                let labels = point::labels(count);
                if self.silent {
                    let list: Vec<String> = labels
                        .iter()
                        .zip(&self.targets)
                        .map(|(l, t)| format!("{l} {}", words::control(&t.node)))
                        .collect();
                    self.say(list.join(". "));
                    return Ok(());
                }
                self.enter(Layer::Hints {
                    labels,
                    typed: String::new(),
                });
            }
            Command::Grid => {
                let (x, y) = follow::pointer();
                self.grid = Some(Grid::new(overlay::monitor_at(x, y)));
                self.enter(Layer::Grid);
            }
            Command::Scan => self.start_scan(named)?,
            Command::Ask => {
                if self.silent {
                    return Err("There is nobody to ask.".into());
                }
                let (window, words) = self.vocabulary(named)?;
                let events = self.events.clone();
                std::thread::spawn(move || {
                    let _ = crate::init();
                    let answer = ask::ask();
                    crate::focus::bring_forward(win::handle(window as _));
                    if let Some(text) = answer {
                        let _ = events.send(Event::Wished(Ok(words.understand(&text)), window));
                    }
                });
            }
            Command::Selection => {
                let text = self
                    .walker
                    .selected()
                    .filter(|t| !t.trim().is_empty())
                    .ok_or("Nothing is selected, or this app does not say.")?;
                // As it stands: every sign may matter.
                self.say(words::at_most(&text, MOST_SAID * 4));
            }
            Command::Dictate => self.dictate(named)?,
            Command::Assistant => {
                if self.settings.assistant == Assistant::None {
                    return Err("No assistant is chosen yet. See the access guide.".into());
                }
                if self.asking.is_some() {
                    return Err(BUSY.into());
                }
                let (window, ..) = self.window(named)?;
                self.microphone(move |events, stop| {
                    let said = listen::question(&listen::From::Microphone, LISTENS, stop);
                    if !stop.load(SeqCst) {
                        let _ = events.send(Event::Asked(said, window));
                    }
                })?;
            }
            Command::Talk => {
                let (window, words) = self.vocabulary(named)?;
                self.microphone(move |events, stop| {
                    let heard = listen::listen(&listen::From::Microphone, &words, LISTENS, stop)
                        .map(|said| said.and_then(|s| words.understand(&s)));
                    if !stop.load(SeqCst) {
                        let _ = events.send(Event::Wished(heard, window));
                    }
                })?;
            }
            Command::SpeakFocus => {
                self.toggle("Speaking the control in use", |s| &mut s.speak_focus)?;
            }
            Command::SoundFocus => {
                self.toggle("Notes for the control in use", |s| &mut s.sound_focus)?;
            }
            Command::RingFocus => {
                self.toggle("The ring", |s| &mut s.ring_focus)?;
            }
            Command::Crosshair => self.toggle("The crosshair", |s| &mut s.crosshair)?,
            Command::Dwell => self.toggle("Clicking by holding still", |s| &mut s.dwell)?,
            Command::DeepBlacks => self.toggle("Deeper blacks", |s| &mut s.deep_blacks)?,
            Command::Filter => {
                self.change(|s| s.filter = s.filter.next())?;
                self.say(self.settings.filter.title());
            }
            Command::Weaker | Command::Stronger => {
                self.change(|s| {
                    s.strength = if command == Command::Weaker {
                        s.strength.saturating_sub(10).max(10)
                    } else {
                        (s.strength + 10).min(100)
                    };
                })?;
                self.say(format!("Filter at {} percent", self.settings.strength));
            }
            Command::Slower | Command::Faster => {
                let by = if command == Command::Slower { -1 } else { 1 };
                self.change(|s| s.speed = (s.speed + by).clamp(-10, 10))?;
                self.say(format!("Voice speed {}", self.settings.speed));
            }
            Command::Hush => {
                self.hush();
                self.close_microphone();
                if let Some(asking) = &self.asking {
                    asking.stop.store(true, SeqCst);
                }
                if let Some(watch) = &self.alerts {
                    watch.dismiss_all();
                }
            }
            Command::Repeat => {
                let text = self.last_said.clone();
                self.say(if text.is_empty() {
                    "Nothing has been said yet.".into()
                } else {
                    text
                });
            }
            Command::Captions => {
                if self.silent {
                    return Err("There is nobody to show captions to.".into());
                }
                let done = hearing::open_captions().inspect_err(|problem| {
                    banner::send(banner::Order::Notice {
                        text: problem.clone(),
                    });
                })?;
                self.show_and_say(done);
            }
            Command::Alerts => {
                let mut now = false;
                self.change(|s| {
                    s.alerts = !s.alerts;
                    now = s.alerts;
                })?;
                self.show_and_say(match (now, self.settings.on) {
                    (false, _) => "Attention cards off",
                    (true, true) => "Attention cards on",
                    (true, false) => "Attention cards on. They start with the access tools.",
                });
            }
            Command::Changed | Command::Resume => {
                let text = self.recent(command);
                self.say(words::at_most(&text, MOST_SAID));
            }
        }
        Ok(())
    }

    /// The receipt, or where the person was.
    fn recent(&self, what: Command) -> String {
        let ledger = self.ledger.lock().unwrap_or_else(PoisonError::into_inner);
        if what == Command::Resume {
            ledger.resume(Instant::now())
        } else {
            ledger.receipt(Instant::now())
        }
    }

    /// Opens the microphone for `listen`, after the sound that says so.
    fn microphone(
        &mut self,
        listen: impl FnOnce(&Sender<Event>, &AtomicBool) + Send + 'static,
    ) -> Result<(), String> {
        if self.silent {
            return Err("There is nobody to listen to.".into());
        }
        self.close_microphone();
        self.hush();
        let stop = Arc::new(AtomicBool::new(false));
        self.listening = Some(Arc::clone(&stop));
        let sounds = self.play(&sound::signal(Signal::Open));
        let events = self.events.clone();
        let (open, pulse) = (Arc::clone(&self.microphones), Arc::clone(&self.pulse));
        open.fetch_add(1, SeqCst);
        note(&pulse, |p| p.listening = true);
        std::thread::spawn(move || {
            let _ = crate::init();
            // Or the first thing heard is the signal to speak.
            std::thread::sleep(sounds);
            listen(&events, &stop);
            let last = open.fetch_sub(1, SeqCst) == 1;
            note(&pulse, |p| p.listening = !last);
        });
        Ok(())
    }

    fn dictate(&mut self, named: Option<&str>) -> Result<(), String> {
        if self.silent {
            return Err("There is nobody to listen to.".into());
        }
        if self.settings.dictation == Dictation::Windows {
            self.hush();
            return follow::voice_typing();
        }
        let (window, ..) = self.window(named)?;
        self.dictations += 1;
        let number = self.dictations;
        self.microphone(move |events, stop| {
            let ended = listen::hear(
                &listen::From::Microphone,
                &listen::For::Dictation,
                DICTATION_WAITS,
                stop,
                |said| {
                    if let Some(said) = said {
                        events.send(Event::Dictated(number, said)).ok()?;
                    }
                    Some(DICTATION_WAITS)
                },
            );
            let _ = events.send(Event::Ended(number, ended));
        })?;
        let (write, writing) = mpsc::channel::<Value>();
        let (events, wish) = (self.events.clone(), Arc::clone(&self.wish));
        std::thread::spawn(move || {
            for what in writing {
                // In another window it would land where nobody expects it.
                let here = win::foreground() as isize == window;
                let done = if here {
                    wish(what, window)
                } else {
                    MOVED.into()
                };
                if !(done.starts_with("Typed") || done.starts_with("Pressed")) {
                    let _ = events.send(Event::Ended(number, Err(done)));
                    return;
                }
            }
        });
        self.dictating = Some(Dictating {
            number,
            write,
            begun: false,
        });
        Ok(())
    }

    /// Stops listening, whatever for.
    fn close_microphone(&mut self) {
        self.dictating = None;
        if let Some(listening) = self.listening.take() {
            listening.store(true, SeqCst);
        }
    }

    fn write_down(&mut self, number: u32, said: &str) {
        for part in dictated(said) {
            let Some(d) = self.dictating.as_mut().filter(|d| d.number == number) else {
                return;
            };
            let what = match part {
                Dictated::Stop => {
                    self.close_microphone();
                    self.signal(Signal::Close);
                    self.say("Dictation has stopped.");
                    return;
                }
                Dictated::Write(text) => {
                    let begun = std::mem::replace(&mut d.begun, true);
                    let apart = begun && !text.starts_with(['.', ',', '?', '!', ';', ':']);
                    let space = if apart { " " } else { "" };
                    json!({"action": "type", "text": format!("{space}{text}")})
                }
                Dictated::Sign(sign) => json!({"action": "type", "text": sign}),
                Dictated::Press(key) => {
                    d.begun &= key != "shift+enter";
                    json!({"action": "press", "target": key})
                }
            };
            let _ = d.write.send(what);
        }
    }

    /// Hands a question to the assistant.
    fn consult(&mut self, question: &str, window: isize) {
        match self.put(question, window, None) {
            // Said back, because it may have been misheard.
            Ok(()) => self.tell(format!("Asking: {question}")),
            Err(problem) => self.say(problem),
        }
    }

    /// Starts the assistant on a question.
    fn put(
        &mut self,
        question: &str,
        window: isize,
        chat: Option<Sender<Result<String, String>>>,
    ) -> Result<(), String> {
        // Two at once could not both be stopped, or keep one conversation.
        if self.asking.is_some() {
            return Err(BUSY.into());
        }
        let title = win::info(window as _).map_or(String::new(), |i| i.title);
        let home = self.file.parent().unwrap_or(Path::new(".")).to_path_buf();
        let ctl = std::env::current_exe()
            .unwrap_or_default()
            .with_file_name("mochictl.exe");
        // Without it the assistant would answer, but see and do nothing.
        if !ctl.is_file() {
            return Err("CoMochi is not installed properly: mochictl is missing.".into());
        }
        let assistant = self.settings.assistant;
        let job = self
            .talk
            .job(assistant, question, &title, &home, &ctl, chat.is_some())?;
        self.ledger
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .asked(question, Instant::now());
        let stop = Arc::new(AtomicBool::new(false));
        let (events, theirs) = (self.events.clone(), Arc::clone(&stop));
        std::thread::spawn(move || {
            let _ = events.send(Event::Answered(assistant::run(&job, &theirs)));
        });
        self.asking = Some(Asking {
            stop,
            ticked: Instant::now(),
            question: question.to_string(),
            chat,
        });
        Ok(())
    }

    fn answered(&mut self, answer: Result<Option<String>, String>) {
        let (asked, chat) = self
            .asking
            .take()
            .map_or_else(Default::default, |a| (a.question, a.chat));
        match &answer {
            Ok(Some(text)) => self.talk.answered(&asked, text),
            Ok(None) => {}
            Err(_) => self.talk.forget(),
        }
        if let Some(chat) = chat {
            let _ = chat.send(answer.and_then(|text| text.ok_or("Stopped.".into())));
            return;
        }
        match answer {
            Ok(Some(text)) => self.tell(words::aloud(&text, MOST_SAID)),
            Ok(None) => self.signal(Signal::Close),
            Err(problem) => {
                self.signal(Signal::Unknown);
                self.tell(problem);
            }
        }
    }

    /// What can be said about a window now, typed or aloud.
    fn vocabulary(&self, named: Option<&str>) -> Result<(isize, Vocabulary), String> {
        let (window, ..) = self.window(named)?;
        // A window that cannot be read still leaves the fixed phrases.
        let lines = self.read(window).map(|(_, l)| l).unwrap_or_default();
        Ok((window, Vocabulary::of(&lines)))
    }

    fn start_scan(&mut self, named: Option<&str>) -> Result<(), String> {
        let count = self.find_targets(named)?;
        if count == 0 {
            self.leave();
            return Err("Nothing to press here.".into());
        }
        self.scan = Some(Scan::new(count));
        self.scan_at = Instant::now();
        self.enter(Layer::Scan);
        Ok(())
    }

    /// Runs a command the person gave, telling them of any problem.
    fn obey(&mut self, command: Command) {
        if let Err(problem) = self.command(command, None) {
            self.signal(Signal::Unknown);
            self.say(problem);
        }
    }

    fn move_pointer(&mut self) {
        if let Some(grid) = &self.grid {
            let (x, y) = grid.centre();
            follow::move_to((x, y));
        }
        self.draw();
    }

    fn key(&mut self, key: Key) {
        self.touched = Instant::now();
        // Any key cuts speech short: nobody has to hear the end.
        self.hush();
        let meaning = self.layer.key(key, &self.settings.bindings());
        match meaning {
            Meaning::Nothing => {}
            Meaning::Leave => {
                self.leave();
                self.signal(Signal::Close);
            }
            Meaning::Unknown => self.signal(Signal::Unknown),
            Meaning::Run(command) => {
                self.enter(Layer::Off);
                self.obey(command);
            }
            Meaning::Narrowed(_) => self.draw(),
            Meaning::Hint(at) => {
                self.enter(Layer::Off);
                self.press(at);
                self.targets.clear();
            }
            Meaning::Part(c) => {
                if self.grid.as_mut().is_some_and(|g| g.key(c)) {
                    self.move_pointer();
                } else {
                    self.signal(Signal::Unknown);
                }
            }
            Meaning::Nudge(x, y) => {
                if let Some(grid) = &mut self.grid {
                    grid.nudge(x, y);
                }
                self.move_pointer();
            }
            Meaning::PartBack => {
                if let Some(grid) = &mut self.grid {
                    grid.back();
                }
                self.move_pointer();
            }
            Meaning::Click | Meaning::RightClick | Meaning::DoubleClick => {
                self.leave();
                // The marks have to be gone from under the pointer first.
                std::thread::sleep(Duration::from_millis(40));
                follow::click(
                    meaning == Meaning::RightClick,
                    if meaning == Meaning::DoubleClick {
                        2
                    } else {
                        1
                    },
                );
            }
            Meaning::Switch => self.switch(),
        }
    }

    fn switch(&mut self) {
        let Some(scan) = &mut self.scan else { return };
        self.scan_at = Instant::now();
        match scan.press() {
            Scanned::Chose(at) => {
                self.scan = None;
                self.press(at);
                self.draw();
                self.rescan = Some(Instant::now() + Duration::from_millis(900));
            }
            _ => {
                self.signal(Signal::Pressed);
                self.draw();
            }
        }
    }

    fn step_scan(&mut self) {
        if self.rescan.is_some_and(|t| Instant::now() >= t) {
            self.rescan = None;
            if self.start_scan(None).is_err() {
                self.leave();
            }
            return;
        }
        let Some(scan) = &mut self.scan else { return };
        if self.scan_at.elapsed() < Duration::from_millis(u64::from(self.settings.scan_ms)) {
            return;
        }
        self.scan_at = Instant::now();
        let now = scan.step();
        match now {
            Scanned::Lit(a, b) => {
                // One thing at a time can be named; groups only tick.
                if b - a == 1 && self.settings.speak_focus {
                    let name = words::control(&self.targets[a].node);
                    self.say(name);
                } else {
                    self.signal(Signal::Step);
                }
                self.draw();
            }
            _ => {
                self.leave();
                self.signal(Signal::Close);
            }
        }
    }

    fn focus_changed(&mut self, node: Node) {
        let same = self
            .focused
            .as_ref()
            .is_some_and(|f| f.key == node.key && f.name == node.name && f.rect == node.rect);
        if same {
            return;
        }
        let (_, _, area) = describe_window();
        if self.settings.sound_focus {
            self.play(&[sound::note(node.rect, node.role, area)]);
        }
        // Their screen reader already says this.
        // While dictating, the microphone would hear it and write it down.
        if self.settings.speak_focus && !speech::screen_reader() && self.dictating.is_none() {
            self.say(words::control(&node));
        }
        self.focused = Some(node);
        if self.settings.ring_focus {
            self.draw();
        }
    }

    fn set(&mut self, name: &str, value: &str) -> Result<String, String> {
        let name = name.trim().to_ascii_lowercase().replace('-', "_");
        let number = || {
            value
                .trim()
                .parse::<i32>()
                .map_err(|_| format!("{value} is not a number"))
        };
        let key = || -> Result<String, String> {
            act::keys::parse(value)
                .filter(|k| k.key != 0)
                .map(|_| value.trim().to_ascii_lowercase())
                .ok_or_else(|| format!("{value} is not a key; try ctrl+alt+enter or f9"))
        };
        match name.as_str() {
            "on" => {
                let on = yes(value)?;
                self.change(|s| s.on = on)?;
                if !on {
                    self.leave();
                }
            }
            "leader" => {
                let key = key()?;
                if !key.contains('+') {
                    return Err("the leader needs Ctrl, Alt or Shift with it".into());
                }
                self.change(|s| s.leader = key)?;
            }
            "switch" => {
                let key = if value.trim() == "none" {
                    None
                } else {
                    Some(key()?)
                };
                self.change(|s| s.switch = key)?;
            }
            "dwell_ms" => {
                let v = number()?.clamp(300, 10_000) as u32;
                self.change(|s| s.dwell_ms = v)?;
            }
            "scan_ms" => {
                let v = number()?.clamp(300, 10_000) as u32;
                self.change(|s| s.scan_ms = v)?;
            }
            "strength" => {
                let v = number()?.clamp(10, 100) as u8;
                self.change(|s| s.strength = v)?;
            }
            "speed" => {
                let v = number()?.clamp(-10, 10);
                self.change(|s| s.speed = v)?;
            }
            "voice" => {
                let wanted = value.trim();
                let wanted = if wanted == "default" { "" } else { wanted };
                if !wanted.is_empty() {
                    let part = wanted.to_lowercase();
                    let names: Vec<String> = speech::voices().into_iter().map(|v| v.0).collect();
                    if !names.iter().any(|n| n.to_lowercase().contains(&part)) {
                        return Err(format!("no voice {value}; there are: {}", names.join("; ")));
                    }
                }
                let wanted = wanted.to_string();
                self.change(|s| s.voice = wanted)?;
            }
            "dictation" => {
                let wanted = serde_json::from_value(json!(value.trim().to_ascii_lowercase()))
                    .map_err(|_| "windows or offline")?;
                self.change(|s| s.dictation = wanted)?;
            }
            "assistant" => {
                let wanted = serde_json::from_value(json!(value.trim().to_ascii_lowercase()))
                    .map_err(|_| "claude, codex, local, online, other or none")?;
                self.change(|s| s.assistant = wanted)?;
                self.talk.forget();
            }
            "filter" => {
                let wanted = value.trim().to_ascii_lowercase().replace(['-', ' '], "_");
                let filter = serde_json::from_value(serde_json::Value::String(wanted))
                    .map_err(|_| format!("no filter is called {value}"))?;
                self.change(|s| s.filter = filter)?;
            }
            "speak_focus" => {
                let v = yes(value)?;
                self.change(|s| s.speak_focus = v)?;
            }
            "sound_focus" => {
                let v = yes(value)?;
                self.change(|s| s.sound_focus = v)?;
            }
            "ring_focus" => {
                let v = yes(value)?;
                self.change(|s| s.ring_focus = v)?;
            }
            "crosshair" => {
                let v = yes(value)?;
                self.change(|s| s.crosshair = v)?;
            }
            "dwell" => {
                let v = yes(value)?;
                self.change(|s| s.dwell = v)?;
            }
            "deep_blacks" => {
                let v = yes(value)?;
                self.change(|s| s.deep_blacks = v)?;
            }
            "alerts" => {
                let v = yes(value)?;
                self.change(|s| s.alerts = v)?;
            }
            "alert_every_s" => {
                let v = number()?.clamp(15, 600) as u32;
                self.change(|s| s.alert_every_s = v)?;
            }
            other => {
                // Anything else is a command to give another key.
                let command = Command::named(other).ok_or_else(|| format!("no setting {other}"))?;
                let mut chars = value.trim().chars();
                let (Some(key), None) = (chars.next(), chars.next()) else {
                    return Err("one letter, digit or sign".into());
                };
                self.change(|s| {
                    s.keys.insert(command, key.to_ascii_lowercase());
                })?;
            }
        }
        let trouble = self.trouble.take();
        let but = trouble.map_or(String::new(), |t| format!("\nnot everything works: {t}"));
        Ok(format!("{name}: {}{but}", value.trim()))
    }

    fn save(&self, file: &Path, named: Option<&str>) -> Result<String, String> {
        let (window, _, area) = self.window(named)?;
        let (_, lines) = self.read(window)?;
        let notes = sound::sweep(&lines, area);
        std::fs::OpenOptions::new()
            .write(true)
            // Never over something that is there.
            .create_new(true)
            .open(file)
            .and_then(|mut f| {
                std::io::Write::write_all(&mut f, &sound::wav(&sound::render(&notes)))
            })
            .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
        Ok(format!("{} notes in {}", notes.len(), file.display()))
    }

    fn status(&self) -> String {
        let s = &self.settings;
        let mut lines = vec![format!(
            "access tools: {} (leader {}{})",
            if s.on { "on" } else { "off" },
            s.leader,
            s.switch
                .as_ref()
                .map_or(String::new(), |k| format!(", switch {k}"))
        )];
        let running: Vec<&str> = [
            (s.speak_focus, "speaking"),
            (s.sound_focus, "notes"),
            (s.ring_focus, "ring"),
            (s.crosshair, "crosshair"),
            (s.dwell, "dwell"),
            (s.deep_blacks, "deeper blacks"),
            (s.alerts, "attention cards"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect();
        if !running.is_empty() {
            lines.push(format!("running: {}", running.join(", ")));
        }
        if s.filter != colour::Filter::None {
            lines.push(format!("filter: {} {}%", s.filter.title(), s.strength));
        }
        let word = |v: Value| v.as_str().unwrap_or_default().to_string();
        lines.push(format!(
            "voice: {}; dictation: {}; assistant: {}",
            if s.voice.is_empty() {
                "default"
            } else {
                &s.voice
            },
            word(json!(s.dictation)),
            word(json!(s.assistant)),
        ));
        for (key, command) in s.bindings() {
            lines.push(format!("{key}  {}: {}", command.word(), command.about()));
        }
        lines.join("\n")
    }

    /// How long until something has to happen by itself.
    fn wake(&self) -> Duration {
        if self.focus.is_some() || self.later.is_some() || self.layer != Layer::Off {
            Duration::from_millis(25)
        } else if self.settings.on || self.voice.is_some() || self.asking.is_some() {
            Duration::from_secs(1)
        } else {
            Duration::from_secs(60)
        }
    }

    fn run(&mut self, inbox: &Receiver<Event>) {
        loop {
            match inbox.recv_timeout(self.wake()) {
                Ok(Event::Key(key)) => self.key(key),
                Ok(Event::Leader) => {
                    self.hush();
                    self.close_microphone();
                    if self.layer == Layer::Off {
                        self.enter(Layer::Command);
                        self.signal(Signal::Open);
                    } else {
                        self.leave();
                        self.signal(Signal::Close);
                    }
                }
                Ok(Event::Switch) => {
                    if self.layer == Layer::Scan {
                        self.switch();
                    } else {
                        self.obey(Command::Scan);
                    }
                }
                Ok(Event::Focus(node)) => self.focus = Some((node, Instant::now())),
                Ok(Event::Run(command, named, reply)) => {
                    self.last_said.clear();
                    let done = self.command(command, named.as_deref());
                    // What a window says stays with the person, except where
                    // nothing was said aloud.
                    let _ = reply.send(done.map(|()| {
                        if self.silent {
                            self.last_said.clone()
                        } else {
                            "done".into()
                        }
                    }));
                }
                Ok(Event::Set(name, value, reply)) => {
                    let _ = reply.send(self.set(&name, &value));
                }
                Ok(Event::Save(file, named, reply)) => {
                    let _ = reply.send(self.save(&file, named.as_deref()));
                }
                Ok(Event::Status(reply)) => {
                    let _ = reply.send(Ok(self.status()));
                }
                Ok(Event::Recent(what, reply)) => {
                    let _ = reply.send(Ok(self.recent(what)));
                }
                Ok(Event::Said(text)) => self.say(text),
                Ok(Event::Asked(heard, window)) => match heard {
                    Ok(Some(question)) => self.consult(&question, window),
                    Ok(None) => {
                        self.signal(Signal::Unknown);
                        self.say("I did not catch that.");
                    }
                    Err(problem) => self.say(problem),
                },
                Ok(Event::Answered(answer)) => self.answered(answer),
                Ok(Event::Chat(question, reply)) => {
                    // Asked from CoMochi's own window: what is meant is the one
                    // the person was in before it.
                    let window = win::list()
                        .into_iter()
                        .find(|w| !w.minimized && w.app != "comochi-desktop.exe")
                        .map_or(0, |w| w.id as isize);
                    if let Err(problem) = self.put(&question, window, Some(reply.clone())) {
                        let _ = reply.send(Err(problem));
                    }
                }
                Ok(Event::Dictated(number, said)) => self.write_down(number, &said),
                Ok(Event::Ended(number, how)) => {
                    let current = self.dictating.as_ref().is_some_and(|d| d.number == number);
                    if current {
                        self.close_microphone();
                        self.signal(Signal::Close);
                        self.say(how.err().unwrap_or("Dictation has stopped.".into()));
                    }
                }
                Ok(Event::Wished(heard, window)) => match heard {
                    Ok(Some(Heard::Command(command))) => self.obey(command),
                    Ok(Some(Heard::Ask(question))) => self.consult(&question, window),
                    Ok(Some(Heard::Do(what))) => {
                        self.signal(Signal::Pressed);
                        let (events, wish) = (self.events.clone(), Arc::clone(&self.wish));
                        std::thread::spawn(move || {
                            let _ = events.send(Event::Said(wish(what, window)));
                        });
                    }
                    Ok(None) => {
                        self.signal(Signal::Unknown);
                        self.say("I did not catch that.");
                    }
                    Err(problem) => self.say(problem),
                },
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.by_itself();
            let thinking = self.asking.is_some();
            note(&self.pulse, |p| p.thinking = thinking);
        }
    }

    fn by_itself(&mut self) {
        if self
            .focus
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() >= FOCUS_SETTLES)
        {
            if let Some((node, _)) = self.focus.take() {
                self.focus_changed(node);
            }
        }
        if self
            .later
            .as_ref()
            .is_some_and(|(at, _)| Instant::now() >= *at)
        {
            if let Some((_, text)) = self.later.take() {
                self.say(text);
            }
        }
        // Someone who cannot see it needs to hear that it is still at work. The
        // chat shows it.
        if let Some(asking) = self.asking.as_mut().filter(|a| a.chat.is_none()) {
            if asking.ticked.elapsed() >= STILL_AT_IT {
                asking.ticked = Instant::now();
                self.signal(Signal::Step);
            }
        }
        if self.layer == Layer::Scan {
            self.step_scan();
        }
        if self.layer == Layer::Command && !self.sheet && self.touched.elapsed() >= CHEAT_SHEET {
            self.sheet = true;
            self.draw();
        }
        if self
            .layer
            .patience()
            .is_some_and(|p| self.touched.elapsed() >= p)
        {
            self.leave();
            self.signal(Signal::Close);
        }
        // HDR turned on or off, or its brightness moved.
        let tinted = self.settings.on
            && (self.settings.filter != colour::Filter::None || self.settings.deep_blacks);
        if tinted && !self.silent && self.white_at.elapsed() >= Duration::from_secs(5) {
            self.white_at = Instant::now();
            if (white::level() - self.white).abs() > 0.01 {
                let _ = self.tint();
            }
        }
        self.player.tick();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::OURS;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        VIRTUAL_KEY,
    };

    /// A key Windows leaves unassigned.
    const UNUSED: u16 = 0xE8;

    fn send(mark: usize, up: bool) {
        let key = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(UNUSED),
                    dwFlags: if up {
                        KEYEVENTF_KEYUP
                    } else {
                        Default::default()
                    },
                    dwExtraInfo: mark,
                    ..Default::default()
                },
            },
        };
        unsafe { SendInput(&[key], std::mem::size_of::<INPUT>() as i32) };
        std::thread::sleep(Duration::from_millis(30));
    }

    /// Presses the key; whether other programs saw it, and whether the layer did.
    fn press(mark: usize, inbox: &Receiver<Event>) -> (bool, bool) {
        let _ = inbox.try_iter().count();
        send(mark, false);
        let seen = unsafe { GetAsyncKeyState(i32::from(UNUSED)) } < 0;
        send(mark, true);
        let told = inbox
            .try_iter()
            .any(|e| matches!(e, Event::Key(Key::Other)));
        (seen, told)
    }

    fn quiet_tools() -> Tools {
        let _ = crate::init();
        let file = std::env::temp_dir()
            .join("comochi-no-such-folder")
            .join(FILE);
        let wish: Wish = Arc::new(|_, _| String::new());
        Tools::new(file, true, wish, mpsc::channel().0, Arc::default()).unwrap()
    }

    #[test]
    fn one_question_at_a_time_and_q_stops_it() {
        let mut tools = quiet_tools();
        let (working, open) = (Arc::new(AtomicBool::new(false)), Arc::default());
        tools.asking = Some(Asking {
            stop: Arc::clone(&working),
            ticked: Instant::now(),
            question: String::new(),
            chat: None,
        });
        tools.listening = Some(Arc::clone(&open));
        // Typed, or heard while the first was being asked.
        tools.consult("another", 0);
        assert_eq!(tools.last_said, BUSY);
        assert!(!working.load(SeqCst));
        tools.command(Command::Hush, None).unwrap();
        assert!(working.load(SeqCst), "the first one can still be stopped");
        assert!(open.load(SeqCst), "the microphone closes");
    }

    #[test]
    fn a_chat_gets_the_whole_answer_and_nothing_is_said() {
        let mut tools = quiet_tools();
        let long = "Line one.\n\n**Two** -5.".repeat(400);
        for (answer, expected) in [
            (Ok(Some(long.clone())), Ok(long)),
            (Ok(None), Err("Stopped.".to_string())),
            (Err("no".to_string()), Err("no".to_string())),
        ] {
            let (chat, reply) = mpsc::channel();
            tools.asking = Some(Asking {
                stop: Arc::default(),
                ticked: Instant::now(),
                question: String::new(),
                chat: Some(chat),
            });
            assert_eq!(tools.put("another", 0, None), Err(BUSY.into()));
            tools.answered(answer);
            assert_eq!(reply.recv().unwrap(), expected);
        }
        assert_eq!(tools.last_said, "");
        assert_eq!(tools.pulse.lock().unwrap().told, 0);
        // No assistant is chosen.
        assert!(tools.put("hi", 0, None).is_err());
    }

    #[test]
    fn dictation_is_written_in_order_until_stopped() {
        let mut tools = quiet_tools();
        let (write, written) = mpsc::channel();
        tools.dictating = Some(Dictating {
            number: 2,
            write,
            begun: false,
        });
        tools.write_down(1, "from an earlier one");
        for said in [
            "Hello",
            "world",
            "comma",
            "it works",
            "new line",
            "Bye",
            "stop dictation",
        ] {
            tools.write_down(2, said);
        }
        tools.write_down(2, "after the end");
        let written: Vec<String> = written
            .iter()
            .map(|w| w["text"].as_str().or(w["target"].as_str()).unwrap().into())
            .collect();
        let expected = ["Hello", " world", ",", " it works", "shift+enter", "Bye"];
        assert_eq!(written, expected);
    }

    /// The real hook, for a fraction of a second.
    fn keys_are_taken_only_while_captured(keys: &Keys, inbox: &Receiver<Event>) {
        assert_eq!(press(0, inbox), (true, false), "before");
        keys.capture(true);
        std::thread::sleep(Duration::from_millis(60));
        let during = press(0, inbox);
        let ours = press(OURS, inbox);
        keys.capture(false);
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(
            during,
            (false, true),
            "an on-screen keyboard's key is taken"
        );
        assert_eq!(ours, (true, false), "CoMochi's own keys pass");
        assert_eq!(press(0, inbox), (true, false), "after");
    }

    #[test]
    fn the_live_parts_start_and_stop() {
        let _ = crate::init();
        let _turn = crate::input::turn();
        let (events, inbox) = mpsc::channel();
        // Keys nobody has: F23 and F24 are on no ordinary keyboard.
        let keys = Keys::start(events.clone()).unwrap();
        let (leader, switch) = ("ctrl+alt+shift+f23", "ctrl+alt+shift+f24");
        keys.shortcuts(Some(leader), Some(switch)).unwrap();
        // Setting them again replaces them, rather than finding them taken.
        keys.shortcuts(Some(leader), None).unwrap();
        assert!(keys.shortcuts(Some("not a key"), None).is_err());

        keys_are_taken_only_while_captured(&keys, &inbox);

        let walker = Walker::new().unwrap();
        let handler: IUIAutomationFocusChangedEventHandler = FocusWatch(events).into();
        walker.watch_focus(&handler).unwrap();
        walker.unwatch_focus(&handler);

        // Half a second of nothing, twice: the second replaces the first.
        let mut player = Player::default();
        let quiet = || vec![0i16; sound::RATE as usize];
        match player.play(quiet()) {
            Ok(length) => {
                assert_eq!(length, Duration::from_millis(500));
                player.play(quiet()).unwrap();
            }
            Err(e) => eprintln!("skipped: {e}"),
        }
    }
}
