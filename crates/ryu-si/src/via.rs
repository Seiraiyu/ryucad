//! A via as a lumped π: half its pad capacitance at each end, its
//! barrel's inductance between, and its stub below the last layer it
//! connects as an open line hanging off the far end.
//!
//! - Capacitance: Johnson and Graham, High-Speed Digital Design (Prentice
//!   Hall, 1993), §7.2: `C = 1.41·εr·T·D1/(D2 − D1)` pF, `T` the length
//!   through the planes in inches, `D1` the pad's and `D2` the antipad's
//!   diameter.
//! - Inductance: Goldfarb and Pucel, "Modeling Via Hole Grounds in
//!   Microstrip", IEEE Microwave and Guided Wave Letters 1(6), 1991:
//!   `L = (μ0/2π)·(h·ln((h + √(r² + h²))/r) + 1.5·(r − √(r² + h²)))`,
//!   `h` the barrel's length and `r` its radius.
//! - The stub: a coaxial line of the barrel inside its antipad,
//!   `Z = (η0/(2π√εr))·ln(D2/d)`, its delay `ℓ·√εr/c0`, open at its end:
//!   a shunt admittance `tanh(jβℓ)/Z` at the via's far end.
//!
//! The stated ranges ([`Via::in_range`]): a drill from 0.1 to 1 mm, an
//! antipad wider than its pad and at most ten times the drill, a pad wider
//! than the drill, and a barrel from half a drill to thirty drills long,
//! or none (a via the path only touches: its stub alone).
//! Outside them the models still give a number, and the segment is
//! flagged.

use crate::complex::C64;
use crate::elements::Abcd;
use ryu_board::impedance::{C0, ETA0, MU0};

/// A via's geometry in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Via {
    pub drill: f64,
    pub pad: f64,
    pub antipad: f64,
    /// The barrel's length between the layers the signal uses.
    pub length: f64,
    /// The barrel's length past the last layer the signal uses.
    pub stub: f64,
    /// The dielectric's εr around the barrel.
    pub er: f64,
}

impl Via {
    /// The pad capacitance, F.
    pub fn capacitance(&self) -> f64 {
        let t_in = self.length / 0.0254;
        1.41 * self.er * t_in * self.pad / (self.antipad - self.pad) * 1e-12
    }

    /// The barrel's inductance, H.
    pub fn inductance(&self) -> f64 {
        let (h, r) = (self.length, self.drill / 2.0);
        if h == 0.0 {
            return 0.0;
        }
        let q = ryu_math::sqrt(r * r + h * h);
        MU0 / (2.0 * std::f64::consts::PI) * (h * ryu_math::ln((h + q) / r) + 1.5 * (r - q))
    }

    /// The stub's coaxial impedance, ohms.
    pub fn stub_z(&self) -> f64 {
        ETA0 / (2.0 * std::f64::consts::PI * ryu_math::sqrt(self.er))
            * ryu_math::ln(self.antipad / self.drill)
    }

    /// The stub's one-way delay, s.
    pub fn stub_delay(&self) -> f64 {
        self.stub * ryu_math::sqrt(self.er) / C0
    }

    /// The stub's first resonance, a quarter wave: `1/(4·delay)`.
    pub fn stub_resonance(&self) -> Option<f64> {
        (self.stub > 0.0).then(|| 1.0 / (4.0 * self.stub_delay()))
    }

    /// The via's delay through: `√(L·C)`.
    pub fn delay(&self) -> f64 {
        ryu_math::sqrt(self.inductance() * self.capacitance())
    }

    pub fn in_range(&self) -> bool {
        let d = self.drill;
        (0.1e-3..=1e-3).contains(&d)
            && self.pad > d
            && self.antipad > self.pad
            && self.antipad <= 10.0 * d
            && (self.length == 0.0 || self.length >= 0.5 * d)
            && self.length <= 30.0 * d
            && self.stub >= 0.0
            && self.er >= 1.0
    }

    /// Its ABCD matrix at `f`.
    pub fn abcd(&self, f: f64) -> Abcd {
        let w = 2.0 * std::f64::consts::PI * f;
        let half = Abcd::shunt(C64::new(0.0, w * self.capacitance() / 2.0));
        let barrel = Abcd::series(C64::new(0.0, w * self.inductance()));
        let mut far = half;
        if self.stub > 0.0 {
            // tanh(jθ)/Z = j·tan(θ)/Z, θ = ω·delay.
            let theta = w * self.stub_delay();
            let (s, c) = ryu_math::sin_cos(theta);
            far = Abcd::shunt(C64::new(
                0.0,
                w * self.capacitance() / 2.0 + s / c / self.stub_z(),
            ));
        }
        half.then(barrel).then(far)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn via() -> Via {
        Via {
            drill: 0.3e-3,
            pad: 0.6e-3,
            antipad: 1.0e-3,
            length: 1.6e-3,
            stub: 0.0,
            er: 4.4,
        }
    }

    #[test]
    fn johnson_and_graham_s_capacitance() {
        // Their worked numbers: a 0.063 in board, εr 4.4, a 0.028 in pad
        // in a 0.050 in antipad: 1.41·4.4·0.063·0.028/0.022 = 0.497 pF.
        let v = Via {
            drill: 0.3e-3,
            pad: 0.028 * 0.0254,
            antipad: 0.050 * 0.0254,
            length: 0.063 * 0.0254,
            stub: 0.0,
            er: 4.4,
        };
        let want = 1.41 * 4.4 * 0.063 * 0.028 / 0.022 * 1e-12;
        assert!((v.capacitance() / want - 1.0).abs() < 1e-12);
        assert!(
            (v.capacitance() - 0.497e-12).abs() < 0.001e-12,
            "{}",
            v.capacitance()
        );
    }

    #[test]
    fn goldfarb_and_pucel_s_inductance_for_a_typical_via() {
        // h = 1.6 mm, r = 0.15 mm: √(r² + h²) = 1.607 mm,
        // h·ln(3.207/0.15) = 4.900 mm, 1.5·(0.15 − 1.607) = −2.186 mm,
        // times μ0/2π = 2e-7 H/m: 0.543 nH.
        let l = via().inductance();
        assert!((l - 0.5429e-9).abs() < 0.0001e-9, "{l}");
    }

    #[test]
    fn a_short_via_is_nearly_transparent_and_reciprocal() {
        let s = via().abcd(1e9).to_s(50.0);
        assert!(s[(0, 0)].abs() < 0.1, "{}", s[(0, 0)].abs());
        assert!((s[(0, 1)] - s[(1, 0)]).abs() < 1e-15);
        assert!(via().in_range());
    }

    #[test]
    fn a_stub_notches_at_its_quarter_wave() {
        let v = Via {
            stub: 3e-3,
            ..via()
        };
        let f0 = v.stub_resonance().unwrap();
        // 3 mm in εr 4.4: 1/(4·3e-3·√4.4/c0) = 11.9 GHz.
        assert!((f0 - 11.91e9).abs() < 0.01e9, "{f0}");
        let at = v.abcd(f0 * 0.999).to_s(50.0);
        let below = v.abcd(f0 * 0.3).to_s(50.0);
        assert!(at[(1, 0)].abs() < 0.1, "{}", at[(1, 0)].abs());
        assert!(below[(1, 0)].abs() > 0.8);
    }

    #[test]
    fn a_via_only_touched_is_its_stub() {
        let v = Via {
            length: 0.0,
            stub: 1.5e-3,
            ..via()
        };
        assert!(v.in_range());
        assert_eq!(
            (v.capacitance(), v.inductance(), v.delay()),
            (0.0, 0.0, 0.0)
        );
        let s = v.abcd(1e9).to_s(50.0);
        assert!(s[(1, 0)].abs() < 1.0 && s[(1, 0)].abs() > 0.9);
    }

    #[test]
    fn a_via_outside_its_ranges_is_flagged() {
        assert!(
            !Via {
                drill: 2e-3,
                ..via()
            }
            .in_range()
        );
        assert!(
            !Via {
                antipad: 0.5e-3,
                ..via()
            }
            .in_range()
        );
        assert!(
            !Via {
                length: 20e-3,
                ..via()
            }
            .in_range()
        );
    }
}
