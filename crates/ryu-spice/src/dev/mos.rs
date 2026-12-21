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
    CHARGE, Depletion, EPS0, EPSOX, EPSSIL, NI, REFTEMP, Temps, any, egap, fetlim, grading,
    invalid, junction_at, limvds, non_negative, param, pbfact, pnjlim, positive, qmeyer,
    thermal_voltage, vcrit,
};
use super::{mos1, mos2, mos3};
use crate::Error;
use crate::circuit::{ModelParams, MosGeometry, Node};
use crate::core::{AcLoad, C64, Conv, Device, Init, Load, Mode, Trunc, Var};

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
                    file: None,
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

/// The channel of `model`'s level for device `d` at `b`.
pub fn channel(model: &MosModel, d: &Dims, b: Bias) -> Channel {
    match model.level {
        Level::One => mos1::channel(model, d, b),
        Level::Two => mos2::channel(model, d, b),
        Level::Three => mos3::channel(model, d, b),
    }
}

// State slots, from the device's first.
const VBD: usize = 0;
const VBS: usize = 1;
const VGS: usize = 2;
const VDS: usize = 3;
/// Meyer's half capacitances.
const CAPGS: usize = 4;
const CAPGD: usize = 5;
const CAPGB: usize = 6;
/// Each charge, then its current.
const QGS: usize = 7;
const QGD: usize = 9;
const QGB: usize = 11;
const QBD: usize = 13;
const QBS: usize = 15;
const VON: usize = 17;
const VDSAT: usize = 18;
const MODE: usize = 19;
const GM: usize = 20;
const GDS: usize = 21;
const GMBS: usize = 22;
const GBD: usize = 23;
const GBS: usize = 24;
const CAPBD: usize = 25;
const CAPBS: usize = 26;
/// The static drain current (`mode·cdrain − cbd`) and bulk junction
/// currents.
const CD: usize = 27;
const CBS: usize = 28;
const CBD: usize = 29;
const STATES: usize = 30;

/// A MOSFET: drain, gate, source and bulk, and its inner drain and
/// source (internal nodes when it has drain or source resistance).
/// Twenty-seven states: the four terminal voltages of the last
/// iteration, Meyer's half capacitances, five charges with their
/// currents, the threshold and saturation voltages, the mode and the
/// small-signal conductances and junction capacitances.
#[derive(Clone, Debug)]
pub struct Mosfet {
    name: String,
    d: Var,
    g: Var,
    s: Var,
    b: Var,
    dp: Var,
    sp: Var,
    model: MosModel,
    dims: Dims,
    /// The instance's multiplier.
    m: f64,
    /// The threshold at T with the model's sign, for the first
    /// iteration.
    vto: f64,
    gdpr: f64,
    gspr: f64,
    drain_sat: f64,
    source_sat: f64,
    drain_vcrit: f64,
    source_vcrit: f64,
    bd: [Depletion; 2],
    bs: [Depletion; 2],
    /// Overlap capacitances, F.
    cgso: f64,
    cgdo: f64,
    cgbo: f64,
    off: bool,
    uic: bool,
    st: usize,
}

impl Mosfet {
    /// The MOSFET `name` on nodes `[d, g, s, b]`, of `model` with
    /// `geometry` (`l` and `w` 100 µm when not given, `m` a positive
    /// multiplier of every current and charge), at `temps`; `off` starts
    /// it off. An effective length `l − 2·ld` not above zero is
    /// `Error::Invalid`.
    pub fn new(
        name: &str,
        nodes: [Node; 4],
        model: &ModelParams,
        geometry: &MosGeometry,
        off: bool,
        temps: Temps,
    ) -> Result<Mosfet, Error> {
        let mm = MosModel::new(name, model, &temps)?;
        let g = geometry;
        let l = g.l.unwrap_or(DEFAULT_SIZE);
        let w = g.w.unwrap_or(DEFAULT_SIZE);
        let m = g.m;
        for (what, v) in [("l", l), ("w", w), ("m", m)] {
            if !(v.is_finite() && v > 0.0) {
                return Err(invalid(name, format!("{what} = {v} must be positive")));
            }
        }
        for (what, v) in [
            ("ad", g.ad),
            ("as", g.as_),
            ("pd", g.pd),
            ("ps", g.ps),
            ("nrd", g.nrd),
            ("nrs", g.nrs),
        ] {
            if !(v.is_finite() && v >= 0.0) {
                return Err(invalid(name, format!("{what} = {v} must not be negative")));
            }
        }
        let leff = l - 2.0 * mm.ld;
        if leff <= 0.0 {
            return Err(invalid(
                name,
                format!("its effective length l − 2·ld = {leff} is not positive"),
            ));
        }
        let at = mm.at(temps.temp);
        let vt = at.vt;
        // Junction saturation currents: by area when `js` and both areas
        // are given, else `is` (MOS1temp).
        let by_area = at.js != 0.0 && g.ad != 0.0 && g.as_ != 0.0;
        let (drain_sat, source_sat) = if by_area {
            (at.js * g.ad * m, at.js * g.as_ * m)
        } else {
            (at.is * m, at.is * m)
        };
        // Drain and source resistance: `rd`/`rs` when the model gives
        // them (0 for none), else the sheet resistance times the squares.
        let resistance = |name: &str, r: f64, nr: f64| {
            if model.get(name).is_some() {
                if r > 0.0 { m / r } else { 0.0 }
            } else if mm.rsh > 0.0 && nr > 0.0 {
                m / (mm.rsh * nr)
            } else {
                0.0
            }
        };
        let gdpr = resistance("rd", mm.rd, g.nrd);
        let gspr = resistance("rs", mm.rs, g.nrs);
        let bottom =
            |given: Option<f64>, area: f64| given.unwrap_or(mm.cj * area) * at.cap_bottom * m;
        let dep = |cz: f64, grade: f64| Depletion::new(cz, at.pb, grade, mm.fc);
        let bd = [
            dep(bottom(mm.cbd, g.ad), mm.mj),
            dep(mm.cjsw * at.cap_side * g.pd * m, mm.mjsw),
        ];
        let bs = [
            dep(bottom(mm.cbs, g.as_), mm.mj),
            dep(mm.cjsw * at.cap_side * g.ps * m, mm.mjsw),
        ];
        let dims = Dims {
            beta: at.kp * w / leff,
            oxide: mm.cox * w * leff,
            w,
            leff,
            vbi: mm.polarity * at.vbi,
            phi: at.phi,
            vt,
            u0: at.u0,
            pb: at.pb,
        };
        Ok(Mosfet {
            name: name.to_owned(),
            d: nodes[0],
            g: nodes[1],
            s: nodes[2],
            b: nodes[3],
            dp: nodes[0],
            sp: nodes[2],
            cgso: mm.cgso * w * m,
            cgdo: mm.cgdo * w * m,
            cgbo: mm.cgbo * leff * m,
            vto: at.vto,
            model: mm,
            dims,
            m,
            gdpr,
            gspr,
            drain_sat,
            source_sat,
            drain_vcrit: vcrit(vt, drain_sat),
            source_vcrit: vcrit(vt, source_sat),
            bd,
            bs,
            off,
            uic: false,
            st: 0,
        })
    }

    /// The same MOSFET for a transient that starts from the elements'
    /// initial conditions (`uic`): its terminals start at 0.
    pub fn with_uic(mut self, uic: bool) -> Mosfet {
        self.uic = uic;
        self
    }

    /// Its model, after preprocessing.
    pub fn model(&self) -> &MosModel {
        &self.model
    }

    /// Its dimensions and temperature-scaled values.
    pub fn dims(&self) -> &Dims {
        &self.dims
    }

    /// The voltages `(vbs, vgs, vds)` this iteration evaluates at,
    /// polarity removed, and whether limiting changed one (SPICE3's
    /// `fetlim` on the gate, `limvds` on the drain, `pnjlim` on the
    /// forward junction).
    fn voltages(&self, ctx: &Load) -> ([f64; 3], bool) {
        let ty = self.model.polarity;
        match ctx.init {
            Init::Junction if ctx.mode == Mode::TranOp && self.uic => ([0.0; 3], false),
            Init::Junction if !self.off => ([-1.0, ty * self.vto, 0.0], false),
            Init::Junction => ([0.0; 3], false),
            Init::Fix if self.off => ([0.0; 3], false),
            _ => {
                let s0 = &ctx.state0[self.st..];
                let vbs = ty * ctx.vd(self.b, self.sp);
                let vgs = ty * ctx.vd(self.g, self.sp);
                let vds = ty * ctx.vd(self.dp, self.sp);
                let vgd = vgs - vds;
                let von = ty * s0[VON];
                let (vgs_old, vds_old) = (s0[VGS], s0[VDS]);
                let (vgs, vds, fet) = if vds_old >= 0.0 {
                    let lg = fetlim(vgs, vgs_old, von);
                    let vd = lg - vgd;
                    let ld = limvds(vd, vds_old);
                    (lg, ld, lg != vgs || ld != vd)
                } else {
                    let lg = fetlim(vgd, vgs_old - vds_old, von);
                    let vd = vgs - lg;
                    let ld = -limvds(-vd, -vds_old);
                    (lg + ld, ld, lg != vgd || ld != vd)
                };
                let (vbs, junction) = if vds >= 0.0 {
                    pnjlim(vbs, s0[VBS], self.dims.vt, self.source_vcrit)
                } else {
                    let (vbd, l) = pnjlim(vbs - vds, s0[VBD], self.dims.vt, self.drain_vcrit);
                    (vbd + vds, l)
                };
                ([vbs, vgs, vds], fet || junction)
            }
        }
    }
}

/// A bulk junction's current and conductance at `v`, gmin across it
/// (`MOS1load`: linear in reverse bias, the exponential forward,
/// its argument held at 709 so it stays finite).
fn bulk_junction(v: f64, sat: f64, vt: f64, gmin: f64) -> (f64, f64) {
    if v <= 0.0 {
        let g = sat / vt;
        (g * v + gmin * v, g + gmin)
    } else {
        let ev = ryu_math::exp((v / vt).min(709.0));
        (sat * (ev - 1.0) + gmin * v, sat * ev / vt + gmin)
    }
}

/// The charge and capacitance of a junction's bottom and sidewall.
fn depletion(d: &[Depletion; 2], v: f64) -> (f64, f64) {
    let (q1, c1) = d[0].at(v);
    let (q2, c2) = d[1].at(v);
    (q1 + q2, c1 + c2)
}

impl Device for Mosfet {
    fn name(&self) -> &str {
        &self.name
    }

    fn internal_nodes(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.gdpr > 0.0 {
            out.push("drain");
        }
        if self.gspr > 0.0 {
            out.push("source");
        }
        out
    }

    fn set_internal_nodes(&mut self, first: Var) {
        let mut next = first;
        if self.gdpr > 0.0 {
            self.dp = next;
            next += 1;
        }
        if self.gspr > 0.0 {
            self.sp = next;
        }
    }

    fn states(&self) -> usize {
        STATES
    }

    fn set_states(&mut self, first: usize) {
        self.st = first;
    }

    fn load(&self, ctx: &mut Load) {
        let st = self.st;
        let ty = self.model.polarity;
        let ([vbs, vgs, vds], limited) = self.voltages(ctx);
        if limited {
            ctx.unconverged(&self.name);
        }
        let (vbd, vgd, vgb) = (vbs - vds, vgs - vds, vgs - vbs);
        let vt = self.dims.vt;
        let (mut cbs, mut gbs) = bulk_junction(vbs, self.source_sat, vt, ctx.gmin);
        let (mut cbd, mut gbd) = bulk_junction(vbd, self.drain_sat, vt, ctx.gmin);

        // The channel, in normal mode, for one device; m times it.
        let mode = if vds >= 0.0 { 1.0 } else { -1.0 };
        let bias = if mode > 0.0 {
            Bias { vgs, vds, vbs }
        } else {
            Bias {
                vgs: vgd,
                vds: -vds,
                vbs: vbd,
            }
        };
        let ch = channel(&self.model, &self.dims, bias);
        let m = self.m;
        let (cdrain, gm, gds, gmbs) = (m * ch.cdrain, m * ch.gm, m * ch.gds, m * ch.gmbs);
        let (von, vdsat) = (ch.von, ch.vdsat);

        // The bulk junctions' charges.
        let (qbd, capbd) = depletion(&self.bd, vbd);
        let (qbs, capbs) = depletion(&self.bs, vbs);

        // Meyer's gate capacitances, halves, swapped in reverse mode.
        let oxide = self.dims.oxide * m;
        let phi = self.dims.phi;
        let (hgs, hgd, hgb) = if mode > 0.0 {
            qmeyer(vgs, vgd, von, vdsat, phi, oxide)
        } else {
            let (a, b, c) = qmeyer(vgd, vgs, von, vdsat, phi, oxide);
            (b, a, c)
        };
        let tran = ctx.mode == Mode::Tran;
        let (capgs, capgd, capgb) = {
            let s1 = &ctx.state1[st..];
            if tran {
                (
                    hgs + s1[CAPGS] + self.cgso,
                    hgd + s1[CAPGD] + self.cgdo,
                    hgb + s1[CAPGB] + self.cgbo,
                )
            } else {
                (
                    2.0 * hgs + self.cgso,
                    2.0 * hgd + self.cgdo,
                    2.0 * hgb + self.cgbo,
                )
            }
        };
        let (qgs, qgd, qgb) = if tran {
            let s1 = &ctx.state1[st..];
            let vgs1 = s1[VGS];
            let vgd1 = vgs1 - s1[VDS];
            let vgb1 = vgs1 - s1[VBS];
            (
                (vgs - vgs1) * capgs + s1[QGS],
                (vgd - vgd1) * capgd + s1[QGD],
                (vgb - vgb1) * capgb + s1[QGB],
            )
        } else {
            (vgs * capgs, vgd * capgd, vgb * capgb)
        };

        let s0 = &mut ctx.state0[st..];
        s0[VBS] = vbs;
        s0[VBD] = vbd;
        s0[VGS] = vgs;
        s0[VDS] = vds;
        s0[CAPGS] = hgs;
        s0[CAPGD] = hgd;
        s0[CAPGB] = hgb;
        s0[QGS] = qgs;
        s0[QGD] = qgd;
        s0[QGB] = qgb;
        s0[QBD] = qbd;
        s0[QBS] = qbs;
        s0[VON] = ty * von;
        s0[VDSAT] = ty * vdsat;
        s0[MODE] = mode;
        s0[GM] = gm;
        s0[GDS] = gds;
        s0[GMBS] = gmbs;
        s0[GBD] = gbd;
        s0[GBS] = gbs;
        s0[CAPBD] = capbd;
        s0[CAPBS] = capbs;
        s0[CD] = mode * cdrain - cbd;
        s0[CBS] = cbs;
        s0[CBD] = cbd;

        let (mut gcgs, mut gcgd, mut gcgb) = (0.0, 0.0, 0.0);
        let (mut ceqgs, mut ceqgd, mut ceqgb) = (0.0, 0.0, 0.0);
        if tran {
            let (g, _) = ctx.integrate(st + QBD, capbd);
            gbd += g;
            cbd += ctx.state0[st + QBD + 1];
            let (g, _) = ctx.integrate(st + QBS, capbs);
            gbs += g;
            cbs += ctx.state0[st + QBS + 1];
            gcgs = ctx.integrate(st + QGS, capgs).0;
            gcgd = ctx.integrate(st + QGD, capgd).0;
            gcgb = ctx.integrate(st + QGB, capgb).0;
            let s0 = &ctx.state0[st..];
            ceqgs = s0[QGS + 1] - gcgs * vgs;
            ceqgd = s0[QGD + 1] - gcgd * vgd;
            ceqgb = s0[QGB + 1] - gcgb * vgb;
        } else {
            for q in [QGS, QGD, QGB, QBD, QBS] {
                ctx.state0[st + q + 1] = 0.0;
            }
        }

        // The companion (MOS1load's order).
        let (xnrm, xrev) = if mode > 0.0 { (1.0, 0.0) } else { (0.0, 1.0) };
        let cdreq = if mode > 0.0 {
            ty * (cdrain - gds * vds - gm * vgs - gmbs * vbs)
        } else {
            -ty * (cdrain - gds * (-vds) - gm * vgd - gmbs * vbd)
        };
        let ceqbs = ty * (cbs - gbs * vbs);
        let ceqbd = ty * (cbd - gbd * vbd);
        let (d, g, s, b, dp, sp) = (self.d, self.g, self.s, self.b, self.dp, self.sp);
        ctx.rhs(g, -(ty * (ceqgs + ceqgb + ceqgd)));
        ctx.rhs(b, -(ceqbs + ceqbd - ty * ceqgb));
        ctx.rhs(dp, ceqbd - cdreq + ty * ceqgd);
        ctx.rhs(sp, cdreq + ceqbs + ty * ceqgs);
        let (gdpr, gspr) = (self.gdpr, self.gspr);
        ctx.add(d, d, gdpr);
        ctx.add(g, g, gcgd + gcgs + gcgb);
        ctx.add(s, s, gspr);
        ctx.add(b, b, gbd + gbs + gcgb);
        ctx.add(dp, dp, gdpr + gds + gbd + xrev * (gm + gmbs) + gcgd);
        ctx.add(sp, sp, gspr + gds + gbs + xnrm * (gm + gmbs) + gcgs);
        ctx.add(d, dp, -gdpr);
        ctx.add(g, b, -gcgb);
        ctx.add(g, dp, -gcgd);
        ctx.add(g, sp, -gcgs);
        ctx.add(s, sp, -gspr);
        ctx.add(b, g, -gcgb);
        ctx.add(b, dp, -gbd);
        ctx.add(b, sp, -gbs);
        ctx.add(dp, d, -gdpr);
        ctx.add(dp, g, (xnrm - xrev) * gm - gcgd);
        ctx.add(dp, b, -gbd + (xnrm - xrev) * gmbs);
        ctx.add(dp, sp, -gds - xnrm * (gm + gmbs));
        ctx.add(sp, g, -(xnrm - xrev) * gm - gcgs);
        ctx.add(sp, s, -gspr);
        ctx.add(sp, b, -gbs - (xnrm - xrev) * gmbs);
        ctx.add(sp, dp, -gds - xrev * (gm + gmbs));
    }

    /// `MOS1convTest`'s comparison (every level's), at the new
    /// solution: the drain current there against `cd` moved along the
    /// stored conductances in the stored mode, and the bulk's,
    /// `cbs + cbd`, against `gbs·Δvbs + gbd·Δvbd` from it.
    fn conv_test(&self, ctx: &Conv) -> bool {
        let s0 = &ctx.state0[self.st..];
        let ty = self.model.polarity;
        let vbs = ty * ctx.vd(self.b, self.sp);
        let vgs = ty * ctx.vd(self.g, self.sp);
        let vds = ty * ctx.vd(self.dp, self.sp);
        let (vbd, vgd) = (vbs - vds, vgs - vds);
        let dvbs = vbs - s0[VBS];
        let dvbd = vbd - s0[VBD];
        let dvgs = vgs - s0[VGS];
        let dvds = vds - s0[VDS];
        let dvgd = vgd - (s0[VGS] - s0[VDS]);
        let (gm, gds, gmbs, gbd, gbs) = (s0[GM], s0[GDS], s0[GMBS], s0[GBD], s0[GBS]);
        let cdhat = if s0[MODE] >= 0.0 {
            s0[CD] - gbd * dvbd + gmbs * dvbs + gm * dvgs + gds * dvds
        } else {
            s0[CD] - (gbd - gmbs) * dvbd - gm * dvgd + gds * dvds
        };
        let cbhat = s0[CBS] + s0[CBD] + gbd * dvbd + gbs * dvbs;
        let vt = self.dims.vt;
        let (cbs, _) = bulk_junction(vbs, self.source_sat, vt, ctx.gmin);
        let (cbd, _) = bulk_junction(vbd, self.drain_sat, vt, ctx.gmin);
        let (mode, bias) = if vds >= 0.0 {
            (1.0, Bias { vgs, vds, vbs })
        } else {
            (
                -1.0,
                Bias {
                    vgs: vgd,
                    vds: -vds,
                    vbs: vbd,
                },
            )
        };
        let cd = mode * self.m * channel(&self.model, &self.dims, bias).cdrain - cbd;
        ctx.current(cdhat, cd) && ctx.current(cbhat, cbs + cbd)
    }

    fn ac_load(&self, ctx: &mut AcLoad) {
        let s0 = &ctx.state0[self.st..];
        let (xnrm, xrev) = if s0[MODE] > 0.0 {
            (1.0, 0.0)
        } else {
            (0.0, 1.0)
        };
        let (gm, gds, gmbs, gbd, gbs) = (s0[GM], s0[GDS], s0[GMBS], s0[GBD], s0[GBS]);
        let w = ctx.omega;
        let xgs = (2.0 * s0[CAPGS] + self.cgso) * w;
        let xgd = (2.0 * s0[CAPGD] + self.cgdo) * w;
        let xgb = (2.0 * s0[CAPGB] + self.cgbo) * w;
        let xbd = s0[CAPBD] * w;
        let xbs = s0[CAPBS] * w;
        let (d, g, s, b, dp, sp) = (self.d, self.g, self.s, self.b, self.dp, self.sp);
        let (gdpr, gspr) = (self.gdpr, self.gspr);
        let y = C64::new;
        ctx.add(g, g, y(0.0, xgd + xgs + xgb));
        ctx.add(b, b, y(gbd + gbs, xgb + xbd + xbs));
        ctx.add(dp, dp, y(gdpr + gds + gbd + xrev * (gm + gmbs), xgd + xbd));
        ctx.add(sp, sp, y(gspr + gds + gbs + xnrm * (gm + gmbs), xgs + xbs));
        ctx.add(g, b, y(0.0, -xgb));
        ctx.add(g, dp, y(0.0, -xgd));
        ctx.add(g, sp, y(0.0, -xgs));
        ctx.add(b, g, y(0.0, -xgb));
        ctx.add(b, dp, y(-gbd, -xbd));
        ctx.add(b, sp, y(-gbs, -xbs));
        ctx.add(dp, g, y((xnrm - xrev) * gm, -xgd));
        ctx.add(dp, b, y(-gbd + (xnrm - xrev) * gmbs, -xbd));
        ctx.add(sp, g, y(-(xnrm - xrev) * gm, -xgs));
        ctx.add(sp, b, y(-gbs - (xnrm - xrev) * gmbs, -xbs));
        ctx.add(d, d, y(gdpr, 0.0));
        ctx.add(s, s, y(gspr, 0.0));
        ctx.add(d, dp, y(-gdpr, 0.0));
        ctx.add(s, sp, y(-gspr, 0.0));
        ctx.add(dp, d, y(-gdpr, 0.0));
        ctx.add(dp, sp, y(-gds - xnrm * (gm + gmbs), 0.0));
        ctx.add(sp, s, y(-gspr, 0.0));
        ctx.add(sp, dp, y(-gds - xrev * (gm + gmbs), 0.0));
    }

    fn trunc(&self, ctx: &Trunc) -> f64 {
        let charged = self.dims.oxide > 0.0
            || self.cgso + self.cgdo + self.cgbo > 0.0
            || self.bd.iter().chain(&self.bs).any(|d| d.cz > 0.0);
        if !charged {
            return f64::INFINITY;
        }
        [QGS, QGD, QGB, QBD, QBS]
            .iter()
            .map(|q| ctx.terr(self.st + q))
            .fold(f64::INFINITY, f64::min)
    }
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
                what: "MOSFET level 4".into(),
                file: None,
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

    #[test]
    fn a_channel_shorter_than_its_diffusions_is_invalid() {
        let g = MosGeometry {
            l: Some(1e-6),
            m: 1.0,
            ..MosGeometry::default()
        };
        let e = Mosfet::new(
            "m1",
            [1, 2, 0, 0],
            &params("nmos", &[("ld", 0.6e-6)]),
            &g,
            false,
            ROOM,
        )
        .unwrap_err();
        assert!(matches!(e, Error::Invalid { ref element, .. } if element == "m1"));
    }
    /// `MOS1convTest`'s comparison by hand, in both modes: an NMOS
    /// (level 1, vto 0.7, kp 100u, W = L) in saturation at vgs 2 V,
    /// vds 5 V. Its current is quadratic in `vgs − vto` = 1.3 V, so a
    /// gate 1 mV off is 6e-7 relative (passes) and 100 mV off is 5e-3
    /// (fails). With source and drain swapped (reverse mode) it is the
    /// same transistor.
    #[test]
    fn the_current_test_compares_drain_and_bulk_in_both_modes() {
        use crate::dev::testing::{conv, settle};
        let g = MosGeometry {
            l: Some(1e-6),
            w: Some(1e-6),
            m: 1.0,
            ..MosGeometry::default()
        };
        let p = params("nmos", &[("vto", 0.7), ("kp", 100e-6)]);
        // Normal mode: drain 1, gate 2, source and bulk at ground.
        let m = Mosfet::new("m1", [1, 2, 0, 0], &p, &g, false, ROOM).unwrap();
        let x = [0.0, 5.0, 2.0];
        let states = settle(&m, &x);
        assert!(conv(&m, &x, &states));
        assert!(conv(&m, &[0.0, 5.0, 2.001], &states));
        assert!(!conv(&m, &[0.0, 5.0, 2.1], &states));
        // Reverse mode: drain at ground, source 1 at 5 V, bulk at ground.
        let m = Mosfet::new("m1", [0, 2, 1, 0], &p, &g, false, ROOM).unwrap();
        let x = [0.0, 5.0, 2.0];
        let states = settle(&m, &x);
        assert!(conv(&m, &x, &states));
        assert!(conv(&m, &[0.0, 5.0, 2.001], &states));
        assert!(!conv(&m, &[0.0, 5.0, 2.1], &states));
    }
}
