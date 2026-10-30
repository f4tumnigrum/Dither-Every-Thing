//! Operations on palettes: sorting, merging, removing near-duplicates, locking, interpolating and
//! cycling.

use dither_color::{MAX_COLORS, Metric, Palette, Rgb8, linear_to_oklch, oklab_to_linear};

use crate::Error;

/// What [`sort`] orders by, all in OKLCH.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SortKey {
    /// Around the hue wheel from red; grays first, dark to light.
    #[default]
    Hue,
    Lightness,
    Chroma,
}

impl SortKey {
    pub const ALL: [SortKey; 3] = [SortKey::Hue, SortKey::Lightness, SortKey::Chroma];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Hue => "hue",
            Self::Lightness => "lightness",
            Self::Chroma => "chroma",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.name() == name)
    }
}

/// Below this OKLCH chroma a color counts as gray and has no hue to sort by.
const GRAY_CHROMA: f32 = 0.02;

/// The order [`sort`] puts the colors in, as indices into the palette. Ties keep the palette's order.
pub fn sort_order(palette: &Palette, key: SortKey, reverse: bool) -> Vec<usize> {
    let lch: Vec<[f32; 3]> = palette.colors().iter().map(|c| linear_to_oklch(c.linear())).collect();
    let mut order: Vec<usize> = (0..palette.len()).collect();
    let value = |i: usize| -> (f32, f32) {
        let [l, c, h] = lch[i];
        match key {
            SortKey::Hue if c < GRAY_CHROMA => (-1.0, l),
            SortKey::Hue => (h, l),
            SortKey::Lightness => (l, 0.0),
            SortKey::Chroma => (c, l),
        }
    };
    order.sort_by(|&a, &b| {
        let (va, vb) = (value(a), value(b));
        va.0.total_cmp(&vb.0).then(va.1.total_cmp(&vb.1))
    });
    if reverse {
        order.reverse();
    }
    order
}

/// The palette reordered by `key`.
pub fn sort(palette: &Palette, key: SortKey, reverse: bool) -> Palette {
    let colors = sort_order(palette, key, reverse)
        .into_iter()
        .map(|i| palette.colors()[i])
        .collect();
    Palette::new(colors).expect("the same number of colors")
}

/// `a` then the colors of `b` that `a` does not have, at most 256.
pub fn merge(a: &Palette, b: &Palette) -> Palette {
    let mut colors = a.colors().to_vec();
    for &c in b.colors() {
        if colors.len() == MAX_COLORS {
            break;
        }
        if !colors.contains(&c) {
            colors.push(c);
        }
    }
    Palette::new(colors).expect("1 to 256 colors")
}

/// The palette without colors closer than `threshold` (on [`Metric::distance`]'s scale) to one kept
/// before them. With threshold 0, only exact repeats go. `keep[i]` colors are never removed, and the
/// others are measured against them too.
pub fn dedupe(palette: &Palette, metric: Metric, threshold: f32, keep: &[bool]) -> Palette {
    let colors = palette.colors();
    let coords: Vec<[f32; 3]> = colors.iter().map(|c| metric.coords(c.linear())).collect();
    let kept_first: Vec<usize> = (0..colors.len()).filter(|&i| keep.get(i) == Some(&true)).collect();
    let mut kept: Vec<usize> = Vec::with_capacity(colors.len());
    for i in 0..colors.len() {
        if keep.get(i) == Some(&true) {
            kept.push(i);
            continue;
        }
        let close = kept
            .iter()
            .chain(kept_first.iter().filter(|&&k| k > i))
            .any(|&k| colors[k] == colors[i] || metric.scale(metric.cost(coords[i], coords[k])) < threshold);
        if !close {
            kept.push(i);
        }
    }
    Palette::new(kept.into_iter().map(|i| colors[i]).collect()).expect("the first color stays")
}

/// `palette` with `locked` colors in front: those already in it move to the front in the order
/// given, and the rest are added, dropping colors from the end to stay within 256.
pub fn lock(palette: &Palette, locked: &[Rgb8]) -> Palette {
    let mut colors: Vec<Rgb8> = Vec::with_capacity(MAX_COLORS);
    for &c in locked {
        if !colors.contains(&c) && colors.len() < MAX_COLORS {
            colors.push(c);
        }
    }
    for &c in palette.colors() {
        if colors.len() == MAX_COLORS {
            break;
        }
        if !colors.contains(&c) {
            colors.push(c);
        }
    }
    Palette::new(colors).expect("1 to 256 colors")
}

/// Each color of `a` moved `t` of the way to the color at the same index of `b`, in OKLab; colors
/// past the end of the shorter palette stay as they are. `t` 0 gives `a`, 1 gives `b` padded with
/// the rest of `a`.
pub fn interpolate(a: &Palette, b: &Palette, t: f32) -> Palette {
    let t = t.clamp(0.0, 1.0);
    let colors = a
        .colors()
        .iter()
        .enumerate()
        .map(|(i, &ca)| match b.colors().get(i) {
            Some(&cb) => {
                let (x, y) = (
                    dither_color::linear_to_oklab(ca.linear()),
                    dither_color::linear_to_oklab(cb.linear()),
                );
                Rgb8::from_linear(oklab_to_linear([0, 1, 2].map(|k| x[k] + (y[k] - x[k]) * t)))
            }
            None => ca,
        })
        .collect();
    Palette::new(colors).expect("as many colors as a")
}

/// The colors at indices `start..start + len` rotated by `steps` (forward moves each color to the
/// next index, the last of the range to the first), the rest unchanged: palette cycling. The range
/// is clipped to the palette.
pub fn cycle(palette: &Palette, start: usize, len: usize, steps: i64) -> Result<Palette, Error> {
    let mut colors = palette.colors().to_vec();
    let start = start.min(colors.len());
    let end = start.saturating_add(len).min(colors.len());
    let range = &mut colors[start..end];
    if range.len() > 1 {
        let shift = steps.rem_euclid(range.len() as i64) as usize;
        range.rotate_right(shift);
    }
    Ok(Palette::new(colors)?)
}

/// [`cycle`] by a fractional number of steps: each color of the range blends, in OKLab, between
/// the two colors that a whole-step cycle would put there, for smooth color cycling.
pub fn cycle_smooth(palette: &Palette, start: usize, len: usize, steps: f64) -> Result<Palette, Error> {
    let whole = steps.floor();
    let fraction = (steps - whole) as f32;
    let before = cycle(palette, start, len, whole as i64)?;
    if fraction == 0.0 {
        return Ok(before);
    }
    let after = cycle(palette, start, len, whole as i64 + 1)?;
    Ok(interpolate(&before, &after, fraction))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(p: &Palette) -> Vec<String> {
        p.colors().iter().map(ToString::to_string).collect()
    }

    #[test]
    fn sorts_by_each_key() {
        let p = Palette::named("#0000ff,#ffffff,#ff0000,#000000,#00ff00").unwrap();
        assert_eq!(
            hex(&sort(&p, SortKey::Hue, false)),
            ["#000000", "#ffffff", "#ff0000", "#00ff00", "#0000ff"]
        );
        assert_eq!(
            hex(&sort(&p, SortKey::Lightness, false)),
            ["#000000", "#0000ff", "#ff0000", "#00ff00", "#ffffff"]
        );
        assert_eq!(hex(&sort(&p, SortKey::Lightness, true))[0], "#ffffff");
        let by_chroma = sort(&p, SortKey::Chroma, false);
        assert_eq!(hex(&by_chroma)[..2], ["#000000", "#ffffff"]);
    }

    #[test]
    fn merges_dedupes_and_locks() {
        let a = Palette::named("#000,#fff").unwrap();
        let b = Palette::named("#fff,#f00").unwrap();
        assert_eq!(hex(&merge(&a, &b)), ["#000000", "#ffffff", "#ff0000"]);
        let near = Palette::named("#000,#010101,#808080,#ff0000,#fe0101").unwrap();
        assert_eq!(
            hex(&dedupe(&near, Metric::Ciede2000, 2.0, &[])),
            ["#000000", "#808080", "#ff0000"]
        );
        // A kept color wins over an earlier near twin.
        assert_eq!(
            hex(&dedupe(&near, Metric::Ciede2000, 2.0, &[false, true])),
            ["#010101", "#808080", "#ff0000"]
        );
        assert_eq!(hex(&dedupe(&near, Metric::Rgb, 0.0, &[])).len(), 5);
        assert_eq!(
            hex(&lock(&near, &[Rgb8::new(255, 0, 0), Rgb8::new(1, 2, 3)])),
            ["#ff0000", "#010203", "#000000", "#010101", "#808080", "#fe0101"]
        );
    }

    #[test]
    fn interpolates_in_oklab() {
        let a = Palette::named("#000,#fff,#f00").unwrap();
        let b = Palette::named("#fff,#000").unwrap();
        assert_eq!(interpolate(&a, &b, 0.0), a);
        assert_eq!(hex(&interpolate(&a, &b, 1.0)), ["#ffffff", "#000000", "#ff0000"]);
        let mid = interpolate(&a, &b, 0.5).colors()[0];
        let l = dither_color::linear_to_oklab(mid.linear())[0];
        assert!((l - 0.5).abs() < 0.01, "{mid}");
    }

    #[test]
    fn cycles_a_range() {
        let p = Palette::named("#000,#111,#222,#333,#444").unwrap();
        assert_eq!(
            hex(&cycle(&p, 1, 3, 1).unwrap()),
            ["#000000", "#333333", "#111111", "#222222", "#444444"]
        );
        assert_eq!(cycle(&p, 1, 3, 3).unwrap(), p);
        assert_eq!(cycle(&p, 1, 3, -1).unwrap(), cycle(&p, 1, 3, 2).unwrap());
        assert_eq!(cycle(&p, 3, 100, 1).unwrap().colors()[3], Rgb8::from_u32(0x444444));
        assert_eq!(cycle_smooth(&p, 1, 3, 1.0).unwrap(), cycle(&p, 1, 3, 1).unwrap());
        let half = cycle_smooth(&p, 0, 2, 0.5).unwrap();
        assert_eq!(half.colors()[0], half.colors()[1]);
    }
}
