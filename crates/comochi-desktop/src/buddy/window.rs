//! The window the mochi lives in: moving, clicking, what it says, and when to
//! draw. It never takes the keyboard, and lets clicks through around the mochi.

use super::brain::{self, Act, Cue, Did};
use super::glow::Glow;
use super::perch::{area, perch, words_from, Area, Page};
use super::pose::{self, Mood, Pose};
use super::travel::{Spring, Trip};
use super::{arrange, choices, settings::Settings, Bubble, Layout, Scene, Shown, EDGE, TAIL};
use crate::tray::menu::{self, Choice};
use comochi_core::access::Assistant;
use comochi_ipc::{connect_or_start, Client};
use comochi_proto::{method, Pulse};
use comochi_win::buddy::{CLASS, MAKE_WAY};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{w, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetLastInputInfo, ReleaseCapture, SetCapture, LASTINPUTINFO, VK_LBUTTON,
};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::*;

const SESSION: &str = "buddy";
const DRAW: usize = 1;
/// The daemon said something new.
const NEWS: u32 = WM_APP + 1;
const HIDE: u32 = WM_APP + 2;
/// A new size: the width is in wParam.
const RESIZE: u32 = WM_APP + 3;
/// There is something new to show from the helper.
const CUE: u32 = WM_APP + 4;
/// Called with the keyboard while it was already there.
const KEYBOARD: u32 = WM_APP + 5;
/// The person wants to say something.
const SPEAK: u32 = WM_APP + 6;

/// The body's width in ordinary (96 per inch) pixels, by size.
pub const SIZES: [(&str, u32); 4] = [
    ("Small", 80),
    ("Medium", 120),
    ("Large", 180),
    ("Extra large", 260),
];
const ASLEEP_AFTER: Duration = Duration::from_secs(180);
/// After this long nobody is there to see it breathe.
const STILL_AFTER: Duration = Duration::from_secs(900);
/// How long it stays out of an agent's way after the last time it was asked.
const OUT_OF_THE_WAY: Duration = Duration::from_millis(2500);
const HAPPY_FOR: Duration = Duration::from_millis(2200);
/// Words about an agent starting come up at most this often.
const AGENT_NEWS: Duration = Duration::from_secs(120);
/// The pointer has to move this far before a press is a drag.
const DRAG: i32 = 4;
const LONGEST_WORDS: usize = 420;

/// The one on screen, if any.
static WINDOW: AtomicIsize = AtomicIsize::new(0);
/// Its width now, for the tray icon's menu.
static WIDTH: AtomicU32 = AtomicU32::new(0);
/// What the helper wants shown, in order.
static CUES: Mutex<Vec<Cue>> = Mutex::new(Vec::new());
/// How the person has just chosen to be helped.
static WAYS: Mutex<Option<brain::Ways>> = Mutex::new(None);
/// To tell the helper what the person did, while it is helping.
static HELPER: Mutex<Option<Sender<Did>>> = Mutex::new(None);
/// The window it is helping with.
static WITH: AtomicIsize = AtomicIsize::new(0);
/// It was called with the keyboard: speak, and give its buttons the keyboard.
static BY_KEY: AtomicBool = AtomicBool::new(false);
/// Stops the waiting for its name.
static EAR: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);
/// A picture every time the screen is drawn while something moves.
const QUICK: u32 = 15;
/// Smaller while it helps, to leave room for the page.
const AT_WORK: f32 = 0.78;
/// How long words take to go away.
const GOES: f32 = 0.09;
const GOODBYE: Duration = Duration::from_millis(4200);

/// Left by the thread that listens to the daemon: what is going on, and
/// problems to show.
static HEARD: Mutex<(Option<Pulse>, Option<String>)> = Mutex::new((None, None));

struct Press {
    /// Where the pointer went down, and the mochi's place then.
    pointer: (i32, i32),
    base: (i32, i32),
    dragging: bool,
}

/// All that a picture depends on, but for the words themselves.
#[derive(PartialEq)]
struct Drawn {
    pose: Pose,
    layout: Layout,
    corner: (i32, i32),
    alpha: u8,
    words: bool,
}

struct Words {
    bubble: Bubble,
    born: Instant,
    /// On its way out since then.
    gone: Option<Instant>,
    /// Stays while the mood that brought it does if none.
    until: Option<Instant>,
}

struct Buddy {
    home: PathBuf,
    settings: Settings,
    scene: Scene,
    /// Where it sits, in screen pixels.
    base: (i32, i32),
    /// Pixels per 1/96 inch, on the screen it is on.
    dpi: f32,
    text: f32,
    started: Instant,
    mood: Mood,
    since: Instant,
    pulse: Pulse,
    words: Option<Words>,
    press: Option<Press>,
    happy_until: Option<Instant>,
    aside_until: Option<Instant>,
    agent_news: Option<Instant>,
    /// Strokes: how far the pointer has wandered over it lately.
    stroked: f32,
    pointer: (i32, i32),
    calm: bool,
    checked: Instant,
    hidden: bool,
    drawn: Option<Drawn>,
    pace: u32,
    /// What it is helping with now.
    cue: Option<Cue>,
    /// Waits until what was said before has gone, and it has landed.
    next: Option<Bubble>,
    trip: Option<(Trip, Instant)>,
    /// Where it lives when nobody needs it.
    home_base: (i32, i32),
    zoom: Spring,
    glow: Option<Glow>,
    last: Instant,
    /// The bubble's corner on the screen, as last drawn.
    bubble_at: (i32, i32),
    /// The keyboard goes to its buttons once they are there.
    focus_next: bool,
    focus_on: usize,
    until: Option<Instant>,
    /// Whether the real buttons are where the drawn ones are.
    pinned: bool,
    voice: Option<Sender<Option<String>>>,
}

thread_local! {
    static BUDDY: RefCell<Option<Buddy>> = const { RefCell::new(None) };
}

fn with<T>(body: impl FnOnce(&mut Buddy) -> T) -> Option<T> {
    BUDDY.with(|b| b.try_borrow_mut().ok()?.as_mut().map(body))
}

#[cfg(test)]
static PRETEND: Mutex<(i32, i32)> = Mutex::new((0, 0));

/// Tests must not move the real one.
#[cfg(test)]
fn pointer() -> (i32, i32) {
    *PRETEND.lock().unwrap()
}

#[cfg(not(test))]
fn pointer() -> (i32, i32) {
    let mut at = POINT::default();
    let _ = unsafe { GetCursorPos(&mut at) };
    (at.x, at.y)
}

/// The usable part of the screen a point is on, and its pixels per 1/96 inch.
fn screen((x, y): (i32, i32)) -> ((i32, i32, i32, i32), f32) {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut dpi, mut same) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
        let r = info.rcWork;
        ((r.left, r.top, r.right, r.bottom), dpi as f32 / 96.0)
    }
}

/// How long since anyone touched the computer.
fn untouched() -> Duration {
    let mut last = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe {
        if !GetLastInputInfo(&mut last).as_bool() {
            return Duration::ZERO;
        }
        Duration::from_millis(u64::from(GetTickCount().wrapping_sub(last.dwTime)))
    }
}

fn animations_off() -> bool {
    let mut on = BOOL(1);
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(std::ptr::from_mut(&mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_ok() && !on.as_bool()
}

/// A film, a game or a presentation fills the screen.
fn full_screen() -> bool {
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|state| {
        [
            QUNS_BUSY,
            QUNS_RUNNING_D3D_FULL_SCREEN,
            QUNS_PRESENTATION_MODE,
        ]
        .contains(&state)
    })
}

/// What it shows, the most pressing first.
fn mood_of(b: &Buddy, idle_for: Duration) -> Mood {
    let p = &b.pulse;
    if b.press.as_ref().is_some_and(|p| p.dragging) {
        Mood::Held
    } else if p.asking {
        Mood::Asking
    } else if p.listening {
        Mood::Listening
    } else if p.thinking {
        Mood::Thinking
    } else if p.working {
        Mood::Working
    } else if p.stopped {
        Mood::Stopped
    } else if let Some(cue) = &b.cue {
        match cue.act {
            _ if cue.listens => Mood::Listening,
            Act::Look => Mood::Thinking,
            Act::Hello => Mood::Hello,
            Act::Help => Mood::Helping,
            Act::Cheer => Mood::Cheering,
            Act::Bye => Mood::Happy,
        }
    } else if b.happy_until.is_some_and(|t| Instant::now() < t) {
        Mood::Happy
    } else if idle_for > ASLEEP_AFTER {
        Mood::Asleep
    } else {
        Mood::Idle
    }
}

impl Buddy {
    fn unit(&self) -> f32 {
        self.settings.width as f32 * self.dpi / super::BODY * self.zoom.now
    }

    /// Whether anything is on its way somewhere: then every moment counts.
    fn lively(&self) -> bool {
        !self.hidden
            && !self.calm
            && (self.trip.is_some()
                || self.next.is_some()
                || !self.zoom.rests(self.size_wanted(), 0.002)
                || self.glow.as_ref().is_some_and(Glow::moves)
                || self
                    .words
                    .as_ref()
                    .is_some_and(|w| w.gone.is_some() || w.born.elapsed().as_secs_f32() < 0.6))
    }

    fn size_wanted(&self) -> f32 {
        match &self.cue {
            Some(cue) if cue.act == Act::Help => AT_WORK,
            _ => 1.0,
        }
    }

    fn go(&mut self, to: (i32, i32)) {
        let here = self.place();
        let far = (to.0 - here.0).abs().max((to.1 - here.1).abs());
        if far < 3 {
            return;
        }
        if self.calm {
            self.trip = None;
            self.base = to;
        } else {
            let body = self.settings.width as f32 * self.dpi * self.size_wanted();
            let spot = |p: (i32, i32)| (p.0 as f32, p.1 as f32);
            self.trip = Some((Trip::new(spot(here), spot(to), body), Instant::now()));
            self.base = to;
        }
    }

    /// Where its feet are, hops and all.
    fn place(&self) -> (i32, i32) {
        match &self.trip {
            Some((trip, since)) => {
                let m = trip.at(since.elapsed().as_secs_f32());
                (m.at.0.round() as i32, m.at.1.round() as i32)
            }
            None => self.base,
        }
    }

    fn card(&self, cue: &Cue) -> windows::core::Result<Bubble> {
        let text = self.text * if self.settings.bigger { 1.35 } else { 1.0 };
        let large = if self.settings.easier { 1.45 } else { 1.0 };
        self.scene.artist.card(cue, self.dpi, text, large)
    }

    /// The helper has something to show.
    fn take(&mut self, cue: Cue) {
        let before = self.cue.take();
        let same = before.as_ref().is_some_and(|b| {
            b.title == cue.title
                && b.note == cue.note
                && b.act == cue.act
                && b.picks == cue.picks
                && b.field.is_some() == cue.field.is_some()
        });
        // A switch was pressed: the same words, drawn again where they are.
        let turned = before
            .as_ref()
            .and_then(|b| b.switches.as_ref())
            .zip(cue.switches.as_ref())
            .filter(|_| same)
            .and_then(|(was, is)| was.iter().zip(is).position(|(a, b)| a != b));
        if let Some(n) = turned {
            match self.card(&cue) {
                Ok(card) => {
                    if let Some(words) = &mut self.words {
                        words.bubble = card;
                    }
                }
                Err(e) => eprintln!("buddy: {}", e.message()),
            }
            self.pinned = false;
            self.focus_next = true;
            self.focus_on = n;
            let on = cue.switches.as_ref().is_some_and(|s| s[n]);
            let words = format!("{}: {}.", cue.picks[n], if on { "on" } else { "off" });
            self.speak(words);
        } else if same {
            // Asked once more, after what was said was pressed away.
            self.pinned = false;
        }
        let ((l, t, r, b), dpi) = screen(self.base);
        self.dpi = dpi;
        if !same {
            self.since = Instant::now();
            self.next = None;
            choices::hide();
            if let Some(words) = &mut self.words {
                words.gone.get_or_insert_with(Instant::now);
            }
            if !cue.title.is_empty() {
                let card = self.card(&cue);
                match card {
                    Ok(card) => self.next = Some(card),
                    Err(e) => eprintln!("buddy: {}", e.message()),
                }
                if cue.listens {
                    // Or it would hear itself.
                    self.hush();
                } else if let Some(all) = &cue.reads {
                    self.say_aloud(all.clone());
                } else {
                    if before.as_ref().is_some_and(|b| b.reads.is_some()) {
                        self.hush();
                    }
                    self.speak(cue.aloud());
                }
            }
        }
        if let Some(glow) = &mut self.glow {
            glow.go(cue.at);
        }
        self.until = (cue.act == Act::Bye).then(|| Instant::now() + GOODBYE);
        let card = self
            .next
            .as_ref()
            .or(self.words.as_ref().map(|w| &w.bubble))
            .map_or((0.0, 0.0), |b| (b.width, b.height));
        let edge = (EDGE + TAIL) * self.dpi;
        let card = ((card.0 + edge) as i32, (card.1 + edge) as i32);
        // Its switches make it larger: room for that from the start, so that it
        // need not move from under the pointer.
        let grown = !self.settings.bigger || !self.settings.easier;
        let card = if cue.switches.is_some() && grown && turned.is_none() {
            (card.0 * 5 / 4, card.1 * 3 / 2)
        } else {
            card
        };
        let wide = self.settings.width as f32 * self.dpi;
        let act = cue.act;
        let areas = |list: &[brain::At]| list.iter().copied().map(area).collect::<Vec<Area>>();
        let (at, next, taken) = (cue.at.map(area), areas(&cue.keep), areas(&cue.taken));
        self.cue = Some(cue);
        let mut there = RECT::default();
        let window = HWND(WITH.load(SeqCst) as *mut _);
        let found = unsafe { GetWindowRect(window, &mut there) }.is_ok();
        let window = if found && there.right > there.left {
            (there.left, there.top, there.right, there.bottom)
        } else {
            (l, t, r, b)
        };
        let page = Page {
            next: &next,
            taken: &taken,
            window,
            screen: (l, t, r, b),
        };
        let size = wide * self.size_wanted();
        let body = (size as i32, (size * 0.93) as i32);
        if self.settings.stay {
            return self.go(self.home_base);
        }
        // Only his words grew: he stays where he is, if they still fit there.
        let high = card.1 + body.1;
        if turned.is_some() && self.trip.is_none() && self.base.1 - high >= t {
            return;
        }
        match (act, at) {
            (_, Some(_)) => self.go(perch(at, self.base, &page, body, card)),
            (Act::Hello, None) if self.base == self.home_base => {
                // Called with the keyboard it comes over. Clicked, it is where
                // the pointer is already.
                if BY_KEY.load(SeqCst) {
                    let middle = (
                        (window.0 + window.2) / 2,
                        window.1 + (window.3 - window.1) * 6 / 10,
                    );
                    self.go(perch(None, middle, &page, body, card));
                }
            }
            (Act::Hello | Act::Cheer, None) => {
                self.go(perch(None, self.base, &page, body, card));
            }
            (Act::Bye, None) => self.go(self.home_base),
            _ => {}
        }
    }

    fn hush(&self) {
        if let Some(voice) = &self.voice {
            let _ = voice.send(None);
        }
    }

    fn speak(&mut self, words: String) {
        let wanted = BY_KEY.load(SeqCst)
            || comochi_win::speech::screen_reader()
            || crate::app::speaks(&self.home);
        if wanted {
            self.say_aloud(words);
        }
    }

    fn say_aloud(&mut self, words: String) {
        if self.voice.is_none() {
            let settings = self.home.join(comochi_core::access::FILE);
            let (tell, told) = channel::<Option<String>>();
            std::thread::spawn(move || {
                // SAFETY: this thread's own; it ends with the thread.
                unsafe {
                    let _ = windows::Win32::System::Com::CoInitializeEx(
                        None,
                        windows::Win32::System::Com::COINIT_MULTITHREADED,
                    );
                }
                let mut voice = comochi_win::speech::Voice::new(settings);
                for words in told {
                    match words {
                        Some(words) => {
                            if let Err(e) = voice.say(&words) {
                                eprintln!("buddy: {e}");
                            }
                        }
                        None => voice.hush(),
                    }
                }
            });
            self.voice = Some(tell);
        }
        if let Some(voice) = &self.voice {
            let _ = voice.send(Some(words));
        }
    }

    /// Opens the next words once the last have closed and it stands still.
    fn turn_page(&mut self) {
        if self.words.as_ref().is_some_and(|w| {
            w.gone
                .is_some_and(|g| self.calm || g.elapsed().as_secs_f32() > GOES)
        }) {
            self.words = None;
        }
        let landed = self
            .trip
            .as_ref()
            .is_none_or(|(trip, since)| since.elapsed().as_secs_f32() >= trip.lands() - 0.03);
        if self.words.is_some() || !landed {
            return;
        }
        if let Some(bubble) = self.next.take() {
            self.words = Some(Words {
                bubble,
                born: Instant::now(),
                gone: None,
                until: None,
            });
            self.pinned = false;
        }
    }

    /// Lays the real buttons over the drawn ones.
    fn pin_choices(&mut self) {
        let ready = self.cue.is_some()
            && self.trip.is_none()
            && self.words.as_ref().is_some_and(|w| {
                let open = self.calm || w.born.elapsed().as_secs_f32() > 0.12;
                w.gone.is_none() && !w.bubble.pills.is_empty() && open
            });
        if self.pinned || !ready {
            return;
        }
        let (Some(words), Some(cue)) = (&self.words, &self.cue) else {
            return;
        };
        let (x, y) = self.bubble_at;
        let picks: Vec<(&str, choices::Spot)> = cue
            .picks
            .iter()
            .zip(&words.bubble.pills)
            .map(|(label, p)| {
                let spot = (x + p.x as i32, y + p.y as i32, p.w as i32, p.h as i32);
                (label.as_str(), spot)
            })
            .collect();
        let title = format!("Mochi. {}", cue.aloud());
        let wanted =
            choices::Wanted {
                title: &title,
                picks: &picks,
                switches: cue.switches.as_deref().unwrap_or_default(),
                field: cue.field.as_ref().zip(words.bubble.field).map(
                    |(written, (fx, fy, w, h))| {
                        let spot = (x + fx as i32, y + fy as i32, w as i32, h as i32);
                        (cue.title.as_str(), written.as_str(), spot)
                    },
                ),
            };
        if let Err(e) = choices::show(&wanted) {
            eprintln!("buddy: {e}");
        }
        self.pinned = true;
        if std::mem::take(&mut self.focus_next) {
            choices::focus(std::mem::take(&mut self.focus_on));
        }
    }

    /// The button of the bubble under a point.
    fn pill_at(&self, (x, y): (i32, i32)) -> Option<usize> {
        let words = self.words.as_ref().filter(|w| w.gone.is_none())?;
        self.cue.as_ref()?;
        let at = ((x - self.bubble_at.0) as f32, (y - self.bubble_at.1) as f32);
        words
            .bubble
            .pills
            .iter()
            .position(|p| (p.x..p.x + p.w).contains(&at.0) && (p.y..p.y + p.h).contains(&at.1))
    }

    /// Shows words: for `stay`, or for as long as reading them takes.
    fn say(&mut self, words: &str, stay: Option<Duration>) {
        // Not in the middle of helping.
        if self.cue.is_some() {
            return;
        }
        let mut words = words.trim().to_string();
        if words.is_empty() {
            return;
        }
        if words.chars().count() > LONGEST_WORDS {
            words = words.chars().take(LONGEST_WORDS).collect::<String>() + "\u{2026}";
        }
        let reading = Duration::from_millis(3000 + 75 * words.chars().count() as u64);
        match self.scene.artist.bubble(&words, self.dpi, self.text) {
            Ok(bubble) => {
                self.words = Some(Words {
                    bubble,
                    born: Instant::now(),
                    gone: None,
                    until: Some(Instant::now() + stay.unwrap_or(reading)),
                });
            }
            Err(e) => eprintln!("buddy: {}", e.message()),
        }
    }

    /// Words that stay as long as the mood does.
    fn say_with_mood(&mut self, words: &str) {
        self.say(words, None);
        if let Some(words) = &mut self.words {
            words.until = None;
        }
    }

    fn change_mood(&mut self, mood: Mood) {
        self.mood = mood;
        self.since = Instant::now();
        // What the last mood said is no longer so.
        if self.cue.is_none() && self.words.as_ref().is_some_and(|w| w.until.is_none()) {
            self.words = None;
        }
        match mood {
            Mood::Listening => self.say_with_mood("Listening\u{2026}"),
            Mood::Asking => self.say_with_mood("There is a question for you."),
            Mood::Stopped => {
                self.say_with_mood("The agent has stopped. Click me to let it go on.");
            }
            Mood::Working if self.agent_news.is_none_or(|t| t.elapsed() >= AGENT_NEWS) => {
                self.agent_news = Some(Instant::now());
                self.say("An agent is working.", Some(Duration::from_secs(4)));
            }
            _ => {}
        }
    }

    fn hear(&mut self, pulse: Pulse) {
        let news = news_in(&self.pulse, &pulse).map(str::to_string);
        self.pulse = pulse;
        if let Some(words) = news {
            self.say(&words, None);
        }
    }

    /// Keeps it on a screen, with its feet and most of its body in reach.
    fn settle(&mut self) {
        let ((left, top, right, bottom), dpi) = screen(self.base);
        self.dpi = dpi;
        let half = (self.settings.width as f32 * dpi / 2.0) as i32;
        let (x, y) = self.base;
        self.base = (
            x.min(right - half).max(left + half),
            y.min(bottom - 2).max(top + half * 2),
        );
    }

    /// Notices strokes: the pointer going to and fro over it, no button down.
    fn feel(&mut self, at: (i32, i32)) {
        let moved = ((at.0 - self.pointer.0).abs() + (at.1 - self.pointer.1).abs()) as f32;
        self.pointer = at;
        self.stroked = (self.stroked + moved).min(self.dpi * 900.0);
        if self.stroked > self.dpi * 600.0 {
            self.stroked = 0.0;
            self.happy_until = Some(Instant::now() + HAPPY_FOR);
        }
    }

    fn draw(&mut self, window: HWND) {
        let now = Instant::now();
        let dt = now.duration_since(self.last).as_secs_f32();
        self.last = now;
        if now.duration_since(self.checked) >= Duration::from_secs(1) {
            self.checked = now;
            self.calm = animations_off();
            self.stroked *= 0.4;
            let hide = self.settings.on_top && full_screen();
            if hide != self.hidden {
                self.hidden = hide;
                let how = if hide { SW_HIDE } else { SW_SHOWNOACTIVATE };
                let _ = unsafe { ShowWindow(window, how) };
            }
            // Windows can take "on top" away (a full-screen window, a shell
            // restart), and a pinned mochi that hides behind them is lost.
            if !hide && (self.settings.on_top || self.cue.is_some()) {
                self.on_top(window);
                choices::on_top();
            }
        }
        let idle_for = untouched();
        let mood = mood_of(self, idle_for);
        if mood != self.mood {
            self.change_mood(mood);
        }
        if self
            .words
            .as_ref()
            .is_some_and(|w| w.until.is_some_and(|t| now >= t))
        {
            self.words = None;
        }
        if self.until.is_some_and(|t| now >= t) {
            self.until = None;
            self.cue = None;
            choices::hide();
            if let Some(words) = &mut self.words {
                words.gone = Some(now);
            }
        }
        let over = |(trip, since): &(Trip, Instant)| trip.over(since.elapsed().as_secs_f32());
        if self.trip.as_ref().is_some_and(over) {
            self.trip = None;
        }
        self.turn_page();
        let wanted = self.size_wanted();
        if self.calm {
            self.zoom.put(wanted);
        } else {
            self.zoom.follow(wanted, dt);
        }
        let t = self.started.elapsed().as_secs_f32();
        let calm = self.calm || (idle_for > STILL_AFTER && self.cue.is_none());
        if let Some(glow) = &mut self.glow {
            glow.draw(&self.scene.artist, self.dpi, t, dt, self.calm);
        }
        let pace = if self.hidden {
            1000
        } else if self.lively() {
            QUICK
        } else if self.cue.is_some() && !self.calm {
            33
        } else {
            pose::pace(mood, t, calm)
        };
        if pace != self.pace {
            self.pace = pace;
            unsafe { SetTimer(Some(window), DRAW, pace, None) };
        }
        if self.hidden {
            return;
        }
        let k = self.unit();
        // Its face is about this high above where it sits.
        let at = pointer();
        let away = |d: i32, reach: f32| (d as f32 / (reach * self.dpi)).clamp(-1.0, 1.0);
        let feet = self.place();
        let target = self.cue.as_ref().and_then(|c| c.at);
        let look = if let Some([x, y, w, h]) = target {
            // At what it is talking about.
            let face = feet.1 - (350.0 * k) as i32;
            (
                away(x + w / 2 - feet.0, 160.0),
                away(y + h / 2 - face, 160.0),
            )
        } else if calm {
            (0.0, 0.0)
        } else {
            let face = self.base.1 - (350.0 * k) as i32;
            (away(at.0 - self.base.0, 350.0), away(at.1 - face, 300.0))
        };
        // In steps, so that a pointer moving far away costs no drawing.
        let step = |v: f32| (v * 12.0).round() / 12.0;
        let mut pose = pose::pose(
            mood,
            self.since.elapsed().as_secs_f32(),
            t,
            (step(look.0), step(look.1)),
            calm,
        );
        let mut up = 0.0;
        if let Some((trip, since)) = &self.trip {
            let m = trip.at(since.elapsed().as_secs_f32());
            up = m.up;
            pose.air = m.air;
            pose.squash += m.squash;
            pose.lean += m.lean;
            if m.air > 0.15 {
                pose.eyes = pose::Eyes::Wide;
            }
        }
        let feet = (feet.0, feet.1 - up.round() as i32);
        // Changes too small to see are not worth a picture.
        let pixel = 1.0 / (550.0 * k);
        pose.squash = (pose.squash / pixel).round() * pixel;
        let aside = self.aside_until.is_some_and(|t| now < t);
        if self.aside_until.is_some() && !aside {
            self.aside_until = None;
            let_clicks_through(window, false);
        }
        let ((left, _, right, _), _) = screen(self.base);
        let room = ((feet.0 - left) as f32, (right - feet.0) as f32);
        let words = self.words.as_ref().map(|w| &w.bubble);
        let size = words.map(|b| (b.width, b.height, self.dpi));
        let about = target.map(area);
        let from =
            words.map(|b| words_from(self.base.0 as f32, b.width, about) - self.base.0 as f32);
        let layout = arrange(k, size, room, from);
        let corner = (
            feet.0 - layout.base.0.round() as i32,
            feet.1 - layout.base.1.round() as i32,
        );
        if let Some((x, y)) = layout.bubble {
            self.bubble_at = (corner.0 + x.round() as i32, corner.1 + y.round() as i32);
        }
        self.pin_choices();
        let hot = self.pill_at(at);
        let shown = self.words.as_ref().map(|w| {
            let t = w.born.elapsed().as_secs_f32();
            let (mut size, mut alpha) = if self.calm {
                (1.0, 1.0)
            } else {
                // Opens a little too far, and comes back.
                (
                    1.0 - 0.45 * (-13.0 * t).exp() * (15.0 * t).cos(),
                    (t / 0.07).min(1.0),
                )
            };
            if let Some(gone) = w.gone {
                let left = (1.0 - gone.elapsed().as_secs_f32() / GOES).clamp(0.0, 1.0);
                size *= 0.8 + 0.2 * left;
                alpha *= left;
            }
            Shown {
                size,
                alpha,
                hot,
                focus: choices::focused(),
                down: unsafe { GetKeyState(i32::from(VK_LBUTTON.0)) } < 0,
                beat: if calm { 0.0 } else { t },
            }
        });
        let alpha = if aside { 90 } else { 255 };
        // New words may take the same room as the old.
        let state = Drawn {
            pose,
            layout,
            corner,
            alpha,
            words: self.words.is_some(),
        };
        if self.drawn.as_ref() == Some(&state) && self.words.is_none() {
            return;
        }
        match self.scene.paint(
            &state.pose,
            k,
            layout,
            self.words.as_ref().map(|w| &w.bubble).zip(shown),
        ) {
            // Remembered only once it is on the screen: one that failed is
            // tried again, or the mochi would stay invisible until it moved.
            Ok(canvas) => match canvas.show(window, corner, alpha) {
                Ok(()) => self.drawn = Some(state),
                Err(e) => eprintln!("buddy: {}", e.message()),
            },
            Err(e) => eprintln!("buddy: {e}"),
        }
    }

    fn on_top(&self, window: HWND) {
        let place = if self.settings.on_top || self.cue.is_some() {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        let same = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = unsafe { SetWindowPos(window, Some(place), 0, 0, 0, 0, same) };
    }
}

fn let_clicks_through(window: HWND, through: bool) {
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let flag = WS_EX_TRANSPARENT.0 as isize;
        let new = if through { style | flag } else { style & !flag };
        SetWindowLongPtrW(window, GWL_EXSTYLE, new);
    }
}

fn post(message: u32) {
    post_with(message, 0);
}

fn post_with(message: u32, value: usize) {
    let window = WINDOW.load(SeqCst);
    // Below 0 it is still being made, and that would be a broadcast.
    if window > 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(window as *mut _)),
                message,
                WPARAM(value),
                LPARAM(0),
            );
        }
    }
}

/// Follows the daemon, for as long as the window with this handle is there.
fn follow(home: &Path, window: isize) {
    let Ok(pipe) = comochi_ipc::pipe_name(home) else {
        return;
    };
    let mut client: Option<Client> = None;
    let mut last: Option<Pulse> = None;
    while WINDOW.load(SeqCst) == window {
        let fresh = client.is_none();
        if fresh {
            client = Client::connect(&pipe, SESSION, Duration::ZERO).ok();
        }
        let answer = client
            .as_mut()
            .and_then(|c| c.call(method::PULSE, json!({"wait": true})).ok())
            .and_then(|r| serde_json::from_str::<Pulse>(&r.joined_text()).ok())
            .map(|pulse| {
                if fresh {
                    without_old_words(pulse)
                } else {
                    pulse
                }
            });
        let gone = answer.is_none();
        if gone {
            client = None;
        }
        if answer != last {
            last.clone_from(&answer);
            if let Ok(mut heard) = HEARD.lock() {
                heard.0 = Some(answer.unwrap_or_default());
            }
            post(NEWS);
        }
        // An older daemon does not know the question; do not press it.
        std::thread::sleep(Duration::from_millis(if gone { 2000 } else { 50 }));
    }
}

/// The words that were not there before.
fn news_in<'a>(before: &Pulse, now: &'a Pulse) -> Option<&'a str> {
    (now.told != before.told && !now.words.is_empty()).then_some(now.words.as_str())
}

/// What was said before the mochi was listening is not news, and may be private.
fn without_old_words(mut pulse: Pulse) -> Pulse {
    pulse.words.clear();
    pulse
}

/// Calls the daemon on a thread of its own; it says any problem.
fn perform(home: PathBuf, name: &'static str, params: Value) {
    std::thread::spawn(move || {
        let done = comochi_ipc::sibling("mochid")
            .and_then(|daemon| connect_or_start(&home, &daemon, SESSION))
            .map_err(|e| e.to_string())
            .and_then(|mut client| client.call(name, params).map_err(|e| e.to_string()))
            .and_then(|reply| {
                if reply.ok {
                    Ok(())
                } else {
                    Err(reply.joined_text())
                }
            });
        if let Err(problem) = done {
            if let Ok(mut heard) = HEARD.lock() {
                heard.1 = Some(problem);
            }
            post(NEWS);
        }
    });
}

/// Tells the helper, if it is helping. Whether it was.
fn tell(did: Did) -> bool {
    HELPER
        .lock()
        .is_ok_and(|h| h.as_ref().is_some_and(|h| h.send(did).is_ok()))
}

/// One of the buttons in its bubble was pressed.
pub(super) fn picked(n: usize) {
    with(|b| {
        b.stroked = 0.0;
        b.pinned = false;
    });
    let written = choices::written().map(|w| w.0);
    let speak = with(|b| {
        let says = |c: &Cue| c.picks.get(n).is_some_and(|p| p == brain::SAY);
        b.cue.as_ref().is_some_and(says)
    }) == Some(true);
    if speak && written.is_some() && windows_listens() {
        // Windows writes what it hears where the cursor is: in the bubble's box.
        with(|b| {
            b.hush();
            b.pinned = true;
        });
        choices::focus(0);
        if let Err(e) = comochi_win::access::answer::voice_typing() {
            eprintln!("buddy: {e}");
        }
        return;
    }
    give_back();
    choices::hide();
    tell(match written {
        Some(words) if n == 0 => Did::Said(words),
        Some(words) if speak => Did::Speak(words),
        _ => Did::Picked(n),
    });
}

/// Whether the person lets Windows' own voice typing listen. The other kind
/// never leaves this computer, but hears less well.
fn windows_listens() -> bool {
    use comochi_core::access::{Dictation, Settings, FILE};
    with(|b| b.home.join(FILE))
        .and_then(|file| Settings::load(&file).ok())
        .is_some_and(|s| s.dictation == Dictation::Windows)
}

pub(super) fn sent_away() {
    give_back();
    choices::hide();
    tell(Did::Left);
}

/// The keyboard, to the window the person was in.
fn give_back() {
    let window = HWND(WITH.load(SeqCst) as *mut _);
    if choices::active() && !window.is_invalid() {
        let _ = unsafe { SetForegroundWindow(window) };
    }
}

fn title_of(window: HWND) -> String {
    let mut title = [0u16; 512];
    let length = unsafe { GetWindowTextW(window, &mut title) }.max(0) as usize;
    String::from_utf16_lossy(&title[..length])
}

/// Has the mochi come and help with the window the person is in. `by_key`: they
/// pressed the shortcut, so they may not see it come.
pub fn call(home: PathBuf, by_key: bool) {
    come(home, by_key, false);
}

/// Has it listen to what the person wants, or to their answer if it has asked
/// for one.
pub fn talk_to(home: PathBuf) {
    if HELPER.lock().is_ok_and(|h| h.is_some()) {
        post(SPEAK);
    } else {
        come(home, true, true);
    }
}

fn come(home: PathBuf, by_key: bool, talk: bool) {
    BY_KEY.store(by_key, SeqCst);
    if tell(Did::Called) {
        if by_key {
            post(KEYBOARD);
        }
        return;
    }
    visit(home, move |home, title, handle, did| {
        let mut eyes = crate::app::eyes(home, title, handle);
        let with_me = Settings::load(home).with_me;
        let left = brain::help(&mut eyes, &mut send, did, with_me, talk);
        if left == brain::Left::Settings {
            BY_KEY.store(true, SeqCst);
            ask_ways(home, title, handle, did);
        }
    });
}

fn send(cue: Cue) {
    if let Ok(mut cues) = CUES.lock() {
        cues.push(cue);
    }
    post(CUE);
}

/// Runs a visit to the window the person is in, on a thread of its own.
fn visit(home: PathBuf, go: impl FnOnce(&Path, &str, isize, &Receiver<Did>) + Send + 'static) {
    let window = unsafe { GetForegroundWindow() };
    WITH.store(window.0 as isize, SeqCst);
    let (title, handle) = (title_of(window), window.0 as isize);
    let (sender, did) = channel();
    if let Ok(mut helper) = HELPER.lock() {
        *helper = Some(sender);
    }
    close_ear();
    show(home.clone());
    std::thread::spawn(move || {
        let begun = Instant::now();
        while WINDOW.load(SeqCst) <= 0 && begun.elapsed() < Duration::from_secs(4) {
            std::thread::sleep(Duration::from_millis(20));
        }
        go(&home, &title, handle, &did);
        if let Ok(mut helper) = HELPER.lock() {
            *helper = None;
        }
    });
}

/// The first time, and whenever the person wants to change it: says hello and
/// asks what would help.
pub fn welcome(home: PathBuf) {
    // Heard and used with the keyboard by anyone who needs that, before they
    // have had a chance to say so.
    BY_KEY.store(true, SeqCst);
    if tell(Did::Called) {
        return post(KEYBOARD);
    }
    let mut settings = Settings::load(&home);
    settings.on = true;
    settings.save(&home);
    visit(home, ask_ways);
}

fn ask_ways(home: &Path, title: &str, handle: isize, did: &Receiver<Did>) {
    let settings = Settings::load(home);
    let now = brain::Ways {
        aloud: crate::app::speaks(home),
        bigger: settings.bigger,
        easier: settings.easier,
        with_me: settings.with_me,
        hears: settings.hears,
        ai: comochi_win::ai::chosen(home),
        on_top: settings.on_top,
    };
    let mut ai = now.ai;
    let mut keep = |ways: brain::Ways| {
        let kept = crate::app::speak(home, ways.aloud).and_then(|()| {
            // Another may have been chosen in the app meanwhile.
            if std::mem::replace(&mut ai, ways.ai) == ways.ai {
                return Ok(());
            }
            crate::app::use_assistant(home, ways.ai)
        });
        if let Err(e) = kept {
            eprintln!("buddy: {e}");
        }
        if let Ok(mut wanted) = WAYS.lock() {
            *wanted = Some(ways);
        }
    };
    let mut go = |to| {
        // Or the app would begin with questions of its own.
        if let Err(e) = crate::app::setup_finished(home) {
            eprintln!("buddy: {e}");
        }
        let tab = match to {
            brain::Go::Ai => crate::app::Tab::Who,
            brain::Go::Chat => crate::app::Tab::Chat,
            brain::Go::All => crate::app::Tab::Controls,
            brain::Go::Hide => return post(HIDE),
        };
        crate::app::open(home.to_path_buf(), tab);
    };
    let ais: Vec<_> = comochi_win::ai::ready(home)
        .into_iter()
        .map(|which| (which, assistant_name(which).to_string()))
        .collect();
    let again = crate::app::setup_done(home);
    let met = brain::meet(&mut send, did, now, &mut keep, &mut go, &ais, again);
    // Sent away is an answer too: it does not ask every time.
    if let Err(e) = crate::app::setup_finished(home) {
        eprintln!("buddy: {e}");
    }
    match met {
        brain::Met::Ways(ways) => {
            let mut eyes = crate::app::eyes(home, title, handle);
            brain::begin(&mut eyes, &mut send, did, ways.with_me);
        }
        brain::Met::Later => send(brain::later()),
        brain::Met::Gone => send(brain::gone()),
    }
}

/// Stops waiting for its name, at once. It begins again by itself when it is
/// wanted and nobody is being helped.
fn close_ear() {
    if let Some(stop) = EAR.lock().ok().and_then(|e| e.clone()) {
        stop.store(true, SeqCst);
    }
}

/// Waits for its name for as long as the person wants that and it is on the
/// desktop. Never while it helps: then it would hear itself.
fn open_ear(home: PathBuf) {
    static OPEN: AtomicBool = AtomicBool::new(false);
    if OPEN.swap(true, SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        while Settings::load(&home).hears && is_shown() {
            if HELPER.lock().is_ok_and(|h| h.is_some()) {
                std::thread::sleep(Duration::from_millis(400));
                continue;
            }
            let stop = Arc::new(AtomicBool::new(false));
            if let Ok(mut ear) = EAR.lock() {
                *ear = Some(Arc::clone(&stop));
            }
            match comochi_win::access::answer::called(&stop) {
                Ok(true) => talk_to(home.clone()),
                Ok(false) => std::thread::sleep(Duration::from_millis(300)),
                Err(e) => {
                    eprintln!("buddy: {e}");
                    std::thread::sleep(Duration::from_secs(20));
                }
            }
        }
        OPEN.store(false, SeqCst);
    });
}

/// The other button, or a click while an agent is stopped: the menu.
fn menu(window: HWND) {
    // The tools work on the window the person was in, and a menu needs the
    // front for a moment.
    let before = unsafe { GetForegroundWindow() };
    let Some((home, stopped, on_top, stay)) = with(|b| {
        if b.cue.is_none() {
            b.words = None;
        }
        b.happy_until = Some(Instant::now() + HAPPY_FOR);
        (
            b.home.clone(),
            b.pulse.stopped,
            b.settings.on_top,
            b.settings.stay,
        )
    }) else {
        return;
    };
    let choice = menu::show_buddy(window, stopped, on_top, stay);
    if !before.is_invalid() && before != window {
        let _ = unsafe { SetForegroundWindow(before) };
    }
    let Some(choice) = choice else { return };
    match choice {
        Choice::BuddyOnTop(on) => {
            with(|b| {
                b.settings.on_top = on;
                b.on_top(window);
                b.settings.save(&b.home);
            });
        }
        Choice::BuddyStay(on) => {
            with(|b| {
                b.settings.stay = on;
                b.settings.save(&b.home);
                if on {
                    b.go(b.home_base);
                }
            });
        }
        Choice::BuddySetup => welcome(home),
        Choice::App(tab) => crate::app::open(home, tab),
        Choice::Here => call(home, false),
        Choice::Buddy(_) => post(HIDE),
        // Asks once more, as for anyone who wants to undo a stop.
        Choice::Continue => {
            let mode = with(|b| b.pulse.mode).flatten().unwrap_or_default();
            perform(home, method::MODE, json!({ "set": mode }));
        }
        other => {
            if let Some((name, params)) = other.call() {
                perform(home, name, params);
            }
        }
    }
}

/// A click on it, or on one of the buttons in its bubble.
fn clicked(window: HWND) {
    let Some((pill, stopped, home)) =
        with(|b| (b.pill_at(pointer()), b.pulse.stopped, b.home.clone()))
    else {
        return;
    };
    match pill {
        Some(n) => picked(n),
        None if stopped => menu(window),
        None => call(home, false),
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_TIMER => {
            with(|b| b.draw(window));
        }
        CUE => {
            let cues = CUES.lock().map(|mut c| std::mem::take(&mut *c));
            let ways = WAYS.lock().ok().and_then(|mut w| w.take());
            with(|b| {
                if let Some(ways) = ways {
                    b.settings.bigger = ways.bigger;
                    b.settings.easier = ways.easier;
                    b.settings.with_me = ways.with_me;
                    b.settings.hears = ways.hears;
                    b.settings.on_top = ways.on_top;
                    b.settings.save(&b.home);
                    if ways.hears {
                        open_ear(b.home.clone());
                    }
                }
                for cue in cues.unwrap_or_default() {
                    b.focus_next = BY_KEY.load(SeqCst)
                        && !cue.picks.is_empty()
                        && (cue.asks || matches!(cue.act, Act::Hello | Act::Cheer))
                        // To be written in, it needs the keyboard.
                        || cue.field.is_some();
                    b.take(cue);
                }
                b.draw(window);
            });
        }
        SPEAK => {
            let wanted = with(|b| {
                let picks = &b.cue.as_ref()?.picks;
                picks
                    .iter()
                    .position(|p| p == brain::SAY || p == brain::TALK)
            });
            if let Some(n) = wanted.flatten() {
                picked(n);
            }
        }
        KEYBOARD => {
            with(|b| {
                b.focus_next = true;
                b.pinned = false;
                b.draw(window);
            });
        }
        NEWS => {
            let heard = HEARD.lock().map(|mut h| (h.0.take(), h.1.take()));
            if let Ok((pulse, problem)) = heard {
                with(|b| {
                    if let Some(pulse) = pulse {
                        b.hear(pulse);
                    }
                    if let Some(problem) = problem {
                        b.say(&problem, None);
                    }
                    b.draw(window);
                });
            }
        }
        // An agent, or a tool, is about to press something under it.
        MAKE_WAY => {
            let_clicks_through(window, true);
            with(|b| {
                b.aside_until = Some(Instant::now() + OUT_OF_THE_WAY);
                b.press = None;
                b.draw(window);
            });
        }
        WM_LBUTTONDOWN => {
            unsafe { SetCapture(window) };
            let pointer = pointer();
            with(|b| {
                b.press = Some(Press {
                    pointer,
                    base: b.base,
                    dragging: false,
                });
                if !b.settings.on_top {
                    let same = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                    let _ = unsafe { SetWindowPos(window, Some(HWND_TOP), 0, 0, 0, 0, same) };
                }
            });
        }
        WM_MOUSEMOVE => {
            let at = pointer();
            with(|b| {
                let Some(press) = &mut b.press else {
                    b.feel(at);
                    return;
                };
                let (dx, dy) = (at.0 - press.pointer.0, at.1 - press.pointer.1);
                press.dragging |= dx.abs().max(dy.abs()) >= (DRAG as f32 * b.dpi) as i32;
                if press.dragging {
                    b.trip = None;
                    b.pinned = false;
                    choices::hide();
                    b.base = (press.base.0 + dx, press.base.1 + dy);
                    b.dpi = screen(b.base).1;
                    b.draw(window);
                }
            });
        }
        WM_LBUTTONUP => {
            let press = with(|b| b.press.take()).flatten();
            unsafe {
                let _ = ReleaseCapture();
            }
            match press {
                Some(press) if press.dragging => {
                    with(|b| {
                        b.settle();
                        if b.cue.is_none() {
                            b.settings.place = Some(b.base);
                            b.settings.save(&b.home);
                            b.home_base = b.base;
                        }
                        b.happy_until = Some(Instant::now() + HAPPY_FOR / 2);
                        b.draw(window);
                    });
                }
                Some(_) => clicked(window),
                None => {}
            }
        }
        WM_CAPTURECHANGED => {
            // Something else took the pointer in the middle of a drag.
            with(|b| {
                if b.press.take().is_some_and(|p| p.dragging) {
                    b.settle();
                }
            });
        }
        WM_RBUTTONUP => menu(window),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            with(|b| {
                b.text = comochi_win::overlay::text_scale();
                b.settle();
                b.draw(window);
            });
        }
        RESIZE => {
            with(|b| {
                b.settings.width = w.0 as u32;
                WIDTH.store(b.settings.width, SeqCst);
                b.settle();
                b.settings.save(&b.home);
            });
        }
        HIDE => {
            with(|b| {
                b.settings.on = false;
                b.settings.save(&b.home);
            });
            unsafe {
                let _ = DestroyWindow(window);
            }
        }
        WM_DESTROY => {
            tell(Did::Left);
            choices::hide();
            WINDOW.store(0, SeqCst);
            unsafe { PostQuitMessage(0) };
        }
        _ => return unsafe { DefWindowProcW(window, message, w, l) },
    }
    LRESULT(0)
}

pub fn is_shown() -> bool {
    WINDOW.load(SeqCst) != 0
}

/// Its width, as the menu names sizes.
pub fn width() -> u32 {
    WIDTH.load(SeqCst)
}

/// Changes its size, if it is on the screen.
pub fn resize(width: u32) {
    post_with(RESIZE, width as usize);
}

/// Takes it off the screen, until the person wants it again.
pub fn hide() {
    post(HIDE);
}

/// Puts it on the screen, on a thread of its own.
pub fn show(home: PathBuf) {
    // Taken at once, so that two calls make one mochi.
    if WINDOW.compare_exchange(0, -1, SeqCst, SeqCst).is_err() {
        return;
    }
    std::thread::spawn(move || {
        if let Err(e) = live(home) {
            eprintln!("buddy: {e}");
        }
        WINDOW.store(0, SeqCst);
        close_ear();
        BUDDY.set(None);
    });
}

fn live(home: PathBuf) -> Result<(), String> {
    let mut settings = Settings::load(&home);
    WIDTH.store(settings.width, SeqCst);
    if !settings.on {
        settings.on = true;
        settings.save(&home);
    }
    if settings.hears {
        open_ear(home.clone());
    }
    let window = unsafe {
        // From the start: Windows can take the wish later and not grant it.
        let pinned = if settings.on_top {
            WS_EX_TOPMOST
        } else {
            WINDOW_EX_STYLE::default()
        };
        let instance = GetModuleHandleW(None).map_err(|e| e.message())?;
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            ..Default::default()
        });
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | pinned,
            CLASS,
            w!("CoMochi mochi"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| e.message())?
    };
    let ((left, _, _, bottom), dpi) = screen(settings.place.unwrap_or((0, 0)));
    let near = (settings.width as f32 * dpi) as i32;
    let now = Instant::now();
    let mut buddy = Buddy {
        base: settings.place.unwrap_or((left + near, bottom - near / 5)),
        home: home.clone(),
        settings,
        scene: Scene::new()?,
        dpi,
        text: comochi_win::overlay::text_scale(),
        started: now,
        mood: Mood::Idle,
        since: now,
        pulse: Pulse::default(),
        words: None,
        cue: None,
        next: None,
        trip: None,
        home_base: (0, 0),
        zoom: Spring::new(1.0, 240.0, 22.0),
        glow: Glow::new().map_err(|e| eprintln!("buddy: {e}")).ok(),
        last: now,
        bubble_at: (0, 0),
        focus_next: false,
        focus_on: 0,
        until: None,
        pinned: false,
        voice: None,
        press: None,
        happy_until: None,
        aside_until: None,
        agent_news: None,
        stroked: 0.0,
        pointer: pointer(),
        calm: animations_off(),
        checked: now,
        hidden: false,
        drawn: None,
        pace: 0,
    };
    buddy.settle();
    buddy.home_base = buddy.base;
    buddy.on_top(window);
    BUDDY.set(Some(buddy));
    with(|b| b.draw(window));
    unsafe {
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
    }
    let handle = window.0 as isize;
    WINDOW.store(handle, SeqCst);
    std::thread::spawn(move || follow(&home, handle));
    unsafe {
        let mut message = MSG::default();
        loop {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                if message.message == WM_QUIT {
                    return Ok(());
                }
                if !choices::key(&message) {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            // While something moves, one picture for each the screen shows; a
            // timer comes too late or too early, and that is what looks jerky.
            if with(|b| b.lively()).unwrap_or(false) {
                with(|b| b.draw(window));
                if DwmFlush().is_err() {
                    std::thread::sleep(Duration::from_millis(8));
                }
            } else {
                let _ = WaitMessage();
            }
        }
    }
}

fn assistant_name(which: Assistant) -> &'static str {
    match which {
        Assistant::None => "None",
        Assistant::Claude => "Claude Code",
        Assistant::Codex => "Codex (ChatGPT)",
        Assistant::Local => "An AI on this PC",
        Assistant::Online | Assistant::Other => "Another AI",
    }
}

/// What the menu calls each assistant that needs no more than to be chosen.
pub fn assistants() -> Vec<(&'static str, Assistant)> {
    [
        Assistant::None,
        Assistant::Claude,
        Assistant::Codex,
        Assistant::Local,
    ]
    .into_iter()
    .filter(|a| {
        matches!(a, Assistant::None | Assistant::Local) || comochi_win::ai::program(*a).is_some()
    })
    .map(|a| (assistant_name(a), a))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(window: HWND, message: u32) {
        unsafe { SendMessageW(window, message, Some(WPARAM(0)), Some(LPARAM(0))) };
    }

    fn corner(window: HWND) -> (i32, i32) {
        let mut r = RECT::default();
        unsafe { GetWindowRect(window, &mut r) }.unwrap();
        (r.left, r.top)
    }

    fn through(window: HWND) -> bool {
        let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) };
        style & WS_EX_TRANSPARENT.0 as isize != 0
    }

    #[test]
    fn old_answers_do_not_come_back() {
        let told = |told, words: &str| Pulse {
            told,
            words: words.into(),
            ..Pulse::default()
        };
        // Turned on, or connected again, after five things were said.
        let first = without_old_words(told(5, "your bank balance is"));
        assert_eq!(news_in(&Pulse::default(), &first), None);
        assert_eq!(news_in(&first, &told(5, "your bank balance is")), None);
        assert_eq!(
            news_in(&first, &told(6, "It is Tuesday.")),
            Some("It is Tuesday.")
        );
        // The daemon went away.
        assert_eq!(news_in(&told(6, "It is Tuesday."), &Pulse::default()), None);
    }

    /// The real window, for a second or two.
    #[test]
    fn it_is_dragged_steps_aside_and_is_put_away() {
        comochi_win::init_ui();
        let home = std::env::temp_dir().join(format!("comochi-mochi-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        show(home.clone());
        show(home.clone());
        let started = Instant::now();
        while WINDOW.load(SeqCst) <= 0 {
            assert!(started.elapsed() < Duration::from_secs(5), "no window");
            std::thread::sleep(Duration::from_millis(20));
        }
        let window = HWND(WINDOW.load(SeqCst) as *mut _);
        let front = unsafe { GetForegroundWindow() };
        assert_ne!(front, window, "it took the front");
        let settled = || {
            // Words or none, the mochi is where it was: compare places saved.
            Settings::load(&home).place
        };
        assert_eq!(settled(), None);

        let before = corner(window);
        send(window, WM_LBUTTONDOWN);
        *PRETEND.lock().unwrap() = (-100, -60);
        send(window, WM_MOUSEMOVE);
        let during = corner(window);
        assert!(
            (during.0 - before.0 + 100).abs() <= 1,
            "{before:?} {during:?}"
        );
        assert!(
            (during.1 - before.1 + 60).abs() <= 1,
            "{before:?} {during:?}"
        );
        send(window, WM_LBUTTONUP);
        assert!(settled().is_some(), "its place is kept");

        // Thrown off the screen, it comes back.
        send(window, WM_LBUTTONDOWN);
        *PRETEND.lock().unwrap() = (90_000, 90_000);
        send(window, WM_MOUSEMOVE);
        send(window, WM_LBUTTONUP);
        let (x, y) = settled().unwrap();
        let ((left, top, right, bottom), _) = screen((x, y));
        assert!((left..right).contains(&x) && (top..bottom).contains(&y));

        assert!(!through(window));
        send(window, MAKE_WAY);
        assert!(through(window), "an agent can press what is under it");
        std::thread::sleep(OUT_OF_THE_WAY + Duration::from_millis(1200));
        assert!(!through(window), "it can be clicked again");

        assert!(Settings::load(&home).on);
        hide();
        while is_shown() {
            assert!(started.elapsed() < Duration::from_secs(15), "still there");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!Settings::load(&home).on, "it stays away");
        std::fs::remove_dir_all(home).unwrap();
    }
}
