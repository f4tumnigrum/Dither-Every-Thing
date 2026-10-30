//! The merged composite of Photoshop files (PSD and PSB), from Adobe's "Photoshop File Formats
//! Specification" (2019): header, color mode data, image resources (for the ICC profile), the layer
//! section (only to learn whether the composite has transparency) and the image data.
//!
//! Written here rather than with the `psd` crate (MIT), which panics on malformed files and reads
//! 16-bit files as 8-bit. Bitmap, gray, duotone (as gray), indexed, RGB and CMYK documents at 1, 8,
//! 16 or 32 bits, raw or PackBits; Lab and multichannel documents and ZIP-compressed data are not read.

use image::{DynamicImage, ImageBuffer, Luma, LumaA, Rgb, Rgb32FImage, Rgba, Rgba32FImage};

use crate::Error;
use crate::raster::check_size;

/// A bounds-checked big-endian reader.
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.data.len());
        let end = end.ok_or_else(|| Error::Invalid("PSD is truncated".into()))?;
        let out = &self.data[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn u16(&mut self) -> Result<u16, Error> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, Error> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Result<u64, Error> {
        let b = self.take(8)?;
        Ok(u64::from_be_bytes(b.try_into().expect("8 bytes")))
    }

    /// A length-prefixed section.
    fn section(&mut self, long: bool) -> Result<&'a [u8], Error> {
        let len = if long { self.u64()? } else { u64::from(self.u32()?) };
        let len = usize::try_from(len).map_err(|_| Error::Invalid("PSD section too long".into()))?;
        self.take(len)
    }
}

/// Unpacks one PackBits row into `out`, which must be filled exactly.
fn unpack_bits(mut input: &[u8], out: &mut [u8]) -> Result<(), Error> {
    let bad = || Error::Invalid("PSD row does not unpack to its width".into());
    let mut at = 0;
    while at < out.len() {
        let (&n, rest) = input.split_first().ok_or_else(bad)?;
        input = rest;
        let n = n as i8;
        if n >= 0 {
            let count = n as usize + 1;
            if input.len() < count || at + count > out.len() {
                return Err(bad());
            }
            out[at..at + count].copy_from_slice(&input[..count]);
            input = &input[count..];
            at += count;
        } else if n != -128 {
            let count = 1 - n as isize;
            let count = count as usize;
            let (&v, rest) = input.split_first().ok_or_else(bad)?;
            input = rest;
            if at + count > out.len() {
                return Err(bad());
            }
            out[at..at + count].fill(v);
            at += count;
        }
    }
    Ok(())
}

/// Reads the merged image, the ICC profile if the file has one, and the bits per sample.
pub(crate) fn decode_psd(bytes: &[u8]) -> Result<(DynamicImage, Option<Vec<u8>>, u8), Error> {
    let mut r = Reader { data: bytes, at: 0 };
    if r.take(4)? != b"8BPS" {
        return Err(Error::Invalid("not a PSD file".into()));
    }
    let version = r.u16()?;
    let big = match version {
        1 => false,
        2 => true,
        v => return Err(Error::Invalid(format!("PSD version {v}"))),
    };
    r.take(6)?;
    let channels = usize::from(r.u16()?);
    let height = r.u32()?;
    let width = r.u32()?;
    let depth = r.u16()?;
    let mode = r.u16()?;
    if channels == 0 || channels > 56 || width == 0 || height == 0 {
        return Err(Error::Invalid("PSD header is malformed".into()));
    }
    if !matches!(depth, 1 | 8 | 16 | 32) || (depth == 1) != (mode == 0) {
        return Err(Error::Invalid(format!("PSD depth {depth} in color mode {mode}")));
    }
    let bytes_per = u64::from(depth.max(8) / 8);
    check_size(width.into(), height.into(), bytes_per * channels as u64 + 16)?;
    let color_data = r.section(false)?;
    let resources = r.section(false)?;
    let layers = r.section(big)?;
    let color_channels = match (mode, depth) {
        (0 | 1 | 2 | 8, _) => 1,
        (3, _) => 3,
        (4, _) => 4,
        (7, _) => return Err(Error::Unsupported("multichannel PSD files are not read".into())),
        (9, _) => return Err(Error::Unsupported("Lab PSD files are not read".into())),
        (m, _) => return Err(Error::Invalid(format!("PSD color mode {m}"))),
    };
    if channels < color_channels {
        return Err(Error::Invalid(
            "PSD has fewer channels than its color mode needs".into(),
        ));
    }
    if mode == 2 && color_data.len() < 768 {
        return Err(Error::Invalid("indexed PSD without a palette".into()));
    }
    let icc = read_icc(resources);
    // A negative layer count means the first extra channel is the composite's transparency.
    let alpha = channels > color_channels && {
        let mut l = Reader { data: layers, at: 0 };
        let info = l.section(big).unwrap_or(&[]);
        info.len() >= 2 && i16::from_be_bytes([info[0], info[1]]) < 0
    };
    let used = color_channels + usize::from(alpha);
    let row = (width as usize * usize::from(depth)).div_ceil(8);
    let compression = r.u16()?;
    let mut planes: Vec<Vec<u8>> = Vec::with_capacity(used);
    match compression {
        0 => {
            for _ in 0..used {
                planes.push(r.take(row * height as usize)?.to_vec());
            }
        }
        1 => {
            let rows = channels * height as usize;
            let mut counts = Vec::with_capacity(rows);
            for _ in 0..rows {
                counts.push(if big { r.u32()? as usize } else { usize::from(r.u16()?) });
            }
            for c in 0..used {
                let mut plane = vec![0u8; row * height as usize];
                for y in 0..height as usize {
                    let packed = r.take(counts[c * height as usize + y])?;
                    unpack_bits(packed, &mut plane[y * row..(y + 1) * row])?;
                }
                planes.push(plane);
            }
        }
        2 | 3 => return Err(Error::Unsupported("ZIP-compressed PSD image data is not read".into())),
        c => return Err(Error::Invalid(format!("PSD compression {c}"))),
    }
    let n = width as usize * height as usize;
    let sample16 = |p: &[u8], i: usize| -> u16 {
        match depth {
            16 => u16::from_be_bytes([p[2 * i], p[2 * i + 1]]),
            _ => u16::from(p[i]) * 257,
        }
    };
    let sample32 = |p: &[u8], i: usize| f32::from_be_bytes([p[4 * i], p[4 * i + 1], p[4 * i + 2], p[4 * i + 3]]);
    let picture = match (mode, depth) {
        (0, 1) => {
            // 1 is black.
            let data = (0..n)
                .map(|i| {
                    let (x, y) = (i % width as usize, i / width as usize);
                    let bit = planes[0][y * row + x / 8] >> (7 - x % 8) & 1;
                    if bit == 1 { 0 } else { 255 }
                })
                .collect();
            DynamicImage::ImageLuma8(buffer(width, height, data)?)
        }
        (2, _) => {
            let palette = |i: u8, c: usize| color_data[c * 256 + usize::from(i)];
            let transparent = read_transparent_index(resources);
            let data: Vec<u8> = (0..n)
                .flat_map(|i| {
                    let index = planes[0][i];
                    let a = if transparent == Some(index) { 0 } else { 255 };
                    [palette(index, 0), palette(index, 1), palette(index, 2), a]
                })
                .collect();
            DynamicImage::ImageRgba8(buffer(width, height, data)?)
        }
        (_, 32) => {
            let mut data = Vec::with_capacity(n * 4);
            for i in 0..n {
                let mut px = [0.0f32; 4];
                for (c, v) in px.iter_mut().enumerate().take(3) {
                    *v = sample32(&planes[if color_channels == 1 { 0 } else { c }], i);
                }
                px[3] = if alpha {
                    sample32(&planes[color_channels], i)
                } else {
                    1.0
                };
                data.extend_from_slice(&px);
            }
            if color_channels == 4 {
                return Err(Error::Unsupported("32-bit CMYK PSD files are not read".into()));
            }
            if alpha {
                DynamicImage::ImageRgba32F(Rgba32FImage::from_raw(width, height, data).ok_or_else(size_error)?)
            } else {
                let rgb: Vec<f32> = data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|&[r, g, b, _]| [r, g, b])
                    .collect();
                DynamicImage::ImageRgb32F(Rgb32FImage::from_raw(width, height, rgb).ok_or_else(size_error)?)
            }
        }
        (1 | 8, _) => {
            let gray: Vec<u16> = (0..n).map(|i| sample16(&planes[0], i)).collect();
            if alpha {
                let data = (0..n).flat_map(|i| [gray[i], sample16(&planes[1], i)]).collect();
                DynamicImage::ImageLumaA16(buffer::<LumaA<u16>>(width, height, data)?)
            } else {
                DynamicImage::ImageLuma16(buffer::<Luma<u16>>(width, height, gray)?)
            }
        }
        (3, _) => {
            if alpha {
                let data = (0..n)
                    .flat_map(|i| [0, 1, 2, 3].map(|c| sample16(&planes[c], i)))
                    .collect();
                DynamicImage::ImageRgba16(buffer::<Rgba<u16>>(width, height, data)?)
            } else {
                let data = (0..n)
                    .flat_map(|i| [0, 1, 2].map(|c| sample16(&planes[c], i)))
                    .collect();
                DynamicImage::ImageRgb16(buffer::<Rgb<u16>>(width, height, data)?)
            }
        }
        (4, _) => {
            // CMYK is stored inverted (0 is full ink) and converted without a profile.
            let data = (0..n)
                .flat_map(|i| {
                    let k = u32::from(sample16(&planes[3], i));
                    let rgb = [0, 1, 2].map(|c| ((u32::from(sample16(&planes[c], i)) * k + 32767) / 65535) as u16);
                    let a = if alpha { sample16(&planes[4], i) } else { 65535 };
                    [rgb[0], rgb[1], rgb[2], a]
                })
                .collect();
            DynamicImage::ImageRgba16(buffer::<Rgba<u16>>(width, height, data)?)
        }
        _ => unreachable!("modes checked above"),
    };
    let depth8 = matches!(picture.color(), image::ColorType::Rgba8 | image::ColorType::L8);
    let picture = if depth <= 8 && !depth8 {
        // Keep 8-bit files 8-bit, so `bits` reports what the file holds.
        match picture {
            DynamicImage::ImageLuma16(_) => DynamicImage::ImageLuma8(picture.to_luma8()),
            DynamicImage::ImageLumaA16(_) => DynamicImage::ImageLumaA8(picture.to_luma_alpha8()),
            DynamicImage::ImageRgb16(_) => DynamicImage::ImageRgb8(picture.to_rgb8()),
            _ => DynamicImage::ImageRgba8(picture.to_rgba8()),
        }
    } else {
        picture
    };
    Ok((picture, icc, depth as u8))
}

fn size_error() -> Error {
    Error::Invalid("PSD buffer size".into())
}

fn buffer<P: image::Pixel>(
    width: u32,
    height: u32,
    data: Vec<P::Subpixel>,
) -> Result<ImageBuffer<P, Vec<P::Subpixel>>, Error> {
    ImageBuffer::from_raw(width, height, data).ok_or_else(size_error)
}

/// Image resource blocks: `8BIM`, id, padded Pascal name, padded data.
fn resources(data: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    let mut r = Reader { data, at: 0 };
    std::iter::from_fn(move || {
        let block = (|| -> Result<(u16, &[u8]), Error> {
            r.take(4)?;
            let id = r.u16()?;
            let name_len = usize::from(r.take(1)?[0]);
            r.take(name_len + (name_len + 1) % 2)?;
            let len = r.u32()? as usize;
            let body = r.take(len)?;
            if len % 2 == 1 && r.at < r.data.len() {
                r.at += 1;
            }
            Ok((id, body))
        })();
        block.ok()
    })
}

fn read_icc(data: &[u8]) -> Option<Vec<u8>> {
    resources(data).find(|(id, _)| *id == 1039).map(|(_, b)| b.to_vec())
}

fn read_transparent_index(data: &[u8]) -> Option<u8> {
    resources(data)
        .find(|(id, _)| *id == 1047)
        .and_then(|(_, b)| (b.len() >= 2).then(|| u16::from_be_bytes([b[0], b[1]])))
        .and_then(|i| u8::try_from(i).ok())
}

/// A minimal PSD to write, for tests.
#[cfg(test)]
pub(crate) struct TestPsd<'a> {
    pub width: u32,
    pub height: u32,
    pub depth: u16,
    pub mode: u16,
    pub planes: &'a [Vec<u8>],
    /// Whether the extra channel is the composite's transparency.
    pub alpha: bool,
    pub rle: bool,
    pub icc: Option<&'a [u8]>,
}

#[cfg(test)]
pub(crate) fn write_psd(psd: &TestPsd<'_>) -> Vec<u8> {
    let TestPsd {
        width,
        height,
        depth,
        mode,
        planes,
        alpha,
        rle,
        icc,
    } = *psd;
    let mut out = b"8BPS\0\x01\0\0\0\0\0\0".to_vec();
    out.extend_from_slice(&(planes.len() as u16).to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&depth.to_be_bytes());
    out.extend_from_slice(&mode.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    let mut res = Vec::new();
    if let Some(icc) = icc {
        res.extend_from_slice(b"8BIM");
        res.extend_from_slice(&1039u16.to_be_bytes());
        res.extend_from_slice(&[0, 0]);
        res.extend_from_slice(&(icc.len() as u32).to_be_bytes());
        res.extend_from_slice(icc);
        if icc.len() % 2 == 1 {
            res.push(0);
        }
    }
    out.extend_from_slice(&(res.len() as u32).to_be_bytes());
    out.extend_from_slice(&res);
    if alpha {
        // A layer section with only a count of -1.
        let info = [0u8, 0, 0, 2, 0xff, 0xff];
        out.extend_from_slice(&(info.len() as u32).to_be_bytes());
        out.extend_from_slice(&info);
    } else {
        out.extend_from_slice(&0u32.to_be_bytes());
    }
    let row = (width as usize * usize::from(depth)).div_ceil(8);
    if rle {
        out.extend_from_slice(&1u16.to_be_bytes());
        let mut packed_rows = Vec::new();
        for plane in planes {
            for y in 0..height as usize {
                let raw = &plane[y * row..(y + 1) * row];
                let mut packed = Vec::new();
                for chunk in raw.chunks(128) {
                    if chunk.iter().all(|&b| b == chunk[0]) && chunk.len() > 1 {
                        packed.push((1 - chunk.len() as isize) as i8 as u8);
                        packed.push(chunk[0]);
                    } else {
                        packed.push((chunk.len() - 1) as u8);
                        packed.extend_from_slice(chunk);
                    }
                }
                packed_rows.push(packed);
            }
        }
        for p in &packed_rows {
            out.extend_from_slice(&(p.len() as u16).to_be_bytes());
        }
        for p in &packed_rows {
            out.extend_from_slice(p);
        }
    } else {
        out.extend_from_slice(&0u16.to_be_bytes());
        for plane in planes {
            out.extend_from_slice(plane);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DecodeOptions, decode_with};

    #[test]
    fn reads_rgb_with_alpha_in_rle() {
        let (w, h) = (5u32, 3u32);
        let n = (w * h) as usize;
        let planes = vec![
            (0..n).map(|i| (i * 10) as u8).collect(),
            vec![7; n],
            vec![200; n],
            (0..n).map(|i| if i == 4 { 0 } else { 255 }).collect(),
        ];
        let psd = write_psd(&TestPsd {
            width: w,
            height: h,
            depth: 8,
            mode: 3,
            planes: &planes,
            alpha: true,
            rle: true,
            icc: None,
        });
        let decoded = decode_with(&psd, &DecodeOptions::default()).unwrap();
        assert_eq!(decoded.format, "psd");
        assert_eq!(decoded.bits, 8);
        let image = decoded.image;
        assert_eq!((image.width(), image.height()), (5, 3));
        assert_eq!(image.layout(), dither_base::Layout::Rgba);
        assert_eq!(
            dither_color::Rgb8::from_linear([0, 1, 2].map(|c| image.planes()[c].get(3, 0))),
            dither_color::Rgb8::new(30, 7, 200)
        );
        assert_eq!(image.alpha().unwrap().get(4, 0), 0.0);
    }

    #[test]
    fn keeps_sixteen_bits() {
        let (w, h) = (4u32, 1u32);
        let values = [0u16, 1, 2, 65535];
        let plane: Vec<u8> = values.iter().flat_map(|v| v.to_be_bytes()).collect();
        let psd = write_psd(&TestPsd {
            width: w,
            height: h,
            depth: 16,
            mode: 1,
            planes: &[plane],
            alpha: false,
            rle: false,
            icc: None,
        });
        let decoded = decode_with(&psd, &DecodeOptions::default()).unwrap();
        assert_eq!(decoded.bits, 16);
        let p = &decoded.image.planes()[0];
        assert!(p.get(0, 0) < p.get(1, 0) && p.get(1, 0) < p.get(2, 0));
    }

    #[test]
    fn truncated_and_bad_rows_fail() {
        let planes = vec![vec![1u8; 16]; 3];
        let psd = write_psd(&TestPsd {
            width: 4,
            height: 4,
            depth: 8,
            mode: 3,
            planes: &planes,
            alpha: false,
            rle: true,
            icc: None,
        });
        for cut in [10, 30, psd.len() - 3] {
            assert!(decode_with(&psd[..cut], &DecodeOptions::default()).is_err(), "{cut}");
        }
        let mut bad = vec![0u8; 4];
        assert!(unpack_bits(&[3, 1, 2], &mut bad).is_err());
        assert!(unpack_bits(&[0xfd, 9], &mut bad[..3]).is_err());
        assert!(unpack_bits(&[0xfe, 9], &mut bad[..3]).is_ok());
        assert_eq!(bad[..3], [9, 9, 9]);
    }
}
