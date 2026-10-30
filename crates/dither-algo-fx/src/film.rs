//! Film (§9.7): chromatic aberration of the lens, halation (light scattered back through the
//! emulsion from the film base, which glows red around highlights), and grain that is new in every
//! frame. `shaders/film.wgsl`.
//!
//! Passes: `lens` (aberration), `blur.wgsl` along x then y with the halation threshold, then
//! `composite` (halation, grain).

use dither_base::{CancelToken, Cancelled, Image, hash};

use crate::blur::blur2;
use crate::pixel::{Px, Rgba, luminance, pass, rgb, value_noise};
use crate::uniform::Seed;

crate::uniform! {
    pub struct Film as "FilmParams" {
        /// Grain amplitude, 0 to 1; strongest in the midtones, as in a negative.
        pub grain: f32,
        /// Grain size in pixels.
        pub grain_size: f32,
        /// 0 for the same grain in each channel, 1 for each its own.
        pub grain_color: f32,
        /// How far red and blue spread from green at the corners, in pixels.
        pub aberration: f32,
        /// How much of the scattered light to add, 0 to 1.
        pub halation: f32,
        pub halation_radius: f32,
        /// Only light above this scatters.
        pub halation_threshold: f32,
        /// The colour of the scattered light.
        pub halation_color: [f32; 3],
        pub seed: Seed,
        /// Grain is seeded per frame.
        pub frame: u32,
    }
}

impl Film {
    /// Changes nothing.
    pub const IDENTITY: Self = Self {
        grain: 0.0,
        grain_size: 1.0,
        grain_color: 0.0,
        aberration: 0.0,
        halation: 0.0,
        halation_radius: 0.0,
        halation_threshold: 0.0,
        halation_color: [1.0, 0.25, 0.1],
        seed: Seed(0),
        frame: 0,
    };
}

/// The `lens` pass at one pixel: red is magnified and blue shrunk about the centre, by `aberration`
/// pixels at the corners.
pub fn lens_at(src: &Rgba, p: &Film, x: u32, y: u32) -> Px {
    let c = src.load(x as i32, y as i32);
    if p.aberration == 0.0 {
        return c;
    }
    let (w, h) = (src.width() as f32, src.height() as f32);
    let (hw, hh) = ((w - 1.0) * 0.5, (h - 1.0) * 0.5);
    let (dx, dy) = (x as f32 - hw, y as f32 - hh);
    let corner = (hw * hw + hh * hh).sqrt().max(1.0);
    let k = p.aberration / corner;
    let (x, y) = (x as f32, y as f32);
    let red = src.bilinear(x - dx * k, y - dy * k)[0];
    let blue = src.bilinear(x + dx * k, y + dy * k)[2];
    [red, c[1], blue, c[3]]
}

/// The `composite` pass at one pixel.
pub fn composite_at(lens: &Rgba, glow: Option<&Rgba>, p: &Film, x: u32, y: u32) -> Px {
    let c = lens.load(x as i32, y as i32);
    let g = glow.map_or([0.0; 4], |g| g.load(x as i32, y as i32));
    let scattered = luminance(rgb(g));
    let mut out = c;
    for i in 0..3 {
        out[i] = c[i] + p.halation * scattered * p.halation_color[i];
    }
    if p.grain == 0.0 {
        return out;
    }
    let seed = p.seed.0;
    let shared = value_noise(hash::derive(seed, 3), x, y, p.frame, p.grain_size) - 0.5;
    for (salt, v) in (0u64..).zip(&mut out[..3]) {
        let own = value_noise(hash::derive(seed, salt), x, y, p.frame, p.grain_size) - 0.5;
        let n = shared + (own - shared) * p.grain_color;
        let mid = v.clamp(0.0, 1.0);
        *v += p.grain * n * 4.0 * mid * (1.0 - mid);
    }
    out
}

/// The film look for one frame.
pub fn film(image: &Image, p: &Film, cancel: &CancelToken) -> Result<Image, Cancelled> {
    let src = Rgba::from_image(image);
    let (w, h) = (src.width(), src.height());
    let lens = pass(w, h, cancel, |x, y| lens_at(&src, p, x, y))?;
    let glow = if p.halation != 0.0 {
        Some(blur2(&lens, p.halation_radius, p.halation_threshold, cancel)?)
    } else {
        None
    };
    let out = pass(w, h, cancel, |x, y| composite_at(&lens, glow.as_ref(), p, x, y))?;
    Ok(out.into_image(image.layout().has_alpha()))
}

#[cfg(test)]
mod tests {
    use dither_base::{Layout, Plane, Transfer};

    use super::*;

    fn chart() -> Image {
        let planes = (0..3)
            .map(|c| Plane::from_fn(17, 11, |x, y| ((x * 3 + y * 7 + c * 5) % 13) as f32 / 12.0))
            .collect();
        Image::new(Layout::Rgb, Transfer::Linear, planes).unwrap()
    }

    fn run(p: &Film) -> Image {
        film(&chart(), p, &CancelToken::never()).unwrap()
    }

    #[test]
    fn identity_changes_nothing() {
        assert_eq!(run(&Film::IDENTITY), chart());
    }

    #[test]
    fn grain_is_seeded_per_frame() {
        let p = Film {
            grain: 0.3,
            seed: Seed(1),
            frame: 5,
            ..Film::IDENTITY
        };
        assert_eq!(run(&p), run(&p));
        assert_ne!(run(&p), run(&Film { frame: 6, ..p }));
        // Same grain in every channel by default: a gray stays gray.
        let gray = Image::new(Layout::Gray, Transfer::Linear, vec![Plane::new(6, 6, 0.4)]).unwrap();
        let out = film(&gray, &p, &CancelToken::never()).unwrap();
        assert_eq!(out.planes()[0], out.planes()[2]);
        assert_ne!(out.planes()[0].get(1, 1), out.planes()[0].get(4, 2));
    }

    #[test]
    fn aberration_leaves_the_centre_and_green() {
        let p = Film {
            aberration: 2.0,
            ..Film::IDENTITY
        };
        let (out, src) = (run(&p), chart());
        assert_eq!(out.planes()[1], src.planes()[1]);
        assert_eq!(out.planes()[0].get(8, 5), src.planes()[0].get(8, 5));
        assert_ne!(out.planes()[0].get(0, 0), src.planes()[0].get(0, 0));
    }

    #[test]
    fn halation_glows_red_around_highlights() {
        let plane = Plane::from_fn(15, 15, |x, y| {
            if (6..9).contains(&x) && (6..9).contains(&y) {
                1.0
            } else {
                0.0
            }
        });
        let spot = Image::new(Layout::Gray, Transfer::Linear, vec![plane]).unwrap();
        let p = Film {
            halation: 1.0,
            halation_radius: 4.0,
            halation_threshold: 0.5,
            ..Film::IDENTITY
        };
        let out = film(&spot, &p, &CancelToken::never()).unwrap();
        let (r, b) = (out.planes()[0].get(10, 7), out.planes()[2].get(10, 7));
        assert!(r > b && b > 0.0, "{r} {b}");
    }
}
