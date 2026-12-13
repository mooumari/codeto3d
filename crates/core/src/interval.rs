//! Interval arithmetic: every operation returns a range guaranteed to contain
//! the result for any inputs inside the input ranges.

use std::f32::consts::{PI, TAU};
use std::ops::{Add, Mul, Neg, Sub};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interval {
    pub lo: f32,
    pub hi: f32,
}

impl Interval {
    pub const EVERYTHING: Interval = Interval { lo: f32::NEG_INFINITY, hi: f32::INFINITY };

    #[inline]
    pub fn new(lo: f32, hi: f32) -> Interval {
        if lo.is_nan() || hi.is_nan() {
            Interval::EVERYTHING
        } else {
            Interval { lo, hi }
        }
    }
    #[inline]
    pub fn point(v: f32) -> Interval {
        Interval::new(v, v)
    }
    pub fn is_finite(&self) -> bool {
        self.lo.is_finite() && self.hi.is_finite()
    }
    pub fn mid(&self) -> f32 {
        0.5 * (self.lo + self.hi)
    }
    pub fn radius(&self) -> f32 {
        0.5 * (self.hi - self.lo)
    }
    pub fn contains(&self, v: f32) -> bool {
        self.lo <= v && v <= self.hi
    }
    pub fn hull(self, o: Interval) -> Interval {
        Interval::new(self.lo.min(o.lo), self.hi.max(o.hi))
    }
    pub fn scale(self, s: f32) -> Interval {
        if s >= 0.0 { Interval::new(self.lo * s, self.hi * s) } else { Interval::new(self.hi * s, self.lo * s) }
    }
    pub fn shift(self, s: f32) -> Interval {
        Interval::new(self.lo + s, self.hi + s)
    }
    pub fn abs(self) -> Interval {
        if self.lo >= 0.0 {
            self
        } else if self.hi <= 0.0 {
            -self
        } else {
            Interval::new(0.0, (-self.lo).max(self.hi))
        }
    }
    pub fn sqr(self) -> Interval {
        let a = self.abs();
        Interval::new(a.lo * a.lo, a.hi * a.hi)
    }
    pub fn sqrt(self) -> Interval {
        Interval::new(self.lo.max(0.0).sqrt(), self.hi.max(0.0).sqrt())
    }
    pub fn min(self, o: Interval) -> Interval {
        Interval::new(self.lo.min(o.lo), self.hi.min(o.hi))
    }
    pub fn max(self, o: Interval) -> Interval {
        Interval::new(self.lo.max(o.lo), self.hi.max(o.hi))
    }
    pub fn div(self, o: Interval) -> Interval {
        if o.lo <= 0.0 && o.hi >= 0.0 {
            return Interval::EVERYTHING;
        }
        self * Interval::new(1.0 / o.hi, 1.0 / o.lo)
    }
    pub fn cos(self) -> Interval {
        if !self.is_finite() || self.hi - self.lo >= TAU {
            return Interval::new(-1.0, 1.0);
        }
        // Reduce in f64: the f32 value of 2*pi is off enough to miss extremes for
        // large angles (around 1e3 and up).
        let tau = std::f64::consts::TAU;
        let k = (self.lo as f64 / tau).floor();
        let lo = (self.lo as f64 - k * tau) as f32; // in [0, 2pi)
        let hi = (self.hi as f64 - k * tau) as f32; // < lo + 2pi < 4pi
        let (a, b) = (lo.cos(), hi.cos());
        let mut mn = a.min(b);
        let mut mx = a.max(b);
        if (lo <= PI && hi >= PI) || hi >= 3.0 * PI {
            mn = -1.0;
        }
        if hi >= TAU {
            mx = 1.0;
        }
        // Cover rounding error in the reduction above.
        Interval::new((mn - 1e-5).max(-1.0), (mx + 1e-5).min(1.0))
    }
    pub fn sin(self) -> Interval {
        self.shift(-PI / 2.0).cos()
    }
}

impl Add for Interval {
    type Output = Interval;
    fn add(self, o: Interval) -> Interval {
        Interval::new(self.lo + o.lo, self.hi + o.hi)
    }
}

impl Sub for Interval {
    type Output = Interval;
    fn sub(self, o: Interval) -> Interval {
        Interval::new(self.lo - o.hi, self.hi - o.lo)
    }
}

impl Neg for Interval {
    type Output = Interval;
    fn neg(self) -> Interval {
        Interval::new(-self.hi, -self.lo)
    }
}

impl Mul for Interval {
    type Output = Interval;
    fn mul(self, o: Interval) -> Interval {
        let p = [self.lo * o.lo, self.lo * o.hi, self.hi * o.lo, self.hi * o.hi];
        if p.iter().any(|v| v.is_nan()) {
            return Interval::EVERYTHING;
        }
        Interval::new(p.iter().copied().fold(f32::INFINITY, f32::min), p.iter().copied().fold(f32::NEG_INFINITY, f32::max))
    }
}
