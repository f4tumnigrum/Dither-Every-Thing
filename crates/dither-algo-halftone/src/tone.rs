use dither_color::{Palette, Space};

/// The colors of a palette ordered by tone, for quantizing one plane of tones.
///
/// Colors with the same 16-bit tone collapse into the first of them, so every step between
/// neighbouring levels is at least one code wide.
#[derive(Debug, Clone, PartialEq)]
pub struct ToneRamp {
    tones: Vec<f32>,
    codes: Vec<u16>,
    mids: Vec<f32>,
    index: Vec<u8>,
}

/// A tone in `0..=1` as a 16-bit code, rounding to nearest.
#[inline]
pub(crate) fn code(tone: f32) -> u16 {
    (tone.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16
}

impl ToneRamp {
    /// The palette's colors by their tone in `space`.
    pub fn new(palette: &Palette, space: Space) -> Self {
        let tones: Vec<f32> = palette
            .colors()
            .iter()
            .map(|c| space.tone_of_luminance_exact(dither_color::luminance(c.linear())))
            .collect();
        Self::from_tones(&tones)
    }

    /// From one tone per palette index.
    ///
    /// # Panics
    /// If `tones` is empty or longer than 256.
    pub fn from_tones(tones: &[f32]) -> Self {
        assert!((1..=256).contains(&tones.len()), "{} tones", tones.len());
        let mut order: Vec<usize> = (0..tones.len()).collect();
        order.sort_by(|&a, &b| code(tones[a]).cmp(&code(tones[b])).then(a.cmp(&b)));
        order.dedup_by_key(|&mut i| code(tones[i]));
        let tones_sorted: Vec<f32> = order.iter().map(|&i| tones[i].clamp(0.0, 1.0)).collect();
        let mids = tones_sorted.windows(2).map(|w| (w[0] + w[1]) * 0.5).collect();
        Self {
            codes: order.iter().map(|&i| code(tones[i])).collect(),
            index: order.iter().map(|&i| i as u8).collect(),
            tones: tones_sorted,
            mids,
        }
    }

    /// Distinct levels.
    pub fn len(&self) -> usize {
        self.tones.len()
    }

    /// Always false: a ramp has at least one level.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// The tone of `level`, darkest first.
    pub fn tone(&self, level: usize) -> f32 {
        self.tones[level]
    }

    /// The palette index of `level`.
    pub fn palette_index(&self, level: usize) -> u8 {
        self.index[level]
    }

    /// The level whose tone is closest to `tone`. Exactly halfway goes up.
    #[inline]
    pub fn nearest(&self, tone: f32) -> usize {
        match self.mids.len() {
            0 => 0,
            1 => usize::from(tone >= self.mids[0]),
            // Counting beats a binary search on short ramps: no branches to mispredict.
            2..=15 => self.mids.iter().map(|&mid| usize::from(tone >= mid)).sum(),
            _ => self.mids.partition_point(|&mid| tone >= mid),
        }
    }

    /// Whether a 16-bit tone is at or beyond the darkest or lightest level.
    #[inline]
    pub(crate) fn at_end(&self, value: u16) -> bool {
        value <= self.codes[0] || value >= self.codes[self.codes.len() - 1]
    }

    /// Between which levels a 16-bit tone falls, and how far along: `(level, fraction)` with
    /// `fraction` in `0..65536` scaled to `u16`. At or past the ends the fraction is 0.
    #[inline]
    pub(crate) fn locate(&self, value: u16) -> (usize, u16) {
        let last = self.codes.len() - 1;
        if value <= self.codes[0] {
            return (0, 0);
        }
        if value >= self.codes[last] {
            return (last, 0);
        }
        let level = if last <= 8 {
            let mut k = 0;
            while self.codes[k + 1] <= value {
                k += 1;
            }
            k
        } else {
            self.codes.partition_point(|&c| c <= value) - 1
        };
        let (low, high) = (u32::from(self.codes[level]), u32::from(self.codes[level + 1]));
        // value < high, so the fraction is below 65536.
        let fraction = ((u32::from(value) - low) << 16) / (high - low);
        (level, fraction as u16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_and_collapses() {
        let ramp = ToneRamp::from_tones(&[1.0, 0.0, 0.5, 0.5]);
        assert_eq!(ramp.len(), 3);
        assert_eq!((0..3).map(|l| ramp.palette_index(l)).collect::<Vec<_>>(), [1, 2, 0]);
        assert_eq!(ramp.nearest(0.24), 0);
        assert_eq!(ramp.nearest(0.25), 1);
        assert_eq!(ramp.nearest(0.9), 2);
    }

    #[test]
    fn locate_fractions() {
        let ramp = ToneRamp::from_tones(&[0.0, 1.0]);
        assert_eq!(ramp.locate(0), (0, 0));
        assert_eq!(ramp.locate(65535), (1, 0));
        assert_eq!(ramp.locate(32768).0, 0);
        assert_eq!(ramp.locate(32768).1, 32768);
    }

    #[test]
    fn duotone_from_a_palette() {
        let palette = Palette::named("#1a1c2c,#f4f4f4").unwrap();
        let ramp = ToneRamp::new(&palette, Space::Srgb);
        assert_eq!(ramp.len(), 2);
        assert!(ramp.tone(0) < 0.15 && ramp.tone(1) > 0.9);
    }
}
