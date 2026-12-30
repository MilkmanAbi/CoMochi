//! The engine's view of Windows. Each method here only connects the interface in
//! `comochi-core` to the module that does the work.

use crate::banner::{self, Order};
use crate::uia::Walker;
use crate::{act, capture, focus, input, settle, win};
use comochi_core::platform::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{IUIAutomation, IUIAutomationElement};

pub struct WindowsPlatform {
    walker: Rc<Walker>,
    /// How busy a window's app was just before input: window and share of one
    /// processor core.
    baseline: Option<(WindowId, f64)>,
}

impl WindowsPlatform {
    /// Call [`crate::init`] on this thread first.
    pub fn new() -> crate::Result<Self> {
        Ok(WindowsPlatform {
            walker: Rc::new(Walker::new()?),
            baseline: None,
        })
    }
}

/// The live elements of one read.
struct UiaElements {
    walker: Rc<Walker>,
    elements: Vec<IUIAutomationElement>,
    window: HWND,
}

impl UiaElements {
    fn get(&self, handle: u32) -> Result<&IUIAutomationElement, Refusal> {
        self.elements
            .get(handle as usize)
            .ok_or_else(|| Refusal::new("gone", "the element is no longer there"))
    }

    fn automation(&self) -> &IUIAutomation {
        self.walker.automation()
    }
}

impl Elements for UiaElements {
    fn name(&self, handle: u32) -> Option<String> {
        let element = self.get(handle).ok()?;
        // SAFETY: reads a property through a live interface pointer.
        unsafe { element.CurrentName() }
            .ok()
            .map(|name| name.to_string())
    }
    fn press(&self, handle: u32, rules: InputRules) -> Acted {
        act::press(self.get(handle)?, self.window, rules)
    }
    fn click(
        &self,
        handle: u32,
        button: Button,
        count: u32,
        with: Modifiers,
        rules: InputRules,
    ) -> Acted {
        act::click_element(self.get(handle)?, self.window, button, count, with, rules)
    }
    fn show(&self, handle: u32, rules: InputRules) -> Acted {
        act::show(self.get(handle)?, self.window, rules)
    }
    fn select_text(&self, from: u32, to: u32) -> Acted {
        act::select_text(self.get(from)?, self.get(to)?)
    }
    fn set_value(&self, handle: u32, value: &str) -> Acted {
        act::set_value(self.get(handle)?, value)
    }
    fn type_text(&self, handle: Option<u32>, text: &str, rules: InputRules) -> Acted {
        let element = match handle {
            Some(handle) => Some(self.get(handle)?),
            None => None,
        };
        act::type_text(self.automation(), element, self.window, text, rules)
    }
    fn scroll(&self, chain: &[u32], direction: Direction, pages: u32, rules: InputRules) -> Acted {
        let chain: Vec<&IUIAutomationElement> =
            chain.iter().filter_map(|&h| self.get(h).ok()).collect();
        act::scroll(&chain, self.window, direction, pages, rules)
    }
    fn invoke(&self, handle: u32, action: &str, rules: InputRules) -> Acted {
        act::invoke(self.get(handle)?, self.window, action, rules)
    }
    fn reveal(&self, handle: u32) -> Option<comochi_core::Rect> {
        act::reveal(self.get(handle).ok()?)
    }
    fn tab_to(&self, handle: u32, estimate: i32, rules: InputRules) -> Result<i32, Refusal> {
        act::tab_to(
            self.automation(),
            self.get(handle)?,
            self.window,
            estimate,
            rules,
        )
    }
}

/// A period of control: holds the notice, the stop key and the display.
struct WinControl {
    events_before: u64,
    linger: Duration,
    stop_key: bool,
    stop_seen: Cell<bool>,
}

impl Control for WinControl {
    fn touched(&self) -> bool {
        input::events() != self.events_before
    }
    fn stop_requested(&self) -> bool {
        let stop = self.stop_key && input::stop_pressed();
        if stop {
            self.stop_seen.set(true);
        }
        stop
    }
}

impl Drop for WinControl {
    fn drop(&mut self) {
        if self.stop_key {
            // A stop nobody has seen yet stays for the next period.
            if self.stop_seen.get() {
                input::clear_stop();
                input::disarm(Duration::ZERO);
            } else {
                input::disarm(self.linger);
            }
        }
        banner::send(Order::Release {
            linger: if self.stop_seen.get() {
                Duration::ZERO
            } else {
                self.linger
            },
        });
    }
}

impl Platform for WindowsPlatform {
    fn windows(&mut self) -> Vec<WindowInfo> {
        win::list()
    }
    fn window(&mut self, id: WindowId) -> Option<WindowInfo> {
        win::info(id)
    }
    fn read(&mut self, id: WindowId) -> Result<Reading, String> {
        let window = win::handle(id);
        let tree = self.walker.snapshot(window).map_err(|e| e.message())?;
        Ok(Reading {
            root: tree.root,
            elements: Box::new(UiaElements {
                walker: Rc::clone(&self.walker),
                elements: tree.elements,
                window,
            }),
            truncated: tree.truncated,
        })
    }
    fn popups(&mut self, id: WindowId) -> Vec<WindowId> {
        win::popups_of(win::handle(id))
            .into_iter()
            .map(win::id_of)
            .collect()
    }
    fn foreground(&mut self) -> WindowId {
        win::foreground()
    }
    fn bring_forward(&mut self, id: WindowId) -> bool {
        focus::bring_forward(win::handle(id))
    }
    fn click_at(
        &mut self,
        id: WindowId,
        x: i32,
        y: i32,
        button: Button,
        count: u32,
        with: Modifiers,
        rules: InputRules,
    ) -> Acted {
        act::click_at(win::handle(id), x, y, button, count, with, rules)
    }
    fn key(&mut self, id: WindowId, combo: &str, rules: InputRules) -> Acted {
        act::key(self.walker.automation(), win::handle(id), combo, rules)
    }
    fn gesture(&mut self, id: WindowId, gesture: &Gesture, rules: InputRules) -> Acted {
        act::gesture(win::handle(id), gesture, rules)
    }
    fn capture(&mut self, id: WindowId) -> Result<Shot, String> {
        capture::window(win::handle(id))
    }
    fn wait_unchanged(&mut self, id: WindowId, timing: Settle) -> bool {
        let before = self
            .baseline
            .take()
            .filter(|(window, _)| *window == id)
            .map_or(0.0, |(_, share)| share);
        capture::wait_unchanged(win::handle(id), timing, before)
    }
    fn note_baseline(&mut self, id: WindowId) {
        self.baseline = Some((id, capture::busy_share(win::handle(id))));
    }
    fn window_at(&mut self, (x, y): Point) -> Option<WindowId> {
        let window = win::top_level_at(x, y);
        (!window.is_invalid()).then(|| win::id_of(window))
    }
    fn read_text(
        &mut self,
        shot: &Shot,
    ) -> Result<Vec<(String, comochi_core::model::Rect)>, String> {
        crate::ocr::read(shot)
    }
    fn launch(
        &mut self,
        program: &str,
        args: &[String],
        profile: Option<&std::path::Path>,
    ) -> Result<(), String> {
        win::launch(program, args, profile)
    }
    fn running_elsewhere(&mut self, app: &str) -> bool {
        crate::session::running_in_other_session(app)
    }
    fn watch(&mut self, pid: u32) -> Box<dyn Watch> {
        Box::new(settle::Watch::new(pid))
    }
    fn activity(&mut self, pid: u32) -> Option<u64> {
        crate::pulse::count(pid)
    }
    fn guard(&mut self, id: WindowId) -> Box<dyn Guard> {
        Box::new(focus::Guard::new(win::handle(id)))
    }
    fn guard_new_windows(&mut self) -> Box<dyn Guard> {
        Box::new(focus::Guard::launch())
    }
    fn idle(&mut self) -> Duration {
        input::idle()
    }
    fn control(&mut self, request: &ControlRequest) -> Box<dyn Control> {
        input::start();
        if request.stop_key {
            input::arm();
        }
        banner::send(Order::Hold {
            text: request.banner.clone(),
            display: request.keep_display_on,
        });
        Box::new(WinControl {
            events_before: input::events(),
            linger: request.linger,
            stop_key: request.stop_key,
            stop_seen: Cell::new(false),
        })
    }
    fn secure_prompt(&mut self) -> bool {
        crate::process::running("consent.exe")
    }
    fn notify(&mut self, text: &str) {
        banner::send(Order::Notice {
            text: text.to_string(),
        });
    }
}
