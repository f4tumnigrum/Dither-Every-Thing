//! Area resampling, which both cell sampling and glyph descriptors use.

use dither_base::Plane;

/// Source samples and weights for each output sample along one axis.
struct Axis {
    start: Vec<usize>,
    weights: Vec<Vec<f32>>,
}

/// Each output sample averages the stretch of source it covers, weighted by overlap. Exact for
/// shrinking and growing alike: a sample inside one source pixel takes that pixel's value.
fn axis(from: usize, to: usize) -> Axis {
    let scale = from as f64 / to as f64;
    let mut start = Vec::with_capacity(to);
    let mut weights = Vec::with_capacity(to);
    for i in 0..to {
        let (lo, hi) = (i as f64 * scale, (i + 1) as f64 * scale);
        let first = (lo.floor() as usize).min(from - 1);
        let last = (hi.ceil() as usize).clamp(first + 1, from);
        let w: Vec<f32> = (first..last)
            .map(|j| ((hi.min((j + 1) as f64) - lo.max(j as f64)).max(0.0) / scale) as f32)
            .collect();
        start.push(first);
        weights.push(w);
    }
    Axis { start, weights }
}

/// `input` area-resampled to `width × height`.
pub fn resample(input: &Plane<f32>, width: u32, height: u32) -> Plane<f32> {
    resample_slice(input.as_slice(), input.width(), input.height(), width, height)
}

/// Area resampling of row-major `data` of `w × h` to `width × height`.
///
/// # Panics
/// If a size is 0 or `data` does not hold `w × h` values.
pub fn resample_slice(data: &[f32], w: u32, h: u32, width: u32, height: u32) -> Plane<f32> {
    assert!(w > 0 && h > 0 && width > 0 && height > 0, "empty resample");
    assert_eq!(data.len(), w as usize * h as usize, "data size");
    if (w, h) == (width, height) {
        return Plane::from_vec(w, h, data.to_vec()).expect("same size");
    }
    let (sw, dw, dh) = (w as usize, width as usize, height as usize);
    let ax = axis(sw, dw);
    let ay = axis(h as usize, dh);
    // Horizontal pass into `h × width`, then vertical.
    let mut mid = vec![0.0f32; h as usize * dw];
    for (y, row) in data.chunks_exact(sw).enumerate() {
        let out = &mut mid[y * dw..(y + 1) * dw];
        for (x, o) in out.iter_mut().enumerate() {
            let s = ax.start[x];
            *o = ax.weights[x].iter().zip(&row[s..]).map(|(w, v)| w * v).sum();
        }
    }
    let mut out = vec![0.0f32; dw * dh];
    for (y, row) in out.chunks_exact_mut(dw).enumerate() {
        let s = ay.start[y];
        for (k, &wgt) in ay.weights[y].iter().enumerate() {
            let src = &mid[(s + k) * dw..(s + k + 1) * dw];
            for (o, v) in row.iter_mut().zip(src) {
                *o += wgt * v;
            }
        }
    }
    Plane::from_vec(width, height, out).expect("sized")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_mean_and_splits_fractions() {
        let plane = Plane::from_fn(3, 1, |x, _| x as f32);
        let out = resample(&plane, 2, 1);
        // [0, 1.5) → 0·⅔ + 1·⅓; [1.5, 3) → 1·⅓ + 2·⅔.
        assert!((out.get(0, 0) - 1.0 / 3.0).abs() < 1e-6);
        assert!((out.get(1, 0) - 5.0 / 3.0).abs() < 1e-6);
        let up = resample(&plane, 6, 2);
        assert_eq!(up.row(1), &[0.0, 0.0, 1.0, 1.0, 2.0, 2.0]);
    }
}
