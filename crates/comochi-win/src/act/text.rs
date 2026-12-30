//! Text as pages and documents offer it to screen readers: the range an
//! element covers, where its lines are, and selecting it.

use windows::Win32::Foundation::{LPARAM, RECT, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER, SAFEARRAY};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetLBound, SafeArrayGetUBound,
    SafeArrayUnaccessData,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
    IUIAutomationTextRange, UIA_TextPatternId,
};
use windows::Win32::UI::Controls::EM_GETSEL;
use windows::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_GETTEXT};

thread_local! {
    static AUTOMATION: Option<IUIAutomation> =
        // SAFETY: COM is initialised on every thread that acts.
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.ok();
}

/// How far up to look for the document that holds an element's text.
const MAX_DEPTH: usize = 60;

/// The text range an element covers, from the nearest element up its parents
/// that offers text (a web page, a document, an edit box).
pub fn range_of(element: &IUIAutomationElement) -> Option<IUIAutomationTextRange> {
    AUTOMATION.with(|automation| {
        let automation = automation.as_ref()?;
        // SAFETY: calls through live interface pointers.
        unsafe {
            let walker = automation.ControlViewWalker().ok()?;
            let mut current = element.clone();
            for _ in 0..MAX_DEPTH {
                if let Ok(text) =
                    current.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                {
                    let itself = automation
                        .CompareElements(&current, element)
                        .is_ok_and(|same| same.as_bool());
                    return if itself {
                        text.DocumentRange().ok()
                    } else {
                        text.RangeFromChild(element).ok()
                    };
                }
                current = walker.GetParentElement(&current).ok()?;
            }
            None
        }
    })
}

/// What is selected in an element, or in the document around it.
pub fn selected(element: &IUIAutomationElement) -> Option<String> {
    AUTOMATION.with(|automation| {
        let automation = automation.as_ref()?;
        // SAFETY: calls through live interface pointers.
        unsafe {
            if let Some(text) = selected_in_edit(element) {
                return Some(text);
            }
            let walker = automation.ControlViewWalker().ok()?;
            let mut current = element.clone();
            for _ in 0..MAX_DEPTH {
                if let Ok(text) =
                    current.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                {
                    let ranges = text.GetSelection().ok()?;
                    let parts: Vec<String> = (0..ranges.Length().ok()?)
                        .filter_map(|i| ranges.GetElement(i).ok()?.GetText(MOST_SELECTED).ok())
                        .map(|t| t.to_string())
                        .collect();
                    return Some(parts.join("\n"));
                }
                current = walker.GetParentElement(&current).ok()?;
            }
            None
        }
    })
}

/// Windows' oldest text box does not always offer its text in that way, but
/// answers messages.
fn selected_in_edit(element: &IUIAutomationElement) -> Option<String> {
    // SAFETY: the text buffer outlives the call that fills it.
    unsafe {
        if element.CurrentClassName().ok()? != "Edit" {
            return None;
        }
        let window = element.CurrentNativeWindowHandle().ok()?;
        let ask = |message, w: usize, l: isize| {
            let mut answer = 0;
            let (w, l) = (WPARAM(w), LPARAM(l));
            let sent = SendMessageTimeoutW(
                window,
                message,
                w,
                l,
                SMTO_ABORTIFHUNG,
                500,
                Some(&mut answer),
            );
            (sent.0 != 0).then_some(answer)
        };
        let ends = ask(EM_GETSEL, 0, 0)? as u32;
        // Longer texts do not fit this answer.
        if ends == u32::MAX {
            return None;
        }
        let (start, end) = ((ends & 0xFFFF) as usize, (ends >> 16) as usize);
        let mut text = vec![0u16; end + 1];
        let read = ask(WM_GETTEXT, text.len(), text.as_mut_ptr() as isize)?;
        text.truncate(read.min(end));
        text.get(start..).map(String::from_utf16_lossy)
    }
}

/// The most text to take from one selection.
const MOST_SELECTED: i32 = 20_000;

/// Smallest area, in pixels, that counts as where typing shows: a text box or
/// an editor, not just the caret's hidden input element.
const TYPING_AREA: i32 = 160 * 80;

/// Where typed text appears: the focused element, or the nearest element
/// around it big enough to show text (an editor's hidden input sits inside
/// the editor). Screen pixels; `None` when nothing in process `pid` has focus.
pub fn focused_area(pid: u32) -> Option<RECT> {
    AUTOMATION.with(|automation| {
        let automation = automation.as_ref()?;
        // SAFETY: calls through live interface pointers.
        unsafe {
            let walker = automation.ControlViewWalker().ok()?;
            let mut current = automation.GetFocusedElement().ok()?;
            if current.CurrentProcessId().ok()? as u32 != pid {
                return None;
            }
            for _ in 0..MAX_DEPTH {
                if let Ok(r) = current.CurrentBoundingRectangle() {
                    if (r.right - r.left) * (r.bottom - r.top) >= TYPING_AREA {
                        return Some(r);
                    }
                }
                current = walker.GetParentElement(&current).ok()?;
            }
            None
        }
    })
}

/// The rectangles of a range on screen, one per line, in order.
pub fn rectangles(range: &IUIAutomationTextRange) -> Vec<RECT> {
    // SAFETY: the array is read within its bounds and destroyed once.
    unsafe {
        let Ok(array) = range.GetBoundingRectangles() else {
            return Vec::new();
        };
        let numbers = read_doubles(array);
        let _ = SafeArrayDestroy(array);
        numbers
            .as_chunks::<4>()
            .0
            .iter()
            .map(|r| RECT {
                left: r[0].round() as i32,
                top: r[1].round() as i32,
                right: (r[0] + r[2]).round() as i32,
                bottom: (r[1] + r[3]).round() as i32,
            })
            .filter(|r| r.right > r.left && r.bottom > r.top)
            .collect()
    }
}

/// The doubles in a one-dimensional array.
///
/// # Safety
/// `array` is null or a valid array of doubles.
unsafe fn read_doubles(array: *mut SAFEARRAY) -> Vec<f64> {
    if array.is_null() {
        return Vec::new();
    }
    // SAFETY: a valid array, read within its bounds while accessed.
    unsafe {
        let (Ok(low), Ok(high)) = (SafeArrayGetLBound(array, 1), SafeArrayGetUBound(array, 1))
        else {
            return Vec::new();
        };
        let count = (high - low + 1).max(0) as usize;
        let mut data: *mut core::ffi::c_void = std::ptr::null_mut();
        if count == 0 || SafeArrayAccessData(array, &mut data).is_err() || data.is_null() {
            return Vec::new();
        }
        let numbers = std::slice::from_raw_parts(data as *const f64, count).to_vec();
        let _ = SafeArrayUnaccessData(array);
        numbers
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;
    use windows::Win32::UI::Controls::EM_SETSEL;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DispatchMessageW, GetMessageW, PostMessageW, SendMessageW, MSG,
        WINDOW_EX_STYLE, WM_QUIT, WS_POPUP,
    };

    #[test]
    fn a_selection_is_read_and_nothing_more() {
        let (send, made) = std::sync::mpsc::channel();
        // A field nobody sees, on a thread that answers for it.
        let field = std::thread::spawn(move || unsafe {
            let field = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                w!("The bus leaves at five"),
                WS_POPUP,
                0,
                0,
                200,
                30,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            send.send(field.0 as isize).unwrap();
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                DispatchMessageW(&message);
            }
        });
        let window = windows::Win32::Foundation::HWND(made.recv().unwrap() as *mut _);
        crate::init().unwrap();
        unsafe {
            SendMessageW(window, EM_SETSEL, Some(WPARAM(4)), Some(LPARAM(14)));
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
            let element = automation.ElementFromHandle(window).unwrap();
            assert_eq!(selected(&element).as_deref(), Some("bus leaves"));
            SendMessageW(window, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(0)));
            assert_eq!(selected(&element).as_deref(), Some(""));
            PostMessageW(Some(window), WM_QUIT, WPARAM(0), LPARAM(0)).unwrap();
        }
        field.join().unwrap();
    }
}
