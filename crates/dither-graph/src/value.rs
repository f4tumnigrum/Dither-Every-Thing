use std::sync::Arc;

use dither_base::{Bitmap1, CharGrid, GlyphAtlas, Image, PathSet, Plane, PointSet, ThresholdMap};
use dither_color::{Indexed, Palette, Rgb8};
use serde::{Deserialize, Serialize};

/// What a port carries. Ports connect only when their types match: conversions are explicit
/// nodes, so nothing loses its meaning by accident.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortType {
    /// Linear-light planar `f32`, possibly with straight alpha.
    Image,
    /// One `f32` plane, 0 to 1.
    Mask,
    /// Palette indices: a dithered result.
    Indexed,
    /// Two colors packed a bit per pixel.
    Bitmap,
    Palette,
    ThresholdMap,
    Glyphs,
    CharGrid,
    Points,
    Paths,
    /// A control value over time: a number, a vector or a color.
    Signal,
    AudioFeatures,
}

/// A control signal at one moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Signal {
    Scalar(f64),
    Vector(Vec<f64>),
    /// Linear-light RGB.
    Color([f32; 3]),
}

impl Signal {
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Scalar(v) => serde_json::json!(v),
            Self::Vector(v) => serde_json::json!(v),
            Self::Color(c) => serde_json::json!(Rgb8::from_linear(*c).to_string()),
        }
    }
}

/// Features of the audio at one moment, for driving parameters.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AudioFeatures {
    /// Root-mean-square level, 0 to 1.
    pub rms: f32,
    /// Levels of frequency bands, low to high, 0 to 1.
    pub bands: Vec<f32>,
    /// Whether a note or beat starts here.
    pub onset: bool,
}

/// A value on a port.
///
/// Quantized results carry `scale`: each of their pixels or cells stands for `scale × scale`
/// composition pixels, and the display and exports enlarge them by that much.
#[derive(Debug, Clone)]
pub enum Value {
    Image(Arc<Image>),
    Mask(Arc<Plane<f32>>),
    Indexed {
        image: Arc<Indexed>,
        scale: u32,
    },
    Bitmap {
        bits: Arc<Bitmap1>,
        colors: [Rgb8; 2],
        scale: u32,
    },
    Palette(Arc<Palette>),
    ThresholdMap(Arc<ThresholdMap>),
    Glyphs(Arc<GlyphAtlas>),
    CharGrid(Arc<CharGrid>),
    Points(Arc<PointSet>),
    Paths(Arc<PathSet>),
    Signal(Signal),
    AudioFeatures(Arc<AudioFeatures>),
}

impl Value {
    pub fn port_type(&self) -> PortType {
        match self {
            Self::Image(_) => PortType::Image,
            Self::Mask(_) => PortType::Mask,
            Self::Indexed { .. } => PortType::Indexed,
            Self::Bitmap { .. } => PortType::Bitmap,
            Self::Palette(_) => PortType::Palette,
            Self::ThresholdMap(_) => PortType::ThresholdMap,
            Self::Glyphs(_) => PortType::Glyphs,
            Self::CharGrid(_) => PortType::CharGrid,
            Self::Points(_) => PortType::Points,
            Self::Paths(_) => PortType::Paths,
            Self::Signal(_) => PortType::Signal,
            Self::AudioFeatures(_) => PortType::AudioFeatures,
        }
    }

    /// Roughly how much memory the value holds, for the cache budget.
    pub fn bytes(&self) -> usize {
        match self {
            Self::Image(i) => i.planes().iter().map(|p| p.len() * 4).sum(),
            Self::Mask(m) => m.len() * 4,
            Self::Indexed { image, .. } => image.indices().len() + 768,
            Self::Bitmap { bits, .. } => bits.bits().len(),
            Self::Palette(p) => p.len() * 3,
            Self::ThresholdMap(m) => m.thresholds.len() * 2,
            Self::Glyphs(g) => g.coverage.iter().map(|c| c.len() * 4).sum::<usize>() + g.chars.len() * 5,
            Self::CharGrid(g) => g.cells.len() * 12,
            Self::Points(p) => p.points.len() * 16,
            Self::Paths(p) => p.paths.iter().map(|p| p.points.len() * 8 + 16).sum(),
            Self::Signal(_) => 32,
            Self::AudioFeatures(a) => a.bands.len() * 4 + 16,
        }
    }

    /// Pixel size, for values that have one.
    pub fn size(&self) -> Option<(u32, u32)> {
        match self {
            Self::Image(i) => Some((i.width(), i.height())),
            Self::Mask(m) => Some((m.width(), m.height())),
            Self::Indexed { image, .. } => Some((image.width(), image.height())),
            Self::Bitmap { bits, .. } => Some((bits.width(), bits.height())),
            Self::CharGrid(g) => Some((g.cols, g.rows)),
            _ => None,
        }
    }

    pub fn as_image(&self) -> Option<&Arc<Image>> {
        match self {
            Self::Image(i) => Some(i),
            _ => None,
        }
    }

    pub fn as_mask(&self) -> Option<&Arc<Plane<f32>>> {
        match self {
            Self::Mask(m) => Some(m),
            _ => None,
        }
    }

    pub fn as_palette(&self) -> Option<&Arc<Palette>> {
        match self {
            Self::Palette(p) => Some(p),
            _ => None,
        }
    }

    pub fn as_signal(&self) -> Option<&Signal> {
        match self {
            Self::Signal(s) => Some(s),
            _ => None,
        }
    }
}
