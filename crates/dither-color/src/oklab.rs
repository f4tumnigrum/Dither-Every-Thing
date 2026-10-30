//! OKLab (Björn Ottosson, 2020) from and to linear-light sRGB.

#[inline]
pub fn linear_to_oklab([r, g, b]: [f32; 3]) -> [f32; 3] {
    let l = 0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b;
    let m = 0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b;
    let s = 0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b;
    let (l, m, s) = (libm::cbrtf(l), libm::cbrtf(m), libm::cbrtf(s));
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

pub fn oklab_to_linear([lightness, a, b]: [f32; 3]) -> [f32; 3] {
    let l = lightness + 0.396_337_78 * a + 0.215_803_76 * b;
    let m = lightness - 0.105_561_346 * a - 0.063_854_17 * b;
    let s = lightness - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l, m, s) = (l * l * l, m * m * m, s * s * s);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
}

/// OKLCH (lightness, chroma, hue in degrees `0..360`) from OKLab. Grays get hue 0.
pub fn oklab_to_oklch([l, a, b]: [f32; 3]) -> [f32; 3] {
    let chroma = libm::hypotf(a, b);
    let hue = if chroma < 1e-7 {
        0.0
    } else {
        libm::atan2f(b, a).to_degrees().rem_euclid(360.0)
    };
    [l, chroma, hue]
}

/// OKLab from OKLCH, hue in degrees.
pub fn oklch_to_oklab([l, c, h]: [f32; 3]) -> [f32; 3] {
    let radians = h.to_radians();
    [l, c * libm::cosf(radians), c * libm::sinf(radians)]
}

pub fn linear_to_oklch(rgb: [f32; 3]) -> [f32; 3] {
    oklab_to_oklch(linear_to_oklab(rgb))
}

pub fn oklch_to_linear(lch: [f32; 3]) -> [f32; 3] {
    oklab_to_linear(oklch_to_oklab(lch))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3], tolerance: f32) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < tolerance)
    }

    #[test]
    fn white_and_black() {
        assert!(close(linear_to_oklab([1.0, 1.0, 1.0]), [1.0, 0.0, 0.0], 1e-4));
        assert!(close(linear_to_oklab([0.0, 0.0, 0.0]), [0.0, 0.0, 0.0], 1e-6));
    }

    #[test]
    fn reference_red() {
        // Ottosson's published value for linear sRGB red.
        assert!(close(
            linear_to_oklab([1.0, 0.0, 0.0]),
            [0.627_955, 0.224_863, 0.125_846],
            1e-4
        ));
    }

    #[test]
    fn oklch_round_trip_and_hue() {
        let lch = linear_to_oklch([1.0, 0.0, 0.0]);
        // Red sits near 29° in OKLCH.
        assert!((lch[2] - 29.23).abs() < 0.05, "{lch:?}");
        assert!(close(oklch_to_linear(lch), [1.0, 0.0, 0.0], 1e-4));
        assert!(linear_to_oklch([0.3; 3])[1] < 1e-4);
    }

    #[test]
    fn round_trip() {
        for rgb in [[0.2, 0.5, 0.9], [1.0, 0.0, 0.3], [0.05, 0.05, 0.05]] {
            assert!(close(oklab_to_linear(linear_to_oklab(rgb)), rgb, 1e-4));
        }
    }
}
