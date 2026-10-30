//! Embedded ICC profiles (ICC.1:2022), converted to the engine's working space: linear light with
//! sRGB primaries.
//!
//! Profiles are parsed by `moxcms` (BSD-3-Clause OR Apache-2.0), the pure-Rust CMM `image` already
//! depends on. Matrix/TRC profiles, which cameras, phones and displays embed, are converted here in
//! `f64`: each channel through its tone curve (evaluated with `libm`, so every platform gives the
//! same bits), then the colorant matrix into sRGB. That is exact to well under one step of a 16-bit
//! file. Profiles built on lookup tables (`A2B0`) go through moxcms's own `f64` transform.

use std::sync::Arc;

use dither_color::transfer::srgb_to_linear;
use moxcms::{
    ColorProfile, DataColorSpace, Layout, ProfileText, ToneReprCurve, TransformF64Executor, TransformOptions, Xyzd,
};

/// What happened to a file's embedded color profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColorManagement {
    /// The file has no profile; samples were read as sRGB.
    Untagged,
    /// The file has a profile, but decoding was asked not to apply it; samples were read as sRGB.
    Ignored,
    /// The profile describes sRGB, so the exact sRGB curve was used.
    Srgb,
    /// Samples were converted from the profile to linear sRGB. Colors outside sRGB keep values
    /// outside `0..=1`.
    Converted { description: Option<String> },
    /// The profile could not be applied (CMYK or Lab, a gray profile on a color image, or a
    /// malformed profile); samples were read as sRGB.
    Unsupported(String),
    /// The format stores linear light (EXR, Radiance HDR); there is nothing to convert.
    Linear,
}

/// A tone curve from a profile: encoded value to linear light.
struct Curve(ToneReprCurve);

impl Curve {
    /// ICC.1 §10.6 (`curv`) and §10.18 (`para`, functions 0 to 4).
    fn eval(&self, x: f64) -> f64 {
        match &self.0 {
            ToneReprCurve::Lut(table) => match table.len() {
                0 => x,
                1 => libm::pow(x.max(0.0), f64::from(table[0]) / 256.0),
                n => {
                    let at = x.clamp(0.0, 1.0) * (n - 1) as f64;
                    let i = (at as usize).min(n - 2);
                    let t = at - i as f64;
                    let (a, b) = (f64::from(table[i]), f64::from(table[i + 1]));
                    (a + (b - a) * t) / 65535.0
                }
            },
            ToneReprCurve::Parametric(p) => {
                let p: Vec<f64> = p.iter().map(|&v| f64::from(v)).collect();
                let pow = |base: f64| libm::pow(base.max(0.0), p[0]);
                match p.len() {
                    1 => pow(x),
                    3 => {
                        if x >= -p[2] / p[1] {
                            pow(p[1] * x + p[2])
                        } else {
                            0.0
                        }
                    }
                    4 => {
                        if x >= -p[2] / p[1] {
                            pow(p[1] * x + p[2]) + p[3]
                        } else {
                            p[3]
                        }
                    }
                    5 => {
                        if x >= p[4] {
                            pow(p[1] * x + p[2])
                        } else {
                            p[3] * x
                        }
                    }
                    7 => {
                        if x >= p[4] {
                            pow(p[1] * x + p[2]) + p[5]
                        } else {
                            p[3] * x + p[6]
                        }
                    }
                    _ => x,
                }
            }
        }
    }

    /// Whether the curve is valid: parametric curves need 1, 3, 4, 5 or 7 parameters.
    fn valid(&self) -> bool {
        match &self.0 {
            ToneReprCurve::Lut(_) => true,
            ToneReprCurve::Parametric(p) => matches!(p.len(), 1 | 3 | 4 | 5 | 7) && p.iter().all(|v| v.is_finite()),
        }
    }

    /// Whether the curve is the sRGB curve to within 1/2000 everywhere.
    fn is_srgb(&self) -> bool {
        (0..=64).all(|i| {
            let x = f64::from(i) / 64.0;
            (self.eval(x) - f64::from(srgb_to_linear(x as f32))).abs() < 5e-4
        })
    }
}

enum Kind {
    /// Tone curves then a 3×3 matrix into linear sRGB.
    Shaper {
        curves: [Curve; 3],
        matrix: [[f64; 3]; 3],
    },
    Gray(Curve),
    Lut(Arc<TransformF64Executor>),
}

/// A conversion from a profile to linear sRGB.
pub(crate) struct IccTransform {
    kind: Kind,
    pub description: Option<String>,
}

fn text(t: &ProfileText) -> Option<String> {
    match t {
        ProfileText::PlainString(s) => Some(s.clone()),
        ProfileText::Localizable(v) => v.first().map(|s| s.value.clone()),
        ProfileText::Description(d) => Some(d.ascii_string.clone()),
    }
    .map(|s| s.trim_end_matches('\0').trim().to_owned())
    .filter(|s| !s.is_empty())
}

fn columns(r: Xyzd, g: Xyzd, b: Xyzd) -> [[f64; 3]; 3] {
    [[r.x, g.x, b.x], [r.y, g.y, b.y], [r.z, g.z, b.z]]
}

fn invert([[a, b, c], [d, e, f], [g, h, i]]: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    if det.abs() < 1e-12 || !det.is_finite() {
        return None;
    }
    let s = 1.0 / det;
    Some([
        [(e * i - f * h) * s, (c * h - b * i) * s, (b * f - c * e) * s],
        [(f * g - d * i) * s, (a * i - c * g) * s, (c * d - a * f) * s],
        [(d * h - e * g) * s, (b * g - a * h) * s, (a * e - b * d) * s],
    ])
}

fn multiply(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    std::array::from_fn(|r| std::array::from_fn(|c| a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c]))
}

/// The matrix from a profile's linear RGB to linear sRGB, through D50 XYZ (both colorant sets are
/// adapted to D50, as ICC requires).
fn to_srgb(profile: &ColorProfile) -> Option<[[f64; 3]; 3]> {
    let srgb = ColorProfile::new_srgb();
    let into_xyz = columns(profile.red_colorant, profile.green_colorant, profile.blue_colorant);
    let from_xyz = invert(columns(srgb.red_colorant, srgb.green_colorant, srgb.blue_colorant))?;
    let mut m = multiply(from_xyz, into_xyz);
    // Colorants are stored in 16.16 fixed point, so white lands a few 1e-5 off white: map it
    // back onto white (relative colorimetric), and sRGB primaries onto exactly sRGB.
    for row in &mut m {
        let sum: f64 = row.iter().sum();
        if !(0.5..=2.0).contains(&sum) {
            return None;
        }
        row.iter_mut().for_each(|v| *v /= sum);
    }
    if is_identity(&m) {
        m = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    m.iter().flatten().all(|v| v.is_finite()).then_some(m)
}

fn is_identity(m: &[[f64; 3]; 3]) -> bool {
    (0..3).all(|r| (0..3).all(|c| (m[r][c] - if r == c { 1.0 } else { 0.0 }).abs() < 1e-3))
}

/// Reads a profile for samples with `color_channels` color channels. `Ok(None)` means the profile is
/// sRGB, so the exact sRGB curve does the job.
pub(crate) fn prepare(icc: &[u8], color_channels: usize) -> Result<Option<IccTransform>, String> {
    let profile = ColorProfile::new_from_slice(icc).map_err(|e| format!("unreadable profile: {e}"))?;
    let description = profile.description.as_ref().and_then(text);
    let has_luts = profile.lut_a_to_b_perceptual.is_some()
        || profile.lut_a_to_b_colorimetric.is_some()
        || profile.lut_a_to_b_saturation.is_some();
    let kind = match profile.color_space {
        DataColorSpace::Rgb if !has_luts => {
            let curves = [&profile.red_trc, &profile.green_trc, &profile.blue_trc]
                .map(|c| c.clone().map(Curve).filter(Curve::valid));
            let matrix = to_srgb(&profile);
            match (curves, matrix) {
                ([Some(r), Some(g), Some(b)], Some(matrix)) => {
                    if is_identity(&matrix) && [&r, &g, &b].iter().all(|c| c.is_srgb()) {
                        return Ok(None);
                    }
                    Kind::Shaper {
                        curves: [r, g, b],
                        matrix,
                    }
                }
                _ => return Err("an RGB profile without usable curves and colorants".into()),
            }
        }
        DataColorSpace::Rgb => {
            let mut linear = ColorProfile::new_srgb();
            let identity = ToneReprCurve::Parametric(vec![1.0]);
            linear.red_trc = Some(identity.clone());
            linear.green_trc = Some(identity.clone());
            linear.blue_trc = Some(identity);
            linear.cicp = None;
            let options = TransformOptions {
                prefer_fixed_point: false,
                allow_use_cicp_transfer: false,
                ..TransformOptions::default()
            };
            Kind::Lut(
                profile
                    .create_transform_f64(Layout::Rgb, &linear, Layout::Rgb, options)
                    .map_err(|e| format!("cannot convert from this profile: {e}"))?,
            )
        }
        DataColorSpace::Gray => {
            if color_channels != 1 {
                return Err("a gray profile on a color image".into());
            }
            let curve = profile
                .gray_trc
                .clone()
                .map(Curve)
                .filter(Curve::valid)
                .ok_or("a gray profile without a curve")?;
            if curve.is_srgb() {
                return Ok(None);
            }
            Kind::Gray(curve)
        }
        other => return Err(format!("{other:?} profiles are not supported")),
    };
    Ok(Some(IccTransform { kind, description }))
}

impl IccTransform {
    /// Whether the result has one channel.
    pub(crate) fn gray(&self) -> bool {
        matches!(self.kind, Kind::Gray(_))
    }

    /// Converts code values (`0..=max`, `channels` of 1 or 3 interleaved) to linear light: one
    /// channel for a gray profile, else three.
    pub(crate) fn convert(&self, codes: &[u16], channels: usize, max: u16) -> Result<Vec<f32>, String> {
        let table =
            |curve: &Curve| -> Vec<f64> { (0..=max).map(|i| curve.eval(f64::from(i) / f64::from(max))).collect() };
        match &self.kind {
            Kind::Gray(curve) => {
                let t = table(curve);
                Ok(codes.iter().map(|&v| t[usize::from(v)] as f32).collect())
            }
            Kind::Shaper { curves, matrix } => {
                let t = curves.each_ref().map(table);
                let mut out = Vec::with_capacity(codes.len() / channels * 3);
                for px in codes.chunks_exact(channels) {
                    let rgb = if channels == 1 {
                        [px[0]; 3]
                    } else {
                        [px[0], px[1], px[2]]
                    };
                    let lin = [0, 1, 2].map(|c| t[c][usize::from(rgb[c])]);
                    for row in matrix {
                        out.push((row[0] * lin[0] + row[1] * lin[1] + row[2] * lin[2]) as f32);
                    }
                }
                Ok(out)
            }
            Kind::Lut(executor) => {
                let scale = f64::from(max);
                let input: Vec<f64> = if channels == 1 {
                    codes.iter().flat_map(|&v| [f64::from(v) / scale; 3]).collect()
                } else {
                    codes.iter().map(|&v| f64::from(v) / scale).collect()
                };
                let mut out = vec![0.0; input.len()];
                for (src, dst) in input.chunks(3 * 65_536).zip(out.chunks_mut(3 * 65_536)) {
                    executor
                        .transform(src, dst)
                        .map_err(|e| format!("color conversion failed: {e}"))?;
                }
                Ok(out.into_iter().map(|v| v as f32).collect())
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A Display P3 profile, as cameras and phones embed.
    pub(crate) fn display_p3() -> Vec<u8> {
        ColorProfile::new_display_p3().encode().unwrap()
    }

    /// sRGB primaries with a linear curve: samples are linear light already.
    pub(crate) fn linear_profile() -> Vec<u8> {
        let mut profile = ColorProfile::new_srgb();
        let linear = ToneReprCurve::Parametric(vec![1.0]);
        profile.red_trc = Some(linear.clone());
        profile.green_trc = Some(linear.clone());
        profile.blue_trc = Some(linear);
        profile.cicp = None;
        profile.encode().unwrap()
    }

    #[test]
    fn srgb_profiles_are_recognised() {
        let srgb = ColorProfile::new_srgb().encode().unwrap();
        assert!(prepare(&srgb, 3).unwrap().is_none());
        assert!(prepare(&display_p3(), 3).unwrap().is_some());
        assert!(prepare(&[1, 2, 3], 3).is_err());
        let gray = ColorProfile::new_gray_with_gamma(2.2).encode().unwrap();
        assert!(prepare(&gray, 3).is_err());
        assert!(prepare(&gray, 1).unwrap().unwrap().gray());
    }

    #[test]
    fn linear_profiles_keep_sixteen_bits() {
        let t = prepare(&linear_profile(), 3).unwrap().unwrap();
        let codes: Vec<u16> = (0..=65535u16).collect();
        let out = t.convert(&codes, 1, 65535).unwrap();
        for (i, &v) in codes.iter().enumerate() {
            let expected = f32::from(v) / 65535.0;
            assert!((out[i * 3] - expected).abs() < 0.25 / 65535.0, "{v}: {}", out[i * 3]);
        }
    }

    #[test]
    fn display_p3_red_is_outside_srgb() {
        let t = prepare(&display_p3(), 3).unwrap().unwrap();
        let out = t.convert(&[65535, 0, 0, 65535, 65535, 65535], 3, 65535).unwrap();
        // P3 red in linear sRGB is about (1.2249, -0.0421, -0.0196); white stays white.
        assert!(
            (out[0] - 1.2249).abs() < 2e-3 && (out[1] + 0.0421).abs() < 2e-3,
            "{out:?}"
        );
        assert!(out[3..].iter().all(|v| (v - 1.0).abs() < 1e-3), "{out:?}");
    }
}
