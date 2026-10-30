//! A cathode-ray tube (§9.7): curvature, convergence error, scanlines, aperture-grille, slot and
//! shadow masks, bloom, vignette, interference and phosphor persistence. `shaders/crt.wgsl`.
//!
//! Passes, the same on the CPU and the GPU:
//! 1. `beam`: where the electron beams land, through the curved glass and with each gun a little
//!    off (convergence error).
//! 2. `blur.wgsl` along x then y with the bloom threshold, when bloom is on.
//! 3. `composite`: scanlines, the mask, bloom, brightness, vignette and interference.
//! 4. `persist`: the phosphors' afterglow, from the previous output.

use dither_base::{CancelToken, Cancelled, Image};

use crate::blur::blur2;
use crate::pixel::{Px, Rgba, centred, fract, lerp, noise, pass, smooth};
use crate::temporal::{History, persist};
use crate::uniform::Seed;

crate::choice! {
    /// The pattern of phosphors on the screen.
    pub enum Mask as "MASK" {
        None = "none",
        /// Vertical stripes of red, green and blue (Trinitron).
        ApertureGrille = "aperture-grille",
        /// Stripes broken into slots, staggered between neighbouring triads.
        Slot = "slot",
        /// Dots in triads, every other row offset by half a triad (delta-gun tubes).
        Shadow = "shadow",
    }
}

crate::uniform! {
    pub struct Crt as "CrtParams" {
        /// Barrel distortion of the glass; 0 is flat.
        pub curvature: f32,
        /// How far the red beam lands from the green, in pixels; blue lands the opposite way.
        pub convergence: [f32; 2],
        /// How dark the gaps between scanlines get, 0 to 1.
        pub scanlines: f32,
        /// Scanline spacing in pixels.
        pub scanline_period: f32,
        pub mask: Mask,
        /// How much the mask darkens the channels a phosphor does not emit, 0 to 1.
        pub mask_strength: f32,
        /// Pixels per phosphor.
        pub mask_scale: u32,
        /// How much of the blurred highlights to add back.
        pub bloom: f32,
        pub bloom_radius: f32,
        pub bloom_threshold: f32,
        /// A gain after the mask, to make up for the light it takes.
        pub brightness: f32,
        /// Darkening towards the corners, 0 to 1.
        pub vignette: f32,
        /// Depth of the rolling hum bars, 0 to 1.
        pub interference: f32,
        /// Height of one hum bar in pixels.
        pub interference_period: f32,
        /// Hum bars rolled per frame.
        pub interference_speed: f32,
        /// Amplitude of the snow.
        pub noise: f32,
        /// What the phosphors keep of the previous frame, 0 to 1.
        pub persistence: f32,
        pub seed: Seed,
        pub frame: u32,
    }
}

impl Crt {
    /// Changes nothing.
    pub const IDENTITY: Self = Self {
        curvature: 0.0,
        convergence: [0.0; 2],
        scanlines: 0.0,
        scanline_period: 3.0,
        mask: Mask::None,
        mask_strength: 0.0,
        mask_scale: 1,
        bloom: 0.0,
        bloom_radius: 0.0,
        bloom_threshold: 0.0,
        brightness: 1.0,
        vignette: 0.0,
        interference: 0.0,
        interference_period: 64.0,
        interference_speed: 0.0,
        noise: 0.0,
        persistence: 0.0,
        seed: Seed(0),
        frame: 0,
    };
}

/// Pass 1 at one pixel.
pub fn beam_at(src: &Rgba, p: &Crt, x: u32, y: u32) -> Px {
    let (w, h) = (src.width() as f32, src.height() as f32);
    let [u, v] = centred(x, y, src.width(), src.height());
    let sx = x as f32 + u * v * v * p.curvature * w * 0.5;
    let sy = y as f32 + v * u * u * p.curvature * h * 0.5;
    if sx < -0.5 || sx > w - 0.5 || sy < -0.5 || sy > h - 0.5 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let [cx, cy] = p.convergence;
    let green = src.bilinear(sx, sy);
    let red = src.bilinear(sx + cx, sy + cy)[0];
    let blue = src.bilinear(sx - cx, sy - cy)[2];
    [red, green[1], blue, green[3]]
}

/// The mask's transmission for each channel at a pixel, before `mask_strength`.
pub fn mask_at(mask: Mask, scale: u32, x: u32, y: u32) -> [f32; 3] {
    let scale = scale.max(1);
    let (mx, my) = (x / scale, y / scale);
    let lit = match mask {
        Mask::None => return [1.0; 3],
        Mask::ApertureGrille => mx % 3,
        Mask::Slot => {
            // Slots four phosphors tall with a dark row between, odd triads shifted by half a slot.
            if (my + (mx / 3) % 2 * 2) % 4 == 3 {
                return [0.0; 3];
            }
            mx % 3
        }
        Mask::Shadow => (mx + 3 * (my % 2)) % 6 / 2,
    };
    let mut out = [0.0; 3];
    out[lit as usize] = 1.0;
    out
}

/// Pass 3 at one pixel: `beam` is the output of pass 1, `bloom` of pass 2 (none when bloom is off).
pub fn composite_at(beam: &Rgba, bloom: Option<&Rgba>, p: &Crt, x: u32, y: u32) -> Px {
    let c = beam.load(x as i32, y as i32);
    let b = bloom.map_or([0.0; 4], |b| b.load(x as i32, y as i32));

    let phase = fract(y as f32 / p.scanline_period.max(1.0));
    let scan = 1.0 - p.scanlines * smooth((2.0 * phase - 1.0).abs());
    let mask = mask_at(p.mask, p.mask_scale, x, y);

    let [u, v] = centred(x, y, beam.width(), beam.height());
    let q = (u * u + v * v) * 0.5;
    let vignette = 1.0 - p.vignette * q * q;

    let hum_phase = fract(y as f32 / p.interference_period.max(1.0) - fract(p.frame as f32 * p.interference_speed));
    let hum = 1.0 + p.interference * (smooth(1.0 - (2.0 * hum_phase - 1.0).abs()) - 0.5);
    let snow = p.noise * (noise(p.seed.0, x, y, p.frame) - 0.5);

    let gain = p.brightness * vignette * hum;
    let mut out = [0.0; 4];
    for i in 0..3 {
        let lit = c[i] * scan * lerp(1.0, mask[i], p.mask_strength) + p.bloom * b[i];
        out[i] = lit * gain + snow;
    }
    out[3] = c[3];
    out
}

/// The whole tube for one frame. `history` holds the previous output for persistence; pass the
/// same one with each following frame, or a new one after a seek.
pub fn crt(image: &Image, p: &Crt, history: &mut History, cancel: &CancelToken) -> Result<Image, Cancelled> {
    let src = Rgba::from_image(image);
    let (w, h) = (src.width(), src.height());
    let beam = pass(w, h, cancel, |x, y| beam_at(&src, p, x, y))?;
    let bloom = if p.bloom != 0.0 {
        Some(blur2(&beam, p.bloom_radius, p.bloom_threshold, cancel)?)
    } else {
        None
    };
    let lit = pass(w, h, cancel, |x, y| composite_at(&beam, bloom.as_ref(), p, x, y))?;
    let shown = persist(&lit, history.last(), p.persistence, cancel)?;
    Ok(history.show(shown, image.layout().has_alpha()))
}

#[cfg(test)]
mod tests {
    use dither_base::{Layout, Plane, Transfer};

    use super::*;

    fn chart(w: u32, h: u32) -> Image {
        let planes = (0..3)
            .map(|c| Plane::from_fn(w, h, |x, y| ((x * 5 + y * 3 + c * 7) % 17) as f32 / 16.0))
            .collect();
        Image::new(Layout::Rgb, Transfer::Linear, planes).unwrap()
    }

    fn run(p: &Crt) -> Image {
        crt(&chart(24, 18), p, &mut History::new(), &CancelToken::never()).unwrap()
    }

    #[test]
    fn identity_changes_nothing() {
        assert_eq!(run(&Crt::IDENTITY), chart(24, 18));
    }

    #[test]
    fn masks_light_one_channel_per_phosphor() {
        for mask in [Mask::ApertureGrille, Mask::Slot, Mask::Shadow] {
            for y in 0..8 {
                for x in 0..12 {
                    let m = mask_at(mask, 1, x, y);
                    assert!(m.iter().sum::<f32>() <= 1.0, "{mask:?}");
                }
            }
            // Every channel is lit somewhere in a tile.
            let lit = (0..36).flat_map(|i| {
                let m = mask_at(mask, 1, i % 6, i / 6);
                (0..3).filter(move |&c| m[c] > 0.0)
            });
            assert_eq!(lit.collect::<std::collections::BTreeSet<_>>().len(), 3, "{mask:?}");
        }
        assert_eq!(mask_at(Mask::ApertureGrille, 2, 2, 0), [0.0, 1.0, 0.0]);
    }

    #[test]
    fn scanlines_darken_the_gaps() {
        let white = Image::new(Layout::Gray, Transfer::Linear, vec![Plane::new(8, 8, 1.0)]).unwrap();
        let p = Crt {
            scanlines: 1.0,
            scanline_period: 4.0,
            ..Crt::IDENTITY
        };
        let out = crt(&white, &p, &mut History::new(), &CancelToken::never()).unwrap();
        let g = &out.planes()[1];
        assert_eq!(g.get(3, 0), 0.0);
        assert_eq!(g.get(3, 2), 1.0);
        assert_eq!(g.get(3, 4), 0.0);
    }

    #[test]
    fn curvature_blackens_the_corners_only() {
        let p = Crt {
            curvature: 0.3,
            ..Crt::IDENTITY
        };
        let out = crt(&chart(25, 19), &p, &mut History::new(), &CancelToken::never()).unwrap();
        assert_eq!(out.planes()[0].get(0, 0), 0.0);
        // The centre pixel of an odd-sized image does not move.
        assert_eq!(out.planes()[1].get(12, 9), chart(25, 19).planes()[1].get(12, 9));
    }

    #[test]
    fn convergence_moves_red_and_blue_apart() {
        let p = Crt {
            convergence: [2.0, 0.0],
            ..Crt::IDENTITY
        };
        let out = run(&p);
        let src = chart(24, 18);
        assert_eq!(out.planes()[0].get(5, 5), src.planes()[0].get(7, 5));
        assert_eq!(out.planes()[2].get(5, 5), src.planes()[2].get(3, 5));
        assert_eq!(out.planes()[1].get(5, 5), src.planes()[1].get(5, 5));
    }

    #[test]
    fn snow_is_seeded() {
        let p = Crt {
            noise: 0.2,
            seed: Seed(9),
            frame: 3,
            ..Crt::IDENTITY
        };
        assert_eq!(run(&p), run(&p));
        assert_ne!(run(&p), run(&Crt { frame: 4, ..p }));
        assert_ne!(run(&p), run(&Crt { seed: Seed(10), ..p }));
    }

    #[test]
    fn bloom_brightens_around_highlights() {
        let plane = Plane::from_fn(16, 16, |x, y| if (x, y) == (8, 8) { 1.0 } else { 0.0 });
        let spot = Image::new(Layout::Gray, Transfer::Linear, vec![plane]).unwrap();
        let p = Crt {
            bloom: 1.0,
            bloom_radius: 3.0,
            bloom_threshold: 0.5,
            ..Crt::IDENTITY
        };
        let out = crt(&spot, &p, &mut History::new(), &CancelToken::never()).unwrap();
        assert!(out.planes()[0].get(10, 8) > 0.0);
        assert_eq!(out.planes()[0].get(0, 0), 0.0);
    }
}
