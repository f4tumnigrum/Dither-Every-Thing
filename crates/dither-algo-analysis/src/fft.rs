//! A small radix-2 complex FFT, enough to filter tiles in the frequency domain.
//!
//! Twiddles come from `libm` and butterflies run in a fixed order, so results are the same bits
//! on every platform.

/// Precomputed twiddles and bit reversal for one power-of-two length.
pub(crate) struct Fft {
    n: usize,
    /// `exp(-2πik/n)` for `k < n/2`.
    twiddles: Vec<[f64; 2]>,
    reversed: Vec<usize>,
}

impl Fft {
    /// # Panics
    /// Unless `n` is a power of two.
    pub(crate) fn new(n: usize) -> Self {
        assert!(n.is_power_of_two(), "FFT length {n}");
        let twiddles = (0..n / 2)
            .map(|k| {
                let (s, c) = libm::sincos(-2.0 * std::f64::consts::PI * k as f64 / n as f64);
                [c, s]
            })
            .collect();
        let bits = n.trailing_zeros();
        let reversed = (0..n)
            .map(|i| {
                if bits == 0 {
                    0
                } else {
                    i.reverse_bits() >> (usize::BITS - bits)
                }
            })
            .collect();
        Self { n, twiddles, reversed }
    }

    /// Transforms `re` and `im` in place: forward, or inverse (scaled by `1/n`) when `inverse`.
    pub(crate) fn run(&self, re: &mut [f64], im: &mut [f64], inverse: bool) {
        let n = self.n;
        debug_assert!(re.len() == n && im.len() == n);
        for i in 0..n {
            let j = self.reversed[i];
            if i < j {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let sign = if inverse { -1.0 } else { 1.0 };
        let mut size = 2;
        while size <= n {
            let half = size / 2;
            let step = n / size;
            for start in (0..n).step_by(size) {
                for k in 0..half {
                    let [wr, wi] = self.twiddles[k * step];
                    let wi = wi * sign;
                    let (a, b) = (start + k, start + k + half);
                    let tr = re[b] * wr - im[b] * wi;
                    let ti = re[b] * wi + im[b] * wr;
                    re[b] = re[a] - tr;
                    im[b] = im[a] - ti;
                    re[a] += tr;
                    im[a] += ti;
                }
            }
            size *= 2;
        }
        if inverse {
            let scale = 1.0 / n as f64;
            for v in re.iter_mut().chain(im.iter_mut()) {
                *v *= scale;
            }
        }
    }
}

/// A 2D transform of a `width × height` row-major grid, rows then columns.
pub(crate) fn fft2(rows: &Fft, columns: &Fft, re: &mut [f64], im: &mut [f64], inverse: bool) {
    let (w, h) = (rows.n, columns.n);
    for y in 0..h {
        rows.run(&mut re[y * w..][..w], &mut im[y * w..][..w], inverse);
    }
    let (mut cr, mut ci) = (vec![0.0; h], vec![0.0; h]);
    for x in 0..w {
        for y in 0..h {
            cr[y] = re[y * w + x];
            ci[y] = im[y * w + x];
        }
        columns.run(&mut cr, &mut ci, inverse);
        for y in 0..h {
            re[y * w + x] = cr[y];
            im[y * w + x] = ci[y];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_direct_transform_and_inverts() {
        let n = 16;
        let fft = Fft::new(n);
        let input: Vec<f64> = (0..n).map(|i| ((i * 7) % 5) as f64 - 1.5).collect();
        let (mut re, mut im) = (input.clone(), vec![0.0; n]);
        fft.run(&mut re, &mut im, false);
        for k in 0..n {
            let (mut sr, mut si) = (0.0, 0.0);
            for (j, &x) in input.iter().enumerate() {
                let angle = -2.0 * std::f64::consts::PI * (k * j) as f64 / n as f64;
                sr += x * angle.cos();
                si += x * angle.sin();
            }
            assert!((re[k] - sr).abs() < 1e-9 && (im[k] - si).abs() < 1e-9, "{k}");
        }
        fft.run(&mut re, &mut im, true);
        for (a, b) in re.iter().zip(&input) {
            assert!((a - b).abs() < 1e-12);
        }
        let one = Fft::new(1);
        let (mut a, mut b) = (vec![3.0], vec![0.0]);
        one.run(&mut a, &mut b, false);
        assert_eq!(a, [3.0]);
    }
}
