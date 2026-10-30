//! Windows BMP (`BITMAPINFOHEADER`): 1-, 4- and 8-bit indexed and 24-bit. 1-bit BMP is what many
//! laser engraving programs ask for.

use crate::encode::EncodeOptions;
use crate::png::pack;
use crate::raster::{Picture, Raster};
use crate::{Encoded, Error, Warning};

/// Encodes a BMP: indexed results at 1, 4 or 8 bits (the fewest that hold the palette), images at
/// 24 bits. BMP has no alpha here; transparency is dropped.
pub fn encode_bmp(picture: Picture<'_>, options: &EncodeOptions) -> Result<Encoded, Error> {
    let raster = picture.raster(options.scale, false)?;
    let (width, height) = (raster.width(), raster.height());
    let (bits, palette, rows, dropped, reduced): (u16, Vec<[u8; 3]>, Vec<u8>, bool, bool) = match &raster {
        Raster::Paletted(p) => {
            let bits = match p.palette.len() {
                0..=2 => 1,
                3..=16 => 4,
                _ => 8,
            };
            let packed = pack(&p.indices, width, height, usize::from(bits));
            (
                bits,
                p.palette.iter().map(|c| [c.r, c.g, c.b]).collect(),
                packed,
                p.transparent.is_some(),
                false,
            )
        }
        Raster::Samples(s) => {
            let rgb = raster.samples(3).to_u8();
            // BMP stores blue, green, red.
            let bgr = rgb.as_chunks::<3>().0.iter().flat_map(|&[r, g, b]| [b, g, r]).collect();
            (24, Vec::new(), bgr, !s.is_opaque(), s.sixteen())
        }
    };
    let row = (width as usize * usize::from(bits)).div_ceil(8);
    let stride = row.div_ceil(4) * 4;
    let image_size = stride * height as usize;
    let palette_size = palette.len() * 4;
    let offset = 14 + 40 + palette_size;
    let file_size = offset + image_size;
    let file_size = u32::try_from(file_size).map_err(|_| Error::Limit("BMP over 4 GiB".into()))?;
    let mut out = Vec::with_capacity(file_size as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(offset as u32).to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(image_size as u32).to_le_bytes());
    let ppm = options
        .dpi
        .filter(|d| d.is_finite() && *d > 0.0)
        .map_or(2835, |dpi| (dpi / 0.0254).round() as i32);
    out.extend_from_slice(&ppm.to_le_bytes());
    out.extend_from_slice(&ppm.to_le_bytes());
    out.extend_from_slice(&(palette.len() as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    for [r, g, b] in &palette {
        out.extend_from_slice(&[*b, *g, *r, 0]);
    }
    // Bottom row first.
    for y in (0..height as usize).rev() {
        out.extend_from_slice(&rows[y * row..(y + 1) * row]);
        out.resize(out.len() + stride - row, 0);
    }
    Ok(Encoded::new(out)
        .warn(Warning::AlphaDropped, dropped)
        .warn(Warning::Reduced16To8, reduced))
}
