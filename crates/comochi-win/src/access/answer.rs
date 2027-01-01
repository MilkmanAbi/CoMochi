//! One answer, spoken instead of typed, for the mochi on the desktop.

use super::{listen, player::Player};
use comochi_core::access::hear::Vocabulary;
use comochi_core::access::sound::{self, Signal};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

pub use super::follow::voice_typing;

/// Nothing said for this long: it stops listening.
const WAITS: Duration = Duration::from_secs(10);

/// A recording to hear instead of the microphone, for tests.
const INSTEAD: &str = "COMOCHI_HEARS";

/// The same for being called by name.
const CALLED: &str = "COMOCHI_CALLED";

fn source(instead: &str) -> listen::From {
    match std::env::var_os(instead) {
        Some(file) => {
            // A recording is heard at once; a person takes a moment to speak.
            std::thread::sleep(Duration::from_millis(1500));
            listen::From::File(file.into())
        }
        None => listen::From::Microphone,
    }
}

/// The sound that says it listens. Until it is over, or the first thing heard is
/// the signal to speak.
fn signal() {
    let mut player = Player::default();
    match player.play(sound::render(&sound::signal(Signal::Open))) {
        Ok(sounds) => std::thread::sleep(sounds),
        Err(e) => eprintln!("comochi: {e}"),
    }
}

/// Listens once, on this computer only, after the sound that says so. With
/// `choices` it is one of those, as it is written there; without, anything.
/// Blocks until something was said, the time is over or `stop` is set.
pub fn hear(choices: &[String], stop: &AtomicBool) -> Result<Option<String>, String> {
    let _ = crate::init();
    signal();
    let from = source(INSTEAD);
    if choices.is_empty() {
        listen::question(&from, WAITS, stop)
    } else {
        listen::choose(&from, &Vocabulary::choices(choices), WAITS, stop)
    }
}

/// The same for a wish: one of these sentences or names, or "open", "type" or
/// "ask" and anything after it.
pub fn wish(known: &[String], stop: &AtomicBool) -> Result<Option<String>, String> {
    let _ = crate::init();
    signal();
    let from = source(INSTEAD);
    listen::listen(&from, &Vocabulary::choices(known), WAITS, stop)
}

/// What it is called. Spelt so that an English recogniser expects the o of
/// "mode", and also as it is written.
pub(super) fn names() -> Vocabulary {
    let names = ["hey moachi", "hey mochi", "hello moachi", "okay moachi"];
    Vocabulary {
        names: names.map(|n| (n.to_string(), n.to_string())).to_vec(),
    }
}

/// Waits, with the microphone open, until someone says its name. It stays on
/// this computer, and nothing is kept.
pub fn called(stop: &AtomicBool) -> Result<bool, String> {
    let _ = crate::init();
    listen::called(&source(CALLED), &names(), Duration::from_secs(600), stop)
}
