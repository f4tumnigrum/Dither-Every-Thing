//! An LED matrix display (§9.7): round LEDs on a dark board, a limited number of brightness
//! steps per channel, unlit LEDs that still show, and a glow around each. `shaders/led.wgsl`.

use dither_base::{CancelToken, Cancelled, Image};

use crate::grid::{coverage, in_cell, round_distance};
use crate::pixel::{Px, Rgba, pass};

crate::uniform! {
    pub struct Led as "LedParams" {
        /// Output pixels per LED.
        pub cell: u32,
        /// The LED's radius as a fraction of the cell.
        pub radius: f32,
        /// Extra width of the LED's edge in pixels.
        pub softness: f32,
        /// Brightness steps per channel (PWM depth); below 2 the brightness is continuous.
        pub levels: u32,
        /// How bright an unlit LED looks, 0 to 1.
        pub off: f32,
        /// Light around each LED, as a share of its own, 0 to 1.
        pub glow: f32,
        /// The board between LEDs.
        pub background: [f32; 3],
    }
}

impl Led {
    /// Changes nothing at one pixel per LED.
    pub const IDENTITY: Self = Self {
        cell: 1,
        radius: 0.5,
        softness: 0.0,
        levels: 0,
        off: 0.0,
        glow: 0.0,
        background: [0.0; 3],
    };
}

/// `v` on `levels` evenly spaced steps of light, nearest first; continuous below 2 levels.
#[inline]
pub fn quantize(v: f32, levels: u32) -> f32 {
    if levels < 2 {
        return v;
    }
    let steps = (levels - 1) as f32;
    (v.clamp(0.0, 1.0) * steps + 0.5).floor() / steps
}

/// The LED matrix at one pixel.
pub fn led_at(src: &Rgba, p: &Led, x: u32, y: u32) -> Px {
    let cell = p.cell.max(1);
    let (local, centre) = in_cell(x, y, cell);
    let c = src.load(centre[0], centre[1]);
    let lit = [0, 1, 2].map(|i| p.off + (1.0 - p.off) * quantize(c[i], p.levels));
    let d = round_distance(local);
    let r = p.radius * cell as f32;
    let cover = coverage(d - r, p.softness);
    let reach = (1.0 - (d - r).max(0.0) / (0.5 * cell as f32)).clamp(0.0, 1.0);
    let halo = p.glow * reach * reach;
    let mut out = [0.0; 4];
    for i in 0..3 {
        out[i] = p.background[i] * (1.0 - cover) + lit[i] * cover + lit[i] * halo * (1.0 - cover);
    }
    out[3] = c[3];
    out
}

/// The LED matrix. Keeps the size.
pub fn led(image: &Image, p: &Led, cancel: &CancelToken) -> Result<Image, Cancelled> {
    let src = Rgba::from_image(image);
    let out = pass(src.width(), src.height(), cancel, |x, y| led_at(&src, p, x, y))?;
    Ok(out.into_image(image.layout().has_alpha()))
}

#[cfg(test)]
mod tests {
    use dither_base::{Layout, Plane, Transfer};

    use super::*;
    use crate::grid::{Upscale, upscale};

    fn chart() -> Image {
        let planes = (0..3)
            .map(|c| Plane::from_fn(5, 4, |x, y| ((x * 2 + y * 7 + c * 3) % 13) as f32 / 12.0))
            .collect();
        Image::new(Layout::Rgb, Transfer::Linear, planes).unwrap()
    }

    #[test]
    fn identity_changes_nothing() {
        assert_eq!(led(&chart(), &Led::IDENTITY, &CancelToken::never()).unwrap(), chart());
    }

    #[test]
    fn quantizes_and_draws_dots() {
        assert_eq!(quantize(0.4, 3), 0.5);
        assert_eq!(quantize(0.2, 3), 0.0);
        assert_eq!(quantize(0.3, 0), 0.3);
        let big = upscale(&chart(), &Upscale { scale: 8 });
        let p = Led {
            cell: 8,
            radius: 0.35,
            levels: 4,
            background: [0.02; 3],
            glow: 0.3,
            ..Led::IDENTITY
        };
        let out = led(&big, &p, &CancelToken::never()).unwrap();
        let r = &out.planes()[0];
        let source = big.planes()[0].get(12, 12);
        assert_eq!(source, 0.75);
        assert_eq!(r.get(12, 12), quantize(source, 4));
        // The cell's corner is board plus a little glow, less than the LED itself.
        assert!(r.get(8, 8) > 0.02 && r.get(8, 8) < r.get(12, 12));
    }
}
