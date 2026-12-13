//! A complex number of `f64`s: arithmetic, and the few functions the
//! networks need, each through `ryu_math`.

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct C64 {
    pub re: f64,
    pub im: f64,
}

impl C64 {
    pub const ZERO: C64 = C64 { re: 0.0, im: 0.0 };
    pub const ONE: C64 = C64 { re: 1.0, im: 0.0 };
    pub const I: C64 = C64 { re: 0.0, im: 1.0 };

    pub const fn new(re: f64, im: f64) -> C64 {
        C64 { re, im }
    }

    pub const fn real(re: f64) -> C64 {
        C64 { re, im: 0.0 }
    }

    /// From a magnitude and an angle in radians.
    pub fn polar(mag: f64, rad: f64) -> C64 {
        let (s, c) = ryu_math::sin_cos(rad);
        C64::new(mag * c, mag * s)
    }

    /// From a magnitude and an angle in degrees.
    pub fn polar_deg(mag: f64, deg: f64) -> C64 {
        C64::polar(mag, deg.to_radians())
    }

    pub fn conj(self) -> C64 {
        C64::new(self.re, -self.im)
    }

    /// `|z|²`.
    pub fn norm2(self) -> f64 {
        self.re * self.re + self.im * self.im
    }

    pub fn abs(self) -> f64 {
        ryu_math::hypot(self.re, self.im)
    }

    /// The angle in radians, `(−π, π]`.
    pub fn arg(self) -> f64 {
        ryu_math::atan2(self.im, self.re)
    }

    /// The magnitude in dB: `20·log10 |z|`.
    pub fn db(self) -> f64 {
        20.0 * ryu_math::ln(self.abs()) / std::f64::consts::LN_10
    }

    pub fn scale(self, k: f64) -> C64 {
        C64::new(self.re * k, self.im * k)
    }

    /// `e^z`.
    pub fn exp(self) -> C64 {
        C64::polar(ryu_math::exp(self.re), self.im)
    }

    /// The principal square root.
    pub fn sqrt(self) -> C64 {
        let r = self.abs();
        if r == 0.0 {
            return C64::ZERO;
        }
        let re = ryu_math::sqrt((r + self.re) / 2.0);
        let im = ryu_math::sqrt((r - self.re) / 2.0);
        C64::new(re, if self.im < 0.0 { -im } else { im })
    }

    /// `cosh z` and `sinh z` together.
    pub fn cosh_sinh(self) -> (C64, C64) {
        let (a, b) = (self.exp(), (-self).exp());
        ((a + b).scale(0.5), (a - b).scale(0.5))
    }
}

impl Add for C64 {
    type Output = C64;
    fn add(self, o: C64) -> C64 {
        C64::new(self.re + o.re, self.im + o.im)
    }
}

impl AddAssign for C64 {
    fn add_assign(&mut self, o: C64) {
        *self = *self + o;
    }
}

impl Sub for C64 {
    type Output = C64;
    fn sub(self, o: C64) -> C64 {
        C64::new(self.re - o.re, self.im - o.im)
    }
}

impl Mul for C64 {
    type Output = C64;
    fn mul(self, o: C64) -> C64 {
        C64::new(
            self.re * o.re - self.im * o.im,
            self.re * o.im + self.im * o.re,
        )
    }
}

impl Div for C64 {
    type Output = C64;
    /// Smith's algorithm, so a large or small divisor doesn't overflow.
    fn div(self, o: C64) -> C64 {
        if o.re.abs() >= o.im.abs() {
            let r = o.im / o.re;
            let d = o.re + o.im * r;
            C64::new((self.re + self.im * r) / d, (self.im - self.re * r) / d)
        } else {
            let r = o.re / o.im;
            let d = o.re * r + o.im;
            C64::new((self.re * r + self.im) / d, (self.im * r - self.re) / d)
        }
    }
}

impl Neg for C64 {
    type Output = C64;
    fn neg(self) -> C64 {
        C64::new(-self.re, -self.im)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: C64, b: C64) -> bool {
        (a - b).abs() < 1e-12
    }

    #[test]
    fn arithmetic_and_the_functions_agree_with_their_identities() {
        let a = C64::new(3.0, 4.0);
        assert_eq!(a.abs(), 5.0);
        assert!(close(a * a.conj(), C64::real(25.0)));
        assert!(close(a / a, C64::ONE));
        assert!(close(a.sqrt() * a.sqrt(), a));
        assert!(close(C64::new(-4.0, 0.0).sqrt(), C64::new(0.0, 2.0)));
        assert!(close(
            (C64::I.scale(std::f64::consts::PI)).exp(),
            C64::real(-1.0)
        ));
        let (c, s) = C64::new(0.3, 0.7).cosh_sinh();
        assert!(close(c * c - s * s, C64::ONE));
        assert!((C64::real(10.0).db() - 20.0).abs() < 1e-12);
        assert!((C64::polar_deg(2.0, 90.0).im - 2.0).abs() < 1e-15);
        assert!((C64::new(0.0, -1.0).arg() + std::f64::consts::FRAC_PI_2).abs() < 1e-15);
    }
}
