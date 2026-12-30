//! Whether CoMochi starts when the person signs in: the entry its installer
//! makes, which Task Manager and Settings can switch off as well.

use std::path::Path;
use windows::core::HSTRING;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
    RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
};

const VERSION: &str = r"Software\Microsoft\Windows\CurrentVersion";
const NAME: &str = "CoMochi";

pub struct Startup {
    run: HSTRING,
    /// What Task Manager keeps: an odd first byte means switched off there.
    approved: HSTRING,
}

impl Default for Startup {
    fn default() -> Self {
        Startup::under(VERSION)
    }
}

/// Whether a start-up line is for this program.
pub fn same(line: &str, program: &Path) -> bool {
    Path::new(line).as_os_str().eq_ignore_ascii_case(program)
}

fn done(code: WIN32_ERROR) -> Result<(), String> {
    match code {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        e => Err(e.to_hresult().message()),
    }
}

impl Startup {
    fn under(key: &str) -> Startup {
        Startup {
            run: HSTRING::from(format!(r"{key}\Run")),
            approved: HSTRING::from(format!(r"{key}\Explorer\StartupApproved\Run")),
        }
    }

    /// The program that starts, if one does.
    pub fn program(&self) -> Option<String> {
        let name = HSTRING::from(NAME);
        let mut line = [0u16; 1024];
        let mut length = size_of_val(&line) as u32;
        let mut state = [0u8; 64];
        let mut size = state.len() as u32;
        // SAFETY: the buffer and its size belong together.
        unsafe {
            let there = RegGetValueW(
                HKEY_CURRENT_USER,
                &self.run,
                &name,
                RRF_RT_REG_SZ,
                None,
                Some(line.as_mut_ptr().cast()),
                Some(&mut length),
            );
            let known = RegGetValueW(
                HKEY_CURRENT_USER,
                &self.approved,
                &name,
                RRF_RT_REG_BINARY,
                None,
                Some(state.as_mut_ptr().cast()),
                Some(&mut size),
            );
            if there != ERROR_SUCCESS || (known == ERROR_SUCCESS && state[0] % 2 == 1) {
                return None;
            }
        }
        let end = line.iter().position(|c| *c == 0)?;
        Some(
            String::from_utf16_lossy(&line[..end])
                .trim_matches('"')
                .into(),
        )
    }

    #[cfg(test)]
    fn is_on(&self) -> bool {
        self.program().is_some()
    }

    pub fn set(&self, on: bool, program: &Path) -> Result<(), String> {
        let name = HSTRING::from(NAME);
        // SAFETY: the value is a string with its end, of the size given.
        unsafe {
            done(RegDeleteKeyValueW(HKEY_CURRENT_USER, &self.approved, &name))?;
            if !on {
                return done(RegDeleteKeyValueW(HKEY_CURRENT_USER, &self.run, &name));
            }
            let line: Vec<u16> = format!("\"{}\"\0", program.display())
                .encode_utf16()
                .collect();
            done(RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &self.run,
                &name,
                REG_SZ.0,
                Some(line.as_ptr().cast()),
                (line.len() * 2) as u32,
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::{RegDeleteTreeW, REG_BINARY};

    #[test]
    fn on_off_and_switched_off_in_task_manager() {
        let key = format!(r"Software\CoMochi-test-{}", std::process::id());
        let startup = Startup::under(&key);
        let program = Path::new(r"C:\Program Files\CoMochi\comochi-desktop.exe");
        assert!(!startup.is_on());
        startup.set(false, program).unwrap();
        startup.set(true, program).unwrap();
        let line = startup.program().unwrap();
        assert!(same(&line, program) && !same(&line, Path::new(r"C:\other.exe")));
        for (first, on) in [(3u8, false), (2, true)] {
            let state = [first, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            let set = unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    &startup.approved,
                    &HSTRING::from(NAME),
                    REG_BINARY.0,
                    Some(state.as_ptr().cast()),
                    12,
                )
            };
            assert_eq!(set, ERROR_SUCCESS);
            assert_eq!(startup.is_on(), on);
        }
        startup.set(true, program).unwrap();
        assert!(startup.is_on());
        startup.set(false, program).unwrap();
        assert!(!startup.is_on());
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key));
        }
    }
}
