//! Speaking to the person: Windows' own voices, or their screen reader when one
//! is running, so two voices never talk at once.

use comochi_core::access::Settings;
use std::path::PathBuf;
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

/// The text as a voice should read it. English voices say "mochi" with the a of
/// "father"; spelt like this they say it with the o of "mode".
fn aloud(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for part in text.split_inclusive(|c: char| !c.is_alphanumeric()) {
        let word = part.trim_end_matches(|c: char| !c.is_alphanumeric());
        match word.to_lowercase().as_str() {
            "mochi" => out.push_str("moachi"),
            "comochi" => out.push_str("coh-moachi"),
            _ => out.push_str(word),
        }
        out.push_str(&part[word.len()..]);
    }
    out
}

/// The voice of guides and agents, in the sound the person chose.
#[derive(Default)]
pub struct Voice {
    voice: Option<ISpVoice>,
    /// Where the person's choice is kept.
    settings: PathBuf,
    /// The choice in use: part of a voice's name, and the speed.
    chosen: (String, i32),
}

impl Voice {
    pub fn new(settings: PathBuf) -> Voice {
        Voice {
            settings,
            ..Voice::default()
        }
    }

    pub fn say(&mut self, text: &str) -> Result<(), String> {
        if screen_reader() {
            return crate::overlay::announce(text);
        }
        if self.voice.is_none() {
            let voice: ISpVoice = unsafe { CoCreateInstance(&SpVoice, None, CLSCTX_ALL) }
                .map_err(|e| format!("no voice: {}", e.message()))?;
            self.voice = Some(voice);
            self.chosen = Default::default();
        }
        let voice = self.voice.as_ref().ok_or("no voice")?;
        // Read each time: the person may have just changed it.
        if let Ok(s) = Settings::load(&self.settings) {
            let wanted = (s.voice, s.speed);
            if wanted != self.chosen {
                // One that has been removed is no reason to be silent.
                let _ = set_voice(voice, &wanted.0);
                let _ = unsafe { voice.SetRate(wanted.1.clamp(-10, 10)) };
                self.chosen = wanted;
            }
        }
        let wide: Vec<u16> = aloud(text).encode_utf16().chain([0]).collect();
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
        let wide: Vec<u16> = aloud(text).encode_utf16().chain([0]).collect();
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
    use windows::Win32::Media::Audio::{WAVEFORMATEX, WAVE_FORMAT_PCM};
    use windows::Win32::Media::Speech::{ISpStream, SpStream, SPFM_CREATE_ALWAYS};

    /// From `sapi.h`: the sound is as its header says.
    const WAVE_FORMAT: windows::core::GUID =
        windows::core::GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);
    /// From `sapi.h`: a voice says each sound as it makes it.
    const PHONEME: u64 = 6;
    const PAUSE: u16 = 7;

    /// The sounds a voice makes for a text, as Windows numbers the sounds of
    /// American English. Nothing is played.
    fn sounds(name: &str, text: &str) -> windows::core::Result<Vec<u16>> {
        let file = std::env::temp_dir().join(format!("comochi-sounds-{}.wav", std::process::id()));
        let mut made = Vec::new();
        unsafe {
            let voice: ISpVoice = CoCreateInstance(&SpVoice, None, CLSCTX_ALL)?;
            let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)?;
            let format = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 1,
                nSamplesPerSec: 16_000,
                nAvgBytesPerSec: 32_000,
                nBlockAlign: 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let wanted = 1 << PHONEME | 1 << 30 | 1 << 33;
            stream.BindToFile(
                &HSTRING::from(file.as_os_str()),
                SPFM_CREATE_ALWAYS,
                Some(&WAVE_FORMAT),
                Some(&format),
                wanted,
            )?;
            voice.SetOutput(&stream, true)?;
            set_voice(&voice, name).expect(name);
            voice.Speak(&HSTRING::from(text), NOT_XML, None)?;
            stream.Close()?;
        }
        // The file lists them after the sound, 24 bytes each.
        let bytes = std::fs::read(&file).unwrap_or_default();
        let list = bytes.windows(4).rposition(|w| w == b"EVNT").map(|i| i + 8);
        for event in bytes[list.unwrap_or(bytes.len())..].as_chunks::<24>().0 {
            let sound = u16::from_le_bytes([event[16], event[17]]);
            if u64::from(event[0]) == PHONEME && sound != PAUSE {
                made.push(sound);
            }
        }
        let _ = std::fs::remove_file(&file);
        Ok(made)
    }

    #[test]
    fn mochi_is_said_with_the_o_of_mode() {
        let _ = crate::init();
        // m, the o of "mode", ch, ee.
        const MOCHI: [u16; 4] = [32, 35, 18, 28];
        for (name, _) in voices().iter().filter(|v| v.0.contains("English")) {
            // Machines that cannot record a voice have nothing to test.
            let Ok(said) = sounds(name, &aloud("Mochi")) else {
                return;
            };
            assert_eq!(said, MOCHI, "{name}");
            let said = sounds(name, &aloud("CoMochi")).unwrap();
            assert_eq!(said[..2], [30, 35], "{name}");
            assert_eq!(said[2..], MOCHI, "{name}");
        }
    }

    #[test]
    fn guides_speak_in_the_voice_the_person_chose() {
        let _ = crate::init();
        let all = voices();
        let Some((name, id)) = all.last().filter(|_| !screen_reader()) else {
            return;
        };
        let file = std::env::temp_dir().join(format!("comochi-voice-{}.json", std::process::id()));
        let mut voice = Voice::new(file.clone());
        // Nothing chosen yet, and nothing to hear.
        if voice.say("").is_err() {
            return;
        }
        let wish = Settings {
            voice: name.clone(),
            speed: -4,
            ..Settings::default()
        };
        wish.save(&file).unwrap();
        voice.say("").unwrap();
        let _ = std::fs::remove_file(&file);
        let inner = voice.voice.as_ref().unwrap();
        let (mut speed, used) = unsafe {
            let token = inner.GetVoice().unwrap();
            (0, token.GetId().unwrap().to_string().unwrap())
        };
        unsafe { inner.GetRate(&mut speed).unwrap() };
        assert_eq!((speed, used), (-4, id.clone()));
    }

    #[test]
    fn only_the_name_is_respelt() {
        assert_eq!(aloud("Hello, I'm mochi."), "Hello, I'm moachi.");
        assert_eq!(aloud("Mochi's CoMochi"), "moachi's coh-moachi");
        assert_eq!(aloud("mochis, mochictl, 餅 é"), "mochis, mochictl, 餅 é");
    }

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
