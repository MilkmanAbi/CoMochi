//! Listens for one sentence with the recogniser built into Windows. It runs on
//! this computer and works offline: no sound leaves it. The microphone is open
//! only from the person's key press until they have spoken, or a few seconds.

use comochi_core::access::hear::Vocabulary;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};
use windows::core::{Interface, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Media::Speech::{
    ISpGrammarBuilder, ISpMMSysAudio, ISpPhrase, ISpRecoGrammar, ISpRecognizer, ISpStream,
    SPRAF_Active, SPRAF_Dynamic, SPRAF_TopLevel, SpInprocRecognizer, SpMMAudioIn, SpStream,
    SPEI_END_SR_STREAM, SPEI_FALSE_RECOGNITION, SPEI_RECOGNITION, SPEI_SOUND_END, SPEI_SOUND_START,
    SPET_LPARAM_IS_OBJECT, SPEVENT, SPFM_OPEN_READONLY, SPLO_STATIC, SPRS_ACTIVE, SPSTATEHANDLE,
    SPWT_LEXICAL,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

/// From `sapi.h`: a transition that takes free speech.
const DICTATION: SPSTATEHANDLE = SPSTATEHANDLE(-3isize as *mut core::ffi::c_void);
/// From `sapi.h`: the whole phrase.
const WHOLE: u32 = u32::MAX;

pub enum From {
    Microphone,
    /// A recording, for tests.
    #[cfg_attr(not(test), allow(dead_code))]
    File(PathBuf),
}

/// What to expect.
pub enum For<'a> {
    /// A wish: names on screen, verbs and commands.
    Wish(&'a Vocabulary),
    /// Anything at all.
    Speech,
}

fn interest() -> u64 {
    // The two reserved bits show that the mask was meant.
    let bit = |id: i32| 1u64 << id;
    bit(30)
        | bit(33)
        | bit(SPEI_RECOGNITION.0)
        | bit(SPEI_FALSE_RECOGNITION.0)
        | bit(SPEI_END_SR_STREAM.0)
        | bit(SPEI_SOUND_START.0)
        | bit(SPEI_SOUND_END.0)
}

struct Rules<'a> {
    builder: &'a ISpGrammarBuilder,
}

impl Rules<'_> {
    fn state(&self, near: SPSTATEHANDLE) -> windows::core::Result<SPSTATEHANDLE> {
        let mut state = SPSTATEHANDLE::default();
        unsafe { self.builder.CreateNewState(near, &mut state)? };
        Ok(state)
    }

    fn words(
        &self,
        from: SPSTATEHANDLE,
        to: SPSTATEHANDLE,
        text: &str,
    ) -> windows::core::Result<()> {
        unsafe {
            self.builder.AddWordTransition(
                from,
                to,
                &HSTRING::from(text),
                windows::core::w!(" "),
                SPWT_LEXICAL,
                1.0,
                std::ptr::null(),
            )
        }
    }

    /// Any words at all, one or more. Returns the state after them.
    fn free(&self, from: SPSTATEHANDLE) -> windows::core::Result<SPSTATEHANDLE> {
        let after = self.state(from)?;
        for start in [from, after] {
            unsafe {
                // Takes one word; the second is a loop.
                self.builder
                    .AddRuleTransition(start, after, DICTATION, 1.0, std::ptr::null())?;
            }
        }
        unsafe {
            // The sentence may end here.
            self.builder.AddWordTransition(
                after,
                NOWHERE,
                PCWSTR::null(),
                PCWSTR::null(),
                SPWT_LEXICAL,
                1.0,
                std::ptr::null(),
            )?;
        }
        Ok(after)
    }
}

const NOWHERE: SPSTATEHANDLE = SPSTATEHANDLE(std::ptr::null_mut());

fn fill(grammar: &ISpRecoGrammar, vocabulary: &Vocabulary) -> windows::core::Result<()> {
    let builder: ISpGrammarBuilder = grammar.cast()?;
    let mut start = SPSTATEHANDLE::default();
    let attributes = (SPRAF_TopLevel.0 | SPRAF_Active.0 | SPRAF_Dynamic.0) as u32;
    unsafe { builder.GetRule(PCWSTR::null(), 1, attributes, true, &mut start)? };
    let rules = Rules { builder: &builder };
    for sentence in Vocabulary::sentences() {
        rules.words(start, NOWHERE, sentence)?;
    }
    // [verb] name
    let named = rules.state(start)?;
    for verb in Vocabulary::verbs() {
        rules.words(start, named, verb)?;
    }
    for (name, _) in &vocabulary.names {
        // A word the recogniser cannot pronounce costs only that name.
        let _ = rules.words(start, NOWHERE, name);
        let _ = rules.words(named, NOWHERE, name);
    }
    // open|switch to <anything>
    let opened = rules.state(start)?;
    rules.words(start, opened, "open")?;
    rules.words(start, opened, "switch to")?;
    rules.free(opened)?;
    // ask <anything>
    let asked = rules.state(start)?;
    rules.words(start, asked, "ask")?;
    rules.free(asked)?;
    // type <anything> [into name]
    let typed = rules.state(start)?;
    rules.words(start, typed, "type")?;
    let written = rules.free(typed)?;
    let into = rules.state(start)?;
    rules.words(written, into, "into")?;
    for (name, _) in &vocabulary.names {
        let _ = rules.words(into, NOWHERE, name);
    }
    unsafe {
        builder.Commit(0)?;
        grammar.SetRuleState(PCWSTR::null(), std::ptr::null_mut(), SPRS_ACTIVE)
    }
}

/// The sentence said, or none if nothing was understood in time.
pub fn listen(
    from: &From,
    vocabulary: &Vocabulary,
    patience: Duration,
) -> Result<Option<String>, String> {
    let mut said = None;
    let stop = AtomicBool::new(false);
    hear(from, &For::Wish(vocabulary), patience, &stop, |sentence| {
        said = sentence;
        None
    })?;
    Ok(said)
}

/// Everything said until a pause, which may be several sentences.
pub fn question(from: &From, patience: Duration) -> Result<Option<String>, String> {
    let mut said: Vec<String> = Vec::new();
    let stop = AtomicBool::new(false);
    hear(from, &For::Speech, patience, &stop, |sentence| {
        said.extend(sentence);
        Some(if said.is_empty() { patience } else { PAUSE })
    })?;
    Ok((!said.is_empty()).then(|| said.join(" ")))
}

/// How long someone pauses in the middle of a question.
const PAUSE: Duration = Duration::from_millis(1500);
/// The longest sentence.
const LONGEST: Duration = Duration::from_secs(30);

/// Listens until told to stop, or nothing is said for as long as allowed.
/// `heard` gets each sentence, or none for a sound that was not understood, and
/// says how long to wait for the next, if at all.
pub fn hear(
    from: &From,
    expect: &For,
    patience: Duration,
    stop: &AtomicBool,
    mut heard: impl FnMut(Option<String>) -> Option<Duration>,
) -> Result<(), String> {
    let failed =
        |what: &'static str| move |e: windows::core::Error| format!("{what}: {}", e.message());
    unsafe {
        let recogniser: ISpRecognizer = CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_ALL)
            .map_err(|_| {
                "Speech recognition is not installed. Add it in Settings, Time and language, Speech."
                    .to_string()
            })?;
        match from {
            From::Microphone => {
                let audio: ISpMMSysAudio = CoCreateInstance(&SpMMAudioIn, None, CLSCTX_ALL)
                    .map_err(failed("no microphone"))?;
                recogniser
                    .SetInput(&audio, true)
                    .map_err(failed("no microphone"))?;
            }
            From::File(path) => {
                let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_ALL)
                    .map_err(failed("cannot open the recording"))?;
                stream
                    .BindToFile(
                        &HSTRING::from(path.as_os_str()),
                        SPFM_OPEN_READONLY,
                        None,
                        None,
                        0,
                    )
                    .map_err(failed("cannot open the recording"))?;
                recogniser
                    .SetInput(&stream, true)
                    .map_err(failed("cannot use the recording"))?;
            }
        }
        let wrong = failed("speech recognition failed");
        let context = recogniser.CreateRecoContext().map_err(wrong)?;
        context.SetNotifyWin32Event().map_err(wrong)?;
        context.SetInterest(interest(), interest()).map_err(wrong)?;
        let grammar = context.CreateGrammar(1).map_err(wrong)?;
        match expect {
            For::Wish(vocabulary) => fill(&grammar, vocabulary).map_err(wrong)?,
            For::Speech => {
                grammar
                    .LoadDictation(PCWSTR::null(), SPLO_STATIC)
                    .and_then(|()| grammar.SetDictationState(SPRS_ACTIVE))
                    .map_err(wrong)?;
            }
        }
        let mut until = Instant::now() + patience;
        // Someone in the middle of a sentence is not cut off, within reason.
        let mut speaking: Option<Instant> = None;
        let mid = |s: Option<Instant>| s.is_some_and(|t| t.elapsed() < LONGEST);
        while !stop.load(SeqCst) && (Instant::now() < until || mid(speaking)) {
            let _ = context.WaitForNotifyEvent(100);
            loop {
                let mut event = SPEVENT::default();
                let mut count = 0;
                if context.GetEvents(1, &mut event, &mut count).is_err() || count == 0 {
                    break;
                }
                // The low half is the kind of event, the high half what
                // `lParam` holds.
                let kind = event._bitfield & 0xFFFF;
                let result = (event._bitfield >> 16 == SPET_LPARAM_IS_OBJECT.0
                    && event.lParam.0 != 0)
                    .then(|| ISpPhrase::from_raw(event.lParam.0 as *mut _));
                if kind == SPEI_RECOGNITION.0 {
                    let Some(result) = result else { continue };
                    let mut text = PWSTR::null();
                    result
                        .GetText(WHOLE, WHOLE, true, &mut text, None)
                        .map_err(wrong)?;
                    let said = text.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(text.0.cast()));
                    speaking = None;
                    match heard(Some(said)) {
                        Some(more) => until = Instant::now() + more,
                        None => return Ok(()),
                    }
                }
                if kind == SPEI_FALSE_RECOGNITION.0 {
                    speaking = None;
                    match heard(None) {
                        Some(more) => until = Instant::now() + more,
                        None => return Ok(()),
                    }
                }
                if kind == SPEI_SOUND_START.0 {
                    speaking = Some(Instant::now());
                }
                if kind == SPEI_SOUND_END.0 {
                    // What was said is still being worked out.
                    speaking = None;
                    until = until.max(Instant::now() + Duration::from_secs(2));
                }
                if kind == SPEI_END_SR_STREAM.0 {
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Media::Audio::{WAVEFORMATEX, WAVE_FORMAT_PCM};
    use windows::Win32::Media::Speech::{ISpVoice, SpVoice, SPFM_CREATE_ALWAYS};

    /// From `sapi.h`: the sound is as its header says.
    const WAVE_FORMAT: windows::core::GUID =
        windows::core::GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);

    /// Windows' own voice, recorded to a file: nothing is played.
    fn record(text: &str, path: &std::path::Path) -> windows::core::Result<()> {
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
            stream.BindToFile(
                &HSTRING::from(path.as_os_str()),
                SPFM_CREATE_ALWAYS,
                Some(&WAVE_FORMAT),
                Some(&format),
                0,
            )?;
            voice.SetOutput(&stream, true)?;
            voice.Speak(&HSTRING::from(text), 0, None)?;
            stream.Close()
        }
    }

    #[test]
    fn spoken_wishes_are_heard_offline() {
        let _ = crate::init();
        let vocabulary = Vocabulary {
            names: [
                "Save",
                "Apply",
                "Cancel",
                "Minimise",
                "Square root",
                "Eight",
                "Name",
            ]
            .map(|n| (n.to_string(), n.to_string()))
            .to_vec(),
        };
        let file = std::env::temp_dir().join(format!("comochi-said-{}.wav", std::process::id()));
        // Machines without a voice or a recogniser have nothing to test.
        let hear = |text: &str| -> Option<Result<Option<String>, String>> {
            record(text, &file).ok()?;
            let heard = listen(
                &From::File(file.clone()),
                &vocabulary,
                Duration::from_secs(10),
            );
            if heard.as_ref().is_err_and(|e| e.contains("not installed")) {
                return None;
            }
            Some(heard)
        };
        for text in [
            "click save",
            "apply",
            "press square root",
            "where am I",
            "scroll down",
            "eight",
        ] {
            let Some(heard) = hear(text) else {
                eprintln!("skipped: no speech on this computer");
                return;
            };
            let said = heard.unwrap().unwrap_or_default();
            assert!(said.eq_ignore_ascii_case(text), "{text}: heard {said}");
        }
        for text in [
            "type hello world",
            "type see you at the station at five",
            "type hello world into name",
            "open notepad",
            "open settings",
        ] {
            let said = hear(text).unwrap().unwrap().unwrap_or_default();
            eprintln!("{text}: heard {said}");
            // Free speech is only roughly right; the verb has to be.
            assert_eq!(said.split(' ').next(), text.split(' ').next(), "{said}");
        }
        // A question and dictation are free speech. Only roughly right, so most
        // of the words have to be there.
        for text in [
            "how do I make the text bigger on this computer",
            "the meeting has been moved to Thursday afternoon",
        ] {
            record(text, &file).unwrap();
            let said = question(&From::File(file.clone()), Duration::from_secs(10));
            let said = said.unwrap().unwrap_or_default().to_lowercase();
            eprintln!("{text}: heard {said}");
            let words: Vec<String> = text.to_lowercase().split(' ').map(String::from).collect();
            let found = words.iter().filter(|w| said.contains(w.as_str())).count();
            assert!(found * 10 >= words.len() * 6, "{text}: {said}");
        }
        record("stop", &file).unwrap();
        let (stop, mut count) = (AtomicBool::new(true), 0);
        super::hear(
            &From::File(file.clone()),
            &For::Speech,
            Duration::from_secs(10),
            &stop,
            |_| {
                count += 1;
                None
            },
        )
        .unwrap();
        assert_eq!(count, 0, "told to stop before it began");
        // Talk that is not for the computer.
        let other = hear("the weather in Paris was lovely yesterday evening");
        eprintln!("unrelated talk: {other:?}");
        assert_eq!(other, Some(Ok(None)));
        let _ = std::fs::remove_file(file);
    }
}
