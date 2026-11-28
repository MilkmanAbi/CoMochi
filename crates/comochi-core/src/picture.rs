//! Cropping, scaling, labelling and encoding captures.

use crate::model::Rect;
use crate::platform::Shot;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::{self, FilterType};
use image::{Rgb, RgbImage};

const QUALITY: u8 = 72;

pub struct Picture {
    pub jpeg: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Screen position of the top-left pixel.
    pub origin: (i32, i32),
    /// Image pixels per screen pixel.
    pub scale: f64,
}

impl Picture {
    /// The screen position under an image pixel.
    pub fn to_screen(origin: (i32, i32), scale: f64, x: f64, y: f64) -> (i32, i32) {
        (
            origin.0 + (x / scale).round() as i32,
            origin.1 + (y / scale).round() as i32,
        )
    }
}

/// `crop` and `marks` are in screen pixels.
pub fn render(
    shot: Shot,
    crop: Option<Rect>,
    long_edge: u32,
    marks: &[(u32, Rect)],
) -> Result<Picture, String> {
    let mut origin = shot.origin;
    let mut image = RgbImage::from_raw(shot.width, shot.height, shot.rgb)
        .filter(|i| i.width() > 0 && i.height() > 0)
        .ok_or("capture had an unexpected size")?;
    if let Some(r) = crop {
        let seen = r.x < origin.0 + image.width() as i32
            && r.y < origin.1 + image.height() as i32
            && r.x + r.w > origin.0
            && r.y + r.h > origin.1
            && !r.is_empty();
        if !seen {
            return Err(
                "off_screen: that element is not in view; use `invoke <ref> show` first".into(),
            );
        }
        let x = (r.x - origin.0 - 4).clamp(0, image.width() as i32 - 1);
        let y = (r.y - origin.1 - 4).clamp(0, image.height() as i32 - 1);
        let w = ((r.w + 8).max(1) as u32).min(image.width() - x as u32);
        let h = ((r.h + 8).max(1) as u32).min(image.height() - y as u32);
        image = imageops::crop_imm(&image, x as u32, y as u32, w, h).to_image();
        origin = (origin.0 + x, origin.1 + y);
    }
    let longest = image.width().max(image.height());
    let scale = (f64::from(long_edge) / f64::from(longest)).min(1.0);
    if scale < 1.0 {
        let w = ((f64::from(image.width()) * scale).round() as u32).max(1);
        let h = ((f64::from(image.height()) * scale).round() as u32).max(1);
        image = imageops::resize(&image, w, h, FilterType::Triangle);
    }
    let mut labels: Vec<(i64, i64, i64)> = Vec::new();
    for &(label, r) in marks {
        let at = |v: i32, o: i32| (f64::from(v - o) * scale).round() as i64;
        mark(
            &mut image,
            label,
            at(r.x, origin.0),
            at(r.y, origin.1),
            at(r.x + r.w, origin.0),
            at(r.y + r.h, origin.1),
            &mut labels,
        );
    }
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, QUALITY)
        .encode_image(&image)
        .map_err(|e| e.to_string())?;
    Ok(Picture {
        jpeg,
        width: image.width(),
        height: image.height(),
        origin,
        scale,
    })
}

/// 3x5 digit shapes, one row per three bits.
const DIGITS: [u16; 10] = [
    0b111_101_101_101_111,
    0b010_110_010_010_111,
    0b111_001_111_100_111,
    0b111_001_111_001_111,
    0b101_101_111_001_001,
    0b111_100_111_001_111,
    0b111_100_111_101_111,
    0b111_001_001_001_001,
    0b111_101_111_101_111,
    0b111_101_111_001_111,
];

fn dot(image: &mut RgbImage, x: i64, y: i64, color: Rgb<u8>) {
    if x >= 0 && y >= 0 && (x as u32) < image.width() && (y as u32) < image.height() {
        image.put_pixel(x as u32, y as u32, color);
    }
}

/// Outlines one element and writes its ref. `taken` holds (left, top, width) of
/// labels already drawn, so nested elements do not cover each other's numbers.
fn mark(
    image: &mut RgbImage,
    label: u32,
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
    taken: &mut Vec<(i64, i64, i64)>,
) {
    let ink = Rgb([230, 0, 120]);
    for x in x0..x1 {
        dot(image, x, y0, ink);
        dot(image, x, y1 - 1, ink);
    }
    for y in y0..y1 {
        dot(image, x0, y, ink);
        dot(image, x1 - 1, y, ink);
    }
    let text = label.to_string();
    const SIZE: i64 = 2;
    let width = text.len() as i64 * 4 * SIZE + SIZE;
    // Top right, because most labels and list rows start at the left.
    let mut x0 = (x1 - width).max(x0);
    while let Some(&(left, _, _)) = taken.iter().find(|&&(left, top, other)| {
        (top - y0).abs() < 7 * SIZE && x0 < left + other && left < x0 + width
    }) {
        x0 = left - width - 1;
    }
    taken.push((x0, y0, width));
    for dy in 0..7 * SIZE {
        for dx in 0..width {
            dot(image, x0 + dx, y0 + dy, ink);
        }
    }
    for (i, c) in text.bytes().enumerate() {
        let shape = DIGITS[usize::from(c - b'0')];
        for row in 0..5 {
            for column in 0..3 {
                if shape >> (14 - (row * 3 + column)) & 1 == 1 {
                    for sy in 0..SIZE {
                        for sx in 0..SIZE {
                            dot(
                                image,
                                x0 + SIZE + i as i64 * 4 * SIZE + column as i64 * SIZE + sx,
                                y0 + SIZE + row as i64 * SIZE + sy,
                                Rgb([255, 255, 255]),
                            );
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot() -> Shot {
        Shot {
            width: 100,
            height: 80,
            rgb: vec![200; 100 * 80 * 3],
            origin: (10, 10),
        }
    }

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Option<Rect> {
        Some(Rect { x, y, w, h })
    }

    #[test]
    fn cropping_to_something_out_of_view_is_refused() {
        let visible = render(shot(), rect(20, 20, 30, 10), 768, &[]).unwrap();
        assert_eq!((visible.width, visible.height), (38, 18));
        for gone in [
            rect(20, 500, 30, 10),
            rect(-200, 20, 30, 10),
            rect(20, 20, 0, 0),
        ] {
            let error = render(shot(), gone, 768, &[]).err().expect("refused");
            assert!(error.starts_with("off_screen"), "{error}");
        }
    }
}
