//! Level 3, the semi-empirical short-channel model (SPICE3f5's
//! `MOS3load`; Dang 1979; Vladimirescu, *The SPICE Book*, §4.4;
//! Massobrio and Antognetti, §4.4): the threshold
//! `vbi − σ·vds + fs·γ·√(φ − vbs) + fn·(φ − vbs)` with the static
//! feedback `σ` from `eta`, the short-channel factor `fs` from `xj` and
//! the depletion width, and the narrow-width factor `fn` from `delta`;
//! mobility degraded by `theta`, velocity saturation by `vmax`; the
//! current `β·(vgs − vth − (1 + fb)/2·vds)·vds` with the body factor
//! `fb`; the channel shortened in saturation by `kappa`; weak inversion
//! when `nfs` is given. As SPICE3f5 (ngspice's `badmos3`): the channel
//! shortening without `vmax` is `√(κ·α·(vds − vdsat))`, and the field
//! with `vmax` is not multiplied by `κ`.

use super::junction::{CHARGE, EPSSIL};
use super::mos::{Bias, Channel, Dims, MosModel};

/// The channel in normal mode (`b.vds ≥ 0`).
pub fn channel(model: &MosModel, d: &Dims, b: Bias) -> Channel {
    const COEFF0: f64 = 0.0631353e0;
    const COEFF1: f64 = 0.8013292e0;
    const COEFF2: f64 = -0.01110777e0;
    let (lvgs, lvds, lvbs) = (b.vgs, b.vds, b.vbs);
    let (phi, vt, leff, w) = (d.phi, d.vt, d.leff, d.w);
    let oneoverxl = 1.0 / leff;
    let eta = model.eta * 8.15e-22 / (model.cox * leff * leff * leff);
    let narrow = model.delta * 0.5 * std::f64::consts::PI * EPSSIL / model.cox;
    let coeff_dep = ryu_math::sqrt(model.alpha);
    // √(φ − vbs), continued for a forward-biased source.
    let (phibs, sqphbs, dsqdvb) = if lvbs <= 0.0 {
        let phibs = phi - lvbs;
        let sqphbs = ryu_math::sqrt(phibs);
        (phibs, sqphbs, -0.5 / sqphbs)
    } else {
        let sqphis = ryu_math::sqrt(phi);
        let sqphs3 = phi * sqphis;
        let sqphbs = sqphis / (1.0 + lvbs / (phi + phi));
        let phibs = sqphbs * sqphbs;
        (phibs, sqphbs, -phibs / (sqphs3 + sqphs3))
    };
    // The short-channel factor.
    let (fshort, dfsdvb) = if model.xj != 0.0 && coeff_dep != 0.0 {
        let wps = coeff_dep * sqphbs;
        let oneoverxj = 1.0 / model.xj;
        let xjonxl = model.xj * oneoverxl;
        let djonxj = model.ld * oneoverxj;
        let wponxj = wps * oneoverxj;
        let wconxj = COEFF0 + COEFF1 * wponxj + COEFF2 * wponxj * wponxj;
        let arga = wconxj + djonxj;
        let argc = wponxj / (1.0 + wponxj);
        let argb = ryu_math::sqrt(1.0 - argc * argc);
        let fshort = 1.0 - xjonxl * (arga * argb - djonxj);
        let dwpdvb = coeff_dep * dsqdvb;
        let dadvb = (COEFF1 + COEFF2 * (wponxj + wponxj)) * dwpdvb * oneoverxj;
        let dbdvb = -argc * argc * (1.0 - argc) * dwpdvb / (argb * wps);
        (fshort, -xjonxl * (dadvb * argb + arga * dbdvb))
    } else {
        (1.0, 0.0)
    };
    // The body effect.
    let gammas = model.gamma * fshort;
    let fbodys = 0.5 * gammas / (sqphbs + sqphbs);
    let fbody = fbodys + narrow / w;
    let onfbdy = 1.0 / (1.0 + fbody);
    let dfbdvb = -fbodys * dsqdvb / sqphbs + fbodys * dfsdvb / fshort;
    let qbonco = gammas * sqphbs + narrow * phibs / w;
    let dqbdvb = gammas * dsqdvb + model.gamma * dfsdvb * sqphbs - narrow / w;
    // The static feedback, and the threshold.
    let vbix = d.vbi - eta * lvds;
    let vth = vbix + qbonco;
    let dvtdvd = -eta;
    let dvtdvb = dqbdvb;
    // Weak and strong inversion joined.
    let mut von = vth;
    let (mut xn, mut dxndvb, mut dvodvd, mut dvodvb) = (1.0, 0.0, 0.0, 0.0);
    if model.nfs != 0.0 {
        let csonco = CHARGE * model.nfs * 1e4 * leff * w / d.oxide;
        let cdonco = qbonco / (phibs + phibs);
        xn = 1.0 + csonco + cdonco;
        von = vth + vt * xn;
        dxndvb = dqbdvb / (phibs + phibs) - qbonco * dsqdvb / (phibs * sqphbs);
        dvodvd = dvtdvd;
        dvodvb = dvtdvb + vt * dxndvb;
    } else if lvgs <= von {
        return Channel {
            von,
            ..Channel::default()
        };
    }
    // The device is on.
    let vgsx = lvgs.max(von);
    // Mobility modulated by the gate.
    let onfg = 1.0 + model.theta * (vgsx - vth);
    let fgate = 1.0 / onfg;
    let us = d.u0 * 1e-4 * fgate;
    let dfgdvg = -model.theta * fgate * fgate;
    let dfgdvd = -dfgdvg * dvtdvd;
    let dfgdvb = -dfgdvg * dvtdvb;
    // The saturation voltage.
    let mut vdsat = (vgsx - vth) * onfbdy;
    let (dvsdvg, dvsdvd, dvsdvb);
    let mut onvdsc = 0.0;
    if model.vmax <= 0.0 {
        dvsdvg = onfbdy;
        dvsdvd = -dvsdvg * dvtdvd;
        dvsdvb = -dvsdvg * dvtdvb - vdsat * dfbdvb * onfbdy;
    } else {
        let vdsc = leff * model.vmax / us;
        onvdsc = 1.0 / vdsc;
        let arga = (vgsx - vth) * onfbdy;
        let argb = ryu_math::sqrt(arga * arga + vdsc * vdsc);
        vdsat = arga + vdsc - argb;
        let dvsdga = (1.0 - arga / argb) * onfbdy;
        dvsdvg = dvsdga - (1.0 - vdsc / argb) * vdsc * dfgdvg * onfg;
        dvsdvd = -dvsdvg * dvtdvd;
        dvsdvb = -dvsdvg * dvtdvb - arga * dvsdga * dfbdvb;
    }
    let mut beta = d.beta;
    let (mut cdrain, mut gm, mut gds, mut gmbs);
    // The current factors in the linear region.
    let vdsx = lvds.min(vdsat);
    if vdsx == 0.0 {
        // vds = 0: no current, the channel's conductance only.
        beta *= fgate;
        gds = beta * (vgsx - vth);
        if model.nfs != 0.0 && lvgs < von {
            gds *= ryu_math::exp((lvgs - von) / (vt * xn));
        }
        return Channel {
            cdrain: 0.0,
            gm: 0.0,
            gds,
            gmbs: 0.0,
            von,
            vdsat,
        };
    }
    let cdo = vgsx - vth - 0.5 * (1.0 + fbody) * vdsx;
    let dcodvb = -dvtdvb - 0.5 * dfbdvb * vdsx;
    // The normalised drain current.
    let cdnorm = cdo * vdsx;
    gm = vdsx;
    gds = if lvds > vdsat {
        -dvtdvd * vdsx
    } else {
        vgsx - vth - (1.0 + fbody + dvtdvd) * vdsx
    };
    gmbs = dcodvb * vdsx;
    // The current without velocity saturation.
    let cd1 = beta * cdnorm;
    beta *= fgate;
    cdrain = beta * cdnorm;
    gm = beta * gm + dfgdvg * cd1;
    gds = beta * gds + dfgdvd * cd1;
    gmbs = beta * gmbs + dfgdvb * cd1;
    // The velocity saturation factor.
    let (mut fdrain, mut dfddvg, mut dfddvd, mut dfddvb) = (0.0, 0.0, 0.0, 0.0);
    if model.vmax > 0.0 {
        fdrain = 1.0 / (1.0 + vdsx * onvdsc);
        let fd2 = fdrain * fdrain;
        let arga = fd2 * vdsx * onvdsc * onfg;
        dfddvg = -dfgdvg * arga;
        dfddvd = if lvds > vdsat {
            -dfgdvd * arga
        } else {
            -dfgdvd * arga - fd2 * onvdsc
        };
        dfddvb = -dfgdvb * arga;
        gm = fdrain * gm + dfddvg * cdrain;
        gds = fdrain * gds + dfddvd * cdrain;
        gmbs = fdrain * gmbs + dfddvb * cdrain;
        cdrain *= fdrain;
    }
    // Channel-length modulation, in saturation.
    if lvds > vdsat {
        let alpha = model.alpha;
        let shortening = if model.vmax <= 0.0 {
            let delxl = ryu_math::sqrt(model.kappa * (lvds - vdsat) * alpha);
            let dldvd = 0.5 * delxl / (lvds - vdsat);
            Some((delxl, dldvd, 0.0, -dldvd, 0.0))
        } else if alpha == 0.0 {
            None
        } else {
            let cdsat = cdrain;
            let gdsat = (cdsat * (1.0 - fdrain) * onvdsc).max(1.0e-12);
            let gdoncd = gdsat / cdsat;
            let gdonfd = gdsat / (1.0 - fdrain);
            let gdonfg = gdsat * onfg;
            let dgdvg = gdoncd * gm - gdonfd * dfddvg + gdonfg * dfgdvg;
            let dgdvd = gdoncd * gds - gdonfd * dfddvd + gdonfg * dfgdvd;
            let dgdvb = gdoncd * gmbs - gdonfd * dfddvb + gdonfg * dfgdvb;
            let emax = cdsat * oneoverxl / gdsat;
            let emoncd = emax / cdsat;
            let emongd = emax / gdsat;
            let demdvg = emoncd * gm - emongd * dgdvg;
            let demdvd = emoncd * gds - emongd * dgdvd;
            let demdvb = emoncd * gmbs - emongd * dgdvb;
            let arga = 0.5 * emax * alpha;
            let argc = model.kappa * alpha;
            let argb = ryu_math::sqrt(arga * arga + argc * (lvds - vdsat));
            let delxl = argb - arga;
            let (dldvd, dldem) = if argb != 0.0 {
                (argc / (argb + argb), 0.5 * (arga / argb - 1.0) * alpha)
            } else {
                (0.0, 0.0)
            };
            Some((
                delxl,
                dldvd,
                dldem * demdvg,
                dldem * demdvd - dldvd,
                dldem * demdvb,
            ))
        };
        if let Some((mut delxl, mut dldvd, mut ddldvg, mut ddldvd, mut ddldvb)) = shortening {
            // Punch-through.
            if delxl > 0.5 * leff {
                delxl = leff - (leff * leff / (4.0 * delxl));
                let arga = 4.0 * (leff - delxl) * (leff - delxl) / (leff * leff);
                ddldvg *= arga;
                ddldvd *= arga;
                ddldvb *= arga;
                dldvd *= arga;
            }
            // The saturation region.
            let dlonxl = delxl * oneoverxl;
            let xlfact = 1.0 / (1.0 - dlonxl);
            cdrain *= xlfact;
            let diddl = cdrain / (leff - delxl);
            gm = gm * xlfact + diddl * ddldvg;
            let gds0 = gds * xlfact + diddl * ddldvd;
            gmbs = gmbs * xlfact + diddl * ddldvb;
            gm += gds0 * dvsdvg;
            gmbs += gds0 * dvsdvb;
            gds = gds0 * dvsdvd + diddl * dldvd;
        }
    }
    // Weak inversion.
    if lvgs < von {
        let onxn = 1.0 / xn;
        let ondvt = onxn / vt;
        let wfact = ryu_math::exp((lvgs - von) * ondvt);
        cdrain *= wfact;
        let gms = gm * wfact;
        let gmw = cdrain * ondvt;
        gm = gmw;
        if lvds > vdsat {
            gm += gms * dvsdvg * wfact;
        }
        gds = gds * wfact + (gms - gmw) * dvodvd;
        gmbs = gmbs * wfact + (gms - gmw) * dvodvb - gmw * (lvgs - von) * onxn * dxndvb;
    }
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
    use crate::dev::junction::{REFTEMP, thermal_voltage};
    use crate::dev::mos::tests::{ROOM, params};
    use crate::dev::{mos::Level, mos1};

    fn model(values: &[(&str, f64)]) -> MosModel {
        let mut v = vec![("level", 3.0)];
        v.extend_from_slice(values);
        let m = MosModel::new("m1", &params("nmos", &v), &ROOM).unwrap();
        assert_eq!(m.level, Level::Three);
        m
    }

    fn dims(m: &MosModel, vbi: f64) -> Dims {
        let (w, leff) = (10e-6, 2e-6);
        Dims {
            beta: m.kp * w / leff,
            oxide: m.cox * w * leff,
            w,
            leff,
            vbi,
            phi: m.phi,
            vt: thermal_voltage(REFTEMP),
            u0: m.u0,
            pb: m.pb,
        }
    }

    fn at(m: &MosModel, d: &Dims, vgs: f64, vds: f64, vbs: f64) -> Channel {
        channel(m, d, Bias { vgs, vds, vbs })
    }

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol * b.abs().max(1e-300)
    }

    /// With `θ = η = δ = vmax = 0`, no `γ`, no `xj` and no `nsub` (so no
    /// channel shortening whatever `κ`), level 3 is level 1 without `λ`,
    /// within 1e-12 relative: `β·(vgst − vds/2)·vds` and `β·vgst²/2`.
    #[test]
    fn level_three_reduces_to_the_square_law() {
        let m = model(&[("vto", 0.7)]);
        let d = dims(&m, 0.7);
        let l1 = MosModel {
            level: Level::One,
            ..m.clone()
        };
        for (vgs, vds) in [(2.0, 0.3), (2.0, 1.0), (2.0, 3.0), (4.0, 5.0), (1.0, 0.1)] {
            let c = at(&m, &d, vgs, vds, 0.0);
            let want = mos1::channel(&l1, &d, Bias { vgs, vds, vbs: 0.0 });
            assert!(
                close(c.cdrain, want.cdrain, 1e-12),
                "{vgs} {vds}: {} {}",
                c.cdrain,
                want.cdrain
            );
            assert!(close(c.gm, want.gm, 1e-12) && close(c.vdsat, want.vdsat, 1e-12));
        }
        assert_eq!(at(&m, &d, 0.6, 1.0, 0.0).cdrain, 0.0);
    }

    /// With `γ`, `θ` and `η` (still no `nsub`, so no shortening): the
    /// threshold `vth = vbi − σ·vds + γ·√(φ − vbs)` with
    /// `σ = η·8.15e-22/(cox·leff³)`, the body factor
    /// `fb = γ/(4·√(φ − vbs))`, the current
    /// `β/(1 + θ·(vgs − vth))·(vgs − vth − (1 + fb)/2·vdsx)·vdsx` with
    /// `vdsx = min(vds, (vgs − vth)/(1 + fb))`. Within 1e-12 relative.
    #[test]
    fn the_threshold_feedback_and_mobility_are_the_semi_empirical_ones() {
        let (gamma, theta, eta) = (0.5, 0.08, 0.6);
        let m = model(&[
            ("vto", 0.7),
            ("gamma", gamma),
            ("theta", theta),
            ("eta", eta),
        ]);
        let vbi = 0.7 - gamma * ryu_math::sqrt(m.phi);
        let d = dims(&m, vbi);
        let sigma = eta * 8.15e-22 / (m.cox * d.leff * d.leff * d.leff);
        for (vgs, vds, vbs) in [(2.0, 0.3, 0.0), (3.0, 4.0, -1.0), (2.5, 1.0, -0.5)] {
            let sq = ryu_math::sqrt(m.phi - vbs);
            let vth = vbi - sigma * vds + gamma * sq;
            let fb = gamma / (4.0 * sq);
            let vdsat = (vgs - vth) / (1.0 + fb);
            let vdsx = vds.min(vdsat);
            let want =
                d.beta / (1.0 + theta * (vgs - vth)) * (vgs - vth - (1.0 + fb) / 2.0 * vdsx) * vdsx;
            let c = at(&m, &d, vgs, vds, vbs);
            assert!(
                close(c.cdrain, want, 1e-12),
                "{vgs} {vds} {vbs}: {} {want}",
                c.cdrain
            );
            assert!(close(c.vdsat, vdsat, 1e-12));
        }
    }

    /// The derivatives against central differences (h = 1e-6 V), within
    /// 1e-6 relative, in the linear region where level 3's own are
    /// exact: `γ`, `θ`, `η`, `δ` and `vmax`.
    #[test]
    fn the_derivatives_are_the_currents() {
        let m = model(&[
            ("vto", 0.7),
            ("gamma", 0.5),
            ("theta", 0.08),
            ("eta", 0.6),
            ("delta", 0.4),
            ("vmax", 1e5),
        ]);
        let d = dims(&m, 0.7 - 0.5 * ryu_math::sqrt(m.phi));
        for (vgs, vds, vbs) in [(3.0, 0.3, -0.5), (4.0, 0.2, -1.0)] {
            let c = at(&m, &d, vgs, vds, vbs);
            assert!(vds < c.vdsat);
            let h = 1e-6;
            let f = |a: f64, b: f64, e: f64| at(&m, &d, a, b, e).cdrain;
            let gm = (f(vgs + h, vds, vbs) - f(vgs - h, vds, vbs)) / (2.0 * h);
            let gds = (f(vgs, vds + h, vbs) - f(vgs, vds - h, vbs)) / (2.0 * h);
            let gmbs = (f(vgs, vds, vbs + h) - f(vgs, vds, vbs - h)) / (2.0 * h);
            assert!(close(c.gm, gm, 1e-6), "gm {} {gm}", c.gm);
            assert!(close(c.gds, gds, 1e-6), "gds {} {gds}", c.gds);
            assert!(close(c.gmbs, gmbs, 1e-6), "gmbs {} {gmbs}", c.gmbs);
        }
    }

    /// `κ` with `nsub` shortens the channel in saturation, raising the
    /// current with `vds`; in weak inversion (`nfs`) the current is
    /// exponential below `von`.
    #[test]
    fn kappa_and_weak_inversion_shape_the_characteristic() {
        let m = model(&[("vto", 0.7), ("nsub", 1e16), ("gamma", 0.5), ("kappa", 0.5)]);
        let d = dims(&m, 0.7 - 0.5 * ryu_math::sqrt(m.phi));
        let (a, b) = (at(&m, &d, 2.0, 3.0, 0.0), at(&m, &d, 2.0, 4.0, 0.0));
        assert!(b.cdrain > a.cdrain && a.gds > 0.0);
        let w = model(&[("vto", 0.7), ("nfs", 1e11)]);
        let d = dims(&w, 0.7);
        let (lo, hi) = (at(&w, &d, 0.5, 1.0, 0.0), at(&w, &d, 0.6, 1.0, 0.0));
        assert!(lo.cdrain > 0.0 && hi.cdrain > lo.cdrain);
        let slope = ryu_math::ln(hi.cdrain / lo.cdrain) / 0.1;
        assert!(slope > 10.0 && slope < 1.0 / d.vt, "{slope}");
    }
}
