//! A small box to type what you want done. An ordinary window with ordinary
//! controls, so screen readers and on-screen keyboards work in it.

use crate::focus;
use crate::overlay::text_scale;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, DeleteObject, CLEARTYPE_QUALITY, COLOR_WINDOW, DEFAULT_CHARSET, FW_NORMAL, HBRUSH,
    HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::*;

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // Clicking elsewhere means never mind.
        WM_ACTIVATE if w.0 & 0xFFFF == WA_INACTIVE as usize => {
            unsafe {
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(window, message, w, l) },
    }
}

/// Shows the box and waits; `None` if it was closed without an answer.
pub fn ask() -> Option<String> {
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance.into(),
            lpszClassName: w!("CoMochiAsk"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as usize as *mut _),
            ..Default::default()
        });
        let scale = GetDpiForSystem() as f32 / 96.0 * text_scale();
        let px = |v: f32| (v * scale) as i32;
        let screen = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let (width, height) = (px(560.0).min(screen.0 - 20), px(130.0));
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            w!("CoMochiAsk"),
            w!("CoMochi: what should I do?"),
            WS_POPUP | WS_CAPTION | WS_SYSMENU,
            (screen.0 - width) / 2,
            screen.1 / 4,
            width,
            height,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .ok()?;
        let font = CreateFontW(
            -px(18.0),
            0,
            0,
            0,
            FW_NORMAL.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            Default::default(),
            Default::default(),
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        );
        let child = |class, text: &str, style: WINDOW_STYLE, y: f32, h: f32| {
            let control = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                &HSTRING::from(text),
                WS_CHILD | WS_VISIBLE | style,
                px(14.0),
                px(y),
                width - px(28.0) - px(6.0),
                px(h),
                Some(window),
                None,
                Some(instance.into()),
                None,
            );
            if let Ok(control) = control {
                SendMessageW(
                    control,
                    WM_SETFONT,
                    Some(WPARAM(font.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
            control
        };
        // A label just before a field is its name to a screen reader.
        let label = "Say it like: click Save, or type hello into Name";
        let _ = child(w!("STATIC"), label, WINDOW_STYLE(0), 8.0, 28.0);
        let edit = child(
            w!("EDIT"),
            "",
            WS_BORDER | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            42.0,
            34.0,
        );
        let Ok(edit) = edit else {
            let _ = DestroyWindow(window);
            return None;
        };
        let _ = ShowWindow(window, SW_SHOW);
        focus::bring_forward(window);
        let _ = SetFocus(Some(edit));
        let mut answer = None;
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            if message.message == WM_KEYDOWN {
                let key = message.wParam.0 as u16;
                if key == VK_RETURN.0 {
                    let mut text = vec![0u16; 1024];
                    let length = GetWindowTextW(edit, &mut text).max(0) as usize;
                    let text = String::from_utf16_lossy(&text[..length]);
                    answer = Some(text.trim().to_string()).filter(|t| !t.is_empty());
                }
                if key == VK_RETURN.0 || key == VK_ESCAPE.0 {
                    let _ = DestroyWindow(window);
                    continue;
                }
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        let _ = DeleteObject(HGDIOBJ(font.0));
        answer
    }
}
