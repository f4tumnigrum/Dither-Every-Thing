//! 3D LUTs from `.cube` files (Adobe's Cube LUT Specification 1.0, with DaVinci Resolve's 1D
//! shaper and input-range extensions), applied with trilinear or tetrahedral interpolation.

use dither_base::{CancelToken, Cancelled, Image};

use crate::encoding::Encoding;
use crate::pixel::map_rgb;

/// Why a `.cube` file could not be read.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CubeError {
    #[error("line {line}: {message}")]
    Syntax { line: usize, message: String },
    #[error("expected {expected} table entries, found {found}")]
    Count { expected: usize, found: usize },
    #[error("the file has no LUT_1D_SIZE or LUT_3D_SIZE")]
    NoTable,
    #[error("the file is not text")]
    NotText,
}

/// A 1D table: one curve per channel, `size` entries each.
#[derive(Debug, Clone, PartialEq)]
pub struct Table1 {
    pub size: usize,
    pub domain_min: [f32; 3],
    pub domain_max: [f32; 3],
    pub data: Vec<[f32; 3]>,
}

/// A 3D table of `size³` colours, red changing fastest, then green, then blue.
#[derive(Debug, Clone, PartialEq)]
pub struct Table3 {
    pub size: usize,
    pub domain_min: [f32; 3],
    pub domain_max: [f32; 3],
    pub data: Vec<[f32; 3]>,
}

/// How a 3D table is read between its grid points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LutInterpolation {
    /// The 8 corners of the cell, weighted by distance along each axis.
    Trilinear,
    /// The 4 corners of the tetrahedron of the cell the colour is in (Kasson, Nin, Plouffe &
    /// Hafner 1995): smoother along the gray axis and what most grading tools use.
    #[default]
    Tetrahedral,
}

impl LutInterpolation {
    pub const ALL: [LutInterpolation; 2] = [LutInterpolation::Tetrahedral, LutInterpolation::Trilinear];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Trilinear => "trilinear",
            Self::Tetrahedral => "tetrahedral",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|i| i.name() == name)
    }
}

/// A parsed `.cube` file: an optional 1D shaper, then an optional 3D table (at least one).
#[derive(Debug, Clone, PartialEq)]
pub struct Cube {
    pub title: Option<String>,
    pub shaper: Option<Table1>,
    pub table: Option<Table3>,
}

/// How [`Cube::apply`] feeds an image to a LUT.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CubeOptions {
    pub interpolation: LutInterpolation,
    /// The values the LUT expects: sRGB-encoded for most creative LUTs.
    pub encoding: Encoding,
    /// How much of the change to keep, `0..=1`, mixed in linear light.
    pub amount: f32,
}

const MAX_3D: usize = 256;
const MAX_1D: usize = 65_536;

fn floats<const N: usize>(words: &[&str], line: usize) -> Result<[f32; N], CubeError> {
    let syntax = |message: String| CubeError::Syntax { line, message };
    if words.len() != N {
        return Err(syntax(format!("expected {N} numbers, found {}", words.len())));
    }
    let mut out = [0.0; N];
    for (o, w) in out.iter_mut().zip(words) {
        *o = w
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| syntax(format!("{w:?} is not a number")))?;
    }
    Ok(out)
}

impl Cube {
    /// Reads a `.cube` file. Comments (`#`) and unknown keywords are skipped; numbers may be in
    /// any float notation. With both sizes, the 1D entries come first, as Resolve writes them.
    pub fn parse(bytes: &[u8]) -> Result<Self, CubeError> {
        let text = std::str::from_utf8(bytes).map_err(|_| CubeError::NotText)?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut title = None;
        let (mut size1, mut size3) = (None, None);
        let (mut min, mut max) = ([0.0f32; 3], [1.0f32; 3]);
        let (mut range1, mut range3): (Option<[f32; 2]>, Option<[f32; 2]>) = (None, None);
        let mut data: Vec<[f32; 3]> = Vec::new();
        for (i, raw) in text.lines().enumerate() {
            let line = i + 1;
            let content = raw.split('#').next().unwrap_or("").trim();
            if content.is_empty() {
                continue;
            }
            let words: Vec<&str> = content.split_whitespace().collect();
            let keyword = words[0];
            let syntax = |message: &str| CubeError::Syntax {
                line,
                message: message.into(),
            };
            let size = |limit: usize| -> Result<usize, CubeError> {
                let [n] = floats::<1>(&words[1..], line)?;
                let whole = n as usize;
                if n.fract() != 0.0 || !(2..=limit).contains(&whole) {
                    return Err(syntax(&format!("size must be a whole number from 2 to {limit}")));
                }
                Ok(whole)
            };
            if keyword.starts_with(|c: char| c.is_ascii_alphabetic()) {
                if !data.is_empty() {
                    return Err(syntax("keywords must come before the table"));
                }
                match keyword {
                    "TITLE" => {
                        let rest = content["TITLE".len()..].trim();
                        title = Some(rest.trim_matches('"').to_string());
                    }
                    "LUT_1D_SIZE" => size1 = Some(size(MAX_1D)?),
                    "LUT_3D_SIZE" => size3 = Some(size(MAX_3D)?),
                    "DOMAIN_MIN" => min = floats::<3>(&words[1..], line)?,
                    "DOMAIN_MAX" => max = floats::<3>(&words[1..], line)?,
                    "LUT_1D_INPUT_RANGE" => range1 = Some(floats::<2>(&words[1..], line)?),
                    "LUT_3D_INPUT_RANGE" => range3 = Some(floats::<2>(&words[1..], line)?),
                    _ => {}
                }
                continue;
            }
            data.push(floats::<3>(&words, line)?);
        }
        if size1.is_none() && size3.is_none() {
            return Err(CubeError::NoTable);
        }
        let expected = size1.unwrap_or(0) + size3.map_or(0, |n| n * n * n);
        if data.len() != expected {
            return Err(CubeError::Count {
                expected,
                found: data.len(),
            });
        }
        let domain = |range: Option<[f32; 2]>| match range {
            Some([lo, hi]) => ([lo; 3], [hi; 3]),
            None => (min, max),
        };
        let mut rest = data.into_iter();
        let shaper = size1.map(|size| {
            let (domain_min, domain_max) = domain(range1);
            Table1 {
                size,
                domain_min,
                domain_max,
                data: rest.by_ref().take(size).collect(),
            }
        });
        let table = size3.map(|size| {
            let (domain_min, domain_max) = domain(range3);
            Table3 {
                size,
                domain_min,
                domain_max,
                data: rest.collect(),
            }
        });
        Ok(Self { title, shaper, table })
    }

    /// The identity 3D LUT of `size` points per side, as `.cube` text: for tests and as a template.
    pub fn identity_text(size: usize) -> String {
        let mut text = format!("TITLE \"identity\"\nLUT_3D_SIZE {size}\n");
        let step = (size.max(2) - 1) as f32;
        for b in 0..size {
            for g in 0..size {
                for r in 0..size {
                    text.push_str(&format!(
                        "{} {} {}\n",
                        r as f32 / step,
                        g as f32 / step,
                        b as f32 / step
                    ));
                }
            }
        }
        text
    }

    /// The LUT's output for an encoded colour.
    pub fn map(&self, rgb: [f32; 3], interpolation: LutInterpolation) -> [f32; 3] {
        let mut c = rgb;
        if let Some(shaper) = &self.shaper {
            c = shaper.map(c);
        }
        if let Some(table) = &self.table {
            c = table.map(c, interpolation);
        }
        c
    }

    /// Runs the image through the LUT (gray images become RGB). Values outside the LUT's domain
    /// clamp to its edges.
    pub fn apply(&self, image: &Image, options: CubeOptions, cancel: &CancelToken) -> Result<Image, Cancelled> {
        let (encoding, amount) = (options.encoding, options.amount.clamp(0.0, 1.0));
        map_rgb(image, cancel, |rgb| {
            let out = self
                .map(rgb.map(|v| encoding.encode(v)), options.interpolation)
                .map(|v| encoding.decode(v));
            if amount >= 1.0 {
                out
            } else {
                [0, 1, 2].map(|i| rgb[i] + (out[i] - rgb[i]) * amount)
            }
        })
    }
}

/// The grid coordinate of `v` along an axis of `size` points over `lo..=hi`: the cell and the
/// fraction into it.
#[inline]
fn grid(v: f32, lo: f32, hi: f32, size: usize) -> (usize, f32) {
    let span = hi - lo;
    let t = if span.abs() > 1e-12 { (v - lo) / span } else { 0.0 };
    let x = t.clamp(0.0, 1.0) * (size - 1) as f32;
    let i = (x as usize).min(size - 2);
    (i, x - i as f32)
}

impl Table1 {
    pub fn map(&self, rgb: [f32; 3]) -> [f32; 3] {
        [0, 1, 2].map(|c| {
            let (i, f) = grid(rgb[c], self.domain_min[c], self.domain_max[c], self.size);
            let (a, b) = (self.data[i][c], self.data[i + 1][c]);
            a + (b - a) * f
        })
    }
}

impl Table3 {
    #[inline]
    fn at(&self, r: usize, g: usize, b: usize) -> [f32; 3] {
        self.data[r + self.size * (g + self.size * b)]
    }

    pub fn map(&self, rgb: [f32; 3], interpolation: LutInterpolation) -> [f32; 3] {
        let n = self.size;
        let (r, fr) = grid(rgb[0], self.domain_min[0], self.domain_max[0], n);
        let (g, fg) = grid(rgb[1], self.domain_min[1], self.domain_max[1], n);
        let (b, fb) = grid(rgb[2], self.domain_min[2], self.domain_max[2], n);
        let c000 = self.at(r, g, b);
        let c111 = self.at(r + 1, g + 1, b + 1);
        let lerp = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
        match interpolation {
            LutInterpolation::Trilinear => {
                let c100 = self.at(r + 1, g, b);
                let c010 = self.at(r, g + 1, b);
                let c110 = self.at(r + 1, g + 1, b);
                let c001 = self.at(r, g, b + 1);
                let c101 = self.at(r + 1, g, b + 1);
                let c011 = self.at(r, g + 1, b + 1);
                let near = lerp(lerp(c000, c100, fr), lerp(c010, c110, fr), fg);
                let far = lerp(lerp(c001, c101, fr), lerp(c011, c111, fr), fg);
                lerp(near, far, fb)
            }
            LutInterpolation::Tetrahedral => {
                // Walk from c000 to c111 along the axes in order of their fractions.
                let (first, second, w) = if fr > fg {
                    if fg > fb {
                        (self.at(r + 1, g, b), self.at(r + 1, g + 1, b), [fr, fg, fb])
                    } else if fr > fb {
                        (self.at(r + 1, g, b), self.at(r + 1, g, b + 1), [fr, fb, fg])
                    } else {
                        (self.at(r, g, b + 1), self.at(r + 1, g, b + 1), [fb, fr, fg])
                    }
                } else if fb > fg {
                    (self.at(r, g, b + 1), self.at(r, g + 1, b + 1), [fb, fg, fr])
                } else if fb > fr {
                    (self.at(r, g + 1, b), self.at(r, g + 1, b + 1), [fg, fb, fr])
                } else {
                    (self.at(r, g + 1, b), self.at(r + 1, g + 1, b), [fg, fr, fb])
                };
                [0, 1, 2].map(|i| {
                    c000[i] + w[0] * (first[i] - c000[i]) + w[1] * (second[i] - first[i]) + w[2] * (c111[i] - second[i])
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_is_the_identity_both_ways() {
        let cube = Cube::parse(Cube::identity_text(17).as_bytes()).unwrap();
        assert_eq!(cube.title.as_deref(), Some("identity"));
        for interpolation in LutInterpolation::ALL {
            for rgb in [
                [0.0, 0.0, 0.0],
                [0.13, 0.77, 0.5],
                [0.9, 0.2, 0.31],
                [1.0, 1.0, 1.0],
                [0.5, 0.5, 0.5],
            ] {
                let out = cube.map(rgb, interpolation);
                assert!(
                    out.iter().zip(rgb).all(|(a, b)| (a - b).abs() < 1e-5),
                    "{interpolation:?} {out:?}"
                );
            }
        }
    }

    #[test]
    fn interpolations_agree_on_grid_points_and_differ_inside() {
        // A table whose output red is the product of the inputs: not linear inside a cell.
        let mut text = String::from("LUT_3D_SIZE 2\n");
        for b in 0..2 {
            for g in 0..2 {
                for r in 0..2 {
                    text.push_str(&format!("{} {g} {b}\n", r * g * b));
                }
            }
        }
        let cube = Cube::parse(text.as_bytes()).unwrap();
        let corner = [1.0, 1.0, 0.0];
        assert_eq!(
            cube.map(corner, LutInterpolation::Trilinear),
            cube.map(corner, LutInterpolation::Tetrahedral)
        );
        let inside = [0.5, 0.5, 0.5];
        let tri = cube.map(inside, LutInterpolation::Trilinear)[0];
        let tet = cube.map(inside, LutInterpolation::Tetrahedral)[0];
        assert!((tri - 0.125).abs() < 1e-6, "{tri}");
        assert!((tet - 0.5).abs() < 1e-6, "{tet}");
    }

    #[test]
    fn reads_shapers_domains_and_comments() {
        let text = "\u{feff}# made by hand\nTITLE \"shaped\"\nLUT_1D_SIZE 2\nLUT_3D_SIZE 2\nLUT_1D_INPUT_RANGE 0 2\nLUT_3D_INPUT_RANGE 0 1\n\
                    0 0 0\n1 1 1 # shaper halves\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n";
        let cube = Cube::parse(text.as_bytes()).unwrap();
        let shaper = cube.shaper.as_ref().unwrap();
        assert_eq!((shaper.size, shaper.domain_max), (2, [2.0; 3]));
        let out = cube.map([1.0, 0.5, 2.0], LutInterpolation::Tetrahedral);
        assert!(
            out.iter().zip([0.5, 0.25, 1.0]).all(|(a, b)| (a - b).abs() < 1e-6),
            "{out:?}"
        );
    }

    #[test]
    fn rejects_broken_files() {
        assert_eq!(Cube::parse(b"TITLE \"x\"\n"), Err(CubeError::NoTable));
        assert_eq!(
            Cube::parse(b"LUT_3D_SIZE 2\n0 0 0\n"),
            Err(CubeError::Count { expected: 8, found: 1 })
        );
        assert!(matches!(
            Cube::parse(b"LUT_3D_SIZE 2\n0 0 zero\n"),
            Err(CubeError::Syntax { line: 2, .. })
        ));
        assert!(matches!(
            Cube::parse(b"LUT_3D_SIZE 1\n"),
            Err(CubeError::Syntax { line: 1, .. })
        ));
        assert!(matches!(
            Cube::parse(b"LUT_3D_SIZE 999\n"),
            Err(CubeError::Syntax { .. })
        ));
        assert_eq!(Cube::parse(&[0xff, 0xfe]), Err(CubeError::NotText));
    }
}
