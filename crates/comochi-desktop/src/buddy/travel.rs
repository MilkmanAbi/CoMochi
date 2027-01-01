//! How the mochi gets from one place to another: it crouches, hops, lands soft
//! and wobbles. Numbers only, so that every moment of it can be checked.

use std::f32::consts::{PI, TAU};

type Spot = (f32, f32);

const READY: f32 = 0.14;
/// After the last landing, until the wobble is over.
const WOBBLE: f32 = 0.55;
/// How long a landing flattens it, each side of the moment itself.
const SOFT: f32 = 0.05;

pub struct Trip {
    from: Spot,
    pub to: Spot,
    hops: u32,
    /// Seconds for each hop.
    each: f32,
    height: f32,
}

/// Where it is at a moment, and its shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    pub at: Spot,
    /// How far up it is, in pixels.
    pub up: f32,
    /// 0 on the ground to 1 at the top of a hop.
    pub air: f32,
    pub squash: f32,
    pub lean: f32,
}

impl Trip {
    /// `body` is its width in pixels: a large mochi takes larger hops.
    pub fn new(from: Spot, to: Spot, body: f32) -> Trip {
        let far = (to.0 - from.0).hypot(to.1 - from.1);
        let hops = (far / (body * 4.5)).ceil().clamp(1.0, 3.0);
        let long = far / hops / body;
        Trip {
            from,
            to,
            hops: hops as u32,
            each: (0.34 + 0.035 * long).min(0.52),
            height: body * (0.35 + 0.16 * long).min(0.95),
        }
    }

    /// Until it has landed for good.
    pub fn lands(&self) -> f32 {
        READY + self.each * self.hops as f32
    }

    pub fn over(&self, t: f32) -> bool {
        t >= self.lands() + WOBBLE
    }

    pub fn at(&self, t: f32) -> Moment {
        let hops = self.hops as f32;
        let way = ((t - READY) / (self.each * hops)).clamp(0.0, 1.0);
        // Mostly even, with a soft start and end.
        let even = way * 0.55 + way * way * (3.0 - 2.0 * way) * 0.45;
        let part = if way < 1.0 { (way * hops).fract() } else { 1.0 };
        let air = if t > READY {
            (part * PI).sin().max(0.0)
        } else {
            0.0
        };
        // Later hops of one trip are lower.
        let low = 1.0 - 0.18 * (way * hops).floor().min(hops - 1.0);
        let mut squash = -0.07 * air;
        for n in 0..=self.hops {
            let since = t - READY - self.each * n as f32;
            squash += if n == self.hops && since >= 0.0 {
                0.13 * (-since * 7.0).exp() * (since * TAU * 2.9).cos()
            } else {
                0.13 * (-(since / SOFT).powi(2)).exp()
            };
        }
        let side = (self.to.0 - self.from.0).clamp(-1.0, 1.0);
        let moving = (way * PI).sin();
        Moment {
            at: (
                self.from.0 + (self.to.0 - self.from.0) * even,
                self.from.1 + (self.to.1 - self.from.1) * even,
            ),
            up: air * self.height * low,
            air,
            squash,
            lean: side * moving * 6.0,
        }
    }
}

/// A number that follows another like something on a spring.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub now: f32,
    speed: f32,
    /// How quickly it gets there, and how little it swings past.
    stiff: f32,
    damp: f32,
}

impl Spring {
    pub fn new(now: f32, stiff: f32, damp: f32) -> Spring {
        Spring {
            now,
            speed: 0.0,
            stiff,
            damp,
        }
    }

    /// Goes on by `dt` seconds towards `to`. In small steps, so that a late
    /// picture does not throw it.
    pub fn follow(&mut self, to: f32, dt: f32) {
        let steps = (dt / 0.004).ceil().clamp(1.0, 60.0);
        let dt = dt.min(0.24) / steps;
        for _ in 0..steps as u32 {
            self.speed += ((to - self.now) * self.stiff - self.speed * self.damp) * dt;
            self.now += self.speed * dt;
        }
    }

    pub fn rests(&self, to: f32, near: f32) -> bool {
        (self.now - to).abs() < near && self.speed.abs() < near * 20.0
    }

    pub fn put(&mut self, to: f32) {
        self.now = to;
        self.speed = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_leaves_from_one_place_and_lands_on_the_other() {
        for (to, hops) in [((160.0, 40.0), 1), ((900.0, -500.0), 2), ((1900.0, 0.0), 3)] {
            let trip = Trip::new((0.0, 0.0), to, 120.0);
            assert_eq!(trip.hops, hops);
            assert_eq!(trip.at(0.0).at, (0.0, 0.0));
            let end = trip.at(trip.lands());
            assert!((end.at.0 - to.0).abs() < 0.5 && (end.at.1 - to.1).abs() < 0.5);
            assert!(end.up < 0.5, "{end:?}");
            assert!(trip.over(trip.lands() + 1.0));
            // Nobody wants to wait for it.
            assert!(trip.lands() < 1.8);
        }
    }

    #[test]
    fn it_never_jerks() {
        for to in [(30.0, 0.0), (700.0, 300.0), (-1900.0, -900.0)] {
            let trip = Trip::new((0.0, 0.0), to, 120.0);
            let far = to.0.hypot(to.1);
            let mut before = trip.at(0.0);
            for frame in 1..400 {
                let m = trip.at(frame as f32 / 120.0);
                let step = (m.at.0 - before.at.0).hypot(m.at.1 - before.at.1);
                assert!(step <= far * 0.05 + 1.0, "{step} at {frame}");
                assert!((m.up - before.up).abs() < 14.0, "{frame}: {m:?}");
                assert!((m.squash - before.squash).abs() < 0.045, "{frame}: {m:?}");
                assert!((m.lean - before.lean).abs() < 0.6, "{frame}: {m:?}");
                assert!(m.squash.abs() < 0.2);
                before = m;
            }
            assert!(before.squash.abs() < 0.005, "still wobbling");
        }
    }

    #[test]
    fn a_spring_arrives_even_when_pictures_are_late() {
        for dt in [1.0 / 144.0, 1.0 / 60.0, 0.1, 2.0] {
            let mut s = Spring::new(0.0, 320.0, 24.0);
            let mut most = 0.0f32;
            for _ in 0..(3.0 / dt) as u32 + 20 {
                s.follow(1.0, dt);
                most = most.max(s.now);
            }
            assert!(s.rests(1.0, 0.01), "{dt}: {s:?}");
            assert!(most < 1.2, "{dt}: {most}");
        }
    }
}
