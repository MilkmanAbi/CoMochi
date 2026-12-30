//! Reaching things without a mouse: letters on controls, a grid that closes in
//! on a point, scanning with one switch, and clicking by resting.

use crate::model::Rect;
use std::time::Duration;

/// Easy to reach and hard to confuse, best first.
const LETTERS: &str = "asdfghjklqweruiopzxcvbnmty";

/// A short label for each of `count` things. All have the same length, so
/// typing one never presses another on the way.
pub fn labels(count: usize) -> Vec<String> {
    let letters: Vec<char> = LETTERS.chars().collect();
    if count <= letters.len() {
        return letters[..count].iter().map(char::to_string).collect();
    }
    letters
        .iter()
        .flat_map(|a| letters.iter().map(move |b| format!("{a}{b}")))
        .take(count)
        .collect()
}

/// The most things that can have letters.
pub const MOST_HINTS: usize = 26 * 26;

/// A pointer moved by choosing one of nine parts, again and again.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    /// The part now, and those before it.
    pub parts: Vec<Rect>,
}

/// Keys laid out like the grid: letters on the left hand, or a number pad.
pub const GRID_KEYS: [[char; 3]; 3] = [['q', 'w', 'e'], ['a', 's', 'd'], ['z', 'x', 'c']];
const PAD_KEYS: [[char; 3]; 3] = [['7', '8', '9'], ['4', '5', '6'], ['1', '2', '3']];

impl Grid {
    pub fn new(area: Rect) -> Grid {
        Grid { parts: vec![area] }
    }

    pub fn area(&self) -> Rect {
        self.parts.last().copied().unwrap_or_default()
    }

    pub fn centre(&self) -> (i32, i32) {
        self.area().center()
    }

    /// The nine parts, by row and column.
    pub fn cell(&self, row: i32, column: i32) -> Rect {
        let a = self.area();
        // From edges, so the parts meet exactly whatever the size.
        let edge = |start: i32, size: i32, i: i32| start + size * i / 3;
        let (x, y) = (edge(a.x, a.w, column), edge(a.y, a.h, row));
        Rect {
            x,
            y,
            w: edge(a.x, a.w, column + 1) - x,
            h: edge(a.y, a.h, row + 1) - y,
        }
    }

    /// Goes into the part a key stands for. False if it is not a grid key.
    pub fn key(&mut self, key: char) -> bool {
        for keys in [GRID_KEYS, PAD_KEYS] {
            for (row, line) in keys.iter().enumerate() {
                if let Some(column) = line.iter().position(|k| *k == key) {
                    let part = self.cell(row as i32, column as i32);
                    // Until there is nothing left to divide.
                    if part.w >= 1 && part.h >= 1 {
                        self.parts.push(part);
                    }
                    return true;
                }
            }
        }
        false
    }

    pub fn back(&mut self) {
        if self.parts.len() > 1 {
            self.parts.pop();
        }
    }

    /// Shifts the part, by a quarter of its size or at least a pixel.
    pub fn nudge(&mut self, dx: i32, dy: i32) {
        if let Some(part) = self.parts.last_mut() {
            part.x += dx * (part.w / 4).max(1);
            part.y += dy * (part.h / 4).max(1);
        }
    }
}

/// One switch, any number of things: a highlight moves by itself over groups,
/// the switch picks the group, then a smaller one inside it, then the thing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scan {
    count: usize,
    /// The ranges chosen so far, and the one being divided last.
    chosen: Vec<(usize, usize)>,
    /// Which part of the last range is lit.
    lit: usize,
    /// Times round without the switch.
    rounds: u32,
}

/// Parts at each level. Few enough to wait for, and four levels reach 625.
const PARTS: usize = 5;
/// Rounds before going back out, or ending.
const PATIENCE: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scanned {
    /// These are lit now.
    Lit(usize, usize),
    /// This one was chosen.
    Chose(usize),
    /// Nobody pressed the switch for a while.
    Ended,
}

impl Scan {
    pub fn new(count: usize) -> Scan {
        Scan {
            count,
            chosen: vec![(0, count)],
            lit: 0,
            rounds: 0,
        }
    }

    /// The parts of the range being divided.
    fn parts(&self) -> Vec<(usize, usize)> {
        let (start, end) = self.chosen.last().copied().unwrap_or((0, self.count));
        let n = end - start;
        let parts = n.min(PARTS);
        (0..parts)
            .map(|i| (start + n * i / parts, start + n * (i + 1) / parts))
            .collect()
    }

    pub fn now(&self) -> Scanned {
        match self.parts().get(self.lit) {
            Some(&(a, b)) => Scanned::Lit(a, b),
            None => Scanned::Ended,
        }
    }

    /// The highlight moves on.
    pub fn step(&mut self) -> Scanned {
        self.lit += 1;
        if self.lit >= self.parts().len() {
            self.lit = 0;
            self.rounds += 1;
            if self.rounds >= PATIENCE {
                // A wrong group is left by waiting, the only thing one switch
                // can always do.
                self.rounds = 0;
                self.chosen.pop();
                if self.chosen.is_empty() {
                    return Scanned::Ended;
                }
            }
        }
        self.now()
    }

    /// The switch was pressed.
    pub fn press(&mut self) -> Scanned {
        let Some(&(a, b)) = self.parts().get(self.lit) else {
            return Scanned::Ended;
        };
        if b - a == 1 {
            return Scanned::Chose(a);
        }
        self.chosen.push((a, b));
        self.lit = 0;
        self.rounds = 0;
        self.now()
    }
}

/// Clicks when the pointer rests, once for each rest.
#[derive(Clone, Debug)]
pub struct Dwell {
    after: Duration,
    at: (i32, i32),
    rested: Duration,
    /// Wait for a real move before clicking again.
    done: bool,
}

/// A hand's tremble is not a move.
const STILL: i32 = 12;

impl Dwell {
    /// Starts done: turning it on must not click where the pointer happens to
    /// be.
    pub fn new(after: Duration, at: (i32, i32)) -> Dwell {
        Dwell {
            after,
            at,
            rested: Duration::ZERO,
            done: true,
        }
    }

    /// How far along the rest is, for showing: 0 to 1.
    pub fn progress(&self) -> f32 {
        if self.done {
            return 0.0;
        }
        (self.rested.as_secs_f32() / self.after.as_secs_f32()).min(1.0)
    }

    /// The person clicked or typed: they need no help with this rest.
    pub fn cancel(&mut self) {
        self.done = true;
    }

    /// Something other than the person moved the pointer here, or uses it: wait
    /// for them to move it.
    pub fn settle(&mut self, at: (i32, i32)) {
        self.at = at;
        self.rested = Duration::ZERO;
        self.done = true;
    }

    /// Whether to click now.
    pub fn tick(&mut self, at: (i32, i32), passed: Duration) -> bool {
        let moved = (at.0 - self.at.0).abs().max((at.1 - self.at.1).abs()) > STILL;
        if moved {
            self.at = at;
            self.rested = Duration::ZERO;
            self.done = false;
            return false;
        }
        if self.done {
            return false;
        }
        self.rested += passed;
        self.done = self.rested >= self.after;
        self.done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_unique_and_none_begins_another() {
        for count in [0, 1, 26, 27, 300, MOST_HINTS] {
            let all = labels(count);
            assert_eq!(all.len(), count);
            for (i, a) in all.iter().enumerate().take(60) {
                for b in &all[i + 1..] {
                    assert!(!a.starts_with(b.as_str()) && !b.starts_with(a.as_str()));
                }
            }
        }
    }

    #[test]
    fn a_grid_closes_in_on_any_point() {
        let screen = Rect {
            x: -100,
            y: 0,
            w: 2736,
            h: 1824,
        };
        for target in [(0, 0), (1234, 987), (2600, 1800)] {
            let mut grid = Grid::new(screen);
            for _ in 0..7 {
                let mut next = None;
                for row in 0..3 {
                    for column in 0..3 {
                        let c = grid.cell(row, column);
                        if target.0 >= c.x
                            && target.0 < c.x + c.w
                            && target.1 >= c.y
                            && target.1 < c.y + c.h
                        {
                            next = Some(GRID_KEYS[row as usize][column as usize]);
                        }
                    }
                }
                assert!(grid.key(next.expect("the parts cover the area")));
            }
            let (x, y) = grid.centre();
            assert!((x - target.0).abs() <= 4 && (y - target.1).abs() <= 4);
        }
        let mut grid = Grid::new(screen);
        assert!(grid.key('5') && !grid.key('k'));
        grid.back();
        grid.back();
        assert_eq!(grid.area(), screen);
    }

    #[test]
    fn one_switch_reaches_everything() {
        for count in [1, 2, 5, 6, 37, 200] {
            for wanted in 0..count {
                let mut scan = Scan::new(count);
                let mut state = scan.now();
                let mut waits = 0;
                loop {
                    state = match state {
                        Scanned::Lit(a, b) if (a..b).contains(&wanted) => scan.press(),
                        Scanned::Lit(..) => {
                            waits += 1;
                            scan.step()
                        }
                        Scanned::Chose(found) => {
                            assert_eq!(found, wanted);
                            break;
                        }
                        Scanned::Ended => panic!("{wanted} of {count} was never reached"),
                    };
                }
                assert!(waits <= 16, "{waits} waits for {wanted} of {count}");
            }
        }
        assert_eq!(Scan::new(0).now(), Scanned::Ended);
    }

    #[test]
    fn a_wrong_group_is_left_by_waiting_and_scanning_ends() {
        let mut scan = Scan::new(25);
        assert_eq!(scan.press(), Scanned::Lit(0, 1));
        let mut seen = Vec::new();
        for _ in 0..PARTS * PATIENCE as usize {
            seen.push(scan.step());
        }
        assert_eq!(seen.last(), Some(&Scanned::Lit(0, 5)));
        let ended = (0..PARTS * PATIENCE as usize).map(|_| scan.step()).last();
        assert_eq!(ended, Some(Scanned::Ended));
    }

    #[test]
    fn resting_clicks_once_and_only_after_a_move() {
        let tick = Duration::from_millis(100);
        let mut dwell = Dwell::new(Duration::from_millis(500), (0, 0));
        assert!(
            (0..20).all(|_| !dwell.tick((3, 3), tick)),
            "nothing moved yet"
        );
        assert!(!dwell.tick((200, 0), tick));
        let clicks = (0..30)
            .filter(|i| dwell.tick((200 + i % 5, 0), tick))
            .count();
        assert_eq!(clicks, 1, "a trembling hand is still resting");
        // The grid put the pointer there; so did an agent.
        dwell.settle((900, 900));
        assert!((0..20).all(|_| !dwell.tick((900, 900), tick)));
        dwell.tick((400, 0), tick);
        dwell.cancel();
        assert!((0..20).all(|_| !dwell.tick((400, 0), tick)));
    }
}
