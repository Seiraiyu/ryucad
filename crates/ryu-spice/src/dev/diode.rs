//! The junction diode: SPICE3f5's `DIOtemp`, `DIOload` and `DIOacLoad`
//! (Nagel 1975, §4.2; Vladimirescu, *The SPICE Book*, ch. 3; Massobrio
//! and Antognetti, ch. 1): the exponential with emission coefficient
//! `n`, reverse breakdown fitted to `ibv` at `bv`, a series resistance
//! `rs` (an internal node), diffusion charge `tt·id` and depletion
//! charge with SPICE's `fc` linearisation, all scaled by `area` and by
//! temperature.

use super::junction::{Temps, any, grading, non_negative, param, positive, thermal_voltage};
use crate::Error;
use crate::circuit::ModelParams;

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
}
