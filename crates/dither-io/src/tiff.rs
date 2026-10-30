//! Baseline TIFF (Adobe, TIFF 6.0, 1992): 1-bit, gray and RGB at 8 or 16 bits, CMYK, and
//! multi-page separations, uncompressed or with deflate or LZW. Written here rather than through
//! the `tiff` crate, whose encoder has no 1-bit images.

use std::io::Write;

use dither_base::{Bitmap1, Plane};
use flate2::Compression;
use flate2::write::ZlibEncoder;

use crate::encode::EncodeOptions;
use crate::raster::{Picture, Raster, SampleData, Samples, check_size};
use crate::{Encoded, Error, Warning};

/// How TIFF strips are compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TiffCompression {
    None,
    /// LZW (compression 5), which every TIFF reader knows.
    Lzw,
    /// Adobe deflate (compression 8): usually smaller.
    #[default]
    Deflate,
}

impl TiffCompression {
    fn code(self) -> u16 {
        match self {
            Self::None => 1,
            Self::Lzw => 5,
            Self::Deflate => 8,
        }
    }

    fn compress(self, data: &[u8]) -> Result<Vec<u8>, Error> {
        Ok(match self {
            Self::None => data.to_vec(),
            Self::Lzw => weezl::encode::Encoder::with_tiff_size_switch(weezl::BitOrder::Msb, 8)
                .encode(data)
                .map_err(|e| Error::Invalid(e.to_string()))?,
            Self::Deflate => {
                let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
                z.write_all(data)?;
                z.finish()?
            }
        })
    }
}

/// Options for TIFF; the same as for other stills.
pub type TiffOptions = EncodeOptions;

/// One separation: where an ink goes. Coverage is 0 for none to 255 for solid ink, and is written
/// as is (`WhiteIsZero`), so the page shows the ink dark on white, as film does.
#[derive(Debug, Clone, Copy)]
pub enum Plate<'a> {
    /// A screened (1-bit) separation: bits that are on carry ink.
    Bits { name: &'a str, bits: &'a Bitmap1 },
    /// A continuous-tone separation.
    Coverage { name: &'a str, coverage: &'a Plane<u8> },
}

impl Plate<'_> {
    fn name(&self) -> &str {
        match self {
            Self::Bits { name, .. } | Self::Coverage { name, .. } => name,
        }
    }

    fn size(&self) -> (u32, u32) {
        match self {
            Self::Bits { bits, .. } => (bits.width(), bits.height()),
            Self::Coverage { coverage, .. } => (coverage.width(), coverage.height()),
        }
    }
}

/// The pixel layout of one TIFF page.
struct Page {
    width: u32,
    height: u32,
    bits: u16,
    samples: u16,
    photometric: u16,
    /// Bytes, rows starting on a byte; 16-bit samples little-endian (the file is `II`).
    data: Vec<u8>,
    extra_alpha: bool,
    ink_set: bool,
    name: Option<String>,
}

impl Page {
    fn row_bytes(&self) -> usize {
        (self.width as usize * usize::from(self.samples) * usize::from(self.bits)).div_ceil(8)
    }
}

fn samples_page(s: &Samples) -> Page {
    let (data, bits) = match &s.data {
        SampleData::U8(d) => (d.clone(), 8),
        SampleData::U16(d) => (d.iter().flat_map(|v| v.to_le_bytes()).collect(), 16),
    };
    Page {
        width: s.width,
        height: s.height,
        bits,
        samples: u16::from(s.channels),
        photometric: if s.channels < 3 { 1 } else { 2 },
        data,
        extra_alpha: s.channels.is_multiple_of(2),
        ink_set: false,
        name: None,
    }
}

/// RGB to CMYK without a profile: `K = 1 − max(R, G, B)`, `C = (1 − R − K) / (1 − K)`, and so on,
/// on code values. Alpha is dropped.
fn cmyk_page(s: &Samples) -> Page {
    let rgb = Raster::Samples(s.clone()).samples(3).to_u8();
    let mut data = Vec::with_capacity(rgb.len() / 3 * 4);
    for px in rgb.as_chunks::<3>().0 {
        let max = px[0].max(px[1]).max(px[2]);
        let k = 255 - max;
        if max == 0 {
            data.extend_from_slice(&[0, 0, 0, 255]);
            continue;
        }
        let ink = |v: u8| ((u32::from(max - v) * 255 + u32::from(max) / 2) / u32::from(max)) as u8;
        data.extend_from_slice(&[ink(px[0]), ink(px[1]), ink(px[2]), k]);
    }
    Page {
        width: s.width,
        height: s.height,
        bits: 8,
        samples: 4,
        photometric: 5,
        data,
        extra_alpha: false,
        ink_set: true,
        name: None,
    }
}

/// Encodes a TIFF. Bitmaps and black-and-white results are 1-bit; gray results and images gray;
/// others RGB (8 or 16 bits), or CMYK when `options.cmyk` is set.
pub fn encode_tiff(picture: Picture<'_>, options: &EncodeOptions) -> Result<Encoded, Error> {
    let raster = picture.raster(options.scale, options.sixteen)?;
    let mut warnings = (false, false);
    let page = match &raster {
        Raster::Paletted(p) if p.palette.len() <= 2 && p.is_black_and_white() && !options.cmyk => {
            let (bits, _) = p.ink_bits();
            Page {
                width: p.width,
                height: p.height,
                bits: 1,
                samples: 1,
                photometric: 0,
                data: bits,
                extra_alpha: false,
                ink_set: false,
                name: None,
            }
        }
        r => {
            let s = match r {
                Raster::Samples(s) => s.clone(),
                Raster::Paletted(p) => {
                    let gray = p.palette.iter().all(|c| c.is_gray());
                    r.samples(match (gray, p.transparent.is_some()) {
                        (true, false) => 1,
                        (true, true) => 2,
                        (false, false) => 3,
                        (false, true) => 4,
                    })
                }
            };
            if options.cmyk {
                warnings.0 = !s.is_opaque();
                warnings.1 = s.sixteen();
                cmyk_page(&s)
            } else if s.channels == 2 {
                // Gray with alpha is valid TIFF, but many readers (the `tiff` crate among them)
                // only take alpha with RGB.
                samples_page(&Raster::Samples(s).samples(4))
            } else {
                samples_page(&s)
            }
        }
    };
    let bytes = write_tiff(&[page], options)?;
    Ok(Encoded::new(bytes)
        .warn(Warning::AlphaDropped, warnings.0)
        .warn(Warning::Reduced16To8, warnings.1))
}

/// Encodes separations: one page per plate, named after its ink (`PageName`), or with
/// `composite` and four coverage plates (cyan, magenta, yellow, black, in that order), a single
/// CMYK page. Every plate must have the same size.
pub fn encode_tiff_plates(plates: &[Plate<'_>], composite: bool, options: &EncodeOptions) -> Result<Encoded, Error> {
    let first = plates
        .first()
        .ok_or_else(|| Error::Invalid("separations need at least one plate".into()))?;
    let (width, height) = first.size();
    if plates.iter().any(|p| p.size() != (width, height)) {
        return Err(Error::Invalid("every plate must have the same size".into()));
    }
    check_size(u64::from(width), u64::from(height), plates.len() as u64)?;
    if composite {
        let coverage: Vec<&Plane<u8>> = plates
            .iter()
            .filter_map(|p| match p {
                Plate::Coverage { coverage, .. } => Some(*coverage),
                Plate::Bits { .. } => None,
            })
            .collect();
        if coverage.len() != 4 || plates.len() != 4 {
            return Err(Error::Invalid("a CMYK composite needs four coverage plates".into()));
        }
        let mut data = Vec::with_capacity(width as usize * height as usize * 4);
        for i in 0..width as usize * height as usize {
            data.extend(coverage.iter().map(|p| p.as_slice()[i]));
        }
        let page = Page {
            width,
            height,
            bits: 8,
            samples: 4,
            photometric: 5,
            data,
            extra_alpha: false,
            ink_set: true,
            name: None,
        };
        return Ok(Encoded::new(write_tiff(&[page], options)?));
    }
    let pages: Vec<Page> = plates
        .iter()
        .map(|plate| {
            let (bits, data) = match plate {
                Plate::Bits { bits, .. } => (1, bits.bits().to_vec()),
                Plate::Coverage { coverage, .. } => (8, coverage.as_slice().to_vec()),
            };
            Page {
                width,
                height,
                bits,
                samples: 1,
                photometric: 0,
                data,
                extra_alpha: false,
                ink_set: false,
                name: Some(plate.name().to_owned()),
            }
        })
        .collect();
    Ok(Encoded::new(write_tiff(&pages, options)?))
}

/// One IFD entry: tag, type and value(s).
enum Value {
    Short(Vec<u16>),
    Long(Vec<u32>),
    Rational(u32, u32),
    Ascii(String),
}

impl Value {
    fn kind(&self) -> u16 {
        match self {
            Self::Ascii(_) => 2,
            Self::Short(_) => 3,
            Self::Long(_) => 4,
            Self::Rational(..) => 5,
        }
    }

    fn count(&self) -> u32 {
        match self {
            Self::Short(v) => v.len() as u32,
            Self::Long(v) => v.len() as u32,
            Self::Rational(..) => 1,
            Self::Ascii(s) => s.len() as u32 + 1,
        }
    }

    fn bytes(&self) -> Vec<u8> {
        match self {
            Self::Short(v) => v.iter().flat_map(|x| x.to_le_bytes()).collect(),
            Self::Long(v) => v.iter().flat_map(|x| x.to_le_bytes()).collect(),
            Self::Rational(n, d) => [n.to_le_bytes(), d.to_le_bytes()].concat(),
            Self::Ascii(s) => {
                let mut b = s.as_bytes().to_vec();
                b.push(0);
                b
            }
        }
    }
}

fn write_tiff(pages: &[Page], options: &EncodeOptions) -> Result<Vec<u8>, Error> {
    let mut out: Vec<u8> = b"II\x2a\x00\0\0\0\0".to_vec();
    let mut link_at = 4usize;
    for page in pages {
        let row = page.row_bytes();
        // Strips of about 64 KiB before compression.
        let rows_per_strip = (65_536 / row.max(1)).clamp(1, page.height.max(1) as usize) as u32;
        let mut offsets = Vec::new();
        let mut counts = Vec::new();
        for strip in page.data.chunks(row * rows_per_strip as usize) {
            let compressed = options.tiff_compression.compress(strip)?;
            if out.len() % 2 == 1 {
                out.push(0);
            }
            offsets.push(u32::try_from(out.len()).map_err(|_| Error::Limit("TIFF over 4 GiB".into()))?);
            counts.push(compressed.len() as u32);
            out.extend_from_slice(&compressed);
        }
        let mut entries: Vec<(u16, Value)> = vec![
            (254, Value::Long(vec![if pages.len() > 1 { 2 } else { 0 }])),
            (256, Value::Long(vec![page.width])),
            (257, Value::Long(vec![page.height])),
            (258, Value::Short(vec![page.bits; usize::from(page.samples)])),
            (259, Value::Short(vec![options.tiff_compression.code()])),
            (262, Value::Short(vec![page.photometric])),
            (273, Value::Long(offsets)),
            (277, Value::Short(vec![page.samples])),
            (278, Value::Long(vec![rows_per_strip])),
            (279, Value::Long(counts)),
            (284, Value::Short(vec![1])),
        ];
        if let Some(name) = &page.name {
            entries.push((285, Value::Ascii(name.replace('\0', " "))));
        }
        if let Some(dpi) = options.dpi.filter(|d| d.is_finite() && *d > 0.0) {
            let r = || Value::Rational((dpi * 100.0).round() as u32, 100);
            entries.push((282, r()));
            entries.push((283, r()));
            entries.push((296, Value::Short(vec![2])));
        }
        if page.ink_set {
            entries.push((332, Value::Short(vec![1])));
        }
        if page.extra_alpha {
            entries.push((338, Value::Short(vec![2])));
        }
        entries.sort_by_key(|(tag, _)| *tag);
        // Values over four bytes go before the IFD.
        let mut placed = Vec::with_capacity(entries.len());
        for (tag, value) in &entries {
            let bytes = value.bytes();
            let field = if bytes.len() <= 4 {
                let mut f = [0u8; 4];
                f[..bytes.len()].copy_from_slice(&bytes);
                f
            } else {
                if out.len() % 2 == 1 {
                    out.push(0);
                }
                let at = out.len() as u32;
                out.extend_from_slice(&bytes);
                at.to_le_bytes()
            };
            placed.push((*tag, value.kind(), value.count(), field));
        }
        if out.len() % 2 == 1 {
            out.push(0);
        }
        let ifd = u32::try_from(out.len()).map_err(|_| Error::Limit("TIFF over 4 GiB".into()))?;
        out[link_at..link_at + 4].copy_from_slice(&ifd.to_le_bytes());
        out.extend_from_slice(&(placed.len() as u16).to_le_bytes());
        for (tag, kind, count, field) in placed {
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&count.to_le_bytes());
            out.extend_from_slice(&field);
        }
        link_at = out.len();
        out.extend_from_slice(&[0; 4]);
    }
    Ok(out)
}
