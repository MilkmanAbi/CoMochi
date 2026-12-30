//! Reading a window through UI Automation.
//!
//! The whole subtree and every property are fetched in one cached request, so
//! the cost is one cross-process round trip rather than one per property.

use crate::win;
use comochi_core::{Actions, Flags, Node, Rect, Role};
use std::collections::HashSet;
use windows::core::Interface;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData,
};
use windows::Win32::System::Variant::{VARIANT, VT_ARRAY, VT_BOOL, VT_BSTR, VT_I4, VT_R8};
use windows::Win32::UI::Accessibility::*;

const MAX_ELEMENTS: usize = 4000;
const MAX_DEPTH: usize = 40;

const PROPERTIES: &[UIA_PROPERTY_ID] = &[
    UIA_RuntimeIdPropertyId,
    UIA_ControlTypePropertyId,
    UIA_NamePropertyId,
    UIA_AutomationIdPropertyId,
    UIA_NativeWindowHandlePropertyId,
    UIA_BoundingRectanglePropertyId,
    UIA_IsEnabledPropertyId,
    UIA_IsOffscreenPropertyId,
    UIA_HasKeyboardFocusPropertyId,
    UIA_IsPasswordPropertyId,
    UIA_IsInvokePatternAvailablePropertyId,
    UIA_IsTogglePatternAvailablePropertyId,
    UIA_IsSelectionItemPatternAvailablePropertyId,
    UIA_IsExpandCollapsePatternAvailablePropertyId,
    UIA_IsValuePatternAvailablePropertyId,
    UIA_IsScrollPatternAvailablePropertyId,
    UIA_IsRangeValuePatternAvailablePropertyId,
    UIA_ValueValuePropertyId,
    UIA_ValueIsReadOnlyPropertyId,
    UIA_RangeValueValuePropertyId,
    UIA_ToggleToggleStatePropertyId,
    UIA_SelectionItemIsSelectedPropertyId,
    UIA_ExpandCollapseExpandCollapseStatePropertyId,
    UIA_WindowIsModalPropertyId,
    UIA_IsKeyboardFocusablePropertyId,
];

pub struct Walker {
    automation: IUIAutomation,
    cache: IUIAutomationCacheRequest,
}

/// One read of a window: the neutral tree plus the live element behind each
/// node's `handle`.
pub struct Tree {
    pub root: Node,
    pub elements: Vec<IUIAutomationElement>,
    pub truncated: bool,
}

struct Walk {
    elements: Vec<IUIAutomationElement>,
    native: HashSet<isize>,
    focus: Option<isize>,
    truncated: bool,
}

/// A connection to the accessibility service, for the calling thread.
pub(crate) fn automation() -> crate::Result<IUIAutomation> {
    // The first use in a process sets the service up, and fails with
    // "unspecified error" while another thread is in the middle of that, as the
    // engine and the access tools may be at start-up. So it is used once here,
    // before anyone has a connection.
    static SET_UP: std::sync::Mutex<bool> = std::sync::Mutex::new(false);
    let mut set_up = SET_UP.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: COM is initialised on every thread that reads windows.
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        if !*set_up {
            automation.CreateCacheRequest()?;
            *set_up = true;
        }
        Ok(automation)
    }
}

impl Walker {
    pub fn new() -> crate::Result<Self> {
        unsafe {
            let automation = automation()?;
            // A hung app must not hang the agent.
            if let Ok(timeouts) = automation.cast::<IUIAutomation2>() {
                let _ = timeouts.SetConnectionTimeout(2000);
                let _ = timeouts.SetTransactionTimeout(5000);
            }
            let cache = automation.CreateCacheRequest()?;
            for &property in PROPERTIES {
                cache.AddProperty(property)?;
            }
            cache.SetTreeScope(TreeScope_Subtree)?;
            cache.SetTreeFilter(&automation.ControlViewCondition()?)?;
            Ok(Walker { automation, cache })
        }
    }

    pub fn automation(&self) -> &IUIAutomation {
        &self.automation
    }

    fn element(&self, window: HWND) -> crate::Result<IUIAutomationElement> {
        // A window that is still loading, or changing under the walk, can fail
        // once and succeed a moment later.
        let mut attempts = 0;
        loop {
            let result = unsafe {
                self.automation
                    .ElementFromHandle(window)
                    .and_then(|e| e.BuildUpdatedCache(&self.cache))
            };
            attempts += 1;
            if result.is_ok() || attempts >= 3 {
                return result;
            }
            std::thread::sleep(std::time::Duration::from_millis(80));
        }
    }

    /// The same properties, of one element.
    fn single(&self) -> crate::Result<IUIAutomationCacheRequest> {
        unsafe {
            let cache = self.automation.CreateCacheRequest()?;
            for &property in PROPERTIES {
                cache.AddProperty(property)?;
            }
            cache.SetTreeScope(TreeScope_Element)?;
            Ok(cache)
        }
    }

    pub fn focused(&self) -> crate::Result<Node> {
        let element = unsafe {
            self.automation
                .GetFocusedElementBuildCache(&self.single()?)?
        };
        Ok(describe(&element))
    }

    /// The text the person has selected, if the control in use will say.
    pub fn selected(&self) -> Option<String> {
        unsafe {
            let element = self
                .automation
                .GetFocusedElementBuildCache(&self.single().ok()?)
                .ok()?;
            if describe(&element).flags.has(Flags::PASSWORD) {
                return None;
            }
            crate::act::text::selected(&element)
        }
    }

    pub fn at(&self, point: windows::Win32::Foundation::POINT) -> crate::Result<Node> {
        let element = unsafe {
            self.automation
                .ElementFromPointBuildCache(point, &self.single()?)?
        };
        Ok(describe(&element))
    }

    pub fn watch_focus(
        &self,
        handler: &IUIAutomationFocusChangedEventHandler,
    ) -> crate::Result<()> {
        unsafe {
            self.automation
                .AddFocusChangedEventHandler(&self.single()?, handler)
        }
    }

    pub fn unwatch_focus(&self, handler: &IUIAutomationFocusChangedEventHandler) {
        unsafe {
            let _ = self.automation.RemoveFocusChangedEventHandler(handler);
        }
    }

    /// Reads `window` together with its open dialogs and menus.
    pub fn snapshot(&self, window: HWND) -> crate::Result<Tree> {
        let mut walk = Walk {
            elements: Vec::new(),
            native: HashSet::new(),
            focus: win::focused_control(window).map(|h| h.0 as isize),
            truncated: false,
        };
        let top = self.element(window)?;
        let mut root = walk.node(&top, 0);
        root.flags.set(Flags::MODAL, false);

        let blocked = win::info(win::id_of(window)).is_some_and(|i| !i.enabled);
        for popup in win::popups_of(window) {
            let id = popup.0 as isize;
            let menu = win::class_name(popup) == "#32768";
            let modal = menu || blocked;
            if walk.native.contains(&id) {
                // UI Automation already lists most owned dialogs as children.
                // Some toolkits (Chromium menus and bars) list the window but
                // not what is in it, so that is read from the window itself.
                if find_window(&mut root, &walk.elements, id)
                    .is_some_and(|node| node.children.is_empty())
                {
                    if let Ok(element) = self.element(popup) {
                        let read = walk.node(&element, 1);
                        if let Some(node) = find_window(&mut root, &walk.elements, id) {
                            if !read.children.is_empty() {
                                node.children = read.children;
                            }
                        }
                    }
                }
                if modal {
                    mark_modal(&mut root, &walk.elements, id);
                }
                continue;
            }
            if let Ok(element) = self.element(popup) {
                let mut child = walk.node(&element, 1);
                child.flags.set(Flags::MODAL, modal);
                root.children.push(child);
            }
        }
        Ok(Tree {
            root,
            elements: walk.elements,
            truncated: walk.truncated,
        })
    }
}

/// One element with its properties already fetched, without what is in it.
pub fn describe(element: &IUIAutomationElement) -> Node {
    let mut walk = Walk {
        elements: Vec::new(),
        native: HashSet::new(),
        focus: None,
        truncated: false,
    };
    // Depth 1: a window here is a dialog, not the top of a tree.
    let mut node = walk.node(element, 1);
    node.handle = None;
    node
}

/// The element that stands for a native window.
fn find_window<'a>(
    node: &'a mut Node,
    elements: &[IUIAutomationElement],
    id: isize,
) -> Option<&'a mut Node> {
    let stands_for = |node: &Node| {
        node.handle
            .and_then(|h| elements.get(h as usize))
            .and_then(|e| unsafe { e.CachedNativeWindowHandle() }.ok())
            .is_some_and(|h| h.0 as isize == id)
    };
    for child in &mut node.children {
        if stands_for(child) {
            return Some(child);
        }
        if let Some(found) = find_window(child, elements, id) {
            return Some(found);
        }
    }
    None
}

fn mark_modal(node: &mut Node, elements: &[IUIAutomationElement], id: isize) {
    if let Some(found) = find_window(node, elements, id) {
        found.flags.set(Flags::MODAL, true);
    }
}

fn property(element: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> Option<VARIANT> {
    unsafe { element.GetCachedPropertyValue(id) }.ok()
}

fn flag(element: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> bool {
    property(element, id).is_some_and(|v| unsafe {
        let inner = &v.Anonymous.Anonymous;
        inner.vt == VT_BOOL && inner.Anonymous.boolVal.as_bool()
    })
}

fn integer(element: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> Option<i32> {
    let v = property(element, id)?;
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        (inner.vt == VT_I4).then(|| inner.Anonymous.lVal)
    }
}

fn number(element: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> Option<f64> {
    let v = property(element, id)?;
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        (inner.vt == VT_R8).then(|| inner.Anonymous.dblVal)
    }
}

fn string(element: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> Option<String> {
    let v = property(element, id)?;
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        (inner.vt == VT_BSTR).then(|| inner.Anonymous.bstrVal.to_string())
    }
}

fn runtime_id(element: &IUIAutomationElement) -> String {
    let Some(v) = property(element, UIA_RuntimeIdPropertyId) else {
        return String::new();
    };
    unsafe {
        let inner = &v.Anonymous.Anonymous;
        if inner.vt.0 != VT_ARRAY.0 | VT_I4.0 {
            return String::new();
        }
        let array = inner.Anonymous.parray;
        let (Ok(low), Ok(high)) = (SafeArrayGetLBound(array, 1), SafeArrayGetUBound(array, 1))
        else {
            return String::new();
        };
        let mut data: *mut core::ffi::c_void = std::ptr::null_mut();
        if high < low || SafeArrayAccessData(array, &mut data).is_err() {
            return String::new();
        }
        let parts = std::slice::from_raw_parts(data as *const i32, (high - low + 1) as usize);
        let key = parts
            .iter()
            .map(|p| format!("{p:x}"))
            .collect::<Vec<_>>()
            .join(".");
        let _ = SafeArrayUnaccessData(array);
        key
    }
}

#[allow(non_upper_case_globals)]
fn role(kind: UIA_CONTROLTYPE_ID, top: bool) -> Role {
    match kind {
        UIA_WindowControlTypeId if top => Role::Window,
        UIA_WindowControlTypeId => Role::Dialog,
        UIA_PaneControlTypeId => Role::Pane,
        UIA_GroupControlTypeId => Role::Group,
        UIA_CustomControlTypeId => Role::Custom,
        UIA_ButtonControlTypeId => Role::Button,
        UIA_SplitButtonControlTypeId => Role::SplitButton,
        UIA_EditControlTypeId => Role::Edit,
        UIA_CheckBoxControlTypeId => Role::Check,
        UIA_RadioButtonControlTypeId => Role::Radio,
        UIA_ComboBoxControlTypeId => Role::Combo,
        UIA_ListControlTypeId => Role::List,
        UIA_ListItemControlTypeId => Role::Item,
        UIA_TabControlTypeId => Role::Tabs,
        UIA_TabItemControlTypeId => Role::Tab,
        UIA_MenuBarControlTypeId => Role::MenuBar,
        UIA_MenuControlTypeId => Role::Menu,
        UIA_MenuItemControlTypeId => Role::MenuItem,
        UIA_TreeControlTypeId => Role::Tree,
        UIA_TreeItemControlTypeId => Role::Node,
        UIA_TableControlTypeId | UIA_DataGridControlTypeId => Role::Table,
        UIA_DataItemControlTypeId => Role::Row,
        UIA_HeaderControlTypeId | UIA_HeaderItemControlTypeId => Role::Header,
        UIA_HyperlinkControlTypeId => Role::Link,
        UIA_TextControlTypeId => Role::Text,
        UIA_ImageControlTypeId => Role::Image,
        UIA_SliderControlTypeId => Role::Slider,
        UIA_SpinnerControlTypeId => Role::Spinner,
        UIA_ProgressBarControlTypeId => Role::Progress,
        UIA_StatusBarControlTypeId => Role::StatusBar,
        UIA_ToolBarControlTypeId => Role::ToolBar,
        UIA_TitleBarControlTypeId => Role::TitleBar,
        UIA_ScrollBarControlTypeId => Role::ScrollBar,
        UIA_SeparatorControlTypeId => Role::Separator,
        UIA_ThumbControlTypeId => Role::Thumb,
        UIA_DocumentControlTypeId => Role::Document,
        UIA_ToolTipControlTypeId => Role::Tooltip,
        UIA_CalendarControlTypeId => Role::Calendar,
        _ => Role::Unknown,
    }
}

impl Walk {
    fn node(&mut self, element: &IUIAutomationElement, depth: usize) -> Node {
        let handle = self.elements.len() as u32;
        self.elements.push(element.clone());

        let kind = unsafe { element.CachedControlType() }.unwrap_or_default();
        let role = role(kind, depth == 0);
        let name = unsafe { element.CachedName() }
            .map(|s| s.to_string())
            .unwrap_or_default();
        let auto_id = unsafe { element.CachedAutomationId() }
            .map(|s| s.to_string())
            .unwrap_or_default();
        let rect = unsafe { element.CachedBoundingRectangle() }
            .map(|r| Rect {
                x: r.left,
                y: r.top,
                w: r.right - r.left,
                h: r.bottom - r.top,
            })
            .unwrap_or_default();
        let native = unsafe { element.CachedNativeWindowHandle() }
            .map(|h| h.0 as isize)
            .unwrap_or(0);
        if native != 0 {
            self.native.insert(native);
        }

        let mut flags = Flags::default();
        let mut actions = Actions::default();
        flags.set(
            Flags::DISABLED,
            !unsafe { element.CachedIsEnabled() }.is_ok_and(|b| b.as_bool()),
        );
        flags.set(
            Flags::OFFSCREEN,
            unsafe { element.CachedIsOffscreen() }.is_ok_and(|b| b.as_bool()),
        );
        let focused = unsafe { element.CachedHasKeyboardFocus() }.is_ok_and(|b| b.as_bool())
            // Background windows report no keyboard focus through UIA.
            || (native != 0 && self.focus == Some(native) && depth > 0);
        flags.set(Flags::FOCUSED, focused);
        let password = unsafe { element.CachedIsPassword() }.is_ok_and(|b| b.as_bool());
        flags.set(Flags::PASSWORD, password);
        flags.set(
            Flags::FOCUSABLE,
            unsafe { element.CachedIsKeyboardFocusable() }.is_ok_and(|b| b.as_bool()),
        );
        flags.set(
            Flags::MODAL,
            depth > 0 && flag(element, UIA_WindowIsModalPropertyId),
        );

        let mut value = None;
        if flag(element, UIA_IsInvokePatternAvailablePropertyId) {
            actions = actions | Actions::INVOKE;
        }
        if flag(element, UIA_IsTogglePatternAvailablePropertyId) {
            actions = actions | Actions::TOGGLE;
            match integer(element, UIA_ToggleToggleStatePropertyId) {
                Some(0) => flags.set(Flags::UNCHECKED, true),
                Some(1) => flags.set(Flags::CHECKED, true),
                Some(2) => flags.set(Flags::MIXED, true),
                _ => {}
            }
        }
        if flag(element, UIA_IsSelectionItemPatternAvailablePropertyId) {
            actions = actions | Actions::SELECT;
            flags.set(
                Flags::SELECTED,
                flag(element, UIA_SelectionItemIsSelectedPropertyId),
            );
        }
        if flag(element, UIA_IsExpandCollapsePatternAvailablePropertyId) {
            match integer(element, UIA_ExpandCollapseExpandCollapseStatePropertyId) {
                Some(0) => {
                    actions = actions | Actions::EXPAND;
                    flags.set(Flags::COLLAPSED, true);
                }
                Some(1 | 2) => {
                    actions = actions | Actions::EXPAND;
                    flags.set(Flags::EXPANDED, true);
                }
                // A leaf: nothing to open.
                _ => {}
            }
        }
        if flag(element, UIA_IsValuePatternAvailablePropertyId) {
            let readonly = flag(element, UIA_ValueIsReadOnlyPropertyId);
            flags.set(Flags::READONLY, readonly);
            if !readonly {
                actions = actions | Actions::VALUE;
            }
            // A password's text never leaves the backend.
            value = if password {
                string(element, UIA_ValueValuePropertyId).map(|v| {
                    if v.is_empty() {
                        v
                    } else {
                        "•".into()
                    }
                })
            } else {
                string(element, UIA_ValueValuePropertyId)
            };
        }
        if flag(element, UIA_IsRangeValuePatternAvailablePropertyId) {
            actions = actions | Actions::RANGE;
            if value.as_deref().is_none_or(str::is_empty) {
                value = number(element, UIA_RangeValueValuePropertyId)
                    .map(|n| format!("{}", (n * 100.0).round() / 100.0));
            }
        }
        if flag(element, UIA_IsScrollPatternAvailablePropertyId) {
            actions = actions | Actions::SCROLL;
        }
        // Static text often exposes its own label as a value.
        if matches!(role, Role::Text | Role::Link | Role::Image) && value.as_ref() == Some(&name) {
            value = None;
        }

        let mut children = Vec::new();
        if let Ok(array) = unsafe { element.GetCachedChildren() } {
            let count = unsafe { array.Length() }.unwrap_or(0);
            for i in 0..count {
                if self.elements.len() >= MAX_ELEMENTS || depth >= MAX_DEPTH {
                    self.truncated = true;
                    break;
                }
                if let Ok(child) = unsafe { array.GetElement(i) } {
                    children.push(self.node(&child, depth + 1));
                }
            }
        }

        Node {
            role,
            name,
            value,
            flags,
            actions,
            rect,
            key: runtime_id(element),
            auto_id,
            handle: Some(handle),
            children,
        }
    }
}
