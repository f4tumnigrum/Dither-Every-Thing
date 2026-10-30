//! Riemersma's dithering along a Hilbert curve ("A Balanced Dithering Technique", C/C++ Users
//! Journal, 1998).
//!
//! The scan follows a Hilbert curve, which stays local in both directions, so there are no
//! horizontal worms or directional texture. Each pixel adds a weighted sum of the errors of the last
//! 16 pixels on the curve; weights grow geometrically to 16 times the oldest one.

use dither_base::{CancelToken, Cancelled, Plane};

use crate::quant::{Quantizer, Sample};

/// Pixels whose errors a pixel remembers.
const QUEUE: usize = 16;

/// Riemersma's weights, oldest first: `round(16^(i / 15))`.
const WEIGHTS: [f32; QUEUE] = [
    1.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 5.0, 6.0, 8.0, 9.0, 11.0, 13.0, 16.0,
];

/// Riemersma dithering.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Riemersma {
    /// Scales the remembered error. Riemersma's original divides the weighted sum by 16.
    pub strength: f32,
}

impl Default for Riemersma {
    fn default() -> Self {
        Self { strength: 1.0 }
    }
}

/// Point `d` of the Hilbert curve that fills a `2^order` square, as `(x, y)`.
#[inline]
pub(crate) fn hilbert(order: u32, mut d: u64) -> (u32, u32) {
    let (mut x, mut y) = (0u32, 0u32);
    for level in 0..order {
        let s = 1u32 << level;
        let rx = ((d >> 1) & 1) as u32;
        let ry = ((d ^ u64::from(rx)) & 1) as u32;
        if ry == 0 {
            if rx == 1 {
                x = s - 1 - x;
                y = s - 1 - y;
            }
            std::mem::swap(&mut x, &mut y);
        }
        x += s * rx;
        y += s * ry;
        d >>= 2;
    }
    (x, y)
}

pub(crate) fn scan<Q: Quantizer>(
    q: &Q,
    width: u32,
    height: u32,
    r: &Riemersma,
    cancel: &CancelToken,
) -> Result<Plane<u8>, Cancelled> {
    let mut out = Plane::new(width, height, 0u8);
    if width == 0 || height == 0 {
        return Ok(out);
    }
    let order = width.max(height).next_power_of_two().trailing_zeros();
    let weights = WEIGHTS.map(|w| w * r.strength / 16.0);
    // A ring of the last errors; `head` is the oldest.
    let mut queue = [Q::S::ZERO; QUEUE];
    let mut head = 0;
    let total = 1u64 << (2 * order);
    for d in 0..total {
        if d % (1 << 16) == 0 {
            cancel.check()?;
        }
        let (x, y) = hilbert(order, d);
        if x >= width || y >= height {
            continue;
        }
        let mut carried = Q::S::ZERO;
        for (k, w) in weights.iter().enumerate() {
            carried = carried.add(queue[(head + k) % QUEUE].scaled(*w));
        }
        let input = q.input(x as usize, y);
        let (index, c) = q.pick(input.add(carried));
        out.set(x, y, index);
        // Riemersma remembers the input's error, not the corrected value's.
        queue[head] = input.sub(c);
        head = (head + 1) % QUEUE;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ToneRamp;
    use crate::quant::Tones;
    use dither_color::{Palette, Space};

    #[test]
    fn the_curve_visits_every_point_once_by_neighbours() {
        for order in 0..6 {
            let n = 1u32 << order;
            let mut seen = vec![false; (n * n) as usize];
            let mut last: Option<(u32, u32)> = None;
            for d in 0..u64::from(n * n) {
                let (x, y) = hilbert(order, d);
                assert!(!std::mem::replace(&mut seen[(y * n + x) as usize], true));
                if let Some((px, py)) = last {
                    assert_eq!(px.abs_diff(x) + py.abs_diff(y), 1, "order {order} at {d}");
                }
                last = Some((x, y));
            }
        }
    }

    #[test]
    fn weights_follow_riemersma() {
        for (i, w) in WEIGHTS.iter().enumerate() {
            let exact = libm::pow(16.0, i as f64 / 15.0);
            assert!((f64::from(*w) - exact).abs() <= 0.5, "{i}");
        }
    }

    #[test]
    fn keeps_tones_roughly() {
        let ramp = ToneRamp::new(&Palette::gray(2), Space::Linear);
        for level in [0.2f32, 0.5, 0.8] {
            let input = Plane::new(100, 70, level);
            let q = Tones {
                input: &input,
                ramp: &ramp,
            };
            let out = scan(&q, 100, 70, &Riemersma::default(), &CancelToken::never()).unwrap();
            let mean = out.as_slice().iter().map(|&i| f32::from(i)).sum::<f32>() / out.len() as f32;
            assert!((mean - level).abs() < 0.02, "{level}: {mean}");
        }
    }
}
