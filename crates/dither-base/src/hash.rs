//! Counter-based hashing for noise.
//!
//! A value depends only on the seed and the coordinates, never on the order pixels are visited in, so
//! tiles, threads and backends all see the same noise.

/// The SplitMix64 finalizer, a bijective mix of 64 bits.
#[inline]
pub const fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A seed for a child of `parent`, such as a node of a document seeded by the project.
#[inline]
pub const fn derive(parent: u64, salt: u64) -> u64 {
    mix64(parent ^ mix64(salt ^ 0x9e37_79b9_7f4a_7c15))
}

/// The hash of pixel `(x, y)` in `frame`.
#[inline]
pub const fn coord(seed: u64, x: u32, y: u32, frame: u32) -> u64 {
    let xy = x as u64 | (y as u64) << 32;
    mix64(mix64(mix64(seed) ^ xy) ^ frame as u64)
}

/// The top 16 bits of a hash.
#[inline]
pub const fn to_u16(hash: u64) -> u16 {
    (hash >> 48) as u16
}

/// A value in `0..1` from the top 24 bits of a hash, exact in `f32`.
#[inline]
pub fn to_unit(hash: u64) -> f32 {
    (hash >> 40) as f32 * (1.0 / (1u32 << 24) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mix_is_splitmix64() {
        // The first output of SplitMix64 seeded with 0.
        assert_eq!(mix64(0x9e37_79b9_7f4a_7c15), 0xe220_a839_7b1d_cdaf);
    }

    #[test]
    fn values_are_stable() {
        // Changing these breaks every saved project that uses seeded noise.
        assert_eq!(coord(0, 0, 0, 0), 0);
        assert_eq!(coord(1, 2, 3, 4), 0xda60_4184_6ae7_79e0);
        assert_eq!(derive(7, 11), 0xce92_7a7e_ba55_b61f);
    }

    #[test]
    fn neighbours_differ_and_mean_is_half() {
        assert_ne!(coord(9, 0, 0, 0), coord(9, 1, 0, 0));
        assert_ne!(coord(9, 0, 0, 0), coord(9, 0, 1, 0));
        assert_ne!(coord(9, 0, 0, 0), coord(9, 0, 0, 1));
        let n = 256u32;
        let sum: f64 = (0..n)
            .flat_map(|y| (0..n).map(move |x| f64::from(to_unit(coord(3, x, y, 0)))))
            .sum();
        let mean = sum / f64::from(n * n);
        assert!((mean - 0.5).abs() < 0.005, "mean {mean}");
    }
}
