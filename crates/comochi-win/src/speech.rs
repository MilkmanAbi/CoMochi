//! Speaking to the person: Windows' own voices, or their screen reader when one
//! is running, so two voices never talk at once.

use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Media::Speech::{
    ISpObjectToken, ISpVoice, SpObjectToken, SpVoice, SPVPRI_ALERT,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
    RRF_RT_REG_SZ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETSCREENREADER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

/// Speak flags: without waiting, replacing anything still being said, as
/// plain text (screen text must never be read as voice markup).
const ASYNC: u32 = 1;
const PURGE: u32 = 2;
const NOT_XML: u32 = 0x10;

/// Whether a screen reader such as Narrator or NVDA says it is running.
pub fn screen_reader() -> bool {
    let mut on = windows::core::BOOL(0);
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETSCREENREADER,
            0,
            Some(std::ptr::from_mut(&mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_ok() && on.as_bool()
}

#[derive(Default)]
pub struct Voice {
    voice: Option<ISpVoice>,
}

impl Voice {
    pub fn say(&mut self, text: &str) -> Result<(), String> {
        if screen_reader() {
            return crate::overlay::announce(text);
        }
        if self.voice.is_none() {
            let voice: ISpVoice = unsafe { CoCreateInstance(&SpVoice, None, CLSCTX_ALL) }
                .map_err(|e| format!("no voice: {}", e.message()))?;
            self.voice = Some(voice);
        }
        let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        let voice = self.voice.as_ref().ok_or("no voice")?;
        unsafe { voice.Speak(PCWSTR(wide.as_ptr()), ASYNC | PURGE | NOT_XML, None) }
            .map_err(|e| format!("could not speak: {}", e.message()))
    }

    /// Stops speaking.
    pub fn hush(&mut self) {
        if let Some(voice) = &self.voice {
            let empty = [0u16];
            unsafe {
                let _ = voice.Speak(PCWSTR(empty.as_ptr()), ASYNC | PURGE, None);
            }
        }
    }
}

/// The voice of the person's own tools. It comes before an agent's: Windows
/// pauses the other voice while this one speaks. It is used even beside a
/// screen reader, because the person pressed a key to hear it.
pub struct Reader {
    voice: ISpVoice,
}

impl Reader {
    pub fn new() -> Result<Reader, String> {
        let voice: ISpVoice = unsafe { CoCreateInstance(&SpVoice, None, CLSCTX_ALL) }
            .map_err(|e| format!("no voice: {}", e.message()))?;
        unsafe {
            let _ = voice.SetPriority(SPVPRI_ALERT);
        }
        Ok(Reader { voice })
    }

    pub fn say(&self, text: &str) -> Result<(), String> {
        let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        unsafe {
            self.voice
                .Speak(PCWSTR(wide.as_ptr()), ASYNC | PURGE | NOT_XML, None)
        }
        .map_err(|e| format!("could not speak: {}", e.message()))
    }

    pub fn hush(&self) {
        let empty = [0u16];
        unsafe {
            let _ = self
                .voice
                .Speak(PCWSTR(empty.as_ptr()), ASYNC | PURGE, None);
        }
    }

    /// Speaks with the first voice whose name contains `part`; empty is the
    /// usual one.
    pub fn choose(&self, part: &str) -> Result<(), String> {
        set_voice(&self.voice, part)
    }

    /// -10 to 10.
    pub fn speed(&self, speed: i32) {
        unsafe {
            let _ = self.voice.SetRate(speed.clamp(-10, 10));
        }
    }
}

pub(crate) fn set_voice(voice: &ISpVoice, part: &str) -> Result<(), String> {
    if part.is_empty() {
        return unsafe { voice.SetVoice(None) }.map_err(|e| e.message());
    }
    let part = part.to_lowercase();
    let (_, id) = voices()
        .into_iter()
        .find(|(name, _)| name.to_lowercase().contains(&part))
        .ok_or_else(|| format!("no voice is called {part}"))?;
    unsafe {
        let token: ISpObjectToken =
            CoCreateInstance(&SpObjectToken, None, CLSCTX_ALL).map_err(|e| e.message())?;
        token
            .SetId(PCWSTR::null(), &HSTRING::from(id), false)
            .and_then(|()| voice.SetVoice(&token))
            .map_err(|e| e.message())
    }
}

/// Every installed voice, by name and registry address. The newer ones are
/// listed apart by Windows but work in the same way.
pub fn voices() -> Vec<(String, String)> {
    let mut found = Vec::new();
    for list in ["Speech_OneCore", "Speech"] {
        let path = format!(r"SOFTWARE\Microsoft\{list}\Voices\Tokens");
        unsafe {
            let mut root = HKEY::default();
            let wide = HSTRING::from(&path);
            if RegOpenKeyExW(HKEY_LOCAL_MACHINE, &wide, None, KEY_READ, &mut root).is_err() {
                continue;
            }
            for at in 0.. {
                let mut key = [0u16; 256];
                let mut length = key.len() as u32;
                let name = Some(PWSTR(key.as_mut_ptr()));
                if RegEnumKeyExW(root, at, name, &mut length, None, None, None, None).is_err() {
                    break;
                }
                let key = String::from_utf16_lossy(&key[..length as usize]);
                let mut title = [0u16; 256];
                let mut size = std::mem::size_of_val(&title) as u32;
                let read = RegGetValueW(
                    root,
                    &HSTRING::from(&key),
                    PCWSTR::null(),
                    RRF_RT_REG_SZ,
                    None,
                    Some(title.as_mut_ptr().cast()),
                    Some(&mut size),
                );
                if read.is_ok() {
                    let title = String::from_utf16_lossy(&title);
                    let title = title.split('\0').next().unwrap_or("").to_string();
                    found.push((title, format!(r"HKEY_LOCAL_MACHINE\{path}\{key}")));
                }
            }
            let _ = RegCloseKey(root);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_voice_listed_can_be_chosen() {
        let _ = crate::init();
        let Ok(reader) = Reader::new() else {
            eprintln!("skipped: no voice");
            return;
        };
        for (name, _) in voices() {
            reader
                .choose(&name)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        assert!(reader.choose("nobody has this name").is_err());
        reader.choose("").unwrap();
    }
}
