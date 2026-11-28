//! Which user a process runs as.

use std::io;
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

fn sid_of_token(token: HANDLE) -> windows::core::Result<String> {
    unsafe {
        let mut size = 0;
        let _ = GetTokenInformation(token, TokenUser, None, 0, &mut size);
        // Eight-byte words keep the structure aligned.
        let mut buffer = vec![0u64; (size as usize).div_ceil(8).max(1)];
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            size,
            &mut size,
        )?;
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text)?;
        let result = text.to_string();
        LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(result.unwrap_or_default())
    }
}

fn sid_of_process(process: HANDLE) -> io::Result<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token)?;
        let sid = sid_of_token(token);
        let _ = CloseHandle(token);
        Ok(sid?)
    }
}

/// The current user's security identifier.
pub fn current_sid() -> io::Result<String> {
    sid_of_process(unsafe { GetCurrentProcess() })
}

/// The user another process runs as, if we may ask.
pub fn sid_of(pid: u32) -> io::Result<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?;
        let sid = sid_of_process(process);
        let _ = CloseHandle(process);
        sid
    }
}
