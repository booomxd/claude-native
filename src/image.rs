//! Pasted pictures, in the form the CLI takes.

use eframe::egui::{Color32, ColorImage};
use image::imageops::{FilterType, resize};
use image::{ImageFormat, RgbImage};
use std::io::Cursor;

/// Longest side sent. Claude gains nothing from more.
const SIDE: u32 = 1568;
/// Largest file sent. The API refuses more than 5 MB once it is base64.
const BYTES: usize = 3_700_000;

pub struct Picture {
    /// Before any shrinking, for the label.
    pub size: [usize; 2],
    pub png: String,
}

impl Picture {
    pub fn new(image: &ColorImage) -> Option<Self> {
        let [w, h] = image.resolution();
        let pixels = image.pixels().iter().map(Color32::to_srgba_unmultiplied);
        let bytes = pixels.flat_map(|[r, g, b, _]| [r, g, b]).collect();
        let full = RgbImage::from_raw(w as u32, h as u32, bytes)?;
        let mut side = full.width().max(full.height()).min(SIDE);
        while side > 0 {
            let scale = f64::from(side) / f64::from(full.width().max(full.height()));
            let fit = |n: u32| ((f64::from(n) * scale) as u32).max(1);
            let mut png = Cursor::new(Vec::new());
            let small = (scale < 1.0).then(|| {
                resize(
                    &full,
                    fit(full.width()),
                    fit(full.height()),
                    FilterType::Triangle,
                )
            });
            let sent = small.as_ref().unwrap_or(&full);
            sent.write_to(&mut png, ImageFormat::Png).ok()?;
            if png.get_ref().len() <= BYTES {
                let png = base64(png.get_ref());
                return Some(Self { size: [w, h], png });
            }
            side /= 2;
        }
        None
    }
}

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let byte = |i: usize| u32::from(*chunk.get(i).unwrap_or(&0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
        for i in 0..4 {
            let digit = DIGITS[(bits >> (18 - 6 * i)) as usize & 63];
            out.push(if i <= chunk.len() { digit.into() } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_pads_like_the_standard() {
        let coded = ["", "f", "fo", "foo", "foob"].map(|s| base64(s.as_bytes()));
        assert_eq!(coded, ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]);
        assert_eq!(base64(&[0xff, 0xef, 0xbe]), "/+++");
    }

    #[test]
    fn large_pictures_are_shrunk() {
        let picture = Picture::new(&ColorImage::filled([4000, 10], Color32::RED)).unwrap();
        assert_eq!(picture.size, [4000, 10]);
        // The width is bytes 16 to 20 of a PNG, so it starts at base64 digit 21.
        let head = base64(&[&[0u8; 15][..], &[0], &SIDE.to_be_bytes()].concat());
        assert_eq!(picture.png[22..26], head[22..26]);
    }
}
