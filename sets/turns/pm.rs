//! The harness's own maths, the same bits on every machine: f64's `sin`, `ln` and the rest come from the operating
//! system, and one last bit moved a tool enough for a layout refused on Linux to build on macOS.
use ryukei::math as m;
pub trait Pm: Sized {
    fn psin(self) -> f64; fn pcos(self) -> f64; fn psin_cos(self) -> (f64, f64); fn pasin(self) -> f64; fn pacos(self) -> f64;
    fn patan2(self, x: f64) -> f64; fn pexp(self) -> f64; fn pln(self) -> f64; fn plog2(self) -> f64;
    fn ppowf(self, y: f64) -> f64; fn ppowi(self, n: i32) -> f64; fn phypot(self, y: f64) -> f64;
}
impl Pm for f64 {
    fn psin(self) -> f64 { m::sin(self) }
    fn pcos(self) -> f64 { m::cos(self) }
    fn psin_cos(self) -> (f64, f64) { m::sin_cos(self) }
    fn pasin(self) -> f64 { m::asin(self) }
    fn pacos(self) -> f64 { m::acos(self) }
    fn patan2(self, x: f64) -> f64 { m::atan2(self, x) }
    fn pexp(self) -> f64 { m::exp(self) }
    fn pln(self) -> f64 { m::ln(self) }
    fn plog2(self) -> f64 { m::ln(self) / core::f64::consts::LN_2 }
    fn ppowf(self, y: f64) -> f64 { m::pow(self, y) }
    fn ppowi(self, n: i32) -> f64 { let p = (0..n.unsigned_abs()).fold(1.0, |p, _| p * self); if n < 0 { 1.0 / p } else { p } }
    fn phypot(self, y: f64) -> f64 { m::hypot(self, y) }
}
