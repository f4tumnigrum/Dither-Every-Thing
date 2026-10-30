//! Keys: masks from an image's own tones or colors.

use dither_base::par::try_for_each_band;
use dither_base::{CancelToken, Image, Plane};
use dither_color::{linear_to_oklab, luminance};

use crate::{BAND, Error, smoothstep};

fn rows(image: &Image, y: u32) -> [&[f32]; 3] {
    match image.color_planes() {
        [gray] => [gray.row(y); 3],
        planes => [planes[0].row(y), planes[1].row(y), planes[2].row(y)],
    }
}

fn per_pixel(image: &Image, cancel: &CancelToken, f: impl Fn([f32; 3]) -> f32 + Sync) -> Result<Plane<f32>, Error> {
    let mut out = Plane::new(image.width(), image.height(), 0.0f32);
    let w = image.width() as usize;
    try_for_each_band(out.as_mut_slice(), w, BAND, |first, band| {
        cancel.check()?;
        for (i, row) in band.chunks_mut(w).enumerate() {
            let [r, g, b] = rows(image, (first + i) as u32);
            for (x, o) in row.iter_mut().enumerate() {
                *o = f([r[x], g[x], b[x]]);
            }
        }
        Ok::<(), Error>(())
    })?;
    Ok(out)
}

/// A mask that keeps pixels whose tone lies in `low..=high`, easing in and out over `softness`
/// beyond each end. Tone is the sRGB-encoded luminance, so the range reads as a photo editor's.
pub fn luma_key(image: &Image, low: f32, high: f32, softness: f32, cancel: &CancelToken) -> Result<Plane<f32>, Error> {
    let soft = softness.max(0.0);
    let (low, high) = (low.min(high), low.max(high));
    per_pixel(image, cancel, |rgb| {
        let tone = dither_color::transfer::linear_to_srgb(luminance(rgb).clamp(0.0, 1.0));
        let rise = smoothstep(low - soft, low, tone);
        let fall = if soft > 0.0 {
            1.0 - smoothstep(high, high + soft, tone)
        } else {
            f32::from(u8::from(tone <= high))
        };
        rise.min(fall)
    })
}

/// A chroma key: which colors to take out and how gently.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChromaKey {
    /// The key color, linear-light RGB.
    pub color: [f32; 3],
    /// Colors closer than this in OKLab chroma distance are fully keyed.
    pub tolerance: f32,
    /// The distance over which keying fades out beyond the tolerance.
    pub softness: f32,
    /// How much lightness differences count, 0 to 1. At 0 only hue and chroma matter, so a key on
    /// a green screen takes its shadows too.
    pub lightness_weight: f32,
}

impl Default for ChromaKey {
    fn default() -> Self {
        Self {
            color: [0.0, 1.0, 0.0],
            tolerance: 0.1,
            softness: 0.08,
            lightness_weight: 0.2,
        }
    }
}

/// A mask that is 1 where the image is *not* the key color and 0 where it is: the matte that
/// keeps the foreground. Distances are measured in OKLab (Ottosson, 2020).
pub fn chroma_key(image: &Image, key: &ChromaKey, cancel: &CancelToken) -> Result<Plane<f32>, Error> {
    let k = linear_to_oklab(key.color.map(|v| v.clamp(0.0, 1.0)));
    let weight = key.lightness_weight.clamp(0.0, 1.0);
    let (tolerance, soft) = (key.tolerance.max(0.0), key.softness.max(0.0));
    per_pixel(image, cancel, |rgb| {
        let p = linear_to_oklab(rgb.map(|v| v.clamp(0.0, 1.0)));
        let (dl, da, db) = ((p[0] - k[0]) * weight, p[1] - k[1], p[2] - k[2]);
        let distance = (dl * dl + da * da + db * db).sqrt();
        smoothstep(tolerance, tolerance + soft, distance)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::{Layout, Transfer};

    fn image(colors: &[[f32; 3]]) -> Image {
        let n = colors.len() as u32;
        let planes = (0..3)
            .map(|c| Plane::from_fn(n, 1, |x, _| colors[x as usize][c]))
            .collect();
        Image::new(Layout::Rgb, Transfer::Linear, planes).unwrap()
    }

    #[test]
    fn luma_keeps_a_tone_range() {
        let never = CancelToken::never();
        let grays: Vec<[f32; 3]> = [0.0f32, 0.2, 0.5, 0.8, 1.0]
            .iter()
            .map(|&s| [dither_color::transfer::srgb_to_linear(s); 3])
            .collect();
        let key = luma_key(&image(&grays), 0.4, 0.6, 0.0, &never).unwrap();
        assert_eq!(key.into_vec(), [0.0, 0.0, 1.0, 0.0, 0.0]);
        let shadows = luma_key(&image(&grays), 0.0, 0.3, 0.0, &never).unwrap();
        assert_eq!(shadows.into_vec(), [1.0, 1.0, 0.0, 0.0, 0.0]);
        let soft = luma_key(&image(&grays), 0.5, 1.0, 0.25, &never).unwrap();
        assert!(soft.get(1, 0) < 0.01 && (soft.get(3, 0) - 1.0).abs() < 1e-6);
        let between = luma_key(&image(&grays), 0.5, 1.0, 0.4, &never).unwrap();
        // smoothstep(0.1, 0.5, 0.2): a quarter of the way up.
        assert!((between.get(1, 0) - 0.156_25).abs() < 1e-3, "{}", between.get(1, 0));
        let at = soft.get(2, 0);
        assert!((at - 1.0).abs() < 1e-4, "{at}");
    }

    #[test]
    fn chroma_takes_out_the_key_and_its_shadows() {
        let never = CancelToken::never();
        let green = [0.0, 1.0, 0.0];
        let dark_green = [0.0, 0.3, 0.0];
        let red = [1.0, 0.0, 0.0];
        let gray = [0.4, 0.4, 0.4];
        let key = chroma_key(&image(&[green, dark_green, red, gray]), &ChromaKey::default(), &never).unwrap();
        assert_eq!(key.get(0, 0), 0.0);
        assert!(key.get(1, 0) < 0.5, "{}", key.get(1, 0));
        assert_eq!(key.get(2, 0), 1.0);
        assert_eq!(key.get(3, 0), 1.0);
    }
}
