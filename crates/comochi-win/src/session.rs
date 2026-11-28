//! Windows child sessions: a second, private desktop for the same signed-in
//! user, with its own mouse and keyboard. The base of the separate desktop.
//!
//! A child session is opened by a Remote Desktop client connecting to it (the
//! viewer). These functions turn the feature on, find the session, start a
//! program inside it and end it.

use crate::process;
use std::path::Path;
use windows::core::{Interface, BSTR, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::RemoteDesktop::{
    ProcessIdToSessionId, WTSEnableChildSessions, WTSGetActiveConsoleSessionId,
    WTSGetChildSessionId, WTSIsChildSessionsEnabled, WTSLogoffSession,
};
use windows::Win32::System::TaskScheduler::{
    IExecAction, ITaskService, TaskScheduler, TASK_ACTION_EXEC, TASK_CREATE_OR_UPDATE,
    TASK_LOGON_INTERACTIVE_TOKEN, TASK_RUN_USE_SESSION_ID,
};
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

/// The session a process runs in.
pub fn of(pid: u32) -> Option<u32> {
    let mut session = 0;
    unsafe { ProcessIdToSessionId(pid, &mut session) }.ok()?;
    Some(session)
}

/// Whether Windows allows child sessions at all on this machine.
pub fn enabled() -> Result<bool, String> {
    let mut on = Default::default();
    unsafe { WTSIsChildSessionsEnabled(&mut on) }
        .ok()
        .map_err(|e| e.message())?;
    Ok(on.as_bool())
}

/// Turns child sessions on or off. Needs administrator rights.
pub fn set_enabled(on: bool) -> Result<(), String> {
    unsafe { WTSEnableChildSessions(on) }
        .ok()
        .map_err(|e| e.message())
}

/// This session's child session, if one is running.
pub fn child() -> Option<u32> {
    let mut id = 0;
    let found = unsafe { WTSGetChildSessionId(&mut id) }.as_bool();
    // u32::MAX means there is none, and must never reach a logoff call.
    (found && id != u32::MAX && id != 0).then_some(id)
}

/// Whether the desktop in a session is up and can run programs.
pub fn shell_running(session: u32) -> bool {
    let mut found = false;
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let pid = entry.th32ProcessID;
                if of(pid) == Some(session)
                    && process::exe_name(pid).is_some_and(|n| n == "explorer.exe")
                {
                    found = true;
                    break;
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
    found
}

/// Logs off this session's child session, and nothing else.
pub fn end_child() -> Result<bool, String> {
    let Some(child) = child() else {
        return Ok(false);
    };
    let mine = of(std::process::id()).ok_or("cannot tell which session this is")?;
    let console = unsafe { WTSGetActiveConsoleSessionId() };
    if child == mine || child == console {
        return Err(format!("refusing to log off session {child}"));
    }
    unsafe { WTSLogoffSession(None, child, true) }.map_err(|e| e.message())?;
    Ok(true)
}

/// Runs `program` as administrator and waits for it. Windows asks the person.
pub fn run_elevated(program: &Path, argument: &str) -> Result<(), String> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let verb = wide("runas");
    let file = wide(&program.to_string_lossy());
    let arguments = wide(argument);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).map_err(|e| {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                "the administrator prompt was declined".to_string()
            } else {
                format!("could not ask for administrator rights: {}", e.message())
            }
        })?;
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1;
        let read = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        match read {
            Ok(()) if code == 0 => Ok(()),
            _ => Err("the change could not be made".into()),
        }
    }
}

/// Whether a program with this executable name runs in another session than
/// this process's (seen from the separate desktop: the person's own desktop).
pub fn running_in_other_session(exe: &str) -> bool {
    let Some(mine) = of(std::process::id()) else {
        return false;
    };
    any_process(exe, |session| session != mine && session != 0)
}

/// Processes in `session` whose executable is one of `names` (lower case), as
/// (process id, name).
pub fn processes_in(session: u32, names: &[&str]) -> Vec<(u32, String)> {
    let mut found = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return found;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let length = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..length]).to_lowercase();
                if names.contains(&name.as_str()) && of(entry.th32ProcessID) == Some(session) {
                    found.push((entry.th32ProcessID, name));
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
    found
}

/// Whether a program with this executable name runs in `session`.
pub fn running_in(session: u32, exe: &str) -> bool {
    any_process(exe, |s| s == session)
}

/// Whether a process with this executable name runs in a session `wanted`
/// accepts.
fn any_process(exe: &str, wanted: impl Fn(u32) -> bool) -> bool {
    let mut found = false;
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let length = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..length]);
                if name.eq_ignore_ascii_case(exe) && of(entry.th32ProcessID).is_some_and(&wanted) {
                    found = true;
                    break;
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
    found
}

/// Quotes one argument the way Windows programs split command lines.
pub(crate) fn quoted(argument: &str) -> String {
    if !argument.is_empty() && !argument.contains([' ', '\t', '"']) {
        return argument.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in argument.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                // Backslashes before a quote must be doubled, and the quote escaped.
                out.extend(std::iter::repeat_n('\\', slashes + 1));
                slashes = 0;
            }
            _ => slashes = 0,
        }
        out.push(c);
    }
    out.extend(std::iter::repeat_n('\\', slashes));
    out.push('"');
    out
}

/// Starts a program inside another session of this user, without administrator
/// rights, through a scheduled task that is removed straight away.
pub fn launch_in(session: u32, program: &str, arguments: &[&str]) -> Result<(), String> {
    let arguments = arguments
        .iter()
        .map(|a| quoted(a))
        .collect::<Vec<_>>()
        .join(" ");
    let name = BSTR::from(format!("CoMochi-launch-{}", std::process::id()).as_str());
    let empty = VARIANT::default();
    let fail = |what: &str, e: windows::core::Error| format!("{what}: {}", e.message());
    unsafe {
        // Harmless if this thread has already joined an apartment.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| fail("no task scheduler", e))?;
        service
            .Connect(&empty, &empty, &empty, &empty)
            .map_err(|e| fail("cannot reach the task scheduler", e))?;
        let folder = service
            .GetFolder(&BSTR::from("\\"))
            .map_err(|e| fail("no task folder", e))?;
        let task = service
            .NewTask(0)
            .map_err(|e| fail("cannot make a task", e))?;
        let settings = task.Settings().map_err(|e| fail("task settings", e))?;
        // The defaults would refuse to start on battery and stop after 3 days.
        settings
            .SetDisallowStartIfOnBatteries(false.into())
            .and_then(|()| settings.SetStopIfGoingOnBatteries(false.into()))
            .and_then(|()| settings.SetExecutionTimeLimit(&BSTR::from("PT0S")))
            .and_then(|()| settings.SetPriority(5))
            .map_err(|e| fail("task settings", e))?;
        let action: IExecAction = task
            .Actions()
            .and_then(|actions| actions.Create(TASK_ACTION_EXEC))
            .and_then(|action| action.cast())
            .map_err(|e| fail("task action", e))?;
        action
            .SetPath(&BSTR::from(program))
            .and_then(|()| action.SetArguments(&BSTR::from(arguments.as_str())))
            .map_err(|e| fail("task action", e))?;
        let registered = folder
            .RegisterTaskDefinition(
                &name,
                &task,
                TASK_CREATE_OR_UPDATE.0,
                &empty,
                &empty,
                TASK_LOGON_INTERACTIVE_TOKEN,
                &empty,
            )
            .map_err(|e| fail("cannot register the task", e))?;
        let run = registered
            .RunEx(
                &empty,
                TASK_RUN_USE_SESSION_ID.0,
                session as i32,
                &BSTR::new(),
            )
            .map(|_| ())
            .map_err(|e| fail("cannot start it there", e));
        let removed = folder.DeleteTask(&name, 0);
        run?;
        removed.map_err(|e| fail("could not remove the launch task", e))
    }
}

#[cfg(test)]
mod tests {
    use super::{launch_in, of, quoted};
    use std::time::{Duration, Instant};

    /// Uses this session in place of a child session. Registers and removes a
    /// scheduled task, so it runs only when asked:
    /// `cargo build -p comochi-testapp && cargo test -p comochi-win -- --ignored`
    #[test]
    #[ignore = "registers a scheduled task on this machine"]
    fn starts_a_program_in_a_session() {
        let folder = std::env::temp_dir().join(format!("comochi launch {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let log = folder.join("started.log");
        // Test programs live a few folders below the built ones.
        let program = std::env::current_exe()
            .unwrap()
            .ancestors()
            .map(|folder| folder.join("comochi-testapp.exe"))
            .find(|path| path.exists())
            .expect("build comochi-testapp first");
        let session = of(std::process::id()).unwrap();
        launch_in(
            session,
            &program.to_string_lossy(),
            &[&log.to_string_lossy(), "launched by task"],
        )
        .unwrap();
        let start = Instant::now();
        while std::fs::read_to_string(&log).map_or(true, |t| !t.contains("ready")) {
            assert!(start.elapsed() < Duration::from_secs(15), "never started");
            std::thread::sleep(Duration::from_millis(100));
        }
        let window = crate::win::list()
            .into_iter()
            .find(|w| w.title == "launched by task")
            .expect("its window");
        // SAFETY: asks the test window to close.
        unsafe {
            use windows::Win32::Foundation::{LPARAM, WPARAM};
            use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
            PostMessageW(
                Some(crate::win::handle(window.id)),
                WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            )
            .unwrap();
        }
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn arguments_are_quoted_the_way_windows_reads_them() {
        assert_eq!(quoted("plain"), "plain");
        assert_eq!(quoted(r"C:\dir\"), r"C:\dir\");
        assert_eq!(quoted(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(quoted(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quoted(""), "\"\"");
    }
}
