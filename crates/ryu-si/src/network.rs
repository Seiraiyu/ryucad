//! An N-port's S-parameters over a frequency grid, each port with its own
//! real reference impedance (Touchstone 2.0's per-port references).
//! Power waves: with real references they are the pseudo-waves too.

use crate::complex::C64;
use crate::error::Error;
use crate::matrix::Mat;

/// The most ports a network may have.
pub const MAX_PORTS: usize = 64;
/// The most frequency points a network may have.
pub const MAX_POINTS: usize = 1_000_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    freqs: Vec<f64>,
    z0: Vec<f64>,
    s: Vec<Mat>,
}

impl Network {
    /// A network from its parts, checked: the grid finite, at least zero
    /// and strictly increasing; every reference finite and positive; one
    /// matrix per frequency, each as wide as the references.
    pub fn new(freqs: Vec<f64>, z0: Vec<f64>, s: Vec<Mat>) -> Result<Network, Error> {
        if z0.len() > MAX_PORTS {
            return Err(Error::CapExceeded {
                cap: "ports",
                limit: MAX_PORTS as u64,
            });
        }
        if freqs.len() > MAX_POINTS {
            return Err(Error::CapExceeded {
                cap: "points",
                limit: MAX_POINTS as u64,
            });
        }
        if z0.is_empty() {
            return Err(Error::invalid("a network needs at least one port"));
        }
        if freqs.is_empty() {
            return Err(Error::invalid("a network needs at least one frequency"));
        }
        for (i, f) in freqs.iter().enumerate() {
            if !f.is_finite() || *f < 0.0 {
                return Err(Error::invalid(format!("frequency {f} isn't a frequency")));
            }
            if i > 0 && *f <= freqs[i - 1] {
                return Err(Error::invalid(format!(
                    "frequency {f} doesn't follow {}",
                    freqs[i - 1]
                )));
            }
        }
        check_refs(&z0)?;
        if s.len() != freqs.len() {
            return Err(Error::invalid(format!(
                "{} matrices for {} frequencies",
                s.len(),
                freqs.len()
            )));
        }
        if let Some(m) = s.iter().find(|m| m.n() != z0.len()) {
            return Err(Error::invalid(format!(
                "a {}-port matrix in a {}-port network",
                m.n(),
                z0.len()
            )));
        }
        Ok(Network { freqs, z0, s })
    }

    /// A network whose every matrix comes from `f(frequency)`.
    pub fn from_fn(freqs: &[f64], z0: &[f64], f: impl Fn(f64) -> Mat) -> Result<Network, Error> {
        Network::new(
            freqs.to_vec(),
            z0.to_vec(),
            freqs.iter().map(|x| f(*x)).collect(),
        )
    }

    pub fn ports(&self) -> usize {
        self.z0.len()
    }

    pub fn freqs(&self) -> &[f64] {
        &self.freqs
    }

    pub fn z0(&self) -> &[f64] {
        &self.z0
    }

    pub fn s(&self) -> &[Mat] {
        &self.s
    }

    /// `S_ij` (from zero) over the grid.
    pub fn trace(&self, i: usize, j: usize) -> Vec<C64> {
        self.s.iter().map(|m| m[(i, j)]).collect()
    }

    pub(crate) fn check_port(&self, p: usize) -> Result<(), Error> {
        if p >= self.ports() {
            return Err(Error::invalid(format!(
                "port {} of a {}-port network",
                p + 1,
                self.ports()
            )));
        }
        Ok(())
    }

    /// The same network seen from new reference impedances, one per
    /// port: with `Γ = (z' − z)/(z' + z)` and `K = (z + z')/(2√(z·z'))`
    /// per port, `S' = K·(S − Γ)·(I − Γ·S)⁻¹·K⁻¹`.
    pub fn renormalize(&self, z_new: &[f64]) -> Result<Network, Error> {
        if z_new.len() != self.ports() {
            return Err(Error::invalid(format!(
                "{} references for a {}-port network",
                z_new.len(),
                self.ports()
            )));
        }
        check_refs(z_new)?;
        let n = self.ports();
        let g: Vec<C64> = (0..n)
            .map(|p| C64::real((z_new[p] - self.z0[p]) / (z_new[p] + self.z0[p])))
            .collect();
        let k: Vec<f64> = (0..n)
            .map(|p| (self.z0[p] + z_new[p]) / (2.0 * ryu_math::sqrt(self.z0[p] * z_new[p])))
            .collect();
        let gm = Mat::diag(&g);
        let id = Mat::identity(n);
        let mut s = Vec::with_capacity(self.s.len());
        for (f, m) in self.freqs.iter().zip(&self.s) {
            let num = m.sub(&gm);
            let den = id.sub(&gm.mul(m));
            // X·den = num  ⇔  denᵀ·Xᵀ = numᵀ.
            let x = den
                .transpose()
                .solve(&num.transpose())
                .ok_or(Error::Singular { freq: *f })?
                .transpose();
            let mut out = Mat::zeros(n);
            for i in 0..n {
                for j in 0..n {
                    out[(i, j)] = x[(i, j)].scale(k[i] / k[j]);
                }
            }
            s.push(out);
        }
        Network::new(self.freqs.clone(), z_new.to_vec(), s)
    }

    /// The ports in a new order: port `i` of the answer is `order[i]` of
    /// this one.
    pub fn reorder(&self, order: &[usize]) -> Result<Network, Error> {
        let n = self.ports();
        let mut seen = vec![false; n];
        if order.len() != n {
            return Err(Error::invalid("an order names every port once"));
        }
        for &p in order {
            self.check_port(p)?;
            if std::mem::replace(&mut seen[p], true) {
                return Err(Error::invalid("an order names every port once"));
            }
        }
        let s = self
            .s
            .iter()
            .map(|m| {
                let mut o = Mat::zeros(n);
                for i in 0..n {
                    for j in 0..n {
                        o[(i, j)] = m[(order[i], order[j])];
                    }
                }
                o
            })
            .collect();
        let z0 = order.iter().map(|p| self.z0[*p]).collect();
        Network::new(self.freqs.clone(), z0, s)
    }
}

fn check_refs(z0: &[f64]) -> Result<(), Error> {
    for (p, z) in z0.iter().enumerate() {
        if !z.is_finite() || *z <= 0.0 {
            return Err(Error::invalid(format!(
                "port {}'s reference {z} isn't positive",
                p + 1
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_port(s11: C64, s21: C64) -> Mat {
        Mat::from_rows(&[vec![s11, s21], vec![s21, s11]])
    }

    #[test]
    fn a_network_refuses_what_cant_be() {
        let m = || Mat::identity(1);
        assert!(Network::new(vec![1.0, 1.0], vec![50.0], vec![m(), m()]).is_err());
        assert!(Network::new(vec![-1.0], vec![50.0], vec![m()]).is_err());
        assert!(Network::new(vec![1.0], vec![0.0], vec![m()]).is_err());
        assert!(Network::new(vec![1.0], vec![50.0], vec![]).is_err());
        assert!(Network::new(vec![1.0], vec![50.0, 50.0], vec![m()]).is_err());
        let e = Network::new(vec![1.0], vec![50.0; 65], vec![Mat::identity(65)]).unwrap_err();
        assert_eq!(e.code(), "si_cap_exceeded");
        assert!(Network::new(vec![0.0, 1.0], vec![50.0], vec![m(), m()]).is_ok());
    }

    #[test]
    fn a_resistor_renormalized_reflects_as_its_new_reference_says() {
        // A 1-port of 75 Ω: Γ = 0.2 against 50 Ω, 0 against 75 Ω, and
        // (75 − 25)/(75 + 25) = 0.5 against 25 Ω.
        let n = Network::new(vec![1e6], vec![50.0], vec![Mat::diag(&[C64::real(0.2)])]).unwrap();
        let r = n.renormalize(&[75.0]).unwrap();
        assert!(r.s()[0][(0, 0)].abs() < 1e-15);
        let r = n.renormalize(&[25.0]).unwrap();
        assert!((r.s()[0][(0, 0)] - C64::real(0.5)).abs() < 1e-15);
        // And back again.
        let b = r.renormalize(&[50.0]).unwrap();
        assert!((b.s()[0][(0, 0)] - C64::real(0.2)).abs() < 1e-15);
    }

    #[test]
    fn a_line_renormalized_and_back_is_itself() {
        let m = two_port(C64::new(0.1, -0.2), C64::new(0.6, 0.7));
        let n = Network::new(vec![1e9], vec![50.0, 50.0], vec![m.clone()]).unwrap();
        let back = n
            .renormalize(&[30.0, 90.0])
            .unwrap()
            .renormalize(&[50.0, 50.0])
            .unwrap();
        for i in 0..2 {
            for j in 0..2 {
                assert!((back.s()[0][(i, j)] - m[(i, j)]).abs() < 1e-14);
            }
        }
    }

    #[test]
    fn reorder_swaps_ports_and_their_references() {
        let m = Mat::from_rows(&[
            vec![C64::real(1.0), C64::real(2.0)],
            vec![C64::real(3.0), C64::real(4.0)],
        ]);
        let n = Network::new(vec![1.0], vec![50.0, 75.0], vec![m]).unwrap();
        let r = n.reorder(&[1, 0]).unwrap();
        assert_eq!(r.z0(), &[75.0, 50.0]);
        assert_eq!(r.s()[0][(0, 1)], C64::real(3.0));
        assert!(n.reorder(&[0, 0]).is_err());
    }
}
