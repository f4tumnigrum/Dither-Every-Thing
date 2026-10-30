//! Integer upscaling, the pixel grid and pixel shapes (§9.7). `shaders/upscale.wgsl`,
//! `shaders/pixel_grid.wgsl`.
//!
//! Upscaling is the only effect that changes the size. The grid and shape effects work on cells of
//! `cell × cell` output pixels and show the colour at each cell's centre, so they expect a result
//! already enlarged by [`upscale`] (or an image whose blocks line up with the cells).

use dither_base::{CancelToken, Cancelled, Image, Plane};

use crate::pixel::{Px, Rgba, lerp3, pass, rgb, with_rgb};

crate::uniform! {
    pub struct Upscale as "UpscaleParams" {
        /// Each source pixel becomes `scale × scale` output pixels.
        pub scale: u32,
    }
}

/// Nearest-neighbour enlargement by a whole factor, exact: every output pixel is a copy of one
/// input pixel. Keeps the layout.
pub fn upscale(image: &Image, p: &Upscale) -> Image {
    let scale = p.scale.max(1);
    let planes = image.planes().iter().map(|plane| upscale_plane(plane, scale)).collect();
    Image::new(image.layout(), image.transfer(), planes).expect("planes of one size")
}

/// [`upscale`] for one plane of any type, such as palette indices.
pub fn upscale_plane<T: Copy>(plane: &Plane<T>, scale: u32) -> Plane<T> {
    let scale = scale.max(1);
    let (w, h) = (plane.width() * scale, plane.height() * scale);
    let mut data = Vec::with_capacity(w as usize * h as usize);
    for y in 0..h {
        let row = plane.row(y / scale);
        data.extend((0..w).map(|x| row[(x / scale) as usize]));
    }
    Plane::from_vec(w, h, data).expect("the enlarged size")
}

crate::choice! {
    /// The shape each enlarged pixel is drawn as.
    pub enum Shape as "SHAPE" {
        Square = "square",
        Round = "round",
        /// A round dot brightest in the middle, like an LED seen up close.
        Led = "led",
    }
}

crate::uniform! {
    pub struct PixelGrid as "PixelGridParams" {
        /// Output pixels per cell.
        pub cell: u32,
        pub shape: Shape,
        /// The shape's size as a fraction of the cell: its width for squares, its diameter for dots.
        pub fill: f32,
        /// Extra width of the shape's edge in pixels; 0 antialiases over one pixel.
        pub softness: f32,
        /// Width of the grid lines along the top and left of each cell, in pixels.
        pub grid: f32,
        pub grid_opacity: f32,
        pub grid_color: [f32; 3],
        /// What shows between shapes.
        pub background: [f32; 3],
    }
}

impl PixelGrid {
    /// Changes nothing.
    pub const IDENTITY: Self = Self {
        cell: 1,
        shape: Shape::Square,
        fill: 1.0,
        softness: 0.0,
        grid: 0.0,
        grid_opacity: 0.0,
        grid_color: [0.0; 3],
        background: [0.0; 3],
    };
}

/// Where an output pixel's centre sits in its cell, from the cell's centre, in pixels; and the
/// pixel at the cell's centre, which gives the cell its colour.
#[inline]
pub(crate) fn in_cell(x: u32, y: u32, cell: u32) -> ([f32; 2], [i32; 2]) {
    let cell = cell.max(1);
    let half = cell as f32 * 0.5;
    let local = [(x % cell) as f32 + 0.5 - half, (y % cell) as f32 + 0.5 - half];
    let centre = [
        ((x / cell) * cell + cell / 2) as i32,
        ((y / cell) * cell + cell / 2) as i32,
    ];
    (local, centre)
}

/// How much of a pixel a shape covers, from the signed distance `s` of its centre to the shape's
/// edge (negative inside), over an edge `1 + softness` pixels wide.
#[inline]
pub(crate) fn coverage(s: f32, softness: f32) -> f32 {
    (0.5 - s / (1.0 + softness.max(0.0))).clamp(0.0, 1.0)
}

/// The share of a cell's colour at `local` for a shape of radius `r`.
#[inline]
pub(crate) fn shape_coverage(shape: Shape, local: [f32; 2], r: f32, softness: f32) -> f32 {
    match shape {
        Shape::Square => coverage(local[0].abs().max(local[1].abs()) - r, softness),
        Shape::Round => coverage(round_distance(local) - r, softness),
        Shape::Led => {
            let d = round_distance(local);
            let falloff = if r > 0.0 { 1.0 - 0.6 * (d / r) * (d / r) } else { 0.0 };
            coverage(d - r, softness) * falloff.max(0.0)
        }
    }
}

#[inline]
pub(crate) fn round_distance(local: [f32; 2]) -> f32 {
    (local[0] * local[0] + local[1] * local[1]).sqrt()
}

/// The pixel grid at one output pixel.
fn grid_at(src: &Rgba, p: &PixelGrid, x: u32, y: u32) -> Px {
    let cell = p.cell.max(1);
    let (local, centre) = in_cell(x, y, cell);
    let c = src.load(centre[0], centre[1]);
    let r = p.fill * cell as f32 * 0.5;
    let cover = shape_coverage(p.shape, local, r, p.softness);
    let shaped = lerp3(p.background, rgb(c), cover);
    let line_x = (p.grid - (x % cell) as f32).clamp(0.0, 1.0);
    let line_y = (p.grid - (y % cell) as f32).clamp(0.0, 1.0);
    let line = line_x.max(line_y) * p.grid_opacity;
    with_rgb(lerp3(shaped, p.grid_color, line), c[3])
}

/// Draws each cell as a shape on a background, with grid lines between cells. Keeps the size;
/// RGB out, with alpha if the input has it.
pub fn pixel_grid(image: &Image, p: &PixelGrid, cancel: &CancelToken) -> Result<Image, Cancelled> {
    let src = Rgba::from_image(image);
    let out = pass(src.width(), src.height(), cancel, |x, y| grid_at(&src, p, x, y))?;
    Ok(out.into_image(image.layout().has_alpha()))
}

#[cfg(test)]
mod tests {
    use dither_base::{Layout, Transfer};

    use super::*;

    fn image() -> Image {
        let planes = (0..3)
            .map(|c| Plane::from_fn(4, 3, |x, y| (x + 4 * y + c) as f32 / 16.0))
            .collect();
        Image::new(Layout::Rgb, Transfer::Linear, planes).unwrap()
    }

    #[test]
    fn upscale_copies_each_pixel_into_a_block() {
        let source = image();
        let out = upscale(&source, &Upscale { scale: 3 });
        assert_eq!((out.width(), out.height()), (12, 9));
        for (a, b) in source.planes().iter().zip(out.planes()) {
            for y in 0..9 {
                for x in 0..12 {
                    assert_eq!(b.get(x, y).to_bits(), a.get(x / 3, y / 3).to_bits());
                }
            }
        }
        assert_eq!(upscale(&source, &Upscale { scale: 1 }), source);
    }

    #[test]
    fn grid_identity_and_shapes() {
        let source = upscale(&image(), &Upscale { scale: 8 });
        let cancel = CancelToken::never();
        assert_eq!(pixel_grid(&source, &PixelGrid::IDENTITY, &cancel).unwrap(), source);
        // A full square cell is the identity at any cell size.
        let full = PixelGrid {
            cell: 8,
            ..PixelGrid::IDENTITY
        };
        assert_eq!(pixel_grid(&source, &full, &cancel).unwrap(), source);

        let round = PixelGrid {
            cell: 8,
            shape: Shape::Round,
            fill: 0.8,
            ..PixelGrid::IDENTITY
        };
        let out = pixel_grid(&source, &round, &cancel).unwrap();
        // Corners of a cell show the background; centres keep the colour.
        assert_eq!(out.planes()[0].get(8, 8), 0.0);
        assert_eq!(out.planes()[1].get(12, 12), source.planes()[1].get(12, 12));

        let lined = PixelGrid {
            cell: 8,
            grid: 1.0,
            grid_opacity: 1.0,
            grid_color: [1.0, 0.0, 0.0],
            ..PixelGrid::IDENTITY
        };
        let out = pixel_grid(&source, &lined, &cancel).unwrap();
        assert_eq!(out.planes()[0].get(8, 3), 1.0);
        assert_eq!(out.planes()[1].get(9, 3), source.planes()[1].get(9, 3));
    }

    #[test]
    fn led_dots_are_brightest_in_the_middle() {
        let source = upscale(&image(), &Upscale { scale: 9 });
        let led = PixelGrid {
            cell: 9,
            shape: Shape::Led,
            fill: 0.9,
            ..PixelGrid::IDENTITY
        };
        let out = pixel_grid(&source, &led, &CancelToken::never()).unwrap();
        let g = &out.planes()[1];
        assert!(g.get(13, 13) > g.get(15, 13));
        assert!(g.get(15, 13) > g.get(17, 13));
    }
}
