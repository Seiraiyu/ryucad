//! Level 2, Grove-Frohman with the bulk charge (SPICE3f5's `MOS2load`,
//! after Meyer's SPICE2 `MOSEQ2`; Vladimirescu, *The SPICE Book*, §4.3;
//! Massobrio and Antognetti, §4.3): the current
//! `β·((vgs − vbin − η·vds/2)·vds − 2/3·γ·((φ − vbs + vds)^1.5 − (φ − vbs)^1.5))`,
//! the short-channel `γ` from the junction depth `xj`, the narrow
//! channel's `δ`, mobility degraded above `ucrit` by `uexp`, the
//! saturation voltage by Grove-Frohman or, with `vmax`, by Baum's
//! scattering-limited velocity (the roots of a quartic), the channel
//! shortened in saturation (`λ`, or from `nsub` when `λ` isn't given),
//! limited at punch-through, and weak inversion below `von` when `nfs`
//! is given. The equations, their order and their branches are
//! `MOS2load`'s; where SPICE3f5 reads a value left from an earlier
//! iteration (a weak-inversion point with `vdsat ≤ 0` above the
//! threshold without the `nfs` term) this gives the cut-off answer,
//! and a quartic root that is NaN is never taken as valid.

use super::junction::{CHARGE, EPSSIL};
use super::mos::{Bias, Channel, Dims, MosModel};

/// The channel in normal mode (`b.vds ≥ 0`).
pub fn channel(model: &MosModel, d: &Dims, b: Bias) -> Channel {
    let (lvgs, lvds, lvbs) = (b.vgs, b.vds, b.vbs);
    let (phi, vt, leff, oxide) = (d.phi, d.vt, d.leff, d.oxide);
    let (gamma, xd, xj, nfs) = (model.gamma, model.xd, model.xj, model.nfs);
    let sphi = ryu_math::sqrt(phi);
    let sphi3 = phi * sphi;
    // √(φ − vbs) at the source, and at the drain, with their derivatives
    // in vbs (continued smoothly for a forward-biased source).
    let (sarg, dsrgdb, d2sdb2) = if lvbs <= 0.0 {
        let sarg = ryu_math::sqrt(phi - lvbs);
        let dsrgdb = -0.5 / sarg;
        (sarg, dsrgdb, 0.5 * dsrgdb / sarg)
    } else {
        let sarg = sphi / (1.0 + 0.5 * lvbs / phi);
        let tmp = sarg / sphi3;
        let dsrgdb = -0.5 * sarg * tmp;
        (sarg, dsrgdb, -dsrgdb * tmp)
    };
    let (mut barg, dbrgdb, d2bdb2) = if lvbs - lvds <= 0.0 {
        let barg = ryu_math::sqrt(phi - lvbs + lvds);
        let dbrgdb = -0.5 / barg;
        (barg, dbrgdb, 0.5 * dbrgdb / barg)
    } else {
        let barg = sphi / (1.0 + 0.5 * (lvbs - lvds) / phi);
        let tmp = barg / sphi3;
        let dbrgdb = -0.5 * barg * tmp;
        (barg, dbrgdb, -dbrgdb * tmp)
    };

    // The threshold: the narrow-channel factor, and the short channel's
    // γ when there is a junction depth.
    let factor = 0.125 * model.delta * 2.0 * std::f64::consts::PI * EPSSIL / oxide * leff;
    let eta = 1.0 + factor;
    let vbin = d.vbi + factor * (phi - lvbs);
    let (gamasd, dgddvb, dgdvds, dgddb2) = if gamma > 0.0 || model.nsub > 0.0 {
        let xwd = xd * barg;
        let xws = xd * sarg;
        let (mut argss, mut argsd, mut dbargs, mut dbargd) = (0.0, 0.0, 0.0, 0.0);
        let (mut dgdvds, mut dgddb2) = (0.0, 0.0);
        let (mut args, mut argd, mut argxs, mut argxd) = (0.0, 0.0, 0.0, 0.0);
        if xj > 0.0 {
            let tmp = 2.0 / xj;
            argxs = 1.0 + xws * tmp;
            argxd = 1.0 + xwd * tmp;
            args = ryu_math::sqrt(argxs);
            argd = ryu_math::sqrt(argxd);
            let tmp = 0.5 * xj / leff;
            argss = tmp * (args - 1.0);
            argsd = tmp * (argd - 1.0);
        }
        let gamasd = gamma * (1.0 - argss - argsd);
        let dbxwd = xd * dbrgdb;
        let dbxws = xd * dsrgdb;
        if xj > 0.0 {
            let tmp = 0.5 / leff;
            dbargs = tmp * dbxws / args;
            dbargd = tmp * dbxwd / argd;
            let dasdb2 = -xd * (d2sdb2 + dsrgdb * dsrgdb * xd / (xj * argxs)) / (leff * args);
            let daddb2 = -xd * (d2bdb2 + dbrgdb * dbrgdb * xd / (xj * argxd)) / (leff * argd);
            dgddb2 = -0.5 * gamma * (dasdb2 + daddb2);
        }
        let dgddvb = -gamma * (dbargs + dbargd);
        if xj > 0.0 {
            let ddxwd = -dbxwd;
            dgdvds = -gamma * 0.5 * ddxwd / (leff * argd);
        }
        (gamasd, dgddvb, dgdvds, dgddb2)
    } else {
        (gamma, 0.0, 0.0, 0.0)
    };
    let mut von = vbin + gamasd * sarg;
    let mut vdsat = 0.0;
    let cutoff = |von: f64, vdsat: f64, gds: f64| Channel {
        cdrain: 0.0,
        gm: 0.0,
        gds,
        gmbs: 0.0,
        von,
        vdsat,
    };
    let weak = nfs != 0.0 && oxide != 0.0;
    let (mut xn, mut argg) = (1.0, 0.0);
    let vgst;
    if weak {
        let cfs = CHARGE * nfs * 1e4;
        let cdonco = -(gamasd * dsrgdb + dgddvb * sarg) + factor;
        xn = 1.0 + cfs / oxide * d.w * leff + cdonco;
        let tmp = vt * xn;
        von += tmp;
        argg = 1.0 / tmp;
        vgst = lvgs - von;
    } else {
        vgst = lvgs - von;
        if lvgs <= von {
            return cutoff(von, vdsat, 0.0);
        }
    }

    let sarg3 = sarg * sarg * sarg;
    let sbiarg = ryu_math::sqrt(d.pb);
    let mut gammad = gamasd;
    let mut dgdvbs = dgddvb;
    let mut body = barg * barg * barg - sarg3;
    let mut gdbdv = 2.0 * gammad * (barg * barg * dbrgdb - sarg * sarg * dsrgdb);
    let mut dodvbs = -factor + dgdvbs * sarg + gammad * dsrgdb;
    let (mut dxndvb, mut dxndvd, mut dodvds) = (0.0, 0.0, 0.0);
    if weak {
        dxndvb = 2.0 * dgdvbs * dsrgdb + gammad * d2sdb2 + dgddb2 * sarg;
        dodvbs += vt * dxndvb;
        dxndvd = dgdvds * dsrgdb;
        dodvds = dgdvds * sarg + vt * dxndvd;
    }

    // The effective mobility, degraded above the critical field.
    let udenom = vgst;
    let tmp = model.ucrit * 100.0 * EPSSIL / model.cox;
    let (ufact, ueff, dudvgs, dudvds, dudvbs) = if oxide > 0.0 && udenom > tmp {
        let ufact = ryu_math::exp(model.uexp * ryu_math::ln(tmp / udenom));
        (
            ufact,
            d.u0 * 1e-4 * ufact,
            -ufact * model.uexp / udenom,
            0.0,
            model.uexp * ufact * dodvbs / vgst,
        )
    } else {
        (1.0, d.u0 * 1e-4, 0.0, 0.0, 0.0)
    };

    // The saturation voltage, Grove-Frohman's.
    let mut vgsx = lvgs;
    gammad = gamasd / eta;
    dgdvbs = dgddvb;
    if weak {
        vgsx = lvgs.max(von);
    }
    let (mut dsdvgs, mut dsdvbs);
    if gammad > 0.0 {
        let gammd2 = gammad * gammad;
        let argv = (vgsx - vbin) / eta + phi - lvbs;
        if argv <= 0.0 {
            vdsat = 0.0;
            dsdvgs = 0.0;
            dsdvbs = 0.0;
        } else {
            let arg = ryu_math::sqrt(1.0 + 4.0 * argv / gammd2);
            vdsat = ((vgsx - vbin) / eta + gammd2 * (1.0 - arg) / 2.0).max(0.0);
            dsdvgs = (1.0 - 1.0 / arg) / eta;
            dsdvbs = (gammad * (1.0 - arg) + 2.0 * argv / (gammad * arg)) / eta * dgdvbs
                + 1.0 / arg
                + factor * dsdvgs;
        }
    } else {
        vdsat = ((vgsx - vbin) / eta).max(0.0);
        dsdvgs = 1.0;
        dsdvbs = 0.0;
    }
    if model.vmax > 0.0 {
        // Baum's scattering-limited velocity: vdsat from the least
        // positive root of a quartic, by Ferrari's method.
        let v1 = (vgsx - vbin) / eta + phi - lvbs;
        let v2 = phi - lvbs;
        let xv = model.vmax * leff / ueff;
        let a1 = gammad / 0.75;
        let b1 = -2.0 * (v1 + xv);
        let c1 = -2.0 * gammad * xv;
        let d1 = 2.0 * v1 * (v2 + xv) - v2 * v2 - 4.0 / 3.0 * gammad * sarg3;
        let a = -b1;
        let b = a1 * c1 - 4.0 * d1;
        let c = -d1 * (a1 * a1 - 4.0 * b1) - c1 * c1;
        let r = -a * a / 3.0 + b;
        let s = 2.0 * a * a * a / 27.0 - a * b / 3.0 + c;
        let r3 = r * r * r;
        let s2 = s * s;
        let p = s2 / 4.0 + r3 / 27.0;
        let p0 = p.abs();
        let p2 = ryu_math::sqrt(p0);
        let y3 = if p < 0.0 {
            let ro = ryu_math::sqrt(s2 / 4.0 + p0);
            let ro = ryu_math::exp(ryu_math::ln(ro) / 3.0);
            let fi = ryu_math::atan2(-2.0 * p2 / s, 1.0);
            2.0 * ro * ryu_math::cos(fi / 3.0) - a / 3.0
        } else {
            let p3 = ryu_math::exp(ryu_math::ln((-s / 2.0 + p2).abs()) / 3.0);
            let p4 = ryu_math::exp(ryu_math::ln((-s / 2.0 - p2).abs()) / 3.0);
            p3 + p4 - a / 3.0
        };
        let a3 = ryu_math::sqrt(a1 * a1 / 4.0 - b1 + y3);
        let b3 = ryu_math::sqrt(y3 * y3 / 4.0 - d1);
        const SIG1: [f64; 4] = [1.0, -1.0, 1.0, -1.0];
        const SIG2: [f64; 4] = [1.0, 1.0, -1.0, -1.0];
        let mut x4 = [0.0f64; 8];
        let mut iknt = 0;
        for i in 0..4 {
            let a4 = a1 / 2.0 + SIG1[i] * a3;
            let b4 = y3 / 2.0 + SIG2[i] * b3;
            let delta4 = a4 * a4 / 4.0 - b4;
            if delta4 < 0.0 {
                continue;
            }
            let tmp = ryu_math::sqrt(delta4);
            x4[iknt] = -a4 / 2.0 + tmp;
            x4[iknt + 1] = -a4 / 2.0 - tmp;
            iknt += 2;
        }
        let mut jknt = 0;
        let mut xvalid = 0.0;
        for &x in &x4[..iknt] {
            // NaN fails both tests.
            if x.is_nan() || x <= 0.0 {
                continue;
            }
            let poly4 = x * x * x * x + a1 * x * x * x + b1 * x * x + c1 * x + d1;
            if poly4.is_nan() || poly4.abs() > 1.0e-6 {
                continue;
            }
            jknt += 1;
            if jknt <= 1 || x <= xvalid {
                xvalid = x;
            }
        }
        if jknt > 0 {
            vdsat = xvalid * xvalid - v2;
        }
    }

    // The effective channel length and its derivatives.
    let mut xlamda = model.lambda;
    let (mut bsarg, mut bodys, mut gdbdvs) = (0.0, 0.0, 0.0);
    let (mut dldvgs, mut dldvds, mut dldvbs) = (0.0, 0.0, 0.0);
    if lvds != 0.0 {
        gammad = gamasd;
        let dbsrdb = if lvbs - vdsat <= 0.0 {
            bsarg = ryu_math::sqrt(vdsat + phi - lvbs);
            -0.5 / bsarg
        } else {
            bsarg = sphi / (1.0 + 0.5 * (lvbs - vdsat) / phi);
            -0.5 * bsarg * bsarg / sphi3
        };
        bodys = bsarg * bsarg * bsarg - sarg3;
        gdbdvs = 2.0 * gammad * (bsarg * bsarg * dbsrdb - sarg * sarg * dsrgdb);
        let shortens = model.nsub != 0.0 && xlamda <= 0.0;
        let mut dldsat = None;
        if model.vmax <= 0.0 {
            if shortens {
                let argv = (lvds - vdsat) / 4.0;
                let sargv = ryu_math::sqrt(1.0 + argv * argv);
                let arg = ryu_math::sqrt(argv + sargv);
                let xlfact = xd / (leff * lvds);
                xlamda = xlfact * arg;
                dldsat = Some(lvds * xlamda / (8.0 * sargv));
            }
        } else {
            let argv = (vgsx - vbin) / eta - vdsat;
            let xdv = xd / ryu_math::sqrt(model.neff);
            let xlv = model.vmax * xdv / (2.0 * ueff);
            let vqchan = argv - gammad * bsarg;
            let dqdsat = -1.0 + gammad * dbsrdb;
            let vl = model.vmax * leff;
            let dfunds = vl * dqdsat - ueff * vqchan;
            let dfundg = (vl - ueff * vdsat) / eta;
            let dfundb =
                -vl * (1.0 + dqdsat - factor / eta) + ueff * (gdbdvs - dgdvbs * bodys / 1.5) / eta;
            dsdvgs = -dfundg / dfunds;
            dsdvbs = -dfundb / dfunds;
            if shortens {
                let argv = (lvds - vdsat).max(0.0);
                let xls = ryu_math::sqrt(xlv * xlv + argv);
                let xlfact = xdv / (leff * lvds);
                xlamda = xlfact * (xls - xlv);
                dldsat = Some(xdv / (2.0 * xls) / leff);
            }
        }
        if let Some(dldsat) = dldsat {
            dldvgs = dldsat * dsdvgs;
            dldvds = -xlamda + dldsat;
            dldvbs = dldsat * dsdvbs;
        }
    }

    // The channel shortening, limited at punch-through.
    let mut xwb = xd * sbiarg;
    let xld = leff - xwb;
    let mut clfact = 1.0 - xlamda * lvds;
    dldvds = -xlamda - dldvds;
    let mut xleff = leff * clfact;
    let deltal = xlamda * lvds * leff;
    if model.nsub == 0.0 {
        xwb = 0.25e-6;
    }
    if xleff < xwb {
        xleff = xwb / (1.0 + (deltal - xld) / xwb);
        clfact = xleff / leff;
        let dfact = xleff * xleff / (xwb * xwb);
        dldvgs *= dfact;
        dldvds *= dfact;
        dldvbs *= dfact;
    }

    // The effective β, and the regions.
    let beta1 = d.beta * ufact / clfact;
    gammad = gamasd;
    dgdvbs = dgddvb;
    if lvds <= 1.0e-10 {
        let gds = if lvgs <= von {
            if weak {
                beta1 * (von - vbin - gammad * sarg) * ryu_math::exp(argg * (lvgs - von))
            } else {
                0.0
            }
        } else {
            beta1 * (lvgs - vbin - gammad * sarg)
        };
        return cutoff(von, vdsat, gds);
    }
    let (cdrain, gm, gds, gmbs);
    if lvgs <= von {
        // Weak inversion.
        if vdsat <= 0.0 {
            return cutoff(von, vdsat, 0.0);
        }
        let vdson = vdsat.min(lvds);
        if lvds > vdsat {
            barg = bsarg;
            body = bodys;
            gdbdv = gdbdvs;
        }
        let cdson = beta1 * ((von - vbin - eta * vdson * 0.5) * vdson - gammad * body / 1.5);
        let didvds = beta1 * (von - vbin - eta * vdson - gammad * barg);
        let mut gdson = -cdson * dldvds / clfact - beta1 * dgdvds * body / 1.5;
        if lvds < vdsat {
            gdson += didvds;
        }
        let mut gbson = -cdson * dldvbs / clfact
            + beta1 * (dodvbs * vdson + factor * vdson - dgdvbs * body / 1.5 - gdbdv);
        if lvds > vdsat {
            gbson += didvds * dsdvbs;
        }
        let expg = ryu_math::exp(argg * (lvgs - von));
        cdrain = cdson * expg;
        let gmw = cdrain * argg;
        let mut g = gmw;
        if lvds > vdsat {
            g = gmw + didvds * dsdvgs * expg;
        }
        gm = g;
        let tmp = gmw * (lvgs - von) / xn;
        gds = gdson * expg - gm * dodvds - tmp * dxndvd;
        gmbs = gbson * expg - gm * dodvbs - tmp * dxndvb;
    } else if lvds <= vdsat {
        // Linear.
        cdrain = beta1 * ((lvgs - vbin - eta * lvds / 2.0) * lvds - gammad * body / 1.5);
        gm = cdrain * (dudvgs / ufact - dldvgs / clfact) + beta1 * lvds;
        gds = cdrain * (dudvds / ufact - dldvds / clfact)
            + beta1 * (lvgs - vbin - eta * lvds - gammad * barg - dgdvds * body / 1.5);
        gmbs = cdrain * (dudvbs / ufact - dldvbs / clfact)
            - beta1 * (gdbdv + dgdvbs * body / 1.5 - factor * lvds);
    } else {
        // Saturation.
        cdrain = beta1 * ((lvgs - vbin - eta * vdsat / 2.0) * vdsat - gammad * bodys / 1.5);
        gm = cdrain * (dudvgs / ufact - dldvgs / clfact)
            + beta1 * vdsat
            + beta1 * (lvgs - vbin - eta * vdsat - gammad * bsarg) * dsdvgs;
        gds = -cdrain * dldvds / clfact - beta1 * dgdvds * bodys / 1.5;
        gmbs = cdrain * (dudvbs / ufact - dldvbs / clfact)
            - beta1 * (gdbdvs + dgdvbs * bodys / 1.5 - factor * vdsat)
            + beta1 * (lvgs - vbin - eta * vdsat - gammad * bsarg) * dsdvbs;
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
    use crate::dev::junction::REFTEMP;
    use crate::dev::mos::tests::{ROOM, params};
    use crate::dev::{mos::Level, mos1};

    fn model(values: &[(&str, f64)]) -> MosModel {
        let mut v = vec![("level", 2.0)];
        v.extend_from_slice(values);
        let m = MosModel::new("m1", &params("nmos", &v), &ROOM).unwrap();
        assert_eq!(m.level, Level::Two);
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
            vt: crate::dev::junction::thermal_voltage(REFTEMP),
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

    /// With no body effect, no narrowing, no mobility degradation, no
    /// velocity saturation and `λ = 0`, level 2 is level 1 without `λ`:
    /// `β·(vgst − vds/2)·vds` below saturation and `β·vgst²/2` above,
    /// within 1e-12 relative (the same algebra in another order).
    #[test]
    fn level_two_reduces_to_the_square_law() {
        let m = model(&[("vto", 0.8)]);
        let d = dims(&m, 0.8);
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
            assert!(close(c.gm, want.gm, 1e-12) && close(c.gds, want.gds, 1e-12));
            assert!(close(c.vdsat, want.vdsat, 1e-12));
        }
        assert_eq!(at(&m, &d, 0.7, 1.0, 0.0).cdrain, 0.0);
    }

    /// Level 2's `λ` shortens the channel: `β·vgst²/2/(1 − λ·vds)` in
    /// saturation, within 1e-12 relative.
    #[test]
    fn lambda_divides_by_the_shortened_channel() {
        let m = model(&[("vto", 0.8), ("lambda", 0.05)]);
        let d = dims(&m, 0.8);
        let c = at(&m, &d, 2.0, 4.0, 0.0);
        let want = d.beta * 1.2 * 1.2 / 2.0 / (1.0 - 0.05 * 4.0);
        assert!(close(c.cdrain, want, 1e-12), "{} {want}", c.cdrain);
    }

    /// With `γ` (and no `xj`) the bulk charge enters as Grove-Frohman
    /// wrote it: below saturation `β·((vgs − vbi − vds/2)·vds −
    /// 2/3·γ·((φ − vbs + vds)^1.5 − (φ − vbs)^1.5))` with the
    /// threshold's `vbi = vto − γ·√φ`; the saturation voltage
    /// `vgs − vbi + γ²/2·(1 − √(1 + 4(vgs − vbi + φ − vbs)/γ²))`, and the
    /// current there the same expression at `vdsat`. Within 1e-12
    /// relative.
    #[test]
    fn the_bulk_charge_is_grove_frohmans() {
        let (gamma, phi) = (0.5, 0.7);
        let m = model(&[("vto", 0.8), ("gamma", gamma), ("phi", phi)]);
        let vbi = 0.8 - gamma * ryu_math::sqrt(phi);
        let d = dims(&m, vbi);
        let p15 = |x: f64| x * ryu_math::sqrt(x);
        let current = |vgs: f64, vds: f64, vbs: f64| {
            d.beta
                * ((vgs - vbi - vds / 2.0) * vds
                    - 2.0 / 3.0 * gamma * (p15(phi - vbs + vds) - p15(phi - vbs)))
        };
        for (vgs, vds, vbs) in [(2.0, 0.2, 0.0), (3.0, 0.5, -1.0), (2.5, 0.1, -2.0)] {
            let c = at(&m, &d, vgs, vds, vbs);
            assert!(vds < c.vdsat);
            let want = current(vgs, vds, vbs);
            assert!(close(c.cdrain, want, 1e-12), "{} {want}", c.cdrain);
        }
        let (vgs, vbs) = (3.0, -1.0);
        let g2 = gamma * gamma;
        let vdsat =
            vgs - vbi + g2 / 2.0 * (1.0 - ryu_math::sqrt(1.0 + 4.0 * (vgs - vbi + phi - vbs) / g2));
        let c = at(&m, &d, vgs, 4.0, vbs);
        assert!(close(c.vdsat, vdsat, 1e-12), "{} {vdsat}", c.vdsat);
        assert!(close(c.cdrain, current(vgs, vdsat, vbs), 1e-12));
    }

    /// The derivatives against central differences (h = 1e-6 V, error
    /// O(h²·I''') and rounding ~1e-9 relative), within 1e-6 relative,
    /// where level 2's own are exact: body effect, `λ` and mobility
    /// degradation by `uexp` in the linear region.
    #[test]
    fn the_derivatives_are_the_currents() {
        let m = model(&[
            ("vto", 0.8),
            ("gamma", 0.4),
            ("lambda", 0.02),
            ("uexp", 0.1),
            ("ucrit", 2e4),
        ]);
        let d = dims(&m, 0.8 - 0.4 * ryu_math::sqrt(m.phi));
        for (vgs, vds, vbs) in [(3.0, 0.4, -0.5), (4.0, 0.2, -1.0)] {
            let c = at(&m, &d, vgs, vds, vbs);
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

    /// Baum's velocity saturation lowers the saturation voltage below
    /// Grove-Frohman's, and the current with it.
    #[test]
    fn velocity_saturation_lowers_vdsat() {
        let plain = model(&[("vto", 0.8), ("gamma", 0.4), ("nsub", 1e16)]);
        let fast = model(&[("vto", 0.8), ("gamma", 0.4), ("nsub", 1e16), ("vmax", 5e4)]);
        let d = dims(&plain, 0.8 - 0.4 * ryu_math::sqrt(plain.phi));
        let (a, b) = (at(&plain, &d, 4.0, 5.0, 0.0), at(&fast, &d, 4.0, 5.0, 0.0));
        assert!(
            b.vdsat > 0.0 && b.vdsat < a.vdsat,
            "{} {}",
            b.vdsat,
            a.vdsat
        );
        assert!(b.cdrain > 0.0 && b.cdrain < a.cdrain);
    }
}
