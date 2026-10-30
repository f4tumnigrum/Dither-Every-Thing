//! Palettes made from rules rather than images: grids, harmonies and ramps.

use dither_color::{
    MAX_COLORS, Palette, Rgb8, Space, linear_to_oklab, linear_to_oklch, oklab_to_linear, oklch_to_linear,
};

use crate::Error;

/// Every combination of `levels[c]` evenly spaced sRGB values per channel, red slowest: `[6, 6, 6]`
/// is the web-safe palette, `[8, 8, 4]` the 3-3-2 one.
pub fn uniform(levels: [usize; 3]) -> Result<Palette, Error> {
    let count: usize = levels.iter().product();
    if levels.iter().any(|&n| n < 1) || count > MAX_COLORS {
        return Err(Error::Count(count));
    }
    let value = |i: usize, n: usize| {
        if n == 1 {
            0
        } else {
            ((i * 255 * 2 + n - 1) / ((n - 1) * 2)) as u8
        }
    };
    let mut colors = Vec::with_capacity(count);
    for r in 0..levels[0] {
        for g in 0..levels[1] {
            for b in 0..levels[2] {
                colors.push(Rgb8::new(value(r, levels[0]), value(g, levels[1]), value(b, levels[2])));
            }
        }
    }
    Ok(Palette::new(colors)?)
}

/// `levels` grays from black to white, evenly spaced in `space`'s tone: sRGB code values, linear
/// light, or OKLab lightness (perceptually even).
pub fn grays(levels: usize, space: Space) -> Result<Palette, Error> {
    if !(2..=MAX_COLORS).contains(&levels) {
        return Err(Error::Count(levels));
    }
    if space == Space::Srgb {
        return Ok(Palette::gray(levels));
    }
    let colors = (0..levels)
        .map(|i| {
            let t = i as f32 / (levels - 1) as f32;
            // A gray of OKLab lightness L has linear value L³.
            let y = if space == Space::Oklab { t * t * t } else { t };
            Rgb8::from_linear([y; 3])
        })
        .collect();
    Ok(Palette::new(colors)?)
}

/// Color schemes by hue angle in OKLCH, which keeps lightness and chroma even across hues.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Harmony {
    /// The base and the opposite hue.
    #[default]
    Complementary,
    /// The base between two neighbours `angle` away.
    Analogous,
    /// Three hues 120° apart.
    Triadic,
    /// The base and the two hues `angle` either side of its complement.
    SplitComplementary,
    /// Two complementary pairs `angle` apart (a rectangle on the hue wheel).
    Tetradic,
    /// Four hues 90° apart.
    Square,
}

impl Harmony {
    pub const ALL: [Harmony; 6] = [
        Harmony::Complementary,
        Harmony::Analogous,
        Harmony::Triadic,
        Harmony::SplitComplementary,
        Harmony::Tetradic,
        Harmony::Square,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Complementary => "complementary",
            Self::Analogous => "analogous",
            Self::Triadic => "triadic",
            Self::SplitComplementary => "split-complementary",
            Self::Tetradic => "tetradic",
            Self::Square => "square",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|h| h.name() == name)
    }

    /// The hue offsets from the base, in degrees.
    pub fn offsets(self, angle: f32) -> Vec<f32> {
        match self {
            Self::Complementary => vec![0.0, 180.0],
            Self::Analogous => vec![-angle, 0.0, angle],
            Self::Triadic => vec![0.0, 120.0, 240.0],
            Self::SplitComplementary => vec![0.0, 180.0 - angle, 180.0 + angle],
            Self::Tetradic => vec![0.0, angle, 180.0, 180.0 + angle],
            Self::Square => vec![0.0, 90.0, 180.0, 270.0],
        }
    }
}

fn in_gamut(rgb: [f32; 3]) -> bool {
    rgb.iter().all(|v| (-1e-4..=1.0 + 1e-4).contains(v))
}

/// The color at OKLCH `(l, c, h)`, with chroma reduced as far as needed to fit sRGB (as CSS Color 4
/// maps gamut), so the lightness and hue stay.
pub fn oklch_in_gamut([l, c, h]: [f32; 3]) -> Rgb8 {
    let l = l.clamp(0.0, 1.0);
    if in_gamut(oklch_to_linear([l, c, h])) {
        return Rgb8::from_linear(oklch_to_linear([l, c, h]));
    }
    let (mut low, mut high) = (0.0f32, c);
    for _ in 0..24 {
        let mid = 0.5 * (low + high);
        if in_gamut(oklch_to_linear([l, mid, h])) {
            low = mid;
        } else {
            high = mid;
        }
    }
    Rgb8::from_linear(oklch_to_linear([l, low, h]))
}

/// A harmony around `base`: its hue turned by each of the scheme's offsets at the base's lightness
/// and chroma, the base first.
pub fn harmony(base: Rgb8, scheme: Harmony, angle: f32) -> Palette {
    let [l, c, h] = linear_to_oklch(base.linear());
    let mut offsets = scheme.offsets(angle);
    // The base itself, exactly, in front.
    offsets.retain(|&o| o != 0.0);
    let mut colors = vec![base];
    colors.extend(offsets.into_iter().map(|o| oklch_in_gamut([l, c, h + o])));
    Palette::new(colors).expect("at most four colors")
}

/// `count` colors along `stops` (positions in `0..=1` with colors), interpolated in OKLab. Stops
/// are sorted by position; before the first and after the last the end colors hold.
pub fn ramp(stops: &[(f32, Rgb8)], count: usize) -> Result<Palette, Error> {
    if !(1..=MAX_COLORS).contains(&count) {
        return Err(Error::Count(count));
    }
    let mut stops: Vec<(f32, [f32; 3])> = stops
        .iter()
        .map(|&(t, c)| (t.clamp(0.0, 1.0), linear_to_oklab(c.linear())))
        .collect();
    if stops.is_empty() {
        return Err(Error::Count(0));
    }
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let sample = |t: f32| -> [f32; 3] {
        if t <= stops[0].0 {
            return stops[0].1;
        }
        for pair in stops.windows(2) {
            let ((a, ca), (b, cb)) = (pair[0], pair[1]);
            if t <= b {
                let u = if b > a { (t - a) / (b - a) } else { 1.0 };
                return [0, 1, 2].map(|k| ca[k] + (cb[k] - ca[k]) * u);
            }
        }
        stops[stops.len() - 1].1
    };
    let colors = (0..count)
        .map(|i| {
            let t = if count == 1 { 0.0 } else { i as f32 / (count - 1) as f32 };
            Rgb8::from_linear(oklab_to_linear(sample(t)))
        })
        .collect();
    Ok(Palette::new(colors)?)
}

/// `count` colors from evenly spaced `colors`, interpolated in OKLab.
pub fn ramp_through(colors: &[Rgb8], count: usize) -> Result<Palette, Error> {
    let n = colors.len();
    let stops: Vec<(f32, Rgb8)> = colors
        .iter()
        .enumerate()
        .map(|(i, &c)| (if n < 2 { 0.0 } else { i as f32 / (n - 1) as f32 }, c))
        .collect();
    ramp(&stops, count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_color::oklab_to_oklch;

    #[test]
    fn uniform_grids() {
        assert_eq!(uniform([6, 6, 6]).unwrap(), Palette::named("websafe").unwrap());
        let rgb332 = uniform([8, 8, 4]).unwrap();
        assert_eq!(rgb332.len(), 256);
        assert_eq!(rgb332.colors()[255], Rgb8::WHITE);
        assert_eq!(
            uniform([2, 1, 1]).unwrap().colors(),
            &[Rgb8::BLACK, Rgb8::new(255, 0, 0)]
        );
        assert_eq!(uniform([7, 7, 7]), Err(Error::Count(343)));
    }

    #[test]
    fn grays_are_even_in_their_space() {
        assert_eq!(grays(4, Space::Srgb).unwrap(), Palette::gray(4));
        let linear: Vec<u8> = grays(3, Space::Linear).unwrap().colors().iter().map(|c| c.r).collect();
        assert_eq!(linear, [0, 188, 255]);
        let oklab = grays(5, Space::Oklab).unwrap();
        for (i, c) in oklab.colors().iter().enumerate() {
            let l = linear_to_oklab(c.linear())[0];
            assert!((l - i as f32 / 4.0).abs() < 0.005, "{c}: {l}");
        }
        assert_eq!(grays(1, Space::Oklab), Err(Error::Count(1)));
    }

    #[test]
    fn harmonies_keep_lightness_and_turn_hue() {
        let base = Rgb8::new(200, 80, 60);
        let [l, _, h] = linear_to_oklch(base.linear());
        for scheme in Harmony::ALL {
            let palette = harmony(base, scheme, 30.0);
            assert_eq!(palette.colors()[0], base);
            assert_eq!(palette.len(), scheme.offsets(30.0).len(), "{scheme:?}");
            for (c, offset) in palette.colors()[1..]
                .iter()
                .zip(scheme.offsets(30.0).into_iter().filter(|&o| o != 0.0))
            {
                let [cl, cc, ch] = oklab_to_oklch(linear_to_oklab(c.linear()));
                assert!((cl - l).abs() < 0.01, "{scheme:?} {c}: lightness {cl} vs {l}");
                let turn = (ch - h - offset).rem_euclid(360.0);
                let turn = turn.min(360.0 - turn);
                assert!(cc < 0.01 || turn < 2.0, "{scheme:?} {c}: hue {ch} vs {h} + {offset}");
            }
        }
        assert_eq!(
            Harmony::from_name("split-complementary"),
            Some(Harmony::SplitComplementary)
        );
    }

    #[test]
    fn ramps_hit_their_ends_and_pass_through_oklab() {
        let ramp = ramp(&[(0.0, Rgb8::BLACK), (1.0, Rgb8::WHITE)], 5).unwrap();
        assert_eq!(ramp.colors()[0], Rgb8::BLACK);
        assert_eq!(ramp.colors()[4], Rgb8::WHITE);
        // OKLab lightness is even along the ramp.
        let lightness: Vec<f32> = ramp.colors().iter().map(|c| linear_to_oklab(c.linear())[0]).collect();
        for pair in lightness.windows(2) {
            assert!((pair[1] - pair[0] - 0.25).abs() < 0.01, "{lightness:?}");
        }
        let through = ramp_through(&[Rgb8::new(255, 0, 0), Rgb8::new(0, 0, 255), Rgb8::WHITE], 3).unwrap();
        assert_eq!(
            through.colors(),
            &[Rgb8::new(255, 0, 0), Rgb8::new(0, 0, 255), Rgb8::WHITE]
        );
        assert!(super::ramp(&[], 4).is_err());
    }
}
