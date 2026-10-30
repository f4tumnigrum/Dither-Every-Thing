//! OKLab (Björn Ottosson, 2020) in `f64`, with its Jacobian, for the ink solver. The matrices are
//! those of `dither_color::linear_to_oklab`.

const M1: [[f64; 3]; 3] = [
    [0.412_221_470_8, 0.536_332_536_3, 0.051_445_992_9],
    [0.211_903_498_2, 0.680_699_545_1, 0.107_396_956_6],
    [0.088_302_461_9, 0.281_718_837_6, 0.629_978_700_5],
];

const M2: [[f64; 3]; 3] = [
    [0.210_454_255_3, 0.793_617_785_0, -0.004_072_046_8],
    [1.977_998_495_1, -2.428_592_205_0, 0.450_593_709_9],
    [0.025_904_037_1, 0.782_771_766_2, -0.808_675_766_0],
];

fn apply(m: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

pub(crate) fn from_linear(rgb: [f64; 3]) -> [f64; 3] {
    apply(&M2, apply(&M1, rgb).map(libm::cbrt))
}

/// OKLab of `rgb` and `d Lab / d rgb` as rows. The cube root's slope is capped near black, where it
/// is infinite.
pub(crate) fn with_jacobian(rgb: [f64; 3]) -> ([f64; 3], [[f64; 3]; 3]) {
    let roots = apply(&M1, rgb).map(libm::cbrt);
    let slope = roots.map(|r| 1.0 / (3.0 * (r * r).max(1e-6)));
    let lab = apply(&M2, roots);
    let mut jacobian = [[0.0; 3]; 3];
    for (i, row) in jacobian.iter_mut().enumerate() {
        for (j, out) in row.iter_mut().enumerate() {
            *out = (0..3).map(|k| M2[i][k] * slope[k] * M1[k][j]).sum();
        }
    }
    (lab, jacobian)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_dither_color() {
        for rgb in [[0.2f32, 0.5, 0.9], [1.0, 0.0, 0.3], [0.05, 0.05, 0.05]] {
            let ours = from_linear(rgb.map(f64::from));
            let theirs = dither_color::linear_to_oklab(rgb);
            for (a, b) in ours.iter().zip(theirs) {
                assert!((*a as f32 - b).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn jacobian_matches_differences() {
        let rgb = [0.3, 0.4, 0.2];
        let (lab, j) = with_jacobian(rgb);
        for c in 0..3 {
            let mut moved = rgb;
            moved[c] += 1e-7;
            let next = from_linear(moved);
            for r in 0..3 {
                let numeric = (next[r] - lab[r]) / 1e-7;
                assert!((numeric - j[r][c]).abs() < 1e-4, "{r} {c}: {numeric} vs {}", j[r][c]);
            }
        }
    }
}
