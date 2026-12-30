//! Lays out and paints overlays with Direct2D and DirectWrite into a bitmap
//! with an alpha channel, ready for a layered window.
//!
//! Everything is in physical screen pixels. Sizes scale with the monitor's DPI
//! and the person's size setting. Meaning never rests on colour alone: every
//! mark has a shape, and captions say what to do.

use comochi_core::access::point::{Grid, GRID_KEYS};
use comochi_core::present::Shape;
use comochi_core::Rect;
use windows::core::{w, Result};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
    D2D1_FILL_MODE_ALTERNATE, D2D1_PIXEL_FORMAT, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DCRenderTarget, ID2D1Factory, ID2D1RenderTarget, ID2D1StrokeStyle,
    D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_LINE_JOIN_ROUND,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextLayout, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, GetSysColor, MonitorFromRect, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
    COLOR_WINDOW, COLOR_WINDOWTEXT, HDC, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};
use windows_numerics::Vector2 as D2D_POINT_2F;

/// Colours of the marks, chosen to read on light and dark screens.
#[derive(Clone, Copy)]
struct Palette {
    mark: D2D1_COLOR_F,
    halo: D2D1_COLOR_F,
    card: D2D1_COLOR_F,
    text: D2D1_COLOR_F,
    accent: D2D1_COLOR_F,
    dim: D2D1_COLOR_F,
}

fn rgb(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a,
    }
}

fn system(index: windows::Win32::Graphics::Gdi::SYS_COLOR_INDEX, a: f32) -> D2D1_COLOR_F {
    let c = unsafe { GetSysColor(index) };
    rgb(c as u8, (c >> 8) as u8, (c >> 16) as u8, a)
}

/// The person's high-contrast colours when they use them.
fn palette() -> Palette {
    let mut contrast = HIGHCONTRASTW {
        cbSize: std::mem::size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            Some(std::ptr::from_mut(&mut contrast).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    if read.is_ok() && contrast.dwFlags.contains(HCF_HIGHCONTRASTON) {
        return Palette {
            mark: system(COLOR_HIGHLIGHT, 1.0),
            halo: system(COLOR_HIGHLIGHTTEXT, 1.0),
            card: system(COLOR_WINDOW, 1.0),
            text: system(COLOR_WINDOWTEXT, 1.0),
            accent: system(COLOR_HIGHLIGHT, 1.0),
            dim: system(COLOR_WINDOW, 0.7),
        };
    }
    Palette {
        mark: rgb(255, 176, 0, 1.0),
        halo: rgb(20, 16, 24, 0.85),
        card: rgb(24, 20, 30, 0.94),
        text: rgb(255, 255, 255, 1.0),
        accent: rgb(255, 196, 64, 1.0),
        dim: rgb(0, 0, 0, 0.55),
    }
}

/// The monitor holding a rectangle: its working area and pixels per DIP.
pub fn monitor_of(rect: Rect) -> (Rect, f32) {
    let r = RECT {
        left: rect.x,
        top: rect.y,
        right: rect.x + rect.w.max(1),
        bottom: rect.y + rect.h.max(1),
    };
    unsafe {
        let monitor = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut dx, mut dy) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let w = info.rcWork;
        (
            Rect {
                x: w.left,
                y: w.top,
                w: w.right - w.left,
                h: w.bottom - w.top,
            },
            dx.max(96) as f32 / 96.0,
        )
    }
}

pub fn monitor_bounds(rect: Rect) -> Rect {
    let r = RECT {
        left: rect.x,
        top: rect.y,
        right: rect.x + rect.w.max(1),
        bottom: rect.y + rect.h.max(1),
    };
    unsafe {
        let monitor = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let m = info.rcMonitor;
        Rect {
            x: m.left,
            y: m.top,
            w: m.right - m.left,
            h: m.bottom - m.top,
        }
    }
}

/// What to paint, after layout, in screen pixels.
enum Paint {
    Outline {
        rect: Rect,
        scale: f32,
    },
    Arrow {
        tip: (f32, f32),
        tail: (f32, f32),
        scale: f32,
    },
    Dim {
        monitor: Rect,
        holes: Vec<Rect>,
        scale: f32,
    },
    Card {
        at: (f32, f32),
        size: (f32, f32),
        layout: IDWriteTextLayout,
        header: IDWriteTextLayout,
        scale: f32,
    },
    Tag {
        at: (f32, f32),
        size: (f32, f32),
        layout: IDWriteTextLayout,
        scale: f32,
    },
    Grid {
        area: Rect,
        keys: Vec<((f32, f32), IDWriteTextLayout)>,
        scale: f32,
    },
    Rest {
        at: (f32, f32),
        progress: f32,
        scale: f32,
    },
}

impl Paint {
    fn bounds(&self) -> Rect {
        let around = |x0: f32, y0: f32, x1: f32, y1: f32, pad: f32| Rect {
            x: (x0.min(x1) - pad).floor() as i32,
            y: (y0.min(y1) - pad).floor() as i32,
            w: ((x0 - x1).abs() + pad * 2.0).ceil() as i32,
            h: ((y0 - y1).abs() + pad * 2.0).ceil() as i32,
        };
        match self {
            Paint::Outline { rect, scale } => {
                let pad = 20.0 * scale;
                around(
                    rect.x as f32,
                    rect.y as f32,
                    (rect.x + rect.w) as f32,
                    (rect.y + rect.h) as f32,
                    pad,
                )
            }
            Paint::Arrow { tip, tail, scale } => around(tip.0, tip.1, tail.0, tail.1, 30.0 * scale),
            Paint::Dim { monitor, .. } => *monitor,
            Paint::Grid { area, scale, .. } => around(
                area.x as f32,
                area.y as f32,
                (area.x + area.w) as f32,
                (area.y + area.h) as f32,
                4.0 * scale,
            ),
            Paint::Rest { at, scale, .. } => around(at.0, at.1, at.0, at.1, (REST + 6.0) * scale),
            Paint::Tag {
                at, size, scale, ..
            }
            | Paint::Card {
                at, size, scale, ..
            } => around(at.0, at.1, at.0 + size.0, at.1 + size.1, 8.0 * scale),
        }
    }
}

/// Where to start something so that it stays on screen; at the edge if it is too
/// large for that.
fn within(at: f32, size: f32, start: i32, room: i32) -> f32 {
    let last = (start + room) as f32 - size - 4.0;
    at.min(last).max(start as f32 + 4.0)
}

/// How big the resting mark is.
const REST: f32 = 22.0;

/// An arrow's target, where its tail is, and the way it points from there.
type Tail = (Rect, (f32, f32), (f32, f32));

pub struct Painter {
    d2d: ID2D1Factory,
    dwrite: IDWriteFactory,
    target: ID2D1DCRenderTarget,
    round: ID2D1StrokeStyle,
}

fn union(a: Rect, b: Rect) -> Rect {
    if a.is_empty() {
        return b;
    }
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    Rect {
        x,
        y,
        w: (a.x + a.w).max(b.x + b.w) - x,
        h: (a.y + a.h).max(b.y + b.h) - y,
    }
}

/// Joins overlapping holes, so cutting them out never fills one back in.
fn merge(mut holes: Vec<Rect>) -> Vec<Rect> {
    let overlap = |a: &Rect, b: &Rect| {
        a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
    };
    let mut joined = true;
    while joined {
        joined = false;
        'outer: for i in 0..holes.len() {
            for j in i + 1..holes.len() {
                if overlap(&holes[i], &holes[j]) {
                    let b = holes.remove(j);
                    holes[i] = union(holes[i], b);
                    joined = true;
                    break 'outer;
                }
            }
        }
    }
    holes
}

fn inflate(r: Rect, by: i32) -> Rect {
    Rect {
        x: r.x - by,
        y: r.y - by,
        w: r.w + by * 2,
        h: r.h + by * 2,
    }
}

impl Painter {
    pub fn new() -> Result<Painter> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let target = d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                // Pixels, not DIPs: sizes are scaled by hand per monitor.
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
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
            Ok(Painter {
                d2d,
                dwrite,
                target,
                round,
            })
        }
    }

    /// Text for a card, wider and then smaller until it fits in `room`: large
    /// text is a help only while all of it can be seen.
    fn fitted(
        &self,
        text: &str,
        size: f32,
        width: f32,
        room: (f32, f32),
    ) -> Result<IDWriteTextLayout> {
        let mut layout = self.text(text, size, false, width)?;
        for (size, width) in [(size, room.0.min(width * 1.6))]
            .into_iter()
            .chain((1..20).map(|i| (size * 0.9f32.powi(i), room.0.min(width * 1.6))))
        {
            if Self::size_of(&layout).1 <= room.1 {
                break;
            }
            layout = self.text(text, size, false, width)?;
        }
        Ok(layout)
    }

    fn text(&self, text: &str, size: f32, bold: bool, width: f32) -> Result<IDWriteTextLayout> {
        unsafe {
            let format = self.dwrite.CreateTextFormat(
                w!("Segoe UI"),
                None,
                if bold {
                    DWRITE_FONT_WEIGHT_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                },
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!(""),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            let wide: Vec<u16> = text.encode_utf16().collect();
            self.dwrite
                .CreateTextLayout(&wide, &format, width, 10_000.0)
        }
    }

    fn size_of(layout: &IDWriteTextLayout) -> (f32, f32) {
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe {
            let _ = layout.GetMetrics(&mut metrics);
        }
        (metrics.widthIncludingTrailingWhitespace, metrics.height)
    }

    /// Turns shapes into things to paint, placing arrows where there is room
    /// and captions next to what they describe.
    fn layout(&self, shapes: &[Shape], text_scale: f32) -> Vec<Paint> {
        let mut paints = Vec::new();
        // Where each arrow starts, for its caption.
        let mut tails: Vec<Tail> = Vec::new();
        for shape in shapes {
            match shape {
                Shape::Outline { rect } => {
                    let (_, scale) = monitor_of(*rect);
                    paints.push(Paint::Outline {
                        rect: inflate(*rect, (6.0 * scale) as i32),
                        scale,
                    });
                }
                Shape::Spotlight { rect } => {
                    let (_, scale) = monitor_of(*rect);
                    paints.push(Paint::Dim {
                        monitor: monitor_bounds(*rect),
                        holes: vec![inflate(*rect, (10.0 * scale) as i32)],
                        scale,
                    });
                }
                Shape::Focus { rects } => {
                    let Some(first) = rects.first() else {
                        continue;
                    };
                    let (_, scale) = monitor_of(*first);
                    let holes = rects
                        .iter()
                        .map(|r| inflate(*r, (8.0 * scale) as i32))
                        .collect();
                    paints.push(Paint::Dim {
                        monitor: monitor_bounds(*first),
                        holes: merge(holes),
                        scale,
                    });
                }
                Shape::Arrow { target } => {
                    let (work, scale) = monitor_of(*target);
                    let length = 130.0 * scale;
                    let gap = 10.0 * scale;
                    let t = *target;
                    // Room on each side of the target, inside the screen.
                    let room = [
                        ((t.x - work.x) as f32, (-1.0, 0.0)),
                        ((work.x + work.w - t.x - t.w) as f32, (1.0, 0.0)),
                        ((t.y - work.y) as f32, (0.0, -1.0)),
                        ((work.y + work.h - t.y - t.h) as f32, (0.0, 1.0)),
                    ];
                    let (_, (dx, dy)) =
                        room.iter()
                            .copied()
                            .fold((f32::MIN, (0.0, 1.0)), |best, side| {
                                if side.0 > best.0 {
                                    side
                                } else {
                                    best
                                }
                            });
                    let (cx, cy) = (t.x as f32 + t.w as f32 / 2.0, t.y as f32 + t.h as f32 / 2.0);
                    let edge = (
                        cx + dx * (t.w as f32 / 2.0 + gap),
                        cy + dy * (t.h as f32 / 2.0 + gap),
                    );
                    let tail = (edge.0 + dx * length, edge.1 + dy * length);
                    tails.push((t, tail, (dx, dy)));
                    paints.push(Paint::Arrow {
                        tip: edge,
                        tail,
                        scale,
                    });
                }
                Shape::Tag { near, text } => {
                    let (_, scale) = monitor_of(*near);
                    let size = 15.0 * scale * text_scale;
                    let Ok(layout) = self.text(text, size, true, 400.0 * scale) else {
                        continue;
                    };
                    let (w, h) = Self::size_of(&layout);
                    let screen = monitor_bounds(*near);
                    let card = (w + 10.0 * scale, h + 2.0 * scale);
                    // On its corner, so the control's own words stay readable.
                    let at = (
                        (near.x as f32 - 4.0 * scale)
                            .clamp(screen.x as f32, (screen.x + screen.w) as f32 - card.0),
                        (near.y as f32 - 4.0 * scale)
                            .clamp(screen.y as f32, (screen.y + screen.h) as f32 - card.1),
                    );
                    paints.push(Paint::Tag {
                        at,
                        size: card,
                        layout,
                        scale,
                    });
                }
                Shape::Grid { area } => {
                    let (_, scale) = monitor_of(*area);
                    let grid = Grid::new(*area);
                    let mut keys = Vec::new();
                    // Once the parts are small, letters would hide what is in
                    // them.
                    let size = (area.h as f32 / 12.0).min(48.0 * scale * text_scale);
                    if size >= 9.0 * scale {
                        for (row, line) in GRID_KEYS.iter().enumerate() {
                            for (column, key) in line.iter().enumerate() {
                                let cell = grid.cell(row as i32, column as i32);
                                let word = key.to_uppercase().to_string();
                                if let Ok(layout) = self.text(&word, size, true, 400.0 * scale) {
                                    let (w, h) = Self::size_of(&layout);
                                    let (x, y) = cell.center();
                                    let corner = (x as f32 - w / 2.0, y as f32 - h / 2.0);
                                    keys.push((corner, layout));
                                }
                            }
                        }
                    }
                    paints.push(Paint::Grid {
                        area: *area,
                        keys,
                        scale,
                    });
                }
                Shape::Rest { at, progress } => {
                    let (_, scale) = monitor_of(Rect {
                        x: at.0,
                        y: at.1,
                        w: 1,
                        h: 1,
                    });
                    paints.push(Paint::Rest {
                        at: (at.0 as f32, at.1 as f32),
                        progress: *progress,
                        scale,
                    });
                }
                Shape::Caption { .. } | Shape::Explain { .. } => {}
            }
        }
        // Plain words laid over a confusing message, at least as wide as it.
        for shape in shapes {
            let Shape::Explain { over, text } = shape else {
                continue;
            };
            let (work, scale) = monitor_of(*over);
            let size = 22.0 * scale * text_scale;
            let pad = 14.0 * scale;
            let max = (560.0 * scale * text_scale)
                .max(over.w as f32 - pad * 2.0)
                .min(work.w as f32 - pad * 4.0);
            let room = (
                work.w as f32 - pad * 4.0,
                work.h as f32 - pad * 4.0 - 30.0 * scale * text_scale.sqrt(),
            );
            let (Ok(layout), Ok(header)) = (
                self.fitted(text, size, max, room),
                self.text(
                    "CoMochi \u{00B7} in plain words",
                    12.0 * scale * text_scale.sqrt(),
                    true,
                    max,
                ),
            ) else {
                continue;
            };
            let (tw, th) = Self::size_of(&layout);
            let (_, hh) = Self::size_of(&header);
            let card = (
                (tw + pad * 2.0).max(over.w as f32),
                (th + hh + pad * 2.0 + 2.0 * scale).max(over.h as f32),
            );
            let x = within(over.x as f32, card.0, work.x, work.w);
            let y = within(over.y as f32, card.1, work.y, work.h);
            paints.push(Paint::Card {
                at: (x, y),
                size: card,
                layout,
                header,
                scale,
            });
        }
        for shape in shapes {
            let Shape::Caption { near, text } = shape else {
                continue;
            };
            let (work, scale) = monitor_of(*near);
            let size = 22.0 * scale * text_scale;
            let pad = 14.0 * scale;
            let max = (520.0 * scale * text_scale).min(work.w as f32 - pad * 4.0);
            let room = (
                work.w as f32 - pad * 4.0,
                work.h as f32 - pad * 4.0 - 30.0 * scale * text_scale.sqrt(),
            );
            let (Ok(layout), Ok(header)) = (
                self.fitted(text, size, max, room),
                self.text("CoMochi", 12.0 * scale * text_scale.sqrt(), true, max),
            ) else {
                continue;
            };
            let (tw, th) = Self::size_of(&layout);
            let (_, hh) = Self::size_of(&header);
            let card = (
                tw.max(80.0 * scale) + pad * 2.0,
                th + hh + pad * 2.0 + 2.0 * scale,
            );
            let gap = 14.0 * scale;
            let n = near;
            // Beside the tail of an arrow at the same target, else below or above.
            let at = if let Some((_, tail, (dx, dy))) = tails.iter().find(|(t, ..)| t == n) {
                (
                    tail.0 + dx * gap
                        - if *dx < 0.0 {
                            card.0
                        } else if *dx > 0.0 {
                            0.0
                        } else {
                            card.0 / 2.0
                        },
                    tail.1 + dy * gap
                        - if *dy < 0.0 {
                            card.1
                        } else if *dy > 0.0 {
                            0.0
                        } else {
                            card.1 / 2.0
                        },
                )
            } else {
                let below = (n.y + n.h) as f32 + gap;
                let y = if below + card.1 <= (work.y + work.h) as f32 {
                    below
                } else {
                    n.y as f32 - gap - card.1
                };
                (n.x as f32, y)
            };
            // Always fully on screen.
            let x = within(at.0, card.0, work.x, work.w);
            let y = within(at.1, card.1, work.y, work.h);
            paints.push(Paint::Card {
                at: (x, y),
                size: card,
                layout,
                header,
                scale,
            });
        }
        // Dimming goes underneath everything else.
        paints.sort_by_key(|p| !matches!(p, Paint::Dim { .. }));
        paints
    }

    /// The area to cover, or None when there is nothing to draw.
    pub fn plan(&self, shapes: &[Shape], text_scale: f32) -> Option<(Rect, Vec<PlannedPaint>)> {
        let paints = self.layout(shapes, text_scale);
        let area = paints
            .iter()
            .fold(Rect::default(), |a, p| union(a, p.bounds()));
        (!paints.is_empty() && !area.is_empty())
            .then(|| (area, paints.into_iter().map(PlannedPaint).collect()))
    }

    /// Paints into `dc`, whose bitmap covers `area` of the screen.
    pub fn paint(&self, dc: HDC, area: Rect, paints: &[PlannedPaint]) -> Result<()> {
        let colours = palette();
        let rect = RECT {
            left: 0,
            top: 0,
            right: area.w,
            bottom: area.h,
        };
        let local = |x: f32, y: f32| D2D_POINT_2F {
            X: x - area.x as f32,
            Y: y - area.y as f32,
        };
        unsafe {
            let rt = &self.target;
            rt.BindDC(dc, &rect)?;
            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F::default()));
            let target: &ID2D1RenderTarget = rt;
            let brush = |c: D2D1_COLOR_F| target.CreateSolidColorBrush(&c, None);
            for PlannedPaint(paint) in paints {
                match paint {
                    Paint::Dim {
                        monitor,
                        holes,
                        scale,
                    } => {
                        let path = self.d2d.CreatePathGeometry()?;
                        let sink = path.Open()?;
                        // Holes never overlap (see `merge`), so alternate
                        // filling cuts each one out.
                        sink.SetFillMode(D2D1_FILL_MODE_ALTERNATE);
                        for r in std::iter::once(monitor).chain(holes.iter()) {
                            let a = local(r.x as f32, r.y as f32);
                            let b = local((r.x + r.w) as f32, (r.y + r.h) as f32);
                            sink.BeginFigure(a, D2D1_FIGURE_BEGIN_FILLED);
                            sink.AddLines(&[
                                D2D_POINT_2F { X: b.X, Y: a.Y },
                                b,
                                D2D_POINT_2F { X: a.X, Y: b.Y },
                            ]);
                            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        }
                        sink.Close()?;
                        rt.FillGeometry(&path, &brush(colours.dim)?, None);
                        for hole in holes {
                            let edge = rounded(*hole, area, 12.0 * scale);
                            rt.DrawRoundedRectangle(
                                &edge,
                                &brush(colours.mark)?,
                                3.0 * scale,
                                None,
                            );
                        }
                    }
                    Paint::Outline { rect, scale } => {
                        let shape = rounded(*rect, area, 10.0 * scale);
                        rt.DrawRoundedRectangle(&shape, &brush(colours.halo)?, 10.0 * scale, None);
                        rt.DrawRoundedRectangle(&shape, &brush(colours.mark)?, 5.0 * scale, None);
                    }
                    Paint::Arrow { tip, tail, scale } => {
                        let (tip, tail) = (local(tip.0, tip.1), local(tail.0, tail.1));
                        let (dx, dy) = (tip.X - tail.X, tip.Y - tail.Y);
                        let length = (dx * dx + dy * dy).sqrt().max(1.0);
                        let (ux, uy) = (dx / length, dy / length);
                        let head = 30.0 * scale;
                        let base = D2D_POINT_2F {
                            X: tip.X - ux * head,
                            Y: tip.Y - uy * head,
                        };
                        let side = |s: f32| D2D_POINT_2F {
                            X: base.X - uy * head * 0.6 * s,
                            Y: base.Y + ux * head * 0.6 * s,
                        };
                        let path = self.d2d.CreatePathGeometry()?;
                        let sink = path.Open()?;
                        sink.BeginFigure(tip, D2D1_FIGURE_BEGIN_FILLED);
                        sink.AddLines(&[side(1.0), side(-1.0)]);
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        sink.Close()?;
                        let (halo, mark) = (brush(colours.halo)?, brush(colours.mark)?);
                        rt.DrawLine(tail, base, &halo, 16.0 * scale, &self.round);
                        rt.DrawGeometry(&path, &halo, 7.0 * scale, &self.round);
                        rt.DrawLine(tail, base, &mark, 9.0 * scale, &self.round);
                        rt.FillGeometry(&path, &mark, None);
                    }
                    Paint::Tag {
                        at,
                        size,
                        layout,
                        scale,
                    } => {
                        let corner = local(at.0, at.1);
                        let card = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: corner.X,
                                top: corner.Y,
                                right: corner.X + size.0,
                                bottom: corner.Y + size.1,
                            },
                            radiusX: 4.0 * scale,
                            radiusY: 4.0 * scale,
                        };
                        rt.FillRoundedRectangle(&card, &brush(colours.mark)?);
                        rt.DrawRoundedRectangle(&card, &brush(colours.halo)?, 1.5 * scale, None);
                        rt.DrawTextLayout(
                            D2D_POINT_2F {
                                X: corner.X + 5.0 * scale,
                                Y: corner.Y + scale,
                            },
                            layout,
                            &brush(D2D1_COLOR_F {
                                a: 1.0,
                                ..colours.halo
                            })?,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                    Paint::Grid { area, keys, scale } => {
                        let (halo, mark) = (brush(colours.halo)?, brush(colours.mark)?);
                        let edges = |start: i32, size: i32| {
                            (0..4).map(move |i| (start + size * i / 3) as f32)
                        };
                        let (l, t) = (area.x as f32, area.y as f32);
                        let (r, b) = (l + area.w as f32, t + area.h as f32);
                        for (colour, width) in [(&halo, 4.0), (&mark, 2.0)] {
                            for x in edges(area.x, area.w) {
                                rt.DrawLine(local(x, t), local(x, b), colour, width * scale, None);
                            }
                            for y in edges(area.y, area.h) {
                                rt.DrawLine(local(l, y), local(r, y), colour, width * scale, None);
                            }
                        }
                        for ((x, y), layout) in keys {
                            let nudge = 1.5 * scale;
                            for (dx, dy, colour) in [
                                (nudge, nudge, &halo),
                                (-nudge, -nudge, &halo),
                                (0.0, 0.0, &mark),
                            ] {
                                rt.DrawTextLayout(
                                    local(x + dx, y + dy),
                                    layout,
                                    colour,
                                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                                );
                            }
                        }
                    }
                    Paint::Rest {
                        at,
                        progress,
                        scale,
                    } => {
                        let ring = |radius: f32| D2D1_ELLIPSE {
                            point: local(at.0, at.1),
                            radiusX: radius * scale,
                            radiusY: radius * scale,
                        };
                        let (halo, mark) = (brush(colours.halo)?, brush(colours.mark)?);
                        rt.DrawEllipse(&ring(REST), &halo, 5.0 * scale, None);
                        rt.DrawEllipse(&ring(REST), &mark, 2.0 * scale, None);
                        // Closes in on the point: the click comes when it is
                        // gone.
                        rt.DrawEllipse(&ring(REST * (1.0 - progress)), &mark, 4.0 * scale, None);
                    }
                    Paint::Card {
                        at,
                        size,
                        layout,
                        header,
                        scale,
                    } => {
                        let corner = local(at.0, at.1);
                        let card = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: corner.X,
                                top: corner.Y,
                                right: corner.X + size.0,
                                bottom: corner.Y + size.1,
                            },
                            radiusX: 12.0 * scale,
                            radiusY: 12.0 * scale,
                        };
                        rt.FillRoundedRectangle(&card, &brush(colours.card)?);
                        rt.DrawRoundedRectangle(&card, &brush(colours.mark)?, 2.0 * scale, None);
                        let pad = 14.0 * scale;
                        let (_, hh) = Self::size_of(header);
                        rt.DrawTextLayout(
                            D2D_POINT_2F {
                                X: corner.X + pad,
                                Y: corner.Y + pad,
                            },
                            header,
                            &brush(colours.accent)?,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                        rt.DrawTextLayout(
                            D2D_POINT_2F {
                                X: corner.X + pad,
                                Y: corner.Y + pad + hh + 2.0 * scale,
                            },
                            layout,
                            &brush(colours.text)?,
                            D2D1_DRAW_TEXT_OPTIONS_NONE,
                        );
                    }
                }
            }
            rt.EndDraw(None, None)
        }
    }
}

/// A laid-out paint operation, kept opaque outside this module.
pub struct PlannedPaint(Paint);

fn rounded(r: Rect, area: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: (r.x - area.x) as f32,
            top: (r.y - area.y) as f32,
            right: (r.x + r.w - area.x) as f32,
            bottom: (r.y + r.h - area.y) as f32,
        },
        radiusX: radius,
        radiusY: radius,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_are_laid_out_around_their_targets_and_on_screen() {
        let painter = Painter::new().unwrap();
        let target = Rect {
            x: 300,
            y: 300,
            w: 80,
            h: 30,
        };
        let (area, paints) = painter
            .plan(
                &[
                    Shape::Arrow { target },
                    Shape::Caption {
                        near: target,
                        text: "Click here".into(),
                    },
                    Shape::Outline { rect: target },
                ],
                1.0,
            )
            .unwrap();
        assert_eq!(paints.len(), 3);
        assert!(area.x < target.x && area.y < target.y);
        assert!(area.x + area.w > target.x + target.w);
        assert!(painter.plan(&[], 1.0).is_none());
        let (screen, _) = monitor_of(target);
        let spot = painter
            .plan(&[Shape::Spotlight { rect: target }], 1.0)
            .unwrap()
            .0;
        assert!(
            spot.w >= screen.w && spot.h >= screen.h,
            "{spot:?} {screen:?}"
        );
    }

    /// The marks painted into memory, as RGBA.
    fn painted(shapes: &[Shape], text_scale: f32) -> (Rect, Vec<u8>) {
        use windows::Win32::Graphics::Gdi::{
            CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
            BITMAPINFOHEADER, DIB_RGB_COLORS,
        };
        let painter = Painter::new().unwrap();
        let (area, paints) = painter.plan(shapes, text_scale).unwrap();
        unsafe {
            let dc = CreateCompatibleDC(None);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: area.w,
                    biHeight: -area.h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap =
                CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            let old = SelectObject(dc, bitmap.into());
            painter.paint(dc, area, &paints).unwrap();
            let size = (area.w * area.h * 4) as usize;
            let bgra = std::slice::from_raw_parts(bits.cast::<u8>(), size);
            let rgba = bgra
                .chunks(4)
                .flat_map(|p| [p[2], p[1], p[0], p[3]])
                .collect();
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
            (area, rgba)
        }
    }

    #[test]
    fn the_list_of_keys_fits_on_the_screen() {
        let screen = monitor_bounds(Rect {
            x: 10,
            y: 10,
            w: 1,
            h: 1,
        });
        let list = Shape::Caption {
            near: Rect {
                x: screen.w / 4,
                y: screen.y,
                w: 1,
                h: 1,
            },
            text: comochi_core::access::Settings::default().list(),
        };
        // Windows allows text up to 2.25 times its usual size.
        for text_scale in [1.0, 1.5, 2.25] {
            let (area, rgba) = painted(std::slice::from_ref(&list), text_scale);
            let bottom = area.y + area.h <= screen.y + screen.h;
            assert!(
                area.y >= screen.y - 8 && bottom && area.w <= screen.w,
                "{text_scale}: {area:?} on {screen:?}"
            );
            if let Some(file) = std::env::var_os("COMOCHI_PICTURE_KEYS") {
                let (w, h) = (area.w as u32, area.h as u32);
                image::save_buffer(file, &rgba, w, h, image::ExtendedColorType::Rgba8).unwrap();
            }
        }
        // Something no screen has room for is cut, not a crash.
        let book = Shape::Caption {
            near: Rect {
                x: 10,
                y: 10,
                w: 1,
                h: 1,
            },
            text: "word ".repeat(20_000),
        };
        painted(&[book], 2.25);
    }

    #[test]
    fn letters_grid_and_resting_mark_are_drawn_where_they_belong() {
        let r = |x, y, w, h| Rect { x, y, w, h };
        let shapes = [
            Shape::Grid {
                area: r(200, 200, 900, 600),
            },
            Shape::Tag {
                near: r(240, 220, 80, 30),
                text: "AS".into(),
            },
            Shape::Outline {
                rect: r(400, 230, 120, 40),
            },
            Shape::Rest {
                at: (1000, 700),
                progress: 0.4,
            },
        ];
        let (area, rgba) = painted(&shapes, 1.0);
        let alpha = |x: i32, y: i32| rgba[(((y - area.y) * area.w + x - area.x) * 4 + 3) as usize];
        assert!(alpha(500, 500) > 0 && alpha(240, 220) > 0);
        assert_eq!(alpha(450, 250), 0, "the control under a ring stays clear");
        assert_eq!(alpha(215, 780), 0);
        // To look at: COMOCHI_PICTURE=marks.png
        if let Some(file) = std::env::var_os("COMOCHI_PICTURE") {
            image::save_buffer(
                file,
                &rgba,
                area.w as u32,
                area.h as u32,
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        }
    }
}
