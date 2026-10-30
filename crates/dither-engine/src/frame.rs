//! Turning a node's output into a frame (§12.4): a format, a size and a binary payload the render
//! worker draws without knowing anything about nodes.
//!
//! Frames carry results at their working resolution, as semantic values (palette indices, bits,
//! cells), and the worker enlarges them: a 1080p dithered frame is 2 MB instead of 8 (§12.6).

use dither_base::par::{BAND_ROWS, try_for_each_band};
use dither_base::{GlyphAtlas, Image, Layout, PathSet, Plane, PointSet};
use dither_color::transfer::linear_to_srgb_fast;
use dither_color::{Palette, Rgb8};
use dither_graph::{AudioFeatures, Signal, Value};

use crate::protocol::{AudioLevels, FrameFormat, SignalValue, VectorLayer};

/// A value ready to send.
#[derive(Debug, Clone, PartialEq)]
pub struct Encoded {
    pub format: FrameFormat,
    pub size: [u32; 2],
    /// Composition pixels per frame pixel.
    pub scale: u32,
    pub payload: Vec<u8>,
}

/// Encodes any port value. Values without pixels of their own get a picture of themselves: a
/// palette is a strip of its colors, a glyph atlas a sheet of its glyphs.
pub fn encode(value: &Value) -> Encoded {
    match value {
        Value::Indexed { image, scale } => indexed(image.palette(), image.indices(), *scale),
        Value::Bitmap { bits, colors, scale } => Encoded {
            format: FrameFormat::Bitmap1 {
                colors: colors.map(|c| c.to_string()),
                stride: bits.stride() as u32,
            },
            size: [bits.width(), bits.height()],
            scale: (*scale).max(1),
            payload: bits.bits().to_vec(),
        },
        Value::Image(image) => rgba8(image),
        Value::Mask(mask) => gray8(mask, |v| unit_to_u8(*v)),
        Value::ThresholdMap(map) => gray8(&map.thresholds, |t| (t >> 8) as u8),
        Value::Palette(palette) => {
            let strip = Plane::from_fn(palette.len() as u32, 1, |x, _| x as u8);
            indexed(palette, &strip, 1)
        }
        Value::Glyphs(atlas) => glyph_sheet(atlas),
        Value::CharGrid(grid) => Encoded {
            format: FrameFormat::CharGrid {
                atlas: format!("{:016x}", grid.atlas),
                cell: [grid.cell.0, grid.cell.1],
            },
            size: [grid.cols, grid.rows],
            scale: 1,
            payload: grid.to_bytes(),
        },
        Value::Paths(paths) => vector(paths, None),
        Value::Points(points) => vector(&PathSet::default(), Some(points)),
        Value::Signal(signal) => signal_frame(match signal {
            Signal::Scalar(v) => SignalValue::Scalar(*v),
            Signal::Vector(v) => SignalValue::Vector(v.clone()),
            Signal::Color(c) => SignalValue::Color(Rgb8::from_linear(*c).to_string()),
        }),
        Value::AudioFeatures(a) => signal_frame(SignalValue::Audio(audio(a))),
    }
}

fn indexed(palette: &Palette, indices: &Plane<u8>, scale: u32) -> Encoded {
    let mut payload = palette.to_rgb_bytes();
    payload.extend_from_slice(indices.as_slice());
    Encoded {
        format: FrameFormat::Indexed8 {
            colors: palette.len() as u32,
        },
        size: [indices.width(), indices.height()],
        scale: scale.max(1),
        payload,
    }
}

fn unit_to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn srgb_u8(v: f32) -> u8 {
    (linear_to_srgb_fast(v.clamp(0.0, 1.0)) * 255.0 + 0.5) as u8
}

fn gray8<T: Copy + Sync>(plane: &Plane<T>, f: impl Fn(&T) -> u8) -> Encoded {
    Encoded {
        format: FrameFormat::Gray8,
        size: [plane.width(), plane.height()],
        scale: 1,
        payload: plane.as_slice().iter().map(f).collect(),
    }
}

/// Linear light to sRGB 8-bit RGBA with straight alpha, in parallel bands.
fn rgba8(image: &Image) -> Encoded {
    let (width, height) = (image.width(), image.height());
    let planes = image.planes();
    let mut payload = vec![0u8; width as usize * height as usize * 4];
    let row_bytes = width as usize * 4;
    let _ = try_for_each_band(&mut payload, row_bytes, BAND_ROWS, |first, band| {
        for (i, row) in band.chunks_exact_mut(row_bytes).enumerate() {
            let y = (first + i) as u32;
            let source: Vec<&[f32]> = planes.iter().map(|p| p.row(y)).collect();
            for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (rgb, alpha) = match (image.layout(), source.as_slice()) {
                    (Layout::Gray, [g]) => ([g[x]; 3], 1.0),
                    (Layout::GrayAlpha, [g, a]) => ([g[x]; 3], a[x]),
                    (Layout::Rgb, [r, g, b]) => ([r[x], g[x], b[x]], 1.0),
                    (Layout::Rgba, [r, g, b, a]) => ([r[x], g[x], b[x]], a[x]),
                    _ => ([0.0; 3], 0.0),
                };
                *px = [srgb_u8(rgb[0]), srgb_u8(rgb[1]), srgb_u8(rgb[2]), unit_to_u8(alpha)];
            }
        }
        Ok::<(), ()>(())
    });
    Encoded {
        format: FrameFormat::Rgba8,
        size: [width, height],
        scale: 1,
        payload,
    }
}

/// Glyphs on a sheet sixteen across, as coverage.
fn glyph_sheet(atlas: &GlyphAtlas) -> Encoded {
    const ACROSS: u32 = 16;
    let (cw, ch) = atlas.cell;
    let n = atlas.len() as u32;
    let cols = n.clamp(1, ACROSS);
    let rows = n.div_ceil(ACROSS).max(1);
    let sheet = Plane::from_fn(cols * cw, rows * ch, |x, y| {
        let (col, row) = (x / cw.max(1), y / ch.max(1));
        let glyph = (row * ACROSS + col) as usize;
        atlas
            .coverage
            .get(glyph)
            .and_then(|c| c.get(((y % ch) * cw + x % cw) as usize))
            .copied()
            .unwrap_or(0.0)
    });
    gray8(&sheet, |v| unit_to_u8(*v))
}

fn vector(paths: &PathSet, points: Option<&PointSet>) -> Encoded {
    let path_points: usize = paths.paths.iter().map(|p| p.points.len()).sum();
    let dots = points.map_or(&[][..], |p| &p.points[..]);
    let mut payload = Vec::with_capacity(paths.paths.len() * 16 + path_points * 8 + dots.len() * 16);
    let mut first = 0u32;
    for path in &paths.paths {
        let count = path.points.len() as u32;
        payload.extend_from_slice(&first.to_le_bytes());
        payload.extend_from_slice(&count.to_le_bytes());
        payload.extend_from_slice(&path.layer.to_le_bytes());
        payload.extend_from_slice(&[u8::from(path.closed), 0]);
        payload.extend_from_slice(&path.width.to_le_bytes());
        first += count;
    }
    for [x, y] in paths.paths.iter().flat_map(|p| &p.points) {
        payload.extend_from_slice(&x.to_le_bytes());
        payload.extend_from_slice(&y.to_le_bytes());
    }
    for dot in dots {
        for v in [dot.x, dot.y, dot.radius] {
            payload.extend_from_slice(&v.to_le_bytes());
        }
        payload.extend_from_slice(&dot.color.to_le_bytes());
        payload.extend_from_slice(&[0, 0]);
    }
    let (width, height) = match points {
        Some(p) if paths.paths.is_empty() => (p.width, p.height),
        _ => (paths.width, paths.height),
    };
    Encoded {
        format: FrameFormat::Vector {
            width,
            height,
            paths: paths.paths.len() as u32,
            path_points: path_points as u32,
            points: dots.len() as u32,
            layers: paths
                .layers
                .iter()
                .map(|l| VectorLayer {
                    name: l.name.clone(),
                    color: Rgb8::from_u32(l.color).to_string(),
                    width: l.width,
                })
                .collect(),
        },
        size: [width.ceil().max(0.0) as u32, height.ceil().max(0.0) as u32],
        scale: 1,
        payload,
    }
}

fn audio(a: &AudioFeatures) -> AudioLevels {
    AudioLevels {
        rms: a.rms,
        bands: a.bands.clone(),
        onset: a.onset,
    }
}

fn signal_frame(value: SignalValue) -> Encoded {
    Encoded {
        format: FrameFormat::Signal { value },
        size: [0, 0],
        scale: 1,
        payload: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use dither_base::{Bitmap1, Cell, CharGrid, Path, PenLayer, Point, Transfer};
    use dither_color::Indexed;

    use super::*;

    #[test]
    fn indexed_frames_carry_the_palette_then_indices() {
        let indices = Plane::from_fn(3, 2, |x, y| ((x + y) % 2) as u8);
        let value = Value::Indexed {
            image: Arc::new(Indexed::new(indices, Palette::named("1bit").unwrap())),
            scale: 2,
        };
        let e = encode(&value);
        assert_eq!(e.format, FrameFormat::Indexed8 { colors: 2 });
        assert_eq!((e.size, e.scale), ([3, 2], 2));
        assert_eq!(e.payload, [0, 0, 0, 255, 255, 255, 0, 1, 0, 1, 0, 1]);
    }

    #[test]
    fn images_become_srgb_with_straight_alpha() {
        let planes = vec![
            Plane::new(2, 1, 0.0),
            Plane::new(2, 1, 1.0),
            Plane::new(2, 1, dither_color::transfer::decode_u8(128)),
            Plane::from_vec(2, 1, vec![1.0, 0.5]).unwrap(),
        ];
        let image = Image::new(Layout::Rgba, Transfer::Linear, planes).unwrap();
        let e = encode(&Value::Image(Arc::new(image)));
        assert_eq!(e.format, FrameFormat::Rgba8);
        // Color goes back to its sRGB code value; alpha stays linear.
        assert_eq!(e.payload, [0, 255, 128, 255, 0, 255, 128, 128]);
        let gray = Image::new(Layout::Gray, Transfer::Linear, vec![Plane::new(1, 1, 1.0)]).unwrap();
        assert_eq!(encode(&Value::Image(Arc::new(gray))).payload, [255; 4]);
        for i in 0..=255u8 {
            assert_eq!(srgb_u8(dither_color::transfer::decode_u8(i)), i);
        }
    }

    #[test]
    fn bitmaps_masks_and_cells() {
        let mut bits = Bitmap1::new(10, 1);
        bits.set(0, 0, true);
        let e = encode(&Value::Bitmap {
            bits: Arc::new(bits),
            colors: [Rgb8::BLACK, Rgb8::WHITE],
            scale: 1,
        });
        assert_eq!(
            e.format,
            FrameFormat::Bitmap1 {
                colors: ["#000000".into(), "#ffffff".into()],
                stride: 2
            }
        );
        assert_eq!(e.payload, [0b1000_0000, 0]);

        let mask = Plane::from_vec(2, 1, vec![0.0, 1.0]).unwrap();
        assert_eq!(encode(&Value::Mask(Arc::new(mask))).payload, [0, 255]);

        let mut grid = CharGrid::new(2, 1, (8, 16), 0xabc);
        grid.set(0, 0, Cell::new('A', 0x112233, 0));
        let e = encode(&Value::CharGrid(Arc::new(grid)));
        assert_eq!(
            e.format,
            FrameFormat::CharGrid {
                atlas: "0000000000000abc".into(),
                cell: [8, 16]
            }
        );
        assert_eq!(e.payload.len(), 24);
        assert_eq!(&e.payload[..8], &[65, 0, 0, 0, 0x33, 0x22, 0x11, 0]);
    }

    #[test]
    fn vectors_pack_paths_then_points() {
        let paths = PathSet {
            width: 10.0,
            height: 5.0,
            paths: vec![
                Path {
                    points: vec![[0.0, 0.0], [1.0, 2.0]],
                    closed: true,
                    layer: 1,
                    width: 0.5,
                },
                Path {
                    points: vec![[3.0, 4.0]],
                    ..Path::default()
                },
            ],
            layers: vec![PenLayer {
                name: "ink".into(),
                color: 0xff0000,
                width: 1.0,
            }],
        };
        let e = encode(&Value::Paths(Arc::new(paths)));
        let FrameFormat::Vector {
            paths,
            path_points,
            layers,
            ..
        } = &e.format
        else {
            panic!("not a vector frame");
        };
        assert_eq!((*paths, *path_points), (2, 3));
        assert_eq!(layers[0].color, "#ff0000");
        assert_eq!(e.payload.len(), 2 * 16 + 3 * 8);
        assert_eq!(&e.payload[16..20], &2u32.to_le_bytes(), "second path starts at point 2");
        assert_eq!(e.size, [10, 5]);

        let dots = PointSet {
            width: 4.0,
            height: 4.0,
            points: vec![Point {
                x: 1.0,
                y: 2.0,
                radius: 0.5,
                color: 3,
            }],
        };
        let e = encode(&Value::Points(Arc::new(dots)));
        assert_eq!(e.payload.len(), 16);
        assert_eq!(&e.payload[12..14], &3u16.to_le_bytes());
    }

    #[test]
    fn signals_have_no_payload() {
        let e = encode(&Value::Signal(Signal::Scalar(0.5)));
        assert_eq!(
            e.format,
            FrameFormat::Signal {
                value: SignalValue::Scalar(0.5)
            }
        );
        assert!(e.payload.is_empty());
        let e = encode(&Value::Palette(Arc::new(Palette::named("gameboy").unwrap())));
        assert_eq!(e.size, [4, 1]);
        assert_eq!(e.payload[12..], [0, 1, 2, 3]);
    }
}
