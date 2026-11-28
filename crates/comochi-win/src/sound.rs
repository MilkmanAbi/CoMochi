//! Short chimes, made here rather than taken from the Windows sound scheme, so
//! each kind of message always sounds the same and differs from Windows' own.

use comochi_core::present::Chime;
use std::sync::OnceLock;
use windows::core::PCWSTR;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

const RATE: u32 = 22_050;

/// Notes as (frequency, milliseconds).
fn notes(chime: Chime) -> &'static [(f32, u32)] {
    match chime {
        // Two notes up: something to know.
        Chime::Info => &[(659.3, 110), (880.0, 160)],
        // Three notes up: finished.
        Chime::Done => &[(523.3, 100), (659.3, 100), (784.0, 220)],
        // Up, down, up: please come and look.
        Chime::Attention => &[
            (880.0, 120),
            (659.3, 120),
            (880.0, 120),
            (659.3, 120),
            (880.0, 220),
        ],
        // Two notes down: something went wrong.
        Chime::Problem => &[(392.0, 160), (311.1, 260)],
    }
}

/// A gentle bell-like tone: a sine with a soft start and a fading tail.
fn synthesise(notes: &[(f32, u32)]) -> Vec<u8> {
    let mut samples: Vec<i16> = Vec::new();
    for &(frequency, millis) in notes {
        let count = RATE * millis / 1000;
        for i in 0..count {
            let t = i as f32 / RATE as f32;
            let attack = (i as f32 / (RATE as f32 * 0.005)).min(1.0);
            let decay = (-t * 6.0).exp();
            let tone = (std::f32::consts::TAU * frequency * t).sin()
                + 0.25 * (std::f32::consts::TAU * frequency * 2.0 * t).sin();
            samples.push((tone * attack * decay * 0.3 * f32::from(i16::MAX)) as i16);
        }
    }
    let data = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    wav
}

fn sound(chime: Chime) -> &'static [u8] {
    static SOUNDS: OnceLock<[Vec<u8>; 4]> = OnceLock::new();
    let all = SOUNDS.get_or_init(|| {
        [Chime::Info, Chime::Done, Chime::Attention, Chime::Problem].map(|c| synthesise(notes(c)))
    });
    let index = match chime {
        Chime::Info => 0,
        Chime::Done => 1,
        Chime::Attention => 2,
        Chime::Problem => 3,
    };
    &all[index]
}

/// Plays without waiting. The sounds live for the whole process, as an
/// asynchronous play needs.
pub fn play(chime: Chime) {
    let wav = sound(chime);
    unsafe {
        let _ = PlaySoundW(
            PCWSTR(wav.as_ptr().cast()),
            None,
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chimes_are_valid_wave_files_of_the_right_length() {
        for chime in [Chime::Info, Chime::Done, Chime::Attention, Chime::Problem] {
            let wav = sound(chime);
            assert_eq!(&wav[..4], b"RIFF");
            let millis: u32 = notes(chime).iter().map(|n| n.1).sum();
            let samples = (wav.len() - 44) / 2;
            assert!(samples.abs_diff((RATE * millis / 1000) as usize) < 10);
        }
    }
}
