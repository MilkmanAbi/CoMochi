//! Power requests, power-plan settings and battery state.
//!
//! Follows the Caffeinate-Everything project, which verified this behaviour on a
//! Modern Standby laptop.

use comochi_core::awake::{Power, PowerStatus, Setting, Values};
use std::collections::HashMap;
use windows::core::{GUID, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, LocalFree, ERROR_ACCESS_DENIED, ERROR_SUCCESS, HANDLE, HLOCAL, WAIT_TIMEOUT,
    WIN32_ERROR,
};
use windows::Win32::System::Power::{
    GetPwrCapabilities, GetSystemPowerStatus, PowerClearRequest, PowerCreateRequest,
    PowerGetActiveScheme, PowerReadACValueIndex, PowerReadDCValueIndex,
    PowerRequestDisplayRequired, PowerRequestSystemRequired, PowerSetActiveScheme, PowerSetRequest,
    PowerWriteACValueIndex, PowerWriteDCValueIndex, SetThreadExecutionState, ES_DISPLAY_REQUIRED,
    ES_SYSTEM_REQUIRED, POWER_REQUEST_TYPE, SYSTEM_POWER_CAPABILITIES, SYSTEM_POWER_STATUS,
};
use windows::Win32::System::SystemServices::POWER_REQUEST_CONTEXT_VERSION;
use windows::Win32::System::Threading::{
    OpenProcess, WaitForSingleObject, POWER_REQUEST_CONTEXT_SIMPLE_STRING, PROCESS_SYNCHRONIZE,
    REASON_CONTEXT, REASON_CONTEXT_0,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT,
};

const BUTTONS: GUID = GUID::from_u128(0x4f971e89_eebd_4455_a8de_9e59040e7347);
const LID_ACTION: GUID = GUID::from_u128(0x5ca83367_6e45_459f_a27b_476b1d01c936);
const SLEEP: GUID = GUID::from_u128(0x238c9fa8_0aad_41ed_83f4_97be242c8f20);
const SLEEP_TIMEOUT: GUID = GUID::from_u128(0x29f6c1db_86da_48c5_9fdb_f2b67b1f44da);

fn ids(setting: Setting) -> (GUID, GUID) {
    match setting {
        Setting::LidAction => (BUTTONS, LID_ACTION),
        Setting::SleepTimeout => (SLEEP, SLEEP_TIMEOUT),
    }
}

fn check(error: WIN32_ERROR, what: &str) -> Result<(), String> {
    if error == ERROR_SUCCESS {
        Ok(())
    } else if error == ERROR_ACCESS_DENIED {
        Err(format!(
            "not allowed to {what}; a policy may be locking the power plan"
        ))
    } else {
        Err(format!("could not {what} (error {})", error.0))
    }
}

fn parse_plan(plan: &str) -> Result<GUID, String> {
    u128::from_str_radix(plan, 16)
        .map(GUID::from_u128)
        .map_err(|_| "bad power plan id".into())
}

#[derive(Default)]
pub struct WindowsPower {
    /// The power request, and what it currently asks for.
    request: Option<HANDLE>,
    system: bool,
    display: bool,
    /// Held open so a reused process id is never mistaken for the original.
    watched: HashMap<u32, HANDLE>,
}

impl WindowsPower {
    pub fn new() -> Self {
        WindowsPower::default()
    }

    fn request(&mut self) -> Result<HANDLE, String> {
        if let Some(handle) = self.request {
            return Ok(handle);
        }
        let mut reason: Vec<u16> = "CoMochi is keeping this PC awake"
            .encode_utf16()
            .chain([0])
            .collect();
        let context = REASON_CONTEXT {
            Version: POWER_REQUEST_CONTEXT_VERSION,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 {
                SimpleReasonString: PWSTR(reason.as_mut_ptr()),
            },
        };
        // SAFETY: the system copies the reason before the call returns.
        let handle = unsafe { PowerCreateRequest(&context) }
            .map_err(|e| format!("no power request: {}", e.message()))?;
        self.request = Some(handle);
        Ok(handle)
    }

    fn toggle(handle: HANDLE, kind: POWER_REQUEST_TYPE, on: bool) -> Result<(), String> {
        let result = unsafe {
            if on {
                PowerSetRequest(handle, kind)
            } else {
                PowerClearRequest(handle, kind)
            }
        };
        result.map_err(|e| e.message())
    }
}

impl Power for WindowsPower {
    fn status(&mut self) -> PowerStatus {
        let mut power = SYSTEM_POWER_STATUS::default();
        let mut capabilities = SYSTEM_POWER_CAPABILITIES::default();
        let known = unsafe { GetSystemPowerStatus(&mut power) }.is_ok();
        let capable = unsafe { GetPwrCapabilities(&mut capabilities) };
        // 128 means no system battery; 255 means unknown.
        let has_battery = known && power.BatteryFlag != 128 && power.BatteryFlag != 255;
        PowerStatus {
            has_battery,
            on_battery: has_battery && power.ACLineStatus == 0,
            percent: (has_battery && power.BatteryLifePercent <= 100)
                .then_some(power.BatteryLifePercent),
            modern_standby: capable && capabilities.AoAc,
            has_lid: capable && capabilities.LidPresent,
        }
    }

    fn hold(&mut self, system: bool, display: bool) -> Result<(), String> {
        if !system && !display && self.request.is_none() {
            return Ok(());
        }
        let handle = self.request()?;
        if system != self.system {
            Self::toggle(handle, PowerRequestSystemRequired, system)?;
            self.system = system;
        }
        if display != self.display {
            Self::toggle(handle, PowerRequestDisplayRequired, display)?;
            self.display = display;
        }
        Ok(())
    }

    fn plan(&mut self) -> Result<String, String> {
        let mut scheme: *mut GUID = std::ptr::null_mut();
        check(
            unsafe { PowerGetActiveScheme(None, &mut scheme) },
            "read the active power plan",
        )?;
        // SAFETY: on success the pointer is a GUID we must free.
        unsafe {
            let id = (*scheme).to_u128();
            LocalFree(Some(HLOCAL(scheme.cast())));
            Ok(format!("{id:032x}"))
        }
    }

    fn read(&mut self, plan: &str, setting: Setting) -> Result<Values, String> {
        let plan = parse_plan(plan)?;
        let (group, id) = ids(setting);
        let mut values = Values { ac: 0, dc: 0 };
        unsafe {
            check(
                PowerReadACValueIndex(None, Some(&plan), Some(&group), Some(&id), &mut values.ac),
                "read a power setting",
            )?;
            check(
                WIN32_ERROR(PowerReadDCValueIndex(
                    None,
                    Some(&plan),
                    Some(&group),
                    Some(&id),
                    &mut values.dc,
                )),
                "read a power setting",
            )?;
        }
        Ok(values)
    }

    fn write(&mut self, plan: &str, setting: Setting, values: Values) -> Result<(), String> {
        let active = self.plan()?;
        let target = parse_plan(plan)?;
        let (group, id) = ids(setting);
        unsafe {
            check(
                PowerWriteACValueIndex(None, &target, Some(&group), Some(&id), values.ac),
                "change a power setting",
            )?;
            check(
                WIN32_ERROR(PowerWriteDCValueIndex(
                    None,
                    &target,
                    Some(&group),
                    Some(&id),
                    values.dc,
                )),
                "change a power setting",
            )?;
            // Applying the active plan again makes new values take effect now.
            if plan == active {
                check(
                    PowerSetActiveScheme(None, Some(&target)),
                    "apply the power plan",
                )?;
            }
        }
        Ok(())
    }

    fn process_running(&mut self, pid: u32) -> bool {
        let handle = match self.watched.get(&pid) {
            Some(&handle) => handle,
            None => match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
                Ok(handle) => {
                    self.watched.insert(pid, handle);
                    handle
                }
                // It exists but may not be opened.
                Err(e) => return e.code() == ERROR_ACCESS_DENIED.to_hresult(),
            },
        };
        let running = unsafe { WaitForSingleObject(handle, 0) } == WAIT_TIMEOUT;
        if !running {
            self.watched.remove(&pid);
            unsafe {
                let _ = CloseHandle(handle);
            }
        }
        running
    }

    fn wake_display(&mut self) {
        unsafe {
            SetThreadExecutionState(ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED);
        }
        // A movement of zero counts as input and wakes a dark screen without
        // moving the pointer.
        let nudge = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: MOUSEEVENTF_MOVE,
                    dwExtraInfo: crate::input::OURS,
                    ..Default::default()
                },
            },
        };
        unsafe {
            SendInput(&[nudge], std::mem::size_of::<INPUT>() as i32);
        }
    }
}

impl Drop for WindowsPower {
    fn drop(&mut self) {
        // Closing the request handle releases it.
        for handle in self
            .request
            .take()
            .into_iter()
            .chain(std::mem::take(&mut self.watched).into_values())
        {
            unsafe {
                let _ = CloseHandle(handle);
            }
        }
    }
}
