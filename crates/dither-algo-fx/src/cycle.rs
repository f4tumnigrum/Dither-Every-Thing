//! Palette cycling (§9.7), as Mark Ferrari animated his scenes in the late 1980s: ranges of the
//! palette rotate over time while the indices stay put, so water flows and fire flickers at no
//! cost but a new palette. `shaders/palette.wgsl` applies the same rotation per index.

use dither_color::{Indexed, Palette, Rgb8};

use crate::pixel::lerp3;

/// The most ranges one palette cycles; the shader's uniform holds this many.
pub const MAX_RANGES: usize = 16;

/// Part of the palette that rotates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Range {
    /// The first and last index of the range, inclusive. Reversed bounds are swapped.
    pub first: u8,
    pub last: u8,
    /// Steps per second; each step moves every colour one index up the range, the last wrapping to
    /// the first. Negative speeds run down.
    pub speed: f64,
    /// Fade between steps instead of jumping, as Deluxe Paint's smooth cycling did.
    pub blend: bool,
}

impl Range {
    /// The range clipped to a palette of `len` colours, as `(first, length)`; `None` if nothing of it
    /// is in the palette or it has one colour.
    fn span(&self, len: usize) -> Option<(usize, usize)> {
        let (a, b) = (
            usize::from(self.first.min(self.last)),
            usize::from(self.first.max(self.last)),
        );
        let b = b.min(len.checked_sub(1)?);
        (b > a).then_some((a, b - a + 1))
    }

    /// Seconds until the range is back where it started; infinite when it does not move.
    pub fn period(&self, len: usize) -> f64 {
        match self.span(len) {
            Some((_, n)) if self.speed != 0.0 => n as f64 / self.speed.abs(),
            _ => f64::INFINITY,
        }
    }

    /// How far the range has turned at `t` seconds: whole steps in `0..length` and the fraction
    /// towards the next. Positions within 1e-9 of a whole step count as that step, so `t` at a
    /// whole number of periods is exactly the start despite rounding in `t · speed`.
    pub fn phase(&self, len: usize, t: f64) -> Option<(usize, usize, u32, f32)> {
        let (first, n) = self.span(len)?;
        let position = (t * self.speed).rem_euclid(n as f64);
        let near = position.round();
        let position = if (position - near).abs() < 1e-9 { near } else { position };
        let whole = position.floor();
        let fraction = if self.blend { (position - whole) as f32 } else { 0.0 };
        Some((first, n, whole as u32 % n as u32, fraction))
    }
}

/// The palette index whose colour index `i` shows after a range turned `shift` steps. Each index
/// belongs to the first range that holds it; ranges after that do not move it.
pub fn source_index(i: usize, phases: &[(usize, usize, u32, f32)]) -> (usize, Option<(usize, f32)>) {
    for &(first, n, shift, fraction) in phases {
        if (first..first + n).contains(&i) {
            let k = i - first;
            let from = first + (k + n - shift as usize) % n;
            // While fading, the colour moves towards the one a step behind.
            let next = first + (k + 2 * n - shift as usize - 1) % n;
            return (from, (fraction > 0.0).then_some((next, fraction)));
        }
    }
    (i, None)
}

/// `palette` with `ranges` turned to time `t` seconds. At `t = 0`, and at any whole number of
/// every range's period, it is `palette` unchanged. Blended steps mix in linear light and round to
/// the nearest 8-bit colour.
pub fn cycle(palette: &Palette, ranges: &[Range], t: f64) -> Palette {
    let len = palette.len();
    let phases: Vec<_> = ranges.iter().filter_map(|r| r.phase(len, t)).collect();
    let colors = palette.colors();
    let cycled = (0..len)
        .map(|i| match source_index(i, &phases) {
            (from, None) => colors[from],
            (from, Some((next, fraction))) => {
                Rgb8::from_linear(lerp3(colors[from].linear(), colors[next].linear(), fraction))
            }
        })
        .collect();
    Palette::new(cycled).expect("as many colours as before")
}

/// An indexed image with its palette cycled to `t`; the indices are the same.
pub fn cycle_indexed(image: &Indexed, ranges: &[Range], t: f64) -> Indexed {
    Indexed::new(image.indices().clone(), cycle(image.palette(), ranges, t))
}

/// When all `ranges` are back at the start together: the least common multiple of their periods,
/// if they have one in whole milliseconds; `None` if nothing moves or there is no common period.
pub fn common_period(ranges: &[Range], len: usize) -> Option<f64> {
    let mut lcm: Option<u64> = None;
    for range in ranges {
        let period = range.period(len);
        if !period.is_finite() {
            continue;
        }
        let ms = (period * 1000.0).round();
        if ms < 1.0 || (period * 1000.0 - ms).abs() > 1e-6 {
            return None;
        }
        let ms = ms as u64;
        lcm = Some(match lcm {
            None => ms,
            Some(l) => l / gcd(l, ms) * ms,
        });
    }
    lcm.map(|ms| ms as f64 / 1000.0)
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// Ranges written as text, comma-separated: `low-high:speed`, such as `16-31:4, 32-47:-2.5`. A
/// range without `:speed` turns one step per second. At most [`MAX_RANGES`].
pub fn parse_ranges(text: &str, blend: bool) -> Result<Vec<Range>, String> {
    let ranges: Vec<Range> = text
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| {
            let (span, speed) = item.split_once(':').unwrap_or((item, "1"));
            let (first, last) = span
                .split_once('-')
                .ok_or_else(|| format!("{item:?}: expected low-high"))?;
            let index = |s: &str| {
                s.trim()
                    .parse::<u8>()
                    .map_err(|_| format!("{item:?}: {s:?} is not an index from 0 to 255"))
            };
            let speed: f64 = speed
                .trim()
                .parse()
                .ok()
                .filter(|v: &f64| v.is_finite())
                .ok_or_else(|| format!("{item:?}: {speed:?} is not a speed"))?;
            Ok(Range {
                first: index(first)?,
                last: index(last)?,
                speed,
                blend,
            })
        })
        .collect::<Result<_, String>>()?;
    if ranges.len() > MAX_RANGES {
        return Err(format!("{} ranges; at most {MAX_RANGES} cycle at once", ranges.len()));
    }
    Ok(ranges)
}

crate::uniform! {
    /// `PaletteParams` of `shaders/palette.wgsl`: indices to colours through a palette texture
    /// (`N × 1`, linear light), with the cycling already turned to the frame's time.
    pub struct PaletteMap as "PaletteParams" {
        pub colors: u32,
        /// Ranges in use in `cycle`.
        pub ranges: u32,
        /// Each index becomes `scale × scale` output pixels.
        pub scale: u32,
        /// Per range: first index, length, steps turned, and the fraction towards the next step
        /// as `f32` bits.
        pub cycle: [[u32; 4]; 16],
    }
}

impl PaletteMap {
    /// The uniform for a palette of `colors` colours with `ranges` turned to `t` seconds.
    pub fn new(colors: usize, ranges: &[Range], t: f64, scale: u32) -> Self {
        let mut cycle = [[0u32; 4]; MAX_RANGES];
        let mut used = 0;
        for phase in ranges.iter().filter_map(|r| r.phase(colors, t)).take(MAX_RANGES) {
            let (first, n, shift, fraction) = phase;
            cycle[used] = [first as u32, n as u32, shift, fraction.to_bits()];
            used += 1;
        }
        Self {
            colors: colors as u32,
            ranges: used as u32,
            scale: scale.max(1),
            cycle,
        }
    }

    /// `fs_map` at output pixel `(x, y)`: the linear-light colour of the index under it. Unlike
    /// [`cycle`] a blended step is not rounded to 8 bits.
    pub fn map_at(&self, indices: &dither_base::Plane<u8>, linear: &[[f32; 3]], x: u32, y: u32) -> [f32; 3] {
        let scale = self.scale.max(1);
        let i = usize::from(indices.get(x / scale, y / scale));
        let phases: Vec<(usize, usize, u32, f32)> = self.cycle[..self.ranges as usize]
            .iter()
            .map(|&[first, n, shift, fraction]| (first as usize, n as usize, shift, f32::from_bits(fraction)))
            .collect();
        match source_index(i, &phases) {
            (from, None) => linear[from],
            (from, Some((next, fraction))) => lerp3(linear[from], linear[next], fraction),
        }
    }
}

#[cfg(test)]
mod tests {
    use dither_base::Plane;

    use super::*;

    fn ramp() -> Palette {
        Palette::gray(8)
    }

    fn range(first: u8, last: u8, speed: f64) -> Range {
        Range {
            first,
            last,
            speed,
            blend: false,
        }
    }

    #[test]
    fn identity_at_zero_and_after_a_period() {
        let ranges = [range(1, 4, 2.0), range(5, 7, -1.5)];
        let palette = ramp();
        assert_eq!(cycle(&palette, &ranges, 0.0), palette);
        let period = common_period(&ranges, palette.len()).unwrap();
        assert_eq!(period, 2.0);
        assert_eq!(cycle(&palette, &ranges, period), palette);
        assert_eq!(cycle(&palette, &ranges, 3.0 * period), palette);
        assert_ne!(cycle(&palette, &ranges, 0.5), palette);
    }

    #[test]
    fn colours_move_up_the_range() {
        let palette = ramp();
        let out = cycle(&palette, &[range(2, 5, 1.0)], 1.0);
        let c = palette.colors();
        assert_eq!(out.colors(), &[c[0], c[1], c[5], c[2], c[3], c[4], c[6], c[7]]);
        let down = cycle(&palette, &[range(2, 5, -1.0)], 1.0);
        assert_eq!(down.colors()[2..6], [c[3], c[4], c[5], c[2]]);
    }

    #[test]
    fn indices_stay_and_ranges_clip() {
        let indices = Plane::from_fn(4, 2, |x, y| (x + y * 4) as u8);
        let image = Indexed::new(indices.clone(), ramp());
        let out = cycle_indexed(&image, &[range(6, 200, 1.0)], 0.5);
        assert_eq!(out.indices(), &indices);
        // 6..=7 clipped to the palette; half a step without blending changes nothing.
        assert_eq!(out.palette(), image.palette());
        let out = cycle_indexed(&image, &[range(6, 200, 1.0)], 1.0);
        assert_eq!(out.palette().colors()[6], ramp().colors()[7]);
    }

    #[test]
    fn parses_ranges() {
        let ranges = parse_ranges("16-31:4, 40-32:-2.5,1-2", true).unwrap();
        assert_eq!(ranges.len(), 3);
        assert_eq!((ranges[1].first, ranges[1].last, ranges[1].speed), (40, 32, -2.5));
        assert_eq!(ranges[2].speed, 1.0);
        assert!(ranges.iter().all(|r| r.blend));
        assert!(parse_ranges("", false).unwrap().is_empty());
        assert!(parse_ranges("3", false).is_err());
        assert!(parse_ranges("1-300", false).is_err());
        assert!(parse_ranges("1-3:fast", false).is_err());
    }

    #[test]
    fn the_shader_uniform_maps_like_the_cycled_palette() {
        let palette = Palette::named("pico-8").unwrap();
        let ranges = [range(1, 6, 3.0), range(8, 15, -1.0)];
        let indices = Plane::from_fn(16, 1, |x, _| x as u8);
        for t in [0.0, 0.4, 1.0, 2.7] {
            let map = PaletteMap::new(palette.len(), &ranges, t, 2);
            let linear: Vec<[f32; 3]> = palette.colors().iter().map(|c| c.linear()).collect();
            let cycled = cycle(&palette, &ranges, t);
            for x in 0..32 {
                assert_eq!(
                    map.map_at(&indices, &linear, x, 1),
                    cycled.colors()[x as usize / 2].linear()
                );
            }
        }
    }

    #[test]
    fn blending_fades_between_steps() {
        let palette = Palette::named("#000000,#ffffff").unwrap();
        let fade = Range {
            blend: true,
            ..range(0, 1, 1.0)
        };
        let half = cycle(&palette, &[fade], 0.5);
        let gray = Rgb8::from_linear([0.5; 3]);
        assert_eq!(half.colors(), &[gray, gray]);
        assert_eq!(cycle(&palette, &[fade], 2.0), palette);
    }
}
