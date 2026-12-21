//! The junction diode: SPICE3f5's `DIOtemp`, `DIOload` and `DIOacLoad`
//! (Nagel 1975, §4.2; Vladimirescu, *The SPICE Book*, ch. 3; Massobrio
//! and Antognetti, ch. 1): the exponential with emission coefficient
//! `n`, reverse breakdown fitted to `ibv` at `bv`, a series resistance
//! `rs` (an internal node), diffusion charge `tt·id` and depletion
//! charge with SPICE's `fc` linearisation, all scaled by `area` and by
//! temperature.

use super::junction::{
    Depletion, Temps, any, grading, invalid, junction_at, non_negative, param, pnjlim, positive,
    thermal_voltage, vcrit,
};
use crate::Error;
use crate::circuit::{ModelParams, Node};
use crate::core::{AcLoad, Conv, Device, Init, Load, Mode, Trunc, Var};

/// A diode model's parameters (SPICE3's names and defaults), checked.
#[derive(Clone, Debug, PartialEq)]
pub struct DiodeModel {
    /// Saturation current, A (1e-14).
    pub is: f64,
    /// Emission coefficient (1).
    pub n: f64,
    /// Series resistance, Ω (0).
    pub rs: f64,
    /// Zero-bias junction capacitance, F (`cjo` or `cj0`; 0).
    pub cjo: f64,
    /// Junction potential, V (1).
    pub vj: f64,
    /// Grading coefficient (0.5).
    pub m: f64,
    /// Transit time, s (0).
    pub tt: f64,
    /// Forward-bias depletion coefficient (0.5, at most 0.95 as SPICE3
    /// clamps it).
    pub fc: f64,
    /// Reverse breakdown voltage, V, if any.
    pub bv: Option<f64>,
    /// Current at `bv`, A (1e-3).
    pub ibv: f64,
    /// Activation energy, eV (1.11).
    pub eg: f64,
    /// Saturation current's temperature exponent (3).
    pub xti: f64,
    /// Nominal temperature, K.
    pub tnom: f64,
}

impl DiodeModel {
    /// The model `model` for element `element`; a parameter out of its
    /// range is `Error::Invalid`. `kf` and `af` (noise) are read by no
    /// analysis.
    pub fn new(element: &str, model: &ModelParams, temps: &Temps) -> Result<DiodeModel, Error> {
        let p = |name, default, ok, what| param(element, model, name, default, ok, what);
        let cjo = match model.get("cjo") {
            Some(_) => p("cjo", 0.0, non_negative, "not negative")?,
            None => p("cj0", 0.0, non_negative, "not negative")?,
        };
        let bv = match model.get("bv") {
            Some(_) => Some(p("bv", 0.0, positive, "positive")?),
            None => None,
        };
        Ok(DiodeModel {
            is: p("is", 1e-14, positive, "positive")?,
            n: p("n", 1.0, positive, "positive")?,
            rs: p("rs", 0.0, non_negative, "not negative")?,
            cjo,
            vj: p("vj", 1.0, positive, "positive")?,
            m: p("m", 0.5, grading, "in [0, 1)")?,
            tt: p("tt", 0.0, non_negative, "not negative")?,
            fc: p("fc", 0.5, grading, "in [0, 1)")?.min(0.95),
            bv,
            ibv: p("ibv", 1e-3, positive, "positive")?,
            eg: p("eg", 1.11, positive, "positive")?,
            xti: p("xti", 3.0, any, "finite")?,
            tnom: temps.tnom_of(model),
        })
    }

    /// The saturation current at `t` kelvin, per unit area (SPICE3's
    /// `DIOtSatCur`): `is·exp((T/Tnom − 1)·eg/(n·vt) + xti/n·ln(T/Tnom))`.
    pub fn saturation_at(&self, t: f64) -> f64 {
        let vt = thermal_voltage(t);
        let ratio = t / self.tnom;
        self.is
            * ryu_math::exp(
                (ratio - 1.0) * self.eg / (self.n * vt) + self.xti / self.n * ryu_math::ln(ratio),
            )
    }

    /// The breakdown voltage the exponential is shifted to, so the
    /// current at `−bv` is `ibv` (SPICE3f5's `DIOtemp`): `xbv` from
    /// `ibv = is·(exp((bv − xbv)/vt) − 1 + xbv/vt)` by 25 fixed-point
    /// steps to within SPICE3's default `reltol` of `ibv`. When `ibv` is
    /// below `is·bv/vt` the breakdown is `bv` itself, as SPICE3 takes it.
    /// `None` without a breakdown.
    pub fn breakdown_at(&self, t: f64) -> Option<f64> {
        let bv = self.bv?;
        let vt = thermal_voltage(t);
        let is = self.saturation_at(t);
        let cbv = self.ibv;
        if cbv < is * bv / vt {
            return Some(bv);
        }
        let tol = 1e-3 * cbv;
        let mut xbv = bv - vt * ryu_math::ln(1.0 + cbv / is);
        for _ in 0..25 {
            xbv = bv - vt * ryu_math::ln(cbv / is + 1.0 - xbv / vt);
            let xcbv = is * (ryu_math::exp((bv - xbv) / vt) - 1.0 + xbv / vt);
            if (xcbv - cbv).abs() <= tol {
                break;
            }
        }
        Some(xbv)
    }
}

/// State slots, from the diode's first.
const VD: usize = 0;
const ID: usize = 1;
const GD: usize = 2;
const CAP: usize = 3;
/// The charge, then its current.
const Q: usize = 4;
const STATES: usize = 6;

/// A junction diode from anode `a` to cathode `k`. Six states: its
/// junction voltage, current and conductance (the last iteration's, for
/// limiting and for AC), its small-signal capacitance, and its charge
/// with the charge's current.
#[derive(Clone, Debug)]
pub struct Diode {
    name: String,
    a: Var,
    k: Var,
    /// The junction's anode side: `a` without `rs`, else the internal
    /// node.
    inner: Var,
    /// `area/rs`, or 0 without `rs`.
    gspr: f64,
    /// `is` at the circuit's temperature, times `area`.
    csat: f64,
    /// `n·vt`.
    vte: f64,
    vcrit: f64,
    /// The breakdown voltage the exponential is shifted to.
    xbv: Option<f64>,
    tt: f64,
    depletion: Depletion,
    off: bool,
    ic: Option<f64>,
    uic: bool,
    s: usize,
}

impl Diode {
    /// The diode `name` from `a` to `k`, of `model` scaled by `area` (a
    /// positive multiplier), at `temps`; `off` starts it off, `ic` is its
    /// voltage for a transient with `uic`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        name: &str,
        a: Node,
        k: Node,
        model: &ModelParams,
        area: f64,
        off: bool,
        ic: Option<f64>,
        temps: Temps,
    ) -> Result<Diode, Error> {
        if !(area.is_finite() && area > 0.0) {
            return Err(invalid(name, format!("area {area} must be positive")));
        }
        if ic.is_some_and(|v| !v.is_finite()) {
            return Err(invalid(name, "its ic must be finite".into()));
        }
        let m = DiodeModel::new(name, model, &temps)?;
        let t = temps.temp;
        let vt = thermal_voltage(t);
        let vte = m.n * vt;
        let csat = m.saturation_at(t) * area;
        let (pot, capfact) = junction_at(m.vj, m.m, m.tnom, t);
        Ok(Diode {
            name: name.to_owned(),
            a,
            k,
            inner: a,
            gspr: if m.rs > 0.0 { area / m.rs } else { 0.0 },
            csat,
            vte,
            vcrit: vcrit(vte, csat),
            xbv: m.breakdown_at(t),
            tt: m.tt,
            depletion: Depletion::new(m.cjo * capfact * area, pot, m.m, m.fc),
            off,
            ic,
            uic: false,
            s: 0,
        })
    }

    /// The same diode for a transient that starts from the elements'
    /// initial conditions (`uic`): it starts at its `ic` (0 when none).
    pub fn with_uic(mut self, uic: bool) -> Diode {
        self.uic = uic;
        self
    }

    /// Its junction's critical voltage at the circuit's temperature.
    pub fn critical_voltage(&self) -> f64 {
        self.vcrit
    }

    /// Its saturation current at the circuit's temperature, area
    /// included.
    pub fn saturation_current(&self) -> f64 {
        self.csat
    }

    fn has_charge(&self) -> bool {
        self.tt != 0.0 || self.depletion.cz != 0.0
    }

    /// The junction voltage this iteration evaluates at, and whether
    /// limiting changed it.
    fn junction_voltage(&self, ctx: &Load) -> (f64, bool) {
        match ctx.init {
            Init::Junction if ctx.mode == Mode::TranOp && self.uic => {
                (self.ic.unwrap_or(0.0), false)
            }
            Init::Junction if self.off => (0.0, false),
            Init::Junction => (self.vcrit, false),
            Init::Fix if self.off => (0.0, false),
            _ => {
                let vd = ctx.vd(self.inner, self.k);
                let old = ctx.state0[self.s + VD];
                match self.xbv {
                    Some(xbv) if vd < (-xbv + 10.0 * self.vte).min(0.0) => {
                        let (v, lim) = pnjlim(-(vd + xbv), -(old + xbv), self.vte, self.vcrit);
                        (-(v + xbv), lim)
                    }
                    _ => pnjlim(vd, old, self.vte, self.vcrit),
                }
            }
        }
    }

    /// The junction's current and conductance at `vd`, gmin across it
    /// (SPICE3's three regions: forward and slightly reverse, reverse
    /// to the breakdown, breakdown).
    fn current(&self, vd: f64, gmin: f64) -> (f64, f64) {
        let (csat, vte) = (self.csat, self.vte);
        if vd >= -3.0 * vte {
            let evd = ryu_math::exp(vd / vte);
            (csat * (evd - 1.0) + gmin * vd, csat * evd / vte + gmin)
        } else if self.xbv.is_none_or(|xbv| vd >= -xbv) {
            let arg = 3.0 * vte / (vd * std::f64::consts::E);
            let arg = arg * arg * arg;
            (
                -csat * (1.0 + arg) + gmin * vd,
                csat * 3.0 * arg / vd + gmin,
            )
        } else {
            let xbv = self.xbv.unwrap_or(0.0);
            let evrev = ryu_math::exp(-(xbv + vd) / self.vte);
            (-csat * evrev + gmin * vd, csat * evrev / vte + gmin)
        }
    }
}

impl Device for Diode {
    fn name(&self) -> &str {
        &self.name
    }

    fn internal_nodes(&self) -> Vec<&'static str> {
        if self.gspr > 0.0 {
            vec!["internal"]
        } else {
            Vec::new()
        }
    }

    fn set_internal_nodes(&mut self, first: Var) {
        self.inner = first;
    }

    fn states(&self) -> usize {
        STATES
    }

    fn set_states(&mut self, first: usize) {
        self.s = first;
    }

    fn load(&self, ctx: &mut Load) {
        let s = self.s;
        let (vd, limited) = self.junction_voltage(ctx);
        if limited {
            ctx.unconverged(&self.name);
        }
        let (mut cd, mut gd) = self.current(vd, ctx.gmin);
        // The charge: diffusion and depletion. Its capacitance is kept
        // for AC; outside a transient the charge is stored so a
        // transient starts from it, with no current.
        let (qdep, cdep) = self.depletion.at(vd);
        let q = self.tt * cd + qdep;
        let capd = self.tt * gd + cdep;
        ctx.state0[s + CAP] = capd;
        ctx.state0[s + Q] = q;
        if ctx.mode == Mode::Tran {
            let (geq, _) = ctx.integrate(s + Q, capd);
            gd += geq;
            cd += ctx.state0[s + Q + 1];
        } else {
            ctx.state0[s + Q + 1] = 0.0;
        }
        ctx.state0[s + VD] = vd;
        ctx.state0[s + ID] = cd;
        ctx.state0[s + GD] = gd;
        if self.gspr > 0.0 {
            ctx.conductance(self.a, self.inner, self.gspr);
        }
        ctx.conductance(self.inner, self.k, gd);
        ctx.current(self.inner, self.k, cd - gd * vd);
    }

    fn ac_load(&self, ctx: &mut AcLoad) {
        let gd = ctx.state0[self.s + GD];
        let cap = ctx.state0[self.s + CAP];
        if self.gspr > 0.0 {
            ctx.admittance(self.a, self.inner, self.gspr, 0.0);
        }
        ctx.admittance(self.inner, self.k, gd, cap);
    }

    /// `DIOconvTest`'s comparison, at the new solution: the junction's
    /// current there against the one its last linearisation predicts,
    /// `cd(VD) + gd(VD)·(vd − VD)` (the charge's current, linear in the
    /// companion, is left out of both).
    fn conv_test(&self, ctx: &Conv) -> bool {
        let old = ctx.state0[self.s + VD];
        let vd = ctx.vd(self.inner, self.k);
        let (c0, g0) = self.current(old, ctx.gmin);
        let (c, _) = self.current(vd, ctx.gmin);
        ctx.current(c0 + g0 * (vd - old), c)
    }

    fn trunc(&self, ctx: &Trunc) -> f64 {
        if self.has_charge() {
            ctx.terr(self.s + Q)
        } else {
            f64::INFINITY
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dev::junction::REFTEMP;

    fn model(values: &[(&str, f64)]) -> ModelParams {
        ModelParams {
            name: "dm".into(),
            kind: "d".into(),
            values: values.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            line: 7,
        }
    }

    const ROOM: Temps = Temps {
        temp: REFTEMP,
        tnom: REFTEMP,
    };

    #[test]
    fn spice3s_defaults_apply() {
        let m = DiodeModel::new("d1", &model(&[]), &ROOM).unwrap();
        assert_eq!(
            (m.is, m.n, m.rs, m.cjo, m.vj, m.m),
            (1e-14, 1.0, 0.0, 0.0, 1.0, 0.5)
        );
        assert_eq!(
            (m.tt, m.fc, m.bv, m.ibv, m.eg, m.xti),
            (0.0, 0.5, None, 1e-3, 1.11, 3.0)
        );
        // cj0 is cjo's other spelling; fc is clamped to 0.95.
        let m = DiodeModel::new("d1", &model(&[("cj0", 2e-12), ("fc", 0.99)]), &ROOM).unwrap();
        assert_eq!((m.cjo, m.fc), (2e-12, 0.95));
    }

    #[test]
    fn a_zero_saturation_current_is_invalid() {
        let e = DiodeModel::new("d1", &model(&[("is", 0.0)]), &ROOM).unwrap_err();
        assert_eq!(
            e,
            Error::Invalid {
                element: "d1".into(),
                message: "model dm's is = 0 must be positive".into()
            }
        );
        assert!(DiodeModel::new("d1", &model(&[("m", 1.0)]), &ROOM).is_err());
    }

    /// `is(T)` against SPICE3's formula written out, within 1e-15
    /// relative (the same operations in another order). It grows about
    /// fourfold in 10 K (`3/T + eg/(k·T²)` ≈ 0.15 per kelvin), so the
    /// current at a fixed forward voltage of 0.6 V, `is·e^(v/vt)`,
    /// roughly doubles every 10 K, as a silicon diode's does.
    #[test]
    fn the_forward_current_doubles_about_every_ten_kelvin() {
        let m = DiodeModel::new("d1", &model(&[]), &ROOM).unwrap();
        let t = REFTEMP + 10.0;
        let vt = thermal_voltage(t);
        let want = 1e-14
            * ryu_math::exp((t / REFTEMP - 1.0) * 1.11 / vt + 3.0 * ryu_math::ln(t / REFTEMP));
        let got = m.saturation_at(t);
        assert!((got - want).abs() < 1e-15 * want, "{got} {want}");
        assert_eq!(m.saturation_at(REFTEMP), 1e-14);
        let at = |t: f64| m.saturation_at(t) * ryu_math::exp(0.6 / thermal_voltage(t));
        let ratio = at(t) / at(REFTEMP);
        assert!((1.8..2.4).contains(&ratio), "{ratio}");
    }

    /// The fitted breakdown gives `ibv` at `−bv` within SPICE3's
    /// default `reltol` (1e-3), the fit's own tolerance.
    #[test]
    fn the_breakdown_is_fitted_to_its_current() {
        let m = DiodeModel::new("d1", &model(&[("bv", 5.0), ("ibv", 1e-3)]), &ROOM).unwrap();
        let xbv = m.breakdown_at(REFTEMP).unwrap();
        let vt = thermal_voltage(REFTEMP);
        let i = 1e-14 * (ryu_math::exp((5.0 - xbv) / vt) - 1.0 + xbv / vt);
        assert!((i - 1e-3).abs() <= 1e-6, "{i}");
        assert!(xbv < 5.0 && xbv > 4.0, "{xbv}");
    }
    /// `DIOconvTest`'s comparison, worked by hand. The junction is
    /// linearised at 0.65 V. Its current's error at `0.65 + Δ` is about
    /// `(Δ/vt)²/2` of it, so 0.5 mV is 1.9e-4 (passes reltol 1e-3) and
    /// 2 mV is 2.8e-3 (fails); at the same voltage the prediction is
    /// exact.
    #[test]
    fn the_current_test_compares_with_the_linearisation() {
        use crate::dev::testing::{conv, settle};
        let d = Diode::new("d1", 1, 0, &model(&[]), 1.0, false, None, ROOM).unwrap();
        let states = settle(&d, &[0.0, 0.65]);
        assert_eq!(states[VD], 0.65);
        assert!(conv(&d, &[0.0, 0.65], &states));
        assert!(conv(&d, &[0.0, 0.6505], &states));
        assert!(!conv(&d, &[0.0, 0.652], &states));
        assert!(!conv(&d, &[0.0, 0.648], &states));
    }
}
