//! Full-screen magnification and colour filters, through the Windows
//! Magnification API. Both end with the process, so a crash never leaves the
//! screen zoomed or tinted.
//!
//! One thread owns the magnifier. While zoomed it keeps the pointer and the
//! text cursor in view, as Windows Magnifier does.
//!
//! Injected pointer, touch and pen input reaches only what the magnified screen
//! shows (positions stay desktop positions; measured on Windows 11 26300). So
//! `fit` brings the area CoMochi's input will use into view first, which also
//! lets the person watch it; an area too big for the view has the zoom step
//! aside until that input ends.

use crate::process;
use comochi_core::access::colour::{self, Filter, Matrix};
use comochi_core::model::Rect;
use comochi_core::platform::Point;
use comochi_core::present::{Colours, Lens};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Magnification::{
    MagGetFullscreenColorEffect, MagInitialize, MagSetFullscreenColorEffect,
    MagSetFullscreenTransform, MagUninitialize, MAGCOLOREFFECT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetSystemMetrics, GetWindowRect,
    GetWindowThreadProcessId, GUITHREADINFO, SM_CXSCREEN, SM_CYSCREEN,
};

/// How often the view follows the pointer and the text cursor.
const FOLLOW: Duration = Duration::from_millis(30);
/// After CoMochi's own input, the view holds still this long.
const HOLD: Duration = Duration::from_millis(600);

/// Which part of the desktop the screen shows: `level` times, from `x`,`y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub level: f32,
    pub x: i32,
    pub y: i32,
}

impl View {
    const NONE: View = View {
        level: 1.0,
        x: 0,
        y: 0,
    };

    /// Whether a desktop point is on screen in this view.
    pub fn shows(self, (x, y): Point) -> bool {
        if self.level <= 1.0 {
            return true;
        }
        let (w, h) = screen();
        let (vw, vh) = (w as f32 / self.level, h as f32 / self.level);
        let (x, y) = ((x - self.x) as f32, (y - self.y) as f32);
        x >= 0.0 && y >= 0.0 && x < vw && y < vh
    }
}

enum Order {
    Zoom(f64, Option<Point>, Sender<Result<(), String>>),
    Colours(Colours, Sender<Result<(), String>>),
    Person(Matrix, Sender<Result<(), String>>),
    Fit(Rect, Sender<View>),
    Lens(Option<Lens>, Sender<Result<(), String>>),
    Reset(Sender<()>),
}

/// The view now, for a quick answer when nothing is zoomed.
static NOW: Mutex<(View, bool)> = Mutex::new((View::NONE, false));

fn sender() -> &'static Mutex<Option<Sender<Order>>> {
    static SENDER: Mutex<Option<Sender<Order>>> = Mutex::new(None);
    &SENDER
}

fn ask<T>(order: impl FnOnce(Sender<T>) -> Order) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    {
        let mut slot = sender().lock().ok()?;
        if slot.is_none() {
            let (orders, inbox) = mpsc::channel();
            std::thread::spawn(move || run(inbox));
            *slot = Some(orders);
        }
        slot.as_ref()?.send(order(tx)).ok()?;
    }
    rx.recv_timeout(Duration::from_secs(5)).ok()
}

/// Brings a desktop area into view for CoMochi's input; the view now.
pub fn fit(area: Rect) -> View {
    let zoomed = NOW.lock().map(|n| n.1).unwrap_or(false);
    if !zoomed {
        return View::NONE;
    }
    ask(|tx| Order::Fit(area, tx)).unwrap_or(View::NONE)
}

/// Brings a desktop point into view for CoMochi's input.
pub fn fit_point(at: Point) -> View {
    fit(Rect {
        x: at.0,
        y: at.1,
        w: 1,
        h: 1,
    })
}

/// The bounding box of points.
pub fn around(points: impl IntoIterator<Item = Point>) -> Rect {
    let mut points = points.into_iter();
    let Some(first) = points.next() else {
        return Rect::default();
    };
    let (mut l, mut t, mut r, mut b) = (first.0, first.1, first.0, first.1);
    for (x, y) in points {
        (l, t, r, b) = (l.min(x), t.min(y), r.max(x), b.max(y));
    }
    Rect {
        x: l,
        y: t,
        w: r - l + 1,
        h: b - t + 1,
    }
}

/// The person's own colour filter. It stays when an agent changes or resets
/// colours: theirs go on top of it.
pub fn person_filter(filter: Matrix) -> Result<(), String> {
    // Nothing to take away if nothing was ever put on.
    if filter.is_identity() && sender().lock().is_ok_and(|s| s.is_none()) {
        return Ok(());
    }
    ask(|tx| Order::Person(filter, tx)).unwrap_or(Err("the magnifier stopped".into()))
}

/// The presenter's handle on the magnifier thread.
#[derive(Default)]
pub struct Magnifier;

impl Magnifier {
    pub fn zoom(&mut self, level: f64, centre: Option<Point>) -> Result<(), String> {
        ask(|tx| Order::Zoom(level, centre, tx)).unwrap_or(Err("the magnifier stopped".into()))
    }

    pub fn colours(&mut self, colours: Colours) -> Result<(), String> {
        ask(|tx| Order::Colours(colours, tx)).unwrap_or(Err("the magnifier stopped".into()))
    }

    pub fn reset(&mut self) {
        if sender().lock().is_ok_and(|s| s.is_some()) {
            ask(Order::Reset);
        }
    }

    pub fn lens(&mut self, lens: Option<Lens>) -> Result<(), String> {
        ask(|tx| Order::Lens(lens, tx)).unwrap_or(Err("the magnifier stopped".into()))
    }
}

fn screen() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

struct State {
    started: bool,
    /// The zoom asked for; the screen may show less while stepping aside.
    level: f32,
    x: i32,
    y: i32,
    aside: bool,
    tinted: bool,
    /// The person's filter, and an agent's over it.
    person: Matrix,
    agent: Colours,
    held_until: Instant,
    last_cursor: Point,
    last_caret: Option<Rect>,
    lens: Option<crate::lens::Shown>,
}

impl State {
    fn start(&mut self) -> Result<(), String> {
        if !self.started {
            if !unsafe { MagInitialize() }.as_bool() {
                return Err("Windows would not start magnification".into());
            }
            self.started = true;
        }
        Ok(())
    }

    fn stop_if_idle(&mut self) {
        if self.started && self.level <= 1.0 && !self.tinted && self.lens.is_none() {
            unsafe {
                let _ = MagUninitialize();
            }
            self.started = false;
        }
    }

    fn view_size(&self) -> (i32, i32) {
        let (w, h) = screen();
        (
            (w as f32 / self.level).round() as i32,
            (h as f32 / self.level).round() as i32,
        )
    }

    fn shown(&self) -> View {
        if self.aside || self.level <= 1.0 {
            View::NONE
        } else {
            View {
                level: self.level,
                x: self.x,
                y: self.y,
            }
        }
    }

    fn apply(&mut self) -> Result<(), String> {
        let (w, h) = screen();
        let (vw, vh) = self.view_size();
        self.x = self.x.clamp(0, (w - vw).max(0));
        self.y = self.y.clamp(0, (h - vh).max(0));
        let view = self.shown();
        if !unsafe { MagSetFullscreenTransform(view.level, view.x, view.y) }.as_bool() {
            return Err("Windows would not zoom the screen".into());
        }
        if let Ok(mut now) = NOW.lock() {
            *now = (view, self.level > 1.0);
        }
        Ok(())
    }

    /// Moves the view as little as possible so `area` shows, keeping a margin
    /// where there is room. Returns whether it moved.
    fn show(&mut self, area: Rect, margin: i32) -> bool {
        let (vw, vh) = self.view_size();
        let along = |start: i32, size: i32, at: i32, length: i32| -> i32 {
            let margin = margin.min(((size - length) / 2).max(0));
            if length + margin * 2 > size {
                at + length / 2 - size / 2
            } else if at - margin < start {
                at - margin
            } else if at + length + margin > start + size {
                at + length + margin - size
            } else {
                start
            }
        };
        let (x, y) = (
            along(self.x, vw, area.x, area.w),
            along(self.y, vh, area.y, area.h),
        );
        let moved = (x, y) != (self.x, self.y);
        (self.x, self.y) = (x, y);
        moved
    }

    fn zoom(&mut self, level: f64, centre: Option<Point>) -> Result<(), String> {
        if level > 1.0 && process::running("magnify.exe") {
            return Err(
                "conflict: Windows Magnifier is already on; use it, or close it first".into(),
            );
        }
        self.start()?;
        self.level = level.max(1.0) as f32;
        self.aside = false;
        let (w, h) = screen();
        let (vw, vh) = self.view_size();
        let (cx, cy) = centre.unwrap_or((w / 2, h / 2));
        (self.x, self.y) = (cx - vw / 2, cy - vh / 2);
        self.last_cursor = cursor();
        self.last_caret = caret();
        let result = self.apply();
        self.stop_if_idle();
        result
    }

    fn fit(&mut self, area: Rect) -> View {
        if self.level <= 1.0 {
            return View::NONE;
        }
        let now = Instant::now();
        // Input that did not fit keeps the zoom aside until it ends.
        let held = now < self.held_until;
        self.held_until = now + HOLD;
        let (vw, vh) = self.view_size();
        let fits = area.w <= vw && area.h <= vh;
        let was_aside = self.aside;
        self.aside = !fits || (was_aside && held);
        let moved = fits && self.show(area, 0);
        if moved || was_aside != self.aside {
            let _ = self.apply();
        }
        self.shown()
    }

    /// Keeps the person's pointer and text cursor in view.
    fn follow(&mut self) {
        if self.level <= 1.0 {
            return;
        }
        let now = Instant::now();
        if now < self.held_until {
            return;
        }
        if self.aside {
            self.aside = false;
            let _ = self.apply();
        }
        let (vw, _) = self.view_size();
        let pointer = cursor();
        if pointer != self.last_cursor {
            self.last_cursor = pointer;
            let spot = Rect {
                x: pointer.0,
                y: pointer.1,
                w: 1,
                h: 1,
            };
            if self.show(spot, vw / 10) {
                let _ = self.apply();
            }
            return;
        }
        let text = caret();
        if text != self.last_caret {
            self.last_caret = text;
            if let Some(spot) = text {
                if self.show(spot, vw / 6) {
                    let _ = self.apply();
                }
            }
        }
    }

    /// Whether some other program has the screen colours changed.
    fn someone_else_tints(&self) -> bool {
        if self.tinted {
            return false;
        }
        let mut now = MAGCOLOREFFECT::default();
        if !unsafe { MagGetFullscreenColorEffect(&mut now) }.as_bool() {
            return false;
        }
        (0..25).any(|i| {
            let identity = if i % 6 == 0 { 1.0 } else { 0.0 };
            (now.transform[i] - identity).abs() > 1e-3
        })
    }

    fn tint(&mut self, person: Matrix, agent: Colours) -> Result<(), String> {
        self.start()?;
        let both = person.then(&matrix(agent, crate::white::level()));
        if !both.is_identity() && self.someone_else_tints() {
            self.stop_if_idle();
            let who = if process::running("backdrop.exe") {
                "Backdrop's colour filter is on"
            } else {
                "another program already changes the screen colours"
            };
            return Err(format!("conflict: {who}; turn it off first"));
        }
        let effect = effect(&both);
        if !unsafe { MagSetFullscreenColorEffect(&effect) }.as_bool() {
            return Err("Windows would not change the screen colours".into());
        }
        self.tinted = !both.is_identity();
        (self.person, self.agent) = (person, agent);
        self.stop_if_idle();
        Ok(())
    }

    fn set_lens(&mut self, lens: Option<Lens>) -> Result<(), String> {
        if let Some(old) = self.lens.take() {
            old.close();
        }
        if let Some(lens) = lens {
            self.start()?;
            self.lens = Some(crate::lens::open(lens)?);
        }
        self.stop_if_idle();
        Ok(())
    }

    fn reset(&mut self) {
        if let Some(old) = self.lens.take() {
            old.close();
        }
        if self.level > 1.0 {
            let _ = self.zoom(1.0, None);
        }
        if self.agent != Colours::Normal {
            let _ = self.tint(self.person, Colours::Normal);
        }
        self.level = 1.0;
        self.stop_if_idle();
    }
}

/// An agent's colours. What adds light is a share of white, which with HDR on
/// is not 1.
fn matrix(colours: Colours, white: f32) -> Matrix {
    match colours {
        Colours::Normal => Matrix::IDENTITY,
        Colours::Invert => colour::effect(Filter::Inverted, 100, false, white),
        Colours::Grayscale => colour::effect(Filter::Grayscale, 100, false, white),
        Colours::Contrast => {
            let mut m = Matrix::IDENTITY;
            for i in 0..3 {
                m.m[i][i] = 1.5;
                m.o[i] = -0.25;
            }
            colour::at_white(m, white)
        }
    }
}

fn effect(matrix: &Matrix) -> MAGCOLOREFFECT {
    let mut effect = MAGCOLOREFFECT::default();
    let m = &mut effect.transform;
    // Row = input channel, column = output channel, row 4 = offset.
    for out in 0..3 {
        for input in 0..3 {
            m[input * 5 + out] = matrix.m[out][input];
        }
        m[4 * 5 + out] = matrix.o[out];
    }
    m[3 * 5 + 3] = 1.0;
    m[4 * 5 + 4] = 1.0;
    effect
}

fn cursor() -> Point {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

/// The text cursor of the app in front, or its focused control if that is
/// small, on the desktop.
fn caret() -> Option<Rect> {
    unsafe {
        let front = GetForegroundWindow();
        let thread = GetWindowThreadProcessId(front, None);
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        GetGUIThreadInfo(thread, &mut info).ok()?;
        if !info.hwndCaret.is_invalid() {
            let r = info.rcCaret;
            let mut corner = POINT {
                x: r.left,
                y: r.top,
            };
            if ClientToScreen(info.hwndCaret, &mut corner).as_bool() {
                return Some(Rect {
                    x: corner.x,
                    y: corner.y,
                    w: (r.right - r.left).max(1),
                    h: (r.bottom - r.top).max(1),
                });
            }
        }
        if info.hwndFocus.is_invalid() {
            return None;
        }
        let mut r = Default::default();
        GetWindowRect(info.hwndFocus, &mut r).ok()?;
        let (w, h) = screen();
        let small = (r.right - r.left) < w / 3 && (r.bottom - r.top) < h / 3;
        small.then(|| Rect {
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
        })
    }
}

fn run(orders: Receiver<Order>) {
    let mut state = State {
        started: false,
        level: 1.0,
        x: 0,
        y: 0,
        aside: false,
        tinted: false,
        person: Matrix::IDENTITY,
        agent: Colours::Normal,
        held_until: Instant::now(),
        last_cursor: cursor(),
        last_caret: None,
        lens: None,
    };
    loop {
        match orders.recv_timeout(FOLLOW) {
            Ok(Order::Zoom(level, centre, reply)) => {
                let _ = reply.send(state.zoom(level, centre));
            }
            Ok(Order::Colours(colours, reply)) => {
                let _ = reply.send(state.tint(state.person, colours));
            }
            Ok(Order::Person(filter, reply)) => {
                let _ = reply.send(state.tint(filter, state.agent));
            }
            Ok(Order::Fit(area, reply)) => {
                let _ = reply.send(state.fit(area));
            }
            Ok(Order::Lens(lens, reply)) => {
                let _ = reply.send(state.set_lens(lens));
            }
            Ok(Order::Reset(reply)) => {
                state.reset();
                let _ = reply.send(());
            }
            Err(RecvTimeoutError::Timeout) => {
                state.follow();
                if let Some(lens) = state.lens.as_mut() {
                    lens.update(caret());
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                state.reset();
                return;
            }
        }
        unsafe {
            let mut message = windows::Win32::UI::WindowsAndMessaging::MSG::default();
            while windows::Win32::UI::WindowsAndMessaging::PeekMessageW(
                &mut message,
                None,
                0,
                0,
                windows::Win32::UI::WindowsAndMessaging::PM_REMOVE,
            )
            .as_bool()
            {
                windows::Win32::UI::WindowsAndMessaging::DispatchMessageW(&message);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_have_windows_layout_and_know_where_white_is() {
        let e = effect(&matrix(Colours::Invert, 2.0)).transform;
        assert_eq!((e[0], e[20], e[18], e[24]), (-1.0, 2.0, 1.0, 1.0));
        // Red in to green out is row 0, column 1.
        let sepia = colour::effect(Filter::Sepia, 100, false, 0.0);
        assert_eq!(effect(&sepia).transform[1], sepia.m[1][0]);
    }

    #[test]
    fn views_and_areas() {
        let view = View {
            level: 2.0,
            x: 100,
            y: 50,
        };
        let (w, h) = screen();
        assert!(view.shows((100, 50)));
        assert!(!view.shows((99, 50)));
        assert!(!view.shows((100 + w / 2 + 1, 50)));
        assert!(!view.shows((100, 50 + h / 2 + 1)));
        assert!(View::NONE.shows((-5, 9)));
        assert_eq!(
            around([(5, 9), (1, 20), (8, 3)]),
            Rect {
                x: 1,
                y: 3,
                w: 8,
                h: 18
            }
        );
    }
}
