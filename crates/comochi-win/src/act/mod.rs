//! Acting on elements.
//!
//! Which routes are used depends on the [`InputRules`] of the mode:
//! accessibility patterns first, then either posted messages (`posted.rs`, which
//! leave the person's pointer and focus alone) or real input (`real.rs`). Where
//! nothing allowed would work, the action is refused with a reason; it never
//! silently does nothing on purpose.

pub mod keys;
mod pen;
mod posted;
mod real;
pub(crate) mod text;
mod touch;

use crate::win;
use comochi_core::platform::{Acted, Button, Direction, Gesture, InputRules, Modifiers, Refusal};
use comochi_core::Rect;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::core::{Interface, BSTR};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{WM_CLOSE, WM_VSCROLL};

/// How long to wait for an accessibility call before assuming it is blocked by
/// the dialog it just opened.
const CALL_TIMEOUT: Duration = Duration::from_millis(900);

pub(crate) fn password() -> Refusal {
    Refusal::new("password", "password fields are for the user to fill")
}

fn failed(error: windows::core::Error) -> Refusal {
    Refusal::new("failed", error.message())
}

fn real_wanted(rules: InputRules) -> bool {
    rules.real_input && rules.prefer_real
}

/// Millisecond sleeps while it lives, for pointer and pen moves that must be
/// evenly paced. Windows otherwise sleeps in steps of about 15.6 ms.
pub(crate) struct FineTimer;

impl FineTimer {
    pub(crate) fn new() -> Self {
        // SAFETY: plain call; undone in Drop.
        unsafe { windows::Win32::Media::timeBeginPeriod(1) };
        FineTimer
    }
}

impl Drop for FineTimer {
    fn drop(&mut self) {
        // SAFETY: pairs the call in `new`.
        unsafe { windows::Win32::Media::timeEndPeriod(1) };
    }
}

struct Movable<T>(T);
// SAFETY: interface pointers obtained in the multithreaded apartment may be
// called from any thread of that apartment.
unsafe impl<T> Send for Movable<T> {}

/// Runs a call that may not return until a dialog it opens is closed.
fn detached<T: 'static>(
    target: T,
    rung: &'static str,
    call: fn(&T) -> windows::core::Result<()>,
) -> Acted {
    let (send, receive) = mpsc::channel();
    let target = Movable(target);
    std::thread::spawn(move || {
        let target = target;
        let joined = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let result = call(&target.0).map_err(|e| e.message());
        let _ = send.send(result);
        drop(target);
        if joined {
            unsafe { CoUninitialize() };
        }
    });
    match receive.recv_timeout(CALL_TIMEOUT) {
        Ok(Ok(())) => Ok(rung),
        Ok(Err(message)) => Err(Refusal::new("failed", message)),
        Err(_) => Ok("pending"),
    }
}

fn pattern<T: Interface>(element: &IUIAutomationElement, id: UIA_PATTERN_ID) -> Option<T> {
    unsafe { element.GetCurrentPatternAs::<T>(id) }.ok()
}

fn require_enabled(element: &IUIAutomationElement) -> Result<(), Refusal> {
    match unsafe { element.CurrentIsEnabled() } {
        Ok(enabled) if !enabled.as_bool() => Err(Refusal::new("disabled", "element is disabled")),
        Ok(_) => Ok(()),
        Err(e) => Err(Refusal::new("gone", e.message())),
    }
}

fn refuse_password(element: &IUIAutomationElement) -> Result<(), Refusal> {
    if unsafe { element.CurrentIsPassword() }.is_ok_and(|b| b.as_bool()) {
        Err(password())
    } else {
        Ok(())
    }
}

/// Refuses if keyboard focus is in a password field.
fn refuse_focused_password(automation: &IUIAutomation) -> Result<(), Refusal> {
    match unsafe { automation.GetFocusedElement() } {
        Ok(focused) => refuse_password(&focused),
        Err(_) => Ok(()),
    }
}

fn native_handle(element: &IUIAutomationElement) -> Option<HWND> {
    unsafe { element.CurrentNativeWindowHandle() }
        .ok()
        .filter(|h| !h.is_invalid())
}

fn centre(element: &IUIAutomationElement) -> Result<(i32, i32), Refusal> {
    let r = unsafe { element.CurrentBoundingRectangle() }.map_err(failed)?;
    if r.right <= r.left || r.bottom <= r.top {
        return Err(Refusal::new("no_area", "element has no clickable area"));
    }
    Ok(((r.left + r.right) / 2, (r.top + r.bottom) / 2))
}

/// The window a point belongs to: a dialog or menu lies over its owner.
fn surface_at(window: HWND, x: i32, y: i32) -> HWND {
    win::popups_of(window)
        .into_iter()
        .find(|&popup| {
            let r = win::frame_rect(popup);
            x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h
        })
        .unwrap_or(window)
}

/// The primary action of an element: what a single click would do.
pub fn press(element: &IUIAutomationElement, window: HWND, rules: InputRules) -> Acted {
    require_enabled(element)?;
    if let Some(p) = pattern::<IUIAutomationInvokePattern>(element, UIA_InvokePatternId) {
        return detached(p, "invoke", |p| unsafe { p.Invoke() });
    }
    if let Some(p) = pattern::<IUIAutomationTogglePattern>(element, UIA_TogglePatternId) {
        return detached(p, "toggle", |p| unsafe { p.Toggle() });
    }
    if let Some(p) =
        pattern::<IUIAutomationSelectionItemPattern>(element, UIA_SelectionItemPatternId)
    {
        return detached(p, "select", |p| unsafe { p.Select() });
    }
    if let Some(p) =
        pattern::<IUIAutomationExpandCollapsePattern>(element, UIA_ExpandCollapsePatternId)
    {
        let state = unsafe { p.CurrentExpandCollapseState() }.map_err(failed)?;
        if state == ExpandCollapseState_Collapsed {
            return detached(p, "expand", |p| unsafe { p.Expand() });
        }
        if state != ExpandCollapseState_LeafNode {
            return detached(p, "collapse", |p| unsafe { p.Collapse() });
        }
        return click_element(
            element,
            window,
            Button::Left,
            1,
            Modifiers::default(),
            rules,
        );
    }
    if let Some(p) =
        pattern::<IUIAutomationLegacyIAccessiblePattern>(element, UIA_LegacyIAccessiblePatternId)
    {
        if unsafe { p.CurrentDefaultAction() }.is_ok_and(|a| !a.is_empty()) {
            return detached(p, "msaa", |p| unsafe { p.DoDefaultAction() });
        }
    }
    click_element(
        element,
        window,
        Button::Left,
        1,
        Modifiers::default(),
        rules,
    )
}

/// Asks the app to scroll an element into view, and waits for the scroll to
/// end. False if the app cannot.
fn scroll_into_view(element: &IUIAutomationElement) -> bool {
    let Some(p) = pattern::<IUIAutomationScrollItemPattern>(element, UIA_ScrollItemPatternId)
    else {
        return false;
    };
    let scrolled = unsafe { p.ScrollIntoView() }.is_ok();
    if scrolled {
        // Scrolling is often animated: the rectangle moves for a while.
        still_rect(element);
    }
    scrolled
}

/// The element's rectangle once it has stopped moving (smooth scrolling,
/// animations), or as it is after about a second.
fn still_rect(element: &IUIAutomationElement) -> Option<RECT> {
    let read = || unsafe { element.CurrentBoundingRectangle() }.ok();
    let start = Instant::now();
    let mut last = read();
    loop {
        std::thread::sleep(Duration::from_millis(60));
        let now = read();
        let same = match (&last, &now) {
            (Some(a), Some(b)) => {
                a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
            }
            _ => false,
        };
        if same || start.elapsed() > Duration::from_millis(1200) {
            return now;
        }
        last = now;
    }
}

/// The first line of a piece of text, for elements whose rectangle covers
/// several lines: its middle may be blank, or another element's text.
fn first_line(element: &IUIAutomationElement) -> Option<RECT> {
    let kind = unsafe { element.CurrentControlType() }.ok()?;
    if kind != UIA_TextControlTypeId && kind != UIA_HyperlinkControlTypeId {
        return None;
    }
    let range = text::range_of(element)?;
    text::rectangles(&range).into_iter().next()
}

/// The point to click on an element: the middle of its first line of text, or
/// of the element.
fn aim_point(element: &IUIAutomationElement) -> Result<(i32, i32), Refusal> {
    if let Some(r) = first_line(element).filter(|r| r.right > r.left && r.bottom > r.top) {
        return Ok(((r.left + r.right) / 2, (r.top + r.bottom) / 2));
    }
    centre(element)
}

/// A pointer click at the middle of an element.
pub fn click_element(
    element: &IUIAutomationElement,
    window: HWND,
    button: Button,
    count: u32,
    with: Modifiers,
    rules: InputRules,
) -> Acted {
    // A pointer can only reach what is in view.
    if unsafe { element.CurrentIsOffscreen() }.is_ok_and(|b| b.as_bool()) {
        bring_into_view(element, window, rules);
    }
    let (x, y) = aim_point(element)?;
    click_at(window, x, y, button, count, with, rules)
}

/// Clicks a screen position of `window` or one of its dialogs.
pub fn click_at(
    window: HWND,
    x: i32,
    y: i32,
    button: Button,
    count: u32,
    with: Modifiers,
    rules: InputRules,
) -> Acted {
    let surface = surface_at(window, x, y);
    if with.any() {
        // Held keys need the real keyboard, so the real pointer.
        if !rules.real_input {
            return Err(Refusal::new(
                "needs_foreground",
                "shift and ctrl clicks need the real pointer",
            ));
        }
        return real::click(surface, x, y, button, count, with);
    }
    if real_wanted(rules) {
        return real::click(surface, x, y, button, count, with);
    }
    match posted::click(surface, x, y, button, count) {
        Err(r) if r.code == "needs_foreground" && rules.real_input => {
            real::click(surface, x, y, button, count, with)
        }
        result => result,
    }
}

/// Whether most of `r` lies inside the window's visible frame.
fn in_view(window: HWND, r: &RECT) -> bool {
    let frame = win::frame_rect(window);
    let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    r.right > r.left
        && r.bottom > r.top
        && cx >= frame.x
        && cy >= frame.y
        && cx < frame.x + frame.w
        && cy < frame.y + frame.h
}

/// Brings an element into the window's view: the app's own scroll first, then
/// the wheel toward it, checking where it ended up each time. Its rectangle
/// once in view.
fn bring_into_view(
    element: &IUIAutomationElement,
    window: HWND,
    rules: InputRules,
) -> Option<RECT> {
    scroll_into_view(element);
    let mut rect = still_rect(element)?;
    let offscreen = || unsafe { element.CurrentIsOffscreen() }.is_ok_and(|b| b.as_bool());
    for _ in 0..12 {
        if in_view(window, &rect) && !offscreen() {
            return Some(rect);
        }
        if !rules.real_input {
            return None;
        }
        // The wheel, in the middle of the window, toward the element.
        let frame = win::frame_rect(window);
        let (mx, my) = (frame.x + frame.w / 2, frame.y + frame.h / 2);
        let middle = (rect.top + rect.bottom) / 2;
        let direction = if middle < frame.y + frame.h / 4 {
            Direction::Up
        } else {
            Direction::Down
        };
        let distance = (middle - my).unsigned_abs();
        // About 100 pixels a notch; a little short, so it does not overshoot.
        let notches = (distance / 120).clamp(1, 15);
        real::wheel(surface_at(window, mx, my), mx, my, direction, notches).ok()?;
        rect = still_rect(element)?;
    }
    in_view(window, &rect).then_some(rect)
}

/// `scroll REF 0`: the element into view, or a refusal saying why not.
pub fn show(element: &IUIAutomationElement, window: HWND, rules: InputRules) -> Acted {
    match bring_into_view(element, window, rules) {
        Some(_) => Ok("shown"),
        None if !rules.real_input => Err(Refusal::new(
            "needs_foreground",
            "the app could not scroll it into view itself; the wheel needs the real pointer",
        )),
        None => Err(Refusal::new(
            "not_shown",
            "it could not be brought into view; it may be hidden or in a part that does not scroll",
        )),
    }
}

/// Selects text from the start of `from` to the end of `to`, through the text
/// the page or document offers to screen readers.
pub fn select_text(from: &IUIAutomationElement, to: &IUIAutomationElement) -> Acted {
    let start = text::range_of(from).ok_or_else(|| {
        Refusal::new(
            "unsupported",
            "this app does not offer its text for selecting; try click @x,y 3 or a drag",
        )
    })?;
    let end = text::range_of(to)
        .ok_or_else(|| Refusal::new("unsupported", "the second element has no text range"))?;
    unsafe {
        start
            .MoveEndpointByRange(
                TextPatternRangeEndpoint_End,
                &end,
                TextPatternRangeEndpoint_End,
            )
            .map_err(failed)?;
        start.Select().map_err(failed)?;
    }
    Ok("selected")
}

/// Replaces the whole value of a text field, combo box or slider.
pub fn set_value(element: &IUIAutomationElement, text: &str) -> Acted {
    require_enabled(element)?;
    refuse_password(element)?;
    if let Some(p) = pattern::<IUIAutomationValuePattern>(element, UIA_ValuePatternId) {
        if unsafe { p.CurrentIsReadOnly() }.is_ok_and(|b| b.as_bool()) {
            return Err(Refusal::new("readonly", "value is read-only"));
        }
        unsafe { p.SetValue(&BSTR::from(text)) }.map_err(failed)?;
        return Ok("value");
    }
    if let Some(p) = pattern::<IUIAutomationRangeValuePattern>(element, UIA_RangeValuePatternId) {
        let number: f64 = text
            .trim()
            .parse()
            .map_err(|_| Refusal::new("bad_value", "this control takes a number"))?;
        unsafe { p.SetValue(number) }.map_err(failed)?;
        return Ok("range");
    }
    Err(Refusal::new("unsupported", "element has no settable value"))
}

/// Appends to a value, for controls that take no input in the background.
fn append_value(element: &IUIAutomationElement, text: &str) -> Option<Acted> {
    let p = pattern::<IUIAutomationValuePattern>(element, UIA_ValuePatternId)?;
    if unsafe { p.CurrentIsReadOnly() }.is_ok_and(|b| b.as_bool()) {
        return None;
    }
    Some(
        unsafe { p.CurrentValue() }
            .and_then(|current| {
                let mut value = current.to_string();
                value.push_str(text);
                unsafe { p.SetValue(&BSTR::from(value.as_str())) }
            })
            .map(|()| "value-append")
            .map_err(failed),
    )
}

/// Types with the keyboard after putting focus on the element.
fn type_real(
    automation: &IUIAutomation,
    element: Option<&IUIAutomationElement>,
    window: HWND,
    text: &str,
) -> Acted {
    real::ensure_front(window)?;
    if let Some(element) = element {
        unsafe { element.SetFocus() }.map_err(failed)?;
        std::thread::sleep(Duration::from_millis(20));
    }
    refuse_focused_password(automation)?;
    real::type_text(window, text)
}

/// Inserts text at the caret.
pub fn type_text(
    automation: &IUIAutomation,
    element: Option<&IUIAutomationElement>,
    window: HWND,
    text: &str,
    rules: InputRules,
) -> Acted {
    if let Some(element) = element {
        require_enabled(element)?;
        refuse_password(element)?;
    }
    let native = match element {
        Some(element) => native_handle(element),
        None => win::focused_control(window),
    };
    // Classic edit controls take characters directly: exact, in any mode.
    if let Some(control) = native.filter(|&h| posted::is_edit_class(&win::class_name(h))) {
        return posted::type_text(control, text);
    }
    if real_wanted(rules) {
        return type_real(automation, element, window, text);
    }
    if let Some(result) = element.and_then(|e| append_value(e, text)) {
        return result;
    }
    if rules.real_input {
        return type_real(automation, element, window, text);
    }
    Err(Refusal::new(
        "needs_foreground",
        "no background text route for this control",
    ))
}

/// Presses a key or shortcut in `window`.
pub fn key(automation: &IUIAutomation, window: HWND, text: &str, rules: InputRules) -> Acted {
    let combo = keys::parse(text)
        .ok_or_else(|| Refusal::new("bad_key", format!("unknown key `{text}`")))?;
    if keys::reaches_shell(&combo) {
        return Err(Refusal::new(
            "denied",
            "shortcuts that reach the Windows shell are not allowed",
        ));
    }
    if combo.modifiers == [keys::ALT] && combo.key == keys::F4 {
        // Alt+F4 means "close", which has a message of its own.
        posted::post(window, WM_CLOSE, 0, LPARAM(0))?;
        return Ok("wm_close");
    }
    let real = |combo: &keys::Combo| {
        real::ensure_front(window)?;
        if combo.character.is_some() {
            refuse_focused_password(automation)?;
        }
        real::key(window, combo)
    };
    if real_wanted(rules) {
        return real(&combo);
    }
    match posted::key(window, &combo) {
        Err(r) if r.code == "needs_foreground" && rules.real_input => real(&combo),
        result => result,
    }
}

/// Scrolls the first scrollable element in `chain` (innermost first).
pub fn scroll(
    chain: &[&IUIAutomationElement],
    window: HWND,
    direction: Direction,
    pages: u32,
    rules: InputRules,
) -> Acted {
    let vertical = matches!(direction, Direction::Up | Direction::Down);
    let forward = matches!(direction, Direction::Down | Direction::Right);
    let pages = pages.clamp(1, 50);
    for element in chain {
        let Some(p) = pattern::<IUIAutomationScrollPattern>(element, UIA_ScrollPatternId) else {
            continue;
        };
        let scrollable = unsafe {
            if vertical {
                p.CurrentVerticallyScrollable()
            } else {
                p.CurrentHorizontallyScrollable()
            }
        };
        if !scrollable.is_ok_and(|b| b.as_bool()) {
            continue;
        }
        let amount = if forward {
            ScrollAmount_LargeIncrement
        } else {
            ScrollAmount_LargeDecrement
        };
        for _ in 0..pages {
            let (h, v) = if vertical {
                (ScrollAmount_NoAmount, amount)
            } else {
                (amount, ScrollAmount_NoAmount)
            };
            unsafe { p.Scroll(h, v) }.map_err(failed)?;
        }
        return Ok("scroll");
    }
    // The wheel works almost everywhere, when real input is allowed.
    if rules.real_input {
        if let Some(Ok((x, y))) = chain.first().map(|e| centre(e)) {
            let notches = pages * real::NOTCHES_PER_PAGE;
            return real::wheel(surface_at(window, x, y), x, y, direction, notches);
        }
    }
    if vertical {
        if let Some(target) = chain.iter().find_map(|e| native_handle(e)) {
            // SB_PAGEUP = 2, SB_PAGEDOWN = 3.
            for _ in 0..pages {
                posted::post(target, WM_VSCROLL, if forward { 3 } else { 2 }, LPARAM(0))?;
            }
            return Ok("wm_scroll");
        }
    }
    Err(Refusal::new("unsupported", "nothing here can scroll"))
}

/// A named secondary action.
pub fn invoke(
    element: &IUIAutomationElement,
    window: HWND,
    action: &str,
    rules: InputRules,
) -> Acted {
    require_enabled(element)?;
    let unsupported = || Refusal::new("unsupported", format!("element cannot {action}"));
    match action {
        "invoke" => {
            let p = pattern::<IUIAutomationInvokePattern>(element, UIA_InvokePatternId)
                .ok_or_else(unsupported)?;
            detached(p, "invoke", |p| unsafe { p.Invoke() })
        }
        "toggle" => {
            let p = pattern::<IUIAutomationTogglePattern>(element, UIA_TogglePatternId)
                .ok_or_else(unsupported)?;
            detached(p, "toggle", |p| unsafe { p.Toggle() })
        }
        "select" => {
            let p =
                pattern::<IUIAutomationSelectionItemPattern>(element, UIA_SelectionItemPatternId)
                    .ok_or_else(unsupported)?;
            detached(p, "select", |p| unsafe { p.Select() })
        }
        "expand" | "collapse" => {
            let p =
                pattern::<IUIAutomationExpandCollapsePattern>(element, UIA_ExpandCollapsePatternId)
                    .ok_or_else(unsupported)?;
            if action == "expand" {
                detached(p, "expand", |p| unsafe { p.Expand() })
            } else {
                detached(p, "collapse", |p| unsafe { p.Collapse() })
            }
        }
        "show" => {
            if scroll_into_view(element) {
                Ok("shown")
            } else {
                Err(unsupported())
            }
        }
        "focus" => {
            if !rules.real_input {
                return Err(Refusal::new(
                    "needs_foreground",
                    "focusing can bring the window forward",
                ));
            }
            real::ensure_front(window)?;
            unsafe { element.SetFocus() }.map_err(failed)?;
            Ok("focus")
        }
        _ => Err(Refusal::new(
            "bad_action",
            "actions: invoke toggle select expand collapse show focus",
        )),
    }
}

/// A gesture at screen points inside `window` or its dialogs.
pub fn gesture(window: HWND, gesture: &Gesture, rules: InputRules) -> Acted {
    let at = match gesture {
        Gesture::Wheel { at, .. }
        | Gesture::Drag { from: at, .. }
        | Gesture::Hover { at, .. }
        | Gesture::Tap { at, .. }
        | Gesture::Hold { at, .. }
        | Gesture::Swipe { at, .. }
        | Gesture::Pinch { at, .. }
        | Gesture::Rotate { at, .. } => *at,
        Gesture::Draw { strokes } => strokes
            .first()
            .and_then(|s| s.first())
            .copied()
            .ok_or_else(|| Refusal::new("bad_gesture", "nothing to draw"))?,
    };
    let surface = surface_at(window, at.0, at.1);
    if let Gesture::Wheel {
        at,
        direction,
        notches,
    } = gesture
    {
        if real_wanted(rules) {
            return real::wheel(surface, at.0, at.1, *direction, *notches);
        }
        return match posted::wheel(surface, at.0, at.1, *direction, *notches) {
            Err(r) if r.code == "needs_foreground" && rules.real_input => {
                real::wheel(surface, at.0, at.1, *direction, *notches)
            }
            result => result,
        };
    }
    if !rules.real_input {
        return Err(Refusal::new(
            "needs_foreground",
            "this needs the real pointer or a finger",
        ));
    }
    match gesture {
        Gesture::Drag { from, to, button } => real::drag(surface, *from, *to, *button),
        Gesture::Hover { at, millis } => real::hover(surface, at.0, at.1, *millis),
        Gesture::Tap { at, count } => touch::tap(surface, *at, *count),
        Gesture::Hold { at, millis } => touch::hold(surface, *at, *millis),
        Gesture::Swipe { at, by, fingers } => touch::swipe(surface, *at, *by, *fingers),
        Gesture::Pinch { at, scale } => touch::pinch(surface, *at, *scale),
        Gesture::Rotate { at, degrees } => touch::rotate(surface, *at, *degrees),
        Gesture::Draw { strokes } => pen::draw(surface, strokes),
        Gesture::Wheel { .. } => unreachable!("handled above"),
    }
}

/// Scrolls an element into view if it is out of it; its rectangle now.
pub fn reveal(element: &IUIAutomationElement) -> Option<Rect> {
    if unsafe { element.CurrentIsOffscreen() }.is_ok_and(|b| b.as_bool()) {
        scroll_into_view(element);
    }
    let r = unsafe { element.CurrentBoundingRectangle() }.ok()?;
    Some(Rect {
        x: r.left,
        y: r.top,
        w: r.right - r.left,
        h: r.bottom - r.top,
    })
}

/// Most Tab presses in one step.
const MOST_TABS: i32 = 60;

/// Whether keyboard focus is on `element`. In the background only native
/// controls can be told apart, through the window's own focus.
fn has_focus(
    automation: &IUIAutomation,
    element: &IUIAutomationElement,
    window: HWND,
    rules: InputRules,
) -> Option<bool> {
    if rules.real_input {
        let focused = unsafe { automation.GetFocusedElement() }.ok()?;
        return Some(
            unsafe { automation.CompareElements(element, &focused) }.is_ok_and(|b| b.as_bool()),
        );
    }
    let native = native_handle(element)?;
    Some(win::focused_control(window) == Some(native))
}

/// Something that names the focus, to notice Tab going all the way round.
fn focus_mark(automation: &IUIAutomation, window: HWND, rules: InputRules) -> Option<String> {
    if rules.real_input {
        let focused = unsafe { automation.GetFocusedElement() }.ok()?;
        let id = unsafe { focused.GetRuntimeId() }.ok()?;
        return Some(format!("{:?}", id));
    }
    win::focused_control(window).map(|h| format!("{:?}", h.0))
}

fn press_tab(window: HWND, count: i32, backwards: bool, rules: InputRules) -> Result<(), Refusal> {
    let combo = keys::Combo {
        modifiers: if backwards { vec![keys::SHIFT] } else { vec![] },
        key: keys::TAB,
        character: None,
    };
    for _ in 0..count {
        if rules.real_input {
            real::key(window, &combo)?;
        } else {
            posted::key(window, &combo)?;
        }
    }
    Ok(())
}

/// Moves focus with Tab, one press at a time, checking after each where focus
/// went. The estimate gives the direction, and says when going on means Tab has
/// gone all the way round.
pub fn tab_to(
    automation: &IUIAutomation,
    element: &IUIAutomationElement,
    window: HWND,
    estimate: i32,
    rules: InputRules,
) -> Result<i32, Refusal> {
    require_enabled(element)?;
    if !unsafe { element.CurrentIsKeyboardFocusable() }.is_ok_and(|b| b.as_bool()) {
        return Err(Refusal::new(
            "not_focusable",
            "Tab cannot reach this element; click it instead",
        ));
    }
    let unknown = || {
        Refusal::new(
            "needs_foreground",
            "focus inside this app cannot be followed in the background",
        )
    };
    if has_focus(automation, element, window, rules).ok_or_else(unknown)? {
        return Ok(0);
    }
    if rules.real_input {
        real::ensure_front(window)?;
    }
    // Shift cannot be posted, so in the background Tab only goes forwards.
    let backwards = estimate < 0 && rules.real_input;
    let sign = if backwards { -1 } else { 1 };
    let start = focus_mark(automation, window, rules);
    let mut used = 0;
    while used < MOST_TABS {
        let before = focus_mark(automation, window, rules);
        press_tab(window, 1, backwards, rules)?;
        used += 1;
        // Wait for focus to move, briefly: some stops are not reported.
        let pressed = Instant::now();
        while focus_mark(automation, window, rules) == before
            && pressed.elapsed() < Duration::from_millis(150)
        {
            std::thread::sleep(Duration::from_millis(10));
        }
        if has_focus(automation, element, window, rules).ok_or_else(unknown)? {
            return Ok(sign * used);
        }
        if used > 1 && focus_mark(automation, window, rules) == start {
            return Err(Refusal::new(
                "not_reached",
                "Tab went all the way round without reaching it; click it instead",
            ));
        }
    }
    Err(Refusal::new(
        "not_reached",
        format!("{used} presses of Tab did not reach it; click it instead"),
    ))
}
