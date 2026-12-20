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
    Depletion, Temps, any, grading, invalid, junction_at, non_negative, param, pnjlim, positive,
    pow_neg, thermal_voltage, vcrit,
};
use crate::Error;
use crate::circuit::{ModelParams, Node};
use crate::core::{AcLoad, C64, Conv, Device, Init, Load, Mode, Trunc, Var};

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
                file: None,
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

// State slots, from the transistor's first.
const VBE: usize = 0;
const VBC: usize = 1;
const GPI: usize = 2;
const GMU: usize = 3;
const GM: usize = 4;
const GO: usize = 5;
const GX: usize = 6;
/// The charge `tf` couples between the junctions, `∂qbe/∂vbc`.
const GEQCB: usize = 7;
const CAPBE: usize = 8;
const CAPBC: usize = 9;
const CAPCS: usize = 10;
const CAPBX: usize = 11;
/// Each charge, then its current.
const QBE: usize = 12;
const QBC: usize = 14;
const QCS: usize = 16;
const QBX: usize = 18;
/// The static collector and base currents.
const CC: usize = 20;
const CB: usize = 21;
const STATES: usize = 22;

/// A Gummel-Poon transistor: collector, base, emitter and substrate
/// (ground when not given), and its inner collector, base and emitter
/// (internal nodes when `rc`, `rb`, `re` are non-zero). Twenty states:
/// the junction voltages, the small-signal conductances and
/// capacitances, and four charges with their currents.
#[derive(Clone, Debug)]
pub struct Bjt {
    name: String,
    c: Var,
    b: Var,
    e: Var,
    s: Var,
    cp: Var,
    bp: Var,
    ep: Var,
    polarity: f64,
    vt: f64,
    vcrit: f64,
    /// `is·area`, and the betas.
    csat: f64,
    bf: f64,
    br: f64,
    nf: f64,
    nr: f64,
    inv_vaf: f64,
    inv_var: f64,
    /// `1/(ikf·area)`, `1/(ikr·area)`.
    oik: f64,
    oikr: f64,
    /// Leakage saturation currents times area, and `ne·vt`, `nc·vt`.
    c2: f64,
    vte: f64,
    c4: f64,
    vtc: f64,
    /// `rbm/area`, `rb/area − rbm/area`, `irb·area`.
    rbpr: f64,
    rbpi: f64,
    xjrb: f64,
    /// `area/rc`, `area/re`.
    gcpr: f64,
    gepr: f64,
    tf: f64,
    xtf: f64,
    ovtf: f64,
    /// `itf·area`.
    xjtf: f64,
    tr: f64,
    be: Depletion,
    /// The inner base's share of the base-collector depletion, and the
    /// outer base's.
    bc: Depletion,
    bx: Depletion,
    /// `cjs·area`, `vjs`, `mjs`.
    czcs: f64,
    ps: f64,
    xms: f64,
    off: bool,
    uic: bool,
    st: usize,
}

impl Bjt {
    /// The transistor `name` on nodes `[c, b, e, s]`, of `model` scaled
    /// by `area` (a positive multiplier), at `temps`; `off` starts it
    /// off.
    pub fn new(
        name: &str,
        nodes: [Node; 4],
        model: &ModelParams,
        area: f64,
        off: bool,
        temps: Temps,
    ) -> Result<Bjt, Error> {
        if !(area.is_finite() && area > 0.0) {
            return Err(invalid(name, format!("area {area} must be positive")));
        }
        let m = BjtModel::new(name, model, &temps)?;
        let t = m.at(temps.temp);
        let [c, b, e, s] = nodes;
        let csat = t.is * area;
        let ctot = t.cjc * area;
        let gr = |r: f64| if r > 0.0 { area / r } else { 0.0 };
        Ok(Bjt {
            name: name.to_owned(),
            c,
            b,
            e,
            s,
            cp: c,
            bp: b,
            ep: e,
            polarity: m.polarity,
            vt: t.vt,
            vcrit: vcrit(t.vt, csat),
            csat,
            bf: t.bf,
            br: t.br,
            nf: m.nf,
            nr: m.nr,
            inv_vaf: m.inv_vaf,
            inv_var: m.inv_var,
            oik: m.inv_ikf / area,
            oikr: m.inv_ikr / area,
            c2: t.ise * area,
            vte: m.ne * t.vt,
            c4: t.isc * area,
            vtc: m.nc * t.vt,
            rbpr: m.rbm / area,
            rbpi: m.rb / area - m.rbm / area,
            xjrb: m.irb * area,
            gcpr: gr(m.rc),
            gepr: gr(m.re),
            tf: m.tf,
            xtf: m.xtf,
            ovtf: m.ovtf,
            xjtf: m.itf * area,
            tr: m.tr,
            be: Depletion::new(t.cje * area, t.vje, m.mje, m.fc),
            bc: Depletion::new(ctot * m.xcjc, t.vjc, m.mjc, m.fc),
            bx: Depletion::new(ctot * (1.0 - m.xcjc), t.vjc, m.mjc, m.fc),
            czcs: m.cjs * area,
            ps: m.vjs,
            xms: m.mjs,
            off,
            uic: false,
            st: 0,
        })
    }

    /// The same transistor for a transient that starts from the
    /// elements' initial conditions (`uic`): its junctions start at 0.
    pub fn with_uic(mut self, uic: bool) -> Bjt {
        self.uic = uic;
        self
    }

    fn has_base_resistance(&self) -> bool {
        self.rbpr + self.rbpi > 0.0
    }

    fn has_charge(&self) -> bool {
        self.tf != 0.0
            || self.tr != 0.0
            || self.be.cz != 0.0
            || self.bc.cz != 0.0
            || self.bx.cz != 0.0
            || self.czcs != 0.0
    }

    /// The junction voltages `(vbe, vbc, vbx, vcs)` this iteration
    /// evaluates at, polarity removed, and whether limiting changed one.
    fn voltages(&self, ctx: &Load) -> ([f64; 4], bool) {
        let ty = self.polarity;
        match ctx.init {
            Init::Junction if ctx.mode == Mode::TranOp && self.uic => ([0.0; 4], false),
            Init::Junction if !self.off => ([self.vcrit, 0.0, 0.0, 0.0], false),
            Init::Junction => ([0.0; 4], false),
            Init::Fix if self.off => ([0.0; 4], false),
            _ => {
                let vbe = ty * ctx.vd(self.bp, self.ep);
                let vbc = ty * ctx.vd(self.bp, self.cp);
                let st = &ctx.state0[self.st..];
                let (vbe, l1) = pnjlim(vbe, st[VBE], self.vt, self.vcrit);
                let (vbc, l2) = pnjlim(vbc, st[VBC], self.vt, self.vcrit);
                let vbx = ty * ctx.vd(self.b, self.cp);
                let vcs = ty * ctx.vd(self.s, self.cp);
                ([vbe, vbc, vbx, vcs], l1 || l2)
            }
        }
    }

    /// The static currents and conductances at `vbe`, `vbc` (polarity
    /// removed): `BJTload`'s junctions, base charge and terminal
    /// currents, before any charge.
    fn statics(&self, vbe: f64, vbc: f64, gmin: f64) -> Statics {
        let csat = self.csat;
        let [cbe, gbe, cben, gben] =
            Bjt::junction(vbe, csat, self.vt * self.nf, self.c2, self.vte, gmin);
        let [cbc, gbc, cbcn, gbcn] =
            Bjt::junction(vbc, csat, self.vt * self.nr, self.c4, self.vtc, gmin);
        let q1 = 1.0 / (1.0 - self.inv_vaf * vbc - self.inv_var * vbe);
        let (qb, dqbdve, dqbdvc) = if self.oik == 0.0 && self.oikr == 0.0 {
            (q1, q1 * q1 * self.inv_var, q1 * q1 * self.inv_vaf)
        } else {
            let q2 = self.oik * cbe + self.oikr * cbc;
            let arg = (1.0 + 4.0 * q2).max(0.0);
            let sqarg = if arg != 0.0 { ryu_math::sqrt(arg) } else { 1.0 };
            let qb = q1 * (1.0 + sqarg) / 2.0;
            (
                qb,
                q1 * (qb * self.inv_var + self.oik * gbe / sqarg),
                q1 * (qb * self.inv_vaf + self.oikr * gbc / sqarg),
            )
        };
        let (cex, gex) = (cbe, gbe);
        let go = (gbc + (cex - cbc) * dqbdvc / qb) / qb;
        Statics {
            cbe,
            gbe,
            cbc,
            gbc,
            qb,
            dqbdve,
            dqbdvc,
            cc: (cex - cbc) / qb - cbc / self.br - cbcn,
            cb: cbe / self.bf + cben + cbc / self.br + cbcn,
            gpi: gbe / self.bf + gben,
            gmu: gbc / self.br + gbcn,
            go,
            gm: (gex - (cex - cbc) * dqbdve / qb) / qb - go,
        }
    }

    /// A junction's ideal and leakage currents and conductances at `v`:
    /// `(c, g, cn, gn)` for saturation current `csat` with thermal
    /// voltage `vtn`, leakage `cl` with `vtl`, gmin across the ideal one
    /// (SPICE3: below `−5·vtn` both are linear in `v`).
    fn junction(v: f64, csat: f64, vtn: f64, cl: f64, vtl: f64, gmin: f64) -> [f64; 4] {
        if v > -5.0 * vtn {
            let ev = ryu_math::exp(v / vtn);
            let (cn, gn) = if cl == 0.0 {
                (0.0, 0.0)
            } else {
                let evn = ryu_math::exp(v / vtl);
                (cl * (evn - 1.0), cl * evn / vtl)
            };
            [csat * (ev - 1.0) + gmin * v, csat * ev / vtn + gmin, cn, gn]
        } else {
            let g = -csat / v + gmin;
            let gn = -cl / v;
            [g * v, g, gn * v, gn]
        }
    }
}

/// A transistor's static currents and conductances at its junction
/// voltages.
struct Statics {
    cbe: f64,
    gbe: f64,
    cbc: f64,
    gbc: f64,
    qb: f64,
    dqbdve: f64,
    dqbdvc: f64,
    cc: f64,
    cb: f64,
    gpi: f64,
    gmu: f64,
    go: f64,
    gm: f64,
}

impl Device for Bjt {
    fn name(&self) -> &str {
        &self.name
    }

    fn internal_nodes(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.gcpr > 0.0 {
            out.push("collector");
        }
        if self.has_base_resistance() {
            out.push("base");
        }
        if self.gepr > 0.0 {
            out.push("emitter");
        }
        out
    }

    fn set_internal_nodes(&mut self, first: Var) {
        let mut next = first;
        if self.gcpr > 0.0 {
            self.cp = next;
            next += 1;
        }
        if self.has_base_resistance() {
            self.bp = next;
            next += 1;
        }
        if self.gepr > 0.0 {
            self.ep = next;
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
        let gmin = ctx.gmin;
        let ([vbe, vbc, vbx, vcs], limited) = self.voltages(ctx);
        if limited {
            ctx.unconverged(&self.name);
        }
        let Statics {
            cbe,
            gbe,
            cbc,
            gbc,
            qb,
            dqbdve,
            dqbdvc,
            cc,
            cb,
            gpi,
            gmu,
            go,
            gm,
        } = self.statics(vbe, vbc, gmin);
        let (mut cc, mut cb) = (cc, cb);
        let gx = if self.has_base_resistance() {
            let mut rx = self.rbpr + self.rbpi / qb;
            if self.xjrb != 0.0 {
                let arg1 = (cb / self.xjrb).max(1e-9);
                let arg2 =
                    (-1.0 + ryu_math::sqrt(1.0 + 14.59025 * arg1)) / 2.4317 / ryu_math::sqrt(arg1);
                let t = ryu_math::tan(arg2);
                rx = self.rbpr + 3.0 * self.rbpi * (t - arg2) / arg2 / t / t;
            }
            if rx != 0.0 { 1.0 / rx } else { 0.0 }
        } else {
            0.0
        };
        let (mut gpi, mut gmu) = (gpi, gmu);
        // The charges: diffusion (tf modulated by xtf, vtf, itf) and
        // depletion, and the substrate's.
        let (mut cbe_q, mut gbe_q, mut geqcb) = (cbe, gbe, 0.0);
        if self.tf != 0.0 && vbe > 0.0 {
            let (mut argtf, mut arg2, mut arg3) = (0.0, 0.0, 0.0);
            if self.xtf != 0.0 {
                argtf = self.xtf;
                if self.ovtf != 0.0 {
                    argtf *= ryu_math::exp(vbc * self.ovtf);
                }
                arg2 = argtf;
                if self.xjtf != 0.0 {
                    let temp = cbe / (cbe + self.xjtf);
                    argtf = argtf * temp * temp;
                    arg2 = argtf * (3.0 - temp - temp);
                }
                arg3 = cbe * argtf * self.ovtf;
            }
            cbe_q = cbe * (1.0 + argtf) / qb;
            gbe_q = (gbe * (1.0 + arg2) - cbe_q * dqbdve) / qb;
            geqcb = self.tf * (arg3 - cbe_q * dqbdvc) / qb;
        }
        let (qde, cde) = self.be.at(vbe);
        let (qdc, cdc) = self.bc.at(vbc);
        let (qbx, capbx) = self.bx.at(vbx);
        let (qcs, capcs) = if self.czcs == 0.0 {
            (0.0, 0.0)
        } else if vcs < 0.0 {
            let arg = 1.0 - vcs / self.ps;
            let sarg = pow_neg(arg, self.xms);
            (
                self.ps * self.czcs * (1.0 - arg * sarg) / (1.0 - self.xms),
                self.czcs * sarg,
            )
        } else {
            (
                vcs * self.czcs * (1.0 + self.xms * vcs / (2.0 * self.ps)),
                self.czcs * (1.0 + self.xms * vcs / self.ps),
            )
        };
        let capbe = self.tf * gbe_q + cde;
        let capbc = self.tr * gbc + cdc;
        let s0 = &mut ctx.state0[st..];
        s0[VBE] = vbe;
        s0[VBC] = vbc;
        s0[GPI] = gpi;
        s0[GMU] = gmu;
        s0[GM] = gm;
        s0[GO] = go;
        s0[GX] = gx;
        s0[CC] = cc;
        s0[CB] = cb;
        s0[GEQCB] = geqcb;
        s0[CAPBE] = capbe;
        s0[CAPBC] = capbc;
        s0[CAPCS] = capcs;
        s0[CAPBX] = capbx;
        s0[QBE] = self.tf * cbe_q + qde;
        s0[QBC] = self.tr * cbc + qdc;
        s0[QCS] = qcs;
        s0[QBX] = qbx;
        let (mut gccs, mut geqbx) = (0.0, 0.0);
        if ctx.mode == Mode::Tran {
            let (geq, _) = ctx.integrate(st + QBE, capbe);
            geqcb *= ctx.integration.ag[0];
            gpi += geq;
            cb += ctx.state0[st + QBE + 1];
            let (geq, _) = ctx.integrate(st + QBC, capbc);
            gmu += geq;
            cb += ctx.state0[st + QBC + 1];
            cc -= ctx.state0[st + QBC + 1];
            gccs = ctx.integrate(st + QCS, capcs).0;
            geqbx = ctx.integrate(st + QBX, capbx).0;
        } else {
            geqcb = 0.0;
            for q in [QBE, QBC, QCS, QBX] {
                ctx.state0[st + q + 1] = 0.0;
            }
        }

        // The companion's currents and its matrix (BJTload's order).
        let ty = self.polarity;
        let s0 = &ctx.state0[st..];
        let ceqcs = ty * (s0[QCS + 1] - vcs * gccs);
        let ceqbx = ty * (s0[QBX + 1] - vbx * geqbx);
        let ceqbe = ty * (cc + cb - vbe * (gm + go + gpi) + vbc * (go - geqcb));
        let ceqbc = ty * (-cc + vbe * (gm + go) - vbc * (gmu + go));
        let (c, b, e, s, cp, bp, ep) = (self.c, self.b, self.e, self.s, self.cp, self.bp, self.ep);
        ctx.rhs(b, -ceqbx);
        ctx.rhs(cp, ceqcs + ceqbx + ceqbc);
        ctx.rhs(bp, -ceqbe - ceqbc);
        ctx.rhs(ep, ceqbe);
        ctx.rhs(s, -ceqcs);
        let (gcpr, gepr) = (self.gcpr, self.gepr);
        ctx.add(c, c, gcpr);
        ctx.add(b, b, gx + geqbx);
        ctx.add(e, e, gepr);
        ctx.add(cp, cp, gmu + go + gcpr + gccs + geqbx);
        ctx.add(bp, bp, gx + gpi + gmu + geqcb);
        ctx.add(ep, ep, gpi + gepr + gm + go);
        ctx.add(c, cp, -gcpr);
        ctx.add(b, bp, -gx);
        ctx.add(e, ep, -gepr);
        ctx.add(cp, c, -gcpr);
        ctx.add(cp, bp, -gmu + gm);
        ctx.add(cp, ep, -gm - go);
        ctx.add(bp, b, -gx);
        ctx.add(bp, cp, -gmu - geqcb);
        ctx.add(bp, ep, -gpi);
        ctx.add(ep, e, -gepr);
        ctx.add(ep, cp, -go + geqcb);
        ctx.add(ep, bp, -gpi - gm - geqcb);
        ctx.add(s, s, gccs);
        ctx.add(cp, s, -gccs);
        ctx.add(s, cp, -gccs);
        ctx.add(b, cp, -geqbx);
        ctx.add(cp, b, -geqbx);
    }

    /// `BJTconvTest`'s comparison, at the new solution: the collector
    /// and base currents there against `cc + (gm + go)·Δvbe −
    /// (go + gmu)·Δvbc` and `cb + gpi·Δvbe + gmu·Δvbc`.
    fn conv_test(&self, ctx: &Conv) -> bool {
        let s0 = &ctx.state0[self.st..];
        let ty = self.polarity;
        let vbe = ty * ctx.vd(self.bp, self.ep);
        let vbc = ty * ctx.vd(self.bp, self.cp);
        let (dbe, dbc) = (vbe - s0[VBE], vbc - s0[VBC]);
        let (gpi, gmu, gm, go) = (s0[GPI], s0[GMU], s0[GM], s0[GO]);
        let cchat = s0[CC] + (gm + go) * dbe - (go + gmu) * dbc;
        let cbhat = s0[CB] + gpi * dbe + gmu * dbc;
        let now = self.statics(vbe, vbc, ctx.gmin);
        ctx.current(cchat, now.cc) && ctx.current(cbhat, now.cb)
    }

    fn ac_load(&self, ctx: &mut AcLoad) {
        let s0 = &ctx.state0[self.st..];
        let (gpi, gmu, gm, go, gx) = (s0[GPI], s0[GMU], s0[GM], s0[GO], s0[GX]);
        let w = ctx.omega;
        let (xcpi, xcmu, xcbx, xccs, xcmcb) = (
            s0[CAPBE] * w,
            s0[CAPBC] * w,
            s0[CAPBX] * w,
            s0[CAPCS] * w,
            s0[GEQCB] * w,
        );
        let (c, b, e, s, cp, bp, ep) = (self.c, self.b, self.e, self.s, self.cp, self.bp, self.ep);
        let (gcpr, gepr) = (self.gcpr, self.gepr);
        let y = C64::new;
        ctx.add(c, c, y(gcpr, 0.0));
        ctx.add(b, b, y(gx, xcbx));
        ctx.add(e, e, y(gepr, 0.0));
        ctx.add(cp, cp, y(gmu + go + gcpr, xcmu + xccs + xcbx));
        ctx.add(bp, bp, y(gx + gpi + gmu, xcpi + xcmu + xcmcb));
        ctx.add(ep, ep, y(gpi + gepr + gm + go, xcpi));
        ctx.add(c, cp, y(-gcpr, 0.0));
        ctx.add(b, bp, y(-gx, 0.0));
        ctx.add(e, ep, y(-gepr, 0.0));
        ctx.add(cp, c, y(-gcpr, 0.0));
        ctx.add(cp, bp, y(-gmu + gm, -xcmu));
        ctx.add(cp, ep, y(-gm - go, 0.0));
        ctx.add(bp, b, y(-gx, 0.0));
        ctx.add(bp, cp, y(-gmu, -xcmu - xcmcb));
        ctx.add(bp, ep, y(-gpi, -xcpi));
        ctx.add(ep, e, y(-gepr, 0.0));
        ctx.add(ep, cp, y(-go, xcmcb));
        ctx.add(ep, bp, y(-gpi - gm, -xcpi - xcmcb));
        ctx.add(s, s, y(0.0, xccs));
        ctx.add(cp, s, y(0.0, -xccs));
        ctx.add(s, cp, y(0.0, -xccs));
        ctx.add(b, cp, y(0.0, -xcbx));
        ctx.add(cp, b, y(0.0, -xcbx));
    }

    fn trunc(&self, ctx: &Trunc) -> f64 {
        if !self.has_charge() {
            return f64::INFINITY;
        }
        [QBE, QBC, QCS, QBX]
            .iter()
            .map(|q| ctx.terr(self.st + q))
            .fold(f64::INFINITY, f64::min)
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
                what: "model qm's excess phase ptf = 30".into(),
                file: None,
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
    /// `BJTconvTest`'s comparison by hand: an NPN at vbe 0.7 V, vce
    /// 5 V. Its collector and base currents are exponential in vbe, so
    /// 0.5 mV on the base passes and 2 mV fails, as the diode's does.
    #[test]
    fn the_current_test_compares_collector_and_base() {
        use crate::dev::testing::{conv, settle};
        let q = Bjt::new("q1", [1, 2, 0, 0], &model("npn", &[]), 1.0, false, ROOM).unwrap();
        let x = [0.0, 5.0, 0.7];
        let states = settle(&q, &x);
        assert!(conv(&q, &x, &states));
        assert!(conv(&q, &[0.0, 5.0, 0.7005], &states));
        assert!(!conv(&q, &[0.0, 5.0, 0.702], &states));
    }
}
