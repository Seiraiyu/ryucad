//! Mixed-mode S-parameters of pairs: each pair `(p, n)` of single-ended
//! ports becomes a differential port `(a_p − a_n)/√2` and a common one
//! `(a_p + a_n)/√2`, so `Smm = M·S·Mᵀ` with `M` orthogonal. The answer's
//! ports are every pair's differential port in the pairs' order, then
//! every common one; a differential port's reference is `2·z0`, a common
//! one's `z0/2`. A pair's two ports must share their reference.

use crate::complex::C64;
use crate::error::Error;
use crate::matrix::Mat;
use crate::network::Network;

pub fn mixed_mode(net: &Network, pairs: &[(usize, usize)]) -> Result<Network, Error> {
    let n = net.ports();
    if pairs.len() * 2 != n {
        return Err(Error::invalid(format!(
            "{} pairs for a {n}-port network; every port belongs to one pair",
            pairs.len()
        )));
    }
    let mut seen = vec![false; n];
    for &(p, q) in pairs {
        net.check_port(p)?;
        net.check_port(q)?;
        for x in [p, q] {
            if std::mem::replace(&mut seen[x], true) {
                return Err(Error::invalid(format!("port {} is in two pairs", x + 1)));
            }
        }
        if net.z0()[p] != net.z0()[q] {
            return Err(Error::invalid(format!(
                "ports {} and {} of a pair have different references",
                p + 1,
                q + 1
            )));
        }
    }
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let k = pairs.len();
    let mut m = Mat::zeros(n);
    for (i, &(p, q)) in pairs.iter().enumerate() {
        m[(i, p)] = C64::real(h);
        m[(i, q)] = C64::real(-h);
        m[(k + i, p)] = C64::real(h);
        m[(k + i, q)] = C64::real(h);
    }
    let mt = m.transpose();
    let s = net.s().iter().map(|x| m.mul(x).mul(&mt)).collect();
    let z0 = pairs
        .iter()
        .map(|&(p, _)| 2.0 * net.z0()[p])
        .chain(pairs.iter().map(|&(p, _)| net.z0()[p] / 2.0))
        .collect();
    Network::new(net.freqs().to_vec(), z0, s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::elements::Abcd;

    #[test]
    fn two_uncoupled_matched_lines_are_a_matched_pair_in_both_modes() {
        let f = [1e9];
        let theta = 0.4;
        let line = Abcd::line(C64::real(50.0), C64::new(0.0, theta)).to_s(50.0);
        // Ports 1 and 2 at the near end (p, n), 3 and 4 at the far end.
        let mut s = Mat::zeros(4);
        for (a, b) in [(0, 2), (1, 3)] {
            s[(a, a)] = line[(0, 0)];
            s[(a, b)] = line[(0, 1)];
            s[(b, a)] = line[(1, 0)];
            s[(b, b)] = line[(1, 1)];
        }
        let net = Network::new(f.to_vec(), vec![50.0; 4], vec![s]).unwrap();
        let mm = mixed_mode(&net, &[(0, 1), (2, 3)]).unwrap();
        assert_eq!(mm.z0(), &[100.0, 100.0, 25.0, 25.0]);
        let m = &mm.s()[0];
        // Sdd21 and Scc21 both the line's delay; no mode conversion.
        assert!((m[(1, 0)] - C64::polar(1.0, -theta)).abs() < 1e-14);
        assert!((m[(3, 2)] - C64::polar(1.0, -theta)).abs() < 1e-14);
        assert!(m[(2, 0)].abs() < 1e-15 && m[(0, 2)].abs() < 1e-15);
        assert!(m[(0, 0)].abs() < 1e-15);
    }

    #[test]
    fn a_pair_must_cover_every_port_once_with_one_reference() {
        let net =
            Network::new(vec![1.0], vec![50.0, 50.0, 50.0, 75.0], vec![Mat::zeros(4)]).unwrap();
        assert!(mixed_mode(&net, &[(0, 1)]).is_err());
        assert!(mixed_mode(&net, &[(0, 1), (1, 2)]).is_err());
        assert!(mixed_mode(&net, &[(0, 1), (2, 3)]).is_err());
    }
}
