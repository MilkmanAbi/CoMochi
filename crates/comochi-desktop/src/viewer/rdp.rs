//! The Remote Desktop control built into Windows, hosted through `atl.dll` and
//! driven late-bound, so nothing needs installing.
//!
//! It connects to this session's *child session*: a second desktop for the same
//! signed-in user. Nothing of yours is shared with it: no clipboard, drives or
//! printers. Any sign-in box Windows shows is for the person; CoMochi never sees
//! or stores credentials.

use std::ffi::c_void;
use windows::core::{w, Interface, BSTR, GUID, HRESULT, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Com::{
    IDispatch, DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET, DISPATCH_PROPERTYPUT,
    DISPPARAMS,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Ole::DISPID_PROPERTYPUT;
use windows::Win32::System::Variant::{VARIANT, VT_DISPATCH, VT_I2, VT_I4};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetWindow, MoveWindow, GW_CHILD, WINDOW_EX_STYLE, WS_CHILD,
    WS_VISIBLE,
};

/// Remote Desktop client controls, newest first.
const CONTROLS: [PCWSTR; 3] = [
    w!("{A0C63C30-F08D-4AB4-907C-34905D770C7D}"),
    w!("{8B918B82-7985-4C24-89DF-C33AD2BBFBCD}"),
    w!("{A3BC03A0-041D-42E3-AD22-882B7865C9C5}"),
];

#[windows_core::interface("302D8188-0052-4807-806A-362B628F9AC5")]
unsafe trait IMsRdpExtendedSettings: windows_core::IUnknown {
    unsafe fn put_property(&self, name: *const u16, value: *const VARIANT) -> HRESULT;
    unsafe fn get_property(&self, name: *const u16, value: *mut VARIANT) -> HRESULT;
}

/// Calls an `IDispatch` member by name.
fn invoke(
    object: &IDispatch,
    name: &str,
    flags: DISPATCH_FLAGS,
    argument: Option<VARIANT>,
) -> Result<VARIANT, String> {
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let names = [PCWSTR(wide.as_ptr())];
    let mut id = 0;
    let fail = |e: windows::core::Error| format!("{name}: {}", e.message());
    unsafe {
        object
            .GetIDsOfNames(&GUID::zeroed(), names.as_ptr(), 1, 0, &mut id)
            .map_err(fail)?;
        let mut arguments: Vec<VARIANT> = argument.into_iter().collect();
        let mut put = DISPID_PROPERTYPUT;
        let setting = flags == DISPATCH_PROPERTYPUT;
        let parameters = DISPPARAMS {
            rgvarg: arguments.as_mut_ptr(),
            rgdispidNamedArgs: if setting {
                &mut put
            } else {
                std::ptr::null_mut()
            },
            cArgs: arguments.len() as u32,
            cNamedArgs: u32::from(setting),
        };
        let mut result = VARIANT::default();
        object
            .Invoke(
                id,
                &GUID::zeroed(),
                0,
                flags,
                &parameters,
                Some(&mut result),
                None,
                None,
            )
            .map_err(fail)?;
        Ok(result)
    }
}

fn put(object: &IDispatch, name: &str, value: impl Into<VARIANT>) -> Result<(), String> {
    invoke(object, name, DISPATCH_PROPERTYPUT, Some(value.into())).map(|_| ())
}

fn get(object: &IDispatch, name: &str) -> Result<VARIANT, String> {
    invoke(object, name, DISPATCH_PROPERTYGET, None)
}

fn object(of: &IDispatch, name: &str) -> Result<IDispatch, String> {
    let value = get(of, name)?;
    // SAFETY: the union holds a dispatch pointer when the type says so.
    unsafe {
        let inner = &value.Anonymous.Anonymous;
        if inner.vt == VT_DISPATCH {
            if let Some(found) = inner.Anonymous.pdispVal.as_ref() {
                return Ok(found.clone());
            }
        }
    }
    Err(format!("{name} is not an object"))
}

fn number(value: &VARIANT) -> Option<i32> {
    // SAFETY: only the field named by the type is read.
    unsafe {
        let inner = &value.Anonymous.Anonymous;
        match inner.vt {
            VT_I2 => Some(i32::from(inner.Anonymous.iVal)),
            VT_I4 => Some(inner.Anonymous.lVal),
            _ => None,
        }
    }
}

type Initialise = unsafe extern "system" fn() -> i32;
type ControlOf = unsafe extern "system" fn(HWND, *mut *mut c_void) -> HRESULT;

/// The functions of `atl.dll` that host a control in a window.
struct Atl {
    control_of: ControlOf,
}

impl Atl {
    fn load() -> Result<Atl, String> {
        unsafe {
            let library = LoadLibraryW(w!("atl.dll")).map_err(|e| e.message())?;
            let find = |name: &'static [u8]| {
                GetProcAddress(library, PCSTR(name.as_ptr()))
                    .ok_or_else(|| "atl.dll lacks the hosting functions".to_string())
            };
            let initialise: Initialise =
                std::mem::transmute::<_, Initialise>(find(b"AtlAxWinInit\0")?);
            let control_of: ControlOf =
                std::mem::transmute::<_, ControlOf>(find(b"AtlAxGetControl\0")?);
            initialise();
            Ok(Atl { control_of })
        }
    }
}

pub struct Rdp {
    /// The window holding the control.
    window: HWND,
    control: IDispatch,
}

impl Rdp {
    /// Creates the control inside `parent`. The thread must be an OLE
    /// single-threaded apartment.
    pub fn create(parent: HWND, area: RECT) -> Result<Rdp, String> {
        let atl = Atl::load()?;
        let mut last = String::new();
        for class in CONTROLS {
            let window = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("AtlAxWin"),
                    class,
                    WS_CHILD | WS_VISIBLE,
                    area.left,
                    area.top,
                    area.right - area.left,
                    area.bottom - area.top,
                    Some(parent),
                    None,
                    None,
                    None,
                )
            };
            let window = match window {
                Ok(window) => window,
                Err(e) => {
                    last = e.message();
                    continue;
                }
            };
            let mut raw = std::ptr::null_mut();
            let found = unsafe { (atl.control_of)(window, &mut raw) };
            let control = (found.is_ok() && !raw.is_null())
                // SAFETY: on success `raw` is an interface pointer we own.
                .then(|| unsafe { windows::core::IUnknown::from_raw(raw) })
                .and_then(|unknown| unknown.cast::<IDispatch>().ok())
                .filter(|control| get(control, "Connected").is_ok());
            match control {
                Some(control) => return Ok(Rdp { window, control }),
                None => unsafe {
                    last = "the control is not available".into();
                    let _ = DestroyWindow(window);
                },
            }
        }
        Err(format!("no Remote Desktop control: {last}"))
    }

    /// Points the control at the child session, sharing nothing with it.
    pub fn configure(&self, width: i32, height: i32) -> Result<(), String> {
        let control = &self.control;
        put(control, "Server", BSTR::from("localhost"))?;
        put(control, "DesktopWidth", width)?;
        put(control, "DesktopHeight", height)?;
        put(control, "ColorDepth", 32)?;

        let advanced = object(control, "AdvancedSettings9")?;
        put(&advanced, "EnableCredSspSupport", true)?;
        for (name, on) in [
            ("SmartSizing", true),
            ("RedirectClipboard", false),
            ("RedirectDrives", false),
            ("RedirectPrinters", false),
            ("RedirectPorts", false),
            ("RedirectSmartCards", false),
            ("EnableAutoReconnect", false),
            ("GrabFocusOnConnect", false),
        ] {
            let result = put(&advanced, name, on);
            // Sharing must be off; the comforts are optional.
            if name.starts_with("Redirect") {
                result?;
            }
        }
        // The connection never leaves this machine.
        let _ = put(&advanced, "AuthenticationLevel", 0);
        // Key combinations stay on your side.
        if let Ok(secured) = object(control, "SecuredSettings3") {
            let _ = put(&secured, "KeyboardHookMode", 0);
        }

        let extended: IMsRdpExtendedSettings = control.cast().map_err(|e| e.message())?;
        let name = BSTR::from("ConnectToChildSession");
        let yes = VARIANT::from(true);
        unsafe { extended.put_property(name.as_ptr(), &yes) }
            .ok()
            .map_err(|e| format!("cannot ask for the child session: {}", e.message()))
    }

    pub fn connect(&self) -> Result<(), String> {
        invoke(&self.control, "Connect", DISPATCH_METHOD, None).map(|_| ())
    }

    /// Gives the control the keyboard.
    pub fn focus(&self) {
        unsafe {
            let inner = GetWindow(self.window, GW_CHILD).unwrap_or(self.window);
            let _ = SetFocus(Some(inner));
        }
    }

    pub fn disconnect(&self) {
        if self.connected() != 0 {
            let _ = invoke(&self.control, "Disconnect", DISPATCH_METHOD, None);
        }
    }

    /// 0 not connected, 1 connected, 2 connecting.
    pub fn connected(&self) -> i32 {
        get(&self.control, "Connected")
            .ok()
            .and_then(|v| number(&v))
            .unwrap_or(0)
    }

    /// Why the last connection ended.
    pub fn disconnect_reason(&self) -> i32 {
        get(&self.control, "ExtendedDisconnectReason")
            .ok()
            .and_then(|v| number(&v))
            .unwrap_or(0)
    }

    pub fn resize(&self, area: RECT) {
        unsafe {
            let _ = MoveWindow(
                self.window,
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                true,
            );
        }
    }
}
