//! The window the mochi lives in: moving, clicking, what it says, and when to
//! draw. It never takes the keyboard, and lets clicks through around the mochi.

use super::pose::{self, Mood, Pose};
use super::{arrange, settings::Settings, Bubble, Layout, Scene};
use crate::tray::menu::{self, Choice};
use comochi_core::access::Assistant;
use comochi_ipc::{connect_or_start, Client};
use comochi_proto::{method, Pulse};
use comochi_win::buddy::{CLASS, MAKE_WAY};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering::SeqCst};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::core::{w, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetLastInputInfo, ReleaseCapture, SetCapture, LASTINPUTINFO,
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
        self.settings.width as f32 * self.dpi / super::BODY
    }

    /// Shows words: for `stay`, or for as long as reading them takes.
    fn say(&mut self, words: &str, stay: Option<Duration>) {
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
        if self.words.as_ref().is_some_and(|w| w.until.is_none()) {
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
            if !hide && self.settings.on_top {
                self.on_top(window);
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
        let t = self.started.elapsed().as_secs_f32();
        let calm = self.calm || idle_for > STILL_AFTER;
        let pace = if self.hidden {
            1000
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
        let look = if calm {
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
        // Changes too small to see are not worth a picture.
        let pixel = 1.0 / (550.0 * k);
        pose.squash = (pose.squash / pixel).round() * pixel;
        let aside = self.aside_until.is_some_and(|t| now < t);
        if self.aside_until.is_some() && !aside {
            self.aside_until = None;
            let_clicks_through(window, false);
        }
        let ((left, _, right, _), _) = screen(self.base);
        let room = ((self.base.0 - left) as f32, (right - self.base.0) as f32);
        let words = self.words.as_ref().map(|w| &w.bubble);
        let size = words.map(|b| (b.width, b.height, self.dpi));
        let layout = arrange(k, size, room);
        let corner = (
            self.base.0 - layout.base.0.round() as i32,
            self.base.1 - layout.base.1.round() as i32,
        );
        let alpha = if aside { 90 } else { 255 };
        // New words may take the same room as the old.
        let state = Drawn {
            pose,
            layout,
            corner,
            alpha,
            words: words.is_some(),
        };
        if self.drawn.as_ref() == Some(&state) && self.words.is_none() {
            return;
        }
        match self.scene.paint(
            &state.pose,
            k,
            layout,
            self.words.as_ref().map(|w| &w.bubble),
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
        let place = if self.settings.on_top {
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

/// A click: the menu, or letting a stopped agent go on.
fn clicked(window: HWND) {
    // The tools work on the window the person was in, and a menu needs the
    // front for a moment.
    let before = unsafe { GetForegroundWindow() };
    let Some((home, stopped, on_top)) = with(|b| {
        b.words = None;
        b.happy_until = Some(Instant::now() + HAPPY_FOR);
        (b.home.clone(), b.pulse.stopped, b.settings.on_top)
    }) else {
        return;
    };
    let choice = menu::show_buddy(window, stopped, on_top);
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
        Choice::App(tab) => crate::app::open(home, tab),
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

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_TIMER => {
            with(|b| b.draw(window));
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
                        b.settings.place = Some(b.base);
                        b.settings.save(&b.home);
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
        WM_RBUTTONUP => clicked(window),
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
    let window = unsafe {
        let instance = GetModuleHandleW(None).map_err(|e| e.message())?;
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            ..Default::default()
        });
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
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
    let ((_, _, right, bottom), dpi) = screen(settings.place.unwrap_or((0, 0)));
    let near = (settings.width as f32 * dpi) as i32;
    let now = Instant::now();
    let mut buddy = Buddy {
        base: settings.place.unwrap_or((right - near, bottom - near / 5)),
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
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

/// What the menu calls each assistant.
pub fn assistants() -> [(&'static str, Assistant); 3] {
    [
        ("None", Assistant::None),
        (
            "Claude Code (sends what it reads to Anthropic)",
            Assistant::Claude,
        ),
        ("A model on this PC", Assistant::Local),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::RECT;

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
