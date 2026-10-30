//! Netpbm: PBM (1-bit), PGM (gray) and PPM (RGB), binary (`P4`, `P5`, `P6`).

use crate::encode::EncodeOptions;
use crate::raster::{Picture, Raster, SampleData};
use crate::{Encoded, Error, Warning};

/// Which Netpbm format to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PnmKind {
    /// PBM for two colors, PGM for gray, PPM otherwise.
    #[default]
    Auto,
    Pbm,
    Pgm,
    Ppm,
}

/// Encodes a binary PBM, PGM or PPM. PBM stores ink (the darker color) as 1; PGM and PPM keep
/// 16 bits when the picture has them.
pub fn encode_pnm(picture: Picture<'_>, kind: PnmKind, options: &EncodeOptions) -> Result<Encoded, Error> {
    let raster = picture.raster(options.scale, options.sixteen)?;
    let (width, height) = (raster.width(), raster.height());
    let kind = match kind {
        PnmKind::Auto => match &raster {
            Raster::Paletted(p) if p.palette.len() <= 2 && p.is_black_and_white() => PnmKind::Pbm,
            Raster::Paletted(p) if p.palette.iter().all(|c| c.is_gray()) => PnmKind::Pgm,
            Raster::Samples(s) if s.channels < 3 || s.is_gray() => PnmKind::Pgm,
            _ => PnmKind::Ppm,
        },
        k => k,
    };
    let mut out = Vec::new();
    let alpha = raster.has_alpha()
        && match &raster {
            Raster::Samples(s) => !s.is_opaque(),
            Raster::Paletted(_) => true,
        };
    let mut replaced = false;
    match kind {
        PnmKind::Pbm => {
            let paletted = raster.clone().paletted()?;
            let (bits, exact) = paletted.ink_bits();
            replaced = !exact;
            out.extend_from_slice(format!("P4\n{width} {height}\n").as_bytes());
            out.extend_from_slice(&bits);
        }
        PnmKind::Pgm | PnmKind::Ppm => {
            let channels = if kind == PnmKind::Pgm { 1 } else { 3 };
            let samples = raster.samples(channels);
            let magic = if kind == PnmKind::Pgm { "P5" } else { "P6" };
            let max = if samples.sixteen() { 65535 } else { 255 };
            out.extend_from_slice(format!("{magic}\n{width} {height}\n{max}\n").as_bytes());
            match &samples.data {
                SampleData::U8(d) => out.extend_from_slice(d),
                SampleData::U16(d) => out.extend(d.iter().flat_map(|v| v.to_be_bytes())),
            }
        }
        PnmKind::Auto => unreachable!("resolved above"),
    }
    Ok(Encoded::new(out)
        .warn(Warning::AlphaDropped, alpha)
        .warn(Warning::ColorsReplaced, replaced))
}
