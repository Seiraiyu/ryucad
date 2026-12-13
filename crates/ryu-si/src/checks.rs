//! Passivity and causality, checked on every network read.
//!
//! Passivity: a passive network's largest singular value is at most 1 at
//! every frequency. A network whose largest passes `1 + PASSIVITY_TOL`
//! is reported with the worst frequency and value.
//!
//! Causality: the Kramers-Kronig relations, as a residual. Each `S_ij`,
//! resampled onto a uniform grid from DC to its last frequency (as many
//! points as the network has, at least 64) and windowed as the time
//! domain is, and delayed by a guard of sixteen over the band (`16/f_max`,
//! about sixteen rise times: room for the window's pre-ringing around an
//! instant response), is inverted to its impulse response; the part at
//! negative times is dropped and the rest transformed back. A causal
//! response loses nothing; the residual is the largest difference from the
//! windowed trace over the band, relative to the trace's largest
//! magnitude. One past `CAUSALITY_TOL` is reported with its frequency
//! and entry. A delay longer than half the grid's time span
//! (less the guard) wraps to negative times and reads as non-causal: the grid
//! is too coarse for the network, which is worth the warning too.

use crate::complex::C64;
use crate::error::Error;
use crate::fft::{fft, ifft};
use crate::network::Network;
use crate::time::{resample, uniform};

pub const PASSIVITY_TOL: f64 = 1e-6;
pub const CAUSALITY_TOL: f64 = 0.05;

#[derive(Clone, Debug, PartialEq)]
pub struct Passivity {
    /// The largest singular value over the band.
    pub worst: f64,
    /// Its frequency.
    pub freq: f64,
}

impl Passivity {
    pub fn passive(&self) -> bool {
        self.worst <= 1.0 + PASSIVITY_TOL
    }
}

pub fn passivity(net: &Network) -> Passivity {
    let mut out = Passivity {
        worst: f64::NEG_INFINITY,
        freq: 0.0,
    };
    for (f, m) in net.freqs().iter().zip(net.s()) {
        let v = m.max_singular_value();
        if v > out.worst {
            out = Passivity { worst: v, freq: *f };
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Causality {
    /// The largest residual, relative to its entry's largest magnitude.
    pub worst: f64,
    pub freq: f64,
    /// The entry, from zero: `(i, j)` of `S_ij`.
    pub entry: (usize, usize),
}

impl Causality {
    pub fn causal(&self) -> bool {
        self.worst <= CAUSALITY_TOL
    }
}

pub fn causality(net: &Network) -> Result<Causality, Error> {
    let top = *net.freqs().last().expect("a network has a frequency");
    if top <= 0.0 {
        return Ok(Causality {
            worst: 0.0,
            freq: 0.0,
            entry: (0, 0),
        });
    }
    let points = net.freqs().len().max(64);
    let grid = uniform(top, points)?;
    let u = resample(net, &grid)?;
    let m = (2 * points).next_power_of_two() * 2;
    let last = (points - 1) as f64;
    let w: Vec<f64> = (0..points)
        .map(|k| 0.5 * (1.0 + ryu_math::cos(std::f64::consts::PI * k as f64 / last)))
        .collect();
    let mut out = Causality {
        worst: 0.0,
        freq: 0.0,
        entry: (0, 0),
    };
    for i in 0..net.ports() {
        for j in 0..net.ports() {
            let t = u.trace(i, j);
            let mut x = vec![C64::ZERO; m];
            let mut peak: f64 = 0.0;
            for k in 0..points {
                let v = if k == 0 { C64::real(t[0].re) } else { t[k] }.scale(w[k]);
                peak = peak.max(v.abs());
                // The guard: e^{−2πi·k·df·16/f_max} = e^{−2πi·16k/(N − 1)},
                // its angle from 16k mod (N − 1), an exact integer.
                let q = ((16 * k) % (points - 1)) as f64 / last;
                let v = v * C64::polar(1.0, -2.0 * std::f64::consts::PI * q);
                x[k] = v;
                if k > 0 {
                    x[m - k] = v.conj();
                }
            }
            if peak == 0.0 {
                continue;
            }
            let want = x[..points].to_vec();
            ifft(&mut x);
            for v in &mut x[m / 2..] {
                *v = C64::ZERO;
            }
            for v in &mut x {
                v.im = 0.0;
            }
            fft(&mut x);
            for k in 0..points {
                let r = (x[k] - want[k]).abs() / peak;
                if r > out.worst {
                    out = Causality {
                        worst: r,
                        freq: grid[k],
                        entry: (i, j),
                    };
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::elements::Abcd;
    use crate::matrix::Mat;

    fn lossy_line(freqs: &[f64], delay: f64) -> Network {
        Network::from_fn(freqs, &[50.0, 50.0], |f| {
            // A skin-effect loss growing as √f, and the delay.
            let a = 0.05 * ryu_math::sqrt(f / 1e9);
            Abcd::line(
                C64::real(55.0),
                C64::new(a, 2.0 * std::f64::consts::PI * f * delay),
            )
            .to_s(50.0)
        })
        .unwrap()
    }

    #[test]
    fn a_lossy_line_is_passive_and_causal() {
        let f: Vec<f64> = (1..=400).map(|k| k as f64 * 2.5e7).collect();
        let l = lossy_line(&f, 7e-10);
        assert!(passivity(&l).passive());
        let c = causality(&l).unwrap();
        assert!(c.causal(), "{c:?}");
    }

    #[test]
    fn gain_is_not_passive_and_names_its_frequency() {
        let f = [1e8, 2e8, 3e8];
        let n = Network::from_fn(&f, &[50.0], |x| {
            Mat::diag(&[C64::real(if x == 2e8 { 1.1 } else { 0.5 })])
        })
        .unwrap();
        let p = passivity(&n);
        assert!(!p.passive());
        assert_eq!(p.freq, 2e8);
        assert!((p.worst - 1.1).abs() < 1e-12);
    }

    #[test]
    fn a_time_advance_is_not_causal() {
        let f: Vec<f64> = (1..=400).map(|k| k as f64 * 2.5e7).collect();
        let n = Network::from_fn(&f, &[50.0, 50.0], |x| {
            let adv = C64::polar(0.9, 2.0 * std::f64::consts::PI * x * 3e-9);
            Mat::from_rows(&[vec![C64::ZERO, adv], vec![adv, C64::ZERO]])
        })
        .unwrap();
        let c = causality(&n).unwrap();
        assert!(!c.causal(), "{c:?}");
        assert!(c.entry == (1, 0) || c.entry == (0, 1));
    }
}
