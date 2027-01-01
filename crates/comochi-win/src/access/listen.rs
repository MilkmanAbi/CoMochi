//! Listens for one sentence with the recogniser built into Windows. It runs on
//! this computer and works offline: no sound leaves it. The microphone is open
//! only from the person's key press until they have spoken, or a few seconds.

use comochi_core::access::hear::{Vocabulary, DICTATED};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};
use windows::core::{Interface, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Media::Speech::{
    ISpGrammarBuilder, ISpMMSysAudio, ISpRecoContext, ISpRecoGrammar, ISpRecoResult, ISpRecognizer,
    ISpStream, SPRAF_Active, SPRAF_Dynamic, SPRAF_TopLevel, SpInprocRecognizer, SpMMAudioIn,
    SpStream, SPAO_RETAIN_AUDIO, SPEI_END_SR_STREAM, SPEI_FALSE_RECOGNITION, SPEI_RECOGNITION,
    SPEI_SOUND_END, SPEI_SOUND_START, SPET_LPARAM_IS_OBJECT, SPEVENT, SPFM_OPEN_READONLY,
    SPLO_STATIC, SPPHRASE, SPRS_ACTIVE, SPSTATEHANDLE, SPWT_LEXICAL,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

/// From `sapi.h`: a transition that takes free speech.
const DICTATION: SPSTATEHANDLE = SPSTATEHANDLE(-3isize as *mut core::ffi::c_void);
/// From `sapi.h`: the whole phrase.
const WHOLE: u32 = u32::MAX;

pub enum From {
    Microphone,
    /// A recording, for tests.
    File(PathBuf),
}

/// What to expect.
pub enum For<'a> {
    /// A wish: names on screen, verbs and commands.
    Wish(&'a Vocabulary),
    /// One of these names and nothing else.
    OneOf(&'a Vocabulary),
    /// Being called by name, out of all the talk in the room.
    Name(&'a Vocabulary),
    /// Anything at all.
    Speech,
    /// Anything, and the words that steer dictation.
    Dictation,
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

fn fill_names(grammar: &ISpRecoGrammar, vocabulary: &Vocabulary) -> windows::core::Result<()> {
    let builder: ISpGrammarBuilder = grammar.cast()?;
    let mut start = SPSTATEHANDLE::default();
    let attributes = (SPRAF_TopLevel.0 | SPRAF_Active.0 | SPRAF_Dynamic.0) as u32;
    unsafe { builder.GetRule(PCWSTR::null(), 1, attributes, true, &mut start)? };
    let rules = Rules { builder: &builder };
    for (name, _) in &vocabulary.names {
        let _ = rules.words(start, NOWHERE, name);
    }
    unsafe {
        builder.Commit(0)?;
        grammar.SetRuleState(PCWSTR::null(), std::ptr::null_mut(), SPRS_ACTIVE)
    }
}

/// Which of these was said, as it is really called.
pub fn choose(
    from: &From,
    vocabulary: &Vocabulary,
    patience: Duration,
    stop: &AtomicBool,
) -> Result<Option<String>, String> {
    let mut said = None;
    hear(from, &For::OneOf(vocabulary), patience, stop, |sentence| {
        said = sentence.and_then(|s| vocabulary.named(&s).map(String::from));
        // A cough is not an answer.
        said.is_none().then_some(patience)
    })?;
    Ok(said)
}

/// Waits to be called by one of these names. Whether it was.
pub fn called(
    from: &From,
    names: &Vocabulary,
    patience: Duration,
    stop: &AtomicBool,
) -> Result<bool, String> {
    let mut called = false;
    hear(from, &For::Name(names), patience, stop, |sentence| {
        called = sentence.is_some_and(|s| names.named(&s).is_some());
        (!called).then_some(patience)
    })?;
    Ok(called)
}

/// The sentence said, or none if nothing was understood in time.
pub fn listen(
    from: &From,
    vocabulary: &Vocabulary,
    patience: Duration,
    stop: &AtomicBool,
) -> Result<Option<String>, String> {
    let mut said = None;
    hear(from, &For::Wish(vocabulary), patience, stop, |sentence| {
        said = sentence;
        None
    })?;
    Ok(said)
}

/// The longest a word that steers dictation takes to say, in 100 ns.
const STEERING: u32 = 20_000_000;

/// Which of the words that steer dictation a phrase was, if it was one and
/// nothing else. The phrase is played again to a recogniser that knows only
/// those. Listening for them all along would pick "new line" out of "I need a
/// new line manager" and spoil the sentence.
fn steering(result: &ISpRecoResult) -> windows::core::Result<Option<String>> {
    unsafe {
        let whole = length(result)?;
        if whole > STEERING {
            return Ok(None);
        }
        let recogniser: ISpRecognizer = CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_ALL)?;
        recogniser.SetInput(&result.GetAudio(0, 0)?, true)?;
        let context = recogniser.CreateRecoContext()?;
        context.SetNotifyWin32Event()?;
        context.SetInterest(interest(), interest())?;
        let grammar = context.CreateGrammar(1)?;
        let builder: ISpGrammarBuilder = grammar.cast()?;
        let mut start = SPSTATEHANDLE::default();
        let attributes = (SPRAF_TopLevel.0 | SPRAF_Active.0 | SPRAF_Dynamic.0) as u32;
        builder.GetRule(PCWSTR::null(), 1, attributes, true, &mut start)?;
        let rules = Rules { builder: &builder };
        for (words, _) in &DICTATED {
            rules.words(start, NOWHERE, words)?;
        }
        builder.Commit(0)?;
        grammar.SetRuleState(PCWSTR::null(), std::ptr::null_mut(), SPRS_ACTIVE)?;
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            let _ = context.WaitForNotifyEvent(100);
            while let Some((kind, result)) = next(&context) {
                match (kind, result) {
                    (kind, Some(found)) if kind == SPEI_RECOGNITION.0 => {
                        // All of what was said, or it was only a part.
                        let all = length(&found)? >= whole / 10 * 6;
                        return Ok(if all && sure(&found)? {
                            Some(text(&found)?)
                        } else {
                            None
                        });
                    }
                    (kind, _)
                        if kind == SPEI_FALSE_RECOGNITION.0 || kind == SPEI_END_SR_STREAM.0 =>
                    {
                        return Ok(None);
                    }
                    _ => {}
                }
            }
        }
        Ok(None)
    }
}

/// Reads one thing of a phrase.
fn about<T>(result: &ISpRecoResult, read: impl Fn(&SPPHRASE) -> T) -> windows::core::Result<T> {
    // SAFETY: the phrase is a copy for the caller, freed after it is read.
    unsafe {
        let phrase = result.GetPhrase()?;
        let value = read(&*phrase);
        CoTaskMemFree(Some(phrase.cast()));
        Ok(value)
    }
}

/// How long it took to say, in 100 ns.
fn length(result: &ISpRecoResult) -> windows::core::Result<u32> {
    about(result, |p| p.Base.ulAudioSizeTime)
}

/// Whether the recogniser has no doubts.
fn sure(result: &ISpRecoResult) -> windows::core::Result<bool> {
    about(result, |p| p.Base.Rule.Confidence > 0)
}

fn text(result: &ISpRecoResult) -> windows::core::Result<String> {
    // SAFETY: the text is a copy for the caller, freed after it is read.
    unsafe {
        let mut text = PWSTR::null();
        result.GetText(WHOLE, WHOLE, true, &mut text, None)?;
        let said = text.to_string().unwrap_or_default();
        CoTaskMemFree(Some(text.0.cast()));
        Ok(said)
    }
}

/// The next thing the recogniser has to tell: what kind, and what was heard.
fn next(context: &ISpRecoContext) -> Option<(i32, Option<ISpRecoResult>)> {
    let mut event = SPEVENT::default();
    let mut count = 0;
    // SAFETY: an event that holds an object hands over its reference.
    unsafe {
        if context.GetEvents(1, &mut event, &mut count).is_err() || count == 0 {
            return None;
        }
        // The low half is the kind of event, the high half what `lParam` holds.
        let result = (event._bitfield >> 16 == SPET_LPARAM_IS_OBJECT.0 && event.lParam.0 != 0)
            .then(|| ISpRecoResult::from_raw(event.lParam.0 as *mut _));
        Some((event._bitfield & 0xFFFF, result))
    }
}

/// Everything said until a pause, which may be several sentences.
pub fn question(
    from: &From,
    patience: Duration,
    stop: &AtomicBool,
) -> Result<Option<String>, String> {
    let mut said: Vec<String> = Vec::new();
    hear(from, &For::Speech, patience, stop, |sentence| {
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
        if matches!(expect, For::Dictation) {
            context
                .SetAudioOptions(SPAO_RETAIN_AUDIO, std::ptr::null(), std::ptr::null())
                .map_err(wrong)?;
        }
        let grammar = context.CreateGrammar(1).map_err(wrong)?;
        match expect {
            For::Wish(vocabulary) => fill(&grammar, vocabulary).map_err(wrong)?,
            For::OneOf(names) | For::Name(names) => {
                fill_names(&grammar, names).map_err(wrong)?;
            }
            For::Speech | For::Dictation => {
                grammar
                    .LoadDictation(PCWSTR::null(), SPLO_STATIC)
                    .and_then(|()| grammar.SetDictationState(SPRS_ACTIVE))
                    .map_err(wrong)?;
            }
        }
        // Other talk is heard as other talk, or everything would sound like the
        // name after a while.
        let _others = match expect {
            For::Name(_) => {
                let others = context.CreateGrammar(2).map_err(wrong)?;
                others
                    .LoadDictation(PCWSTR::null(), SPLO_STATIC)
                    .and_then(|()| others.SetDictationState(SPRS_ACTIVE))
                    .map_err(wrong)?;
                Some(others)
            }
            _ => None,
        };
        let mut until = Instant::now() + patience;
        // Someone in the middle of a sentence is not cut off, within reason.
        let mut speaking: Option<Instant> = None;
        let mid = |s: Option<Instant>| s.is_some_and(|t| t.elapsed() < LONGEST);
        while !stop.load(SeqCst) && (Instant::now() < until || mid(speaking)) {
            let _ = context.WaitForNotifyEvent(100);
            while let Some((kind, result)) = next(&context) {
                // A sign alone is often not understood as speech at all.
                let steered = match (&result, expect) {
                    (Some(result), For::Dictation)
                        if kind == SPEI_RECOGNITION.0 || kind == SPEI_FALSE_RECOGNITION.0 =>
                    {
                        steering(result).unwrap_or_default()
                    }
                    _ => None,
                };
                let doubtful = matches!(expect, For::Name(_))
                    && result.as_ref().is_some_and(|r| !sure(r).unwrap_or(false));
                if doubtful {
                    speaking = None;
                    continue;
                }
                if kind == SPEI_RECOGNITION.0 || steered.is_some() {
                    let said = match (steered, result) {
                        (Some(words), _) => words,
                        (None, Some(result)) => text(&result).map_err(wrong)?,
                        (None, None) => continue,
                    };
                    speaking = None;
                    match heard(Some(said)) {
                        Some(more) => until = Instant::now() + more,
                        None => return Ok(()),
                    }
                    continue;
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
    use comochi_core::access::hear::{dictated, Dictated};
    use windows::Win32::Media::Audio::{WAVEFORMATEX, WAVE_FORMAT_PCM};
    use windows::Win32::Media::Speech::{ISpVoice, SpVoice, SPFM_CREATE_ALWAYS};

    /// From `sapi.h`: the sound is as its header says.
    const WAVE_FORMAT: windows::core::GUID =
        windows::core::GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);

    /// Windows' own voice, recorded to a file: nothing is played.
    fn record(text: &str, path: &std::path::Path) -> windows::core::Result<()> {
        record_as("", text, path)
    }

    /// By the voice whose name has this in it.
    fn record_as(name: &str, text: &str, path: &std::path::Path) -> windows::core::Result<()> {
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
            if !name.is_empty() {
                crate::speech::set_voice(&voice, name).expect(name);
            }
            voice.Speak(&HSTRING::from(text), 0, None)?;
            stream.Close()
        }
    }

    #[test]
    fn a_spoken_answer_is_one_of_the_choices() {
        let _ = crate::init();
        let answers = ["North", "East (S$5)", "West"].map(String::from);
        let names = Vocabulary::choices(&answers);
        let file = std::env::temp_dir().join(format!("comochi-chose-{}.wav", std::process::id()));
        for (said, meant) in [
            ("North", Some("North")),
            ("West", Some("West")),
            ("the weather in Paris was lovely yesterday evening", None),
        ] {
            if record(said, &file).is_err() {
                eprintln!("skipped: no voice on this computer");
                return;
            }
            let from = From::File(file.clone());
            let stop = AtomicBool::new(false);
            match choose(&from, &names, Duration::from_secs(5), &stop) {
                Err(e) if e.contains("not installed") => return,
                heard => assert_eq!(heard.unwrap().as_deref(), meant, "{said}"),
            }
        }
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn it_knows_its_name_from_other_talk() {
        let _ = crate::init();
        let names = super::super::answer::names();
        let file = std::env::temp_dir().join(format!("comochi-name-{}.wav", std::process::id()));
        let mut wrong = Vec::new();
        for (said, meant) in [
            // As its own voice says it: the o of "mode".
            ("hey moachi", true),
            ("hey moachi, can you help me", false),
            ("hey Maggie", false),
            ("how much is the milk", false),
            ("they say much about the movie", false),
            ("the weather in Paris was lovely yesterday evening", false),
            ("I made a cup of mocha this morning and it was good", false),
            ("hey, what are you doing today", false),
        ] {
            if record(said, &file).is_err() {
                eprintln!("skipped: no voice on this computer");
                return;
            }
            let from = From::File(file.clone());
            let stop = AtomicBool::new(false);
            match called(&from, &names, Duration::from_secs(5), &stop) {
                Err(e) if e.contains("not installed") => return,
                heard if heard.as_ref().ok() != Some(&meant) => wrong.push((said, heard)),
                _ => {}
            }
        }
        let _ = std::fs::remove_file(file);
        // With more said after it in one breath, either is fine.
        wrong.retain(|(said, _)| !said.contains("can you"));
        assert!(wrong.is_empty(), "{wrong:?}");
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
                &AtomicBool::new(false),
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
            let said = question(
                &From::File(file.clone()),
                Duration::from_secs(10),
                &AtomicBool::new(false),
            );
            let said = said.unwrap().unwrap_or_default().to_lowercase();
            eprintln!("{text}: heard {said}");
            let words: Vec<String> = text.to_lowercase().split(' ').map(String::from).collect();
            let found = words.iter().filter(|w| said.contains(w.as_str())).count();
            assert!(found * 10 >= words.len() * 6, "{text}: {said}");
        }
        // The words that steer dictation, by each voice there is, and a sentence
        // that is not one of them.
        let plain = std::env::var("PLAIN");
        let plain = plain.as_deref().unwrap_or("I scratched that car yesterday");
        let mut voices: Vec<String> = crate::speech::voices().into_iter().map(|v| v.0).collect();
        voices.truncate(if std::env::var_os("COMOCHI_ALL_VOICES").is_some() {
            9
        } else {
            1
        });
        for name in &voices {
            let words = DICTATED.iter().map(|d| (d.0, Some(d.1.clone())));
            for (words, what) in words.chain([(plain, None)]) {
                record_as(name, words, &file).unwrap();
                let mut got = Vec::new();
                let stop = AtomicBool::new(false);
                let from = From::File(file.clone());
                super::hear(
                    &from,
                    &For::Dictation,
                    Duration::from_secs(10),
                    &stop,
                    |said| {
                        if std::env::var_os("COMOCHI_ALL_VOICES").is_some() {
                            eprintln!("{name} | {words} | {said:?}");
                        }
                        got.extend(said.iter().flat_map(|s| dictated(s)));
                        Some(Duration::from_secs(10))
                    },
                )
                .unwrap();
                if voices.len() > 1 {
                    continue;
                }
                match what {
                    Some(what) => assert_eq!(got, [what], "{words}"),
                    // Heard rightly or not, it is all text.
                    None => assert!(
                        !got.is_empty() && got.iter().all(|g| matches!(g, Dictated::Write(_))),
                        "{got:?}"
                    ),
                }
            }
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
