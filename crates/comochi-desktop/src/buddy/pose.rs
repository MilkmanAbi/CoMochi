//! What the mochi does at a moment, as numbers. No drawing and no clock, so
//! every movement can be tried at any time. Lengths are in the artwork's own
//! units: the body is about 660 wide.

use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mood {
    Idle,
    /// Nobody has touched the computer for a while.
    Asleep,
    /// Just clicked or stroked.
    Happy,
    /// Hanging from the pointer.
    Held,
    /// An agent is using the computer.
    Working,
    Listening,
    Thinking,
    /// There is a question on screen for the person.
    Asking,
    /// The person stopped an agent.
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Eyes {
    /// How far open, 0 to 1.
    Open(f32),
    Wide,
    Happy,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mouth {
    Cat,
    /// How far open, 0 to 1.
    Open(f32),
    /// Side to side, -1 to 1.
    Chewing(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bit {
    Heart,
    Snore,
    Dot,
    Note,
    Bang,
    Question,
}

/// A small thing floating by the mochi.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Floating {
    pub bit: Bit,
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub alpha: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    /// Wider and lower above 0, taller and thinner below.
    pub squash: f32,
    /// Degrees, to the right.
    pub lean: f32,
    /// Off the ground.
    pub lift: f32,
    /// Where it looks: -1 to 1 each way.
    pub look: (f32, f32),
    pub eyes: Eyes,
    pub mouth: Mouth,
    /// How far the dango is up at the mouth, 0 to 1; below 0 it is lowered.
    pub dango: f32,
    /// Fuller cheeks.
    pub cheeks: f32,
    /// The two pink strokes: how visible.
    pub marks: f32,
    pub floating: Vec<Floating>,
}

/// Smooth from 0 to 1.
fn ease(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Up from `a` to `b`, then down from `c` to `d`.
fn between(t: f32, a: f32, b: f32, c: f32, d: f32) -> f32 {
    ease((t - a) / (b - a)) * (1.0 - ease((t - c) / (d - c)))
}

/// A number that looks random, the same for the same `n`.
fn dice(n: u32) -> u32 {
    let n = n.wrapping_mul(0x9E37_79B9) ^ 0x5bd1_e995;
    (n ^ (n >> 15)).wrapping_mul(0x85eb_ca6b) >> 8
}

/// Little things to do, one at most in each of these many seconds.
const TURN: f32 = 14.0;
/// None takes longer than this.
const LONGEST: f32 = 4.2;

/// How open the eyes are: a quick blink every few seconds.
fn blink(t: f32) -> f32 {
    let turn = (t / 3.7).floor();
    let at = t - turn * 3.7 - 1.0 - (dice(turn as u32 + 7) % 100) as f32 / 60.0;
    1.0 - between(at, 0.0, 0.07, 0.09, 0.18)
}

/// Goes up, fades in and out, and starts again.
fn rising(bit: Bit, t: f32, period: f32, x: f32, y: f32, size: f32) -> Floating {
    let part = (t / period).rem_euclid(1.0);
    Floating {
        bit,
        x: x + (part * TAU).sin() * 14.0,
        y: y - part * 130.0,
        size: size * (0.7 + 0.3 * part),
        alpha: between(part, 0.0, 0.2, 0.7, 1.0),
    }
}

/// A bite: the dango goes up, the mouth opens, and there is chewing.
fn nibble(pose: &mut Pose, t: f32) {
    pose.dango = between(t, 0.0, 0.5, 0.9, 1.4);
    let open = between(t, 0.3, 0.55, 0.75, 0.9);
    let chewing = between(t, 0.9, 1.1, 3.2, 3.6);
    pose.mouth = if chewing > 0.05 {
        Mouth::Chewing((t * TAU * 2.2).sin() * chewing)
    } else if open > 0.05 {
        Mouth::Open(open)
    } else {
        Mouth::Cat
    };
    pose.cheeks = chewing;
    pose.squash += (t * TAU * 2.2).cos() * 0.012 * chewing;
    if chewing > 0.5 {
        pose.eyes = Eyes::Happy;
    }
}

/// A hop of `height` that takes about a second, with a squash either side.
fn hop(pose: &mut Pose, t: f32, height: f32) {
    let air = ((t - 0.25) / 0.45).clamp(0.0, 1.0);
    // The higher of two, when one follows another.
    pose.lift = pose.lift.max((air * PI).sin() * height);
    pose.squash += 0.10 * between(t, 0.0, 0.18, 0.2, 0.3) - 0.06 * (air * PI).sin()
        + 0.09 * between(t, 0.66, 0.74, 0.76, 1.0);
}

/// `since` is how long this mood has lasted, `t` runs on and on, both in
/// seconds. `look` is where the pointer is. With `calm` nothing moves, for
/// people who turned animations off.
pub fn pose(mood: Mood, since: f32, t: f32, look: (f32, f32), calm: bool) -> Pose {
    let t = if calm { 0.0 } else { t };
    let since = if calm { 0.6 } else { since };
    let breath = if calm { 0.0 } else { (t * TAU / 3.4).sin() };
    let mut p = Pose {
        squash: breath * 0.012,
        lean: 0.0,
        lift: 0.0,
        look,
        eyes: Eyes::Open(if calm { 1.0 } else { blink(t) }),
        mouth: Mouth::Cat,
        dango: 0.0,
        cheeks: 0.0,
        marks: 0.0,
        floating: Vec::new(),
    };
    match mood {
        Mood::Idle => {
            let turn = (t / TURN).floor();
            let at = t - turn * TURN;
            if calm || turn < 1.0 || at > LONGEST {
                return p;
            }
            match dice(turn as u32) % 6 {
                0 | 1 => nibble(&mut p, at),
                2 => {
                    // Looks about.
                    let on = between(at, 0.0, 0.4, 2.6, 3.0);
                    let side = if at < 1.5 { -1.0 } else { 1.0 };
                    let turned = side * ease((at - 1.5).abs() / 0.3);
                    p.look = (turned * on + look.0 * (1.0 - on), look.1 * (1.0 - on));
                    p.lean = turned * on * 2.0;
                }
                3 => {
                    hop(&mut p, at, 55.0);
                    hop(&mut p, at - 1.0, 40.0);
                    p.marks = between(at, 0.2, 0.4, 1.6, 2.0);
                }
                4 => {
                    // Sways to a tune only it can hear.
                    let on = between(at, 0.0, 0.4, 3.4, 4.0);
                    p.lean = (at * TAU * 0.8).sin() * 4.0 * on;
                    p.eyes = if on > 0.5 { Eyes::Happy } else { p.eyes };
                    let mut note = rising(Bit::Note, at, 2.0, 1000.0, 330.0, 1.0);
                    note.alpha *= on;
                    p.floating.push(note);
                }
                _ => p.marks = between(at, 0.0, 0.3, 1.6, 2.0),
            }
        }
        Mood::Asleep => {
            let deep = if calm { 0.0 } else { (t * TAU / 5.0).sin() };
            p.squash = 0.05 + deep * 0.02;
            p.lean = -1.5;
            p.eyes = Eyes::Closed;
            p.dango = -0.25;
            for i in 0..2 {
                let x = 930.0 + 60.0 * i as f32;
                let at = t + 1.6 * i as f32 + 0.9;
                p.floating
                    .push(rising(Bit::Snore, at, 3.2, x, 380.0, 0.8 + 0.3 * i as f32));
            }
        }
        Mood::Happy => {
            p.eyes = Eyes::Happy;
            p.cheeks = 0.6;
            p.marks = 1.0;
            if !calm {
                p.squash += (-since * 5.0).exp() * (since * TAU * 3.0).cos() * 0.10;
            }
            for i in 0..2 {
                let x = 860.0 + 130.0 * i as f32;
                let at = since + 0.35 * i as f32 + 0.1;
                p.floating
                    .push(rising(Bit::Heart, at, 1.5, x, 330.0, 1.0 - 0.2 * i as f32));
            }
        }
        Mood::Held => {
            p.eyes = Eyes::Wide;
            p.mouth = Mouth::Open(0.35);
            p.squash = -0.09 + (t * TAU * 1.6).sin() * 0.015;
            p.lean = (t * TAU * 0.9).sin() * 3.0;
            p.lift = 30.0;
        }
        Mood::Working => {
            // One bite after another.
            if calm {
                p.dango = 0.5;
            } else {
                nibble(&mut p, since.rem_euclid(3.8));
            }
            p.marks = 0.6 + 0.4 * (t * TAU).sin();
        }
        Mood::Listening => {
            p.eyes = Eyes::Wide;
            p.lean = 4.0 * ease(since / 0.3) + breath * 0.5;
            p.look = (0.3, -0.2);
            for i in 0..3 {
                let beat = ((t * 1.4 - i as f32 * 0.22) * TAU).sin();
                p.floating.push(Floating {
                    bit: Bit::Dot,
                    x: 930.0 + 55.0 * i as f32,
                    y: 370.0 + beat * 26.0,
                    size: 0.8 + 0.25 * beat,
                    alpha: 1.0,
                });
            }
        }
        Mood::Thinking => {
            p.look = (0.7, -0.9);
            p.lean = 2.0 + breath;
            let on = if calm { 3 } else { (t * 2.0) as u32 % 4 };
            for i in 0..on {
                p.floating.push(Floating {
                    bit: Bit::Dot,
                    x: 925.0 + 58.0 * i as f32,
                    y: 385.0 - 22.0 * i as f32,
                    size: 0.7 + 0.2 * i as f32,
                    alpha: 1.0,
                });
            }
        }
        Mood::Asking => {
            p.eyes = Eyes::Wide;
            if !calm {
                hop(&mut p, since.rem_euclid(1.8), 60.0);
            }
            p.floating.push(Floating {
                bit: Bit::Bang,
                x: 1010.0,
                y: 400.0,
                size: 1.3,
                alpha: 1.0,
            });
        }
        Mood::Stopped => {
            p.lean = -3.0;
            p.dango = -0.15;
            p.floating.push(Floating {
                bit: Bit::Question,
                x: 1010.0,
                y: 390.0 + breath * 8.0,
                size: 1.2,
                alpha: 1.0,
            });
        }
    }
    p
}

/// How long the picture can stay as it is, in milliseconds. Breathing needs few
/// pictures, so a mochi doing nothing costs next to nothing.
pub fn pace(mood: Mood, t: f32, calm: bool) -> u32 {
    if calm {
        return 1000;
    }
    match mood {
        Mood::Asleep => 125,
        Mood::Stopped => 100,
        Mood::Idle => {
            let at = t.rem_euclid(TURN);
            let blinking = blink(t) < 1.0 || blink(t + 0.13) < 1.0;
            if blinking {
                33
            } else if (t >= TURN && at <= LONGEST) || at > TURN - 0.15 {
                45
            } else {
                125
            }
        }
        _ => 33,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const ALL: [Mood; 9] = [
        Mood::Idle,
        Mood::Asleep,
        Mood::Happy,
        Mood::Held,
        Mood::Working,
        Mood::Listening,
        Mood::Thinking,
        Mood::Asking,
        Mood::Stopped,
    ];

    #[test]
    fn it_never_leaves_its_window_or_jumps() {
        for mood in ALL {
            let mut before: Option<Pose> = None;
            for frame in 0..6000 {
                let t = frame as f32 / 30.0;
                let p = pose(mood, t, t, (0.0, 0.0), false);
                assert!(p.squash.abs() < 0.2 && p.lean.abs() < 8.0, "{mood:?} {p:?}");
                assert!((0.0..=80.0).contains(&p.lift), "{mood:?} {p:?}");
                for f in &p.floating {
                    assert!((0.0..=1.0).contains(&f.alpha), "{mood:?} {f:?}");
                    assert!((700.0..1080.0).contains(&f.x) && f.y > 170.0, "{f:?}");
                }
                if let Some(b) = before {
                    let step = (p.squash - b.squash).abs();
                    assert!(step < 0.07, "{mood:?} at {t}: squash by {step}");
                    let step = (p.lift - b.lift).abs();
                    assert!(step < 16.0, "{mood:?} at {t}: lift by {step}");
                    let step = (p.lean - b.lean).abs();
                    assert!(step < 1.5, "{mood:?} at {t}: lean by {step}");
                }
                before = Some(p);
            }
        }
    }

    #[test]
    fn nothing_moves_when_animations_are_off() {
        for mood in ALL {
            let first = pose(mood, 0.0, 0.0, (0.0, 0.0), true);
            for t in [1.0, 9.3, 77.0] {
                assert_eq!(pose(mood, t, t, (0.0, 0.0), true), first, "{mood:?}");
            }
        }
    }

    #[test]
    fn it_does_every_little_thing_and_rests_between() {
        let kinds: std::collections::HashSet<u32> = (1..40).map(|n| dice(n) % 6).collect();
        assert_eq!(kinds.len(), 6);
        let resting = (0..8000)
            .filter(|i| pace(Mood::Idle, TURN + *i as f32 / 10.0, false) > 100)
            .count();
        assert!(resting > 4500, "{resting}");
    }
}
