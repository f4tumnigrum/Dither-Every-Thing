//! What encoders are given, and the interleaved rasters they turn it into.

use std::collections::HashMap;

use dither_base::{Bitmap1, Image, Transfer};
use dither_color::transfer::{encode_u8, linear_to_srgb};
use dither_color::{Indexed, Rgb8};
use dither_graph::Rational;

use crate::Error;
use crate::decode::{MAX_ALLOC, MAX_SIDE};

/// A picture to encode: a dithered result, a two-color bitmap or a linear-light image.
#[derive(Debug, Clone, Copy)]
pub enum Picture<'a> {
    Indexed(&'a Indexed),
    /// Bits that are off take the first color, bits that are on the second, as
    /// `convert.indexed_to_bitmap` packs them.
    Bitmap(&'a Bitmap1, [Rgb8; 2]),
    /// Linear light (or sRGB-encoded when its transfer says so); encoders write sRGB.
    Image(&'a Image),
}

impl<'a> From<&'a Indexed> for Picture<'a> {
    fn from(indexed: &'a Indexed) -> Self {
        Self::Indexed(indexed)
    }
}

impl<'a> From<&'a Image> for Picture<'a> {
    fn from(image: &'a Image) -> Self {
        Self::Image(image)
    }
}

impl<'a> From<&'a Bitmap1> for Picture<'a> {
    /// Black where bits are off and white where they are on, like the `1bit` palette.
    fn from(bits: &'a Bitmap1) -> Self {
        Self::Bitmap(bits, [Rgb8::BLACK, Rgb8::WHITE])
    }
}

impl Picture<'_> {
    pub fn width(&self) -> u32 {
        match self {
            Self::Indexed(i) => i.width(),
            Self::Bitmap(b, _) => b.width(),
            Self::Image(i) => i.width(),
        }
    }

    pub fn height(&self) -> u32 {
        match self {
            Self::Indexed(i) => i.height(),
            Self::Bitmap(b, _) => b.height(),
            Self::Image(i) => i.height(),
        }
    }
}

/// One frame of an animation.
#[derive(Debug, Clone, Copy)]
pub struct Frame<'a> {
    pub picture: Picture<'a>,
    /// How long the frame shows, in seconds.
    pub delay: Rational,
}

impl<'a> Frame<'a> {
    pub fn new(picture: impl Into<Picture<'a>>, delay: Rational) -> Self {
        Self {
            picture: picture.into(),
            delay,
        }
    }
}

/// Palette indices, one byte per pixel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Paletted {
    pub width: u32,
    pub height: u32,
    pub indices: Vec<u8>,
    pub palette: Vec<Rgb8>,
    /// The index that stands for transparent pixels.
    pub transparent: Option<u8>,
}

/// Interleaved sRGB samples with straight alpha last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Samples {
    pub width: u32,
    pub height: u32,
    /// 1 (gray), 2 (gray, alpha), 3 (RGB) or 4 (RGBA).
    pub channels: u8,
    pub data: SampleData,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SampleData {
    U8(Vec<u8>),
    U16(Vec<u16>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Raster {
    Paletted(Paletted),
    Samples(Samples),
}

/// Checks that a `width`×`height` image of `bytes_per_pixel` stays inside the size and memory limits.
pub(crate) fn check_size(width: u64, height: u64, bytes_per_pixel: u64) -> Result<(), Error> {
    if width > u64::from(MAX_SIDE) || height > u64::from(MAX_SIDE) {
        return Err(Error::TooLarge {
            width,
            height,
            limit: MAX_SIDE,
        });
    }
    if width * height * bytes_per_pixel > MAX_ALLOC {
        return Err(Error::Limit(format!(
            "{width}×{height} at {bytes_per_pixel} bytes a pixel needs more than {MAX_ALLOC} bytes"
        )));
    }
    Ok(())
}

fn scaled_size(width: u32, height: u32, scale: u32, bytes_per_pixel: u64) -> Result<(u32, u32), Error> {
    let (w, h) = (
        u64::from(width) * u64::from(scale),
        u64::from(height) * u64::from(scale),
    );
    check_size(w, h, bytes_per_pixel)?;
    Ok((w as u32, h as u32))
}

/// Repeats each of `width`×`height` elements of `cells` (each `per` long) into a `scale`× larger grid.
fn enlarge<T: Copy>(data: &[T], width: u32, height: u32, per: usize, scale: u32) -> Vec<T> {
    if scale == 1 {
        return data.to_vec();
    }
    let (w, s) = (width as usize, scale as usize);
    let mut out = Vec::with_capacity(data.len() * s * s);
    for y in 0..height as usize {
        let row = &data[y * w * per..(y + 1) * w * per];
        let start = out.len();
        for px in row.chunks_exact(per) {
            for _ in 0..s {
                out.extend_from_slice(px);
            }
        }
        let end = out.len();
        for _ in 1..s {
            out.extend_from_within(start..end);
        }
    }
    out
}

/// A linear-light sample as a 16-bit sRGB code value.
pub(crate) fn encode_u16(v: f32) -> u16 {
    (linear_to_srgb(v.clamp(0.0, 1.0)) * 65535.0 + 0.5) as u16
}

impl Picture<'_> {
    /// The picture as a raster `scale` times larger: indices for indexed pictures and bitmaps,
    /// samples (16-bit when `sixteen`) for images.
    pub(crate) fn raster(&self, scale: u32, sixteen: bool) -> Result<Raster, Error> {
        let scale = scale.max(1);
        match *self {
            Self::Indexed(indexed) => {
                let (w, h) = scaled_size(indexed.width(), indexed.height(), scale, 1)?;
                let indices = enlarge(
                    indexed.indices().as_slice(),
                    indexed.width(),
                    indexed.height(),
                    1,
                    scale,
                );
                Ok(Raster::Paletted(Paletted {
                    width: w,
                    height: h,
                    indices,
                    palette: indexed.palette().colors().to_vec(),
                    transparent: None,
                }))
            }
            Self::Bitmap(bits, colors) => {
                let (w, h) = scaled_size(bits.width(), bits.height(), scale, 1)?;
                let plane = bits.to_plane();
                let indices = enlarge(plane.as_slice(), bits.width(), bits.height(), 1, scale);
                Ok(Raster::Paletted(Paletted {
                    width: w,
                    height: h,
                    indices,
                    palette: colors.to_vec(),
                    transparent: None,
                }))
            }
            Self::Image(image) => {
                let channels = image.layout().channels();
                let per = if sixteen { 2 } else { 1 };
                let (w, h) = scaled_size(image.width(), image.height(), scale, (channels * per) as u64)?;
                let color = image.layout().color_channels();
                let srgb = image.transfer() == Transfer::Srgb;
                let planes = image.planes();
                let n = (image.width() * image.height()) as usize;
                let data = if sixteen {
                    let mut out = Vec::with_capacity(n * channels);
                    for i in 0..n {
                        for (c, plane) in planes.iter().enumerate() {
                            let v = plane.as_slice()[i];
                            out.push(if c < color && !srgb {
                                encode_u16(v)
                            } else {
                                (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16
                            });
                        }
                    }
                    SampleData::U16(enlarge(&out, image.width(), image.height(), channels, scale))
                } else {
                    let mut out = Vec::with_capacity(n * channels);
                    for i in 0..n {
                        for (c, plane) in planes.iter().enumerate() {
                            let v = plane.as_slice()[i];
                            out.push(if c < color && !srgb {
                                encode_u8(v)
                            } else {
                                (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
                            });
                        }
                    }
                    SampleData::U8(enlarge(&out, image.width(), image.height(), channels, scale))
                };
                Ok(Raster::Samples(Samples {
                    width: w,
                    height: h,
                    channels: channels as u8,
                    data,
                }))
            }
        }
    }
}

impl Raster {
    pub(crate) fn width(&self) -> u32 {
        match self {
            Self::Paletted(p) => p.width,
            Self::Samples(s) => s.width,
        }
    }

    pub(crate) fn height(&self) -> u32 {
        match self {
            Self::Paletted(p) => p.height,
            Self::Samples(s) => s.height,
        }
    }

    pub(crate) fn has_alpha(&self) -> bool {
        match self {
            Self::Paletted(p) => p.transparent.is_some(),
            Self::Samples(s) => s.channels % 2 == 0,
        }
    }

    /// 8-bit RGBA, straight alpha.
    pub(crate) fn rgba8(&self) -> Vec<u8> {
        match self {
            Self::Paletted(p) => {
                let mut out = Vec::with_capacity(p.indices.len() * 4);
                for &i in &p.indices {
                    let c = p.palette[usize::from(i)];
                    let a = if p.transparent == Some(i) { 0 } else { 255 };
                    out.extend_from_slice(&[c.r, c.g, c.b, a]);
                }
                out
            }
            Self::Samples(s) => {
                let eight = s.to_u8();
                let mut out = Vec::with_capacity((s.width * s.height) as usize * 4);
                for px in eight.chunks_exact(usize::from(s.channels)) {
                    match px {
                        [v] => out.extend_from_slice(&[*v, *v, *v, 255]),
                        [v, a] => out.extend_from_slice(&[*v, *v, *v, *a]),
                        [r, g, b] => out.extend_from_slice(&[*r, *g, *b, 255]),
                        [r, g, b, a] => out.extend_from_slice(&[*r, *g, *b, *a]),
                        _ => unreachable!("1 to 4 channels"),
                    }
                }
                out
            }
        }
    }

    /// Packed `0xRRGGBBAA` pixels, for comparing frames.
    pub(crate) fn pixels(&self) -> Vec<u32> {
        self.rgba8()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&p| u32::from_be_bytes(p))
            .collect()
    }

    /// The raster as palette indices: as is when it already has a palette, else its distinct colors
    /// in first-seen order, with pixels under half alpha sharing one transparent entry.
    pub(crate) fn paletted(self) -> Result<Paletted, Error> {
        let samples = match self {
            Self::Paletted(p) => return Ok(p),
            Self::Samples(s) => s,
        };
        let (width, height) = (samples.width, samples.height);
        let rgba = Self::Samples(samples).rgba8();
        let mut palette: Vec<Rgb8> = Vec::new();
        let mut transparent = None;
        let mut seen: HashMap<u32, u8> = HashMap::new();
        let mut indices = Vec::with_capacity(rgba.len() / 4);
        for p in rgba.as_chunks::<4>().0 {
            let key = color_key(p);
            let index = match seen.get(&key) {
                Some(&i) => i,
                None => {
                    if palette.len() == 256 {
                        return Err(Error::TooManyColors(Self::count_colors(&rgba)));
                    }
                    let i = palette.len() as u8;
                    if key == u32::MAX {
                        transparent = Some(i);
                        palette.push(Rgb8::BLACK);
                    } else {
                        palette.push(Rgb8::new(p[0], p[1], p[2]));
                    }
                    seen.insert(key, i);
                    i
                }
            };
            indices.push(index);
        }
        if palette.is_empty() {
            palette.push(Rgb8::BLACK);
        }
        Ok(Paletted {
            width,
            height,
            indices,
            palette,
            transparent,
        })
    }

    fn count_colors(rgba: &[u8]) -> usize {
        let mut set: Vec<u32> = rgba.as_chunks::<4>().0.iter().map(color_key).collect();
        set.sort_unstable();
        set.dedup();
        set.len()
    }

    /// 8- or 16-bit samples with the given channel count (1 to 4), expanding palettes and
    /// adding or dropping alpha and color as needed.
    pub(crate) fn samples(&self, channels: u8) -> Samples {
        match self {
            Self::Samples(s) if s.channels == channels => s.clone(),
            Self::Samples(s) => {
                let convert = |px: &[u16], out: &mut Vec<u16>, max: u16| {
                    let (gray, alpha) = match px {
                        [v] => ([*v; 3], max),
                        [v, a] => ([*v; 3], *a),
                        [r, g, b] => ([*r, *g, *b], max),
                        [r, g, b, a] => ([*r, *g, *b], *a),
                        _ => unreachable!("1 to 4 channels"),
                    };
                    push_channels(out, gray, alpha, channels);
                };
                let data = match &s.data {
                    SampleData::U8(d) => {
                        let mut out = Vec::new();
                        for px in d.chunks_exact(usize::from(s.channels)) {
                            let wide: Vec<u16> = px.iter().map(|&v| u16::from(v)).collect();
                            convert(&wide, &mut out, 255);
                        }
                        SampleData::U8(out.into_iter().map(|v| v as u8).collect())
                    }
                    SampleData::U16(d) => {
                        let mut out = Vec::new();
                        for px in d.chunks_exact(usize::from(s.channels)) {
                            convert(px, &mut out, 65535);
                        }
                        SampleData::U16(out)
                    }
                };
                Samples {
                    width: s.width,
                    height: s.height,
                    channels,
                    data,
                }
            }
            Self::Paletted(p) => {
                let mut out = Vec::with_capacity(p.indices.len() * usize::from(channels));
                for &i in &p.indices {
                    let c = p.palette[usize::from(i)];
                    let a = if p.transparent == Some(i) { 0 } else { 255 };
                    push_channels(&mut out, [c.r, c.g, c.b].map(u16::from), a, channels);
                }
                Samples {
                    width: p.width,
                    height: p.height,
                    channels,
                    data: SampleData::U8(out.into_iter().map(|v| v as u8).collect()),
                }
            }
        }
    }
}

/// An opaque color as `0x00RRGGBB`, or `u32::MAX` for pixels under half alpha, which all count as
/// one transparent color.
fn color_key(p: &[u8; 4]) -> u32 {
    if p[3] < 128 {
        u32::MAX
    } else {
        u32::from_be_bytes([0, p[0], p[1], p[2]])
    }
}

/// Appends a pixel with `channels` channels; gray from color is the Rec. 709 luma of the code values.
fn push_channels(out: &mut Vec<u16>, [r, g, b]: [u16; 3], alpha: u16, channels: u8) {
    let gray = || {
        if r == g && g == b {
            r
        } else {
            ((2126 * u32::from(r) + 7152 * u32::from(g) + 722 * u32::from(b) + 5000) / 10000) as u16
        }
    };
    match channels {
        1 => out.push(gray()),
        2 => out.extend_from_slice(&[gray(), alpha]),
        3 => out.extend_from_slice(&[r, g, b]),
        _ => out.extend_from_slice(&[r, g, b, alpha]),
    }
}

impl Samples {
    pub(crate) fn sixteen(&self) -> bool {
        matches!(self.data, SampleData::U16(_))
    }

    /// The samples at 8 bits, rounding 16-bit ones.
    pub(crate) fn to_u8(&self) -> Vec<u8> {
        match &self.data {
            SampleData::U8(d) => d.clone(),
            SampleData::U16(d) => d
                .iter()
                .map(|&v| ((u32::from(v) * 255 + 32767) / 65535) as u8)
                .collect(),
        }
    }

    /// Whether every color sample is gray (only meaningful for 3 or 4 channels).
    pub(crate) fn is_gray(&self) -> bool {
        if self.channels < 3 {
            return true;
        }
        let per = usize::from(self.channels);
        match &self.data {
            SampleData::U8(d) => d.chunks_exact(per).all(|p| p[0] == p[1] && p[1] == p[2]),
            SampleData::U16(d) => d.chunks_exact(per).all(|p| p[0] == p[1] && p[1] == p[2]),
        }
    }

    /// Whether every alpha sample is opaque (true without alpha).
    pub(crate) fn is_opaque(&self) -> bool {
        if self.channels % 2 == 1 {
            return true;
        }
        let per = usize::from(self.channels);
        match &self.data {
            SampleData::U8(d) => d.chunks_exact(per).all(|p| p[per - 1] == 255),
            SampleData::U16(d) => d.chunks_exact(per).all(|p| p[per - 1] == 65535),
        }
    }
}

impl Paletted {
    /// Whether the palette holds exactly black and white, in either order.
    pub(crate) fn is_black_and_white(&self) -> bool {
        self.palette.len() == 2
            && self.transparent.is_none()
            && self.palette.contains(&Rgb8::BLACK)
            && self.palette.contains(&Rgb8::WHITE)
    }

    /// One bit per pixel, set where the pixel is the darker of two colors (ink), each row on a
    /// byte. The second value is false when the colors were not black and white.
    pub(crate) fn ink_bits(&self) -> (Vec<u8>, bool) {
        let luma = |c: Rgb8| 2126 * u32::from(c.r) + 7152 * u32::from(c.g) + 722 * u32::from(c.b);
        let darkest = (0..self.palette.len())
            .min_by_key(|&i| luma(self.palette[i]))
            .unwrap_or(0);
        let stride = (self.width as usize).div_ceil(8);
        let mut out = vec![0u8; stride * self.height as usize];
        for (y, row) in self.indices.chunks_exact(self.width as usize).enumerate() {
            for (x, &i) in row.iter().enumerate() {
                let ink = if self.palette.len() <= 2 {
                    usize::from(i) == darkest
                } else {
                    luma(self.palette[usize::from(i)]) < 128 * 10000
                };
                if ink {
                    out[y * stride + x / 8] |= 0x80 >> (x % 8);
                }
            }
        }
        (out, self.is_black_and_white())
    }
}

/// The smallest rectangle `(x, y, width, height)` holding every pixel that differs between two
/// frames, or `None` when they are the same.
pub(crate) fn changed_rect(previous: &[u32], current: &[u32], width: u32) -> Option<Rect> {
    let w = width as usize;
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for (y, (a, b)) in previous.chunks_exact(w).zip(current.chunks_exact(w)).enumerate() {
        if a == b {
            continue;
        }
        let first = a.iter().zip(b).position(|(p, q)| p != q).unwrap_or(0);
        let last = w
            - 1
            - a.iter()
                .rev()
                .zip(b.iter().rev())
                .position(|(p, q)| p != q)
                .unwrap_or(0);
        x0 = x0.min(first);
        x1 = x1.max(last);
        y0 = y0.min(y);
        y1 = y;
    }
    (x0 != usize::MAX).then(|| (x0 as u32, y0 as u32, (x1 - x0 + 1) as u32, (y1 - y0 + 1) as u32))
}

/// A rectangle: `(x, y, width, height)`.
pub(crate) type Rect = (u32, u32, u32, u32);

/// A frame to write: which input frame, how long it shows (repeats merged in), and what part of
/// the canvas it stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Planned {
    pub index: usize,
    pub delay: Rational,
    pub rect: Rect,
}

/// Plans an animation. With `optimize`, a frame that shows the same as the one before is merged
/// into it (adding its delay), and other frames store only the rectangle that changed, passed
/// through `adjust` (to align it, or widen it to the whole canvas). Without, every frame is whole.
pub(crate) fn plan_frames(
    rasters: &[(Raster, Rational)],
    optimize: bool,
    adjust: impl Fn(Rect) -> Rect,
) -> Vec<Planned> {
    let (width, height) = (rasters[0].0.width(), rasters[0].0.height());
    let mut planned: Vec<Planned> = Vec::with_capacity(rasters.len());
    let mut previous: Option<Vec<u32>> = None;
    for (index, (raster, delay)) in rasters.iter().enumerate() {
        let shown = raster.pixels();
        let rect = match &previous {
            Some(prev) if optimize => match changed_rect(prev, &shown, width) {
                None => {
                    let last = planned.last_mut().expect("a previous frame");
                    last.delay = last.delay + *delay;
                    continue;
                }
                Some(rect) => adjust(rect),
            },
            _ => (0, 0, width, height),
        };
        previous = Some(shown);
        planned.push(Planned {
            index,
            delay: *delay,
            rect,
        });
    }
    planned
}

/// The same frames, each converted to a raster, checked to share one size. Paletted frames get
/// `transparent` as their transparent index when it is inside their palette.
pub(crate) fn frame_rasters(
    frames: &[Frame<'_>],
    scale: u32,
    sixteen: bool,
    transparent: Option<u8>,
) -> Result<Vec<(Raster, Rational)>, Error> {
    let first = frames
        .first()
        .ok_or_else(|| Error::Invalid("an animation needs at least one frame".into()))?;
    let size = (first.picture.width(), first.picture.height());
    let mut out = Vec::with_capacity(frames.len());
    for (i, f) in frames.iter().enumerate() {
        if (f.picture.width(), f.picture.height()) != size {
            return Err(Error::Invalid(format!(
                "frame {i} is {}×{}, the first {}×{}",
                f.picture.width(),
                f.picture.height(),
                size.0,
                size.1
            )));
        }
        if f.delay < Rational::ZERO {
            return Err(Error::Invalid(format!("frame {i} has a negative delay")));
        }
        let mut raster = f.picture.raster(scale, sixteen)?;
        if let (Raster::Paletted(p), Some(t)) = (&mut raster, transparent)
            && usize::from(t) < p.palette.len()
        {
            p.transparent = Some(t);
        }
        out.push((raster, f.delay));
    }
    Ok(out)
}

/// A shared palette for frames with different ones: their colors in first-seen order, and for
/// each frame the map from its indices to the shared ones. `None` if more than `limit` colors.
/// Transparent entries are left out (their map entries are 0).
pub(crate) fn merge_palettes(frames: &[&Paletted], limit: usize) -> Option<(Vec<Rgb8>, Vec<Vec<u8>>)> {
    let mut palette: Vec<Rgb8> = Vec::new();
    let mut maps = Vec::with_capacity(frames.len());
    for f in frames {
        let mut used = vec![false; f.palette.len()];
        for &i in &f.indices {
            used[usize::from(i)] = true;
        }
        let mut map = vec![0u8; f.palette.len()];
        for (i, &c) in f.palette.iter().enumerate() {
            if !used[i] || f.transparent == Some(i as u8) {
                continue;
            }
            let at = match palette.iter().position(|&p| p == c) {
                Some(at) => at,
                None => {
                    if palette.len() == limit {
                        return None;
                    }
                    palette.push(c);
                    palette.len() - 1
                }
            };
            map[i] = at as u8;
        }
        maps.push(map);
    }
    if palette.is_empty() {
        palette.push(Rgb8::BLACK);
    }
    Some((palette, maps))
}

/// A delay in whole `1/units` of a second, rounded to nearest, and whether rounding changed it.
pub(crate) fn delay_in(delay: Rational, units: i64, max: i64) -> (i64, bool) {
    let (n, d) = (i128::from(delay.num()) * i128::from(units), i128::from(delay.den()));
    let rounded = ((2 * n + d) / (2 * d)).clamp(0, i128::from(max)) as i64;
    (rounded, i128::from(rounded) * d != n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::{Layout, Plane};
    use dither_color::Palette;

    #[test]
    fn enlarges_rows_and_columns() {
        let out = enlarge(&[1u8, 2, 3, 4], 2, 2, 1, 2);
        assert_eq!(out, [1, 1, 2, 2, 1, 1, 2, 2, 3, 3, 4, 4, 3, 3, 4, 4]);
    }

    #[test]
    fn images_become_srgb_samples() {
        let plane = |v| Plane::new(1, 1, v);
        let image = Image::new(
            Layout::Rgb,
            Transfer::Linear,
            vec![plane(0.0), plane(0.215_861), plane(1.0)],
        )
        .unwrap();
        let Raster::Samples(s) = Picture::from(&image).raster(1, false).unwrap() else {
            panic!("samples")
        };
        assert_eq!(s.data, SampleData::U8(vec![0, 128, 255]));
    }

    #[test]
    fn rects_cover_changes() {
        let a = vec![0u32; 12];
        let mut b = a.clone();
        assert_eq!(changed_rect(&a, &b, 4), None);
        b[5] = 1;
        b[10] = 1;
        assert_eq!(changed_rect(&a, &b, 4), Some((1, 1, 2, 2)));
    }

    #[test]
    fn palettes_merge_by_color() {
        let indexed = |colors: Vec<Rgb8>| {
            let len = colors.len() as u8;
            Indexed::new(
                Plane::from_fn(4, 1, |x, _| x as u8 % len),
                Palette::new(colors).unwrap(),
            )
        };
        let a = indexed(vec![Rgb8::BLACK, Rgb8::WHITE]);
        let b = indexed(vec![Rgb8::WHITE, Rgb8::new(1, 2, 3)]);
        let (Raster::Paletted(pa), Raster::Paletted(pb)) = (
            Picture::from(&a).raster(1, false).unwrap(),
            Picture::from(&b).raster(1, false).unwrap(),
        ) else {
            panic!("paletted")
        };
        let (palette, maps) = merge_palettes(&[&pa, &pb], 256).unwrap();
        assert_eq!(palette, [Rgb8::BLACK, Rgb8::WHITE, Rgb8::new(1, 2, 3)]);
        assert_eq!(maps[1], [1, 2]);
        assert!(merge_palettes(&[&pa, &pb], 2).is_none());
    }

    #[test]
    fn delays_round_to_units() {
        assert_eq!(delay_in(Rational::new(1, 10).unwrap(), 100, 65535), (10, false));
        assert_eq!(delay_in(Rational::new(1, 30).unwrap(), 100, 65535), (3, true));
    }
}
