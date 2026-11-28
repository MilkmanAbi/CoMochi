//! Message cards in the corner of the screen. They are ordinary windows with
//! real buttons, so screen readers, the keyboard and a single click all reach
//! them, and they never take focus from what the person is doing.
//!
//! Cards are plainly CoMochi's: they say so, carry no links, and look nothing
//! like Windows' own security prompts.

use comochi_core::notify::{Kind, Notice, Reply};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::Duration;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect, GetDC,
    GetSysColor, InvalidateRect, ReleaseDC, SelectObject, SetBkMode, SetTextColor,
    CLEARTYPE_QUALITY, COLOR_HIGHLIGHT, COLOR_WINDOW, COLOR_WINDOWTEXT, DEFAULT_CHARSET,
    DT_CALCRECT, DT_NOPREFIX, DT_WORDBREAK, FW_BOLD, FW_NORMAL, FW_SEMIBOLD, HFONT, HGDIOBJ,
    PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The card window class, for tests and tools.
pub const CLASS: PCWSTR = w!("CoMochiCard");
const MOST_CARDS: usize = 3;
/// Cards that need nothing from the person go after this long.
const LINGER_MS: u32 = 12_000;
const STOP: usize = 900;
const CLOSE: usize = 901;
const OPTION: usize = 1000;

enum Order {
    Show(Notice),
    Dismiss(u64),
}

static REPLIES: Mutex<Vec<(u64, Reply)>> = Mutex::new(Vec::new());

fn sender() -> &'static Mutex<Option<Sender<Order>>> {
    static SENDER: Mutex<Option<Sender<Order>>> = Mutex::new(None);
    &SENDER
}

fn send(order: Order) -> Result<(), String> {
    let mut slot = sender().lock().map_err(|_| "card thread poisoned")?;
    if slot.is_none() {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || run(rx));
        *slot = Some(tx);
    }
    slot.as_ref()
        .and_then(|tx| tx.send(order).ok())
        .ok_or_else(|| "the cards have stopped".to_string())
}

pub fn show(notice: &Notice) -> Result<(), String> {
    send(Order::Show(notice.clone()))
}

pub fn dismiss(id: u64) {
    if sender().lock().is_ok_and(|s| s.is_some()) {
        let _ = send(Order::Dismiss(id));
    }
}

/// What the person pressed since the last call.
pub fn replies() -> Vec<(u64, Reply)> {
    REPLIES
        .lock()
        .map(|mut r| std::mem::take(&mut *r))
        .unwrap_or_default()
}

struct Card {
    notice: Notice,
    window: HWND,
    /// Order of creation, for stacking.
    serial: u64,
}

struct Style {
    /// The person's text size, applied to fonts and card width.
    text: f32,
    title: HFONT,
    body: HFONT,
    button: HFONT,
    scale: i32,
    contrast: bool,
}

thread_local! {
    static CARDS: RefCell<BTreeMap<u64, Card>> = const { RefCell::new(BTreeMap::new()) };
    static STYLE: RefCell<Option<Style>> = const { RefCell::new(None) };
}

fn s(v: i32) -> i32 {
    STYLE.with_borrow(|st| st.as_ref().map_or(v, |st| v * st.scale / 96))
}

/// Card width, wider for larger text.
fn card_width() -> i32 {
    let text = STYLE.with_borrow(|st| st.as_ref().map_or(1.0, |st| st.text));
    s((400.0 * text.min(1.6)) as i32)
}

fn high_contrast() -> bool {
    let mut contrast = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            Some(std::ptr::from_mut(&mut contrast).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
            && contrast.dwFlags.contains(HCF_HIGHCONTRASTON)
    }
}

fn font(size: i32, weight: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -size,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            Default::default(),
            Default::default(),
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        )
    }
}

fn style() {
    STYLE.with_borrow_mut(|st| {
        if st.is_none() {
            let scale = unsafe { GetDpiForSystem() }.max(96) as i32;
            let text = crate::overlay::text_scale();
            let px = |v: i32| (v as f32 * text) as i32 * scale / 96;
            *st = Some(Style {
                text,
                title: font(px(14), FW_BOLD.0 as i32),
                body: font(px(19), FW_SEMIBOLD.0 as i32),
                button: font(px(16), FW_NORMAL.0 as i32),
                scale,
                contrast: high_contrast(),
            });
        }
    });
}

fn colours() -> (COLORREF, COLORREF, COLORREF) {
    let contrast = STYLE.with_borrow(|st| st.as_ref().is_some_and(|s| s.contrast));
    unsafe {
        if contrast {
            (
                COLORREF(GetSysColor(COLOR_WINDOW)),
                COLORREF(GetSysColor(COLOR_WINDOWTEXT)),
                COLORREF(GetSysColor(COLOR_HIGHLIGHT)),
            )
        } else {
            // Dark card, white text, warm accent: not the blue of Windows prompts.
            (
                COLORREF(0x0020_181C),
                COLORREF(0x00FF_FFFF),
                COLORREF(0x0040_C4FF),
            )
        }
    }
}

fn heading(kind: Kind) -> String {
    format!("CoMochi \u{00B7} {}", kind.title())
}

/// Height of wrapped text in a width.
fn text_height(window: HWND, text: &str, font: HFONT, width: i32) -> i32 {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let mut r = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: 0,
    };
    unsafe {
        let dc = GetDC(Some(window));
        let old = SelectObject(dc, HGDIOBJ(font.0));
        DrawTextW(
            dc,
            &mut wide,
            &mut r,
            DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
        );
        SelectObject(dc, old);
        ReleaseDC(Some(window), dc);
    }
    r.bottom
}

/// Layout inside a card: (title top, body top, body height, bar top, buttons top, height).
fn layout(window: HWND, notice: &Notice) -> (i32, i32, i32, i32, i32, i32) {
    let width = card_width();
    let pad = s(16);
    let (title_font, body_font) = STYLE.with_borrow(|st| {
        let st = st.as_ref().expect("style");
        (st.title, st.body)
    });
    let title_h = text_height(window, &heading(notice.kind), title_font, width - pad * 3);
    let body_top = pad + title_h + s(6);
    let body_h = text_height(window, &notice.text, body_font, width - pad * 2 - s(6));
    let mut y = body_top + body_h + s(10);
    let bar = y;
    if notice.percent.is_some() {
        y += s(8) + s(10);
    }
    let buttons = y;
    y += s(36) * notice.options.len().div_ceil(2).max(1) as i32 + s(4);
    (pad, body_top, body_h, bar, buttons, y + pad - s(4))
}

fn add_button(parent: HWND, id: usize, text: &str, (x, y, w, h): (i32, i32, i32, i32)) {
    let label = HSTRING::from(text);
    unsafe {
        if let Ok(button) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("BUTTON"),
            &label,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP,
            x,
            y,
            w,
            h,
            Some(parent),
            Some(HMENU(id as *mut _)),
            None,
            None,
        ) {
            let font = STYLE.with_borrow(|st| st.as_ref().map(|st| st.button));
            if let Some(font) = font {
                SendMessageW(
                    button,
                    WM_SETFONT,
                    Some(WPARAM(font.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
        }
    }
}

fn buttons(window: HWND, notice: &Notice, top: i32) {
    let width = card_width();
    let pad = s(16);
    let full = width - pad * 2;
    let (h, gap) = (s(32), s(8));
    // The close button, top right, on every card.
    add_button(
        window,
        CLOSE,
        "\u{2715}",
        (width - pad - s(28), s(8), s(28), s(26)),
    );
    match notice.kind {
        Kind::Ask => {
            let half = (full - gap) / 2;
            for (i, option) in notice.options.iter().enumerate() {
                let x = pad + (i as i32 % 2) * (half + gap);
                let y = top + (i as i32 / 2) * (h + s(4));
                add_button(window, OPTION + i, option, (x, y, half, h));
            }
        }
        Kind::Progress => add_button(window, STOP, "Stop the assistant", (pad, top, full, h)),
        Kind::Stuck => {
            let half = (full - gap) / 2;
            add_button(window, CLOSE, "OK", (pad, top, half, h));
            add_button(
                window,
                STOP,
                "Stop the assistant",
                (pad + half + gap, top, half, h),
            );
        }
        _ => add_button(window, CLOSE, "OK", (pad, top, s(120), h)),
    }
}

/// Stacks cards from the bottom right corner up, newest at the bottom.
fn arrange() {
    let mut work = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(std::ptr::from_mut(&mut work).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    let margin = s(16);
    CARDS.with_borrow(|cards| {
        let mut order: Vec<&Card> = cards.values().collect();
        order.sort_by_key(|c| std::cmp::Reverse(c.serial));
        let mut bottom = work.bottom - margin;
        for card in order {
            let mut r = RECT::default();
            unsafe {
                let _ = GetWindowRect(card.window, &mut r);
                let height = r.bottom - r.top;
                let _ = SetWindowPos(
                    card.window,
                    Some(HWND_TOPMOST),
                    work.right - margin - (r.right - r.left),
                    bottom - height,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                bottom -= height + s(10);
            }
        }
    });
}

fn close(id: u64) {
    let card = CARDS.with_borrow_mut(|cards| cards.remove(&id));
    if let Some(card) = card {
        unsafe {
            let _ = DestroyWindow(card.window);
        }
        arrange();
    }
}

fn reply(id: u64, answer: Reply) {
    if let Ok(mut replies) = REPLIES.lock() {
        replies.push((id, answer));
    }
    close(id);
}

fn card_of(window: HWND) -> Option<(u64, Notice)> {
    CARDS.with_borrow(|cards| {
        cards
            .values()
            .find(|c| c.window == window)
            .map(|c| (c.notice.id, c.notice.clone()))
    })
}

fn paint(window: HWND) {
    let Some((_, notice)) = card_of(window) else {
        return;
    };
    let (background, text, accent) = colours();
    let (title_font, body_font) = STYLE.with_borrow(|st| {
        let st = st.as_ref().expect("style");
        (st.title, st.body)
    });
    let (title_top, body_top, body_h, bar, _, _) = layout(window, &notice);
    let width = card_width();
    let pad = s(16);
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(window, &mut ps);
        let mut all = RECT::default();
        let _ = GetClientRect(window, &mut all);
        let fill = |r: &RECT, c: COLORREF| {
            let brush = CreateSolidBrush(c);
            FillRect(dc, r, brush);
            let _ = DeleteObject(HGDIOBJ(brush.0));
        };
        fill(&all, background);
        // A stripe down the left edge, in the accent colour.
        fill(
            &RECT {
                left: 0,
                top: 0,
                right: s(6),
                bottom: all.bottom,
            },
            accent,
        );
        SetBkMode(dc, TRANSPARENT);
        let draw = |words: &str, font: HFONT, colour: COLORREF, r: RECT| {
            let mut wide: Vec<u16> = words.encode_utf16().collect();
            let mut r = r;
            SelectObject(dc, HGDIOBJ(font.0));
            SetTextColor(dc, colour);
            DrawTextW(dc, &mut wide, &mut r, DT_WORDBREAK | DT_NOPREFIX);
        };
        draw(
            &heading(notice.kind),
            title_font,
            accent,
            RECT {
                left: pad,
                top: title_top,
                right: width - pad * 3,
                bottom: body_top,
            },
        );
        draw(
            &notice.text,
            body_font,
            text,
            RECT {
                left: pad,
                top: body_top,
                right: width - pad,
                bottom: body_top + body_h,
            },
        );
        if let Some(percent) = notice.percent {
            let track = RECT {
                left: pad,
                top: bar,
                right: width - pad,
                bottom: bar + s(8),
            };
            fill(&track, COLORREF(0x0050_4848));
            let done = (track.right - track.left) * i32::from(percent) / 100;
            fill(
                &RECT {
                    right: track.left + done,
                    ..track
                },
                accent,
            );
        }
        let _ = EndPaint(window, &ps);
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_PAINT => {
            paint(window);
            return LRESULT(0);
        }
        WM_COMMAND => {
            if let Some((id, notice)) = card_of(window) {
                match w.0 & 0xFFFF {
                    STOP => reply(id, Reply::Stop),
                    CLOSE => reply(id, Reply::Dismissed),
                    n if n >= OPTION => {
                        if let Some(option) = notice.options.get(n - OPTION) {
                            reply(id, Reply::Chose(option.clone()));
                        }
                    }
                    _ => {}
                }
            }
            return LRESULT(0);
        }
        WM_TIMER => {
            if let Some((id, _)) = card_of(window) {
                close(id);
            }
            return LRESULT(0);
        }
        // Clicking a card never takes focus from the person's app.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, w, l) }
}

fn create(notice: &Notice, serial: u64) -> Option<HWND> {
    style();
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW).ok()?,
            ..Default::default()
        });
        // The window's name is the message, so screen readers read it.
        let name = HSTRING::from(format!("{}: {}", heading(notice.kind), notice.text));
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS,
            &name,
            WS_POPUP | WS_BORDER,
            0,
            0,
            card_width(),
            s(100),
            None,
            None,
            Some(instance.into()),
            None,
        )
        .ok()?;
        // Rounded corners on Windows 11.
        let round: u32 = 2;
        let _ = DwmSetWindowAttribute(
            window,
            DWMWINDOWATTRIBUTE(33),
            std::ptr::from_ref(&round).cast(),
            4,
        );
        CARDS.with_borrow_mut(|cards| {
            cards.insert(
                notice.id,
                Card {
                    notice: notice.clone(),
                    window,
                    serial,
                },
            )
        });
        Some(window)
    }
}

fn place(window: HWND, notice: &Notice) {
    let (_, _, _, _, buttons_top, height) = layout(window, notice);
    unsafe {
        // Replace any buttons from an earlier version of the card.
        while let Ok(child) = GetWindow(window, GW_CHILD) {
            let _ = DestroyWindow(child);
        }
        let _ = SetWindowPos(
            window,
            None,
            0,
            0,
            card_width(),
            height,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    buttons(window, notice, buttons_top);
    unsafe {
        let _ = InvalidateRect(Some(window), None, true);
        let _ = KillTimer(Some(window), 1);
        if !notice.kind.stays() {
            SetTimer(Some(window), 1, LINGER_MS, None);
        }
    }
}

fn run(orders: Receiver<Order>) {
    let mut serial = 0;
    loop {
        match orders.recv_timeout(Duration::from_millis(50)) {
            Ok(Order::Show(notice)) => {
                let existing = CARDS.with_borrow_mut(|cards| {
                    cards.get_mut(&notice.id).map(|c| {
                        c.notice = notice.clone();
                        c.window
                    })
                });
                let fresh = existing.is_none();
                serial += 1;
                if let Some(window) = existing.or_else(|| create(&notice, serial)) {
                    place(window, &notice);
                    if fresh {
                        let _ = unsafe {
                            SetWindowTextW(
                                window,
                                &HSTRING::from(format!(
                                    "{}: {}",
                                    heading(notice.kind),
                                    notice.text
                                )),
                            )
                        };
                        crate::overlay::announce(&format!(
                            "{}. {}",
                            notice.kind.title(),
                            notice.text
                        ))
                        .ok();
                    }
                }
                // Too many: the oldest that needs nothing goes, else the oldest.
                let extra = CARDS.with_borrow(|cards| {
                    (cards.len() > MOST_CARDS).then(|| {
                        let mut all: Vec<(&u64, &Card)> = cards.iter().collect();
                        all.sort_by_key(|(_, c)| (c.notice.kind.stays(), c.serial));
                        *all[0].0
                    })
                });
                if let Some(id) = extra {
                    close(id);
                }
                arrange();
            }
            Ok(Order::Dismiss(id)) => close(id),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}
