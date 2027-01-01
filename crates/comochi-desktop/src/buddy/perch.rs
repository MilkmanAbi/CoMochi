//! Where the mochi stands to help with something: close by, never on it, and
//! not on what comes next.

/// Left, top, right, bottom.
pub type Area = (i32, i32, i32, i32);

/// From the left, top, width and height a page gives.
pub fn area(at: [i32; 4]) -> Area {
    (at[0], at[1], at[0] + at[2], at[1] + at[3])
}

fn shared(a: Area, b: Area) -> i64 {
    let wide = i64::from(a.2.min(b.2) - a.0.max(b.0)).max(0);
    let tall = i64::from(a.3.min(b.3) - a.1.max(b.1)).max(0);
    wide * tall
}

fn outside(a: Area, screen: Area) -> i64 {
    i64::from(a.2 - a.0) * i64::from(a.3 - a.1) - shared(a, screen)
}

/// Where its words begin, for feet at `x`: away from what it points at, so that
/// they lie over as little of the page as they can.
pub fn words_from(x: f32, width: f32, target: Option<Area>) -> f32 {
    let part = match target {
        Some(t) if x > t.2 as f32 => 0.2,
        Some(t) if x < t.0 as f32 => 0.8,
        _ => 0.5,
    };
    x - width * part
}

/// The end of a line hidden is a line that cannot be read.
fn touched(over: i64) -> i64 {
    if over > 0 {
        over * 4 + 6000
    } else {
        0
    }
}

/// What is on the page, and where it may stand.
pub struct Page<'a> {
    /// What comes next, which must stay in view.
    pub next: &'a [Area],
    /// Everything to read or to press.
    pub taken: &'a [Area],
    /// The window it helps with.
    pub window: Area,
    pub screen: Area,
}

/// The middle of its feet. `body` is its width and height, `bubble` that of
/// what it will say, just over its head. It looks over the whole page for
/// room, and would rather stand further off than on something to read: the
/// ring shows what it means. Without a target it stays near `from`.
pub fn perch(
    target: Option<Area>,
    from: (i32, i32),
    page: &Page,
    body: (i32, i32),
    bubble: (i32, i32),
) -> (i32, i32) {
    let (w, h) = body;
    let screen = page.screen;
    let places = |(x, y): (i32, i32)| {
        let left = (words_from(x as f32, bubble.0 as f32, target) as i32)
            .min(screen.2 - bubble.0)
            .max(screen.0);
        [
            (x - w / 2, y - h, x + w / 2, y),
            (left, y - h - bubble.1, left + bubble.0, y - h),
        ]
    };
    let cost = |spot: (i32, i32)| {
        let both = places(spot);
        let over = |what: &Area| both.iter().map(|b| shared(*b, *what)).sum::<i64>();
        let off = |area: Area| both.iter().map(|b| outside(*b, area)).sum::<i64>();
        let near = match target {
            // From its side to the side of the target.
            Some(t) => {
                let b = both[0];
                let x = (b.0 - t.2).max(t.0 - b.2).max(0);
                let y = (b.1 - t.3).max(t.1 - b.3).max(0);
                f64::from(x).hypot(f64::from(y))
            }
            None => f64::from(spot.0 - from.0).hypot(f64::from(spot.1 - from.1)),
        };
        target.iter().map(&over).sum::<i64>() * 40
            + page.next.iter().map(&over).sum::<i64>() * 6
            + page.taken.iter().map(|t| touched(over(t))).sum::<i64>()
            + off(page.window)
            + off(screen) * 60
            + (near * 14.0) as i64
    };
    let mut spots = vec![from];
    if let Some(t) = target {
        let (gap, foot) = (w / 6, t.3 + h / 12);
        spots = vec![(t.2 + gap + w / 2, foot), (t.0 - gap - w / 2, foot)];
    }
    let step = (w / 5).max(8);
    for y in (screen.1 + h..=screen.3).step_by(step as usize) {
        for x in (screen.0 + w / 2..=screen.2 - w / 2).step_by(step as usize) {
            spots.push((x, y));
        }
    }
    spots.into_iter().min_by_key(|s| cost(*s)).unwrap_or(from)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = (0, 0, 1920, 1040);
    const BODY: (i32, i32) = (90, 80);
    const WORDS: (i32, i32) = (300, 130);

    const EMPTY: Page = Page {
        next: &[],
        taken: &[],
        window: SCREEN,
        screen: SCREEN,
    };

    #[test]
    fn it_finds_the_empty_part_of_a_page() {
        // Lines of text down the left, boxes among them, and room on the right.
        let taken: Vec<Area> = (0..20)
            .map(|n| (20, 150 + n * 40, 20 + 300 + (n * 67) % 400, 170 + n * 40))
            .collect();
        let page = Page {
            taken: &taken,
            ..EMPTY
        };
        for target in &taken {
            let spot = perch(Some(*target), (0, 0), &page, BODY, WORDS);
            for line in &taken {
                assert!(!covers(spot, *target, *line), "{target:?}: {spot:?}");
            }
            assert!(spot.0 - target.2 < 700, "too far off: {target:?} {spot:?}");
        }
        // And when it only says something, without pointing.
        let (x, y) = perch(None, (300, 600), &page, BODY, WORDS);
        let (words, itself) = (
            (x - 150, y - 210, x + 150, y - 80),
            (x - 45, y - 80, x + 45, y),
        );
        let over = |t: &Area| shared(words, *t) + shared(itself, *t);
        assert!(taken.iter().all(|t| over(t) == 0), "{x} {y}");
    }

    fn covers((x, y): (i32, i32), target: Area, what: Area) -> bool {
        let itself = (x - 45, y - 80, x + 45, y);
        let left = (words_from(x as f32, 300.0, Some(target)) as i32).clamp(0, 1920 - 300);
        shared(itself, what) + shared((left, y - 210, left + 300, y - 80), what) > 0
    }

    #[test]
    fn it_covers_neither_the_box_nor_the_next_ones() {
        // Short boxes, as on an old page; wide ones, one under the other; and
        // one at the top of the screen.
        for (x, w, top, gap) in [
            (375, 176, 300, 37),
            (200, 1500, 320, 90),
            (40, 700, 260, 60),
        ] {
            let all: Vec<Area> = (0..8)
                .map(|n| (x, top + n * gap, x + w, top + n * gap + 24))
                .collect();
            for n in 0..all.len() {
                let page = Page {
                    next: &all[n + 1..],
                    ..EMPTY
                };
                let spot = perch(Some(all[n]), (0, 0), &page, BODY, WORDS);
                assert!(!covers(spot, all[n], all[n]), "box {n} of {x}: {spot:?}");
                for next in &all[n + 1..] {
                    assert!(!covers(spot, all[n], *next), "box {n} of {x}: {spot:?}");
                }
            }
        }
    }

    #[test]
    fn it_stays_on_the_screen() {
        for target in [
            (0, 400, 1920, 440),
            (1700, 900, 1900, 1030),
            (0, 300, 60, 330),
        ] {
            let (x, y) = perch(Some(target), (0, 0), &EMPTY, BODY, WORDS);
            assert!(
                (45..=1875).contains(&x) && (210..=1040).contains(&y),
                "{x} {y}"
            );
        }
    }
}
