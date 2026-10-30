use dither_base::par::{BAND_ROWS, try_for_each_band};
use dither_base::{Image, Plane};

/// Source samples and weights for each output sample along one axis.
struct Weights {
    start: Vec<usize>,
    weights: Vec<Vec<f32>>,
}

/// Shrinking averages the source area under each output sample, which is what dithering wants:
/// no aliasing, no ringing. Growing interpolates linearly.
fn weights(from: usize, to: usize) -> Weights {
    let scale = from as f64 / to as f64;
    let mut start = Vec::with_capacity(to);
    let mut all = Vec::with_capacity(to);
    for i in 0..to {
        if scale >= 1.0 {
            let (lo, hi) = (i as f64 * scale, (i + 1) as f64 * scale);
            let first = lo.floor() as usize;
            let last = (hi.ceil() as usize).min(from);
            let w: Vec<f32> = (first..last)
                .map(|j| ((hi.min((j + 1) as f64) - lo.max(j as f64)) / scale) as f32)
                .collect();
            start.push(first);
            all.push(w);
        } else {
            let centre = ((i as f64 + 0.5) * scale - 0.5).clamp(0.0, (from - 1) as f64);
            let first = centre.floor() as usize;
            let t = (centre - first as f64) as f32;
            if first + 1 < from {
                start.push(first);
                all.push(vec![1.0 - t, t]);
            } else {
                start.push(first);
                all.push(vec![1.0]);
            }
        }
    }
    Weights { start, weights: all }
}

/// Resamples to `width`×`height`. Each axis shrinks by area or grows linearly on its own.
///
/// # Panics
/// If either size is 0.
pub fn resize(input: &Plane<f32>, width: u32, height: u32) -> Plane<f32> {
    assert!(width > 0 && height > 0, "resize to {width}×{height}");
    if (width, height) == (input.width(), input.height()) {
        return input.clone();
    }
    let across = weights(input.width() as usize, width as usize);
    let mut wide = Plane::new(width, input.height(), 0.0f32);
    let _ = try_for_each_band(wide.as_mut_slice(), width as usize, BAND_ROWS, |first, band| {
        for (i, row) in band.chunks_mut(width as usize).enumerate() {
            let src = input.row((first + i) as u32);
            for (x, out) in row.iter_mut().enumerate() {
                let taps = &across.weights[x];
                *out = src[across.start[x]..][..taps.len()]
                    .iter()
                    .zip(taps)
                    .map(|(v, w)| v * w)
                    .sum();
            }
        }
        Ok::<(), ()>(())
    });
    let down = weights(input.height() as usize, height as usize);
    let mut out = Plane::new(width, height, 0.0f32);
    let _ = try_for_each_band(out.as_mut_slice(), width as usize, BAND_ROWS, |first, band| {
        for (i, row) in band.chunks_mut(width as usize).enumerate() {
            let y = first + i;
            for (k, &w) in down.weights[y].iter().enumerate() {
                let src = wide.row((down.start[y] + k) as u32);
                for (out, v) in row.iter_mut().zip(src) {
                    *out += v * w;
                }
            }
        }
        Ok::<(), ()>(())
    });
    out
}

/// Resizes a straight-alpha image in its working transfer. Color is premultiplied before
/// filtering and divided by the resized alpha afterwards, so invisible colors cannot bleed.
///
/// # Panics
/// If either output dimension is zero.
pub fn resize_image(image: &Image, width: u32, height: u32) -> Image {
    assert!(width > 0 && height > 0, "resize to {width}×{height}");
    if (width, height) == (image.width(), image.height()) {
        return image.clone();
    }
    let planes = match image.alpha() {
        None => image.planes().iter().map(|p| resize(p, width, height)).collect(),
        Some(alpha) => {
            let resized_alpha = resize(alpha, width, height);
            let mut planes = Vec::with_capacity(image.layout().channels());
            for color in image.color_planes() {
                let premultiplied =
                    Plane::from_fn(image.width(), image.height(), |x, y| color.get(x, y) * alpha.get(x, y));
                let mut color = resize(&premultiplied, width, height);
                for (c, &a) in color.as_mut_slice().iter_mut().zip(resized_alpha.as_slice()) {
                    *c = if a > 0.0 { *c / a } else { 0.0 };
                }
                planes.push(color);
            }
            planes.push(resized_alpha);
            planes
        }
    };
    Image::new(image.layout(), image.transfer(), planes).expect("resized planes retain the image layout")
}

#[cfg(test)]
mod tests {
    use super::*;
    use dither_base::{Layout, Transfer};

    #[test]
    fn straight_alpha_resizing_keeps_visible_colors() {
        for layout in [Layout::GrayAlpha, Layout::Rgba] {
            let mut planes = vec![Plane::from_vec(2, 1, vec![1.0, 0.0]).unwrap(); layout.color_channels()];
            planes.push(Plane::from_vec(2, 1, vec![1.0, 0.0]).unwrap());
            let image = Image::new(layout, Transfer::Linear, planes).unwrap();
            for (w, h) in [(1, 1), (5, 3)] {
                let out = resize_image(&image, w, h);
                for color in out.color_planes() {
                    for (&c, &a) in color.as_slice().iter().zip(out.alpha().unwrap().as_slice()) {
                        assert!((c - if a > 0.0 { 1.0 } else { 0.0 }).abs() < 1e-6);
                    }
                }
            }
            let half = resize_image(&image, 1, 1);
            assert_eq!(half.alpha().unwrap().get(0, 0), 0.5);
        }
    }

    #[test]
    fn shrinking_averages_area() {
        let plane = Plane::from_fn(4, 2, |x, _| if x < 2 { 0.0 } else { 1.0 });
        let half = resize(&plane, 2, 1);
        assert_eq!(half.as_slice(), &[0.0, 1.0]);
        let third = resize(&Plane::from_fn(3, 1, |x, _| x as f32), 2, 1);
        assert!((third.get(0, 0) - 1.0 / 3.0).abs() < 1e-6 && (third.get(1, 0) - 5.0 / 3.0).abs() < 1e-6);
    }

    #[test]
    fn flat_stays_flat_both_ways() {
        let plane = Plane::new(7, 5, 0.4f32);
        for (w, h) in [(3, 2), (20, 11), (7, 1)] {
            assert!(resize(&plane, w, h).as_slice().iter().all(|v| (v - 0.4).abs() < 1e-5));
        }
    }
}
