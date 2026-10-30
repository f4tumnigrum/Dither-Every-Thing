//! What every effect is built from, mirrored one for one by `shaders/common.wgsl`: four planes
//! like an RGBA texture, a pass that computes each output pixel from loads of its inputs, clamped
//! and bilinear loads, a two-product `lerp`, and value noise from the coordinate hash.

use dither_base::par::{BAND_ROWS, for_each_band_zip};
use dither_base::{CancelToken, Cancelled, Image, Layout, Plane, Transfer, hash};

/// A linear-light RGBA pixel, as a shader sees one.
pub type Px = [f32; 4];

/// An image as four planes, R, G, B and straight alpha, the way the GPU holds it in an
/// `rgba32float` texture. Gray is repeated into R, G and B; a missing alpha is 1.
#[derive(Debug, Clone, PartialEq)]
pub struct Rgba {
    width: u32,
    height: u32,
    planes: [Vec<f32>; 4],
}

impl Rgba {
    pub fn from_image(image: &Image) -> Self {
        let (width, height) = (image.width(), image.height());
        let color = image.color_planes();
        let take = |i: usize| color[i.min(color.len() - 1)].as_slice().to_vec();
        let alpha = image
            .alpha()
            .map_or_else(|| vec![1.0; color[0].len()], |a| a.as_slice().to_vec());
        Self {
            width,
            height,
            planes: [take(0), take(1), take(2), alpha],
        }
    }

    /// Back to an image: RGB, with alpha when `alpha` is set.
    pub fn into_image(self, alpha: bool) -> Image {
        let [r, g, b, a] = self.planes;
        let plane = |data| Plane::from_vec(self.width, self.height, data).expect("planes of the image size");
        let mut planes = vec![plane(r), plane(g), plane(b)];
        let layout = if alpha {
            planes.push(plane(a));
            Layout::Rgba
        } else {
            Layout::Rgb
        };
        Image::new(layout, Transfer::Linear, planes).expect("planes of one size")
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The pixel at `(x, y)`, clamped to the edges like `load` in `common.wgsl`.
    #[inline]
    pub fn load(&self, x: i32, y: i32) -> Px {
        let x = x.clamp(0, self.width as i32 - 1) as usize;
        let y = y.clamp(0, self.height as i32 - 1) as usize;
        let i = y * self.width as usize + x;
        [
            self.planes[0][i],
            self.planes[1][i],
            self.planes[2][i],
            self.planes[3][i],
        ]
    }

    /// Bilinear interpolation at `(x, y)` in pixel units, where pixel centres sit on whole numbers:
    /// `bilinear(x as f32, y as f32) == load(x, y)` exactly.
    #[inline]
    pub fn bilinear(&self, x: f32, y: f32) -> Px {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (ix, iy) = (x0 as i32, y0 as i32);
        let top = lerp4(self.load(ix, iy), self.load(ix + 1, iy), fx);
        let bottom = lerp4(self.load(ix, iy + 1), self.load(ix + 1, iy + 1), fx);
        lerp4(top, bottom, fy)
    }
}

/// Runs a pass: `f(x, y)` for every pixel of a `width × height` output, in bands of rows.
/// Checks `cancel` once a band and returns [`Cancelled`] after the loop if it was set.
pub fn pass(
    width: u32,
    height: u32,
    cancel: &CancelToken,
    f: impl Fn(u32, u32) -> Px + Sync,
) -> Result<Rgba, Cancelled> {
    let len = width as usize * height as usize;
    let mut planes: [Vec<f32>; 4] = std::array::from_fn(|_| vec![0.0; len]);
    let w = width as usize;
    let [r, g, b, a] = &mut planes;
    for_each_band_zip(
        [r.as_mut_slice(), g.as_mut_slice(), b.as_mut_slice(), a.as_mut_slice()],
        w,
        BAND_ROWS,
        |first, [r, g, b, a]| {
            if cancel.is_cancelled() {
                return;
            }
            for (i, ((r, g), (b, a))) in r
                .chunks_mut(w)
                .zip(g.chunks_mut(w))
                .zip(b.chunks_mut(w).zip(a.chunks_mut(w)))
                .enumerate()
            {
                let y = (first + i) as u32;
                for x in 0..w {
                    let [pr, pg, pb, pa] = f(x as u32, y);
                    (r[x], g[x], b[x], a[x]) = (pr, pg, pb, pa);
                }
            }
        },
    );
    cancel.check()?;
    Ok(Rgba { width, height, planes })
}

/// `a·(1 − t) + b·t`: exactly `a` at `t = 0` and exactly `b` at `t = 1`, unlike `a + (b − a)·t`, so
/// effects at their identity settings return their input bit for bit. `common.wgsl` defines the
/// same; WGSL's built-in `mix` leaves the formula to the implementation.
#[inline]
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a * (1.0 - t) + b * t
}

#[inline]
pub fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [lerp(a[0], b[0], t), lerp(a[1], b[1], t), lerp(a[2], b[2], t)]
}

#[inline]
pub fn lerp4(a: Px, b: Px, t: f32) -> Px {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
        lerp(a[3], b[3], t),
    ]
}

#[inline]
pub fn rgb(p: Px) -> [f32; 3] {
    [p[0], p[1], p[2]]
}

#[inline]
pub fn with_rgb(c: [f32; 3], alpha: f32) -> Px {
    [c[0], c[1], c[2], alpha]
}

/// `t²(3 − 2t)` on `t` clamped to `0..=1`.
#[inline]
pub fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Rounds half away from zero as `floor(|v| + 0.5)` with `v`'s sign, the same operations as
/// `round_away` in `common.wgsl` (WGSL's `round` goes to even).
#[inline]
pub fn round(v: f32) -> f32 {
    (v.abs() + 0.5).floor().copysign(v)
}

/// `x − floor(x)`, as WGSL's `fract`.
#[inline]
pub fn fract(x: f32) -> f32 {
    x - x.floor()
}

/// A noise value in `0..1` for a lattice point.
#[inline]
pub fn noise(seed: u64, x: u32, y: u32, frame: u32) -> f32 {
    hash::to_unit(hash::coord(seed, x, y, frame))
}

/// Value noise: hashed lattice values at every `size` pixels, blended with smoothstep weights. At
/// `size` 1 it is white noise, one value per pixel. `x` and `y` are pixel indices.
pub fn value_noise(seed: u64, x: u32, y: u32, frame: u32, size: f32) -> f32 {
    let size = size.max(1.0);
    let (u, v) = (x as f32 / size, y as f32 / size);
    let (u0, v0) = (u.floor(), v.floor());
    let (fu, fv) = (smooth(u - u0), smooth(v - v0));
    let (iu, iv) = (u0 as u32, v0 as u32);
    let at = |du: u32, dv: u32| noise(seed, iu.wrapping_add(du), iv.wrapping_add(dv), frame);
    lerp(lerp(at(0, 0), at(1, 0), fu), lerp(at(0, 1), at(1, 1), fu), fv)
}

/// Relative luminance of linear-light sRGB, Rec. 709 weights.
#[inline]
pub fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Centred coordinates of a pixel: `-1..1` across each axis.
#[inline]
pub fn centred(x: u32, y: u32, width: u32, height: u32) -> [f32; 2] {
    [
        (x as f32 + 0.5) / width as f32 * 2.0 - 1.0,
        (y as f32 + 0.5) / height as f32 * 2.0 - 1.0,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(width: u32, height: u32) -> Image {
        let planes = (0..3)
            .map(|c| Plane::from_fn(width, height, |x, y| (x * 7 + y * 3 + c) as f32 / 40.0))
            .collect();
        Image::new(Layout::Rgb, Transfer::Linear, planes).unwrap()
    }

    #[test]
    fn round_trips_and_promotes_gray() {
        let rgb = image(5, 4);
        assert_eq!(Rgba::from_image(&rgb).into_image(false), rgb);
        let gray = Image::new(Layout::Gray, Transfer::Linear, vec![Plane::new(2, 2, 0.25)]).unwrap();
        let out = Rgba::from_image(&gray);
        assert_eq!(out.load(1, 1), [0.25, 0.25, 0.25, 1.0]);
    }

    #[test]
    fn bilinear_is_exact_on_pixel_centres() {
        let buf = Rgba::from_image(&image(6, 5));
        for y in 0..5 {
            for x in 0..6 {
                assert_eq!(buf.bilinear(x as f32, y as f32), buf.load(x, y));
            }
        }
        let mid = buf.bilinear(1.5, 2.0);
        let (a, b) = (buf.load(1, 2), buf.load(2, 2));
        assert!((mid[0] - (a[0] + b[0]) / 2.0).abs() < 1e-6);
        assert_eq!(buf.load(-3, 9), buf.load(0, 4));
    }

    #[test]
    fn lerp_is_exact_at_the_ends() {
        for (a, b) in [(0.1f32, 0.7f32), (-3.0, 1e-7), (0.3, 0.3)] {
            assert_eq!(lerp(a, b, 0.0).to_bits(), a.to_bits());
            assert_eq!(lerp(a, b, 1.0).to_bits(), b.to_bits());
        }
    }

    #[test]
    fn value_noise_is_white_at_size_one_and_smooth_above() {
        assert_eq!(value_noise(5, 3, 4, 0, 1.0), noise(5, 3, 4, 0));
        let a = value_noise(5, 10, 10, 0, 8.0);
        let b = value_noise(5, 11, 10, 0, 8.0);
        assert!((a - b).abs() < 0.2);
        assert!((0.0..1.0).contains(&a));
    }
}
