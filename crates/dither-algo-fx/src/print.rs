//! The look of ink on paper (§9.7): misregistered plates, dot gain, ink bleeding into the paper,
//! Riso grain, overprinting, paper colour, texture and fibres. `shaders/print.wgsl`.
//!
//! The red, green and blue channels stand for the cyan, magenta and yellow plates: each plate's
//! ink takes away its channel's light. Everything is computed on reflectance, so zero amounts are
//! exactly the identity.
//!
//! Passes: `plates` (misregistration, dot gain), `blur.wgsl` along x then y when ink bleeds, then
//! `composite` (bleed, grain, overprint, paper).

use dither_base::{CancelToken, Cancelled, Image, hash};

use crate::blur::blur2;
use crate::pixel::{Px, Rgba, lerp, lerp3, noise, pass, value_noise};
use crate::uniform::Seed;

crate::uniform! {
    pub struct Print as "PrintParams" {
        /// How far each plate landed from where it should, in pixels.
        pub misregister_c: [f32; 2],
        pub misregister_m: [f32; 2],
        pub misregister_y: [f32; 2],
        /// How much dots grow, darkening midtones most; 0.1 darkens 50% by 10%.
        pub dot_gain: f32,
        /// How much ink spreads into the paper around it, 0 to 1.
        pub bleed: f32,
        pub bleed_radius: f32,
        /// Speckle of uneven ink, as on a Risograph, 0 to 1.
        pub grain: f32,
        /// 0: inks mix like ideal transparent inks; 1: each ink covers the ones below.
        pub overprint: f32,
        /// The paper's colour, linear light.
        pub paper: [f32; 3],
        /// Depth of the paper's surface texture, 0 to 1.
        pub texture: f32,
        /// Size of the texture's grain in pixels.
        pub texture_scale: f32,
        /// How dark the fibres are, 0 to 1.
        pub fibres: f32,
        /// Length of a fibre in pixels.
        pub fibre_length: f32,
        pub seed: Seed,
        /// Riso grain changes every frame; the paper does not.
        pub frame: u32,
    }
}

impl Print {
    /// Changes nothing.
    pub const IDENTITY: Self = Self {
        misregister_c: [0.0; 2],
        misregister_m: [0.0; 2],
        misregister_y: [0.0; 2],
        dot_gain: 0.0,
        bleed: 0.0,
        bleed_radius: 0.0,
        grain: 0.0,
        overprint: 0.0,
        paper: [1.0; 3],
        texture: 0.0,
        texture_scale: 4.0,
        fibres: 0.0,
        fibre_length: 12.0,
        seed: Seed(0),
        frame: 0,
    };
}

/// Salts for the noises the effect draws, shared with the shader.
const GRAIN: u64 = 1;
const TEXTURE: u64 = 2;
const FIBRES: u64 = 3;

/// `4v(1 − v)` on `v` clamped to `0..=1`: 0 at paper and solid ink, 1 at 50%.
#[inline]
fn midtone(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    4.0 * v * (1.0 - v)
}

/// The `plates` pass at one pixel.
pub fn plates_at(src: &Rgba, p: &Print, x: u32, y: u32) -> Px {
    let (fx, fy) = (x as f32, y as f32);
    let plate = |offset: [f32; 2], channel: usize| src.bilinear(fx - offset[0], fy - offset[1])[channel];
    let reflectance = [
        plate(p.misregister_c, 0),
        plate(p.misregister_m, 1),
        plate(p.misregister_y, 2),
    ];
    let alpha = src.load(x as i32, y as i32)[3];
    let r = reflectance.map(|v| v - p.dot_gain * midtone(v));
    [r[0], r[1], r[2], alpha]
}

/// How dark the paper's fibres are at a pixel, 0 to 1: one fibre per cell of `length` pixels, a
/// segment at a random place, angle and darkness, seen from this cell and its neighbours.
pub fn fibre_at(seed: u64, x: u32, y: u32, length: f32) -> f32 {
    let length = length.max(2.0);
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let (cx, cy) = ((px / length).floor() as i32, (py / length).floor() as i32);
    let mut darkest = 0.0f32;
    for dy in -1..=1 {
        for dx in -1..=1 {
            let (i, j) = (cx + dx, cy + dy);
            if i < 0 || j < 0 {
                continue;
            }
            let at = |k: u32| noise(seed, i as u32, j as u32, k);
            let (ox, oy) = ((i as f32 + at(0)) * length, (j as f32 + at(1)) * length);
            let (ux, uy) = (at(2) * 2.0 - 1.0, at(3) * 2.0 - 1.0);
            let norm = (ux * ux + uy * uy).sqrt();
            if norm < 1e-3 {
                continue;
            }
            let (ux, uy) = (ux / norm, uy / norm);
            let (rx, ry) = (px - ox, py - oy);
            let half = 0.5 * length;
            let t = (rx * ux + ry * uy).clamp(-half, half);
            let (qx, qy) = (rx - ux * t, ry - uy * t);
            let d = (qx * qx + qy * qy).sqrt();
            let line = (1.0 - d / 0.75).clamp(0.0, 1.0) * (0.3 + 0.7 * at(4));
            darkest = darkest.max(line);
        }
    }
    darkest
}

/// Cyan, magenta and yellow as the light they leave.
const INKS: [[f32; 3]; 3] = [[0.0, 1.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 0.0]];

/// The `composite` pass at one pixel: `plates` from the first pass, `bled` from the blur (the
/// plates themselves when ink does not bleed).
pub fn composite_at(plates: &Rgba, bled: &Rgba, p: &Print, x: u32, y: u32) -> Px {
    let (xi, yi) = (x as i32, y as i32);
    let (a, b) = (plates.load(xi, yi), bled.load(xi, yi));
    // Noises are drawn only when used, here and in the shader; an unused one would be multiplied by 0.
    let grain = if p.grain != 0.0 {
        noise(hash::derive(p.seed.0, GRAIN), x, y, p.frame) - 0.5
    } else {
        0.0
    };
    let mut v = [0.0; 3];
    for i in 0..3 {
        let spread = lerp(a[i], a[i].min(b[i]), p.bleed);
        v[i] = spread - p.grain * grain * 2.0 * midtone(spread);
    }
    // Opaque inks, yellow first and cyan on top, each covering what is below by its coverage.
    let mut opaque = [1.0f32; 3];
    for (ink, channel) in [(2, 2), (1, 1), (0, 0)] {
        opaque = lerp3(opaque, INKS[ink], 1.0 - v[channel].clamp(0.0, 1.0));
    }
    let inked = lerp3(v, opaque, p.overprint);
    let mut paper = 1.0;
    if p.texture != 0.0 {
        paper *= 1.0 - p.texture * value_noise(hash::derive(p.seed.0, TEXTURE), x, y, 0, p.texture_scale);
    }
    if p.fibres != 0.0 {
        paper *= 1.0 - p.fibres * fibre_at(hash::derive(p.seed.0, FIBRES), x, y, p.fibre_length);
    }
    [
        inked[0] * p.paper[0] * paper,
        inked[1] * p.paper[1] * paper,
        inked[2] * p.paper[2] * paper,
        a[3],
    ]
}

/// The print look.
pub fn print(image: &Image, p: &Print, cancel: &CancelToken) -> Result<Image, Cancelled> {
    let src = Rgba::from_image(image);
    let (w, h) = (src.width(), src.height());
    let plates = pass(w, h, cancel, |x, y| plates_at(&src, p, x, y))?;
    let bled = if p.bleed != 0.0 {
        Some(blur2(&plates, p.bleed_radius, 0.0, cancel)?)
    } else {
        None
    };
    let bled = bled.as_ref().unwrap_or(&plates);
    let out = pass(w, h, cancel, |x, y| composite_at(&plates, bled, p, x, y))?;
    Ok(out.into_image(image.layout().has_alpha()))
}

#[cfg(test)]
mod tests {
    use dither_base::{Layout, Plane, Transfer};

    use super::*;

    fn chart() -> Image {
        let planes = (0..3)
            .map(|c| Plane::from_fn(16, 12, |x, y| ((x * 3 + y * 5 + c * 4) % 15) as f32 / 14.0))
            .collect();
        Image::new(Layout::Rgb, Transfer::Linear, planes).unwrap()
    }

    fn run(p: &Print) -> Image {
        print(&chart(), p, &CancelToken::never()).unwrap()
    }

    #[test]
    fn identity_changes_nothing() {
        assert_eq!(run(&Print::IDENTITY), chart());
    }

    #[test]
    fn dot_gain_darkens_midtones_most() {
        let p = Print {
            dot_gain: 0.1,
            ..Print::IDENTITY
        };
        let flat = |v| Image::new(Layout::Gray, Transfer::Linear, vec![Plane::new(2, 2, v)]).unwrap();
        let at = |v| print(&flat(v), &p, &CancelToken::never()).unwrap().planes()[0].get(0, 0);
        assert!((at(0.5) - 0.4).abs() < 1e-6);
        assert_eq!(at(1.0), 1.0);
        assert_eq!(at(0.0), 0.0);
        assert!(at(0.9) > 0.9 - 0.1);
    }

    #[test]
    fn misregistration_moves_one_plate() {
        let p = Print {
            misregister_m: [2.0, 1.0],
            ..Print::IDENTITY
        };
        let (out, src) = (run(&p), chart());
        assert_eq!(out.planes()[1].get(6, 5), src.planes()[1].get(4, 4));
        assert_eq!(out.planes()[0].get(6, 5), src.planes()[0].get(6, 5));
    }

    #[test]
    fn opaque_overprint_shows_the_top_ink() {
        // Cyan over yellow: transparent inks make green, an opaque cyan stays cyan.
        let planes = vec![Plane::new(1, 1, 0.0), Plane::new(1, 1, 1.0), Plane::new(1, 1, 0.0)];
        let green = Image::new(Layout::Rgb, Transfer::Linear, planes).unwrap();
        let p = Print {
            overprint: 1.0,
            ..Print::IDENTITY
        };
        let out = print(&green, &p, &CancelToken::never()).unwrap();
        let px: Vec<f32> = out.planes().iter().map(|pl| pl.get(0, 0)).collect();
        assert_eq!(px, [0.0, 1.0, 1.0]);
    }

    #[test]
    fn paper_texture_fibres_and_grain_are_seeded() {
        let p = Print {
            texture: 0.2,
            fibres: 0.5,
            grain: 0.4,
            seed: Seed(4),
            ..Print::IDENTITY
        };
        let a = run(&p);
        assert_eq!(a, run(&p));
        assert_ne!(a, run(&Print { seed: Seed(5), ..p }));
        // Paper only darkens.
        for (o, s) in a.planes()[0].as_slice().iter().zip(chart().planes()[0].as_slice()) {
            assert!(*o <= *s + 0.4, "{o} {s}");
        }
        let fibres: f32 = (0..64).map(|i| fibre_at(3, i % 8, i / 8, 6.0)).sum();
        assert!(fibres > 0.0);
    }

    #[test]
    fn bleed_spreads_ink_outwards() {
        let plane = Plane::from_fn(9, 9, |x, _| if x < 4 { 0.0 } else { 1.0 });
        let edge = Image::new(Layout::Gray, Transfer::Linear, vec![plane]).unwrap();
        let p = Print {
            bleed: 1.0,
            bleed_radius: 2.0,
            ..Print::IDENTITY
        };
        let out = print(&edge, &p, &CancelToken::never()).unwrap();
        assert!(out.planes()[0].get(4, 4) < 1.0);
        assert_eq!(out.planes()[0].get(2, 4), 0.0);
        assert_eq!(out.planes()[0].get(8, 4), 1.0);
    }
}
