//! Getting a plate ready for press: dot range limits, dot gain compensation, registration and crop
//! marks, film positives.

use dither_base::Plane;

use crate::Curve;

/// How [`DotRange`] treats coverages outside the printable range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RangeMode {
    /// Snap to the nearest printable value: below the minimum dot to paper or the minimum, above
    /// the maximum to the maximum or solid.
    #[default]
    Clip,
    /// Squeeze every tint linearly into the range; paper stays paper and solids stay solid.
    Compress,
}

impl RangeMode {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Clip => "clip",
            Self::Compress => "compress",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Clip, Self::Compress].into_iter().find(|m| m.name() == name)
    }
}

/// The smallest and largest dots a press holds, as coverages: 5% and 95% are common. Smaller dots
/// fall off the plate or screen mesh; larger gaps fill in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DotRange {
    pub min: f32,
    pub max: f32,
    pub mode: RangeMode,
}

impl Default for DotRange {
    fn default() -> Self {
        Self {
            min: 0.05,
            max: 0.95,
            mode: RangeMode::Clip,
        }
    }
}

/// Coverages within half an 8-bit step of paper or solid count as paper or solid.
const EDGE: f32 = 0.5 / 255.0;

impl DotRange {
    /// The printable coverage for `c`: 0, 1, or a value in `min..=max`.
    pub fn apply(&self, c: f32) -> f32 {
        let (min, max) = (self.min.clamp(0.0, 1.0), self.max.clamp(0.0, 1.0));
        let (min, max) = (min.min(max), max.max(min));
        if c.is_nan() || c <= EDGE {
            return 0.0;
        }
        if c >= 1.0 - EDGE {
            return 1.0;
        }
        match self.mode {
            RangeMode::Clip => {
                if c < min {
                    if c < min * 0.5 { 0.0 } else { min }
                } else if c > max {
                    if c > (1.0 + max) * 0.5 { 1.0 } else { max }
                } else {
                    c
                }
            }
            RangeMode::Compress => min + (c - EDGE) / (1.0 - 2.0 * EDGE) * (max - min),
        }
    }

    pub fn apply_plane(&self, plane: &Plane<f32>) -> Plane<f32> {
        plane.map(|c| self.apply(c))
    }
}

/// How dots grow on press: the printed (effective) coverage of a nominal coverage, and its inverse
/// to compensate for it before screening.
#[derive(Debug, Clone, PartialEq)]
pub enum DotGain {
    None,
    /// The Yule–Nielsen modified Murray–Davies model (Murray, 1936; Yule & Nielsen, 1951): the
    /// reflectance of nominal coverage `a` is `(a·Rₛ^(1/n) + 1 − a)ⁿ` relative to paper, where `Rₛ`
    /// is the solid's reflectance, and the printed coverage is what plain Murray–Davies reads from
    /// it. `n = 1` is no gain; larger `n` is more.
    YuleNielsen {
        n: f64,
        solid: f64,
    },
    /// A measured curve from nominal to printed coverage.
    Curve(Curve),
}

impl DotGain {
    /// The Yule–Nielsen model whose gain at 50% is `gain` (0.15 prints 50% as 65%), for a solid of
    /// optical `density` (1.4 is typical). Gains past what the model reaches at `n = 64` stop there.
    pub fn from_gain(gain: f32, density: f32) -> Self {
        let solid = libm::pow(10.0, -f64::from(density.clamp(0.1, 4.0)));
        let target = 0.5 + f64::from(gain.clamp(0.0, 0.49));
        let printed = |n: f64| yule_nielsen(0.5, n, solid);
        if printed(1.0) >= target {
            return Self::YuleNielsen { n: 1.0, solid };
        }
        let (mut lo, mut hi) = (1.0f64, 64.0f64);
        if printed(hi) <= target {
            return Self::YuleNielsen { n: hi, solid };
        }
        for _ in 0..60 {
            let mid = (lo + hi) * 0.5;
            if printed(mid) < target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        Self::YuleNielsen { n: hi, solid }
    }

    /// The coverage that prints for nominal coverage `a`.
    pub fn printed(&self, a: f32) -> f32 {
        let a = f64::from(if a.is_nan() { 0.0 } else { a.clamp(0.0, 1.0) });
        let out = match self {
            Self::None => a,
            Self::YuleNielsen { n, solid } => yule_nielsen(a, *n, *solid),
            Self::Curve(curve) => curve.eval(a),
        };
        out.clamp(0.0, 1.0) as f32
    }

    /// The nominal coverage that prints as `target`: what to screen so the press gives `target`.
    pub fn compensate(&self, target: f32) -> f32 {
        let target = f64::from(if target.is_nan() { 0.0 } else { target.clamp(0.0, 1.0) });
        let out = match self {
            Self::None => target,
            Self::YuleNielsen { n, solid } => {
                // Murray–Davies reflectance of the target, then the Yule–Nielsen inverse in closed form.
                let r = 1.0 - target * (1.0 - solid);
                let (rn, sn) = (libm::pow(r, 1.0 / n), libm::pow(*solid, 1.0 / n));
                (1.0 - rn) / (1.0 - sn)
            }
            Self::Curve(curve) => curve.inverse(target),
        };
        out.clamp(0.0, 1.0) as f32
    }

    pub fn printed_plane(&self, plane: &Plane<f32>) -> Plane<f32> {
        plane.map(|a| self.printed(a))
    }

    pub fn compensate_plane(&self, plane: &Plane<f32>) -> Plane<f32> {
        plane.map(|a| self.compensate(a))
    }
}

/// Printed (Murray–Davies) coverage of nominal coverage `a` under Yule–Nielsen factor `n`.
fn yule_nielsen(a: f64, n: f64, solid: f64) -> f64 {
    let r = libm::pow(a * libm::pow(solid, 1.0 / n) + (1.0 - a), n);
    (1.0 - r) / (1.0 - solid)
}

/// Marks around a plate, drawn in ink on every plate so they line up on press.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Marks {
    /// The border added on each side, in pixels. Marks need at least 8.
    pub margin: u32,
    /// Targets (a circle and a cross) centred on each side.
    pub registration: bool,
    /// Lines at the corners on the trim edges.
    pub crop: bool,
    /// Line width in pixels.
    pub line: u32,
}

impl Default for Marks {
    fn default() -> Self {
        Self {
            margin: 48,
            registration: true,
            crop: true,
            line: 1,
        }
    }
}

/// The plate (1 = ink) in a `margin`-wide border, with marks drawn in ink.
pub fn with_marks(plate: &Plane<u8>, marks: &Marks) -> Plane<u8> {
    let m = marks.margin;
    let (w, h) = (plate.width(), plate.height());
    let mut out = Plane::new(w + 2 * m, h + 2 * m, 0u8);
    for y in 0..h {
        out.row_mut(y + m)[m as usize..(m + w) as usize].copy_from_slice(plate.row(y));
    }
    if m < 8 {
        return out;
    }
    let line = i64::from(marks.line.clamp(1, m / 4));
    let (cw, ch) = (i64::from(out.width()), i64::from(out.height()));
    let mut fill = |x0: i64, y0: i64, x1: i64, y1: i64| {
        for y in y0.max(0)..y1.min(ch) {
            for x in x0.max(0)..x1.min(cw) {
                out.set(x as u32, y as u32, 1);
            }
        }
    };
    let (m, w, h) = (i64::from(m), i64::from(w), i64::from(h));
    let half = line / 2;
    if marks.crop {
        let gap = (m / 6).max(2);
        let length = m / 2;
        for (cx, cy, sx, sy) in [
            (m, m, -1, -1),
            (m + w, m, 1, -1),
            (m, m + h, -1, 1),
            (m + w, m + h, 1, 1),
        ] {
            // A horizontal line on the trim edge y = cy, reaching outwards from the corner.
            let (x0, x1) = if sx < 0 {
                (cx - gap - length, cx - gap)
            } else {
                (cx + gap, cx + gap + length)
            };
            fill(x0, cy - half, x1, cy - half + line);
            let (y0, y1) = if sy < 0 {
                (cy - gap - length, cy - gap)
            } else {
                (cy + gap, cy + gap + length)
            };
            fill(cx - half, y0, cx - half + line, y1);
        }
    }
    if marks.registration {
        let radius = (m as f64 * 0.22).max(3.0);
        let reach = (m as f64 * 0.38) as i64;
        let centres = [
            (m + w / 2, m / 2),
            (m + w / 2, m + h + m / 2),
            (m / 2, m + h / 2),
            (m + w + m / 2, m + h / 2),
        ];
        for (cx, cy) in centres {
            fill(cx - reach, cy - half, cx + reach + 1, cy - half + line);
            fill(cx - half, cy - reach, cx - half + line, cy + reach + 1);
            let r = radius.ceil() as i64 + line;
            for y in cy - r..=cy + r {
                for x in cx - r..=cx + r {
                    let d = libm::sqrt(((x - cx) * (x - cx) + (y - cy) * (y - cy)) as f64);
                    if (d - radius).abs() <= line as f64 * 0.5 + 0.25 {
                        fill(x, y, x + 1, y + 1);
                    }
                }
            }
        }
    }
    out
}

/// A plate ready for film: `invert` swaps ink and clear, `mirror` flips it left to right for
/// exposing emulsion side down.
pub fn film(plate: &Plane<u8>, invert: bool, mirror: bool) -> Plane<u8> {
    let w = plate.width();
    Plane::from_fn(w, plate.height(), |x, y| {
        let v = plate.get(if mirror { w - 1 - x } else { x }, y) != 0;
        u8::from(v != invert)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[expect(clippy::float_cmp, reason = "paper and solid come out as exactly 0 and 1")]
    fn clip_keeps_dots_in_range() {
        let range = DotRange::default();
        for i in 0..=1000 {
            let c = range.apply(i as f32 / 1000.0);
            assert!(c == 0.0 || c == 1.0 || (0.05..=0.95).contains(&c), "{i}: {c}");
        }
        assert_eq!(range.apply(0.02), 0.0);
        assert_eq!(range.apply(0.03), 0.05);
        assert_eq!(range.apply(0.97), 0.95);
        assert_eq!(range.apply(0.98), 1.0);
    }

    #[test]
    fn compress_maps_tints_into_range() {
        let range = DotRange {
            mode: RangeMode::Compress,
            ..DotRange::default()
        };
        assert_eq!(range.apply(0.0), 0.0);
        assert_eq!(range.apply(1.0), 1.0);
        assert!((range.apply(0.5) - 0.5).abs() < 1e-3);
        assert!(range.apply(0.01) >= 0.05);
    }

    #[test]
    fn yule_nielsen_hits_its_gain_and_inverts() {
        let gain = DotGain::from_gain(0.15, 1.4);
        assert!((gain.printed(0.5) - 0.65).abs() < 1e-4, "{}", gain.printed(0.5));
        assert_eq!(gain.printed(0.0), 0.0);
        assert!((gain.printed(1.0) - 1.0).abs() < 1e-6);
        for i in 0..=20 {
            let target = i as f32 / 20.0;
            assert!((gain.printed(gain.compensate(target)) - target).abs() < 1e-4);
        }
        assert!(matches!(DotGain::from_gain(0.0, 1.4), DotGain::YuleNielsen { n, .. } if (n - 1.0).abs() < 1e-12));
    }

    #[test]
    fn marks_frame_the_plate() {
        let plate = Plane::new(40, 30, 0u8);
        let marked = with_marks(&plate, &Marks::default());
        assert_eq!((marked.width(), marked.height()), (136, 126));
        // The trim area stays as it was; the margin holds ink.
        assert!((48..78).all(|y| (48..88).all(|x| marked.get(x, y) == 0)));
        assert!(marked.as_slice().contains(&1));
        // Registration targets centre on each side.
        assert_eq!(marked.get(48 + 20, 24), 1);
        assert_eq!(marked.get(24, 48 + 15), 1);
    }

    #[test]
    fn film_inverts_and_mirrors() {
        let plate = Plane::from_fn(3, 1, |x, _| u8::from(x == 0));
        assert_eq!(film(&plate, false, true).as_slice(), &[0, 0, 1]);
        assert_eq!(film(&plate, true, false).as_slice(), &[0, 1, 1]);
    }
}
