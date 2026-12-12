//! Lines as networks: a single line's two-port and a coupled pair's
//! four-port, from `ryu_board::impedance`'s distributed parameters at
//! each frequency. Series `Z' = r + j(x + ωl)`, shunt `Y' = g + jωc`,
//! `Zc = √(Z'/Y')`, `γ = √(Z'·Y')`; at DC the line is its resistance in
//! series. Geometry and lengths in metres.

use crate::complex::C64;
use crate::elements::Abcd;
use crate::matrix::Mat;
use ryu_board::impedance::{Geometry, Loss, Rlgc};

/// A line's ABCD matrix over `len` from its parameters at `f`.
pub fn abcd(p: &Rlgc, len: f64, f: f64) -> Abcd {
    let w = 2.0 * std::f64::consts::PI * f;
    if f == 0.0 {
        return Abcd::series(C64::real(p.r * len));
    }
    let z = C64::new(p.r, p.x + w * p.l);
    let y = C64::new(p.g, w * p.c);
    let zc = (z / y).sqrt();
    let gl = (z * y).sqrt().scale(len);
    Abcd::line(zc, gl)
}

/// A single line's S-parameters at `f` against `z0`.
pub fn single(g: &Geometry, w: f64, len: f64, loss: &Loss, f: f64, z0: f64) -> Mat {
    abcd(&g.rlgc(w, loss, f), len, f).to_s(z0)
}

/// A coupled pair's S-parameters at `f` against `z0` at every port,
/// ports `(p1, n1, p2, n2)`: from the even and odd modes' two-ports,
/// `S(p, p) = (Se + So)/2` and `S(p, n) = (Se − So)/2` for each pair of
/// ends.
pub fn coupled(g: &Geometry, w: f64, s: f64, len: f64, loss: &Loss, f: f64, z0: f64) -> Mat {
    let (pe, po) = g.pair_rlgc(w, s, loss, f);
    let se = abcd(&pe, len, f).to_s(z0);
    let so = abcd(&po, len, f).to_s(z0);
    let mut m = Mat::zeros(4);
    // Mode port 0 is the near end (p1, n1), mode port 1 the far end.
    let ends = [[0, 1], [2, 3]];
    for a in 0..2 {
        for b in 0..2 {
            let (e, o) = (se[(a, b)], so[(a, b)]);
            let same = (e + o).scale(0.5);
            let cross = (e - o).scale(0.5);
            let (pa, na) = (ends[a][0], ends[a][1]);
            let (pb, nb) = (ends[b][0], ends[b][1]);
            m[(pa, pb)] = same;
            m[(na, nb)] = same;
            m[(pa, nb)] = cross;
            m[(na, pb)] = cross;
        }
    }
    m
}

/// A single line's one-way delay over `len` at its static εeff.
pub fn delay(g: &Geometry, w: f64, len: f64) -> f64 {
    len * ryu_math::sqrt(g.line(w).eeff) / ryu_board::impedance::C0
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_board::impedance::COPPER_SIGMA;

    fn micro() -> Geometry {
        Geometry::Microstrip {
            h: 0.2e-3,
            t: 35e-6,
            er: 4.4,
        }
    }

    #[test]
    fn a_lossless_line_delays_by_its_length_over_its_velocity() {
        let g = micro();
        let w = 0.35e-3;
        let z = g.line(w).z0;
        let len = 0.05;
        let s = single(&g, w, len, &Loss::NONE, 1e9, z);
        let tau = delay(&g, w, len);
        assert!(s[(0, 0)].abs() < 1e-12);
        let want = C64::polar(1.0, -2.0 * std::f64::consts::PI * 1e9 * tau);
        assert!(
            (s[(1, 0)] - want).abs() < 1e-12,
            "{:?} {:?}",
            s[(1, 0)],
            want
        );
    }

    #[test]
    fn a_lossy_line_attenuates_by_its_alpha() {
        let g = micro();
        let w = 0.35e-3;
        let loss = Loss {
            sigma: COPPER_SIGMA,
            rough_rms: 0.0,
            tan_d: 0.02,
            at_hz: None,
        };
        let z = g.line(w).z0;
        let p = g.rlgc(w, &loss, 2e9);
        let alpha = p.r / (2.0 * z) + p.g * z / 2.0;
        let s = single(&g, w, 0.1, &loss, 2e9, z);
        // Low-loss: |S21| ≈ e^{−α·ℓ}, mismatch from the complex Zc tiny.
        assert!(
            (s[(1, 0)].abs() - ryu_math::exp(-alpha * 0.1)).abs() < 2e-3,
            "{}",
            s[(1, 0)].abs()
        );
        assert!(s[(1, 0)].abs() < 1.0);
        // At DC, its resistance in series.
        let dc = single(&g, w, 0.1, &loss, 0.0, 50.0);
        let r = 0.1 / (COPPER_SIGMA * w * 35e-6);
        assert!((dc[(0, 0)] - C64::real(r / (r + 100.0))).abs() < 1e-12);
    }

    #[test]
    fn a_pair_far_apart_is_two_lines() {
        let g = micro();
        let w = 0.35e-3;
        let s = coupled(&g, w, 2e-3, 0.03, &Loss::NONE, 1e9, 50.0);
        let one = single(&g, w, 0.03, &Loss::NONE, 1e9, 50.0);
        assert!((s[(2, 0)] - one[(1, 0)]).abs() < 0.03);
        assert!(s[(3, 0)].abs() < 0.03 && s[(1, 0)].abs() < 0.03);
        // Reciprocal and symmetric by construction.
        for i in 0..4 {
            for j in 0..4 {
                assert!((s[(i, j)] - s[(j, i)]).abs() < 1e-15);
            }
        }
    }
}
