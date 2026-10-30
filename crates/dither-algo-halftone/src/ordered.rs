use dither_base::par::{BAND_ROWS, try_for_each_band};
use dither_base::{CancelToken, Cancelled, Plane};
use dither_color::{Nearest, Space};

use crate::map::MapRun;
use crate::tone::{ToneRamp, code};

/// Ordered dithering of tones. All arithmetic is on 16-bit codes, so results are exact everywhere.
pub(crate) struct Tone<'a> {
    pub input: &'a Plane<f32>,
    pub ramp: &'a ToneRamp,
    pub origin: [u32; 2],
    pub cancel: &'a CancelToken,
    /// Read thresholds as triangular noise from −1 to +1 level added before rounding (TPDF
    /// dither), rather than as where to split between two levels.
    pub wide: bool,
}

impl MapRun<Result<Plane<u8>, Cancelled>> for Tone<'_> {
    fn run(self, threshold: impl Fn(u32, u32) -> u16 + Sync) -> Result<Plane<u8>, Cancelled> {
        let Self {
            input,
            ramp,
            origin: [ox, oy],
            cancel,
            wide,
        } = self;
        let width = input.width() as usize;
        let last = ramp.len() as i32 - 1;
        let mut out = Plane::new(input.width(), input.height(), 0u8);
        try_for_each_band(out.as_mut_slice(), width, BAND_ROWS, |first, band| {
            cancel.check()?;
            for (i, row) in band.chunks_mut(width).enumerate() {
                let y = (first + i) as u32;
                let ty = y.wrapping_add(oy);
                for (x, (out, &tone)) in row.iter_mut().zip(input.row(y)).enumerate() {
                    let c = code(tone);
                    let (level, fraction) = ramp.locate(c);
                    let t = threshold((x as u32).wrapping_add(ox), ty);
                    let level = if wide {
                        // Noise n = 2t − 1 in (−1, 1) levels; round(fraction + n), in 1/65536 of a
                        // level. The ends of the ramp stay exact, so black and white take no dots.
                        if ramp.at_end(c) {
                            level
                        } else {
                            let total = i32::from(fraction) + 2 * i32::from(t) - 32768;
                            (level as i32 + total.div_euclid(65536)).clamp(0, last) as usize
                        }
                    } else {
                        level + usize::from(fraction > t)
                    };
                    *out = ramp.palette_index(level);
                }
            }
            Ok(())
        })?;
        Ok(out)
    }
}

/// Ordered dithering of colors: offset each pixel by its threshold, then take the nearest color.
pub(crate) struct Color<'a> {
    pub input: [&'a Plane<f32>; 3],
    pub nearest: &'a Nearest,
    /// How far thresholds move a color, from the lowest threshold to the highest.
    pub spread: f32,
    pub origin: [u32; 2],
    pub cancel: &'a CancelToken,
}

impl MapRun<Result<Plane<u8>, Cancelled>> for Color<'_> {
    fn run(self, threshold: impl Fn(u32, u32) -> u16 + Sync) -> Result<Plane<u8>, Cancelled> {
        let Self {
            input: [a, b, c],
            nearest,
            spread,
            origin: [ox, oy],
            cancel,
        } = self;
        // In OKLab only lightness moves; in RGB spaces all three channels move along the gray axis.
        let chroma = if nearest.space() == Space::Oklab { 0.0 } else { 1.0 };
        let width = a.width() as usize;
        let mut out = Plane::new(a.width(), a.height(), 0u8);
        try_for_each_band(out.as_mut_slice(), width, BAND_ROWS, |first, band| {
            cancel.check()?;
            for (i, row) in band.chunks_mut(width).enumerate() {
                let y = (first + i) as u32;
                let ty = y.wrapping_add(oy);
                let (ra, rb, rc) = (a.row(y), b.row(y), c.row(y));
                for (x, out) in row.iter_mut().enumerate() {
                    let t = f32::from(threshold((x as u32).wrapping_add(ox), ty));
                    let offset = (t / 65536.0 - 0.5) * spread;
                    let color = [ra[x] + offset, rb[x] + offset * chroma, rc[x] + offset * chroma];
                    *out = nearest.find(color) as u8;
                }
            }
            Ok(())
        })?;
        Ok(out)
    }
}
