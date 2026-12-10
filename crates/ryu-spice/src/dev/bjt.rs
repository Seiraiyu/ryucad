//! The bipolar transistor, Gummel-Poon: SPICE3f5's `BJTtemp`, `BJTload`
//! and `BJTacLoad` (Gummel and Poon 1970; Nagel 1975, §4.3; Massobrio
//! and Antognetti, ch. 2; Vladimirescu, *The SPICE Book*, ch. 3). The
//! transport current `(ibe − ibc)/qb` with the base charge `qb` from the
//! Early voltages and the knee currents, the non-ideal base currents
//! `ise`/`isc`, base, collector and emitter resistances as internal
//! nodes (the base's modulated by `irb`/`rbm`), the diffusion charges
//! with `xtf`/`vtf`/`itf`, depletion charges split by `xcjc` between the
//! inner and the outer base, and the substrate junction.

use super::junction::{
    Temps, any, grading, junction_at, non_negative, param, positive, thermal_voltage,
};
use crate::Error;
use crate::circuit::ModelParams;

/// A Gummel-Poon model's parameters (SPICE3's names and defaults),
/// checked. An infinite `vaf`, `var`, `ikf`, `ikr` or `vtf` (not given,
/// or 0 as SPICE takes it) is held as its inverse, 0.
#[derive(Clone, Debug, PartialEq)]
pub struct BjtModel {
    /// +1 for `npn`, −1 for `pnp`.
    pub polarity: f64,
    /// Transport saturation current, A (1e-16).
    pub is: f64,
    /// Forward and reverse ideal betas (100, 1).
    pub bf: f64,
    pub br: f64,
    /// Forward and reverse emission coefficients (1, 1).
    pub nf: f64,
    pub nr: f64,
    /// `1/vaf`, `1/var`, 1/V (0).
    pub inv_vaf: f64,
    pub inv_var: f64,
    /// `1/ikf`, `1/ikr`, 1/A (0).
    pub inv_ikf: f64,
    pub inv_ikr: f64,
    /// Base-emitter leakage saturation current, A (0), and its emission
    /// coefficient (1.5).
    pub ise: f64,
    pub ne: f64,
    /// Base-collector leakage (0) and its coefficient (2).
    pub isc: f64,
    pub nc: f64,
    /// Zero-bias base resistance, Ω (0); the current where it falls
    /// halfway to `rbm`, A (0: not modulated that way); the minimum base
    /// resistance at high current, Ω (`rb`).
    pub rb: f64,
    pub irb: f64,
    pub rbm: f64,
    /// Emitter and collector resistances, Ω (0).
    pub re: f64,
    pub rc: f64,
    /// Base-emitter depletion: capacitance, F (0), potential, V (0.75),
    /// grading (0.33).
    pub cje: f64,
    pub vje: f64,
    pub mje: f64,
    /// Forward transit time, s (0), its bias coefficient (0), `1/(1.44·vtf)`
    /// (0), and the current `itf` where it is modulated, A (0).
    pub tf: f64,
    pub xtf: f64,
    pub ovtf: f64,
    pub itf: f64,
    /// Base-collector depletion (0, 0.75, 0.33), and the fraction of it
    /// at the inner base (1).
    pub cjc: f64,
    pub vjc: f64,
    pub mjc: f64,
    pub xcjc: f64,
    /// Reverse transit time, s (0).
    pub tr: f64,
    /// Collector-substrate depletion (0, 0.75, 0).
    pub cjs: f64,
    pub vjs: f64,
    pub mjs: f64,
    /// Beta's temperature exponent (0), the activation energy, eV
    /// (1.11), `is`'s temperature exponent (3).
    pub xtb: f64,
    pub eg: f64,
    pub xti: f64,
    /// Forward-bias depletion coefficient (0.5, at most 0.9999 as SPICE3
    /// clamps it).
    pub fc: f64,
    /// Nominal temperature, K.
    pub tnom: f64,
}

/// `1/v` for a value SPICE takes as infinite when 0 or not given.
fn inverse(v: f64) -> f64 {
    if v == 0.0 { 0.0 } else { 1.0 / v }
}

impl BjtModel {
    /// The model `model` for element `element`; a parameter out of its
    /// range is `Error::Invalid`, a non-zero `ptf` (excess phase, which
    /// needs the step's history in states) `Error::Unsupported`. `kf`
    /// and `af` (noise) are read by no analysis.
    pub fn new(element: &str, model: &ModelParams, temps: &Temps) -> Result<BjtModel, Error> {
        // SPICE's other spellings: the first name given wins.
        let name = |names: &[&'static str]| {
            names
                .iter()
                .copied()
                .find(|n| model.get(n).is_some())
                .unwrap_or(names[0])
        };
        let p = |names: &[&'static str], default, ok, what| {
            param(element, model, name(names), default, ok, what)
        };
        let ptf = p(&["ptf"], 0.0, any, "finite")?;
        if ptf != 0.0 {
            return Err(Error::Unsupported {
                line: model.line,
                what: format!("model {}'s excess phase ptf = {ptf}", model.name),
            });
        }
        let rb = p(&["rb"], 0.0, non_negative, "not negative")?;
        let vtf = p(&["vtf"], 0.0, non_negative, "not negative")?;
        Ok(BjtModel {
            polarity: if model.kind == "pnp" { -1.0 } else { 1.0 },
            is: p(&["is"], 1e-16, positive, "positive")?,
            bf: p(&["bf"], 100.0, positive, "positive")?,
            br: p(&["br"], 1.0, positive, "positive")?,
            nf: p(&["nf"], 1.0, positive, "positive")?,
            nr: p(&["nr"], 1.0, positive, "positive")?,
            inv_vaf: inverse(p(&["vaf", "va"], 0.0, non_negative, "not negative")?),
            inv_var: inverse(p(&["var", "vb"], 0.0, non_negative, "not negative")?),
            inv_ikf: inverse(p(&["ikf", "ik"], 0.0, non_negative, "not negative")?),
            inv_ikr: inverse(p(&["ikr"], 0.0, non_negative, "not negative")?),
            ise: p(&["ise"], 0.0, non_negative, "not negative")?,
            ne: p(&["ne"], 1.5, positive, "positive")?,
            isc: p(&["isc"], 0.0, non_negative, "not negative")?,
            nc: p(&["nc"], 2.0, positive, "positive")?,
            rb,
            irb: p(&["irb"], 0.0, non_negative, "not negative")?,
            rbm: p(&["rbm"], rb, non_negative, "not negative")?,
            re: p(&["re"], 0.0, non_negative, "not negative")?,
            rc: p(&["rc"], 0.0, non_negative, "not negative")?,
            cje: p(&["cje"], 0.0, non_negative, "not negative")?,
            vje: p(&["vje", "pe"], 0.75, positive, "positive")?,
            mje: p(&["mje", "me"], 0.33, grading, "in [0, 1)")?,
            tf: p(&["tf"], 0.0, non_negative, "not negative")?,
            xtf: p(&["xtf"], 0.0, non_negative, "not negative")?,
            ovtf: if vtf == 0.0 { 0.0 } else { 1.0 / (vtf * 1.44) },
            itf: p(&["itf"], 0.0, non_negative, "not negative")?,
            cjc: p(&["cjc"], 0.0, non_negative, "not negative")?,
            vjc: p(&["vjc", "pc"], 0.75, positive, "positive")?,
            mjc: p(&["mjc", "mc"], 0.33, grading, "in [0, 1)")?,
            xcjc: p(&["xcjc"], 1.0, |v| (0.0..=1.0).contains(&v), "in [0, 1]")?,
            tr: p(&["tr"], 0.0, non_negative, "not negative")?,
            cjs: p(&["cjs", "ccs"], 0.0, non_negative, "not negative")?,
            vjs: p(&["vjs", "ps"], 0.75, positive, "positive")?,
            mjs: p(&["mjs", "ms"], 0.0, grading, "in [0, 1)")?,
            xtb: p(&["xtb"], 0.0, any, "finite")?,
            eg: p(&["eg"], 1.11, positive, "positive")?,
            xti: p(&["xti"], 3.0, any, "finite")?,
            fc: p(&["fc"], 0.5, grading, "in [0, 1)")?.min(0.9999),
            tnom: temps.tnom_of(model),
        })
    }
}

/// What `BJTtemp` derives at the circuit's temperature, per unit area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BjtAt {
    pub vt: f64,
    pub is: f64,
    pub bf: f64,
    pub br: f64,
    pub ise: f64,
    pub isc: f64,
    pub cje: f64,
    pub vje: f64,
    pub cjc: f64,
    pub vjc: f64,
}

impl BjtModel {
    /// The model at `t` kelvin (SPICE3's `BJTtemp`): `is` by
    /// `exp((T/Tnom − 1)·eg/vt + xti·ln(T/Tnom))`, the betas by
    /// `(T/Tnom)^xtb`, the leakages by the same factor to the power
    /// `1/ne` (`1/nc`) over the betas', and the junctions'
    /// potentials and capacitances as every junction's.
    pub fn at(&self, t: f64) -> BjtAt {
        let vt = thermal_voltage(t);
        let ratlog = ryu_math::ln(t / self.tnom);
        let ratio1 = t / self.tnom - 1.0;
        let factlog = ratio1 * self.eg / vt + self.xti * ratlog;
        let factor = ryu_math::exp(factlog);
        let bfactor = ryu_math::exp(ratlog * self.xtb);
        let (vje, fe) = junction_at(self.vje, self.mje, self.tnom, t);
        let (vjc, fcc) = junction_at(self.vjc, self.mjc, self.tnom, t);
        BjtAt {
            vt,
            is: self.is * factor,
            bf: self.bf * bfactor,
            br: self.br * bfactor,
            ise: self.ise * ryu_math::exp(factlog / self.ne) / bfactor,
            isc: self.isc * ryu_math::exp(factlog / self.nc) / bfactor,
            cje: self.cje * fe,
            vje,
            cjc: self.cjc * fcc,
            vjc,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dev::junction::REFTEMP;

    fn model(kind: &str, values: &[(&str, f64)]) -> ModelParams {
        ModelParams {
            name: "qm".into(),
            kind: kind.into(),
            values: values.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            line: 4,
        }
    }

    const ROOM: Temps = Temps {
        temp: REFTEMP,
        tnom: REFTEMP,
    };

    #[test]
    fn spice3s_defaults_apply() {
        let m = BjtModel::new("q1", &model("npn", &[]), &ROOM).unwrap();
        assert_eq!(
            (m.polarity, m.is, m.bf, m.br, m.nf, m.nr),
            (1.0, 1e-16, 100.0, 1.0, 1.0, 1.0)
        );
        assert_eq!(
            (m.inv_vaf, m.inv_ikf, m.ise, m.ne, m.isc, m.nc),
            (0.0, 0.0, 0.0, 1.5, 0.0, 2.0)
        );
        assert_eq!(
            (m.vje, m.mje, m.xcjc, m.mjs, m.fc),
            (0.75, 0.33, 1.0, 0.0, 0.5)
        );
        let m = BjtModel::new("q1", &model("pnp", &[("va", 50.0), ("rb", 10.0)]), &ROOM).unwrap();
        assert_eq!((m.polarity, m.inv_vaf, m.rbm), (-1.0, 0.02, 10.0));
    }

    #[test]
    fn excess_phase_is_refused() {
        let e = BjtModel::new("q1", &model("npn", &[("ptf", 30.0)]), &ROOM).unwrap_err();
        assert_eq!(
            e,
            Error::Unsupported {
                line: 4,
                what: "model qm's excess phase ptf = 30".into()
            }
        );
        assert!(matches!(
            BjtModel::new("q1", &model("npn", &[("is", 0.0)]), &ROOM),
            Err(Error::Invalid { .. })
        ));
    }

    /// At the nominal temperature nothing moves; 10 K above, `is`
    /// follows `exp((T/Tnom − 1)·eg/vt + xti·ln(T/Tnom))` within 1e-15
    /// relative, and the betas `(T/Tnom)^xtb`.
    #[test]
    fn the_model_scales_with_temperature() {
        let m = BjtModel::new("q1", &model("npn", &[("xtb", 1.5), ("cje", 1e-12)]), &ROOM).unwrap();
        let a = m.at(REFTEMP);
        assert_eq!((a.is, a.bf, a.cje), (1e-16, 100.0, 1e-12));
        let t = REFTEMP + 10.0;
        let b = m.at(t);
        let vt = thermal_voltage(t);
        let want = 1e-16
            * ryu_math::exp((t / REFTEMP - 1.0) * 1.11 / vt + 3.0 * ryu_math::ln(t / REFTEMP));
        assert!((b.is - want).abs() < 1e-15 * want);
        let bf = 100.0 * ryu_math::exp(1.5 * ryu_math::ln(t / REFTEMP));
        assert!((b.bf - bf).abs() < 1e-13 * bf);
    }
}
