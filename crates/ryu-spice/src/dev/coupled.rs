//! Mutual inductance `K` between two inductors: SPICE3's `MUTload` and
//! `MUTacLoad` (Quarles 1989; Vladimirescu, *The SPICE Book*, §2.4),
//! `M = k·√(L1·L2)`.
//!
//! SPICE3's `INDload` computes every inductor's own flux `L·i`, then
//! adds each mutual flux `M·i_other` (`MUTload`'s loop), and only then
//! integrates. Here the inductor integrates in its own `load`, which
//! runs before the `K`'s (the `K` is built in the second pass). That
//! gives the same companion: every method's flux derivative is affine
//! in the present flux with slope `ag[0]`
//! (`dφ/dt ≈ ag[0]·φ0 + history`), so the inductor's `veq`, which is
//! the history part alone, doesn't depend on the present flux, and the
//! mutual part `ag[0]·M·i_other` is the matrix entry the `K` stamps.
//! The `K` then completes the states the inductor wrote: the flux
//! `φ += M·i_other` and its derivative `dφ/dt += ag[0]·M·i_other`, so
//! the next step's history and the truncation error see the coupled
//! flux, exactly as if it had been added before integrating.

use crate::Error;
use crate::core::{AcLoad, C64, Device, Load, Mode};
use crate::dev::InductorRef;

/// A coupling of two inductors' fluxes.
#[derive(Clone, Debug)]
pub struct Mutual {
    name: String,
    l1: InductorRef,
    l2: InductorRef,
    m: f64,
}

impl Mutual {
    /// The coupling `k` of `l1` and `l2`: `0 < |k| < 1`, else
    /// `Error::Invalid`. A coupling of 1 (an ideal transformer) makes
    /// the inductances' block `[L1 M; M L2]` singular (`L1·L2 = M²`):
    /// the winding currents are then fixed only by what the windings
    /// connect to, and the matrix of a transient step with an unloaded
    /// winding is singular. Refused rather than left to fail later.
    pub fn new(name: &str, l1: InductorRef, l2: InductorRef, k: f64) -> Result<Mutual, Error> {
        if !(k.is_finite() && k != 0.0 && k.abs() < 1.0) {
            return Err(Error::Invalid {
                element: name.to_owned(),
                message: format!(
                    "coupling {k} must be within (-1, 1) and not 0 (a coupling of 1 is an \
                     ideal transformer, whose inductance matrix is singular)"
                ),
            });
        }
        if l1.branch == l2.branch {
            return Err(Error::Invalid {
                element: name.to_owned(),
                message: "it couples an inductor with itself".into(),
            });
        }
        Ok(Mutual {
            name: name.to_owned(),
            l1,
            l2,
            m: k * ryu_math::sqrt(l1.inductance * l2.inductance),
        })
    }

    /// The mutual inductance `M`, henries.
    pub fn mutual(&self) -> f64 {
        self.m
    }
}

impl Device for Mutual {
    fn name(&self) -> &str {
        &self.name
    }

    fn load(&self, ctx: &mut Load) {
        let (b1, b2) = (self.l1.branch, self.l2.branch);
        let (f1, f2) = (self.l1.flux, self.l2.flux);
        let (i1, i2) = (ctx.v(b1), ctx.v(b2));
        ctx.state0[f1] += self.m * i2;
        ctx.state0[f2] += self.m * i1;
        let g = if ctx.mode == Mode::Tran {
            let g = ctx.integration.ag[0] * self.m;
            ctx.state0[f1 + 1] += g * i2;
            ctx.state0[f2 + 1] += g * i1;
            g
        } else {
            0.0
        };
        ctx.add(b1, b2, -g);
        ctx.add(b2, b1, -g);
    }

    fn ac_load(&self, ctx: &mut AcLoad) {
        let (b1, b2) = (self.l1.branch, self.l2.branch);
        let y = C64::imag(-ctx.omega * self.m);
        ctx.add(b1, b2, y);
        ctx.add(b2, b1, y);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ind(branch: usize, flux: usize, l: f64) -> InductorRef {
        InductorRef {
            branch,
            flux,
            inductance: l,
        }
    }

    #[test]
    fn the_mutual_inductance_is_k_root_l1_l2() {
        let k = Mutual::new("k1", ind(3, 0, 1e-3), ind(4, 2, 4e-3), 0.5).unwrap();
        assert_eq!(k.mutual(), 0.5 * 2e-3);
        let neg = Mutual::new("k1", ind(3, 0, 1e-3), ind(4, 2, 4e-3), -0.5).unwrap();
        assert_eq!(neg.mutual(), -1e-3);
    }

    #[test]
    fn a_coupling_outside_the_open_unit_interval_is_invalid() {
        for k in [0.0, 1.0, -1.0, 1.5, f64::NAN] {
            assert!(
                matches!(
                    Mutual::new("k1", ind(3, 0, 1e-3), ind(4, 2, 1e-3), k),
                    Err(Error::Invalid { element, .. }) if element == "k1"
                ),
                "{k}"
            );
        }
        assert!(Mutual::new("k2", ind(3, 0, 1e-3), ind(3, 0, 1e-3), 0.5).is_err());
    }
}
