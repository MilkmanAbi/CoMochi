//! Text as pages and documents offer it to screen readers: the range an
//! element covers, where its lines are, and selecting it.

use windows::Win32::Foundation::RECT;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER, SAFEARRAY};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetLBound, SafeArrayGetUBound,
    SafeArrayUnaccessData,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
    IUIAutomationTextRange, UIA_TextPatternId,
};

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
