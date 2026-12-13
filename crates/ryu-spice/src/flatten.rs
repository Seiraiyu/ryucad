//! A `netlist::Circuit` into a `circuit::Flat` (ryueda 12.B): every
//! instance expanded, every parameter and value evaluated, every model
//! resolved.
//!
//! Names inside an instance are prefixed with its name (`x1.r2`, node
//! `x1.mid`, and `x1.x2.r1` through two); `0` and `gnd` are ground
//! everywhere. Models and subcircuits are looked up by name in the
//! innermost definition first, then outwards to the top level.
//! Parameters are scoped by instance: an instance sees its own, then its
//! caller's, out to the top level's.
//!
//! Node 0 is `"0"`; the others are numbered in the order they are first
//! met, reading the flattened elements in order and each element's
//! nodes in SPICE's order. That order fixes the unknowns' order for the
//! whole engine.

use crate::Error;
use crate::circuit::{
    Flat, FlatElement, FlatKind, ModelParams, MosGeometry, Node, SourceValues, Wave,
};
use crate::expr::Expr;
use crate::netlist::{
    Circuit, Element, ElementKind, Model, Source, Subckt, WaveKind, in_file, value,
};
use std::collections::BTreeMap;

/// What a run changes in the circuit as written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overrides {
    /// Top-level `.param`s replaced, by name (lower-case).
    pub params: BTreeMap<String, f64>,
    /// Independent sources' DC values replaced, by flat name.
    pub sources: BTreeMap<String, f64>,
    /// The circuit's temperature, °C.
    pub temp: Option<f64>,
}

/// One level of definitions: the top level or a subcircuit's body.
#[derive(Clone, Copy)]
struct Defs<'a> {
    elements: &'a [Element],
    models: &'a [Model],
    subckts: &'a [Subckt],
}

impl<'a> Defs<'a> {
    fn of(s: &'a Subckt) -> Defs<'a> {
        Defs {
            elements: &s.elements,
            models: &s.models,
            subckts: &s.subckts,
        }
    }
}

/// An instance's parameters, then its caller's.
struct Scope<'p> {
    vars: BTreeMap<String, f64>,
    parent: Option<&'p Scope<'p>>,
}

impl Scope<'_> {
    fn get(&self, name: &str) -> Option<f64> {
        self.vars
            .get(name)
            .copied()
            .or_else(|| self.parent.and_then(|p| p.get(name)))
    }
}

/// Where an element is being expanded: the name prefix of its instance,
/// its ports' flat names, and the subcircuits open (to refuse
/// recursion).
struct Inst<'a> {
    prefix: String,
    ports: BTreeMap<String, String>,
    open: Vec<&'a Subckt>,
}

impl Inst<'_> {
    /// A node's flat name.
    fn node(&self, local: &str) -> String {
        if local == "0" || local == "gnd" {
            return "0".to_owned();
        }
        match self.ports.get(local) {
            Some(flat) => flat.clone(),
            None => format!("{}{local}", self.prefix),
        }
    }
}

/// A check left for when every element is known: a name an element
/// reads that must name another (an element's line and file).
enum Later {
    Source(String, usize, Option<String>),
    Branch(String, usize, Option<String>),
    Inductor(String, usize, Option<String>),
    Node(String, usize, Option<String>),
}

struct Ctx<'a> {
    temp: f64,
    nodes: Vec<String>,
    index: BTreeMap<String, Node>,
    elements: Vec<FlatElement>,
    names: BTreeMap<String, usize>,
    later: Vec<Later>,
    sources: &'a BTreeMap<String, f64>,
    /// Element lines expanded so far, instances included, and how many
    /// may be.
    expanded: u64,
    cap: u64,
}

/// The engine's element kinds a model type can be: refused otherwise.
const MODEL_KINDS: [(char, &[&str]); 5] = [
    ('d', &["d"]),
    ('q', &["npn", "pnp"]),
    ('m', &["nmos", "pmos"]),
    ('s', &["sw"]),
    ('w', &["csw"]),
];

/// Flattens `c` with `ov` applied, within `Limits::default()`'s
/// `elements` (`flatten_capped`). Overrides must name what the circuit
/// has: a parameter or source it doesn't is `Error::Undefined` at line 0
/// (not from the text).
pub fn flatten(c: &Circuit, ov: &Overrides) -> Result<Flat, Error> {
    flatten_capped(c, ov, crate::core::Limits::default().elements)
}

/// `flatten`, expanding at most `elements` element lines, every
/// instance's own and the instance lines themselves counted (so nested
/// subcircuits can't multiply into unbounded work, even empty ones):
/// more is `Error::CapExceeded` naming `elements`, found before the
/// work is done rather than after.
pub fn flatten_capped(c: &Circuit, ov: &Overrides, elements: u64) -> Result<Flat, Error> {
    let option = |name: &str| {
        c.options
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| *v)
    };
    let temp = ov
        .temp
        .or(c.temp)
        .or_else(|| option("temp"))
        .unwrap_or(27.0);
    let tnom = option("tnom").unwrap_or(27.0);
    for name in ov.params.keys() {
        if !c.params.iter().any(|p| &p.name == name) {
            return Err(undefined(0, "param", name));
        }
    }
    let mut cx = Ctx {
        temp,
        nodes: vec!["0".to_owned()],
        index: BTreeMap::from([("0".to_owned(), 0)]),
        elements: Vec::new(),
        names: BTreeMap::new(),
        later: Vec::new(),
        sources: &ov.sources,
        expanded: 0,
        cap: elements,
    };
    let top = Defs {
        elements: &c.elements,
        models: &c.models,
        subckts: &c.subckts,
    };
    let mut scope = Scope {
        vars: BTreeMap::new(),
        parent: None,
    };
    for p in &c.params {
        let v = match ov.params.get(&p.name) {
            Some(v) => *v,
            None => cx
                .eval(&p.value, &scope, &format!(".param {}", p.name), p.line)
                .map_err(|e| in_file(e, p.file.as_deref()))?,
        };
        scope.vars.insert(p.name.clone(), v);
    }
    let inst = Inst {
        prefix: String::new(),
        ports: BTreeMap::new(),
        open: Vec::new(),
    };
    cx.expand(&[top], &inst, &scope)?;
    cx.check()?;
    for name in ov.sources.keys() {
        let known = cx
            .elements
            .iter()
            .any(|e| &e.name == name && matches!(e.kind, FlatKind::V { .. } | FlatKind::I { .. }));
        if !known {
            return Err(undefined(0, "source", name));
        }
    }
    Ok(Flat {
        nodes: cx.nodes,
        elements: cx.elements,
        warnings: c.warnings.clone(),
        temp,
        tnom,
    })
}

fn undefined(line: usize, what: &'static str, name: &str) -> Error {
    Error::Undefined {
        line,
        what,
        name: name.to_owned(),
        file: None,
    }
}

fn perr(line: usize, message: String) -> Error {
    Error::Parse {
        line,
        message,
        file: None,
    }
}

impl<'a> Ctx<'a> {
    /// A parameter's value in `scope` (`temper` the circuit's
    /// temperature).
    fn get(&self, scope: &Scope, name: &str) -> Option<f64> {
        scope
            .get(name)
            .or_else(|| (name == "temper").then_some(self.temp))
    }

    /// `e`'s value in `scope`, finite. `who` names what it is for.
    fn eval(&self, e: &Expr, scope: &Scope, who: &str, line: usize) -> Result<f64, Error> {
        if let Some(p) = e
            .params()
            .into_iter()
            .find(|p| self.get(scope, p).is_none())
        {
            return Err(undefined(line, "param", &p));
        }
        let v = e
            .eval(&|p| self.get(scope, p))
            .map_err(|m| perr(line, format!("{who}: {m}")))?;
        if !v.is_finite() {
            return Err(perr(line, format!("{who}'s value {v} isn't finite")));
        }
        Ok(v)
    }

    fn opt(
        &self,
        e: &Option<Expr>,
        scope: &Scope,
        who: &str,
        line: usize,
    ) -> Result<Option<f64>, Error> {
        e.as_ref()
            .map(|e| self.eval(e, scope, who, line))
            .transpose()
    }

    /// A node's number, numbering it if it is new.
    fn node(&mut self, flat: String) -> Node {
        if let Some(&n) = self.index.get(&flat) {
            return n;
        }
        let n = self.nodes.len();
        self.index.insert(flat.clone(), n);
        self.nodes.push(flat);
        n
    }

    /// Expands the innermost definitions of `chain` as `inst`.
    fn expand(&mut self, chain: &[Defs<'a>], inst: &Inst<'a>, scope: &Scope) -> Result<(), Error> {
        let here = chain[chain.len() - 1];
        for el in here.elements {
            self.expanded += 1;
            if self.expanded > self.cap {
                return Err(Error::CapExceeded {
                    cap: "elements",
                    limit: self.cap,
                });
            }
            self.element(el, chain, inst, scope)
                .map_err(|e| in_file(e, el.file.as_deref()))?;
        }
        Ok(())
    }

    /// A model by name, innermost definition first, its parameters
    /// evaluated in `scope`.
    fn model(
        &self,
        name: &str,
        chain: &[Defs<'a>],
        scope: &Scope,
    ) -> Option<Result<ModelParams, Error>> {
        let m = chain
            .iter()
            .rev()
            .find_map(|d| d.models.iter().find(|m| m.name == name))?;
        let mut values = BTreeMap::new();
        for (k, e) in &m.params {
            match self.eval(e, scope, &format!(".model {}'s {k}", m.name), m.line) {
                Ok(v) => {
                    values.insert(k.clone(), v);
                }
                Err(e) => return Some(Err(in_file(e, m.file.as_deref()))),
            }
        }
        Some(Ok(ModelParams {
            name: m.name.clone(),
            kind: m.kind.clone(),
            values,
            line: m.line,
        }))
    }

    /// The model `el` names, of a kind its letter takes.
    fn model_for(
        &self,
        el: &Element,
        name: &str,
        chain: &[Defs<'a>],
        scope: &Scope,
    ) -> Result<ModelParams, Error> {
        let m = self
            .model(name, chain, scope)
            .ok_or_else(|| undefined(el.line, "model", name))??;
        let letter = el.name.chars().next().unwrap_or(' ');
        let kinds = MODEL_KINDS
            .iter()
            .find(|(l, _)| *l == letter)
            .map_or(&[][..], |(_, k)| *k);
        if !kinds.contains(&m.kind.as_str()) {
            return Err(Error::Unsupported {
                line: el.line,
                what: format!("{}'s model {} of type {}", el.name, m.name, m.kind),
                file: None,
            });
        }
        Ok(m)
    }

    fn source(
        &self,
        s: &Source,
        flat: &str,
        scope: &Scope,
        line: usize,
    ) -> Result<SourceValues, Error> {
        let wave = match &s.wave {
            None => None,
            Some(w) => {
                let v = w
                    .args
                    .iter()
                    .map(|a| self.eval(a, scope, flat, line))
                    .collect::<Result<Vec<f64>, Error>>()?;
                let fixed =
                    |n: usize| -> Vec<Option<f64>> { (0..n).map(|i| v.get(i).copied()).collect() };
                Some(match w.kind {
                    WaveKind::Pulse => Wave::Pulse(fixed(7).try_into().expect("seven")),
                    WaveKind::Sin => Wave::Sin(fixed(6).try_into().expect("six")),
                    WaveKind::Exp => Wave::Exp(fixed(6).try_into().expect("six")),
                    WaveKind::Pwl => {
                        let pts: Vec<(f64, f64)> = v.chunks(2).map(|p| (p[0], p[1])).collect();
                        if let Some(w) = pts.windows(2).find(|w| w[1].0 < w[0].0) {
                            return Err(perr(
                                line,
                                format!("{flat}'s PWL time {} comes after {}", w[1].0, w[0].0),
                            ));
                        }
                        Wave::Pwl(pts)
                    }
                })
            }
        };
        // Without a DC value, the wave's value at 0 (ngspice's rule).
        let dc = match (self.sources.get(flat), &s.dc, &wave) {
            (Some(v), _, _) => *v,
            (None, Some(e), _) => self.eval(e, scope, flat, line)?,
            (None, None, Some(w)) => w.value(0.0, 0.0, 0.0),
            (None, None, None) => 0.0,
        };
        let (ac_mag, ac_phase) = match &s.ac {
            None => (0.0, 0.0),
            Some((m, p)) => (
                self.eval(m, scope, flat, line)?,
                self.opt(p, scope, flat, line)?.unwrap_or(0.0),
            ),
        };
        Ok(SourceValues {
            dc,
            ac_mag,
            ac_phase,
            wave,
        })
    }

    /// An instance's parameters: its own values, then its definition's
    /// defaults it doesn't give, both evaluated in the caller's scope
    /// (a default seeing those before it), then the definition's
    /// `.param`s.
    fn instance_scope<'p>(
        &self,
        el: &Element,
        given: &[(String, Expr)],
        sub: &Subckt,
        caller: &'p Scope<'p>,
    ) -> Result<Scope<'p>, Error> {
        let mut s = Scope {
            vars: BTreeMap::new(),
            parent: Some(caller),
        };
        for (k, e) in given {
            if !sub.defaults.iter().any(|(d, _)| d == k) {
                return Err(undefined(el.line, "param", &format!("{k} of {}", sub.name)));
            }
            let v = self.eval(e, caller, &format!("{}'s {k}", el.name), el.line)?;
            s.vars.insert(k.clone(), v);
        }
        for (k, e) in &sub.defaults {
            if !s.vars.contains_key(k) {
                let v = self
                    .eval(e, &s, &format!(".subckt {}'s {k}", sub.name), sub.line)
                    .map_err(|e| in_file(e, sub.file.as_deref()))?;
                s.vars.insert(k.clone(), v);
            }
        }
        for p in &sub.params {
            let v = self
                .eval(&p.value, &s, &format!(".param {}", p.name), p.line)
                .map_err(|e| in_file(e, p.file.as_deref()))?;
            s.vars.insert(p.name.clone(), v);
        }
        Ok(s)
    }

    fn element(
        &mut self,
        el: &Element,
        chain: &[Defs<'a>],
        inst: &Inst<'a>,
        scope: &Scope,
    ) -> Result<(), Error> {
        let line = el.line;
        let name = format!("{}{}", inst.prefix, el.name);
        let file = el.file.clone();
        if let ElementKind::X { subckt, params } = &el.kind {
            let (level, sub) = chain
                .iter()
                .enumerate()
                .rev()
                .find_map(|(i, d)| d.subckts.iter().find(|s| &s.name == subckt).map(|s| (i, s)))
                .ok_or_else(|| undefined(line, "subckt", subckt))?;
            if inst.open.iter().any(|o| std::ptr::eq(*o, sub)) {
                return Err(perr(line, format!("recursive subcircuit {}", sub.name)));
            }
            if el.nodes.len() != sub.ports.len() {
                return Err(perr(
                    line,
                    format!(
                        "{} has {} nodes, {} has {} ports",
                        el.name,
                        el.nodes.len(),
                        sub.name,
                        sub.ports.len()
                    ),
                ));
            }
            let inner = self.instance_scope(el, params, sub, scope)?;
            let mut open = inst.open.clone();
            open.push(sub);
            let child = Inst {
                prefix: format!("{name}."),
                ports: sub
                    .ports
                    .iter()
                    .zip(&el.nodes)
                    .map(|(p, n)| (p.clone(), inst.node(n)))
                    .collect(),
                open,
            };
            let mut sub_chain = chain[..=level].to_vec();
            sub_chain.push(Defs::of(sub));
            return self.expand(&sub_chain, &child, &inner);
        }
        if self.names.insert(name.clone(), line).is_some() {
            return Err(perr(line, format!("{name} is written twice")));
        }
        let mut nodes: Vec<Node> = Vec::new();
        for n in &el.nodes {
            let flat = inst.node(n);
            nodes.push(self.node(flat));
        }
        let flat_name = |s: &str| format!("{}{s}", inst.prefix);
        let kind = match &el.kind {
            ElementKind::R { r } => FlatKind::R {
                a: nodes[0],
                b: nodes[1],
                r: self.eval(r, scope, &name, line)?,
            },
            ElementKind::C { c, ic } => FlatKind::C {
                a: nodes[0],
                b: nodes[1],
                c: self.eval(c, scope, &name, line)?,
                ic: self.opt(ic, scope, &name, line)?,
            },
            ElementKind::L { l, ic } => FlatKind::L {
                a: nodes[0],
                b: nodes[1],
                l: self.eval(l, scope, &name, line)?,
                ic: self.opt(ic, scope, &name, line)?,
            },
            ElementKind::K { l1, l2, k } => {
                let (l1, l2) = (flat_name(l1), flat_name(l2));
                self.later
                    .push(Later::Inductor(l1.clone(), line, file.clone()));
                self.later
                    .push(Later::Inductor(l2.clone(), line, file.clone()));
                FlatKind::K {
                    l1,
                    l2,
                    k: self.eval(k, scope, &name, line)?,
                }
            }
            ElementKind::V(s) => FlatKind::V {
                p: nodes[0],
                n: nodes[1],
                src: self.source(s, &name, scope, line)?,
            },
            ElementKind::I(s) => FlatKind::I {
                p: nodes[0],
                n: nodes[1],
                src: self.source(s, &name, scope, line)?,
            },
            ElementKind::E { gain } => FlatKind::E {
                p: nodes[0],
                n: nodes[1],
                cp: nodes[2],
                cn: nodes[3],
                gain: self.eval(gain, scope, &name, line)?,
            },
            ElementKind::G { gain } => FlatKind::G {
                p: nodes[0],
                n: nodes[1],
                cp: nodes[2],
                cn: nodes[3],
                gain: self.eval(gain, scope, &name, line)?,
            },
            ElementKind::F { vname, gain } | ElementKind::H { vname, gain } => {
                let vname = flat_name(vname);
                self.later
                    .push(Later::Source(vname.clone(), line, file.clone()));
                let (p, n, gain) = (nodes[0], nodes[1], self.eval(gain, scope, &name, line)?);
                if matches!(el.kind, ElementKind::F { .. }) {
                    FlatKind::F { p, n, vname, gain }
                } else {
                    FlatKind::H { p, n, vname, gain }
                }
            }
            ElementKind::B { voltage, expr } => {
                let e = expr.substitute(&|p| self.get(scope, p));
                if let Some(p) = e.params().first() {
                    return Err(undefined(line, "param", p));
                }
                let e = e.rename(&|n| inst.node(n), &flat_name);
                for n in e.nodes() {
                    self.later.push(Later::Node(n, line, file.clone()));
                }
                for s in e.sources() {
                    self.later.push(Later::Branch(s, line, file.clone()));
                }
                FlatKind::B {
                    p: nodes[0],
                    n: nodes[1],
                    voltage: *voltage,
                    expr: e,
                }
            }
            ElementKind::D {
                model,
                area,
                off,
                ic,
            } => FlatKind::D {
                a: nodes[0],
                k: nodes[1],
                model: self.model_for(el, model, chain, scope)?,
                area: self.opt(area, scope, &name, line)?.unwrap_or(1.0),
                off: *off,
                ic: self.opt(ic, scope, &name, line)?,
            },
            ElementKind::Q { words, area, off } => {
                // `c b e model [area]` when the fourth word names a model,
                // else `c b e s model [area]`.
                let has_model =
                    |w: &str| chain.iter().any(|d| d.models.iter().any(|m| m.name == w));
                let (s, model, rest) = if has_model(&words[0]) {
                    (0, &words[0], &words[1..])
                } else {
                    let model = words
                        .get(1)
                        .ok_or_else(|| undefined(line, "model", &words[0]))?;
                    let s = self.node(inst.node(&words[0]));
                    (s, model, &words[2..])
                };
                if let Some(w) = rest.get(1) {
                    return Err(perr(line, format!("{}: unexpected {w}", el.name)));
                }
                let area = match rest.first() {
                    Some(w) => Some(value(w).map_err(|m| perr(line, format!("{name}: {m}")))?),
                    None => area.clone(),
                };
                FlatKind::Q {
                    c: nodes[0],
                    b: nodes[1],
                    e: nodes[2],
                    s,
                    model: self.model_for(el, model, chain, scope)?,
                    area: self.opt(&area, scope, &name, line)?.unwrap_or(1.0),
                    off: *off,
                }
            }
            ElementKind::M { model, values, off } => {
                let o = |e: &Option<Expr>| self.opt(e, scope, &name, line);
                FlatKind::M {
                    d: nodes[0],
                    g: nodes[1],
                    s: nodes[2],
                    b: nodes[3],
                    model: self.model_for(el, model, chain, scope)?,
                    geometry: MosGeometry {
                        l: o(&values.l)?,
                        w: o(&values.w)?,
                        ad: o(&values.ad)?.unwrap_or(0.0),
                        as_: o(&values.as_)?.unwrap_or(0.0),
                        pd: o(&values.pd)?.unwrap_or(0.0),
                        ps: o(&values.ps)?.unwrap_or(0.0),
                        nrd: o(&values.nrd)?.unwrap_or(0.0),
                        nrs: o(&values.nrs)?.unwrap_or(0.0),
                        m: o(&values.m)?.unwrap_or(1.0),
                    },
                    off: *off,
                }
            }
            ElementKind::S { model, on } => FlatKind::S {
                p: nodes[0],
                n: nodes[1],
                cp: nodes[2],
                cn: nodes[3],
                model: self.model_for(el, model, chain, scope)?,
                on: *on,
            },
            ElementKind::W { vname, model, on } => {
                let vname = flat_name(vname);
                self.later
                    .push(Later::Source(vname.clone(), line, file.clone()));
                FlatKind::W {
                    p: nodes[0],
                    n: nodes[1],
                    vname,
                    model: self.model_for(el, model, chain, scope)?,
                    on: *on,
                }
            }
            ElementKind::T { z0, td, f, nl } => {
                // td, else nl/f with nl a quarter wave by default.
                let td = match (
                    self.opt(td, scope, &name, line)?,
                    self.opt(f, scope, &name, line)?,
                ) {
                    (Some(td), _) => td,
                    (None, Some(f)) => self.opt(nl, scope, &name, line)?.unwrap_or(0.25) / f,
                    (None, None) => return Err(perr(line, format!("{name} has neither td nor f"))),
                };
                FlatKind::T {
                    a1: nodes[0],
                    b1: nodes[1],
                    a2: nodes[2],
                    b2: nodes[3],
                    z0: self.eval(z0, scope, &name, line)?,
                    td,
                }
            }
            ElementKind::X { .. } => unreachable!("expanded above"),
        };
        self.elements.push(FlatElement { name, line, kind });
        Ok(())
    }
}

impl Ctx<'_> {
    /// The names elements read, now every element is known: `F`, `H`
    /// and `W` name a voltage source; `B`'s `I()` an element with a
    /// branch current (`V`, `L`, `E`, `H`, or a voltage `B`); `K` two
    /// inductors; `B`'s `V()` nodes some element connects.
    fn check(&self) -> Result<(), Error> {
        let kind = |n: &str| self.elements.iter().find(|e| e.name == n).map(|e| &e.kind);
        for l in &self.later {
            let (ok, what, name, line, file) = match l {
                Later::Source(n, line, f) => (
                    matches!(kind(n), Some(FlatKind::V { .. })),
                    "source",
                    n,
                    line,
                    f,
                ),
                Later::Branch(n, line, f) => (
                    matches!(
                        kind(n),
                        Some(
                            FlatKind::V { .. }
                                | FlatKind::L { .. }
                                | FlatKind::E { .. }
                                | FlatKind::H { .. }
                                | FlatKind::B { voltage: true, .. }
                        )
                    ),
                    "source",
                    n,
                    line,
                    f,
                ),
                Later::Inductor(n, line, f) => (
                    matches!(kind(n), Some(FlatKind::L { .. })),
                    "inductor",
                    n,
                    line,
                    f,
                ),
                Later::Node(n, line, f) => (self.index.contains_key(n), "node", n, line, f),
            };
            if !ok {
                return Err(in_file(undefined(*line, what, name), file.as_deref()));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netlist::{ParseOptions, parse};

    fn read(text: &str) -> Circuit {
        let none = |_: &str, _: Option<&str>| None;
        parse(
            text.as_bytes(),
            &ParseOptions {
                title: true,
                include: &none,
            },
        )
        .unwrap()
    }

    fn flat(text: &str) -> Result<Flat, Error> {
        flatten(&read(text), &Overrides::default())
    }

    fn find<'f>(f: &'f Flat, name: &str) -> &'f FlatKind {
        &f.elements.iter().find(|e| e.name == name).unwrap().kind
    }

    #[test]
    fn a_divider_flattens_with_its_nodes_in_order() {
        let f = flat("divider\nV1 in 0 10\nR1 in out 1k\nR2 out GND {2*1k}\n").unwrap();
        assert_eq!(f.nodes, ["0", "in", "out"]);
        assert_eq!(
            *find(&f, "v1"),
            FlatKind::V {
                p: 1,
                n: 0,
                src: SourceValues {
                    dc: 10.0,
                    ..SourceValues::default()
                }
            }
        );
        assert_eq!(*find(&f, "r2"), FlatKind::R { a: 2, b: 0, r: 2e3 });
        assert_eq!((f.temp, f.tnom), (27.0, 27.0));
        assert_eq!(f.elements[1].line, 3);
    }

    #[test]
    fn nested_subcircuits_take_their_parameters() {
        let f = flat(
            "t\n.param scale=2\n\
             .subckt leg a b params: r=1k half={r/2}\nR1 a mid {half}\nR2 mid b {half*scale}\n.ends\n\
             .subckt pair in out params: r=10\nX1 in m leg r={r}\nX2 m out leg\n.ends\n\
             X1 1 2 pair r=100\nX2 1 0 pair\n",
        )
        .unwrap();
        assert_eq!(
            *find(&f, "x1.x1.r1"),
            FlatKind::R {
                a: 1,
                b: 2,
                r: 50.0
            }
        );
        assert_eq!(
            f.nodes,
            [
                "0",
                "1",
                "x1.x1.mid",
                "x1.m",
                "x1.x2.mid",
                "2",
                "x2.x1.mid",
                "x2.m",
                "x2.x2.mid"
            ]
        );
        // The inner instance takes its default, not the outer's value.
        assert_eq!(
            *find(&f, "x1.x2.r2"),
            FlatKind::R {
                a: 4,
                b: 5,
                r: 1000.0
            }
        );
        assert_eq!(*find(&f, "x2.x1.r1"), FlatKind::R { a: 1, b: 6, r: 5.0 });
        assert_eq!(
            *find(&f, "x2.x2.r2"),
            FlatKind::R {
                a: 8,
                b: 0,
                r: 1000.0
            }
        );
    }

    #[test]
    fn overrides_replace_params_sources_and_temperature() {
        let c = read("t\n.param a=1 b={a*2}\nV1 1 0 {b}\nR1 1 0 {temper}\n.temp 50\n");
        assert_eq!(
            *find(&flatten(&c, &Overrides::default()).unwrap(), "r1"),
            FlatKind::R {
                a: 1,
                b: 0,
                r: 50.0
            }
        );
        let ov = Overrides {
            params: BTreeMap::from([("a".into(), 5.0)]),
            sources: BTreeMap::new(),
            temp: Some(100.0),
        };
        let f = flatten(&c, &ov).unwrap();
        let FlatKind::V { src, .. } = find(&f, "v1") else {
            panic!()
        };
        assert_eq!(src.dc, 10.0);
        assert_eq!(
            (f.temp, find(&f, "r1")),
            (
                100.0,
                &FlatKind::R {
                    a: 1,
                    b: 0,
                    r: 100.0
                }
            )
        );
        let ov = Overrides {
            sources: BTreeMap::from([("v1".into(), 3.0)]),
            ..Overrides::default()
        };
        let FlatKind::V { src, .. } = find(&flatten(&c, &ov).unwrap(), "v1").clone() else {
            panic!()
        };
        assert_eq!(src.dc, 3.0);
        let bad = Overrides {
            params: BTreeMap::from([("zz".into(), 3.0)]),
            ..Overrides::default()
        };
        assert_eq!(flatten(&c, &bad), Err(undefined(0, "param", "zz")));
        let c = read("t\nR1 1 0 1\n.options temp=40 tnom=30\n");
        let f = flatten(&c, &Overrides::default()).unwrap();
        assert_eq!((f.temp, f.tnom), (40.0, 30.0));
    }

    #[test]
    fn models_inside_a_subcircuit_shadow_the_top_levels() {
        let f = flat(
            "t\n.model dm d is=1e-14\n.subckt s a k params: n=2\n.model dm d is=1e-15 n={n}\nD1 a k dm\n.ends\n\
             D1 1 0 dm 2\nX1 1 0 s n=3\n",
        )
        .unwrap();
        let FlatKind::D { model, area, .. } = find(&f, "d1") else {
            panic!()
        };
        assert_eq!((model.get("is"), model.line, *area), (Some(1e-14), 2, 2.0));
        let FlatKind::D { model, area, .. } = find(&f, "x1.d1") else {
            panic!()
        };
        assert_eq!(
            (model.get("is"), model.get("n"), model.line, *area),
            (Some(1e-15), Some(3.0), 4, 1.0)
        );
        assert_eq!((model.name.as_str(), model.kind.as_str()), ("dm", "d"));
    }

    #[test]
    fn a_fourth_word_that_names_a_model_means_no_substrate() {
        let f = flat("t\n.model qn npn bf=100\nQ1 c b e qn\nQ2 c b e sub qn 2\nQ3 c b e qn 3\n")
            .unwrap();
        let q = |n: &str| match find(&f, n) {
            FlatKind::Q { s, area, model, .. } => (*s, *area, model.get("bf")),
            k => panic!("{k:?}"),
        };
        assert_eq!(q("q1"), (0, 1.0, Some(100.0)));
        assert_eq!(q("q2"), (4, 2.0, Some(100.0)));
        assert_eq!(q("q3"), (0, 3.0, Some(100.0)));
        assert_eq!(f.nodes[4], "sub");
    }

    #[test]
    fn behavioural_sources_name_flat_nodes_and_sources() {
        let f = flat(
            "t\n.subckt amp in out params: g=4\nVs in x 0\nE1 out 0 POLY(1) x 0 1 {g}\n\
             G1 out 0 TABLE {V(x)} = (0, 0) (1, g)\nB1 out 0 V=V(in)*I(vs)*g\n.ends\nX1 a b amp\nR1 b 0 1\n",
        )
        .unwrap();
        let b = |n: &str| match find(&f, n) {
            FlatKind::B { expr, voltage, .. } => (expr.clone(), *voltage),
            k => panic!("{k:?}"),
        };
        assert_eq!(
            b("x1.e1"),
            (crate::expr::parse("1 + 4*V(x1.x, 0)").unwrap(), true)
        );
        assert_eq!(
            b("x1.g1"),
            (
                crate::expr::parse("table(V(x1.x), 0, 0, 1, 4)").unwrap(),
                false
            )
        );
        assert_eq!(
            b("x1.b1"),
            (crate::expr::parse("V(a)*I(x1.vs)*4").unwrap(), true)
        );
    }

    #[test]
    fn sources_take_their_wave_and_its_value_at_zero() {
        let f = flat(
            "t\nV1 1 0 pulse(2 5 1n)\nV2 2 0 sin(1 1 1k 0 0 90) ac 2\nV3 3 0 pwl(0 4 1 5)\nV4 4 0 dc 1 exp(0 1)\n",
        )
        .unwrap();
        let s = |n: &str| match find(&f, n) {
            FlatKind::V { src, .. } => src.clone(),
            k => panic!("{k:?}"),
        };
        assert_eq!(s("v1").dc, 2.0);
        assert_eq!(
            s("v1").wave,
            Some(Wave::Pulse([
                Some(2.0),
                Some(5.0),
                Some(1e-9),
                None,
                None,
                None,
                None
            ]))
        );
        assert_eq!(
            (s("v2").dc, s("v2").ac_mag, s("v2").ac_phase),
            (2.0, 2.0, 0.0)
        );
        assert_eq!(s("v3").wave, Some(Wave::Pwl(vec![(0.0, 4.0), (1.0, 5.0)])));
        assert_eq!(s("v3").dc, 4.0);
        assert_eq!(s("v4").dc, 1.0);
    }

    #[test]
    fn every_other_kind_flattens() {
        let f = flat(
            "t\n.model nm nmos level=1\n.model sm sw vt=1\n.model wm csw it=1m\n\
             Vs 1 0 1\nL1 1 2 1u ic=1m\nL2 2 0 2u\nK1 L1 L2 0.5\nC1 2 0 1p\nF1 3 0 vs 2\nH1 4 0 Vs 3\n\
             E1 5 0 1 0 2\nG1 6 0 1 0 1m\nM1 7 1 0 0 nm l=1u w=2u\nS1 8 0 1 0 sm off\nW1 9 0 vs wm\n\
             T1 1 0 2 0 z0=50 f=1meg\n",
        )
        .unwrap();
        assert_eq!(
            *find(&f, "k1"),
            FlatKind::K {
                l1: "l1".into(),
                l2: "l2".into(),
                k: 0.5
            }
        );
        assert_eq!(
            *find(&f, "h1"),
            FlatKind::H {
                p: 4,
                n: 0,
                vname: "vs".into(),
                gain: 3.0
            }
        );
        assert_eq!(
            *find(&f, "e1"),
            FlatKind::E {
                p: 5,
                n: 0,
                cp: 1,
                cn: 0,
                gain: 2.0
            }
        );
        let FlatKind::M { geometry, .. } = find(&f, "m1") else {
            panic!()
        };
        assert_eq!(
            (geometry.l, geometry.w, geometry.m, geometry.ad),
            (Some(1e-6), Some(2e-6), 1.0, 0.0)
        );
        let FlatKind::S { on, .. } = find(&f, "s1") else {
            panic!()
        };
        assert_eq!(*on, Some(false));
        assert_eq!(
            *find(&f, "t1"),
            FlatKind::T {
                a1: 1,
                b1: 0,
                a2: 2,
                b2: 0,
                z0: 50.0,
                td: 0.25e-6
            }
        );
        assert_eq!(f.elements.len(), 13);
    }

    #[test]
    fn every_refusal_has_its_kind_and_line() {
        let err = |t: &str| flat(t).unwrap_err();
        let c = read("t\nV1 1 0 1\n");
        let bad = Overrides {
            sources: BTreeMap::from([("v9".into(), 3.0)]),
            ..Overrides::default()
        };
        assert_eq!(flatten(&c, &bad), Err(undefined(0, "source", "v9")));
        assert_eq!(err("t\nR1 1 0 {nope}\n"), undefined(2, "param", "nope"));
        assert_eq!(
            err("t\n.param a={b}\n.param b=1\nR1 1 0 1\n"),
            undefined(2, "param", "b")
        );
        assert_eq!(err("t\n.param a={b} b={a}\n"), undefined(2, "param", "b"));
        assert_eq!(err("t\nD1 1 0 dx\n"), undefined(2, "model", "dx"));
        assert_eq!(err("t\nX1 1 0 nosub\n"), undefined(2, "subckt", "nosub"));
        assert_eq!(
            err("t\nF1 1 0 vx 2\nR1 1 0 1\n"),
            undefined(2, "source", "vx")
        );
        assert_eq!(
            err("t\nR9 1 0 1\nF1 1 0 r9 2\n"),
            undefined(3, "source", "r9")
        );
        assert_eq!(
            err("t\nK1 L1 L2 0.5\nL1 1 0 1\n"),
            undefined(2, "inductor", "l2")
        );
        assert_eq!(err("t\nB1 1 0 v=V(zz)\n"), undefined(2, "node", "zz"));
        assert_eq!(err("t\nB1 1 0 v=I(vq)\n"), undefined(2, "source", "vq"));
        assert_eq!(err("t\nB1 1 0 v={k}*2\n"), undefined(2, "param", "k"));
        assert_eq!(
            err("t\n.subckt a 1\nX1 1 b\n.ends\n.subckt b 1\nX1 1 a\n.ends\nX1 1 a\n"),
            perr(6, "recursive subcircuit a".into())
        );
        assert_eq!(
            err("t\nR1 1 0 {1/0}\n"),
            perr(2, "r1's value inf isn't finite".into())
        );
        assert_eq!(
            err("t\nR1 1 0 1\nr1 2 0 1\n"),
            perr(3, "r1 is written twice".into())
        );
        assert_eq!(
            err("t\n.subckt s a b\n.ends\nX1 1 s\n"),
            perr(4, "x1 has 1 nodes, s has 2 ports".into())
        );
        assert_eq!(
            err("t\nT1 1 0 2 0 z0=50\n"),
            perr(2, "t1 has neither td nor f".into())
        );
        assert_eq!(
            err("t\nV1 1 0 pwl(1 0 0 1)\n"),
            perr(2, "v1's PWL time 0 comes after 1".into())
        );
        assert_eq!(
            err("t\n.model qn pnp\nD1 1 0 qn\n"),
            Error::Unsupported {
                line: 3,
                what: "d1's model qn of type pnp".into(),
                file: None,
            }
        );
        assert_eq!(
            err("t\n.subckt s a params: k=1\n.ends\nX1 1 s j=2\n"),
            undefined(4, "param", "j of s")
        );
        assert_eq!(
            err("t\nQ1 c b e nomodel\n"),
            undefined(2, "model", "nomodel")
        );
        assert_eq!(
            err("t\n.param p={V(a)}\n"),
            perr(2, ".param p: V(a) in a parameter's value".into())
        );
    }

    #[test]
    fn refusals_inside_an_included_file_name_it() {
        let files = |p: &str, _: Option<&str>| {
            (p == "m.lib").then(|| b"* m\n.model dq npn bf={nope}\n".to_vec())
        };
        let c = parse(
            b"t\n.include m.lib\nQ1 1 2 0 dq\n",
            &ParseOptions {
                title: true,
                include: &files,
            },
        )
        .unwrap();
        let e = flatten(&c, &Overrides::default()).unwrap_err();
        assert_eq!(
            e,
            Error::Undefined {
                line: 2,
                what: "param",
                name: "nope (in m.lib)".into(),
                file: Some("m.lib".into())
            }
        );
        assert_eq!(e.file(), Some("m.lib"));
    }

    /// Ten nested subcircuits of ten instances each would be 10^10
    /// instances of an empty one: the cap counts every line expanded,
    /// instances too, so the expansion stops at it.
    #[test]
    fn nested_instances_stop_at_the_element_cap() {
        let mut text = String::from("bomb\n.subckt s0 a\n.ends\n");
        for k in 1..=10 {
            text.push_str(&format!(".subckt s{k} a\n"));
            for i in 0..10 {
                text.push_str(&format!("X{i} a s{}\n", k - 1));
            }
            text.push_str(".ends\n");
        }
        text.push_str("X1 n s10\nR1 n 0 1\n");
        let c = read(&text);
        assert_eq!(
            flatten_capped(&c, &Overrides::default(), 1000),
            Err(Error::CapExceeded {
                cap: "elements",
                limit: 1000
            })
        );
        let small = read("ok\nR1 n 0 1\nR2 n 0 1\n");
        assert!(flatten_capped(&small, &Overrides::default(), 2).is_ok());
        assert!(flatten_capped(&small, &Overrides::default(), 1).is_err());
    }
}
