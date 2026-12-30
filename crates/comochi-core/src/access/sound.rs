//! Hearing where things are. Every control becomes a short note: left and right
//! on screen are left and right in the ears, high on screen is a high note, and
//! each kind of control has its own sound. A window played from left to right
//! gives its shape in about two seconds.

use crate::model::{Rect, Role};
use crate::render::Line;
use std::f32::consts::{FRAC_PI_2, TAU};

pub const RATE: u32 = 44_100;
/// Sound reaches the far ear up to this much later. With headphones this places
/// a note better than loudness alone.
const EAR_DELAY: f32 = 0.000_6;
/// Notes in one sweep; more is a blur.
const MOST: usize = 48;
/// The lowest note, and the steps of a five-note scale, in which any two notes
/// sound well together.
const LOWEST: f32 = 196.0;
const SCALE: [i32; 5] = [0, 2, 4, 7, 9];
const STEPS: i32 = 13;

/// What a control sounds like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Voice {
    /// Pressed: a struck bell.
    Bell,
    /// Written in: a held, reedy note.
    Reed,
    /// Leads elsewhere: a note that slides up.
    Slide,
    /// On or off, or chosen: two quick taps.
    Taps,
    /// Tabs and menus: two notes, wavering.
    Waver,
    /// Text and pictures: a soft, dull pluck.
    Soft,
}

pub fn voice(role: Role) -> Voice {
    match role {
        Role::Button | Role::SplitButton => Voice::Bell,
        Role::Edit | Role::Combo | Role::Document | Role::Spinner | Role::Slider => Voice::Reed,
        Role::Link => Voice::Slide,
        Role::Check | Role::Radio => Voice::Taps,
        Role::Tab | Role::MenuItem | Role::Menu | Role::MenuBar | Role::Tabs => Voice::Waver,
        Role::Item | Role::Row | Role::Node | Role::Cell => Voice::Bell,
        _ => Voice::Soft,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    /// Seconds from the start.
    pub at: f32,
    pub length: f32,
    pub frequency: f32,
    /// -1 is left, 1 is right.
    pub pan: f32,
    pub volume: f32,
    pub voice: Voice,
}

fn along(at: i32, start: i32, size: i32) -> f32 {
    ((at - start) as f32 / size.max(1) as f32).clamp(0.0, 1.0)
}

/// The pitch for a height on screen: 0 is the top.
pub fn pitch(down: f32) -> f32 {
    let step = ((1.0 - down.clamp(0.0, 1.0)) * STEPS as f32).round() as i32;
    let semitones = step.div_euclid(5) * 12 + SCALE[step.rem_euclid(5) as usize];
    LOWEST * 2f32.powf(semitones as f32 / 12.0)
}

/// One control's note, placed within `area` (its window, or the screen).
pub fn note(rect: Rect, role: Role, area: Rect) -> Note {
    let (x, y) = rect.center();
    Note {
        at: 0.0,
        length: 0.22,
        frequency: pitch(along(y, area.y, area.h)),
        pan: along(x, area.x, area.w) * 2.0 - 1.0,
        volume: 0.5,
        voice: voice(role),
    }
}

/// Whether something has a place in the picture a sweep paints.
fn heard(line: &Line) -> bool {
    let n = &line.node;
    !line.hidden
        && !n.rect.is_empty()
        && !n.flags.has(crate::Flags::OFFSCREEN)
        && (crate::Actions(n.actions.0 & !crate::Actions::SCROLL.0).any()
            || (n.role == Role::Text && n.name.chars().count() >= 3))
        // Containers are not places.
        && !matches!(
            n.role,
            Role::Window | Role::Pane | Role::Group | Role::List | Role::Tree | Role::Table
                | Role::TitleBar | Role::ScrollBar | Role::ToolBar | Role::Thumb
        )
}

/// The whole window from left to right. Time is the third way, after ear and
/// loudness, of hearing how far across something is, so it works on one
/// speaker too.
pub fn sweep(lines: &[Line], area: Rect) -> Vec<Note> {
    let mut found: Vec<&Line> = lines.iter().filter(|l| heard(l)).collect();
    if found.len() > MOST {
        // Controls matter more than the text around them.
        found.sort_by_key(|l| voice(l.node.role) == Voice::Soft);
        found.truncate(MOST);
    }
    let seconds = (found.len() as f32 * 0.09).clamp(0.6, 2.4);
    let mut notes: Vec<Note> = found
        .iter()
        .map(|l| {
            let mut n = note(l.node.rect, l.node.role, area);
            n.at = (n.pan + 1.0) / 2.0 * seconds;
            if n.voice == Voice::Soft {
                n.volume = 0.22;
            }
            n
        })
        .collect();
    notes.sort_by(|a, b| {
        a.at.total_cmp(&b.at)
            .then(b.frequency.total_cmp(&a.frequency))
    });
    // A column of controls becomes a quick run downwards, not one chord.
    for i in 1..notes.len() {
        notes[i].at = notes[i].at.max(notes[i - 1].at + 0.045);
    }
    notes
}

fn wave(note: &Note, t: f32) -> f32 {
    let f = note.frequency;
    let s = |multiple: f32| (TAU * f * multiple * t).sin();
    let fade = |rate: f32| (-t * rate).exp();
    let left = note.length - t;
    let ends = (t / 0.004).min(left / 0.02).clamp(0.0, 1.0);
    ends * match note.voice {
        Voice::Bell => {
            (s(1.0) + 0.35 * s(2.0) * fade(14.0) + 0.2 * s(3.01) * fade(22.0)) * fade(9.0)
        }
        Voice::Reed => 0.6 * (s(1.0) + s(3.0) / 3.0 + s(5.0) / 5.0),
        // The phase of a rising note, so the pitch itself glides.
        Voice::Slide => {
            let rise = 0.5 / note.length;
            (TAU * f * (t + rise * t * t / 2.0)).sin() * fade(5.0)
        }
        Voice::Taps => {
            let half = note.length * 0.45;
            let t2 = if t < half { t } else { t - half };
            (s(1.0) + 0.3 * s(4.0)) * (-t2 * 32.0).exp()
        }
        // Two notes a fifth apart, trembling.
        Voice::Waver => 0.6 * (s(1.0) + s(1.5)) * (0.6 + 0.4 * (TAU * 16.0 * t).sin()) * fade(5.0),
        Voice::Soft => s(1.0) * fade(34.0),
    }
}

/// Left and right samples, interleaved.
pub fn render(notes: &[Note]) -> Vec<i16> {
    let end = notes
        .iter()
        .map(|n| n.at + n.length + EAR_DELAY)
        .fold(0.0, f32::max);
    let frames = (end * RATE as f32).ceil() as usize;
    let mut mix = vec![0f32; frames * 2];
    for n in notes {
        // Equal power, so a note is as loud in the middle as at the sides, and
        // never quite gone from the far ear: some people hear with one.
        let angle = (n.pan.clamp(-1.0, 1.0) * 0.9 + 1.0) / 2.0 * FRAC_PI_2;
        let ears = [
            (angle.cos(), n.pan.max(0.0) * EAR_DELAY),
            (angle.sin(), (-n.pan).max(0.0) * EAR_DELAY),
        ];
        // High notes sound louder than low ones of the same strength.
        let level = n.volume * (440.0 / n.frequency).powf(0.3).min(1.2);
        for (ear, (gain, delay)) in ears.into_iter().enumerate() {
            let start = ((n.at + delay) * RATE as f32).round() as usize;
            let count = (n.length * RATE as f32) as usize;
            for i in 0..count {
                let Some(slot) = mix.get_mut((start + i) * 2 + ear) else {
                    break;
                };
                *slot += wave(n, i as f32 / RATE as f32) * gain * level;
            }
        }
    }
    // Many notes at once are turned down together rather than cut off.
    let peak = mix.iter().fold(0f32, |m, v| m.max(v.abs()));
    let gain = if peak > 0.9 { 0.9 / peak } else { 1.0 };
    mix.iter()
        .map(|v| (v * gain * f32::from(i16::MAX)) as i16)
        .collect()
}

/// A stereo wave file, for keeping or sharing what a window sounds like.
pub fn wav(samples: &[i16]) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// Small signals of the tools themselves.
pub fn signal(kind: Signal) -> Vec<Note> {
    let tone = |at: f32, frequency: f32, length: f32, voice| Note {
        at,
        length,
        frequency,
        pan: 0.0,
        volume: 0.35,
        voice,
    };
    match kind {
        Signal::Open => vec![
            tone(0.0, 523.3, 0.09, Voice::Soft),
            tone(0.07, 784.0, 0.14, Voice::Soft),
        ],
        Signal::Close => vec![
            tone(0.0, 784.0, 0.09, Voice::Soft),
            tone(0.07, 523.3, 0.14, Voice::Soft),
        ],
        Signal::Step => vec![tone(0.0, 659.3, 0.05, Voice::Soft)],
        Signal::Pressed => vec![tone(0.0, 1046.5, 0.12, Voice::Bell)],
        Signal::Unknown => vec![tone(0.0, 220.0, 0.18, Voice::Reed)],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Open,
    Close,
    Step,
    Pressed,
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Actions, Node};

    const AREA: Rect = Rect {
        x: 100,
        y: 100,
        w: 1000,
        h: 800,
    };

    fn at(x: i32, y: i32) -> Rect {
        Rect {
            x: x - 10,
            y: y - 10,
            w: 20,
            h: 20,
        }
    }

    /// Energy in each ear.
    fn ears(samples: &[i16]) -> (f64, f64) {
        samples.chunks(2).fold((0.0, 0.0), |(l, r), f| {
            (l + f64::from(f[0]).powi(2), r + f64::from(f[1]).powi(2))
        })
    }

    /// How much of one frequency there is in both ears together (Goertzel).
    fn strength(samples: &[i16], frequency: f32) -> f64 {
        let w = f64::from(TAU * frequency / RATE as f32);
        let (mut a, mut b) = (0f64, 0f64);
        for f in samples.chunks(2) {
            let next = f64::from(f[0]) + f64::from(f[1]) + 2.0 * w.cos() * a - b;
            (b, a) = (a, next);
        }
        a * a + b * b - 2.0 * w.cos() * a * b
    }

    #[test]
    fn left_right_and_height_can_be_heard() {
        let play = |r: Rect| render(&[note(r, Role::Button, AREA)]);
        let (l, r) = ears(&play(at(120, 500)));
        assert!(l > r * 5.0, "left {l} right {r}");
        assert!(r > 0.0, "one ear is never left with nothing");
        let (l, r) = ears(&play(at(1080, 500)));
        assert!(r > l * 5.0);
        let (l, r) = ears(&play(at(600, 500)));
        assert!((l / r - 1.0).abs() < 0.05);

        let (top, bottom) = (
            note(at(600, 110), Role::Button, AREA),
            note(at(600, 890), Role::Button, AREA),
        );
        assert!(top.frequency > bottom.frequency * 3.0);
        let high = render(&[top]);
        assert!(strength(&high, top.frequency) > 50.0 * strength(&high, bottom.frequency));
        // Every height is a note of the scale, never lower for being higher up.
        let notes: Vec<f32> = (0..=20).map(|i| pitch(i as f32 / 20.0)).collect();
        assert!(notes.windows(2).all(|w| w[0] >= w[1]));
    }

    #[test]
    fn the_near_ear_hears_it_first() {
        let samples = render(&[note(at(120, 500), Role::Link, AREA)]);
        let first = |ear: usize| {
            samples
                .chunks(2)
                .position(|f| f[ear].unsigned_abs() > 40)
                .unwrap()
        };
        assert!(first(0) + 10 < first(1), "{} {}", first(0), first(1));
    }

    #[test]
    fn kinds_of_control_sound_different() {
        let kinds = [
            Role::Button,
            Role::Edit,
            Role::Link,
            Role::Check,
            Role::Tab,
            Role::Text,
        ];
        let all: Vec<Vec<i16>> = kinds
            .iter()
            .map(|r| render(&[note(at(600, 500), *r, AREA)]))
            .collect();
        for i in 0..all.len() {
            for j in i + 1..all.len() {
                // Correlation of 1 would be the same sound.
                let dot = |a: &[i16], b: &[i16]| -> f64 {
                    a.iter()
                        .zip(b)
                        .map(|(x, y)| f64::from(*x) * f64::from(*y))
                        .sum()
                };
                let like =
                    dot(&all[i], &all[j]) / (dot(&all[i], &all[i]) * dot(&all[j], &all[j])).sqrt();
                assert!(like < 0.93, "{:?} and {:?}: {like}", kinds[i], kinds[j]);
            }
        }
    }

    fn line(role: Role, rect: Rect) -> Line {
        Line {
            r: 1,
            parent: None,
            depth: 0,
            body: String::new(),
            hidden: false,
            priority: 0,
            node: Node {
                actions: if role == Role::Text {
                    Actions::default()
                } else {
                    Actions::INVOKE
                },
                rect,
                ..Node::new(role, "name")
            },
        }
    }

    #[test]
    fn a_sweep_goes_left_to_right_and_stays_short_and_clean() {
        let mut lines = vec![
            line(Role::Button, at(1000, 200)),
            line(Role::Edit, at(200, 200)),
            line(Role::Button, at(200, 700)),
            line(Role::Window, AREA),
        ];
        let notes = sweep(&lines, AREA);
        assert_eq!(notes.len(), 3, "the window itself is not a place");
        assert!(notes[0].pan < 0.0 && notes[2].pan > 0.0);
        // One above the other: the higher first, then the lower.
        assert!(notes[0].frequency > notes[1].frequency && notes[1].at > notes[0].at);

        for i in 0..400 {
            lines.push(line(Role::Text, at(110 + i * 2, 300)));
        }
        lines.push(line(Role::Button, at(600, 500)));
        let notes = sweep(&lines, AREA);
        assert_eq!(notes.len(), MOST);
        assert_eq!(notes.iter().filter(|n| n.voice == Voice::Bell).count(), 3);
        let samples = render(&notes);
        assert!(samples.len() as u32 / 2 < RATE * 4);
        assert!(samples.iter().all(|s| s.unsigned_abs() < 32_000));
        assert_eq!(wav(&samples).len(), 44 + samples.len() * 2);
        assert!(render(&[]).is_empty());
    }
}
