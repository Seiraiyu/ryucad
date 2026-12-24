//! A flattened circuit (ryueda 12.B): what the engine simulates. The
//! parser's `netlist::Circuit` keeps subcircuits, parameters and
//! expressions as written; `flatten` expands every instance, evaluates
//! every parameter and resolves every model, giving this. Names are
//! lower-cased and joined by `.` through instances (`x1.r2`, node
//! `x1.mid`); node 0 is ground (`0`, and `gnd` as ngspice reads it).

use crate::expr::Expr;
use std::collections::BTreeMap;

/// A node's index: 0 is ground, 1..=n the others in `Flat::nodes`'s
/// order.
pub type Node = usize;

#[derive(Clone, Debug, PartialEq)]
pub struct Flat {
    /// Each node's name by index; `nodes[0]` is `"0"`.
    pub nodes: Vec<String>,
    pub elements: Vec<FlatElement>,
    /// What was read but isn't simulated: model parameters the engine
    /// doesn't use (`Error::Unsupported`), never a refusal.
    pub warnings: Vec<crate::Error>,
    /// The circuit's temperature and the models' nominal one, °C
    /// (`.temp`, `.options temp= tnom=`; 27 by default).
    pub temp: f64,
    pub tnom: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FlatElement {
    /// Lower-case, through its instances: `x1.r2`.
    pub name: String,
    /// The line of the text that wrote it.
    pub line: usize,
    pub kind: FlatKind,
}

/// A model card's evaluated parameters: lower-case names, SPICE's own
/// spellings (`is`, `bf`, `vto` …). The device reads what it takes and
/// applies its defaults.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelParams {
    pub name: String,
    /// Lower-case: `d`, `npn`, `pnp`, `nmos`, `pmos`, `sw`, `csw`.
    pub kind: String,
    pub values: BTreeMap<String, f64>,
    /// The card's line.
    pub line: usize,
}

impl ModelParams {
    pub fn get(&self, name: &str) -> Option<f64> {
        self.values.get(name).copied()
    }

    /// `name`'s value, else `default`.
    pub fn or(&self, name: &str, default: f64) -> f64 {
        self.get(name).unwrap_or(default)
    }
}

/// A source's waveform as written: each argument, `None` where it was
/// left out. Defaults that depend on the transient's step and stop
/// (`PULSE`'s rise, fall, width and period) are applied by the source
/// when it runs.
#[derive(Clone, Debug, PartialEq)]
pub enum Wave {
    /// `v1 v2 td tr tf pw per`.
    Pulse([Option<f64>; 7]),
    /// `vo va freq td theta phase`.
    Sin([Option<f64>; 6]),
    /// `v1 v2 td1 tau1 td2 tau2`.
    Exp([Option<f64>; 6]),
    /// `(t, v)` pairs, times non-decreasing.
    Pwl(Vec<(f64, f64)>),
}

/// An independent source's values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceValues {
    /// The DC value (its waveform's value at 0 when only a wave is given).
    pub dc: f64,
    /// AC magnitude and phase in degrees (0 and 0 when not given).
    pub ac_mag: f64,
    pub ac_phase: f64,
    pub wave: Option<Wave>,
}

/// A MOSFET instance's geometry, metres and square metres; `m` the
/// multiplier. `None` takes the model's or SPICE's default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MosGeometry {
    pub l: Option<f64>,
    pub w: Option<f64>,
    pub ad: f64,
    pub as_: f64,
    pub pd: f64,
    pub ps: f64,
    pub nrd: f64,
    pub nrs: f64,
    pub m: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FlatKind {
    R {
        a: Node,
        b: Node,
        r: f64,
    },
    C {
        a: Node,
        b: Node,
        c: f64,
        ic: Option<f64>,
    },
    L {
        a: Node,
        b: Node,
        l: f64,
        ic: Option<f64>,
    },
    /// Couples two inductors by their element names.
    K {
        l1: String,
        l2: String,
        k: f64,
    },
    V {
        p: Node,
        n: Node,
        src: SourceValues,
    },
    I {
        p: Node,
        n: Node,
        src: SourceValues,
    },
    /// Voltage-controlled voltage source.
    E {
        p: Node,
        n: Node,
        cp: Node,
        cn: Node,
        gain: f64,
    },
    /// Current-controlled current source: the current through `vname`.
    F {
        p: Node,
        n: Node,
        vname: String,
        gain: f64,
    },
    /// Voltage-controlled current source.
    G {
        p: Node,
        n: Node,
        cp: Node,
        cn: Node,
        gain: f64,
    },
    /// Current-controlled voltage source.
    H {
        p: Node,
        n: Node,
        vname: String,
        gain: f64,
    },
    /// A behavioural source, its expression's parameters folded in and
    /// its `V()` and `I()` naming flat nodes and sources.
    B {
        p: Node,
        n: Node,
        voltage: bool,
        expr: Expr,
    },
    D {
        a: Node,
        k: Node,
        model: ModelParams,
        area: f64,
        off: bool,
        ic: Option<f64>,
    },
    /// `s` is 0 when the substrate isn't given.
    Q {
        c: Node,
        b: Node,
        e: Node,
        s: Node,
        model: ModelParams,
        area: f64,
        off: bool,
    },
    M {
        d: Node,
        g: Node,
        s: Node,
        b: Node,
        model: ModelParams,
        geometry: MosGeometry,
        off: bool,
    },
    /// Voltage-controlled switch.
    S {
        p: Node,
        n: Node,
        cp: Node,
        cn: Node,
        model: ModelParams,
        on: Option<bool>,
    },
    /// Current-controlled switch.
    W {
        p: Node,
        n: Node,
        vname: String,
        model: ModelParams,
        on: Option<bool>,
    },
    /// Lossless line: port 1 `a1 b1`, port 2 `a2 b2`.
    T {
        a1: Node,
        b1: Node,
        a2: Node,
        b2: Node,
        z0: f64,
        td: f64,
    },
}

impl Wave {
    /// The value at time `t`, as SPICE3's `VSRCload` gives it (ngspice's
    /// `SIN` holds `vo + va·sin(phase)` before its delay). Defaults that
    /// depend on the transient take `tstep` and `tstop`.
    pub fn value(&self, t: f64, tstep: f64, tstop: f64) -> f64 {
        use std::f64::consts::PI;
        match self {
            Wave::Pulse(a) => {
                let v1 = a[0].unwrap_or(0.0);
                let v2 = a[1].unwrap_or(0.0);
                let td = a[2].unwrap_or(0.0);
                let tr = a[3].filter(|x| *x > 0.0).unwrap_or(tstep);
                let tf = a[4].filter(|x| *x > 0.0).unwrap_or(tstep);
                let pw = a[5].unwrap_or(tstop);
                let per = a[6].filter(|x| *x > 0.0).unwrap_or(tstop);
                let mut time = t - td;
                if time <= 0.0 {
                    return v1;
                }
                if per > 0.0 && time > per {
                    time -= per * (time / per).floor();
                }
                if time <= tr {
                    if tr > 0.0 {
                        v1 + (v2 - v1) * time / tr
                    } else {
                        v2
                    }
                } else if time <= tr + pw {
                    v2
                } else if time <= tr + pw + tf {
                    if tf > 0.0 {
                        v2 + (v1 - v2) * (time - tr - pw) / tf
                    } else {
                        v1
                    }
                } else {
                    v1
                }
            }
            Wave::Sin(a) => {
                let vo = a[0].unwrap_or(0.0);
                let va = a[1].unwrap_or(0.0);
                let freq = a[2].unwrap_or(if tstop > 0.0 { 1.0 / tstop } else { 0.0 });
                let td = a[3].unwrap_or(0.0);
                let theta = a[4].unwrap_or(0.0);
                let phase = a[5].unwrap_or(0.0) * PI / 180.0;
                if t <= td {
                    vo + va * ryu_math::sin(phase)
                } else {
                    let time = t - td;
                    vo + va
                        * ryu_math::sin(2.0 * PI * freq * time + phase)
                        * ryu_math::exp(-time * theta)
                }
            }
            Wave::Exp(a) => {
                let v1 = a[0].unwrap_or(0.0);
                let v2 = a[1].unwrap_or(0.0);
                let td1 = a[2].unwrap_or(0.0);
                let tau1 = a[3].filter(|x| *x > 0.0).unwrap_or(tstep);
                let td2 = a[4].unwrap_or(td1 + tstep);
                let tau2 = a[5].filter(|x| *x > 0.0).unwrap_or(tstep);
                if t <= td1 {
                    v1
                } else if t <= td2 {
                    v1 + (v2 - v1) * (1.0 - ryu_math::exp(-(t - td1) / tau1))
                } else {
                    v1 + (v2 - v1) * (1.0 - ryu_math::exp(-(t - td1) / tau1))
                        + (v1 - v2) * (1.0 - ryu_math::exp(-(t - td2) / tau2))
                }
            }
            Wave::Pwl(points) => {
                let Some(&(t0, v0)) = points.first() else {
                    return 0.0;
                };
                if t <= t0 {
                    return v0;
                }
                for w in points.windows(2) {
                    let ((ta, va), (tb, vb)) = (w[0], w[1]);
                    if t <= tb {
                        return if tb > ta {
                            va + (vb - va) * (t - ta) / (tb - ta)
                        } else {
                            vb
                        };
                    }
                }
                points.last().map_or(0.0, |p| p.1)
            }
        }
    }

    /// The times in `(0, tstop]` where the wave has a corner, ascending,
    /// each once.
    pub fn breakpoints(&self, tstep: f64, tstop: f64) -> Vec<f64> {
        let mut out = Vec::new();
        match self {
            Wave::Pulse(a) => {
                let td = a[2].unwrap_or(0.0);
                let tr = a[3].filter(|x| *x > 0.0).unwrap_or(tstep);
                let tf = a[4].filter(|x| *x > 0.0).unwrap_or(tstep);
                let pw = a[5].unwrap_or(tstop);
                let per = a[6].filter(|x| *x > 0.0).unwrap_or(tstop);
                let mut start = td;
                // Every period's four corners, up to the stop.
                while start <= tstop {
                    for c in [start, start + tr, start + tr + pw, start + tr + pw + tf] {
                        out.push(c);
                    }
                    if per <= 0.0 {
                        break;
                    }
                    start += per;
                }
            }
            Wave::Sin(a) => out.push(a[3].unwrap_or(0.0)),
            Wave::Exp(a) => {
                let td1 = a[2].unwrap_or(0.0);
                out.push(td1);
                out.push(a[4].unwrap_or(td1 + tstep));
            }
            Wave::Pwl(points) => out.extend(points.iter().map(|p| p.0)),
        }
        out.retain(|t| *t > 0.0 && *t <= tstop);
        out.sort_by(f64::total_cmp);
        out.dedup();
        out
    }
}

impl Flat {
    /// The nodes with no DC path to ground, in index order (ryueda
    /// 22.E): the matrix of a circuit with one is singular at its
    /// operating point. Resistors, inductors, voltage sources (`V`, `E`,
    /// `H`, a voltage `B`), switches, junctions (a diode; a BJT's
    /// base to collector and to emitter; a MOSFET's drain and source to
    /// its bulk) and a line's two conductors conduct; capacitors,
    /// current sources (`I`, `F`, `G`, a current `B`), a BJT's substrate
    /// and a MOSFET's gate don't.
    pub fn floating(&self) -> Vec<Node> {
        let mut up: Vec<usize> = (0..self.nodes.len()).collect();
        fn root(up: &mut [usize], mut x: usize) -> usize {
            while up[x] != x {
                up[x] = up[up[x]];
                x = up[x];
            }
            x
        }
        fn join(up: &mut [usize], a: Node, b: Node) {
            let (ra, rb) = (root(up, a), root(up, b));
            if ra != rb {
                up[ra.max(rb)] = ra.min(rb);
            }
        }
        for e in &self.elements {
            match &e.kind {
                FlatKind::R { a, b, .. } | FlatKind::L { a, b, .. } => join(&mut up, *a, *b),
                FlatKind::V { p, n, .. }
                | FlatKind::E { p, n, .. }
                | FlatKind::H { p, n, .. }
                | FlatKind::S { p, n, .. }
                | FlatKind::W { p, n, .. } => join(&mut up, *p, *n),
                FlatKind::B {
                    p,
                    n,
                    voltage: true,
                    ..
                } => join(&mut up, *p, *n),
                FlatKind::D { a, k, .. } => join(&mut up, *a, *k),
                FlatKind::Q { c, b, e, .. } => {
                    join(&mut up, *b, *c);
                    join(&mut up, *b, *e);
                }
                FlatKind::M { d, s, b, .. } => {
                    join(&mut up, *d, *b);
                    join(&mut up, *s, *b);
                }
                FlatKind::T { a1, b1, a2, b2, .. } => {
                    join(&mut up, *a1, *a2);
                    join(&mut up, *b1, *b2);
                }
                FlatKind::C { .. }
                | FlatKind::I { .. }
                | FlatKind::F { .. }
                | FlatKind::G { .. }
                | FlatKind::B { .. }
                | FlatKind::K { .. } => {}
            }
        }
        let ground = root(&mut up, 0);
        (1..self.nodes.len())
            .filter(|i| root(&mut up, *i) != ground)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pulse_rises_holds_falls_and_repeats() {
        let w = Wave::Pulse([
            Some(0.0),
            Some(5.0),
            Some(1.0),
            Some(1.0),
            Some(1.0),
            Some(2.0),
            Some(10.0),
        ]);
        let v = |t| w.value(t, 0.1, 30.0);
        assert_eq!((v(0.0), v(1.0), v(1.5), v(2.0)), (0.0, 0.0, 2.5, 5.0));
        assert_eq!((v(4.0), v(4.5), v(5.0), v(9.0)), (5.0, 2.5, 0.0, 0.0));
        assert_eq!(v(11.5), 2.5);
        assert_eq!(w.breakpoints(0.1, 12.0), [1.0, 2.0, 4.0, 5.0, 11.0, 12.0]);
    }

    #[test]
    fn defaults_follow_the_transient() {
        // PULSE(0 1): rise and fall of one step, width and period the stop.
        let w = Wave::Pulse([Some(0.0), Some(1.0), None, None, None, None, None]);
        assert_eq!(w.value(0.05, 0.1, 1.0), 0.5);
        assert_eq!(w.value(0.5, 0.1, 1.0), 1.0);
        let s = Wave::Sin([Some(1.0), Some(2.0), None, None, None, Some(90.0)]);
        assert_eq!(s.value(0.0, 0.1, 1.0), 3.0);
        let e = Wave::Exp([Some(0.0), Some(1.0), None, Some(1.0), Some(100.0), None]);
        assert!((e.value(1.0, 0.1, 10.0) - (1.0 - ryu_math::exp(-1.0))).abs() < 1e-15);
    }

    #[test]
    fn a_piecewise_line_interpolates_and_holds_its_ends() {
        let w = Wave::Pwl(vec![(1.0, 0.0), (2.0, 4.0), (2.0, 1.0), (3.0, 1.0)]);
        let v = |t| w.value(t, 0.1, 5.0);
        assert_eq!((v(0.0), v(1.5), v(2.5), v(9.0)), (0.0, 2.0, 1.0, 1.0));
        assert_eq!(w.breakpoints(0.1, 5.0), [1.0, 2.0, 3.0]);
    }
}
