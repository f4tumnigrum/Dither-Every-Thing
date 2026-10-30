use crate::{Rgb8, builtin, formats, linear_to_oklab};

/// The most colors a palette may have, so an index fits in a `u8`.
pub const MAX_COLORS: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PaletteError {
    #[error("a palette needs at least one color")]
    Empty,
    #[error("{0} colors is more than the {MAX_COLORS} a palette may have")]
    TooMany(usize),
    #[error("line {line}: {problem}")]
    Line { line: usize, problem: String },
    #[error("not a palette file this build reads")]
    UnknownFormat,
    #[error("no palette named {0:?}")]
    UnknownName(String),
}

/// An ordered list of 1 to 256 colors. The order is the user's: indices, palette cycling and
/// exports keep it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Palette {
    colors: Vec<Rgb8>,
}

impl Palette {
    pub fn new(colors: Vec<Rgb8>) -> Result<Self, PaletteError> {
        match colors.len() {
            0 => Err(PaletteError::Empty),
            n if n > MAX_COLORS => Err(PaletteError::TooMany(n)),
            _ => Ok(Self { colors }),
        }
    }

    /// `levels` grays evenly spaced in sRGB code values, black first.
    ///
    /// # Panics
    /// Unless `2 <= levels <= 256`.
    pub fn gray(levels: usize) -> Self {
        assert!((2..=MAX_COLORS).contains(&levels), "{levels} gray levels");
        let colors = (0..levels)
            .map(|i| {
                let v = ((i * 255 * 2 + levels - 1) / ((levels - 1) * 2)) as u8;
                Rgb8::new(v, v, v)
            })
            .collect();
        Self { colors }
    }

    /// A built-in name (`gameboy`, `gray-8`), or a list of hex colors (`#000,#fff`).
    pub fn named(text: &str) -> Result<Self, PaletteError> {
        let text = text.trim();
        if let Some(palette) = builtin(text) {
            return Ok(palette);
        }
        if text.contains(',') || text.starts_with('#') {
            let colors = text
                .split(',')
                .map(|item| {
                    Rgb8::parse(item).ok_or_else(|| PaletteError::Line {
                        line: 1,
                        problem: item.into(),
                    })
                })
                .collect::<Result<_, _>>()?;
            return Self::new(colors);
        }
        Err(PaletteError::UnknownName(text.into()))
    }

    /// Reads a palette file: GIMP `.gpl`, JASC `.pal`, Paint.NET `.txt`, Adobe `.act`, `.ase` and
    /// `.aco`, or `.hex`. `extension` breaks ties; without it the format is sniffed.
    pub fn read(bytes: &[u8], extension: Option<&str>) -> Result<Self, PaletteError> {
        formats::read(bytes, extension)
    }

    /// The distinct colors of a palette image (one pixel or block per color), in the order they
    /// first appear. Fails with the number of distinct colors when there are more than
    /// [`MAX_COLORS`].
    pub fn from_pixels(pixels: impl IntoIterator<Item = Rgb8>) -> Result<Self, PaletteError> {
        let mut seen = std::collections::BTreeSet::new();
        let mut colors = Vec::new();
        for pixel in pixels {
            if seen.insert(pixel) && colors.len() <= MAX_COLORS {
                colors.push(pixel);
            }
        }
        match seen.len() {
            n if n > MAX_COLORS => Err(PaletteError::TooMany(n)),
            _ => Self::new(colors),
        }
    }

    /// [`Palette::from_pixels`] of an image in linear light, each pixel rounded to 8-bit sRGB.
    /// Alpha is ignored.
    pub fn from_image(image: &dither_base::Image) -> Result<Self, PaletteError> {
        let planes = image.color_planes();
        let n = planes.first().map_or(0, dither_base::Plane::len);
        let pixel = |i: usize| match planes {
            [gray] => {
                let v = gray.as_slice()[i];
                Rgb8::from_linear([v, v, v])
            }
            _ => Rgb8::from_linear([0, 1, 2].map(|c| planes[c].as_slice()[i])),
        };
        Self::from_pixels((0..n).map(pixel))
    }

    pub fn colors(&self) -> &[Rgb8] {
        &self.colors
    }

    pub fn len(&self) -> usize {
        self.colors.len()
    }

    /// Always false: a palette has at least one color.
    pub fn is_empty(&self) -> bool {
        false
    }

    pub fn is_gray(&self) -> bool {
        self.colors.iter().all(|c| c.is_gray())
    }

    /// How far the colors stray from the line that best fits them in OKLab, in OKLab units: 0 for
    /// grays and for two colors. A small value means the palette is a ramp of one hue, which works
    /// best quantized by tone rather than by nearest color.
    pub fn ramp_deviation(&self) -> f32 {
        let points: Vec<[f32; 3]> = self.colors.iter().map(|c| linear_to_oklab(c.linear())).collect();
        if points.len() <= 2 {
            return 0.0;
        }
        let n = points.len() as f32;
        let mean = [0, 1, 2].map(|i| points.iter().map(|p| p[i]).sum::<f32>() / n);
        let centred: Vec<[f32; 3]> = points.iter().map(|p| [0, 1, 2].map(|i| p[i] - mean[i])).collect();
        let covariance = [0, 1, 2].map(|i| [0, 1, 2].map(|j| centred.iter().map(|p| p[i] * p[j]).sum::<f32>()));
        // The principal axis by power iteration, from a start that no palette's axis is orthogonal to in practice.
        let mut axis = [0.8f32, 0.48, 0.36];
        for _ in 0..64 {
            let next = [0, 1, 2].map(|i| (0..3).map(|j| covariance[i][j] * axis[j]).sum::<f32>());
            let length = next.iter().map(|v| v * v).sum::<f32>().sqrt();
            if length < 1e-12 {
                return 0.0;
            }
            axis = next.map(|v| v / length);
        }
        centred
            .iter()
            .map(|p| {
                let along: f32 = (0..3).map(|i| p[i] * axis[i]).sum();
                (0..3).map(|i| (p[i] - along * axis[i]).powi(2)).sum::<f32>().sqrt()
            })
            .fold(0.0, f32::max)
    }

    /// Whether the palette is a ramp by [`Palette::ramp_deviation`]. The built-in ramps stay under 0.05
    /// and the built-in color palettes over 0.13.
    pub fn is_ramp(&self) -> bool {
        self.ramp_deviation() < 0.08
    }

    /// The colors as `[r, g, b, r, g, b, …]`, as PNG and GIF store them.
    pub fn to_rgb_bytes(&self) -> Vec<u8> {
        self.colors.iter().flat_map(|c| [c.r, c.g, c.b]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gray_levels_span_black_to_white() {
        let colors: Vec<u8> = Palette::gray(4).colors().iter().map(|c| c.r).collect();
        assert_eq!(colors, [0, 85, 170, 255]);
        assert_eq!(Palette::gray(256).colors()[128].r, 128);
    }

    #[test]
    fn ramps_are_told_from_color_palettes() {
        assert!(Palette::gray(16).ramp_deviation() < 1e-4);
        for name in ["1bit", "gameboy", "gameboy-bgb", "gray-8"] {
            assert!(Palette::named(name).unwrap().is_ramp(), "{name}");
        }
        for name in ["c64", "pico-8", "sweetie-16", "cga-1-high", "teletext"] {
            assert!(!Palette::named(name).unwrap().is_ramp(), "{name}");
        }
    }

    #[test]
    fn palettes_from_pixels_keep_first_seen_order() {
        let pixels = [0x112233, 0xffffff, 0x112233, 0x000000, 0xffffff].map(Rgb8::from_u32);
        let colors: Vec<String> = Palette::from_pixels(pixels)
            .unwrap()
            .colors()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(colors, ["#112233", "#ffffff", "#000000"]);
        let many = (0..300u32).map(|i| Rgb8::from_u32(i * 997));
        assert_eq!(Palette::from_pixels(many), Err(PaletteError::TooMany(300)));
        assert_eq!(Palette::from_pixels(std::iter::empty()), Err(PaletteError::Empty));
        let exactly = (0..256u32).chain(0..256).map(Rgb8::from_u32);
        assert_eq!(Palette::from_pixels(exactly).unwrap().len(), 256);
    }

    #[test]
    fn named_lists_and_errors() {
        assert_eq!(
            Palette::named("#000, #fff").unwrap().colors(),
            &[Rgb8::BLACK, Rgb8::WHITE]
        );
        assert_eq!(Palette::named("nope"), Err(PaletteError::UnknownName("nope".into())));
        assert_eq!(Palette::new(vec![]), Err(PaletteError::Empty));
        assert_eq!(Palette::new(vec![Rgb8::BLACK; 257]), Err(PaletteError::TooMany(257)));
    }
}
