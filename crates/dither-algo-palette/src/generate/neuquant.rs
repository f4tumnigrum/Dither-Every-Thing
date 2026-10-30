//! NeuQuant (Anthony Dekker, "Kohonen neural networks for optimal colour quantization", Network:
//! Computation in Neural Systems 5, 1994).
//!
//! A ring of neurons starts on the gray diagonal and learns from pixels taken a prime stride apart,
//! so the sample covers the whole image in a fixed order. Each pixel pulls its winning neuron and,
//! less, the neurons near it in the ring; a frequency bias keeps every neuron in use. The learning
//! rate and neighbourhood shrink over 100 cycles. The integer arithmetic and constants are Dekker's.

use dither_base::CancelToken;
use dither_color::Rgb8;

use crate::Error;

const CYCLES: usize = 100;
/// Neuron values carry 4 fractional bits.
const NET_BIAS_SHIFT: u32 = 4;
const INT_BIAS_SHIFT: u32 = 16;
const INT_BIAS: i64 = 1 << INT_BIAS_SHIFT;
const GAMMA_SHIFT: u32 = 10;
const BETA_SHIFT: u32 = 10;
const BETA: i64 = INT_BIAS >> BETA_SHIFT;
const BETA_GAMMA: i64 = INT_BIAS << (GAMMA_SHIFT - BETA_SHIFT);
const RADIUS_BIAS_SHIFT: u32 = 6;
const RADIUS_BIAS: i64 = 1 << RADIUS_BIAS_SHIFT;
const RADIUS_DECREASE: i64 = 30;
const ALPHA_BIAS_SHIFT: u32 = 10;
const INIT_ALPHA: i64 = 1 << ALPHA_BIAS_SHIFT;
const RAD_BIAS_SHIFT: u32 = 8;
const RAD_BIAS: i64 = 1 << RAD_BIAS_SHIFT;
const ALPHA_RAD_BIAS: i64 = 1 << (ALPHA_BIAS_SHIFT + RAD_BIAS_SHIFT);
/// Strides through the pixels; the first that does not divide the pixel count is used.
const PRIMES: [usize; 4] = [499, 491, 487, 503];

struct Net {
    neurons: Vec<[i64; 3]>,
    bias: Vec<i64>,
    freq: Vec<i64>,
    radpower: Vec<i64>,
}

impl Net {
    fn new(size: usize) -> Self {
        let neurons = (0..size)
            .map(|i| {
                let v = ((i as i64) << (NET_BIAS_SHIFT + 8)) / size as i64;
                [v; 3]
            })
            .collect();
        Self {
            neurons,
            bias: vec![0; size],
            freq: vec![INT_BIAS / size as i64; size],
            radpower: vec![0; (size >> 3).max(1)],
        }
    }

    fn set_radpower(&mut self, alpha: i64, rad: usize) {
        let r2 = (rad * rad) as i64;
        for (i, power) in self.radpower.iter_mut().enumerate().take(rad) {
            *power = alpha * (((r2 - (i * i) as i64) * RAD_BIAS) / r2);
        }
    }

    /// The winner by biased distance, updating the frequencies and biases.
    fn contest(&mut self, p: [i64; 3]) -> usize {
        let (mut best, mut best_biased) = ((i64::MAX, 0), (i64::MAX, 0));
        for i in 0..self.neurons.len() {
            let n = self.neurons[i];
            let distance = (n[0] - p[0]).abs() + (n[1] - p[1]).abs() + (n[2] - p[2]).abs();
            if distance < best.0 {
                best = (distance, i);
            }
            let biased = distance - (self.bias[i] >> (INT_BIAS_SHIFT - NET_BIAS_SHIFT));
            if biased < best_biased.0 {
                best_biased = (biased, i);
            }
            let beta_freq = self.freq[i] >> BETA_SHIFT;
            self.freq[i] -= beta_freq;
            self.bias[i] += beta_freq << GAMMA_SHIFT;
        }
        self.freq[best.1] += BETA;
        self.bias[best.1] -= BETA_GAMMA;
        best_biased.1
    }

    fn alter_single(&mut self, alpha: i64, i: usize, p: [i64; 3]) {
        let n = &mut self.neurons[i];
        for k in 0..3 {
            n[k] -= (alpha * (n[k] - p[k])) / INIT_ALPHA;
        }
    }

    fn alter_neighbours(&mut self, rad: usize, i: usize, p: [i64; 3]) {
        let size = self.neurons.len() as i64;
        let lo = (i as i64 - rad as i64).max(-1);
        let hi = (i as i64 + rad as i64).min(size);
        let pull = |n: &mut [i64; 3], a: i64| {
            for c in 0..3 {
                n[c] -= (a * (n[c] - p[c])) / ALPHA_RAD_BIAS;
            }
        };
        let (mut j, mut k, mut m) = (i as i64 + 1, i as i64 - 1, 1usize);
        while j < hi || k > lo {
            let a = self.radpower[m];
            m += 1;
            if j < hi {
                pull(&mut self.neurons[j as usize], a);
                j += 1;
            }
            if k > lo {
                pull(&mut self.neurons[k as usize], a);
                k -= 1;
            }
        }
    }
}

/// `count` colors learned from `pixels`, one in `sample_factor` of them (1 to 30).
pub(super) fn neuquant(
    pixels: &[Rgb8],
    count: usize,
    sample_factor: u32,
    cancel: &CancelToken,
) -> Result<Vec<Rgb8>, Error> {
    let mut net = Net::new(count);
    let len = pixels.len();
    // Small images are learned from every pixel, as in Dekker's code.
    let factor = if len < PRIMES[3] {
        1
    } else {
        sample_factor.clamp(1, 30) as usize
    };
    let alpha_decrease = 30 + (factor as i64 - 1) / 3;
    let samples = (len / factor).max(1);
    let delta = (samples / CYCLES).max(1);
    let mut alpha = INIT_ALPHA;
    let mut radius = (count as i64 >> 3) * RADIUS_BIAS;
    let ring = |radius: i64| match (radius >> RADIUS_BIAS_SHIFT) as usize {
        r if r <= 1 => 0,
        r => r,
    };
    let mut rad = ring(radius);
    net.set_radpower(alpha, rad);
    let step = PRIMES
        .iter()
        .copied()
        .find(|&p| !len.is_multiple_of(p))
        .unwrap_or(PRIMES[3]);
    let mut at = 0usize;
    for i in 1..=samples {
        if i % 4096 == 0 {
            cancel.check()?;
        }
        let c = pixels[at];
        let p = [c.r, c.g, c.b].map(|v| i64::from(v) << NET_BIAS_SHIFT);
        let winner = net.contest(p);
        net.alter_single(alpha, winner, p);
        if rad > 0 {
            net.alter_neighbours(rad, winner, p);
        }
        at = (at + step) % len;
        if i % delta == 0 {
            alpha -= alpha / alpha_decrease;
            radius -= radius / RADIUS_DECREASE;
            rad = ring(radius);
            net.set_radpower(alpha, rad);
        }
    }
    Ok(net
        .neurons
        .iter()
        .map(|n| {
            let channel = |v: i64| ((v + (1 << (NET_BIAS_SHIFT - 1))) >> NET_BIAS_SHIFT).clamp(0, 255) as u8;
            Rgb8::new(channel(n[0]), channel(n[1]), channel(n[2]))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learns_the_colors_of_a_two_tone_image() {
        let px: Vec<Rgb8> = (0..5000u32)
            .map(|i| {
                if i % 7 < 3 {
                    Rgb8::new(250, 10, 10)
                } else {
                    Rgb8::new(10, 10, 250)
                }
            })
            .collect();
        let mut colors = neuquant(&px, 2, 1, &CancelToken::never()).unwrap();
        colors.sort();
        assert_eq!(colors, [Rgb8::new(10, 10, 250), Rgb8::new(250, 10, 10)]);
        assert_eq!(neuquant(&px, 64, 10, &CancelToken::never()).unwrap().len(), 64);
    }
}
