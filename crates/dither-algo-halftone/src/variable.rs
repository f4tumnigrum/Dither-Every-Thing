//! Error diffusion whose weights depend on the input tone: Ostromoukhov (2001) and Zhou & Fang (2003).
//!
//! Both pass the error to three neighbours (ahead, below-behind and below, in scan order) with
//! weights looked up by the pixel's input tone, on a serpentine path. Zhou & Fang add a random
//! threshold modulation whose strength also depends on the tone, which breaks up the regular
//! patterns that remain near ½, ⅓ and ¼.

use dither_base::{CancelToken, Cancelled, Plane, hash};

use crate::quant::{Quantizer, Sample};

/// Which table of weights.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Coefficients {
    /// Ostromoukhov, "A Simple and Efficient Error-Diffusion Algorithm", SIGGRAPH 2001.
    Ostromoukhov,
    /// Zhou & Fang, "Improving Mid-tone Quality of Variable-Coefficient Error Diffusion Using
    /// Threshold Modulation", SIGGRAPH 2003: their weights and a seeded threshold modulation.
    ZhouFang,
}

/// Variable-coefficient error diffusion.
#[derive(Debug, Clone, PartialEq)]
pub struct Variable {
    pub coefficients: Coefficients,
    /// Both papers scan serpentine.
    pub serpentine: bool,
    /// Scales the error passed on.
    pub strength: f32,
    /// The most error any pixel passes on.
    pub clamp: Option<f32>,
    /// Scales Zhou & Fang's threshold modulation: 1 as published, 0 for none.
    pub modulation: f32,
    /// For Zhou & Fang's modulation noise.
    pub seed: u64,
    pub frame: u32,
}

impl Variable {
    pub fn new(coefficients: Coefficients) -> Self {
        Self {
            coefficients,
            serpentine: true,
            strength: 1.0,
            clamp: None,
            modulation: 1.0,
            seed: 0,
            frame: 0,
        }
    }
}

/// Ostromoukhov's weights `(ahead, below-behind, below)` for input levels 0 to 127; level `l`
/// above 127 uses the row for `255 − l`. Transcribed from `var_coefs_tab` in the author's own
/// `varcoeffED.c` (version 1, August 2001, from iro.umontreal.ca/~ostrom/varcoeffED), which is
/// Appendix I of the paper.
const OSTROMOUKHOV: [[u16; 3]; 128] = [
    [13, 0, 5],
    [13, 0, 5],
    [21, 0, 10],
    [7, 0, 4],
    [8, 0, 5],
    [47, 3, 28],
    [23, 3, 13],
    [15, 3, 8],
    [22, 6, 11],
    [43, 15, 20],
    [7, 3, 3],
    [501, 224, 211],
    [249, 116, 103],
    [165, 80, 67],
    [123, 62, 49],
    [489, 256, 191],
    [81, 44, 31],
    [483, 272, 181],
    [60, 35, 22],
    [53, 32, 19],
    [237, 148, 83],
    [471, 304, 161],
    [3, 2, 1],
    [459, 304, 161],
    [38, 25, 14],
    [453, 296, 175],
    [225, 146, 91],
    [149, 96, 63],
    [111, 71, 49],
    [63, 40, 29],
    [73, 46, 35],
    [435, 272, 217],
    [108, 67, 56],
    [13, 8, 7],
    [213, 130, 119],
    [423, 256, 245],
    [5, 3, 3],
    [281, 173, 162],
    [141, 89, 78],
    [283, 183, 150],
    [71, 47, 36],
    [285, 193, 138],
    [13, 9, 6],
    [41, 29, 18],
    [36, 26, 15],
    [289, 213, 114],
    [145, 109, 54],
    [291, 223, 102],
    [73, 57, 24],
    [293, 233, 90],
    [21, 17, 6],
    [295, 243, 78],
    [37, 31, 9],
    [27, 23, 6],
    [149, 129, 30],
    [299, 263, 54],
    [75, 67, 12],
    [43, 39, 6],
    [151, 139, 18],
    [303, 283, 30],
    [38, 36, 3],
    [305, 293, 18],
    [153, 149, 6],
    [307, 303, 6],
    [1, 1, 0],
    [101, 105, 2],
    [49, 53, 2],
    [95, 107, 6],
    [23, 27, 2],
    [89, 109, 10],
    [43, 55, 6],
    [83, 111, 14],
    [5, 7, 1],
    [172, 181, 37],
    [97, 76, 22],
    [72, 41, 17],
    [119, 47, 29],
    [4, 1, 1],
    [4, 1, 1],
    [4, 1, 1],
    [4, 1, 1],
    [4, 1, 1],
    [4, 1, 1],
    [4, 1, 1],
    [4, 1, 1],
    [4, 1, 1],
    [65, 18, 17],
    [95, 29, 26],
    [185, 62, 53],
    [30, 11, 9],
    [35, 14, 11],
    [85, 37, 28],
    [55, 26, 19],
    [80, 41, 29],
    [155, 86, 59],
    [5, 3, 2],
    [5, 3, 2],
    [5, 3, 2],
    [5, 3, 2],
    [5, 3, 2],
    [5, 3, 2],
    [5, 3, 2],
    [5, 3, 2],
    [5, 3, 2],
    [5, 3, 2],
    [5, 3, 2],
    [5, 3, 2],
    [5, 3, 2],
    [305, 176, 119],
    [155, 86, 59],
    [105, 56, 39],
    [80, 41, 29],
    [65, 32, 23],
    [55, 26, 19],
    [335, 152, 113],
    [85, 37, 28],
    [115, 48, 37],
    [35, 14, 11],
    [355, 136, 109],
    [30, 11, 9],
    [365, 128, 107],
    [185, 62, 53],
    [25, 8, 7],
    [95, 29, 26],
    [385, 112, 103],
    [65, 18, 17],
    [395, 104, 101],
    [4, 1, 1],
];

/// Zhou & Fang's key levels: `(level, weights ahead, below-behind, below)`. Weights between key
/// levels are interpolated linearly after dividing each row by its sum, and levels above 127
/// mirror; as in Cris Luengo's published implementation and libdither (BSD-2-Clause, Robert Kist),
/// which agree on every value.
const ZHOU_FANG_KEYS: [(u8, [u32; 3]); 18] = [
    (0, [13, 0, 5]),
    (1, [1_300_249, 0, 499_250]),
    (2, [214_114, 287, 99_357]),
    (3, [351_854, 0, 199_965]),
    (4, [801_100, 0, 490_999]),
    (10, [704_075, 297_466, 303_694]),
    (22, [46_613, 31_917, 21_469]),
    (32, [47_482, 30_617, 21_900]),
    (44, [43_024, 42_131, 14_826]),
    (64, [36_411, 43_219, 20_369]),
    (72, [38_477, 53_843, 7_678]),
    (77, [40_503, 51_547, 7_948]),
    (85, [35_865, 34_108, 30_026]),
    (95, [34_117, 36_899, 28_983]),
    (102, [35_464, 35_049, 29_485]),
    (107, [16_477, 18_810, 14_712]),
    (112, [33_360, 37_954, 28_685]),
    (127, [35_269, 36_066, 28_664]),
];

/// Zhou & Fang's modulation strength at key levels, from the same sources, interpolated the same way.
const ZHOU_FANG_STRENGTH: [(u8, f32); 9] = [
    (0, 0.0),
    (44, 0.34),
    (64, 0.50),
    (85, 1.00),
    (95, 0.17),
    (102, 0.50),
    (107, 0.70),
    (112, 0.79),
    (127, 1.00),
];

/// Per input level: the shares ahead and below-behind (below takes the rest, so no error is lost
/// to rounding), and the modulation strength.
struct Table {
    weights: [[f32; 2]; 256],
    strength: [f32; 256],
}

fn interpolate<const N: usize>(keys: &[(u8, [f64; N])], level: usize) -> [f64; N] {
    let after = keys
        .iter()
        .position(|k| usize::from(k.0) >= level)
        .unwrap_or(keys.len() - 1);
    let (l1, v1) = keys[after];
    if usize::from(l1) == level || after == 0 {
        return v1;
    }
    let (l0, v0) = keys[after - 1];
    let t = (level - usize::from(l0)) as f64 / f64::from(l1 - l0);
    std::array::from_fn(|k| v0[k] + (v1[k] - v0[k]) * t)
}

impl Table {
    fn new(coefficients: Coefficients) -> Self {
        let mut weights = [[0.0; 2]; 256];
        let mut strength = [0.0; 256];
        let normalize = |w: [f64; 3]| {
            let sum = w[0] + w[1] + w[2];
            [w[0] / sum, w[1] / sum, w[2] / sum]
        };
        let zf_keys: Vec<(u8, [f64; 3])> = ZHOU_FANG_KEYS
            .iter()
            .map(|&(l, w)| (l, normalize(w.map(f64::from))))
            .collect();
        let strength_keys: Vec<(u8, [f64; 1])> = ZHOU_FANG_STRENGTH.iter().map(|&(l, s)| (l, [f64::from(s)])).collect();
        for level in 0..256 {
            let half = level.min(255 - level);
            let w = match coefficients {
                Coefficients::Ostromoukhov => normalize(OSTROMOUKHOV[half].map(f64::from)),
                Coefficients::ZhouFang => interpolate(&zf_keys, half),
            };
            weights[level] = [w[0] as f32, w[1] as f32];
            if coefficients == Coefficients::ZhouFang {
                strength[level] = interpolate(&strength_keys, half)[0] as f32;
            }
        }
        Self { weights, strength }
    }
}

/// Runs variable-coefficient diffusion over `q`.
pub(crate) fn scan<Q: Quantizer>(
    q: &Q,
    width: u32,
    height: u32,
    v: &Variable,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Cancelled> {
    let table = Table::new(v.coefficients);
    let w = width as usize;
    let step = q.step();
    let limit = v.clamp.map(f32::abs);
    // Error for this row and the next, with a guard cell at each end so neighbours off the
    // image need no test.
    let mut rows = [vec![Q::S::ZERO; w + 2], vec![Q::S::ZERO; w + 2]];
    let mut out = Plane::new(width, height, 0u8);
    for y in 0..height {
        if y % 16 == 0 {
            cancel.check()?;
        }
        let reverse = v.serpentine && y % 2 == 1;
        let [current, next] = &mut rows;
        let dst = out.row_mut(y);
        for i in 0..w {
            let x = if reverse { w - 1 - i } else { i };
            let input = q.input(x, y);
            let value = input.add(current[x + 1]);
            let level = usize::from(q.level(input));
            let decide = if table.strength[level] > 0.0 && v.modulation != 0.0 {
                let u = hash::to_unit(hash::coord(v.seed, x as u32, y, v.frame));
                // The threshold rises by up to half a step, by the tone's strength.
                value.sub(q.offset(0.5 * u * table.strength[level] * v.modulation * step))
            } else {
                value
            };
            let (index, c) = q.pick(decide);
            dst[x] = index;
            let mut e = value.sub(c).scaled(v.strength);
            if let Some(limit) = limit {
                e = e.clamped(limit);
            }
            let [ahead, behind] = table.weights[level];
            let (to_ahead, to_behind) = (e.scaled(ahead), e.scaled(behind));
            let to_below = e.sub(to_ahead.add(to_behind));
            let (forward, back) = if reverse { (x, x + 2) } else { (x + 2, x) };
            current[forward] = current[forward].add(to_ahead);
            next[back] = next[back].add(to_behind);
            next[x + 1] = next[x + 1].add(to_below);
        }
        rows.swap(0, 1);
        rows[1].fill(Q::S::ZERO);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ToneRamp;
    use crate::quant::Tones;
    use dither_color::{Palette, Space};

    #[test]
    fn tables_are_symmetric_and_pass_on_everything() {
        for c in [Coefficients::Ostromoukhov, Coefficients::ZhouFang] {
            let table = Table::new(c);
            for level in 0..256 {
                assert_eq!(table.weights[level], table.weights[255 - level]);
                let [a, b] = table.weights[level];
                assert!(a > 0.0 && b >= 0.0 && a + b <= 1.0 + 1e-6, "{c:?} {level}");
            }
        }
        // Ostromoukhov's row 11 is 501, 224, 211 out of 936.
        let table = Table::new(Coefficients::Ostromoukhov);
        assert!((table.weights[11][0] - 501.0 / 936.0).abs() < 1e-7);
        assert!((table.weights[244][1] - 224.0 / 936.0).abs() < 1e-7);
        let zf = Table::new(Coefficients::ZhouFang);
        // Between key levels 4 and 10, a sixth of the way: libdither tabulates 0.606569.
        assert!((zf.weights[5][0] - 0.606_569).abs() < 2e-6, "{}", zf.weights[5][0]);
        assert!((zf.strength[85] - 1.0).abs() < 1e-6 && zf.strength[0] == 0.0);
        assert!((zf.strength[54] - 0.42).abs() < 1e-6);
    }

    #[test]
    fn keeps_the_average_tone() {
        let ramp = ToneRamp::new(&Palette::gray(2), Space::Linear);
        for c in [Coefficients::Ostromoukhov, Coefficients::ZhouFang] {
            for level in [0.1f32, 0.33, 0.5, 0.71] {
                let input = Plane::new(128, 128, level);
                let q = Tones {
                    input: &input,
                    ramp: &ramp,
                };
                let out = scan(&q, 128, 128, &Variable::new(c), &CancelToken::never()).unwrap();
                let mean = out.as_slice().iter().map(|&i| f32::from(i)).sum::<f32>() / out.len() as f32;
                assert!((mean - level).abs() < 0.01, "{c:?} {level}: {mean}");
            }
        }
    }
}
