use std::cmp::Ordering;
use std::fmt;
use std::ops::{Add, Sub};

use serde::{Deserialize, Serialize};

/// An exact rational number of seconds or frames per second, such as 30000/1001 for 29.97 fps,
/// so frame numbers and times convert back and forth without drifting.
///
/// Always reduced, with a positive denominator. Serialized as `[numerator, denominator]`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "[i64; 2]", try_from = "[i64; 2]")]
pub struct Rational {
    num: i64,
    den: i64,
}

const fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.abs()
}

impl Rational {
    pub const ZERO: Self = Self { num: 0, den: 1 };
    pub const ONE: Self = Self { num: 1, den: 1 };

    /// `num / den`, or `None` if `den` is 0 or the reduced value does not fit.
    pub fn new(num: i64, den: i64) -> Option<Self> {
        Self::reduce(i128::from(num), i128::from(den))
    }

    fn reduce(num: i128, den: i128) -> Option<Self> {
        if den == 0 {
            return None;
        }
        let g = gcd(num, den).max(1);
        let sign = if den < 0 { -1 } else { 1 };
        Some(Self {
            num: i64::try_from(sign * num / g).ok()?,
            den: i64::try_from(sign * den / g).ok()?,
        })
    }

    pub const fn from_int(n: i64) -> Self {
        Self { num: n, den: 1 }
    }

    pub const fn num(self) -> i64 {
        self.num
    }

    pub const fn den(self) -> i64 {
        self.den
    }

    pub fn to_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    /// The frame showing at this time for a frame rate of `fps`: `floor(self × fps)`.
    pub fn frame(self, fps: Self) -> i64 {
        let num = i128::from(self.num) * i128::from(fps.num);
        let den = i128::from(self.den) * i128::from(fps.den);
        num.div_euclid(den) as i64
    }

    /// The start time of `frame` at `fps`.
    pub fn of_frame(frame: i64, fps: Self) -> Self {
        Self::reduce(i128::from(frame) * i128::from(fps.den), i128::from(fps.num)).unwrap_or(Self::ZERO)
    }

    /// The duration of one frame at this rate.
    pub fn period(self) -> Self {
        Self::reduce(i128::from(self.den), i128::from(self.num)).unwrap_or(Self::ZERO)
    }
}

impl Default for Rational {
    fn default() -> Self {
        Self::ZERO
    }
}

impl From<Rational> for [i64; 2] {
    fn from(r: Rational) -> Self {
        [r.num, r.den]
    }
}

impl TryFrom<[i64; 2]> for Rational {
    type Error = String;

    fn try_from([num, den]: [i64; 2]) -> Result<Self, String> {
        Self::new(num, den).ok_or_else(|| format!("{num}/{den} is not a rational number"))
    }
}

impl Add for Rational {
    type Output = Self;

    fn add(self, o: Self) -> Self {
        let num = i128::from(self.num) * i128::from(o.den) + i128::from(o.num) * i128::from(self.den);
        Self::reduce(num, i128::from(self.den) * i128::from(o.den)).expect("rational overflow")
    }
}

impl Sub for Rational {
    type Output = Self;

    fn sub(self, o: Self) -> Self {
        self + Self {
            num: -o.num,
            den: o.den,
        }
    }
}

impl Ord for Rational {
    fn cmp(&self, o: &Self) -> Ordering {
        (i128::from(self.num) * i128::from(o.den)).cmp(&(i128::from(o.num) * i128::from(self.den)))
    }
}

impl PartialOrd for Rational {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl fmt::Debug for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.num, self.den)
    }
}

impl fmt::Display for Rational {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.den == 1 {
            write!(f, "{}", self.num)
        } else {
            write!(f, "{}/{}", self.num, self.den)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ntsc_frames_round_trip() {
        let fps = Rational::new(30000, 1001).unwrap();
        for frame in [0, 1, 29, 30, 1799, 107_892] {
            let t = Rational::of_frame(frame, fps);
            assert_eq!(t.frame(fps), frame);
        }
        assert_eq!(fps.period(), Rational::new(1001, 30000).unwrap());
    }

    #[test]
    fn reduced_with_positive_denominator() {
        assert_eq!(Rational::new(4, -6).unwrap(), Rational::new(-2, 3).unwrap());
        assert_eq!(Rational::new(-2, 3).unwrap().den(), 3);
        assert!(Rational::new(1, 0).is_none());
        assert!(Rational::new(1, 3).unwrap() < Rational::new(1, 2).unwrap());
        assert_eq!(serde_json::to_string(&Rational::new(1, 2).unwrap()).unwrap(), "[1,2]");
        assert_eq!(Rational::new(-1, 2).unwrap().frame(Rational::from_int(1)), -1);
    }
}
