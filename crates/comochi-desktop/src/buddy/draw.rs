//! Draws the mochi with Direct2D, as shapes rather than pictures, so it is sharp
//! at any size and every part can move. The numbers are places in
//! `assets/comochi.png`.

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

/// Words by the mochi, laid out.
pub struct Bubble {
    layout: IDWriteTextLayout,
    pub width: f32,
    pub height: f32,
    scale: f32,
}

/// The space between the bubble's edge and its words.
const PAD: f32 = 12.0;
pub const TAIL: f32 = 10.0;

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
                OUTLINE, LIGHT, BITTEN, LEFT_ARM, RIGHT_ARM, CAT, HEART, SNORE, QUESTION,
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

    /// Lays out words. `scale` is the screen's, `text` the person's text size.
    pub fn bubble(&self, words: &str, scale: f32, text: f32) -> Result<Bubble> {
        let wide: Vec<u16> = words.encode_utf16().collect();
        unsafe {
            let format = self.dwrite.CreateTextFormat(
                w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                15.0 * scale * text,
                w!(""),
            )?;
            let most = 280.0 * scale * text.sqrt();
            let layout = self
                .dwrite
                .CreateTextLayout(&wide, &format, most, 2000.0 * scale)?;
            let mut size = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut size)?;
            Ok(Bubble {
                layout,
                width: (size.width + 2.0 * PAD * scale).ceil(),
                height: (size.height + 1.4 * PAD * scale).ceil(),
                scale,
            })
        }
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
        bubble: Option<(&Bubble, f32, f32)>,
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
                Some((bubble, x, y)) => self.say(bubble, x, y, base.0),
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
        let near = 1.0 - p.lift / 220.0;
        let wide = 343.0 * near * (1.0 + p.squash * 0.6);
        self.oval(
            place,
            (657.0, 893.0),
            (wide, 60.0 * near),
            0.0,
            (0x5A_3A3A, 0.22),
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

    fn say(&self, b: &Bubble, x: f32, y: f32, towards: f32) -> Result<()> {
        let s = b.scale;
        self.at(Move::none());
        let edge = s;
        let card = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x + edge,
                top: y + edge,
                right: x + b.width - edge,
                bottom: y + b.height - edge,
            },
            radiusX: 12.0 * s,
            radiusY: 12.0 * s,
        };
        let tip = towards.clamp(x + 24.0 * s, x + b.width - 24.0 * s);
        // From inside the card, to cover its edge where the two meet.
        let foot = y + b.height - 2.6 * edge;
        let rim = y + b.height - edge;
        let tail = path(
            &self.d2d,
            &format!(
                "M {} {foot} L {} {rim} L {tip} {} L {} {rim} L {} {foot}",
                tip - 7.0 * s,
                tip - 7.0 * s,
                y + b.height + (TAIL - 2.0) * s,
                tip + 7.0 * s,
                tip + 7.0 * s,
            ),
        )?;
        let (ink, cream) = (self.brush(INK, 1.0)?, self.brush(CREAM, 1.0)?);
        unsafe {
            self.target.FillRoundedRectangle(&card, &cream);
            self.target.DrawRoundedRectangle(&card, &ink, 2.0 * s, None);
            self.target.FillGeometry(&tail, &cream, None);
            let point_at = point(tip, y + b.height + (TAIL - 2.0) * s);
            for side in [-7.0, 7.0] {
                let start = point(tip + side * s, rim);
                self.target
                    .DrawLine(start, point_at, &ink, 2.0 * s, &self.round);
            }
            self.target.DrawTextLayout(
                point(x + PAD * s, y + 0.7 * PAD * s),
                &b.layout,
                &ink,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        Ok(())
    }
}
