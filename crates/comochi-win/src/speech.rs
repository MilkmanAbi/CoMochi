//! Speaking to the person: Windows' own voices, or their screen reader when one
//! is running, so two voices never talk at once.

use windows::core::PCWSTR;
use windows::Win32::Media::Speech::{ISpVoice, SpVoice, SPVPRI_ALERT};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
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

    /// -10 to 10.
    pub fn speed(&self, speed: i32) {
        unsafe {
            let _ = self.voice.SetRate(speed.clamp(-10, 10));
        }
    }
}
