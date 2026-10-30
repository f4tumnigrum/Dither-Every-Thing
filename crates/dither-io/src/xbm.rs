//! X BitMap: a 1-bit image as C source (`#define name_width`, `static unsigned char name_bits[]`),
//! least significant bit first, 1 for ink.

use std::fmt::Write as _;

use dither_base::Bitmap1;

use crate::decode::MAX_SIDE;
use crate::encode::EncodeOptions;
use crate::raster::{Picture, check_size};
use crate::{Encoded, Error, Warning};

/// Encodes an XBM. `name` becomes the C identifier prefix (anything but letters, digits and `_`
/// turns into `_`). Ink is the darker color.
pub fn encode_xbm(picture: Picture<'_>, name: &str, options: &EncodeOptions) -> Result<Encoded, Error> {
    let raster = picture.raster(options.scale, false)?;
    let alpha = raster.has_alpha();
    let paletted = raster.paletted()?;
    let (bits, exact) = paletted.ink_bits();
    let mut name: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' })
        .collect();
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        name.insert(0, '_');
    }
    let (w, h) = (paletted.width, paletted.height);
    let mut out =
        format!("#define {name}_width {w}\n#define {name}_height {h}\nstatic unsigned char {name}_bits[] = {{");
    for (i, byte) in bits.iter().enumerate() {
        if i % 12 == 0 {
            out.push_str("\n   ");
        }
        let sep = if i + 1 == bits.len() { "" } else { "," };
        write!(out, " 0x{:02x}{sep}", byte.reverse_bits()).expect("writing to a string");
    }
    out.push_str(" };\n");
    Ok(Encoded::new(out.into_bytes())
        .warn(Warning::ColorsReplaced, !exact)
        .warn(Warning::AlphaDropped, alpha))
}

/// Reads an XBM file into a bitmap where ink is on.
pub fn decode_xbm(bytes: &[u8]) -> Result<Bitmap1, Error> {
    let text = std::str::from_utf8(bytes).map_err(|_| Error::Invalid("XBM is text".into()))?;
    let define = |suffix: &str| -> Result<u32, Error> {
        text.lines()
            .filter_map(|l| l.trim().strip_prefix("#define"))
            .find_map(|l| {
                let mut parts = l.split_whitespace();
                let key = parts.next()?;
                key.ends_with(suffix).then(|| parts.next()?.parse::<u32>().ok())?
            })
            .ok_or_else(|| Error::Invalid(format!("XBM without {suffix}")))
    };
    let (width, height) = (define("_width")?, define("_height")?);
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(Error::TooLarge {
            width: width.into(),
            height: height.into(),
            limit: MAX_SIDE,
        });
    }
    check_size(width.into(), height.into(), 1)?;
    let body = text
        .find('{')
        .and_then(|start| text[start + 1..].find('}').map(|end| &text[start + 1..start + 1 + end]))
        .ok_or_else(|| Error::Invalid("XBM without data".into()))?;
    let stride = (width as usize).div_ceil(8);
    let mut bitmap = Bitmap1::new(width, height);
    let mut values = body.split(',').map(str::trim).filter(|v| !v.is_empty());
    for y in 0..height {
        for byte in 0..stride {
            let token = values
                .next()
                .ok_or_else(|| Error::Invalid("XBM data is short".into()))?;
            let hex = token
                .strip_prefix("0x")
                .or_else(|| token.strip_prefix("0X"))
                .ok_or_else(|| Error::Invalid(format!("not a hex byte: {token:?}")))?;
            let v = u8::from_str_radix(hex, 16).map_err(|_| Error::Invalid(format!("not a hex byte: {token:?}")))?;
            for bit in 0..8 {
                let x = (byte * 8 + bit) as u32;
                if x < width && v >> bit & 1 == 1 {
                    bitmap.set(x, y, true);
                }
            }
        }
    }
    Ok(bitmap)
}
