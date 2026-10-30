//! The pieces error-diffusion-like loops share: one or three channels, and how a value becomes a
//! palette index.

use std::sync::atomic::{AtomicU32, Ordering};

use dither_base::Plane;
use dither_color::{Nearest, Space};

use crate::tone::code;
use crate::{Mask, ToneRamp};

/// One channel (tone) or three (color), so loops are written once.
pub(crate) trait Sample: Copy + Send + Sync + PartialEq {
    const ZERO: Self;
    const LANES: usize;
    fn add(self, other: Self) -> Self;
    fn sub(self, other: Self) -> Self;
    fn scaled(self, weight: f32) -> Self;
    fn clamped(self, limit: f32) -> Self;
    /// Reads sample `at` of interleaved storage.
    fn load<R: Ring + ?Sized>(ring: &R, at: usize) -> Self;
    fn add_to<R: Ring + ?Sized>(self, ring: &mut R, at: usize);
    /// The first `LANES` of `v`.
    fn from_lanes(v: [f32; 3]) -> Self;
    /// The lanes, then zeros.
    fn lanes(self) -> [f32; 3];
    /// The Euclidean length.
    fn length(self) -> f32;
}

impl Sample for f32 {
    const ZERO: Self = 0.0;
    const LANES: usize = 1;
    #[inline(always)]
    fn add(self, other: Self) -> Self {
        self + other
    }
    #[inline(always)]
    fn sub(self, other: Self) -> Self {
        self - other
    }
    #[inline(always)]
    fn scaled(self, weight: f32) -> Self {
        self * weight
    }
    #[inline(always)]
    fn clamped(self, limit: f32) -> Self {
        self.clamp(-limit, limit)
    }
    #[inline(always)]
    fn load<R: Ring + ?Sized>(ring: &R, at: usize) -> Self {
        ring.get(at)
    }
    #[inline(always)]
    fn add_to<R: Ring + ?Sized>(self, ring: &mut R, at: usize) {
        ring.add(at, self);
    }
    fn from_lanes(v: [f32; 3]) -> Self {
        v[0]
    }
    fn lanes(self) -> [f32; 3] {
        [self, 0.0, 0.0]
    }
    fn length(self) -> f32 {
        self.abs()
    }
}

impl Sample for [f32; 3] {
    const ZERO: Self = [0.0; 3];
    const LANES: usize = 3;
    #[inline(always)]
    fn add(self, o: Self) -> Self {
        [self[0] + o[0], self[1] + o[1], self[2] + o[2]]
    }
    #[inline(always)]
    fn sub(self, o: Self) -> Self {
        [self[0] - o[0], self[1] - o[1], self[2] - o[2]]
    }
    #[inline(always)]
    fn scaled(self, w: f32) -> Self {
        [self[0] * w, self[1] * w, self[2] * w]
    }
    #[inline(always)]
    fn clamped(self, limit: f32) -> Self {
        [
            self[0].clamp(-limit, limit),
            self[1].clamp(-limit, limit),
            self[2].clamp(-limit, limit),
        ]
    }
    #[inline(always)]
    fn load<R: Ring + ?Sized>(ring: &R, at: usize) -> Self {
        ring.get3(at)
    }
    #[inline(always)]
    fn add_to<R: Ring + ?Sized>(self, ring: &mut R, at: usize) {
        ring.add3(at, self);
    }
    fn from_lanes(v: [f32; 3]) -> Self {
        v
    }
    fn lanes(self) -> [f32; 3] {
        self
    }
    fn length(self) -> f32 {
        (self[0] * self[0] + self[1] * self[1] + self[2] * self[2]).sqrt()
    }
}

/// Rows of pending error, as plain floats for one thread or as atomics shared by several.
pub(crate) trait Ring {
    fn get(&self, at: usize) -> f32;
    fn add(&mut self, at: usize, value: f32);
    /// Samples `3·at .. 3·at + 3`.
    #[inline(always)]
    fn get3(&self, at: usize) -> [f32; 3] {
        [self.get(at * 3), self.get(at * 3 + 1), self.get(at * 3 + 2)]
    }
    #[inline(always)]
    fn add3(&mut self, at: usize, v: [f32; 3]) {
        self.add(at * 3, v[0]);
        self.add(at * 3 + 1, v[1]);
        self.add(at * 3 + 2, v[2]);
    }
    /// Zeroes samples `from..to`.
    fn clear(&mut self, from: usize, to: usize);
}

impl Ring for [f32] {
    #[inline(always)]
    fn get(&self, at: usize) -> f32 {
        self[at]
    }
    #[inline(always)]
    fn add(&mut self, at: usize, value: f32) {
        self[at] += value;
    }
    #[inline(always)]
    fn get3(&self, at: usize) -> [f32; 3] {
        let s = &self[at * 3..at * 3 + 3];
        [s[0], s[1], s[2]]
    }
    #[inline(always)]
    fn add3(&mut self, at: usize, v: [f32; 3]) {
        let s = &mut self[at * 3..at * 3 + 3];
        s[0] += v[0];
        s[1] += v[1];
        s[2] += v[2];
    }
    fn clear(&mut self, from: usize, to: usize) {
        self[from..to].fill(0.0);
    }
}

/// Pending error shared between threads: `f32` bits in atomics. Callers order every access to a
/// cell some other way (a progress counter, the end of a parallel loop) and never touch one cell
/// from two threads at once, so relaxed loads and stores suffice and compile to plain ones.
pub(crate) struct Atomic<'a>(pub &'a [AtomicU32]);

impl Ring for Atomic<'_> {
    #[inline(always)]
    fn get(&self, at: usize) -> f32 {
        f32::from_bits(self.0[at].load(Ordering::Relaxed))
    }
    #[inline(always)]
    fn add(&mut self, at: usize, value: f32) {
        let cell = &self.0[at];
        cell.store(
            (f32::from_bits(cell.load(Ordering::Relaxed)) + value).to_bits(),
            Ordering::Relaxed,
        );
    }
    fn clear(&mut self, from: usize, to: usize) {
        for cell in &self.0[from..to] {
            cell.store(0, Ordering::Relaxed);
        }
    }
}

/// Zeroed atomic storage for `len` samples.
pub(crate) fn atomics(len: usize) -> Vec<AtomicU32> {
    (0..len).map(|_| AtomicU32::new(0)).collect()
}

/// How a loop reads its input and turns a value into a palette index.
pub(crate) trait Quantizer: Sync {
    type S: Sample;
    /// Sample `x` of row `y`.
    fn input(&self, x: usize, y: u32) -> Self::S;
    /// The palette index for `value` and that palette color's value.
    fn pick(&self, value: Self::S) -> (u8, Self::S);
    /// A rough step between neighbouring palette values, for scaling threshold offsets.
    fn step(&self) -> f32;
    /// Turns a scalar threshold offset (in units of [`Quantizer::step`]) into a sample: along the
    /// gray axis for colors.
    fn offset(&self, amount: f32) -> Self::S;
    /// The value halfway between the palette values around `input`, for edge enhancement.
    fn centre(&self, input: Self::S) -> Self::S;
    /// Where `input` lies between the palette values around it, `0..=255`, for methods whose
    /// weights depend on the tone. Both ends of an interval read 0: the tables are symmetric.
    fn level(&self, input: Self::S) -> u8;
}

/// Tones against a ramp.
pub(crate) struct Tones<'a> {
    pub input: &'a Plane<f32>,
    pub ramp: &'a ToneRamp,
}

impl Quantizer for Tones<'_> {
    type S = f32;
    #[inline(always)]
    fn input(&self, x: usize, y: u32) -> f32 {
        self.input.row(y)[x]
    }
    #[inline(always)]
    fn pick(&self, value: f32) -> (u8, f32) {
        let level = self.ramp.nearest(value);
        (self.ramp.palette_index(level), self.ramp.tone(level))
    }
    fn step(&self) -> f32 {
        ramp_step(self.ramp)
    }
    fn offset(&self, amount: f32) -> f32 {
        amount
    }
    fn centre(&self, input: f32) -> f32 {
        let last = self.ramp.len() - 1;
        if last == 0 {
            return self.ramp.tone(0);
        }
        let level = self.ramp.locate(code(input)).0.min(last - 1);
        (self.ramp.tone(level) + self.ramp.tone(level + 1)) * 0.5
    }
    #[inline(always)]
    fn level(&self, input: f32) -> u8 {
        (self.ramp.locate(code(input)).1 >> 8) as u8
    }
}

/// The mean step of a ramp, or 1 for a single level.
pub(crate) fn ramp_step(ramp: &ToneRamp) -> f32 {
    let last = ramp.len() - 1;
    if last == 0 {
        1.0
    } else {
        (ramp.tone(last) - ramp.tone(0)) / last as f32
    }
}

/// Two levels, quantized by one comparison and selects: the common 1-bit case, with no table
/// lookup between a pixel's value and its error.
pub(crate) struct Tones2<'a> {
    pub input: &'a Plane<f32>,
    pub mid: f32,
    pub tones: [f32; 2],
    pub indices: [u8; 2],
    ramp: &'a ToneRamp,
}

impl<'a> Tones2<'a> {
    pub fn new(input: &'a Plane<f32>, ramp: &'a ToneRamp) -> Self {
        Self {
            input,
            mid: (ramp.tone(0) + ramp.tone(1)) * 0.5,
            tones: [ramp.tone(0), ramp.tone(1)],
            indices: [ramp.palette_index(0), ramp.palette_index(1)],
            ramp,
        }
    }
}

impl Quantizer for Tones2<'_> {
    type S = f32;
    #[inline(always)]
    fn input(&self, x: usize, y: u32) -> f32 {
        self.input.row(y)[x]
    }
    #[inline(always)]
    fn pick(&self, value: f32) -> (u8, f32) {
        let up = value >= self.mid;
        let tone = if up { self.tones[1] } else { self.tones[0] };
        (if up { self.indices[1] } else { self.indices[0] }, tone)
    }
    fn step(&self) -> f32 {
        self.tones[1] - self.tones[0]
    }
    fn offset(&self, amount: f32) -> f32 {
        amount
    }
    fn centre(&self, _input: f32) -> f32 {
        self.mid
    }
    #[inline(always)]
    fn level(&self, input: f32) -> u8 {
        (self.ramp.locate(code(input)).1 >> 8) as u8
    }
}

/// Three planes of coordinates against a palette.
pub(crate) struct Colors<'a> {
    pub input: [&'a Plane<f32>; 3],
    pub nearest: &'a Nearest,
    /// How far offsets move the second and third coordinates: 0 in OKLab, where only lightness
    /// moves, 1 in RGB spaces, along the gray axis.
    pub chroma: f32,
    pub spacing: f32,
    pub centroid: [f32; 3],
}

impl<'a> Colors<'a> {
    pub fn new(input: [&'a Plane<f32>; 3], nearest: &'a Nearest) -> Self {
        let coords = nearest.coords();
        let n = coords.len() as f32;
        let mut centroid = [0.0; 3];
        for c in coords {
            for k in 0..3 {
                centroid[k] += c[k] / n;
            }
        }
        Self {
            input,
            nearest,
            chroma: if nearest.space() == Space::Oklab { 0.0 } else { 1.0 },
            spacing: nearest.mean_spacing(),
            centroid,
        }
    }
}

impl Quantizer for Colors<'_> {
    type S = [f32; 3];
    #[inline(always)]
    fn input(&self, x: usize, y: u32) -> [f32; 3] {
        // Spelled out: `array::map` can stay a call, and this runs once a pixel.
        let [a, b, c] = self.input;
        [a.row(y)[x], b.row(y)[x], c.row(y)[x]]
    }
    #[inline(always)]
    fn pick(&self, value: [f32; 3]) -> (u8, [f32; 3]) {
        let index = self.nearest.find(value);
        (index as u8, self.nearest.coords()[index])
    }
    fn step(&self) -> f32 {
        self.spacing
    }
    fn offset(&self, amount: f32) -> [f32; 3] {
        [amount, amount * self.chroma, amount * self.chroma]
    }
    fn centre(&self, _input: [f32; 3]) -> [f32; 3] {
        self.centroid
    }
    /// From a lightness: OKLab's first coordinate, or the mean of the RGB channels.
    #[inline(always)]
    fn level(&self, c: [f32; 3]) -> u8 {
        let light = if self.chroma == 0.0 {
            c[0]
        } else {
            (c[0] + c[1] + c[2]) * (1.0 / 3.0)
        };
        (light.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    }
}

/// What moves a pixel's decision away from its value. The error is still measured from the value,
/// so only which color wins changes, and the average tone is kept.
pub(crate) trait Shift: Sync {
    fn shift<Q: Quantizer>(&self, q: &Q, x: usize, y: u32) -> Q::S;
}

/// Threshold modulation by a map (Bayer, blue or white noise): the hybrid of ordered dithering and
/// error diffusion that breaks up worms. `amount` is in palette steps.
pub(crate) struct MapShift<'a> {
    pub map: &'a Mask,
    pub amount: f32,
}

impl Shift for MapShift<'_> {
    #[inline(always)]
    fn shift<Q: Quantizer>(&self, q: &Q, x: usize, y: u32) -> Q::S {
        let t = f32::from(self.map.at(x as u32, y)) / 65536.0 - 0.5;
        q.offset(t * self.amount * q.step())
    }
}

/// Edge enhancement by an input-dependent threshold (Eschbach & Knox, 1991): the threshold falls
/// where the input is light and rises where it is dark, which amounts to deciding on the input
/// amplified by `1 + amount` around the middle of its palette interval.
pub(crate) struct EdgeShift {
    pub amount: f32,
}

impl Shift for EdgeShift {
    #[inline(always)]
    fn shift<Q: Quantizer>(&self, q: &Q, x: usize, y: u32) -> Q::S {
        let input = q.input(x, y);
        input.sub(q.centre(input)).scaled(self.amount)
    }
}
