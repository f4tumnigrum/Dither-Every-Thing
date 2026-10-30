//! Image sequences named by a numbered template: `frame_%04d.png` (printf style), `frame_####.png`
//! (one `#` per digit) or `frame_%d.png` (no padding).

use crate::decode::MAX_ALLOC;
use crate::{DecodeOptions, Decoded, Error};

/// A file name with a frame number in it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SequencePattern {
    prefix: String,
    suffix: String,
    /// Digits to zero-pad to; 0 for none.
    width: usize,
}

impl SequencePattern {
    /// Reads a template with exactly one number placeholder. Templates name files, not paths, so
    /// separators and `..` are refused.
    pub fn parse(template: &str) -> Result<Self, Error> {
        let bad = |why: &str| Error::Invalid(format!("sequence template {template:?}: {why}"));
        if template.contains(['/', '\\', '\0']) || template == ".." || template.starts_with("..") {
            return Err(bad("a file name, without folders"));
        }
        let (prefix, width, suffix) = if let Some(at) = template.find('%') {
            let rest = &template[at + 1..];
            let digits = rest.find('d').ok_or_else(|| bad("a % without d"))?;
            let spec = &rest[..digits];
            let width = if spec.is_empty() {
                0
            } else if spec.starts_with('0') && spec.len() > 1 && spec.bytes().all(|b| b.is_ascii_digit()) {
                spec[1..].parse().map_err(|_| bad("bad width"))?
            } else {
                return Err(bad("only %d and %0Nd are understood"));
            };
            (&template[..at], width, &rest[digits + 1..])
        } else if let Some(at) = template.find('#') {
            let width = template[at..].bytes().take_while(|&b| b == b'#').count();
            (&template[..at], width, &template[at + width..])
        } else {
            return Err(bad("no %d or # for the frame number"));
        };
        if suffix.contains('%') || suffix.contains('#') || width > 10 {
            return Err(bad("one frame number of at most 10 digits"));
        }
        Ok(Self {
            prefix: prefix.to_owned(),
            suffix: suffix.to_owned(),
            width,
        })
    }

    /// The file name of frame `n`.
    pub fn name(&self, n: u32) -> String {
        format!("{}{n:0width$}{}", self.prefix, self.suffix, width = self.width)
    }

    /// The frame number in `file_name`, if it fits the template.
    pub fn number(&self, file_name: &str) -> Option<u32> {
        let digits = file_name.strip_prefix(&self.prefix)?.strip_suffix(&self.suffix)?;
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let padded_ok = if self.width == 0 {
            digits == "0" || !digits.starts_with('0')
        } else {
            digits.len() == self.width || (digits.len() > self.width && !digits.starts_with('0'))
        };
        padded_ok.then(|| digits.parse().ok()).flatten()
    }
}

/// Decodes the files of a sequence, which must all have the same size.
pub fn decode_sequence(files: &[&[u8]], options: &DecodeOptions) -> Result<Vec<Decoded>, Error> {
    let mut out: Vec<Decoded> = Vec::with_capacity(files.len());
    let mut memory = 0u64;
    for (i, bytes) in files.iter().enumerate() {
        let decoded = crate::decode_with(bytes, options)?;
        let image = &decoded.image;
        memory += u64::from(image.width()) * u64::from(image.height()) * 4 * image.layout().channels() as u64;
        if memory > MAX_ALLOC {
            return Err(Error::Limit(format!(
                "{} frames need more than {MAX_ALLOC} bytes",
                i + 1
            )));
        }
        if let Some(first) = out.first()
            && (first.image.width(), first.image.height()) != (image.width(), image.height())
        {
            return Err(Error::Invalid(format!(
                "frame {i} is {}×{}, the first {}×{}",
                image.width(),
                image.height(),
                first.image.width(),
                first.image.height()
            )));
        }
        out.push(decoded);
    }
    Ok(out)
}

/// The files in `dir` that fit `pattern`, by frame number.
#[cfg(feature = "native")]
pub fn find_sequence(
    dir: &std::path::Path,
    pattern: &SequencePattern,
) -> Result<Vec<(u32, std::path::PathBuf)>, Error> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        if let Some(n) = entry.file_name().to_str().and_then(|name| pattern.number(name)) {
            found.push((n, entry.path()));
        }
    }
    found.sort();
    found.dedup_by_key(|(n, _)| *n);
    Ok(found)
}

/// Reads and decodes a sequence from `dir`, in frame order.
#[cfg(feature = "native")]
pub fn read_sequence(
    dir: &std::path::Path,
    pattern: &SequencePattern,
    options: &DecodeOptions,
) -> Result<Vec<(u32, Decoded)>, Error> {
    let files = find_sequence(dir, pattern)?;
    if files.is_empty() {
        return Err(Error::Invalid(format!("no files named like {}", pattern.name(0))));
    }
    let mut bytes = Vec::with_capacity(files.len());
    for (_, path) in &files {
        bytes.push(std::fs::read(path)?);
    }
    let slices: Vec<&[u8]> = bytes.iter().map(Vec::as_slice).collect();
    let decoded = decode_sequence(&slices, options)?;
    Ok(files.into_iter().map(|(n, _)| n).zip(decoded).collect())
}

/// Encodes and writes pictures as a numbered sequence in `dir`, from frame `first`; each file is
/// written atomically. Returns the paths and anything the encoder warned about.
#[cfg(feature = "native")]
pub fn write_sequence(
    dir: &std::path::Path,
    pattern: &SequencePattern,
    first: u32,
    pictures: &[crate::Picture<'_>],
    format: crate::Format,
    options: &crate::encode::EncodeOptions,
) -> Result<(Vec<std::path::PathBuf>, Vec<crate::Warning>), Error> {
    let encoded = crate::encode_sequence(pictures, pattern, first, format, options)?;
    let mut paths = Vec::with_capacity(encoded.len());
    let mut warnings = Vec::new();
    for (name, file) in encoded {
        let path = dir.join(name);
        crate::project::write_atomic(&path, &file.bytes)?;
        for w in file.warnings {
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
        paths.push(path);
    }
    Ok((paths, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_name_and_match() {
        let p = SequencePattern::parse("frame_%04d.png").unwrap();
        assert_eq!(p.name(7), "frame_0007.png");
        assert_eq!(p.name(12345), "frame_12345.png");
        assert_eq!(p.number("frame_0007.png"), Some(7));
        assert_eq!(p.number("frame_12345.png"), Some(12345));
        assert_eq!(p.number("frame_007.png"), None);
        assert_eq!(p.number("frame_00007.png"), None);
        assert_eq!(p.number("frame_0007.jpg"), None);
        let hashes = SequencePattern::parse("shot.###.tif").unwrap();
        assert_eq!(hashes.name(5), "shot.005.tif");
        assert_eq!(hashes.number("shot.042.tif"), Some(42));
        let plain = SequencePattern::parse("%d.bmp").unwrap();
        assert_eq!(plain.number("10.bmp"), Some(10));
        assert_eq!(plain.number("010.bmp"), None);
        for bad in ["frame.png", "../x_%d.png", "a/%d.png", "%x.png", "%d_%d.png", "%5d.png"] {
            assert!(SequencePattern::parse(bad).is_err(), "{bad}");
        }
    }
}
