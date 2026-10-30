//! The loops every adjustment shares: over samples, over RGB triples or over luminance, in bands of
//! rows that run in parallel, with alpha passed through untouched.

use std::borrow::Cow;

use dither_base::par::{BAND_ROWS, for_each_band_zip, try_for_each_band};
use dither_base::{CancelToken, Cancelled, Image, Layout, Plane};
use dither_color::luminance;

/// `image` with its colour planes replaced by `color` (one or three), keeping alpha and the
/// transfer tag.
pub(crate) fn with_color(image: &Image, mut color: Vec<Plane<f32>>) -> Image {
    let alpha = image.alpha().cloned();
    let layout = match (color.len(), alpha.is_some()) {
        (1, false) => Layout::Gray,
        (1, true) => Layout::GrayAlpha,
        (_, false) => Layout::Rgb,
        (_, true) => Layout::Rgba,
    };
    color.extend(alpha);
    Image::new(layout, image.transfer(), color).expect("planes the size of the image")
}

/// The colour planes of `image` as three owned planes, repeating gray.
pub fn rgb_planes(image: &Image) -> [Plane<f32>; 3] {
    match image.color_planes() {
        [gray] => [gray.clone(), gray.clone(), gray.clone()],
        [r, g, b] => [r.clone(), g.clone(), b.clone()],
        _ => unreachable!("images have one or three colour planes"),
    }
}

/// Calls `f(channel, sample)` on every colour sample. Gray stays gray unless `rgb`, which makes
/// three channels first (for changes that treat channels differently).
pub(crate) fn map_samples(
    image: &Image,
    rgb: bool,
    cancel: &CancelToken,
    f: impl Fn(usize, f32) -> f32 + Sync + Send,
) -> Result<Image, Cancelled> {
    let mut planes: Vec<Plane<f32>> = if rgb {
        rgb_planes(image).to_vec()
    } else {
        image.color_planes().to_vec()
    };
    let width = image.width() as usize;
    for (c, plane) in planes.iter_mut().enumerate() {
        try_for_each_band(plane.as_mut_slice(), width, BAND_ROWS, |_, band| {
            cancel.check()?;
            for v in band {
                *v = f(c, *v);
            }
            Ok(())
        })?;
    }
    Ok(with_color(image, planes))
}

/// Calls `f(x, y, rgb)` on every pixel of three planes in place. Bands stop early once cancelled.
pub(crate) fn for_each_rgb(
    [r, g, b]: &mut [Plane<f32>; 3],
    cancel: &CancelToken,
    f: impl Fn(u32, u32, [f32; 3]) -> [f32; 3] + Sync + Send,
) -> Result<(), Cancelled> {
    let width = r.width() as usize;
    for_each_band_zip(
        [r.as_mut_slice(), g.as_mut_slice(), b.as_mut_slice()],
        width,
        BAND_ROWS,
        |first, [r, g, b]| {
            if cancel.is_cancelled() {
                return;
            }
            let rows = r.chunks_mut(width).zip(g.chunks_mut(width)).zip(b.chunks_mut(width));
            for (i, ((r, g), b)) in rows.enumerate() {
                let y = (first + i) as u32;
                for (x, ((r, g), b)) in r.iter_mut().zip(g.iter_mut()).zip(b.iter_mut()).enumerate() {
                    [*r, *g, *b] = f(x as u32, y, [*r, *g, *b]);
                }
            }
        },
    );
    cancel.check()
}

/// Calls `f(rgb)` on every pixel; gray images become RGB.
pub(crate) fn map_rgb(
    image: &Image,
    cancel: &CancelToken,
    f: impl Fn([f32; 3]) -> [f32; 3] + Sync + Send,
) -> Result<Image, Cancelled> {
    let mut planes = rgb_planes(image);
    for_each_rgb(&mut planes, cancel, |_, _, rgb| f(rgb))?;
    Ok(with_color(image, planes.to_vec()))
}

/// A gray image of `f(rgb)` for every pixel (gray input repeated as RGB).
pub(crate) fn map_to_gray(
    image: &Image,
    cancel: &CancelToken,
    f: impl Fn([f32; 3]) -> f32 + Sync + Send,
) -> Result<Image, Cancelled> {
    let planes = image.color_planes();
    let mut out = Plane::new(image.width(), image.height(), 0.0f32);
    let width = image.width() as usize;
    try_for_each_band(out.as_mut_slice(), width, BAND_ROWS, |first, band| {
        cancel.check()?;
        let start = first * width;
        for (i, v) in band.iter_mut().enumerate() {
            let at = |p: &Plane<f32>| p.as_slice()[start + i];
            *v = match planes {
                [gray] => f([at(gray); 3]),
                _ => f([at(&planes[0]), at(&planes[1]), at(&planes[2])]),
            };
        }
        Ok(())
    })?;
    Ok(with_color(image, vec![out]))
}

/// Changes each pixel's luminance to `f(x, y, luminance)` in linear light, keeping chromaticity
/// through [`set_luminance`]. Gray stays gray.
pub(crate) fn map_luminance(
    image: &Image,
    cancel: &CancelToken,
    f: impl Fn(u32, u32, f32) -> f32 + Sync + Send,
) -> Result<Image, Cancelled> {
    if let [gray] = image.color_planes() {
        let mut plane = gray.clone();
        let width = image.width() as usize;
        try_for_each_band(plane.as_mut_slice(), width, BAND_ROWS, |first, band| {
            cancel.check()?;
            for (i, row) in band.chunks_mut(width).enumerate() {
                let y = (first + i) as u32;
                for (x, v) in row.iter_mut().enumerate() {
                    *v = f(x as u32, y, *v);
                }
            }
            Ok(())
        })?;
        return Ok(with_color(image, vec![plane]));
    }
    let mut planes = rgb_planes(image);
    for_each_rgb(&mut planes, cancel, |x, y, rgb| {
        let y0 = luminance(rgb);
        set_luminance(rgb, y0, f(x, y, y0))
    })?;
    Ok(with_color(image, planes.to_vec()))
}

/// Linear-light `rgb` of luminance `from`, changed to luminance `to`: scaled, which keeps its
/// chromaticity, then, if that pushes a channel of an in-range colour past 1, moved towards gray at
/// the new luminance just far enough to fit (as W3C compositing's `ClipColor` does). Black has no
/// chromaticity and becomes gray.
pub fn set_luminance(rgb: [f32; 3], from: f32, to: f32) -> [f32; 3] {
    if from <= 1e-7 {
        return [to; 3];
    }
    let k = to / from;
    let scaled = rgb.map(|v| v * k);
    let max = scaled[0].max(scaled[1]).max(scaled[2]);
    if max <= 1.0 || rgb[0].max(rgb[1]).max(rgb[2]) > 1.0 {
        return scaled;
    }
    if to >= 1.0 {
        return [to; 3];
    }
    let t = (1.0 - to) / (max - to);
    scaled.map(|v| to + (v - to) * t)
}

/// `mask` at `width × height`: itself when the size matches, else sampled bilinearly at the same
/// relative position.
fn fit_mask(mask: &Plane<f32>, width: u32, height: u32) -> Cow<'_, Plane<f32>> {
    if (mask.width(), mask.height()) == (width, height) {
        return Cow::Borrowed(mask);
    }
    let (mw, mh) = (mask.width(), mask.height());
    if mw == 0 || mh == 0 {
        return Cow::Owned(Plane::new(width, height, 1.0));
    }
    let axis = |i: u32, out: u32, src: u32| {
        let p = ((f64::from(i) + 0.5) * f64::from(src) / f64::from(out) - 0.5).clamp(0.0, f64::from(src - 1));
        let i0 = p.floor() as u32;
        (i0, (i0 + 1).min(src - 1), (p - f64::from(i0)) as f32)
    };
    Cow::Owned(Plane::from_fn(width, height, |x, y| {
        let (x0, x1, fx) = axis(x, width, mw);
        let (y0, y1, fy) = axis(y, height, mh);
        let top = mask.get(x0, y0) + (mask.get(x1, y0) - mask.get(x0, y0)) * fx;
        let bottom = mask.get(x0, y1) + (mask.get(x1, y1) - mask.get(x0, y1)) * fx;
        top + (bottom - top) * fy
    }))
}

/// `result` where `mask` is 1, `original` where it is 0, mixed in linear light between. A gray
/// side becomes RGB when the other is RGB; alpha comes from `result`. A mask of another size is
/// sampled at the same relative position.
///
/// # Panics
/// If the images differ in size.
pub fn mix(original: &Image, result: &Image, mask: &Plane<f32>, cancel: &CancelToken) -> Result<Image, Cancelled> {
    assert_eq!(
        (original.width(), original.height()),
        (result.width(), result.height()),
        "mix images of one size"
    );
    let mask = fit_mask(mask, result.width(), result.height());
    let rgb = original.color_planes().len() == 3 || result.color_planes().len() == 3;
    let (base, mut planes): (Vec<Plane<f32>>, Vec<Plane<f32>>) = if rgb {
        (rgb_planes(original).to_vec(), rgb_planes(result).to_vec())
    } else {
        (original.color_planes().to_vec(), result.color_planes().to_vec())
    };
    let width = result.width() as usize;
    let m = mask.as_slice();
    for (plane, base) in planes.iter_mut().zip(&base) {
        let base = base.as_slice();
        try_for_each_band(plane.as_mut_slice(), width, BAND_ROWS, |first, band| {
            cancel.check()?;
            let start = first * width;
            for (i, v) in band.iter_mut().enumerate() {
                let k = m[start + i];
                // Exact at the ends, so a mask of 0 or 1 gives back exactly one side.
                if k <= 0.0 {
                    *v = base[start + i];
                } else if k < 1.0 {
                    let a = base[start + i];
                    *v = a + (*v - a) * k;
                }
            }
            Ok(())
        })?;
    }
    Ok(with_color(result, planes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::Transfer;

    fn gray(width: u32, height: u32, f: impl FnMut(u32, u32) -> f32) -> Image {
        Image::new(Layout::Gray, Transfer::Linear, vec![Plane::from_fn(width, height, f)]).unwrap()
    }

    #[test]
    fn set_luminance_keeps_chromaticity_and_fits() {
        let rgb = [0.4, 0.2, 0.1];
        let y0 = luminance(rgb);
        let half = set_luminance(rgb, y0, y0 / 2.0);
        assert!((half[0] / half[1] - 2.0).abs() < 1e-5);
        assert!((luminance(half) - y0 / 2.0).abs() < 1e-6);
        let bright = set_luminance(rgb, y0, 0.9);
        assert!(bright.iter().all(|v| *v <= 1.0 + 1e-6), "{bright:?}");
        assert!((luminance(bright) - 0.9).abs() < 1e-5);
        assert_eq!(set_luminance([0.0; 3], 0.0, 0.3), [0.3; 3]);
    }

    #[test]
    fn mix_takes_each_side_exactly_at_the_ends() {
        let a = gray(8, 4, |x, _| x as f32 / 8.0);
        let b = gray(8, 4, |_, y| y as f32 / 4.0);
        let mask = Plane::from_fn(8, 4, |x, _| if x < 4 { 0.0 } else { 1.0 });
        let out = mix(&a, &b, &mask, &CancelToken::never()).unwrap();
        for y in 0..4 {
            for x in 0..8 {
                let want = if x < 4 {
                    a.planes()[0].get(x, y)
                } else {
                    b.planes()[0].get(x, y)
                };
                assert_eq!(out.planes()[0].get(x, y).to_bits(), want.to_bits());
            }
        }
        let small = Plane::new(2, 1, 0.5);
        let half = mix(&a, &b, &small, &CancelToken::never()).unwrap();
        let v = half.planes()[0].get(2, 2);
        assert!((v - (a.planes()[0].get(2, 2) + b.planes()[0].get(2, 2)) / 2.0).abs() < 1e-6);
    }

    #[test]
    fn luminance_map_sees_positions_and_cancels() {
        let image = gray(5, 3, |_, _| 0.5);
        let out = map_luminance(&image, &CancelToken::never(), |x, y, _| (x + 10 * y) as f32).unwrap();
        assert_eq!(out.planes()[0].get(4, 2), 24.0);
        let cancel = CancelToken::new();
        cancel.cancel();
        assert_eq!(map_rgb(&image, &cancel, |c| c).unwrap_err(), Cancelled);
    }
}
