//! A counter-based stream for algorithms that consume random numbers one after another (dart
//! throwing, initial placements). Each draw is `hash::derive(seed, n)` for the n-th draw, so the
//! sequence depends only on the seed and how many draws came before.

use dither_base::hash;

#[derive(Debug, Clone)]
pub(crate) struct Stream {
    seed: u64,
    counter: u64,
}

impl Stream {
    pub(crate) fn new(seed: u64) -> Self {
        Self { seed, counter: 0 }
    }

    pub(crate) fn next_u64(&mut self) -> u64 {
        self.counter += 1;
        hash::derive(self.seed, self.counter)
    }

    /// `0..1` with 24 bits, exact in `f32`.
    pub(crate) fn unit(&mut self) -> f32 {
        hash::to_unit(self.next_u64())
    }

    /// `0..1` with 53 bits.
    pub(crate) fn unit_f64(&mut self) -> f64 {
        unit_f64(self.next_u64())
    }

    /// `0..n`, for `n > 0`.
    pub(crate) fn below(&mut self, n: usize) -> usize {
        ((u128::from(self.next_u64()) * n as u128) >> 64) as usize
    }
}

/// `0..1` with 53 bits from a hash.
pub(crate) fn unit_f64(hash: u64) -> f64 {
    (hash >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_repeat_for_a_seed_and_stay_in_range() {
        let mut a = Stream::new(5);
        let mut b = Stream::new(5);
        for _ in 0..1000 {
            let (x, y) = (a.unit_f64(), b.unit_f64());
            assert!((0.0..1.0).contains(&x));
            assert_eq!(x.to_bits(), y.to_bits());
            assert!(a.below(7) < 7);
            b.below(7);
        }
        assert_ne!(Stream::new(6).next_u64(), Stream::new(5).next_u64());
    }
}
