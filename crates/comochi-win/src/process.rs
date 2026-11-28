use std::collections::HashMap;
use windows::core::PWSTR;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

/// Lower-case executable file name, e.g. `notepad.exe`.
pub fn exe_name(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut length = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(process);
        result.ok()?;
        let path = String::from_utf16_lossy(&buffer[..length as usize]);
        Some(path.rsplit('\\').next()?.to_lowercase())
    }
}

/// The processor time all of these processes have used so far. Processes that
/// cannot be opened (ended, or another user's) count as none.
pub fn cpu_time(pids: &[u32]) -> std::time::Duration {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::GetProcessTimes;
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    let mut total = 0u64;
    for &pid in pids {
        unsafe {
            let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                continue;
            };
            let (mut created, mut ended, mut kernel, mut user) = Default::default();
            if GetProcessTimes(process, &mut created, &mut ended, &mut kernel, &mut user).is_ok() {
                total += ticks(kernel) + ticks(user);
            }
            let _ = CloseHandle(process);
        }
    }
    // FILETIME counts 100-nanosecond steps.
    std::time::Duration::from_nanos(total.saturating_mul(100))
}

/// The processes of the app behind `pid` in its session: every process with the
/// same executable, so an app's helpers (a browser's or editor's renderers)
/// count too.
pub fn family_of(pid: u32) -> Vec<u32> {
    let (Some(exe), Some(session)) = (exe_name(pid), crate::session::of(pid)) else {
        return vec![pid];
    };
    let mut pids: Vec<u32> = crate::session::processes_in(session, &[exe.as_str()])
        .into_iter()
        .map(|(p, _)| p)
        .collect();
    if !pids.contains(&pid) {
        pids.push(pid);
    }
    pids
}

/// `pid` and every process above it, nearest first.
pub fn ancestry(pid: u32) -> Vec<u32> {
    let mut parents = HashMap::new();
    unsafe {
        if let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snapshot, &mut entry).is_ok() {
                loop {
                    parents.insert(entry.th32ProcessID, entry.th32ParentProcessID);
                    if Process32NextW(snapshot, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snapshot);
        }
    }
    let mut chain = vec![pid];
    let mut current = pid;
    while let Some(&parent) = parents.get(&current) {
        if parent == 0 || chain.contains(&parent) || chain.len() > 32 {
            break;
        }
        chain.push(parent);
        current = parent;
    }
    chain
}

/// Whether a program of this name runs in this session.
pub fn running(name: &str) -> bool {
    let mine = crate::session::of(std::process::id());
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
                let length = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
                let exe = String::from_utf16_lossy(&entry.szExeFile[..length]);
                if exe.eq_ignore_ascii_case(name) && crate::session::of(entry.th32ProcessID) == mine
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
