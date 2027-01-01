//! Draws the mochi with Direct2D, as shapes rather than pictures, so it is sharp
//! at any size and every part can move. The numbers are places in
//! `assets/comochi.png`.

use super::brain::Cue;
use super::pose::{Bit, Eyes, Floating, Mouth, Pose};
use windows::core::{w, Result};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::HDC;
use windows_numerics::{Matrix3x2, Vector2};

/// Where it sits: the middle of the bottom edge.
pub const BASE: (f32, f32) = (670.0, 913.0);
/// The part of the artwork it may use, movements and all.
pub const LEFT: f32 = 180.0;
pub const TOP: f32 = 90.0;
pub const RIGHT: f32 = 1100.0;
pub const BOTTOM: f32 = 975.0;
/// How wide the body is.
pub const BODY: f32 = 660.0;

const INK: u32 = 0x47_3032;
const CREAM: u32 = 0xFD_F5EB;
const SHADE: u32 = 0xF6_E3D4;
const PINK: u32 = 0xF9_ADA9;
const MATCHA: u32 = 0xA9_B47C;
const WARM: u32 = 0xFF_D98A;
const LINE: f32 = 25.0;
const THIN: f32 = 14.0;

const OUTLINE: &str = "M 690 355 C 850 355 955 490 980 610 C 990 670 997 700 997 745 \
C 997 800 965 850 930 870 C 870 900 780 913 670 913 C 560 913 450 895 400 860 \
C 360 830 346 800 346 765 C 346 735 356 705 370 687 C 352 655 355 640 358 620 \
C 362 585 385 550 408 530 C 440 440 550 355 690 355 Z";
const LIGHT: &str = "M 352 740 C 354 715 362 698 370 687 C 352 655 355 640 358 620 \
C 362 585 385 550 408 530 C 440 440 550 355 690 355 C 850 355 955 490 980 610 \
C 983 630 985 640 986 655 C 960 790 860 858 735 858 C 640 858 590 828 540 800 \
C 500 770 420 768 373 757 Z";
const BITTEN: &str = "M 575 583 C 530 578 497 600 495 632 C 493 665 540 690 578 690 \
C 610 690 632 660 630 628 C 615 630 609 618 610 607 C 598 611 589 606 588 595 \
C 578 597 573 592 575 583 Z";
const LEFT_ARM: &str = "M 388 690 C 420 668 462 675 466 715 C 468 745 445 758 427 763";
const RIGHT_ARM: &str = "M 642 756 C 620 725 575 710 553 745 C 535 780 550 815 583 826";
const CAT: &str = "M 603 540 C 600 560 614 567 627 566 C 638 565 644 558 641 552 \
C 652 568 664 573 673 572 C 688 570 693 562 692 557";
/// About the middle, so they can be put anywhere.
const HEART: &str = "M 0 32 C -46 0 -34 -36 -10 -32 C -4 -31 0 -26 0 -20 \
C 0 -26 4 -31 10 -32 C 34 -36 46 0 0 32 Z";
const SPARK: &str = "M 0 -30 C 4 -8 8 -4 30 0 C 8 4 4 8 0 30 C -4 8 -8 4 -30 0 \
C -8 -4 -4 -8 0 -30 Z";
const SNORE: &str = "M -22 -24 L 22 -24 L -22 24 L 22 24";
const QUESTION: &str = "M -22 -30 C -18 -62 28 -58 24 -26 C 22 -8 0 -8 0 14";
const SMILE_EYE: &str = "M -25 11 C -13 -17 13 -17 25 11";
const SHUT_EYE: &str = "M -25 -3 C -13 16 13 16 25 -3";

/// A flat change of place, size and angle. `then` reads in order.
#[derive(Clone, Copy)]
struct Move(Matrix3x2);

impl Move {
    fn none() -> Move {
        Move::scale(1.0, 1.0)
    }
    fn of(m11: f32, m12: f32, m21: f32, m22: f32, m31: f32, m32: f32) -> Move {
        Move(Matrix3x2 {
            M11: m11,
            M12: m12,
            M21: m21,
            M22: m22,
            M31: m31,
            M32: m32,
        })
    }
    fn by(x: f32, y: f32) -> Move {
        Move::of(1.0, 0.0, 0.0, 1.0, x, y)
    }
    fn scale(x: f32, y: f32) -> Move {
        Move::of(x, 0.0, 0.0, y, 0.0, 0.0)
    }
    fn turn(degrees: f32) -> Move {
        let (s, c) = degrees.to_radians().sin_cos();
        Move::of(c, s, -s, c, 0.0, 0.0)
    }
    fn then(self, next: Move) -> Move {
        let (a, b) = (self.0, next.0);
        Move::of(
            a.M11 * b.M11 + a.M12 * b.M21,
            a.M11 * b.M12 + a.M12 * b.M22,
            a.M21 * b.M11 + a.M22 * b.M21,
            a.M21 * b.M12 + a.M22 * b.M22,
            a.M31 * b.M11 + a.M32 * b.M21 + b.M31,
            a.M31 * b.M12 + a.M32 * b.M22 + b.M32,
        )
    }
    /// The same, done about a point instead of the corner.
    fn about(self, x: f32, y: f32) -> Move {
        Move::by(-x, -y).then(self).then(Move::by(x, y))
    }
}

fn point(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

fn colour(rgb: u32, a: f32) -> D2D1_COLOR_F {
    let part = |shift: u32| ((rgb >> shift) & 0xFF) as f32 / 255.0;
    D2D1_COLOR_F {
        r: part(16),
        g: part(8),
        b: part(0),
        a,
    }
}

/// Words by the mochi, laid out: a few, or a card with a title, how far along
/// it is, and buttons.
pub struct Bubble {
    title: Option<(IDWriteTextLayout, f32)>,
    note: Option<(IDWriteTextLayout, f32)>,
    steps: Option<(usize, usize)>,
    pub pills: Vec<Pill>,
    /// The box to write in, from the corner.
    pub field: Option<(f32, f32, f32, f32)>,
    letters: f32,
    pub width: f32,
    pub height: f32,
    scale: f32,
}

/// A button in the bubble, from its corner.
pub struct Pill {
    words: IDWriteTextLayout,
    /// The one most people want.
    main: bool,
    /// A switch, and whether it is on.
    on: Option<bool>,
    inset: f32,
    /// From its side to its words.
    lead: f32,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// How a bubble is at the moment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shown {
    /// 1 when it is fully open.
    pub size: f32,
    pub alpha: f32,
    /// The button under the pointer, the one with the keyboard, and whether
    /// the pointer is down.
    pub hot: Option<usize>,
    pub focus: Option<usize>,
    pub down: bool,
    /// Runs on and on, for what beats.
    pub beat: f32,
}

/// The space between the bubble's edge and its words.
const PAD: f32 = 18.0;
pub const TAIL: f32 = 12.0;
/// Around the bubble, for its shadow and for opening a little too far.
pub const EDGE: f32 = 20.0;
const ROUND: f32 = 20.0;
/// Large enough for an unsteady hand.
const PILL: f32 = 44.0;
const BEADS: f32 = 22.0;
/// More than this are shown as a bar.
const MOST_BEADS: usize = 12;

pub struct Artist {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    target: ID2D1DCRenderTarget,
    round: ID2D1StrokeStyle,
    shapes: Vec<(&'static str, ID2D1PathGeometry)>,
}

/// Reads the few path commands used above: M, L, C and Z, all absolute.
fn path(d2d: &ID2D1Factory, text: &str) -> Result<ID2D1PathGeometry> {
    let mut words = text.split_whitespace();
    unsafe {
        let shape = d2d.CreatePathGeometry()?;
        let sink = shape.Open()?;
        let mut open = false;
        while let Some(command) = words.next() {
            let mut at = || {
                let mut number = || words.next().and_then(|w| w.parse().ok()).unwrap_or(0.0);
                let x = number();
                point(x, number())
            };
            match command {
                "M" => {
                    sink.BeginFigure(at(), D2D1_FIGURE_BEGIN_FILLED);
                    open = true;
                }
                "L" => sink.AddLine(at()),
                "C" => sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: at(),
                    point2: at(),
                    point3: at(),
                }),
                _ => {
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    open = false;
                }
            }
        }
        if open {
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        sink.Close()?;
        Ok(shape)
    }
}

impl Artist {
    pub fn new() -> Result<Artist> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                // Software: for a picture this small the GPU costs more memory
                // and power than it saves.
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                dpiX: 96.0,
                dpiY: 96.0,
                ..Default::default()
            })?;
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let round = d2d.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    ..Default::default()
                },
                None,
            )?;
            let shapes = [
                OUTLINE, LIGHT, BITTEN, LEFT_ARM, RIGHT_ARM, CAT, HEART, SPARK, SNORE, QUESTION,
                SMILE_EYE, SHUT_EYE,
            ]
            .into_iter()
            .map(|text| Ok((text, path(&d2d, text)?)))
            .collect::<Result<Vec<_>>>()?;
            Ok(Artist {
                dwrite: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                d2d,
                target,
                round,
                shapes,
            })
        }
    }

    fn lay(
        &self,
        words: &str,
        size: f32,
        weight: DWRITE_FONT_WEIGHT,
        most: f32,
    ) -> Result<(IDWriteTextLayout, f32, f32)> {
        let wide: Vec<u16> = words.encode_utf16().collect();
        unsafe {
            let format = self.dwrite.CreateTextFormat(
                w!("Segoe UI Variable Display"),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!(""),
            )?;
            let layout = self.dwrite.CreateTextLayout(&wide, &format, most, 4000.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            Ok((layout, m.width, m.height))
        }
    }

    /// Lays out words. `scale` is the screen's, `text` the person's text size.
    pub fn bubble(&self, words: &str, scale: f32, text: f32) -> Result<Bubble> {
        let most = 300.0 * scale * text.sqrt();
        let (note, w, h) = self.lay(
            words,
            16.0 * scale * text,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            most,
        )?;
        Ok(Bubble {
            title: None,
            note: Some((note, 0.75 * PAD * scale)),
            steps: None,
            pills: Vec::new(),
            field: None,
            letters: 0.0,
            width: (w + 2.0 * PAD * scale).ceil(),
            height: (h + 1.5 * PAD * scale).ceil(),
            scale,
        })
    }

    /// Lays out a card.
    pub fn card(
        &self,
        cue: &Cue,
        scale: f32,
        text: f32,
        // How much larger the buttons are than usual.
        large: f32,
    ) -> Result<Bubble> {
        let (title, note, picks, steps) = (&cue.title, &cue.note, &cue.picks, cue.steps);
        let s = scale;
        let most = 330.0 * s * text.sqrt();
        let mut y = PAD * s;
        let mut wide = if steps.is_some() { 150.0 * s } else { 0.0 };
        if steps.is_some() {
            y += BEADS * s;
        }
        let (layout, w, h) = self.lay(title, 23.0 * s * text, DWRITE_FONT_WEIGHT_BOLD, most)?;
        wide = wide.max(w);
        let title = Some((layout, y));
        y += h;
        let note = if note.is_empty() {
            None
        } else {
            y += 5.0 * s;
            let (layout, w, h) =
                self.lay(note, 16.5 * s * text, DWRITE_FONT_WEIGHT_MEDIUM, most)?;
            wide = wide.max(w);
            let at = y;
            y += h;
            Some((layout, at))
        };
        let letters = 18.0 * s * text;
        let field = cue.field.is_some().then(|| {
            y += 12.0 * s;
            let tall = (PILL * s * large).max(letters * 1.9);
            let spot = (PAD * s, y, most, tall);
            y += tall;
            wide = most;
            spot
        });
        let mut pills: Vec<Pill> = Vec::new();
        if !picks.is_empty() {
            y += 14.0 * s;
            let mut x = 0.0;
            let tall = (PILL * s * large).max(30.0 * s * text);
            for (n, pick) in picks.iter().enumerate() {
                let on = cue.switches.as_ref().and_then(|o| o.get(n)).copied();
                let (words, w, h) =
                    self.lay(pick, 16.0 * s * text, DWRITE_FONT_WEIGHT_BOLD, most)?;
                // A switch has its tick before its words, and a line to itself.
                let room = if on.is_some() { tall * 0.72 } else { 0.0 };
                let across = if on.is_some() {
                    most
                } else {
                    w + 34.0 * s * large.sqrt() + room
                };
                if x > 0.0 && x + across > most * 1.2 {
                    x = 0.0;
                    y += tall + 8.0 * s;
                }
                pills.push(Pill {
                    words,
                    main: on.is_none()
                        && pick != super::brain::SKIP
                        && pills.iter().all(|p| p.on.is_some()),
                    on,
                    lead: 17.0 * s * large.sqrt() + room,
                    inset: (tall - h) / 2.0,
                    x: PAD * s + x,
                    y,
                    w: across,
                    h: tall,
                });
                x += across + 8.0 * s;
                wide = wide.max(x - 8.0 * s);
            }
            y += tall;
        }
        Ok(Bubble {
            title,
            note,
            steps,
            pills,
            field,
            letters,
            width: (wide + 2.0 * PAD * s).ceil(),
            height: (y + PAD * s).ceil(),
            scale,
        })
    }

    /// Paints into a cleared bitmap of `size`. `base` is where the mochi sits in
    /// it, `k` how many pixels one unit of the artwork is. A bubble comes with
    /// its corner, and points at the mochi.
    pub fn paint(
        &self,
        dc: HDC,
        size: (i32, i32),
        pose: &Pose,
        base: (f32, f32),
        k: f32,
        bubble: Option<(&Bubble, f32, f32, Shown)>,
    ) -> Result<()> {
        unsafe {
            let rect = RECT {
                left: 0,
                top: 0,
                right: size.0,
                bottom: size.1,
            };
            self.target.BindDC(dc, &rect)?;
            self.target.BeginDraw();
            self.target.Clear(Some(&D2D1_COLOR_F::default()));
            let place = Move::by(-BASE.0, -BASE.1)
                .then(Move::scale(k, k))
                .then(Move::by(base.0, base.1));
            let drawn = self.mochi(pose, place).and_then(|()| match bubble {
                Some((bubble, x, y, shown)) => self.say(bubble, (x, y), base.0, shown),
                None => Ok(()),
            });
            self.target.SetTransform(&Move::none().0);
            self.target.EndDraw(None, None)?;
            drawn
        }
    }

    fn shape(&self, text: &'static str) -> &ID2D1PathGeometry {
        let found = self.shapes.iter().find(|(name, _)| *name == text);
        &found.expect("every shape is made at the start").1
    }

    fn at(&self, place: Move) {
        unsafe { self.target.SetTransform(&place.0) }
    }

    fn brush(&self, rgb: u32, alpha: f32) -> Result<ID2D1SolidColorBrush> {
        unsafe { self.target.CreateSolidColorBrush(&colour(rgb, alpha), None) }
    }

    fn fill(&self, text: &'static str, rgb: u32, alpha: f32) -> Result<()> {
        let brush = self.brush(rgb, alpha)?;
        unsafe { self.target.FillGeometry(self.shape(text), &brush, None) };
        Ok(())
    }

    fn stroke(&self, text: &'static str, rgb: u32, alpha: f32, width: f32) -> Result<()> {
        let brush = self.brush(rgb, alpha)?;
        let shape = self.shape(text);
        unsafe { self.target.DrawGeometry(shape, &brush, width, &self.round) };
        Ok(())
    }

    fn line(&self, from: (f32, f32), to: (f32, f32), rgb: u32, a: f32, width: f32) -> Result<()> {
        let brush = self.brush(rgb, a)?;
        let (from, to) = (point(from.0, from.1), point(to.0, to.1));
        unsafe { self.target.DrawLine(from, to, &brush, width, &self.round) };
        Ok(())
    }

    /// An oval about a point, turned by `degrees`, with an outline if wanted.
    fn oval(
        &self,
        place: Move,
        (x, y): (f32, f32),
        (rx, ry): (f32, f32),
        degrees: f32,
        (rgb, alpha): (u32, f32),
        outlined: bool,
    ) -> Result<()> {
        self.at(Move::turn(degrees).then(Move::by(x, y)).then(place));
        let oval = D2D1_ELLIPSE {
            point: point(0.0, 0.0),
            radiusX: rx,
            radiusY: ry,
        };
        unsafe {
            self.target.FillEllipse(&oval, &self.brush(rgb, alpha)?);
            if outlined {
                let ink = self.brush(INK, alpha)?;
                self.target.DrawEllipse(&oval, &ink, THIN, &self.round);
            }
        }
        self.at(place);
        Ok(())
    }

    fn mochi(&self, p: &Pose, place: Move) -> Result<()> {
        // The shadow stays on the ground, and shrinks as the mochi leaves it.
        let near = (1.0 - p.lift / 220.0) * (1.0 - 0.45 * p.air);
        let wide = 343.0 * near * (1.0 + p.squash * 0.6);
        self.oval(
            place,
            (657.0, 893.0),
            (wide, 60.0 * near),
            0.0,
            (0x5A_3A3A, 0.22 * (1.0 - 0.8 * p.air)),
            false,
        )?;

        let body = Move::scale(1.0 + p.squash, 1.0 - p.squash)
            .then(Move::turn(p.lean))
            .about(BASE.0, BASE.1)
            .then(Move::by(0.0, -p.lift))
            .then(place);
        self.at(body);
        if p.marks > 0.01 {
            self.line((300.0, 388.0), (343.0, 427.0), PINK, p.marks, 35.0)?;
            self.line((384.0, 334.0), (401.0, 385.0), PINK, p.marks, 33.0)?;
        }
        self.fill(OUTLINE, SHADE, 1.0)?;
        self.fill(LIGHT, CREAM, 1.0)?;
        self.stroke(OUTLINE, INK, 1.0, LINE)?;
        self.oval(
            body,
            (577.0, 434.0),
            (47.0, 25.0),
            -28.0,
            (0xFF_FFFF, 1.0),
            false,
        )?;
        self.face(p, Move::by(p.look.0 * 9.0, p.look.1 * 7.0).then(body))?;
        self.dango(p, body)?;
        for bit in &p.floating {
            self.floating(bit, place)?;
        }
        Ok(())
    }

    fn face(&self, p: &Pose, face: Move) -> Result<()> {
        let full = 1.0 + p.cheeks * 0.22;
        for (at, size, turned) in [
            ((462.0, 540.0), (37.0, 20.0), -28.0),
            ((793.0, 615.0), (28.0, 18.0), -58.0),
            ((829.0, 627.0), (24.0, 15.0), -58.0),
        ] {
            let size = (size.0 * full, size.1 * full);
            self.oval(face, at, size, turned, (PINK, 1.0), false)?;
        }
        // The eyes go a little further than the face when it looks somewhere.
        let eyes = Move::by(p.look.0 * 6.0, p.look.1 * 6.0).then(face);
        for (at, size, turned) in [
            ((544.0, 531.0), (24.0, 32.0), 25.0),
            ((750.0, 573.0), (23.0, 34.0), 4.0),
        ] {
            let round = |wide: f32, tall: f32| {
                let size = (size.0 * wide, (size.1 * tall).max(4.0));
                self.oval(eyes, at, size, turned, (INK, 1.0), false)
            };
            let bent = |shape| {
                let tilt = Move::turn(turned * 0.4).then(Move::by(at.0, at.1));
                self.at(tilt.then(eyes));
                self.stroke(shape, INK, 1.0, 15.0)
            };
            match p.eyes {
                Eyes::Open(open) => round(1.0, open)?,
                Eyes::Wide => {
                    round(1.15, 1.12)?;
                    let glint = (at.0 + 6.0, at.1 - 12.0);
                    self.oval(eyes, glint, (8.0, 9.0), 0.0, (0xFF_FFFF, 1.0), false)?;
                }
                Eyes::Happy => bent(SMILE_EYE)?,
                Eyes::Closed => bent(SHUT_EYE)?,
            }
        }
        match p.mouth {
            Mouth::Cat => {
                self.at(face);
                self.stroke(CAT, INK, 1.0, 16.0)
            }
            Mouth::Chewing(side) => {
                let squeeze = Move::scale(0.78 - 0.08 * side.abs(), 0.9 + 0.2 * side)
                    .about(647.0, 556.0)
                    .then(Move::by(side * 5.0, 0.0));
                self.at(squeeze.then(face));
                self.stroke(CAT, INK, 1.0, 17.0)
            }
            Mouth::Open(open) => {
                let size = (20.0 + 8.0 * open, 8.0 + 24.0 * open);
                self.oval(face, (647.0, 562.0), size, 12.0, (INK, 1.0), false)?;
                let tongue = (size.0 * 0.6, size.1 * 0.4);
                self.oval(
                    face,
                    (645.0, 566.0 + size.1 * 0.4),
                    tongue,
                    12.0,
                    (PINK, 1.0),
                    false,
                )
            }
        }
    }

    fn dango(&self, p: &Pose, body: Move) -> Result<()> {
        let up = p.dango;
        let held = Move::turn(up * 7.0)
            .about(483.0, 784.0)
            .then(Move::by(up * 38.0, up * -26.0))
            .then(body);
        self.at(held);
        self.fill(BITTEN, PINK, 1.0)?;
        self.stroke(BITTEN, INK, 1.0, THIN)?;
        self.oval(
            held,
            (583.0, 614.0),
            (12.0, 6.0),
            20.0,
            (0xFF_FFFF, 0.45),
            false,
        )?;
        self.oval(
            held,
            (522.0, 705.0),
            (56.0, 50.0),
            10.0,
            (0xFD_F0DC, 1.0),
            true,
        )?;
        self.oval(
            held,
            (483.0, 784.0),
            (60.0, 51.0),
            14.0,
            (0xA9_B47C, 1.0),
            true,
        )?;
        self.oval(
            held,
            (508.0, 756.0),
            (12.0, 7.0),
            20.0,
            (0xFF_FFFF, 0.45),
            false,
        )?;
        self.line((467.0, 829.0), (433.0, 893.0), INK, 1.0, 41.0)?;
        self.line((466.0, 831.0), (434.0, 890.0), 0xD3_A06A, 1.0, 15.0)?;
        // The hands go some of the way, being joined to the body.
        self.at(Move::by(up * 24.0, up * -18.0).then(body));
        for arm in [LEFT_ARM, RIGHT_ARM] {
            self.fill(arm, CREAM, 1.0)?;
            self.stroke(arm, INK, 1.0, THIN)?;
        }
        Ok(())
    }

    fn floating(&self, f: &Floating, place: Move) -> Result<()> {
        let here = Move::scale(f.size, f.size)
            .then(Move::by(f.x, f.y))
            .then(place);
        self.at(here);
        // Ink around pink: to be seen on any wallpaper.
        let outlined = |shape| {
            self.stroke(shape, INK, f.alpha, 26.0)?;
            self.stroke(shape, PINK, f.alpha, 13.0)
        };
        let dot = |x: f32, y: f32, r: f32| {
            self.oval(here, (x, y), (r + 6.0, r + 6.0), 0.0, (INK, f.alpha), false)?;
            self.oval(here, (x, y), (r, r), 0.0, (PINK, f.alpha), false)
        };
        match f.bit {
            Bit::Heart => {
                self.stroke(HEART, INK, f.alpha, 13.0)?;
                self.fill(HEART, PINK, f.alpha)
            }
            Bit::Spark(n) => {
                let colour = [PINK, WARM, MATCHA][n as usize % 3];
                self.stroke(SPARK, INK, f.alpha, 12.0)?;
                self.fill(SPARK, colour, f.alpha)
            }
            Bit::Snore => outlined(SNORE),
            Bit::Dot => dot(0.0, 0.0, 15.0),
            Bit::Note => {
                self.line((14.0, 20.0), (14.0, -40.0), INK, f.alpha, 22.0)?;
                self.line((14.0, -40.0), (36.0, -28.0), INK, f.alpha, 22.0)?;
                dot(0.0, 22.0, 14.0)?;
                self.line((14.0, 20.0), (14.0, -40.0), PINK, f.alpha, 10.0)?;
                self.line((14.0, -40.0), (36.0, -28.0), PINK, f.alpha, 10.0)
            }
            Bit::Bang => {
                self.line((0.0, -45.0), (0.0, 5.0), INK, f.alpha, 32.0)?;
                self.line((0.0, -45.0), (0.0, 5.0), PINK, f.alpha, 19.0)?;
                dot(0.0, 42.0, 10.0)
            }
            Bit::Question => {
                outlined(QUESTION)?;
                dot(0.0, 46.0, 9.0)
            }
        }
    }

    fn card_shape(x: f32, y: f32, w: f32, h: f32, r: f32) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            radiusX: r,
            radiusY: r,
        }
    }

    fn say(&self, b: &Bubble, (x, y): (f32, f32), towards: f32, now: Shown) -> Result<()> {
        let s = b.scale;
        let tip = towards.clamp(x + 34.0 * s, x + b.width - 34.0 * s);
        let end = y + b.height + (TAIL - 2.0) * s;
        // It opens out of the mochi's mouth, so to speak.
        let place = Move::scale(now.size, now.size).about(tip, end);
        self.at(place);
        let ink = self.brush(INK, now.alpha)?;
        let cream = self.brush(0xFF_FBF5, now.alpha)?;
        unsafe {
            for n in 0..7 {
                let out = (7 - n) as f32 * 2.2 * s;
                let shade = self.brush(0x5A_3A3A, 0.022 * now.alpha)?;
                let card = Self::card_shape(
                    x - out * 0.7,
                    y - out * 0.3 + 3.0 * s,
                    b.width + out * 1.4,
                    b.height + out * 1.1,
                    ROUND * s + out,
                );
                self.target.FillRoundedRectangle(&card, &shade);
            }
            let card = Self::card_shape(
                x + s,
                y + s,
                b.width - 2.0 * s,
                b.height - 2.0 * s,
                ROUND * s,
            );
            self.target.FillRoundedRectangle(&card, &cream);
            self.target.DrawRoundedRectangle(&card, &ink, 2.2 * s, None);
            // From inside the card, to cover its edge where the two meet.
            let rim = y + b.height - s;
            let foot = rim - 1.8 * s;
            let half = 10.0 * s;
            let tail = path(
                &self.d2d,
                &format!(
                    "M {} {foot} L {} {rim} C {} {} {} {end} {tip} {end} \
                     C {} {end} {} {} {} {rim} L {} {foot}",
                    tip - half,
                    tip - half,
                    tip - half * 0.5,
                    rim + 2.0 * s,
                    tip - 3.0 * s,
                    tip + 3.0 * s,
                    tip + half * 0.5,
                    rim + 2.0 * s,
                    tip + half,
                    tip + half,
                ),
            )?;
            self.target.FillGeometry(&tail, &cream, None);
            let edge = path(
                &self.d2d,
                &format!(
                    "M {} {rim} C {} {} {} {end} {tip} {end} C {} {end} {} {} {} {rim}",
                    tip - half,
                    tip - half * 0.5,
                    rim + 2.0 * s,
                    tip - 3.0 * s,
                    tip + 3.0 * s,
                    tip + half * 0.5,
                    rim + 2.0 * s,
                    tip + half,
                ),
            )?;
            self.target.DrawGeometry(&edge, &ink, 2.2 * s, &self.round);
            for (layout, at) in b.title.iter().chain(&b.note) {
                self.target.DrawTextLayout(
                    point(x + PAD * s, y + at),
                    layout,
                    &ink,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
        }
        if let Some(steps) = b.steps {
            self.beads(b, (x + PAD * s, y + (PAD + 5.0) * s), steps, place, now)?;
        }
        if let Some(field) = b.field {
            self.field(b, field, (x, y), now)?;
        }
        for (n, pill) in b.pills.iter().enumerate() {
            self.pill(pill, n, (x, y), s, place, now)?;
        }
        self.at(Move::none());
        Ok(())
    }

    /// How far along it is: dango on a stick, one for each step.
    fn beads(
        &self,
        b: &Bubble,
        (x, y): (f32, f32),
        (done, all): (usize, usize),
        place: Move,
        now: Shown,
    ) -> Result<()> {
        let s = b.scale;
        let most = b.width - 2.0 * PAD * s;
        let stick = 0xD3_A06A;
        if all == 0 || all > MOST_BEADS {
            let part = done as f32 / all.max(1) as f32;
            let end = x + most;
            self.line(
                (x + 5.0 * s, y),
                (end - 5.0 * s, y),
                INK,
                now.alpha,
                12.0 * s,
            )?;
            self.line(
                (x + 5.0 * s, y),
                (end - 5.0 * s, y),
                SHADE,
                now.alpha,
                8.0 * s,
            )?;
            if done > 0 {
                let to = x + 5.0 * s + (most - 10.0 * s) * part;
                self.line((x + 5.0 * s, y), (to, y), MATCHA, now.alpha, 8.0 * s)?;
            }
            return Ok(());
        }
        let step = (most / all as f32).min(19.0 * s);
        let last = x + step * all as f32;
        self.line((x, y), (last + 4.0 * s, y), stick, now.alpha, 2.5 * s)?;
        for n in 0..all {
            let current = n == done;
            let r = if current {
                (6.6 + 0.9 * (now.beat * 4.4).sin()) * s
            } else {
                5.6 * s
            };
            let colour = match n {
                n if n < done => MATCHA,
                _ if current => PINK,
                _ => 0xFF_FFFF,
            };
            let at = (x + step * (n as f32 + 0.5), y);
            let (big, small) = (r + 1.6 * s, r);
            self.oval(place, at, (big, big), 0.0, (INK, now.alpha), false)?;
            self.oval(place, at, (small, small), 0.0, (colour, now.alpha), false)?;
        }
        Ok(())
    }

    fn pill(
        &self,
        pill: &Pill,
        n: usize,
        (x, y): (f32, f32),
        s: f32,
        place: Move,
        now: Shown,
    ) -> Result<()> {
        let (x, y) = (x + pill.x, y + pill.y);
        let (hot, focus) = (now.hot == Some(n), now.focus == Some(n));
        let down = hot && now.down;
        let middle = (x + pill.w / 2.0, y + pill.h / 2.0);
        let size = if down {
            0.95
        } else if hot {
            1.03
        } else {
            1.0
        };
        self.at(Move::scale(size, size)
            .about(middle.0, middle.1)
            .then(place));
        let round = pill.h / 2.0;
        let ink = self.brush(INK, now.alpha)?;
        let colour = match (pill.main, hot) {
            (true, false) => PINK,
            (true, true) => 0xFF_9C97,
            (false, false) => 0xFF_FFFF,
            (false, true) => SHADE,
        };
        unsafe {
            let under = Self::card_shape(x, y + 2.5 * s, pill.w, pill.h, round);
            if !down {
                self.target.FillRoundedRectangle(&under, &ink);
            }
            let top = Self::card_shape(x, y, pill.w, pill.h, round);
            self.target
                .FillRoundedRectangle(&top, &self.brush(colour, now.alpha)?);
            self.target.DrawRoundedRectangle(&top, &ink, 2.0 * s, None);
            if let Some(on) = pill.on {
                let r = pill.h * 0.27;
                let at = point(x + pill.h * 0.58, middle.1);
                let round = D2D1_ELLIPSE {
                    point: at,
                    radiusX: r,
                    radiusY: r,
                };
                if on {
                    self.target
                        .FillEllipse(&round, &self.brush(MATCHA, now.alpha)?);
                    let tick = |from: (f32, f32), to: (f32, f32)| {
                        self.target.DrawLine(
                            point(at.X + from.0 * r, at.Y + from.1 * r),
                            point(at.X + to.0 * r, at.Y + to.1 * r),
                            &ink,
                            2.8 * s,
                            &self.round,
                        );
                    };
                    tick((-0.45, 0.05), (-0.1, 0.42));
                    tick((-0.1, 0.42), (0.5, -0.38));
                }
                self.target.DrawEllipse(&round, &ink, 2.0 * s, None);
            }
            if focus {
                let out = 4.5 * s;
                let ring = Self::card_shape(
                    x - out,
                    y - out,
                    pill.w + 2.0 * out,
                    pill.h + 2.0 * out + 2.0 * s,
                    round + out,
                );
                self.target.DrawRoundedRectangle(&ring, &ink, 3.0 * s, None);
            }
            self.target.DrawTextLayout(
                point(x + pill.lead, y + pill.inset),
                &pill.words,
                &ink,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        self.at(place);
        Ok(())
    }

    /// What is being written, with the real box unseen over it.
    fn field(
        &self,
        b: &Bubble,
        (left, top, w, h): (f32, f32, f32, f32),
        (x, y): (f32, f32),
        now: Shown,
    ) -> Result<()> {
        let s = b.scale;
        let (x, y) = (x + left, y + top);
        let ink = self.brush(INK, now.alpha)?;
        let (words, from, to) = super::choices::written().unwrap_or_default();
        let (layout, _, high) = self.lay(&words, b.letters, DWRITE_FONT_WEIGHT_MEDIUM, 1.0e5)?;
        let along = |at: u32| unsafe {
            let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
            layout
                .HitTestTextPosition(at, false, &mut x, &mut y, &mut m)
                .map(|()| x)
        };
        unsafe {
            let card = Self::card_shape(x, y, w, h, 12.0 * s);
            self.target
                .FillRoundedRectangle(&card, &self.brush(0xFF_FFFF, now.alpha)?);
            self.target.DrawRoundedRectangle(&card, &ink, 2.4 * s, None);
            let (start, end) = (along(from)?, along(to)?);
            // The end of long words is what is being written.
            let room = w - 28.0 * s;
            let left = x + 14.0 * s - (end - room).max(0.0);
            let line = y + (h - high) / 2.0;
            let inside = D2D_RECT_F {
                left: x + 8.0 * s,
                top: y,
                right: x + w - 8.0 * s,
                bottom: y + h,
            };
            self.target
                .PushAxisAlignedClip(&inside, D2D1_ANTIALIAS_MODE_ALIASED);
            if from != to {
                let mark = D2D_RECT_F {
                    left: left + start,
                    top: line,
                    right: left + end,
                    bottom: line + high,
                };
                self.target
                    .FillRectangle(&mark, &self.brush(PINK, now.alpha)?);
            }
            self.target.DrawTextLayout(
                point(left, line),
                &layout,
                &ink,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
            if (now.beat * 1.9) as u32 % 2 == 0 {
                self.target.DrawLine(
                    point(left + end, line),
                    point(left + end, line + high),
                    &ink,
                    2.2 * s,
                    None,
                );
            }
            self.target.PopAxisAlignedClip();
        }
        Ok(())
    }

    /// A soft ring around something on a page. `at` is in the bitmap.
    pub fn glow(
        &self,
        dc: HDC,
        size: (i32, i32),
        (x, y, w, h): (f32, f32, f32, f32),
        s: f32,
        beat: f32,
        alpha: f32,
    ) -> Result<()> {
        unsafe {
            let all = RECT {
                left: 0,
                top: 0,
                right: size.0,
                bottom: size.1,
            };
            self.target.BindDC(dc, &all)?;
            self.target.BeginDraw();
            self.target.Clear(Some(&D2D1_COLOR_F::default()));
            self.at(Move::none());
            let swell = 0.5 + 0.5 * (beat * 3.2).sin();
            let ring = |out: f32, colour: u32, a: f32, width: f32| -> Result<()> {
                let shape = Self::card_shape(
                    x - out,
                    y - out,
                    w + 2.0 * out,
                    h + 2.0 * out,
                    8.0 * s + out * 0.6,
                );
                let brush = self.brush(colour, a * alpha)?;
                self.target
                    .DrawRoundedRectangle(&shape, &brush, width, None);
                Ok(())
            };
            let drawn = (0..5)
                .try_for_each(|n| {
                    let out = (4.0 + n as f32 * (2.4 + 1.3 * swell)) * s;
                    ring(out, 0xFF_9C97, 0.26 - 0.045 * n as f32, 5.0 * s)
                })
                // Dark on both sides of the pink: seen on any page.
                .and_then(|()| ring(3.2 * s, INK, 0.95, 5.4 * s))
                .and_then(|()| ring(3.2 * s, 0xFF_9C97, 1.0, 3.0 * s));
            self.target.EndDraw(None, None)?;
            drawn
        }
    }
}
