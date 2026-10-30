//! Stylized and vector output: stippling, TSP single lines, hatching, flow lines, spirals,
//! contours, path optimization and plotter/laser/CNC encoders (SVG, PDF, HPGL, G-code, DXF).
//!
//! L1: pure functions over buffers; no files, threads or clocks, so it builds for wasm32. Hosts
//! that want a time bound pass a [`Clock`](dither_base::clock::Clock) in.
//!
//! Coordinates are composition pixels with y down and pixel centers at `i + 0.5`, as in
//! [`PointSet`](dither_base::PointSet) and [`PathSet`](dither_base::PathSet). Tones are `0..=1`
//! from black to white; [`Density`] turns them into where marks go. Encoders map the units to
//! millimetres through a [`Placement`] and return bytes.

mod contour;
mod density;
pub mod encode;
mod flow;
mod geom;
mod grid;
mod hatch;
mod optimize;
mod pattern;
mod poisson;
mod raster;
mod rng;
mod stipple;
mod tsp;
mod units;

pub use contour::{ContourOptions, contours, even_levels};
pub use density::Density;
pub use flow::{FlowField, FlowLineOptions, flow_lines};
pub use hatch::{EngraveOptions, HatchLayer, HatchOptions, cross_hatch, engrave};
pub use optimize::{OptimizeOptions, OptimizeReport, merge, optimize, order, simplify, travel};
pub use pattern::{SpiralOptions, WaveOptions, spiral, waves};
pub use poisson::{PoissonOptions, poisson};
pub use raster::{RasterOptions, rasterize_paths, rasterize_points};
pub use stipple::{DotSize, Progress, StippleOptions, Stippling, color_stipples, energy, lloyd_step, stipple, voronoi};
pub use tsp::{Tour, TourProgress, TspOptions, nearest_neighbour_tour, neighbours, or_opt, tour_length, tsp, two_opt};
pub use units::{Placement, points_to_paths, scale_paths, scale_points};

use dither_base::Cancelled;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Cancelled(#[from] Cancelled),
    #[error("{0}")]
    Invalid(String),
}
