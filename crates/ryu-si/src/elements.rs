//! The networks a channel is built of, from their circuit forms: a line
//! from its characteristic impedance and propagation, a series impedance,
//! a shunt admittance, a termination. Each two-port comes from its ABCD
//! matrix; with a real reference `z` at both ports and `Δ = A + B/z +
//! C·z + D`: `S11 = (A + B/z − C·z − D)/Δ`, `S12 = 2(AD − BC)/Δ`,
//! `S21 = 2/Δ`, `S22 = (−A + B/z − C·z + D)/Δ`.

use crate::complex::C64;
use crate::matrix::Mat;

/// The ABCD matrix of a two-port, `[[a, b], [c, d]]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Abcd {
    pub a: C64,
    pub b: C64,
    pub c: C64,
    pub d: C64,
}

impl Abcd {
    /// A line of characteristic impedance `zc` and total propagation
    /// `gl = γ·ℓ` (nepers plus radians): `A = D = cosh γℓ`,
    /// `B = zc·sinh γℓ`, `C = sinh γℓ / zc`.
    pub fn line(zc: C64, gl: C64) -> Abcd {
        let (ch, sh) = gl.cosh_sinh();
        Abcd {
            a: ch,
            b: zc * sh,
            c: sh / zc,
            d: ch,
        }
    }

    /// An impedance in series.
    pub fn series(z: C64) -> Abcd {
        Abcd {
            a: C64::ONE,
            b: z,
            c: C64::ZERO,
            d: C64::ONE,
        }
    }

    /// An admittance to ground.
    pub fn shunt(y: C64) -> Abcd {
        Abcd {
            a: C64::ONE,
            b: C64::ZERO,
            c: y,
            d: C64::ONE,
        }
    }

    /// `self` then `o`.
    pub fn then(self, o: Abcd) -> Abcd {
        Abcd {
            a: self.a * o.a + self.b * o.c,
            b: self.a * o.b + self.b * o.d,
            c: self.c * o.a + self.d * o.c,
            d: self.c * o.b + self.d * o.d,
        }
    }

    /// Its S-parameters against `z` at both ports.
    pub fn to_s(self, z: f64) -> Mat {
        let bz = self.b.scale(1.0 / z);
        let cz = self.c.scale(z);
        let delta = self.a + bz + cz + self.d;
        let det = self.a * self.d - self.b * self.c;
        Mat::from_rows(&[
            vec![(self.a + bz - cz - self.d) / delta, det.scale(2.0) / delta],
            vec![C64::real(2.0) / delta, (-self.a + bz - cz + self.d) / delta],
        ])
    }
}

/// A one-port of impedance `z` against reference `z0`:
/// `Γ = (z − z0)/(z + z0)`.
pub fn termination(z: C64, z0: f64) -> Mat {
    Mat::diag(&[(z - C64::real(z0)) / (z + C64::real(z0))])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: C64, b: C64) -> bool {
        (a - b).abs() < 1e-14
    }

    #[test]
    fn a_matched_lossless_line_only_delays() {
        let theta = 0.7;
        let s = Abcd::line(C64::real(50.0), C64::new(0.0, theta)).to_s(50.0);
        assert!(s[(0, 0)].abs() < 1e-15);
        assert!(close(s[(1, 0)], C64::polar(1.0, -theta)));
        assert!(close(s[(0, 1)], s[(1, 0)]));
    }

    #[test]
    fn a_quarter_wave_transformer_matches_its_load() {
        // A λ/4 line of √(50·200) = 100 Ω makes 200 Ω look like 50 Ω.
        let q = Abcd::line(C64::real(100.0), C64::new(0.0, std::f64::consts::FRAC_PI_2));
        // Its input impedance into 200 Ω: (A·zl + B)/(C·zl + D).
        let zin = |abcd: Abcd, zl: C64| (abcd.a * zl + abcd.b) / (abcd.c * zl + abcd.d);
        assert!(close(zin(q, C64::real(200.0)), C64::real(50.0)));
        // So against 50 Ω, the line then a 200 Ω shunt then a 50 Ω port
        // 2 (40 Ω in all) looks like 100²/40 = 250 Ω through it.
        let s = q.then(Abcd::shunt(C64::real(1.0 / 200.0))).to_s(50.0);
        assert!(close(s[(0, 0)], C64::real((250.0 - 50.0) / 300.0)));
    }

    #[test]
    fn series_and_shunt_elements_give_their_textbook_s_parameters() {
        // A series R in 50 Ω: S11 = R/(R + 100), S21 = 100/(R + 100).
        let s = Abcd::series(C64::real(50.0)).to_s(50.0);
        assert!(close(s[(0, 0)], C64::real(1.0 / 3.0)));
        assert!(close(s[(1, 0)], C64::real(2.0 / 3.0)));
        // A shunt G: S11 = −G·z/(2 + G·z), S21 = 2/(2 + G·z).
        let s = Abcd::shunt(C64::real(1.0 / 25.0)).to_s(50.0);
        assert!(close(s[(0, 0)], C64::real(-0.5)));
        assert!(close(s[(1, 0)], C64::real(0.5)));
        assert!(close(
            termination(C64::real(150.0), 50.0)[(0, 0)],
            C64::real(0.5)
        ));
    }
}
