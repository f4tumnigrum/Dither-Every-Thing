//! The GPU's side of ordered dithering and palette quantization: the uniforms of
//! `shaders/ordered.wgsl` (tones), `shaders/ordered_color.wgsl` (colours) and
//! `shaders/nearest.wgsl`, built from the same values `dither_algo_halftone::dither` takes, and a
//! per-pixel mirror of each shader that the tests hold to `dither` bit for bit.
//!
//! The tone path is exact everywhere: tones become 16-bit codes on the CPU ([`codes`]), uploaded as
//! an `r16uint` texture, and from there the shader does integer arithmetic only (§8.3). The colour
//! path offsets colours by the threshold in `f32` and searches by squared distance, so it agrees
//! with the CPU except where a GPU fuses a multiply and an add and a pixel sits on the boundary
//! between two colours.

use dither_algo_halftone::{Map, Matrix, ToneRamp};
use dither_base::{Plane, hash};
use dither_color::{Nearest, Space};

use crate::uniform::Seed;

crate::choice! {
    /// Where thresholds come from, as [`Map`].
    pub enum MapKind as "MAP" {
        Constant = "constant",
        Matrix = "matrix",
        WhiteNoise = "white-noise",
        Ign = "ign",
    }
}

crate::choice! {
    /// A colour space, as [`Space`].
    pub enum ColorSpace as "SPACE" {
        Linear = "linear",
        Srgb = "srgb",
        Oklab = "oklab",
    }
}

impl From<Space> for ColorSpace {
    fn from(space: Space) -> Self {
        match space {
            Space::Linear => Self::Linear,
            Space::Srgb => Self::Srgb,
            Space::Oklab => Self::Oklab,
        }
    }
}

/// The most palette colours the uniform's ramp holds.
pub const MAX_LEVELS: usize = 256;

crate::uniform! {
    /// `OrderedParams`, shared by both ordered shaders. The threshold tile of [`MapKind::Matrix`]
    /// is a separate `r32uint` texture, [`matrix_texels`]; the palette of the colour path is an
    /// `N × 1` texture of [`Nearest::coords`].
    pub struct Ordered as "OrderedParams" {
        pub map: MapKind,
        /// The threshold of [`MapKind::Constant`].
        pub constant: u32,
        pub frame: u32,
        /// Distinct tone levels (tone path).
        pub levels: u32,
        pub seed: Seed,
        /// Where the image sits in the whole, so tiles match the whole.
        pub origin: [u32; 2],
        /// How far thresholds move a colour (colour path).
        pub spread: f32,
        /// 0 in OKLab, where only lightness moves; 1 in RGB spaces.
        pub chroma: f32,
        /// Palette colours (colour path).
        pub colors: u32,
        /// Level `l` in component `l % 4` of element `l / 4`: its 16-bit code, and its palette
        /// index shifted up 16 bits (tone path).
        pub ramp: [[u32; 4]; 64],
    }
}

/// A tone in `0..=1` as a 16-bit code, rounding to nearest, as `dither_algo_halftone` does.
#[inline]
pub fn code(tone: f32) -> u16 {
    (tone.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16
}

/// A plane of tones as the 16-bit codes `ordered.wgsl` reads, an `r16uint` texture.
pub fn codes(tones: &Plane<f32>) -> Plane<u16> {
    tones.map(code)
}

/// The constants of interleaved gradient noise (Jimenez, 2014) as `dither_algo_halftone` uses them:
/// x and y weights, the outer scale and the per-frame shift.
pub const IGN: [f32; 4] = [0.067_110_56, 0.005_837_15, 52.982_918, 5.588_238];

/// Interleaved gradient noise as a 16-bit threshold, as `shaders/threshold.wgsl` computes it.
pub fn ign(x: u32, y: u32, frame: u32) -> u32 {
    let shift = IGN[3] * (frame % 64) as f32;
    let (x, y) = (x as f32 + shift, y as f32 + shift);
    let inner = IGN[0] * x + IGN[1] * y;
    let outer = IGN[2] * (inner - inner.floor());
    ((outer - outer.floor()) * 65536.0) as u32
}

/// The thresholds of a matrix map as the `r32uint` texture the ordered shaders read:
/// `(width, height, texels)`.
/// Other maps need no texture (bind a 1 × 1 one).
pub fn matrix_texels(map: &Map) -> Option<(u32, u32, Vec<u32>)> {
    match map {
        Map::Matrix(m) => Some((
            m.width(),
            m.height(),
            m.thresholds().iter().map(|&t| u32::from(t)).collect(),
        )),
        _ => None,
    }
}

impl Ordered {
    fn base(map: &Map, origin: [u32; 2]) -> Self {
        let (kind, constant, seed, frame) = match *map {
            Map::Constant(t) => (MapKind::Constant, u32::from(t), 0, 0),
            Map::Matrix(_) => (MapKind::Matrix, 0, 0, 0),
            Map::WhiteNoise { seed, frame } => (MapKind::WhiteNoise, 0, seed, frame),
            Map::Ign { frame } => (MapKind::Ign, 0, 0, frame),
        };
        Self {
            map: kind,
            constant,
            frame,
            levels: 0,
            seed: Seed(seed),
            origin,
            spread: 0.0,
            chroma: 1.0,
            colors: 0,
            ramp: [[0; 4]; 64],
        }
    }

    /// The tone path against `ramp`.
    pub fn tone(map: &Map, ramp: &ToneRamp, origin: [u32; 2]) -> Self {
        let mut out = Self::base(map, origin);
        out.levels = ramp.len() as u32;
        for level in 0..ramp.len().min(MAX_LEVELS) {
            let packed = u32::from(code(ramp.tone(level))) | u32::from(ramp.palette_index(level)) << 16;
            out.ramp[level / 4][level % 4] = packed;
        }
        out
    }

    /// The colour path against `nearest`, with `spread` as `Method::Ordered` takes it.
    pub fn color(map: &Map, nearest: &Nearest, spread: Option<f32>, origin: [u32; 2]) -> Self {
        let mut out = Self::base(map, origin);
        out.spread = spread.unwrap_or_else(|| nearest.mean_spacing());
        out.chroma = if nearest.space() == Space::Oklab { 0.0 } else { 1.0 };
        out.colors = nearest.coords().len() as u32;
        out
    }

    fn level_code(&self, level: u32) -> u32 {
        self.ramp[level as usize / 4][level as usize % 4] & 0xffff
    }

    fn level_index(&self, level: u32) -> u32 {
        self.ramp[level as usize / 4][level as usize % 4] >> 16
    }

    /// The threshold at absolute `(x, y)`, as `threshold_at` in `threshold.wgsl`.
    pub fn threshold_at(&self, matrix: Option<&Matrix>, x: u32, y: u32) -> u32 {
        match self.map {
            MapKind::Matrix => matrix.map_or(self.constant, |m| u32::from(m.at(x, y))),
            MapKind::WhiteNoise => u32::from(hash::to_u16(hash::coord(self.seed.0, x, y, self.frame))),
            MapKind::Ign => ign(x, y, self.frame),
            MapKind::Constant => self.constant,
        }
    }

    /// `ordered.wgsl` at pixel `(x, y)` with the 16-bit code `value` of its tone: the palette index.
    pub fn tone_at(&self, matrix: Option<&Matrix>, value: u16, x: u32, y: u32) -> u32 {
        let value = u32::from(value);
        let last = self.levels.saturating_sub(1);
        let (level, fraction) = if value <= self.level_code(0) {
            (0, 0)
        } else if value >= self.level_code(last) {
            (last, 0)
        } else {
            let mut k = 0;
            while self.level_code(k + 1) <= value {
                k += 1;
            }
            let (low, high) = (self.level_code(k), self.level_code(k + 1));
            (k, ((value - low) << 16) / (high - low))
        };
        let t = self.threshold_at(matrix, x.wrapping_add(self.origin[0]), y.wrapping_add(self.origin[1]));
        self.level_index(level + u32::from(fraction > t))
    }

    /// `ordered_color.wgsl` at pixel `(x, y)` with colour `c` in the palette's space: the palette
    /// index.
    pub fn color_at(&self, matrix: Option<&Matrix>, coords: &[[f32; 3]], c: [f32; 3], x: u32, y: u32) -> u32 {
        let t = self.threshold_at(matrix, x.wrapping_add(self.origin[0]), y.wrapping_add(self.origin[1]));
        let offset = (t as f32 * (1.0 / 65536.0) - 0.5) * self.spread;
        let color = [c[0] + offset, c[1] + offset * self.chroma, c[2] + offset * self.chroma];
        nearest_index(&coords[..self.colors as usize], color)
    }
}

/// The closest of `coords` to `c` by squared distance, ties to the lower index: the scan
/// `nearest_index` in `shaders/color.wgsl` runs, which [`Nearest::find`] agrees with.
pub fn nearest_index(coords: &[[f32; 3]], c: [f32; 3]) -> u32 {
    let distance = |p: &[f32; 3]| {
        let (dr, dg, db) = (c[0] - p[0], c[1] - p[1], c[2] - p[2]);
        dr * dr + dg * dg + db * db
    };
    let mut best = (0, distance(&coords[0]));
    for (i, p) in coords.iter().enumerate().skip(1) {
        let d = distance(p);
        if d < best.1 {
            best = (i as u32, d);
        }
    }
    best.0
}

crate::uniform! {
    /// `NearestParams` of `shaders/nearest.wgsl`: quantize linear-light colours to the nearest of
    /// a palette in a space, without dithering.
    pub struct NearestParams as "NearestParams" {
        pub colors: u32,
        pub space: ColorSpace,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ign_matches_the_halftone_map() {
        for frame in [0, 1, 63, 64, 200] {
            for y in (0..300).step_by(7) {
                for x in (0..300).step_by(5) {
                    assert_eq!(
                        ign(x, y, frame),
                        u32::from(Map::Ign { frame }.at(x, y)),
                        "{x} {y} {frame}"
                    );
                }
            }
        }
    }
}
