//! Digital glitches (§9.7): channels shifted apart, scanlines jittered sideways, blocks displaced.
//! Every random choice comes from the coordinate hash of the seed, a row or block, and the frame.
//! `shaders/glitch.wgsl`.

use dither_base::{CancelToken, Cancelled, Image, hash};

use crate::pixel::{Px, Rgba, noise, pass, round};
use crate::uniform::Seed;

crate::uniform! {
    pub struct Glitch as "GlitchParams" {
        /// How far red moves, in pixels; blue moves the opposite way.
        pub shift: [f32; 2],
        /// The most a jittered scanline moves sideways, in pixels.
        pub jitter: f32,
        /// The share of scanlines that jitter, 0 to 1.
        pub jitter_rate: f32,
        /// Rows that jitter together.
        pub jitter_height: u32,
        /// Size of a displaced block in pixels.
        pub block: [u32; 2],
        /// The share of blocks displaced, 0 to 1.
        pub block_rate: f32,
        /// The most a block moves, in pixels.
        pub block_shift: f32,
        pub seed: Seed,
        pub frame: u32,
    }
}

impl Glitch {
    /// Changes nothing.
    pub const IDENTITY: Self = Self {
        shift: [0.0; 2],
        jitter: 0.0,
        jitter_rate: 0.0,
        jitter_height: 1,
        block: [16, 8],
        block_rate: 0.0,
        block_shift: 0.0,
        seed: Seed(0),
        frame: 0,
    };
}

/// Salts for the two kinds of random choice, shared with the shader.
const JITTER: u64 = 1;
const BLOCKS: u64 = 2;

/// A whole number of pixels in `-most..=most` from a noise value in `0..1`.
#[inline]
fn offset(n: f32, most: f32) -> i32 {
    round((n * 2.0 - 1.0) * most) as i32
}

/// Where the glitch reads the pixel at `(x, y)`, before the channel shift.
pub fn source_of(p: &Glitch, x: u32, y: u32) -> [i32; 2] {
    let (mut sx, mut sy) = (x as i32, y as i32);
    let seed = p.seed.0;
    let band = y / p.jitter_height.max(1);
    let jitter_seed = hash::derive(seed, JITTER);
    if p.jitter != 0.0 && noise(jitter_seed, 0, band, p.frame) < p.jitter_rate {
        sx += offset(noise(jitter_seed, 1, band, p.frame), p.jitter);
    }
    let [bw, bh] = p.block.map(|v| v.max(1));
    let (bx, by) = (x / bw, y / bh);
    let block_seed = hash::derive(seed, BLOCKS);
    let n = |k: u32| noise(block_seed, bx.wrapping_mul(4).wrapping_add(k), by, p.frame);
    if p.block_shift != 0.0 && n(0) < p.block_rate {
        sx += offset(n(1), p.block_shift);
        sy += offset(n(2), p.block_shift * 0.25);
    }
    [sx, sy]
}

/// The glitch at one pixel. Channel shifts are whole pixels: a fraction rounds to nearest.
pub fn glitch_at(src: &Rgba, p: &Glitch, x: u32, y: u32) -> Px {
    let [sx, sy] = source_of(p, x, y);
    let (dx, dy) = (round(p.shift[0]) as i32, round(p.shift[1]) as i32);
    let c = src.load(sx, sy);
    let red = src.load(sx - dx, sy - dy)[0];
    let blue = src.load(sx + dx, sy + dy)[2];
    [red, c[1], blue, c[3]]
}

/// The glitches for one frame.
pub fn glitch(image: &Image, p: &Glitch, cancel: &CancelToken) -> Result<Image, Cancelled> {
    let src = Rgba::from_image(image);
    let out = pass(src.width(), src.height(), cancel, |x, y| glitch_at(&src, p, x, y))?;
    Ok(out.into_image(image.layout().has_alpha()))
}

#[cfg(test)]
mod tests {
    use dither_base::{Layout, Plane, Transfer};

    use super::*;

    fn chart() -> Image {
        let planes = (0..3)
            .map(|c| Plane::from_fn(40, 32, |x, y| ((x * 3 + y * 11 + c * 5) % 23) as f32 / 22.0))
            .collect();
        Image::new(Layout::Rgb, Transfer::Linear, planes).unwrap()
    }

    fn run(p: &Glitch) -> Image {
        glitch(&chart(), p, &CancelToken::never()).unwrap()
    }

    #[test]
    fn identity_changes_nothing() {
        assert_eq!(run(&Glitch::IDENTITY), chart());
    }

    #[test]
    fn channel_shift_moves_red_and_blue() {
        let p = Glitch {
            shift: [3.0, 0.0],
            ..Glitch::IDENTITY
        };
        let (out, src) = (run(&p), chart());
        assert_eq!(out.planes()[0].get(10, 4), src.planes()[0].get(7, 4));
        assert_eq!(out.planes()[2].get(10, 4), src.planes()[2].get(13, 4));
        assert_eq!(out.planes()[1], src.planes()[1]);
    }

    #[test]
    fn jitter_and_blocks_are_seeded_and_move_whole_rows() {
        let p = Glitch {
            jitter: 6.0,
            jitter_rate: 0.5,
            block_rate: 0.3,
            block_shift: 8.0,
            seed: Seed(77),
            frame: 2,
            ..Glitch::IDENTITY
        };
        let a = run(&p);
        assert_eq!(a, run(&p));
        assert_ne!(a, chart());
        assert_ne!(a, run(&Glitch { seed: Seed(78), ..p }));
        assert_ne!(a, run(&Glitch { frame: 3, ..p }));
        let rows = Glitch { block_rate: 0.0, ..p };
        // Without blocks, a row moves as one: its offset is the same at every x away from the edges.
        for y in 0..32 {
            let offsets: std::collections::BTreeSet<i32> =
                (8..32).map(|x| source_of(&rows, x, y)[0] - x as i32).collect();
            assert_eq!(offsets.len(), 1, "row {y}");
        }
    }
}
