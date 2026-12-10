//! Level 1, Shichman-Hodges (Shichman and Hodges 1968; SPICE3f5's
//! `MOS1load`; Vladimirescu, *The SPICE Book*, §4.2): the square law
//! with channel-length modulation `λ`, the threshold raised by the body
//! effect `γ·(√(φ − vbs) − √φ)`.

use super::mos::{Bias, Channel, Dims, MosModel};

/// The channel in normal mode (`b.vds ≥ 0`): cut off below the
/// threshold, `β·(1 + λ·vds)·vgst²/2` in saturation,
/// `β·(1 + λ·vds)·vds·(vgst − vds/2)` below it, where
/// `vgst = vgs − von` and `von = vbi + γ·√(φ − vbs)` (for `vbs > 0`, the
/// square root continued linearly as `√φ − vbs/(2√φ)`, not below 0).
pub fn channel(model: &MosModel, d: &Dims, b: Bias) -> Channel {
    let sarg = if b.vbs <= 0.0 {
        ryu_math::sqrt(d.phi - b.vbs)
    } else {
        let s = ryu_math::sqrt(d.phi);
        (s - b.vbs / (s + s)).max(0.0)
    };
    let von = d.vbi + model.gamma * sarg;
    let vgst = b.vgs - von;
    let vdsat = vgst.max(0.0);
    let arg = if sarg <= 0.0 {
        0.0
    } else {
        model.gamma / (sarg + sarg)
    };
    let (cdrain, gm, gds, gmbs) = if vgst <= 0.0 {
        (0.0, 0.0, 0.0, 0.0)
    } else {
        let beta = d.beta;
        let lambda = model.lambda;
        let betap = beta * (1.0 + lambda * b.vds);
        if vgst <= b.vds {
            let gm = betap * vgst;
            (
                betap * vgst * vgst * 0.5,
                gm,
                lambda * beta * vgst * vgst * 0.5,
                gm * arg,
            )
        } else {
            let gm = betap * b.vds;
            (
                betap * b.vds * (vgst - 0.5 * b.vds),
                gm,
                betap * (vgst - b.vds) + lambda * beta * b.vds * (vgst - 0.5 * b.vds),
                gm * arg,
            )
        }
    };
    Channel {
        cdrain,
        gm,
        gds,
        gmbs,
        von,
        vdsat,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::ModelParams;
    use crate::dev::junction::{REFTEMP, Temps};

    fn dims(beta: f64, vbi: f64, phi: f64) -> Dims {
        Dims {
            beta,
            oxide: 0.0,
            w: 10e-6,
            leff: 1e-6,
            vbi,
            phi,
            vt: 0.025864,
            u0: 600.0,
            pb: 0.8,
        }
    }

    fn model(values: &[(&str, f64)]) -> MosModel {
        let p = ModelParams {
            name: "nm".into(),
            kind: "nmos".into(),
            values: values.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            line: 1,
        };
        let t = Temps {
            temp: REFTEMP,
            tnom: REFTEMP,
        };
        MosModel::new("m1", &p, &t).unwrap()
    }

    /// The derivatives against central differences of the current,
    /// within 1e-6 relative (differences of O(h²) at h = 1e-6 V on a
    /// quadratic are exact but for rounding, ~1e-10 relative; the
    /// region boundary is kept away from).
    #[test]
    fn the_derivatives_are_the_currents() {
        let m = model(&[("gamma", 0.5), ("lambda", 0.02)]);
        let d = dims(1e-3, 0.7 - 0.5 * ryu_math::sqrt(0.6), 0.6);
        for (vgs, vds, vbs) in [(2.0, 0.3, -0.5), (2.0, 3.0, -1.0), (3.0, 1.0, 0.0)] {
            let at = |vgs, vds, vbs| channel(&m, &d, Bias { vgs, vds, vbs }).cdrain;
            let c = channel(&m, &d, Bias { vgs, vds, vbs });
            let h = 1e-6;
            let gm = (at(vgs + h, vds, vbs) - at(vgs - h, vds, vbs)) / (2.0 * h);
            let gds = (at(vgs, vds + h, vbs) - at(vgs, vds - h, vbs)) / (2.0 * h);
            let gmbs = (at(vgs, vds, vbs + h) - at(vgs, vds, vbs - h)) / (2.0 * h);
            assert!((gm - c.gm).abs() < 1e-6 * c.gm, "gm {gm} {}", c.gm);
            assert!(
                (gds - c.gds).abs() < 1e-6 * c.gds.abs().max(1e-9),
                "gds {gds} {}",
                c.gds
            );
            assert!(
                (gmbs - c.gmbs).abs() < 1e-6 * c.gmbs,
                "gmbs {gmbs} {}",
                c.gmbs
            );
        }
    }

    #[test]
    fn below_the_threshold_it_is_off() {
        let m = model(&[]);
        let d = dims(1e-3, 1.0, 0.6);
        let c = channel(
            &m,
            &d,
            Bias {
                vgs: 0.9,
                vds: 1.0,
                vbs: 0.0,
            },
        );
        assert_eq!((c.cdrain, c.gm, c.gds, c.vdsat), (0.0, 0.0, 0.0, 0.0));
        assert_eq!(c.von, 1.0);
    }
}
