//! MOSFETs of levels 1, 2 and 3: what the levels share (SPICE3f5's
//! `MOS1temp`/`MOS2temp`/`MOS3temp` and the plumbing of `MOS1load`,
//! `MOS2load`, `MOS3load` and their `acLoad`s; Vladimirescu, *The SPICE
//! Book*, ch. 4; Massobrio and Antognetti, ch. 4). The model's process
//! parameters (`tox`, `nsub`, `u0`, `nss`, `tpg`) derive `kp`, `gamma`,
//! `phi` and `vto` when they aren't given; the instance's drain and
//! source resistances are internal nodes; the bulk-drain and bulk-source
//! junctions are diodes with depletion charge by area and perimeter;
//! the gate's charge is Meyer's, integrated as SPICE3 does (the average
//! of two points' capacitances over the step); drain and source swap
//! when `vds < 0` (SPICE3's `mode`). Each level's file gives only the
//! channel current and its derivatives.

use super::junction::{
    CHARGE, EPS0, EPSOX, EPSSIL, NI, REFTEMP, Temps, any, egap, grading, invalid, junction_at,
    non_negative, param, pbfact, positive, thermal_voltage,
};
use crate::Error;
use crate::circuit::ModelParams;

/// SPICE3's default channel length and width (`defl`, `defw`), m.
pub const DEFAULT_SIZE: f64 = 100e-6;

/// The model's level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// Shichman-Hodges.
    One,
    /// Grove-Frohman with velocity saturation (Meyer's `MOS2`).
    Two,
    /// The semi-empirical short-channel model.
    Three,
}

/// A MOSFET model's parameters, checked, after SPICE3's model
/// preprocessing (the process parameters' derivations). Lengths m,
/// capacitances per m² (`cj`) and per m (`cjsw`, `cgso` …), mobility
/// cm²/V·s, densities per cm³ and per cm², as SPICE writes them.
#[derive(Clone, Debug, PartialEq)]
pub struct MosModel {
    pub level: Level,
    /// +1 for `nmos`, −1 for `pmos`.
    pub polarity: f64,
    pub vto: f64,
    pub kp: f64,
    pub gamma: f64,
    pub phi: f64,
    pub lambda: f64,
    pub rd: f64,
    pub rs: f64,
    /// Zero-bias bulk-drain and bulk-source capacitances, F, when given
    /// (else `cj` by area).
    pub cbd: Option<f64>,
    pub cbs: Option<f64>,
    pub is: f64,
    pub pb: f64,
    pub cgso: f64,
    pub cgdo: f64,
    pub cgbo: f64,
    pub rsh: f64,
    pub cj: f64,
    pub mj: f64,
    pub cjsw: f64,
    pub mjsw: f64,
    pub js: f64,
    /// The oxide's capacitance per area, `εox/tox`, F/m² (0 at level 1
    /// without `tox`: no gate charge).
    pub cox: f64,
    /// Substrate doping, per cm³ (0 when not given).
    pub nsub: f64,
    pub nss: f64,
    pub nfs: f64,
    pub xj: f64,
    pub ld: f64,
    pub u0: f64,
    pub ucrit: f64,
    pub uexp: f64,
    pub vmax: f64,
    pub neff: f64,
    pub fc: f64,
    pub delta: f64,
    pub theta: f64,
    pub eta: f64,
    pub kappa: f64,
    /// Level 2's depletion width coefficient `√(2εsi/(q·nsub))`, m/√V (0
    /// without `nsub`).
    pub xd: f64,
    /// Level 3's `2εsi/(q·nsub)`, m²/V (0 without `nsub`).
    pub alpha: f64,
    /// Nominal temperature, K.
    pub tnom: f64,
}

impl MosModel {
    /// The model `model` for element `element`: its level (`level`, 1 by
    /// default; anything but 1, 2 or 3 is `Error::Unsupported`), its
    /// parameters with SPICE3's defaults for that level, and the process
    /// parameters' derivations of `kp`, `gamma`, `phi` and `vto`
    /// (`MOS1temp`'s model part). A parameter out of range is
    /// `Error::Invalid`. `kf`, `af` (noise) and `utra` are read by no
    /// analysis.
    pub fn new(element: &str, model: &ModelParams, temps: &Temps) -> Result<MosModel, Error> {
        let raw = model.or("level", 1.0);
        let level = match raw {
            1.0 => Level::One,
            2.0 => Level::Two,
            3.0 => Level::Three,
            _ => {
                return Err(Error::Unsupported {
                    line: model.line,
                    what: format!("MOSFET level {raw}"),
                });
            }
        };
        let p = |name, default, ok, what| param(element, model, name, default, ok, what);
        let given = |name: &str| model.get(name).is_some();
        let polarity = if model.kind == "pmos" { -1.0 } else { 1.0 };
        let tnom = temps.tnom_of(model);
        let vtnom = thermal_voltage(tnom);
        let egfet1 = egap(tnom);
        // The oxide: level 1 has none unless `tox` is given.
        let tox = match (level, model.get("tox")) {
            (_, Some(_)) => Some(p("tox", 0.0, positive, "positive")?),
            (Level::One, None) => None,
            _ => Some(1e-7),
        };
        let cox = tox.map_or(0.0, |t| EPSOX / t);
        let u0 = p("u0", 600.0, positive, "positive")?;
        let mut kp = p("kp", 2e-5, non_negative, "not negative")?;
        if cox > 0.0 && !given("kp") {
            kp = u0 * cox * 1e-4;
        }
        let mut phi = p("phi", 0.6, positive, "positive")?;
        let mut gamma = p("gamma", 0.0, non_negative, "not negative")?;
        let mut vto = p("vto", 0.0, any, "finite")?;
        let mut nsub = p("nsub", 0.0, non_negative, "not negative")?;
        let nss = p("nss", 0.0, any, "finite")?;
        let tpg = p("tpg", 1.0, |v| [-1.0, 0.0, 1.0].contains(&v), "-1, 0 or 1")?;
        if cox > 0.0 && given("nsub") {
            if nsub * 1e6 <= NI {
                return Err(invalid(
                    element,
                    format!(
                        "model {}'s nsub = {nsub} is below the intrinsic density",
                        model.name
                    ),
                ));
            }
            if !given("phi") {
                phi = (2.0 * vtnom * ryu_math::ln(nsub * 1e6 / NI)).max(0.1);
            }
            let fermis = polarity * 0.5 * phi;
            let mut wkfng = 3.2;
            if tpg != 0.0 {
                let fermig = polarity * tpg * 0.5 * egfet1;
                wkfng = 3.25 + 0.5 * egfet1 - fermig;
            }
            let wkfngs = wkfng - (3.25 + 0.5 * egfet1 + fermis);
            if !given("gamma") {
                gamma = ryu_math::sqrt(2.0 * 11.7 * EPS0 * CHARGE * nsub * 1e6) / cox;
            }
            if !given("vto") {
                let vfb = wkfngs - nss * 1e4 * CHARGE / cox;
                vto = vfb + polarity * (gamma * ryu_math::sqrt(phi) + phi);
            }
        } else if level == Level::One || cox == 0.0 {
            nsub = 0.0;
        }
        let xd = if level == Level::Two && nsub > 0.0 {
            ryu_math::sqrt((EPSSIL + EPSSIL) / (CHARGE * nsub * 1e6))
        } else {
            0.0
        };
        let alpha = if level == Level::Three && nsub > 0.0 {
            (EPSSIL + EPSSIL) / (CHARGE * nsub * 1e6)
        } else {
            0.0
        };
        let cbd = match model.get("cbd") {
            Some(_) => Some(p("cbd", 0.0, non_negative, "not negative")?),
            None => None,
        };
        let cbs = match model.get("cbs") {
            Some(_) => Some(p("cbs", 0.0, non_negative, "not negative")?),
            None => None,
        };
        let mjsw_default = if level == Level::One { 0.5 } else { 0.33 };
        Ok(MosModel {
            level,
            polarity,
            vto,
            kp,
            gamma,
            phi,
            lambda: p("lambda", 0.0, non_negative, "not negative")?,
            rd: p("rd", 0.0, non_negative, "not negative")?,
            rs: p("rs", 0.0, non_negative, "not negative")?,
            cbd,
            cbs,
            is: p("is", 1e-14, non_negative, "not negative")?,
            pb: p("pb", 0.8, positive, "positive")?,
            cgso: p("cgso", 0.0, non_negative, "not negative")?,
            cgdo: p("cgdo", 0.0, non_negative, "not negative")?,
            cgbo: p("cgbo", 0.0, non_negative, "not negative")?,
            rsh: p("rsh", 0.0, non_negative, "not negative")?,
            cj: p("cj", 0.0, non_negative, "not negative")?,
            mj: p("mj", 0.5, grading, "in [0, 1)")?,
            cjsw: p("cjsw", 0.0, non_negative, "not negative")?,
            mjsw: p("mjsw", mjsw_default, grading, "in [0, 1)")?,
            js: p("js", 0.0, non_negative, "not negative")?,
            cox,
            nsub,
            nss,
            nfs: p("nfs", 0.0, non_negative, "not negative")?,
            xj: p("xj", 0.0, non_negative, "not negative")?,
            ld: p("ld", 0.0, non_negative, "not negative")?,
            u0,
            ucrit: p("ucrit", 1e4, positive, "positive")?,
            uexp: p("uexp", 0.0, non_negative, "not negative")?,
            vmax: p("vmax", 0.0, non_negative, "not negative")?,
            neff: p("neff", 1.0, positive, "positive")?,
            fc: p("fc", 0.5, grading, "in [0, 1)")?,
            delta: p("delta", 0.0, non_negative, "not negative")?,
            theta: p("theta", 0.0, non_negative, "not negative")?,
            eta: p("eta", 0.0, non_negative, "not negative")?,
            kappa: p("kappa", 0.2, non_negative, "not negative")?,
            xd,
            alpha,
            tnom,
        })
    }
}

/// What `MOS1temp` derives for an instance at the circuit's
/// temperature.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MosAt {
    pub vt: f64,
    /// `kp` and `u0` scaled by `(T/Tnom)^-1.5`.
    pub kp: f64,
    pub u0: f64,
    pub phi: f64,
    /// The built-in voltage `vbi` (`vto − type·γ·√φ` moved to T), and
    /// the threshold `vbi + type·γ·√φ(T)`, both with the model's sign.
    pub vbi: f64,
    pub vto: f64,
    /// `is` and `js` scaled.
    pub is: f64,
    pub js: f64,
    pub pb: f64,
    /// The bottom and sidewall capacitances' temperature factors.
    pub cap_bottom: f64,
    pub cap_side: f64,
}

impl MosModel {
    /// The model at `t` kelvin (SPICE3's `MOS1temp`).
    pub fn at(&self, t: f64) -> MosAt {
        let vt = thermal_voltage(t);
        let ratio = t / self.tnom;
        let fact1 = self.tnom / REFTEMP;
        let fact2 = t / REFTEMP;
        let egfet = egap(t);
        let egfet1 = egap(self.tnom);
        let vtnom = thermal_voltage(self.tnom);
        let ratio4 = ratio * ryu_math::sqrt(ratio);
        let phio = (self.phi - pbfact(self.tnom)) / fact1;
        let phi = fact2 * phio + pbfact(t);
        let ty = self.polarity;
        let vbi = self.vto - ty * (self.gamma * ryu_math::sqrt(self.phi))
            + 0.5 * (egfet1 - egfet)
            + ty * 0.5 * (phi - self.phi);
        let scale = ryu_math::exp(-egfet / vt + egfet1 / vtnom);
        let (pb, cap_bottom) = junction_at(self.pb, self.mj, self.tnom, t);
        let (_, cap_side) = junction_at(self.pb, self.mjsw, self.tnom, t);
        MosAt {
            vt,
            kp: self.kp / ratio4,
            u0: self.u0 / ratio4,
            phi,
            vbi,
            vto: vbi + ty * self.gamma * ryu_math::sqrt(phi),
            is: self.is * scale,
            js: self.js * scale,
            pb,
            cap_bottom,
            cap_side,
        }
    }
}

/// One device's dimensions and temperature-scaled values, what a
/// level's channel equations read (for a single device: the instance's
/// `m` multiplies the results).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dims {
    /// `kp(T)·w/leff`, A/V².
    pub beta: f64,
    /// The gate oxide's capacitance, `cox·w·leff`, F.
    pub oxide: f64,
    pub w: f64,
    /// `l − 2·ld`.
    pub leff: f64,
    /// `type·vbi(T)`.
    pub vbi: f64,
    /// `φ(T)`.
    pub phi: f64,
    pub vt: f64,
    /// `u0(T)`, cm²/V·s.
    pub u0: f64,
    /// The junctions' potential at T.
    pub pb: f64,
}

/// The bias in normal mode (`vds ≥ 0`, drain and source swapped when
/// the device is reversed), polarity removed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bias {
    pub vgs: f64,
    pub vds: f64,
    pub vbs: f64,
}

/// A level's channel current and its derivatives at a bias, with the
/// threshold `von` and saturation voltage `vdsat` Meyer's charges read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Channel {
    pub cdrain: f64,
    pub gm: f64,
    pub gds: f64,
    pub gmbs: f64,
    pub von: f64,
    pub vdsat: f64,
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn params(kind: &str, values: &[(&str, f64)]) -> ModelParams {
        ModelParams {
            name: "mm".into(),
            kind: kind.into(),
            values: values.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
            line: 3,
        }
    }

    pub(crate) const ROOM: Temps = Temps {
        temp: REFTEMP,
        tnom: REFTEMP,
    };

    #[test]
    fn each_level_takes_spice3s_defaults() {
        let m = MosModel::new("m1", &params("nmos", &[]), &ROOM).unwrap();
        assert_eq!(
            (m.level, m.polarity, m.vto, m.kp, m.gamma, m.phi),
            (Level::One, 1.0, 0.0, 2e-5, 0.0, 0.6)
        );
        assert_eq!(
            (m.cox, m.mj, m.mjsw, m.pb, m.is, m.fc),
            (0.0, 0.5, 0.5, 0.8, 1e-14, 0.5)
        );
        // Levels 2 and 3 have an oxide of 100 nm, so kp follows u0.
        let m = MosModel::new("m1", &params("pmos", &[("level", 2.0)]), &ROOM).unwrap();
        let cox = EPSOX / 1e-7;
        assert_eq!(
            (m.level, m.polarity, m.cox, m.mjsw),
            (Level::Two, -1.0, cox, 0.33)
        );
        assert_eq!(m.kp, 600.0 * cox * 1e-4);
        let m = MosModel::new("m1", &params("nmos", &[("level", 3.0)]), &ROOM).unwrap();
        assert_eq!(
            (m.level, m.kappa, m.ucrit, m.neff),
            (Level::Three, 0.2, 1e4, 1.0)
        );
    }

    #[test]
    fn levels_beyond_three_are_unsupported() {
        let e = MosModel::new("m1", &params("nmos", &[("level", 4.0)]), &ROOM).unwrap_err();
        assert_eq!(
            e,
            Error::Unsupported {
                line: 3,
                what: "MOSFET level 4".into()
            }
        );
    }

    /// The process parameters give `kp = u0·cox`, `φ = 2·vt·ln(nsub/ni)`,
    /// `γ = √(2·εsi·q·nsub)/cox` and `vto = vfb + γ·√φ + φ` with the
    /// flat band of an n+ gate over p (`tpg = 1`): SPICE3's formulas
    /// written out, within 1e-15 relative (the same operations).
    #[test]
    fn process_parameters_derive_the_electrical_ones() {
        let m = MosModel::new(
            "m1",
            &params("nmos", &[("tox", 20e-9), ("nsub", 1e16), ("nss", 1e10)]),
            &ROOM,
        )
        .unwrap();
        let cox = EPSOX / 20e-9;
        let vt = thermal_voltage(REFTEMP);
        let phi = 2.0 * vt * ryu_math::ln(1e16 * 1e6 / NI);
        let gamma = ryu_math::sqrt(2.0 * 11.7 * EPS0 * CHARGE * 1e16 * 1e6) / cox;
        let eg = egap(REFTEMP);
        let wkfng = 3.25 + 0.5 * eg - 0.5 * eg;
        let wkfngs = wkfng - (3.25 + 0.5 * eg + 0.5 * phi);
        let vfb = wkfngs - 1e10 * 1e4 * CHARGE / cox;
        let vto = vfb + (gamma * ryu_math::sqrt(phi) + phi);
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-15 * b.abs();
        assert!(close(m.kp, 600.0 * cox * 1e-4), "{}", m.kp);
        assert!(
            close(m.phi, phi) && close(m.gamma, gamma),
            "{} {}",
            m.phi,
            m.gamma
        );
        assert!(close(m.vto, vto), "{} {vto}", m.vto);
        // A doping below the intrinsic density is refused.
        assert!(matches!(
            MosModel::new(
                "m1",
                &params("nmos", &[("tox", 20e-9), ("nsub", 1e9)]),
                &ROOM
            ),
            Err(Error::Invalid { .. })
        ));
    }

    /// At the nominal temperature the threshold is `vto`; hotter, it
    /// falls (a few mV/K for an n-channel device), and `kp` falls as
    /// `(T/Tnom)^-1.5`.
    #[test]
    fn the_threshold_and_kp_scale_with_temperature() {
        let m = MosModel::new(
            "m1",
            &params("nmos", &[("vto", 0.7), ("gamma", 0.5)]),
            &ROOM,
        )
        .unwrap();
        let a = m.at(REFTEMP);
        assert!((a.vto - 0.7).abs() < 1e-14 && (a.kp - 2e-5).abs() < 1e-20);
        let hot = m.at(REFTEMP + 50.0);
        let slope = (hot.vto - 0.7) / 50.0;
        assert!((-4e-3..-1e-3).contains(&slope), "{slope}");
        let r = (REFTEMP + 50.0) / REFTEMP;
        assert!((hot.kp - 2e-5 / (r * ryu_math::sqrt(r))).abs() < 1e-20);
    }
}
