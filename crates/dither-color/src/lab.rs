//! CIELAB and the CIEDE2000 color difference.
//!
//! The engine works in linear-light sRGB, whose white is D65, so [`linear_to_lab`] uses D65 as the
//! reference white. Palette files store Lab relative to D50 (the ICC profile connection space);
//! [`lab_d50_to_linear`] adapts them with the Bradford transform.

/// Linear sRGB to CIE XYZ (D65), IEC 61966-2-1 primaries as tabulated by Bruce Lindbloom.
const RGB_TO_XYZ: [[f32; 3]; 3] = [
    [0.412_456_4, 0.357_576_1, 0.180_437_5],
    [0.212_672_9, 0.715_152_2, 0.072_175],
    [0.019_333_9, 0.119_192, 0.950_304_1],
];

/// CIE XYZ (D65) to linear sRGB, the inverse of [`RGB_TO_XYZ`].
const XYZ_TO_RGB: [[f32; 3]; 3] = [
    [3.240_454_2, -1.537_138_5, -0.498_531_4],
    [-0.969_266, 1.876_010_8, 0.041_556],
    [0.055_643_4, -0.204_025_9, 1.057_225_2],
];

/// Bradford chromatic adaptation from D50 to D65 (Lindbloom).
const D50_TO_D65: [[f32; 3]; 3] = [
    [0.955_576_6, -0.023_039_3, 0.063_163_6],
    [-0.028_289_5, 1.009_941_6, 0.021_007_7],
    [0.012_298_2, -0.020_483, 1.329_909_8],
];

const WHITE_D65: [f32; 3] = [0.950_47, 1.0, 1.088_83];
const WHITE_D50: [f32; 3] = [0.964_22, 1.0, 0.825_21];

/// The CIE constant ε = (6/29)³ below which the lightness curve turns linear.
const EPSILON: f32 = 216.0 / 24_389.0;
/// The slope of that linear part, κ = (29/3)³.
const KAPPA: f32 = 24_389.0 / 27.0;

fn mul(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

fn xyz_to_lab(xyz: [f32; 3], white: [f32; 3]) -> [f32; 3] {
    let f = |t: f32| {
        if t > EPSILON {
            libm::cbrtf(t)
        } else {
            (KAPPA * t + 16.0) / 116.0
        }
    };
    let [fx, fy, fz] = [0, 1, 2].map(|i| f(xyz[i] / white[i]));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

fn lab_to_xyz([l, a, b]: [f32; 3], white: [f32; 3]) -> [f32; 3] {
    let fy = (l + 16.0) / 116.0;
    let (fx, fz) = (fy + a / 500.0, fy - b / 200.0);
    let cube_or_line = |f: f32| {
        let cube = f * f * f;
        if cube > EPSILON {
            cube
        } else {
            (116.0 * f - 16.0) / KAPPA
        }
    };
    let y = if l > KAPPA * EPSILON { fy * fy * fy } else { l / KAPPA };
    [cube_or_line(fx) * white[0], y * white[1], cube_or_line(fz) * white[2]]
}

/// CIELAB (D65 white) of a linear-light sRGB color: `L` 0 to 100, `a` and `b` roughly ±100.
pub fn linear_to_lab(rgb: [f32; 3]) -> [f32; 3] {
    xyz_to_lab(mul(&RGB_TO_XYZ, rgb), WHITE_D65)
}

/// Linear-light sRGB of a CIELAB (D65 white) color; out-of-gamut colors fall outside `0..=1`.
pub fn lab_to_linear(lab: [f32; 3]) -> [f32; 3] {
    mul(&XYZ_TO_RGB, lab_to_xyz(lab, WHITE_D65))
}

/// Linear-light sRGB of a CIELAB color measured against D50, as palette files and print
/// characterization data give them.
pub fn lab_d50_to_linear(lab: [f32; 3]) -> [f32; 3] {
    mul(&XYZ_TO_RGB, mul(&D50_TO_D65, lab_to_xyz(lab, WHITE_D50)))
}

/// 25⁷, the chroma at which the CIEDE2000 `a` stretch and rotation term reach half strength.
const POW25_7: f64 = 6_103_515_625.0;

fn pow7(x: f64) -> f64 {
    let x2 = x * x;
    x2 * x2 * x2 * x
}

/// How strongly CIEDE2000 stretches `a` at a mean chroma: `G`, from 0.5 at gray to 0 at high
/// chroma.
pub(crate) fn ciede2000_g(mean_chroma: f64) -> f64 {
    let c7 = pow7(mean_chroma);
    0.5 * (1.0 - libm::sqrt(c7 / (c7 + POW25_7)))
}

/// `R_C`, the chroma part of the CIEDE2000 rotation term, from 0 at gray towards 2.
pub(crate) fn ciede2000_rc(mean_chroma: f64) -> f64 {
    let c7 = pow7(mean_chroma);
    2.0 * libm::sqrt(c7 / (c7 + POW25_7))
}

/// `S_L`, the CIEDE2000 lightness weight at a mean lightness: 1 at 50, growing towards black and
/// white.
pub(crate) fn ciede2000_sl(mean_lightness: f64) -> f64 {
    let d = (mean_lightness - 50.0) * (mean_lightness - 50.0);
    1.0 + 0.015 * d / libm::sqrt(20.0 + d)
}

/// The CIEDE2000 color difference ΔE₀₀ between two CIELAB colors, with the parametric factors
/// `k_L = k_C = k_H = 1` (CIE 142-2001). Follows the steps and conventions of Sharma, Wu and Dalal,
/// "The CIEDE2000 color-difference formula: implementation notes, supplementary test data, and
/// mathematical observations" (Color Research and Application, 2005), including their mean-hue
/// rule, so results match their test data.
pub fn ciede2000(lab1: [f64; 3], lab2: [f64; 3]) -> f64 {
    let [l1, a1, b1] = lab1;
    let [l2, a2, b2] = lab2;
    let mean_c = (libm::hypot(a1, b1) + libm::hypot(a2, b2)) / 2.0;
    let g = ciede2000_g(mean_c);
    let (a1p, a2p) = ((1.0 + g) * a1, (1.0 + g) * a2);
    let (c1p, c2p) = (libm::hypot(a1p, b1), libm::hypot(a2p, b2));
    let hue = |a: f64, b: f64| {
        if a == 0.0 && b == 0.0 {
            0.0
        } else {
            libm::atan2(b, a).to_degrees().rem_euclid(360.0)
        }
    };
    let (h1p, h2p) = (hue(a1p, b1), hue(a2p, b2));
    let delta_l = l2 - l1;
    let delta_c = c2p - c1p;
    let chroma_product = c1p * c2p;
    let delta_h_angle = if chroma_product == 0.0 {
        0.0
    } else {
        let d = h2p - h1p;
        if d > 180.0 {
            d - 360.0
        } else if d < -180.0 {
            d + 360.0
        } else {
            d
        }
    };
    let delta_h = 2.0 * libm::sqrt(chroma_product) * libm::sin((delta_h_angle / 2.0).to_radians());
    let mean_l = (l1 + l2) / 2.0;
    let mean_cp = (c1p + c2p) / 2.0;
    let mean_h = if chroma_product == 0.0 {
        h1p + h2p
    } else if (h1p - h2p).abs() <= 180.0 {
        (h1p + h2p) / 2.0
    } else if h1p + h2p < 360.0 {
        (h1p + h2p + 360.0) / 2.0
    } else {
        (h1p + h2p - 360.0) / 2.0
    };
    let cos = |degrees: f64| libm::cos(degrees.to_radians());
    let t = 1.0 - 0.17 * cos(mean_h - 30.0) + 0.24 * cos(2.0 * mean_h) + 0.32 * cos(3.0 * mean_h + 6.0)
        - 0.20 * cos(4.0 * mean_h - 63.0);
    let delta_theta = 30.0 * libm::exp(-((mean_h - 275.0) / 25.0) * ((mean_h - 275.0) / 25.0));
    let rt = -libm::sin((2.0 * delta_theta).to_radians()) * ciede2000_rc(mean_cp);
    let sl = ciede2000_sl(mean_l);
    let sc = 1.0 + 0.045 * mean_cp;
    let sh = 1.0 + 0.015 * mean_cp * t;
    let (dl, dc, dh) = (delta_l / sl, delta_c / sc, delta_h / sh);
    libm::sqrt((dl * dl + dc * dc + dh * dh + rt * dc * dh).max(0.0))
}

/// The range of the CIEDE2000 hue weighting `T` over all hues, rounded outwards; a test checks it.
pub(crate) const CIEDE2000_T: [f64; 2] = [0.36, 1.58];

#[cfg(test)]
mod tests {
    use super::*;

    /// Sharma, Wu and Dalal (2005), table 1: `L₁ a₁ b₁ L₂ a₂ b₂ ΔE₀₀` for 34 pairs, from
    /// `ciede2000testdata.txt` at <https://hajim.rochester.edu/ece/sites/gsharma/ciede2000/>.
    const SHARMA: [[f64; 7]; 34] = [
        [50.0, 2.6772, -79.7751, 50.0, 0.0, -82.7485, 2.0425],
        [50.0, 3.1571, -77.2803, 50.0, 0.0, -82.7485, 2.8615],
        [50.0, 2.8361, -74.02, 50.0, 0.0, -82.7485, 3.4412],
        [50.0, -1.3802, -84.2814, 50.0, 0.0, -82.7485, 1.0],
        [50.0, -1.1848, -84.8006, 50.0, 0.0, -82.7485, 1.0],
        [50.0, -0.9009, -85.5211, 50.0, 0.0, -82.7485, 1.0],
        [50.0, 0.0, 0.0, 50.0, -1.0, 2.0, 2.3669],
        [50.0, -1.0, 2.0, 50.0, 0.0, 0.0, 2.3669],
        [50.0, 2.49, -0.001, 50.0, -2.49, 0.0009, 7.1792],
        [50.0, 2.49, -0.001, 50.0, -2.49, 0.001, 7.1792],
        [50.0, 2.49, -0.001, 50.0, -2.49, 0.0011, 7.2195],
        [50.0, 2.49, -0.001, 50.0, -2.49, 0.0012, 7.2195],
        [50.0, -0.001, 2.49, 50.0, 0.0009, -2.49, 4.8045],
        [50.0, -0.001, 2.49, 50.0, 0.001, -2.49, 4.8045],
        [50.0, -0.001, 2.49, 50.0, 0.0011, -2.49, 4.7461],
        [50.0, 2.5, 0.0, 50.0, 0.0, -2.5, 4.3065],
        [50.0, 2.5, 0.0, 73.0, 25.0, -18.0, 27.1492],
        [50.0, 2.5, 0.0, 61.0, -5.0, 29.0, 22.8977],
        [50.0, 2.5, 0.0, 56.0, -27.0, -3.0, 31.903],
        [50.0, 2.5, 0.0, 58.0, 24.0, 15.0, 19.4535],
        [50.0, 2.5, 0.0, 50.0, 3.1736, 0.5854, 1.0],
        [50.0, 2.5, 0.0, 50.0, 3.2972, 0.0, 1.0],
        [50.0, 2.5, 0.0, 50.0, 1.8634, 0.5757, 1.0],
        [50.0, 2.5, 0.0, 50.0, 3.2592, 0.335, 1.0],
        [60.2574, -34.0099, 36.2677, 60.4626, -34.1751, 39.4387, 1.2644],
        [63.0109, -31.0961, -5.8663, 62.8187, -29.7946, -4.0864, 1.263],
        [61.2901, 3.7196, -5.3901, 61.4292, 2.248, -4.962, 1.8731],
        [35.0831, -44.1164, 3.7933, 35.0232, -40.0716, 1.5901, 1.8645],
        [22.7233, 20.0904, -46.694, 23.0331, 14.973, -42.5619, 2.0373],
        [36.4612, 47.858, 18.3852, 36.2715, 50.5065, 21.2231, 1.4146],
        [90.8027, -2.0831, 1.441, 91.1528, -1.6435, 0.0447, 1.4441],
        [90.9257, -0.5406, -0.9208, 88.6381, -0.8985, -0.7239, 1.5381],
        [6.7747, -0.2908, -2.4247, 5.8714, -0.0985, -2.2286, 0.6377],
        [2.0776, 0.0795, -1.135, 0.9033, -0.0636, -0.5514, 0.9082],
    ];

    #[test]
    fn ciede2000_matches_sharma_test_data() {
        for row in SHARMA {
            let (a, b) = ([row[0], row[1], row[2]], [row[3], row[4], row[5]]);
            for (x, y) in [(a, b), (b, a)] {
                let got = ciede2000(x, y);
                assert!((got - row[6]).abs() < 1e-4, "{x:?} {y:?}: {got} vs {}", row[6]);
            }
        }
        assert!(ciede2000([50.0, 10.0, -5.0], [50.0, 10.0, -5.0]).abs() < 1e-12);
    }

    #[test]
    fn hue_weighting_stays_in_its_range() {
        // `T` changes by at most 2.41 per radian, so sampling every 0.01° finds its range within 5e-4.
        let cos = |degrees: f64| libm::cos(degrees.to_radians());
        for i in 0..36_000 {
            let h = f64::from(i) / 100.0;
            let t = 1.0 - 0.17 * cos(h - 30.0) + 0.24 * cos(2.0 * h) + 0.32 * cos(3.0 * h + 6.0)
                - 0.20 * cos(4.0 * h - 63.0);
            assert!(t > CIEDE2000_T[0] + 1e-3 && t < CIEDE2000_T[1] - 1e-3, "T({h}) = {t}");
        }
    }

    #[test]
    fn white_and_round_trips() {
        let white = linear_to_lab([1.0; 3]);
        assert!((white[0] - 100.0).abs() < 1e-3 && white[1].abs() < 1e-2 && white[2].abs() < 1e-2);
        for rgb in [[0.2, 0.5, 0.9], [1.0, 0.0, 0.3], [0.001, 0.002, 0.003]] {
            let back = lab_to_linear(linear_to_lab(rgb));
            assert!(
                rgb.iter().zip(back).all(|(a, b)| (a - b).abs() < 1e-4),
                "{rgb:?} {back:?}"
            );
        }
        // D50 white is white after adaptation.
        let white = lab_d50_to_linear([100.0, 0.0, 0.0]);
        assert!(white.iter().all(|v| (v - 1.0).abs() < 1e-3), "{white:?}");
    }

    #[test]
    fn reference_red() {
        // sRGB red is L 53.24, a 80.09, b 67.20 against D65 (Lindbloom's calculator).
        let [l, a, b] = linear_to_lab([1.0, 0.0, 0.0]);
        assert!((l - 53.24).abs() < 0.01 && (a - 80.09).abs() < 0.02 && (b - 67.20).abs() < 0.02);
    }
}
