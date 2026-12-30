//! Colour filters for the whole screen, as matrices. The numbers come from the
//! author's Backdrop: warm tints, Windows' own reading tints, and filters that
//! move what a colour-blind eye loses into colours it still tells apart.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    #[default]
    None,
    Amber,
    LessBlue,
    Sepia,
    Dim,
    NightRed,
    Grayscale,
    Inverted,
    /// Red-green, green weak.
    Deuteranopia,
    /// Red-green, red weak.
    Protanopia,
    /// Blue-yellow.
    Tritanopia,
    Orange,
    Pink,
    Yellow,
    Blue,
    Green,
}

pub const FILTERS: [(Filter, &str); 16] = [
    (Filter::None, "no filter"),
    (Filter::Amber, "amber"),
    (Filter::LessBlue, "less blue"),
    (Filter::Sepia, "sepia"),
    (Filter::Dim, "dim"),
    (Filter::NightRed, "night red"),
    (Filter::Grayscale, "greyscale"),
    (Filter::Inverted, "inverted"),
    (Filter::Deuteranopia, "red-green, green weak"),
    (Filter::Protanopia, "red-green, red weak"),
    (Filter::Tritanopia, "blue-yellow"),
    (Filter::Orange, "orange tint"),
    (Filter::Pink, "pink tint"),
    (Filter::Yellow, "yellow tint"),
    (Filter::Blue, "blue tint"),
    (Filter::Green, "green tint"),
];

impl Filter {
    pub fn title(self) -> &'static str {
        FILTERS
            .iter()
            .find(|(f, _)| *f == self)
            .map_or("", |(_, t)| t)
    }
    pub fn next(self) -> Filter {
        let at = FILTERS.iter().position(|(f, _)| *f == self).unwrap_or(0);
        FILTERS[(at + 1) % FILTERS.len()].0
    }
}

/// `out[i] = sum(m[i][j] * in[j]) + o[i]`, for red, green and blue.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix {
    pub m: [[f32; 3]; 3],
    pub o: [f32; 3],
}

const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

impl Matrix {
    pub const IDENTITY: Matrix = Matrix {
        m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        o: [0.0; 3],
    };

    fn diagonal(d: [f32; 3]) -> Matrix {
        let mut r = Matrix {
            m: [[0.0; 3]; 3],
            o: [0.0; 3],
        };
        for (i, v) in d.into_iter().enumerate() {
            r.m[i][i] = v;
        }
        r
    }

    pub fn of(&self, c: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|i| (0..3).map(|j| self.m[i][j] * c[j]).sum::<f32>() + self.o[i])
    }

    /// This, and then `next`.
    pub fn then(&self, next: &Matrix) -> Matrix {
        Matrix {
            m: std::array::from_fn(|i| {
                std::array::from_fn(|j| (0..3).map(|k| next.m[i][k] * self.m[k][j]).sum())
            }),
            o: next.of(self.o),
        }
    }

    /// Between no change (0) and all of it (1).
    fn at_strength(&self, k: f32) -> Matrix {
        let id = Matrix::IDENTITY;
        Matrix {
            m: std::array::from_fn(|i| {
                std::array::from_fn(|j| id.m[i][j] + k * (self.m[i][j] - id.m[i][j]))
            }),
            o: self.o.map(|o| o * k),
        }
    }

    pub fn is_identity(&self) -> bool {
        let id = Matrix::IDENTITY;
        (0..3).all(|i| {
            self.o[i].abs() < 1e-4 && (0..3).all(|j| (self.m[i][j] - id.m[i][j]).abs() < 1e-4)
        })
    }
}

/// Simulates the deficiency (Machado 2009, severity 1) and moves what is lost
/// into the channels still seen.
fn daltonize(simulated: [[f32; 3]; 3], moved: [[f32; 3]; 3]) -> Matrix {
    let mut r = Matrix::IDENTITY;
    for i in 0..3 {
        for j in 0..3 {
            r.m[i][j] += (0..3)
                .map(|k| moved[i][k] * (f32::from(u8::from(k == j)) - simulated[k][j]))
                .sum::<f32>();
        }
    }
    r
}

fn full(filter: Filter) -> Matrix {
    const TO_GB: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [0.7, 1.0, 0.0], [0.7, 0.0, 1.0]];
    const TO_RG: [[f32; 3]; 3] = [[1.0, 0.0, 0.7], [0.0, 1.0, 0.7], [0.0, 0.0, 0.0]];
    let d = Matrix::diagonal;
    match filter {
        Filter::None => Matrix::IDENTITY,
        Filter::Amber => d([1.0, 0.64, 0.16]),
        Filter::LessBlue => d([1.0, 0.87, 0.64]),
        Filter::Sepia => Matrix {
            m: [
                [0.291, 0.569, 0.140],
                [0.258, 0.508, 0.124],
                [0.201, 0.395, 0.097],
            ],
            o: [0.0; 3],
        },
        Filter::Dim => d([0.35; 3]),
        Filter::NightRed => Matrix {
            m: [LUMA, [0.0; 3], [0.0; 3]],
            o: [0.0; 3],
        },
        Filter::Grayscale => Matrix {
            m: [LUMA; 3],
            o: [0.0; 3],
        },
        Filter::Inverted => Matrix {
            o: [1.0; 3],
            ..d([-1.0; 3])
        },
        Filter::Deuteranopia => daltonize(
            [
                [0.367322, 0.860646, -0.227968],
                [0.280085, 0.672501, 0.047413],
                [-0.011820, 0.042940, 0.968881],
            ],
            TO_GB,
        ),
        Filter::Protanopia => daltonize(
            [
                [0.152286, 1.052583, -0.204868],
                [0.114503, 0.786281, 0.099216],
                [-0.003882, -0.048116, 1.051998],
            ],
            TO_GB,
        ),
        Filter::Tritanopia => daltonize(
            [
                [1.255528, -0.076749, -0.178779],
                [-0.078411, 0.930809, 0.147602],
                [0.004733, 0.691367, 0.303900],
            ],
            TO_RG,
        ),
        Filter::Orange => d([0.95, 0.81, 0.63]),
        Filter::Pink => d([0.91, 0.70, 0.78]),
        Filter::Yellow => d([1.0, 0.95, 0.69]),
        Filter::Blue => d([0.81, 0.91, 1.0]),
        Filter::Green => d([0.78, 0.91, 0.84]),
    }
}

fn to_linear(s: f32) -> f32 {
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

/// Added light means a share of white, wherever white is. `white` is 0 for
/// ordinary screens; with HDR on, Windows filters in linear light where white
/// sits at some other value.
pub fn at_white(mut matrix: Matrix, white: f32) -> Matrix {
    if white > 0.0 {
        matrix.o = matrix.o.map(|o| o * white);
    }
    matrix
}

/// The whole effect: the filter at a strength (10 to 100), and deeper blacks.
pub fn effect(filter: Filter, strength: u8, deep_blacks: bool, white: f32) -> Matrix {
    let k = f32::from(strength.clamp(10, 100)) / 100.0;
    let mut r = at_white(full(filter).at_strength(k), white);
    if deep_blacks {
        // The same bit of light off every pixel, the rest stretched back out:
        // white stays white and dark greys become black.
        let mut cut = 0.125;
        if white > 0.0 {
            cut = to_linear(cut);
        }
        let gain = 1.0 / (1.0 - cut);
        let level = if white > 0.0 { white } else { 1.0 };
        for i in 0..3 {
            r.m[i] = r.m[i].map(|v| v * gain);
            r.o[i] = (r.o[i] - cut * level) * gain;
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.02)
    }

    #[test]
    fn filters_do_what_their_names_say() {
        let (white, black) = ([1.0; 3], [0.0; 3]);
        assert!(effect(Filter::None, 100, false, 0.0).is_identity());
        let inverted = effect(Filter::Inverted, 100, false, 0.0);
        assert!(near(inverted.of(white), black) && near(inverted.of(black), white));
        // With HDR white elsewhere, inverting still swaps the two ends.
        let hdr = effect(Filter::Inverted, 100, false, 2.5);
        assert!(near(hdr.of([2.5; 3]), black) && near(hdr.of(black), [2.5; 3]));
        // Colour-blind filters leave greys alone.
        for f in [Filter::Deuteranopia, Filter::Protanopia, Filter::Tritanopia] {
            assert!(
                near(effect(f, 100, false, 0.0).of([0.5; 3]), [0.5; 3]),
                "{f:?}"
            );
        }
        for (f, _) in FILTERS {
            let weak = effect(f, 10, false, 0.0).of([0.8, 0.4, 0.2]);
            let full = effect(f, 100, false, 0.0).of([0.8, 0.4, 0.2]);
            let away = |c: [f32; 3]| (c[0] - 0.8).abs() + (c[1] - 0.4).abs() + (c[2] - 0.2).abs();
            assert!(away(weak) <= away(full), "{f:?}");
        }
    }

    #[test]
    fn red_and_green_move_apart_for_a_red_green_eye() {
        // How far apart two colours look to someone without green cones.
        let seen = Matrix {
            m: [
                [0.367322, 0.860646, -0.227968],
                [0.280085, 0.672501, 0.047413],
                [-0.011820, 0.042940, 0.968881],
            ],
            o: [0.0; 3],
        };
        let (red, green) = ([0.7, 0.35, 0.2], [0.45, 0.45, 0.2]);
        let apart = |f: &Matrix| -> f32 {
            let (a, b) = (seen.of(f.of(red)), seen.of(f.of(green)));
            (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
        };
        let helped = effect(Filter::Deuteranopia, 100, false, 0.0);
        assert!(apart(&helped) > apart(&Matrix::IDENTITY) * 1.5);
    }

    #[test]
    fn deeper_blacks_keep_white_and_combine_in_order() {
        for white in [0.0, 2.5] {
            let level = if white > 0.0 { white } else { 1.0 };
            let deep = effect(Filter::None, 100, true, white);
            assert!(near(deep.of([level; 3]), [level; 3]));
            assert!(deep.of([0.0; 3])[0] < 0.0);
        }
        let half = Matrix::diagonal([0.5; 3]);
        let inverted = full(Filter::Inverted);
        assert!(near(half.then(&inverted).of([1.0; 3]), [0.5; 3]));
        assert!(near(inverted.then(&half).of([0.0; 3]), [0.5; 3]));
    }

    #[test]
    fn stepping_goes_through_all_and_back() {
        let mut f = Filter::None;
        for _ in 0..FILTERS.len() {
            f = f.next();
        }
        assert_eq!(f, Filter::None);
    }
}
