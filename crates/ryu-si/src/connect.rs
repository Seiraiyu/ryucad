//! Connecting networks port to port. Two ports joined must share a
//! reference impedance, so the second is renormalized to the first's
//! before the join. The join itself is the sub-network growth formula
//! (Compton's form, as scikit-rf's `innerconnect`): joining ports `k`
//! and `l` of one network gives, for the ports left,
//!
//! `S'ij = Sij + (Skj·Sil·(1 − Slk) + Slj·Sik·(1 − Skl) + Skj·Sll·Sik
//!   + Slj·Skk·Sil) / ((1 − Skl)(1 − Slk) − Skk·Sll)`.
//!
//! Two networks are joined by placing them side by side and joining the
//! two ports. A chain of two-ports is cascaded through T-parameters, the
//! same answer by fewer operations.

use crate::complex::C64;
use crate::error::Error;
use crate::matrix::Mat;
use crate::network::Network;

/// `a` and `b` side by side: `a`'s ports, then `b`'s.
pub fn side_by_side(a: &Network, b: &Network) -> Result<Network, Error> {
    same_grid(a, b)?;
    let (na, nb) = (a.ports(), b.ports());
    let s = a
        .s()
        .iter()
        .zip(b.s())
        .map(|(x, y)| {
            let mut m = Mat::zeros(na + nb);
            for i in 0..na {
                for j in 0..na {
                    m[(i, j)] = x[(i, j)];
                }
            }
            for i in 0..nb {
                for j in 0..nb {
                    m[(na + i, na + j)] = y[(i, j)];
                }
            }
            m
        })
        .collect();
    let z0 = a.z0().iter().chain(b.z0()).copied().collect();
    Network::new(a.freqs().to_vec(), z0, s)
}

/// Port `k` of `a` joined to port `l` of `b`. The answer's ports are
/// `a`'s but `k`, then `b`'s but `l`, each in order.
pub fn connect(a: &Network, k: usize, b: &Network, l: usize) -> Result<Network, Error> {
    a.check_port(k)?;
    b.check_port(l)?;
    let both = side_by_side(a, b)?;
    innerconnect(&both, k, a.ports() + l)
}

/// Ports `k` and `l` of one network joined; the answer has the other
/// ports in order.
pub fn innerconnect(net: &Network, k: usize, l: usize) -> Result<Network, Error> {
    net.check_port(k)?;
    net.check_port(l)?;
    if k == l {
        return Err(Error::invalid("a port can't be joined to itself"));
    }
    let net = if net.z0()[k] != net.z0()[l] {
        let mut z = net.z0().to_vec();
        z[l] = z[k];
        net.renormalize(&z)?
    } else {
        net.clone()
    };
    let n = net.ports();
    let keep: Vec<usize> = (0..n).filter(|p| *p != k && *p != l).collect();
    let mut s = Vec::with_capacity(net.freqs().len());
    for (f, m) in net.freqs().iter().zip(net.s()) {
        let (skk, skl, slk, sll) = (m[(k, k)], m[(k, l)], m[(l, k)], m[(l, l)]);
        let one = C64::ONE;
        let den = (one - skl) * (one - slk) - skk * sll;
        if den == C64::ZERO || !den.re.is_finite() || !den.im.is_finite() {
            return Err(Error::Singular { freq: *f });
        }
        let mut o = Mat::zeros(keep.len());
        for (a, &i) in keep.iter().enumerate() {
            for (b, &j) in keep.iter().enumerate() {
                let (skj, slj, sil, sik) = (m[(k, j)], m[(l, j)], m[(i, l)], m[(i, k)]);
                let num = skj * sil * (one - slk)
                    + slj * sik * (one - skl)
                    + skj * sll * sik
                    + slj * skk * sil;
                o[(a, b)] = m[(i, j)] + num / den;
            }
        }
        s.push(o);
    }
    let z0 = keep.iter().map(|p| net.z0()[*p]).collect();
    Network::new(net.freqs().to_vec(), z0, s)
}

/// Two-ports in a chain, port 2 of each into port 1 of the next, through
/// T-parameters (`[b1, a1]ᵀ = T·[a2, b2]ᵀ`). A link whose `S21` is zero
/// at some frequency has no T-matrix there, so the chain falls back to
/// `connect` for it.
pub fn cascade(nets: &[Network]) -> Result<Network, Error> {
    let first = nets
        .first()
        .ok_or_else(|| Error::invalid("a cascade needs a network"))?;
    for n in nets {
        if n.ports() != 2 {
            return Err(Error::invalid(format!(
                "a cascade of two-ports, not a {}-port",
                n.ports()
            )));
        }
        same_grid(first, n)?;
    }
    let mut acc = first.clone();
    for next in &nets[1..] {
        let next = if next.z0()[0] != acc.z0()[1] {
            next.renormalize(&[acc.z0()[1], next.z0()[1]])?
        } else {
            next.clone()
        };
        let through_t = acc
            .s()
            .iter()
            .zip(next.s())
            .map(|(x, y)| Some(t_to_s(&s_to_t(x)?.mul(&s_to_t(y)?))))
            .collect::<Option<Option<Vec<Mat>>>>()
            .flatten();
        acc = match through_t {
            Some(s) => Network::new(acc.freqs().to_vec(), vec![acc.z0()[0], next.z0()[1]], s)?,
            None => connect(&acc, 1, &next, 0)?,
        };
    }
    Ok(acc)
}

fn s_to_t(s: &Mat) -> Option<Mat> {
    let s21 = s[(1, 0)];
    if s21 == C64::ZERO {
        return None;
    }
    let det = s[(0, 0)] * s[(1, 1)] - s[(0, 1)] * s[(1, 0)];
    Some(Mat::from_rows(&[
        vec![-det / s21, s[(0, 0)] / s21],
        vec![-s[(1, 1)] / s21, C64::ONE / s21],
    ]))
}

fn t_to_s(t: &Mat) -> Option<Mat> {
    let t22 = t[(1, 1)];
    if t22 == C64::ZERO {
        return None;
    }
    let det = t[(0, 0)] * t[(1, 1)] - t[(0, 1)] * t[(1, 0)];
    Some(Mat::from_rows(&[
        vec![t[(0, 1)] / t22, det / t22],
        vec![C64::ONE / t22, -t[(1, 0)] / t22],
    ]))
}

fn same_grid(a: &Network, b: &Network) -> Result<(), Error> {
    if a.freqs() != b.freqs() {
        return Err(Error::invalid(
            "the networks' frequency grids differ; resample one onto the other's",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::elements::{Abcd, termination};

    const F: [f64; 3] = [1e8, 1e9, 5e9];

    fn line(zc: f64, delay: f64, z0: f64) -> Network {
        Network::from_fn(&F, &[z0, z0], |f| {
            Abcd::line(
                C64::real(zc),
                C64::new(0.0, 2.0 * std::f64::consts::PI * f * delay),
            )
            .to_s(z0)
        })
        .unwrap()
    }

    fn close(a: &Network, b: &Network, tol: f64) {
        assert_eq!(a.ports(), b.ports());
        for (x, y) in a.s().iter().zip(b.s()) {
            for i in 0..a.ports() {
                for j in 0..a.ports() {
                    assert!(
                        (x[(i, j)] - y[(i, j)]).abs() < tol,
                        "{i}{j}: {:?} {:?}",
                        x[(i, j)],
                        y[(i, j)]
                    );
                }
            }
        }
    }

    #[test]
    fn two_lines_connected_are_one_line_of_both_delays() {
        let (a, b) = (line(60.0, 1e-10, 50.0), line(60.0, 2.5e-10, 50.0));
        let want = line(60.0, 3.5e-10, 50.0);
        close(&connect(&a, 1, &b, 0).unwrap(), &want, 1e-12);
        close(&cascade(&[a, b]).unwrap(), &want, 1e-12);
    }

    #[test]
    fn cascade_and_connect_agree_on_random_chains() {
        let mut x = 7u64;
        let mut next = || {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (x >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..20 {
            let nets: Vec<Network> = (0..4)
                .map(|_| line(20.0 + 100.0 * next(), 1e-11 + 1e-9 * next(), 50.0))
                .collect();
            let mut by_connect = nets[0].clone();
            for n in &nets[1..] {
                by_connect = connect(&by_connect, 1, n, 0).unwrap();
            }
            close(&cascade(&nets).unwrap(), &by_connect, 1e-11);
        }
    }

    #[test]
    fn a_line_into_its_own_impedance_reflects_nothing_at_any_length() {
        let l = line(75.0, 3.3e-10, 75.0);
        let load = Network::from_fn(&F, &[75.0], |_| termination(C64::real(75.0), 75.0)).unwrap();
        let one = connect(&l, 1, &load, 0).unwrap();
        assert_eq!(one.ports(), 1);
        for m in one.s() {
            assert!(m[(0, 0)].abs() < 1e-14);
        }
    }

    #[test]
    fn references_that_differ_are_renormalized_before_the_join() {
        // The same 60 Ω line described against 50 Ω and against 30 Ω is
        // one physical line, so joined either way it gives one answer.
        let a = line(60.0, 1e-10, 50.0);
        let b50 = line(60.0, 2e-10, 50.0);
        let b30 = b50.renormalize(&[30.0, 30.0]).unwrap();
        let want = connect(&a, 1, &b50, 0).unwrap();
        let got = connect(&a, 1, &b30, 0)
            .unwrap()
            .renormalize(&[50.0, 50.0])
            .unwrap();
        close(&got, &want, 1e-12);
    }

    #[test]
    fn an_open_facing_an_open_is_singular() {
        let open = Network::from_fn(&F, &[50.0], |_| Mat::diag(&[C64::ONE])).unwrap();
        let both = side_by_side(&open, &open).unwrap();
        assert_eq!(innerconnect(&both, 0, 1).unwrap_err().code(), "si_singular");
        assert!(connect(&open, 1, &open, 0).is_err());
    }
}
