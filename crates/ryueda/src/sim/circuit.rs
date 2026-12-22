//! A testbench's circuit (design 1144, 12.C): the design's flattened
//! netlist, cut to the testbench's scope, with each placed part as its
//! binding (or the R, C or L its category and value say it is), and the
//! testbench's sources, loads and analyses, written as SPICE text with
//! the model files it includes. What runs is that text, and `sim
//! netlist` answers the same text with its includes made absolute, so
//! another simulator reads what ryueda ran.
//!
//! Nothing in the text depends on the order files were read: parts go
//! in order of their flat references, nets and elements are named from
//! their references, and the same inputs always give the same bytes.
//!
//! A part is in the circuit by its binding: a built-in (`r c l v i d`)
//! with its value (the binding's value parameter, else the placed value,
//! which overrides the library's), or a model in its library's
//! `library/spice/`, a subcircuit instantiated with the binding's pins
//! in its ports' order. A placed parameter overrides the binding's
//! parameter of the same name. A part without a binding is an R, C or L
//! when its category says so (or its prefix, when it has no category),
//! it has two pins and its value reads in that unit, as KiCad infers
//! them; any other part is left out with `sim_model_missing`, a warning.
//! A part whose binding excludes it, or whose own `sim` parameter is
//! `exclude`, is left out. Every part reached is listed with how it
//! simulates, and those inferred, excluded or left out apart too.

use super::bench::{
    AnalysisKind, Bench, Load, LoadKind, SWITCH_ROFF, SWITCH_RON, SourceDef, SourceKind, Wave,
};
use super::refusal::{LeftOut, LeftOutNet, Names};
use super::resolve::{self, Def};
use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use crate::id::Id;
use crate::libcomp::{Builtin, LibComp};
use crate::library::Library;
use crate::netlist::{Netlist, Occurrence};
use crate::project::{Project, SELF};
use crate::source::join;
use ryu_doc::units::Dim;
use ryueda_parts::category::Category;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// A model file a circuit includes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Included {
    /// Its path from the project's root (`library/spice/ryu_i2c.lib`,
    /// `../passives/library/spice/r.lib`).
    pub path: String,
    pub blake3: String,
    pub bytes: Arc<[u8]>,
}

/// What a probe reads from a run's waveforms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Vector {
    /// A vector by the engine's name (`v(sda)`, `i(vp_rise)`).
    Named(String),
    /// The ground net's voltage: zero throughout.
    Ground,
}

/// A testbench's circuit.
#[derive(Clone, Debug, Default)]
pub struct Built {
    /// The text's title and its comments naming the nodes.
    head: String,
    /// The files the text includes at its top level, in order, by the
    /// names it includes them by.
    top: Vec<String>,
    /// The rest: model cards, parts, the testbench's elements, the
    /// analyses' cards and `.end`.
    body: String,
    /// Every file the run may include, by the name an include names it
    /// by: the top level's (`library/spice/x.lib`, `lib/<alias>/spice/x.lib`)
    /// and the plain names those files include (`x_parts.lib`).
    pub includes: BTreeMap<String, Included>,
    /// What the text's names stand for, for refusals.
    pub names: Names,
    /// Each probe's vector, in the testbench's order.
    pub probes: Vec<(Id, Vector)>,
    /// The analyses, in the order of their cards.
    pub analyses: Vec<Id>,
    /// Every part reached, in order of its reference, with how it
    /// simulates (`how`: `bound`, `inferred`, `excluded` or `missing`)
    /// and what it runs as: a built-in and its value, or a model and its
    /// file (round sim-1).
    pub parts: Vec<Value>,
    /// Parts given a built-in from their category and value.
    pub inferred: Vec<Value>,
    /// Parts left out on purpose.
    pub excluded: Vec<Value>,
    /// Parts left out for want of a model.
    pub missing: Vec<Value>,
    /// What building it found that doesn't stop a run.
    pub warnings: Vec<Fault>,
    /// Nets with no DC path to ground that a part left out touched, each
    /// tied to ground by [`TIE_OHMS`] (22.E): `{net, left_out, ohms}`.
    pub ties: Vec<Value>,
}

impl Built {
    /// The text that runs: includes by their names.
    pub fn text(&self) -> String {
        self.text_with(|name, _| name.to_owned())
    }

    /// The text with each top-level include as an absolute path below
    /// `root`, the project's folder, quoted: what another simulator
    /// reads. Model files include each other by plain names, which
    /// resolve beside the including file.
    pub fn text_absolute(&self, root: &std::path::Path) -> String {
        self.text_with(|_, f| format!("\"{}\"", absolute(root, &f.path).display()))
    }

    fn text_with(&self, path: impl Fn(&str, &Included) -> String) -> String {
        let mut out = self.head.clone();
        for name in &self.top {
            out.push_str(&format!(".include {}\n", path(name, &self.includes[name])));
        }
        out.push_str(&self.body);
        out
    }
}

/// A project path (`library/spice/x.lib`, `../passives/library/...`)
/// below `root`, the project's folder, in the platform's separators.
pub fn absolute(root: &std::path::Path, path: &str) -> std::path::PathBuf {
    path.split('/')
        .fold(root.to_path_buf(), |at, part| at.join(part))
}

/// A SPICE word from a reference: lower-case ASCII letters, digits and
/// `_`, anything else `_`.
pub fn word(text: &str) -> String {
    let w: String = text
        .chars()
        .map(|c| {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if w.is_empty() { "n".to_owned() } else { w }
}

/// Names given out once each: a name asked for twice gets `_2`, `_3`.
#[derive(Default)]
struct Taken(BTreeSet<String>);

impl Taken {
    fn take(&mut self, want: String) -> String {
        if self.0.insert(want.clone()) {
            return want;
        }
        (2..)
            .map(|k| format!("{want}_{k}"))
            .find(|c| self.0.insert(c.clone()))
            .expect("a free name")
    }
}

/// One line of text: control characters as spaces.
fn line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// `text` in `dim`'s SI unit as SPICE reads it, or `invalid_document`
/// at `pointer`.
fn number(text: &str, dim: Dim, pointer: &str) -> Result<String> {
    super::value::read(text, dim)
        .map(|d| d.to_string())
        .ok_or_else(|| {
            Error::new(
                Code::InvalidDocument,
                format!("{text:?} at {pointer} isn't a {}", dim.name()),
            )
            .with("pointer", pointer)
            .with("reason", "bad_value")
        })
}

/// The time a switch's control takes to change: short beside any step a
/// testbench takes, so the switch flips at its time.
const SWITCH_EDGE: f64 = 1e-12;

/// A tie's resistance to ground: 1 GΩ, far above any part a bench
/// holds, so it fixes a floating net's level without loading it.
pub const TIE_OHMS: f64 = 1e9;

/// A switch load's cards (`LoadKind::S`): SPICE's voltage-controlled
/// switch between `a` and `z`, its `.model` (`vt` 0.5 V, no hysteresis,
/// the load's `ron` and `roff`), and a PWL source on a control node of its
/// own, 1 V while closed and 0 V while open, each change taking
/// `SWITCH_EDGE` from its time.
fn switch(me: &mut Builder, i: usize, l: &Load, a: &str, z: &str) -> Result<Vec<String>> {
    let at = |k: &str| format!("/loads/{i}/{k}");
    let time = |k: &str, t: &Option<String>| -> Result<Option<f64>> {
        t.as_ref()
            .map(|t| {
                number(t, Dim::TIME, &at(k))
                    .map(|v| v.parse::<f64>().expect("a decimal reads as a number"))
            })
            .transpose()
    };
    let (on, off) = (time("on", &l.on)?, time("off", &l.off)?);
    let ron = number(
        l.ron.as_deref().unwrap_or(SWITCH_RON),
        Dim::RESISTANCE,
        &at("ron"),
    )?;
    let roff = number(
        l.roff.as_deref().unwrap_or(SWITCH_ROFF),
        Dim::RESISTANCE,
        &at("roff"),
    )?;
    // Its states in time: closed (1 V) or open (0 V) from each change on.
    let mut points: Vec<(f64, f64)> = Vec::new();
    let change = |points: &mut Vec<(f64, f64)>, t: f64, to: f64| {
        let from = points.last().map_or(1.0 - to, |p| p.1);
        if t <= 0.0 {
            points.clear();
            points.push((0.0, to));
        } else {
            if points.is_empty() {
                points.push((0.0, from));
            }
            points.push((t, from));
            points.push((t + SWITCH_EDGE, to));
        }
    };
    match (on, off) {
        (Some(on), Some(off)) if off < on => {
            change(&mut points, 0.0, 1.0);
            change(&mut points, off, 0.0);
            change(&mut points, on, 1.0);
        }
        (on, off) => {
            change(&mut points, 0.0, 0.0);
            change(&mut points, on.unwrap_or(0.0), 1.0);
            if let Some(off) = off {
                change(&mut points, off, 0.0);
            }
        }
    }
    let stands = format!("sim/{}/load/{}", me.sim, l.id);
    let name = me.element('s', l.id.as_str(), &stands);
    let ctl = me.nodes.take(format!("{}_ctl", word(l.id.as_str())));
    let source = me.element('v', &format!("{}_ctl", l.id), &stands);
    let model = format!("sw_{}", word(l.id.as_str()));
    let pwl: Vec<String> = points.iter().map(|(t, v)| format!("{t:?} {v:?}")).collect();
    Ok(vec![
        format!(".model {model} sw vt=0.5 vh=0 ron={ron} roff={roff}"),
        format!("{source} {ctl} 0 pwl({})", pwl.join(" ")),
        format!("{name} {a} {z} {ctl} 0 {model}"),
    ])
}

/// A placed component's own parameters, if its file reads.
fn placed_parameters<'a>(p: &'a Project, o: &Occurrence) -> Option<&'a BTreeMap<String, String>> {
    p.conn
        .blocks
        .get(&o.block)?
        .components
        .get(&o.component)?
        .item
        .as_ref()
        .ok()
        .map(|c| &c.parameters)
}

/// What building has made so far.
struct Builder<'a> {
    p: &'a Project,
    design: &'a Id,
    sim: &'a str,
    nodes: Taken,
    /// Each net's node, by the net's index in the netlist.
    node_of: BTreeMap<usize, String>,
    ground: Option<usize>,
    elements: Taken,
    /// Lines naming each node used, by node.
    used: BTreeMap<String, String>,
    out: Built,
    models: Vec<String>,
    parts: Vec<String>,
    /// Pin probes by placed pin (`<occurrence>/<number>`, design-local).
    pin_probes: BTreeMap<String, Id>,
    /// Pin probes' vectors, by probe.
    probed: BTreeMap<Id, String>,
    /// The nets of parts left out, by the net's index, with the part.
    left_out: Vec<(usize, LeftOut)>,
    /// The netlist's nets as every command names them, read once a
    /// circuit (#1757).
    index: crate::netref::Index,
    /// The testbench's own nodes' SPICE names, by node ID (22.E).
    bench_nodes: BTreeMap<String, String>,
    /// Built-in parts' values overridden, by flat reference: what
    /// `--suggest` tries (22.E).
    values: &'a BTreeMap<String, String>,
}

impl Builder<'_> {
    /// Net `i`'s node.
    fn node(&mut self, n: &Netlist, i: usize) -> String {
        if Some(i) == self.ground {
            self.used.insert("0".to_owned(), n.nets[i].id.clone());
            return "0".to_owned();
        }
        if let Some(x) = self.node_of.get(&i) {
            return x.clone();
        }
        let local = crate::board::occ::local(self.design, &n.nets[i].id);
        let x = self.nodes.take(word(&local));
        self.node_of.insert(i, x.clone());
        self.used.insert(x.clone(), n.nets[i].id.clone());
        x
    }

    /// The node of net reference `text` (judged to resolve already).
    fn net(&mut self, n: &Netlist, text: &str) -> Result<String> {
        if let Some(id) = super::bench::bench_node(text) {
            let x = self.bench_nodes.get(id).cloned().ok_or_else(|| {
                Error::new(
                    Code::SimNetNotFound,
                    format!("testbench {} has no node {id}", self.sim),
                )
                .with("net", text)
                .with("sim", self.sim)
                .with("design", self.design)
            })?;
            self.used.insert(x.clone(), text.to_owned());
            return Ok(x);
        }
        // By ID, else by name as every command reads a net (ryueda 18.B).
        let local = match self.index.find(text)? {
            Some(r) => r.local.clone(),
            None => crate::board::occ::local(self.design, text),
        };
        let i = n
            .nets
            .iter()
            .position(|x| crate::board::occ::local(self.design, &x.id) == local)
            .ok_or_else(|| {
                let locals: Vec<String> = n
                    .nets
                    .iter()
                    .map(|x| crate::board::occ::local(self.design, &x.id))
                    .collect();
                Error::new(
                    Code::SimNetNotFound,
                    format!(
                        "design {} has no net {text}; `ryueda sim nets` lists them as a testbench writes them",
                        self.design
                    ),
                )
                .with("net", text)
                .with("sim", self.sim)
                .with("design", self.design)
                .with("closest", super::bench::closest(locals.iter(), text))
            })?;
        Ok(self.node(n, i))
    }

    /// Includes `file` of `lib` at the top level, with every file it
    /// reaches by its plain name; a name reached from two libraries with
    /// different bytes is refused.
    fn include(&mut self, lib: &Library, file: &str) -> Result<()> {
        let name = if lib.alias == SELF {
            format!("library/spice/{file}")
        } else {
            format!("lib/{}/spice/{file}", lib.alias)
        };
        if !self.out.top.contains(&name) {
            self.out.top.push(name.clone());
        }
        let add = |me: &mut Builder, key: String, f: &str| -> Result<()> {
            let Some(sf) = lib.spice.get(f) else {
                return Ok(());
            };
            let path = join(&lib.base, &format!("library/spice/{f}"));
            if let Some(had) = me.out.includes.get(&key) {
                if had.blake3 != sf.blake3 {
                    return Err(Error::new(
                        Code::SimModelAmbiguous,
                        format!(
                            "testbench {}: {key} is both {} and {path}, which differ",
                            me.sim, had.path
                        ),
                    )
                    .with("name", &key)
                    .with("defined", [had.path.clone(), path]));
                }
                return Ok(());
            }
            me.out.names.files.insert(key.clone(), path.clone());
            me.out.includes.insert(
                key,
                Included {
                    path,
                    blake3: sf.blake3.clone(),
                    bytes: sf.bytes.clone(),
                },
            );
            Ok(())
        };
        add(self, name, file)?;
        for f in resolve::reached(lib, file) {
            add(self, f.clone(), &f)?;
        }
        Ok(())
    }

    /// An element's name: its letter, then its reference as a word.
    fn element(&mut self, letter: char, reference: &str, stands_for: &str) -> String {
        let name = self.elements.take(format!("{letter}_{}", word(reference)));
        self.out
            .names
            .elements
            .insert(name.clone(), stands_for.to_owned());
        name
    }
}

/// A part's binding as the circuit takes it.
enum Model<'a> {
    Builtin(Builtin),
    /// A file of `lib` and the definition it reaches.
    File(&'a Library, &'a str, Def<'a>),
}

/// The ties of `me`'s circuit as it stands: each node the flattened
/// text leaves with no DC path to ground (`Flat::floating`) that a part
/// left out touched, tied to `0` by [`TIE_OHMS`], with its warning. A
/// text that doesn't parse or flatten here ties nothing: the run refuses
/// it with the engine's own words.
fn ties(me: &mut Builder, id: &Id) -> Vec<String> {
    let text = me.out.text();
    let files = &me.out.includes;
    let include = |path: &str, _: Option<&str>| files.get(path).map(|f| f.bytes.to_vec());
    let Ok(c) = ryu_spice::netlist::parse(
        text.as_bytes(),
        &ryu_spice::netlist::ParseOptions {
            title: true,
            include: &include,
        },
    ) else {
        return Vec::new();
    };
    let Ok(flat) = ryu_spice::flatten::flatten(&c, &ryu_spice::flatten::Overrides::default())
    else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    for node in flat.floating() {
        let name = flat.nodes[node].clone();
        let Some(at) = me.out.names.left_out.get(&name).cloned() else {
            continue;
        };
        let element = me.elements.take(format!("rtie_{name}"));
        me.out
            .names
            .elements
            .insert(element.clone(), format!("sim/{id}/tie/{name}"));
        lines.push(format!("{element} {name} 0 1e9"));
        let parts: Vec<Value> = at.parts.iter().map(LeftOut::json).collect();
        let who = at
            .parts
            .iter()
            .map(|p| p.refdes.clone().unwrap_or_else(|| p.component.clone()))
            .collect::<Vec<_>>()
            .join(", ");
        me.out.warnings.push(
            Fault::warning(
                Code::SimNetTied,
                format!(
                    "testbench {id}: net {} has no DC path to ground but through parts left out ({who}); it is tied to ground by 1 GΩ",
                    at.net
                ),
            )
            .with("sim", id)
            .with("net", &at.net)
            .with("left_out", &parts)
            .with("ohms", TIE_OHMS),
        );
        me.out
            .ties
            .push(json!({"net": at.net, "left_out": parts, "ohms": TIE_OHMS}));
    }
    lines
}

/// Builds testbench `id`'s circuit from `n`, its design's netlist.
/// The testbench is judged already (`benchcmd::judged`).
pub fn build(p: &Project, n: &Netlist, id: &Id, b: &Bench) -> Result<Built> {
    build_with(p, n, id, b, &BTreeMap::new())
}

/// [`build`], each built-in part `values` names (by flat reference)
/// running with that value text instead of its own (22.E's `--suggest`).
pub fn build_with(
    p: &Project,
    n: &Netlist,
    id: &Id,
    b: &Bench,
    values: &BTreeMap<String, String>,
) -> Result<Built> {
    let mut me = Builder {
        p,
        design: &b.design,
        sim: id.as_str(),
        nodes: Taken(["0".to_owned(), "gnd".to_owned()].into()),
        node_of: BTreeMap::new(),
        ground: None,
        elements: Taken::default(),
        used: BTreeMap::new(),
        out: Built::default(),
        models: Vec::new(),
        parts: Vec::new(),
        pin_probes: BTreeMap::new(),
        probed: BTreeMap::new(),
        left_out: Vec::new(),
        index: {
            let _s = crate::profile::stage("sim.net_index");
            crate::netref::Index::of(n)
        },
        bench_nodes: BTreeMap::new(),
        values,
    };
    // The testbench's own nodes (22.E), `bench_<id>`: refused, not
    // renamed, when a design net's node is that name.
    for (i, bn) in b.nodes.iter().enumerate() {
        let want = format!("bench_{}", word(bn.id.as_str()));
        if let Some(x) = n
            .nets
            .iter()
            .map(|x| crate::board::occ::local(&b.design, &x.id))
            .find(|local| word(local) == want)
        {
            return Err(Error::new(
                Code::InvalidDocument,
                format!(
                    "testbench {id}: node {} would be SPICE's node {want}, which is design {}'s net {x}; give the node another ID",
                    bn.id, b.design
                ),
            )
            .with("pointer", format!("/nodes/{i}"))
            .with("reason", "node_taken")
            .with("entity", x)
            .with("design", &b.design));
        }
        let x = me.nodes.take(want);
        me.bench_nodes.insert(bn.id.to_string(), x);
    }
    let ground = crate::board::occ::local(&b.design, &b.ground);
    me.ground = n
        .nets
        .iter()
        .position(|x| crate::board::occ::local(&b.design, &x.id) == ground);
    me.net(n, &b.ground)?;
    for pr in &b.probes {
        if let Some(pin) = &pr.pin {
            me.pin_probes
                .insert(crate::board::occ::local(&b.design, pin), pr.id.clone());
        }
    }
    for m in &b.models {
        if let Some((alias, name)) = super::bench::model_path(&m.file)
            && let Some(Ok(lib)) = p.libraries.get(alias)
        {
            me.include(lib, name)?;
        }
    }
    let scope = b.scope.as_ref().map(|s| format!("{s}/"));
    let mut occs: Vec<&Occurrence> = n
        .occurrences
        .iter()
        .filter(|o| {
            scope.as_ref().is_none_or(|s| {
                crate::board::occ::local(&b.design, &o.reference).starts_with(s.as_str())
            })
        })
        .collect();
    occs.sort_by(|a, z| a.reference.cmp(&z.reference));
    for o in occs {
        part(&mut me, n, o)?;
    }
    for pr in &b.probes {
        if let Some(pin) = &pr.pin
            && !me.probed.contains_key(&pr.id)
        {
            return Err(Error::new(
                Code::PinNotFound,
                format!(
                    "testbench {id}: probe {} reads pin {pin}, whose part isn't in the circuit",
                    pr.id
                ),
            )
            .with("pin", pin)
            .with("sim", id));
        }
    }
    let bench = bench_elements(&mut me, n, b)?;
    let mut head = format!(
        "* ryueda testbench {id} ({}), design {}\n",
        line(&b.name),
        b.design
    );
    for (node, net) in &me.used {
        head.push_str(&format!("* node {node} = {net}\n"));
    }
    me.out.names.nodes = me.used.clone();
    // The nodes a part left out touches, for a singular matrix's refusal.
    for (i, part) in std::mem::take(&mut me.left_out) {
        let Some(node) = me.node_of.get(&i) else {
            continue;
        };
        let at = me
            .out
            .names
            .left_out
            .entry(node.clone())
            .or_insert_with(|| LeftOutNet {
                net: crate::board::occ::local(&b.design, &n.nets[i].id),
                parts: Vec::new(),
            });
        if !at.parts.contains(&part) {
            at.parts.push(part);
        }
    }
    let mut body = String::new();
    for m in &me.models {
        body.push_str(m);
        body.push('\n');
    }
    for l in &me.parts {
        body.push_str(l);
        body.push('\n');
    }
    for l in &bench {
        body.push_str(l);
        body.push('\n');
    }
    me.out.head = head;
    me.out.body = format!("{body}.end\n");
    // Ties (22.E): only when a part was left out, so a circuit without
    // one costs nothing more.
    if !me.out.names.left_out.is_empty() {
        for line in ties(&mut me, id) {
            body.push_str(&line);
            body.push('\n');
        }
        me.out.body = format!("{body}.end\n");
    }
    for pr in &b.probes {
        let v = if let Some(net) = &pr.net {
            let node = me.net(n, net)?;
            if node == "0" {
                Vector::Ground
            } else {
                Vector::Named(format!("v({node})"))
            }
        } else if pr.pin.is_some() {
            Vector::Named(me.probed[&pr.id].clone())
        } else {
            let s = pr.source.as_ref().expect("a judged probe reads one thing");
            Vector::Named(me.probed[s].clone())
        };
        me.out.probes.push((pr.id.clone(), v));
    }
    Ok(me.out)
}

/// The part `o` as elements of the circuit, or why it is left out.
fn part(me: &mut Builder, n: &Netlist, o: &Occurrence) -> Result<()> {
    let p = me.p;
    let local = crate::board::occ::local(me.design, &o.reference);
    let listed = || json!({"component": o.reference, "refdes": o.refdes, "libcomp": o.of});
    let placed = placed_parameters(p, o);
    let excluded_here = placed
        .and_then(|ps| ps.get("sim"))
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("exclude"));
    if excluded_here {
        let mut v = listed();
        v["by"] = json!("parameter");
        me.out.excluded.push(v.clone());
        v["how"] = json!("excluded");
        me.out.parts.push(v);
        leave_out(me, o, "excluded");
        return Ok(());
    }
    let lc = crate::erc::placed_libcomp(p, &o.of).and_then(|l| l.item.as_ref().ok());
    let lib = crate::erc::of_ref(&o.of).and_then(|r| p.home(&r).ok());
    let (Some(lc), Some(lib)) = (lc, lib) else {
        return missing(me, o, listed(), "its library component doesn't read");
    };
    let bound = lc.sim.is_some();
    let (model, pins, params) = match &lc.sim {
        Some(s) if s.exclude => {
            let mut v = listed();
            v["by"] = json!("binding");
            me.out.excluded.push(v.clone());
            v["how"] = json!("excluded");
            me.out.parts.push(v);
            leave_out(me, o, "excluded");
            return Ok(());
        }
        Some(s) => {
            let mut params = s.params.clone();
            if let Some(ps) = placed {
                for (k, v) in params.iter_mut() {
                    if let Some(x) = ps.get(k) {
                        v.clone_from(x);
                    }
                }
            }
            let model = match (s.builtin, &s.model) {
                (Some(b), _) => Model::Builtin(b),
                (None, Some(m)) => {
                    let found = resolve::find(lib, &m.file, &m.name)
                        .map_err(|f| binding_fault(me, lib, o, f.error))?;
                    me.include(lib, &m.file)?;
                    Model::File(lib, found.file, found.def)
                }
                (None, None) => {
                    return Err(binding_fault(
                        me,
                        lib,
                        o,
                        Error::new(
                            Code::InvalidDocument,
                            "a simulation binding is exactly one of builtin, model or exclude",
                        )
                        .with("pointer", "/sim"),
                    ));
                }
            };
            (model, s.pins.clone(), params)
        }
        None => match infer(lc, o) {
            Some((b, value)) => {
                let mut v = listed();
                v["builtin"] = json!(b.as_str());
                v["value"] = json!(value);
                me.out.inferred.push(v.clone());
                v["how"] = json!("inferred");
                me.out.parts.push(v);
                let mut pins: Vec<String> = o.pins.iter().map(|x| x.number.clone()).collect();
                pins.sort_by(|a, z| crate::libcmd::natural(a, z));
                (Model::Builtin(b), pins, BTreeMap::new())
            }
            None => return missing(me, o, listed(), "it has no simulation binding"),
        },
    };
    let mut nodes = Vec::new();
    for (k, pin) in pins.iter().enumerate() {
        let Some(at) = o.pins.iter().find(|x| &x.number == pin) else {
            return Err(binding_fault(
                me,
                lib,
                o,
                Error::new(Code::SimPinMap, format!("the part has no pin {pin}"))
                    .with("pin", pin)
                    .with("pins", &pins)
                    .with("pointer", format!("/sim/pins/{k}")),
            ));
        };
        let node = match at.net {
            Some(i) => me.node(n, i),
            None => me.nodes.take(format!("nc_{}_{}", word(&local), word(pin))),
        };
        let key = format!("{local}/{pin}");
        let node = match me.pin_probes.get(&key).cloned() {
            Some(probe) => {
                let inner = me.nodes.take(format!("{node}_{}", word(probe.as_str())));
                if let Some(net) = me.used.get(&node).cloned() {
                    me.used.insert(inner.clone(), net);
                }
                let name = me.element('v', &format!("probe_{probe}"), &o.reference);
                me.parts.push(format!("{name} {node} {inner} 0"));
                me.probed.insert(probe, format!("i({name})"));
                inner
            }
            None => node,
        };
        nodes.push(node);
    }
    let pairs = |params: &BTreeMap<String, String>, skip: Option<&str>| -> String {
        params
            .iter()
            .filter(|(k, _)| Some(k.as_str()) != skip)
            .map(|(k, v)| format!(" {k}={v}"))
            .collect()
    };
    match model {
        Model::Builtin(b) => {
            let letter = b.as_str().chars().next().expect("a letter");
            let name = me.element(letter, &local, &o.reference);
            let nodes = nodes.join(" ");
            match super::check::value_key(b) {
                Some((key, dim, unit)) => {
                    let text = me
                        .values
                        .get(&o.reference)
                        .map(String::as_str)
                        .or(params.get(key).map(String::as_str))
                        .or(o.value.as_deref())
                        .unwrap_or("");
                    let Some(v) = super::value::read(text, dim) else {
                        return Err(Error::new(
                            Code::SimValueInvalid,
                            format!(
                                "testbench {}: {} ({}) has value {text:?}, which isn't a value in {unit}",
                                me.sim,
                                o.refdes.as_deref().unwrap_or(&o.reference),
                                o.reference
                            ),
                        )
                        .with("value", text)
                        .with("builtin", b.as_str())
                        .with("unit", unit)
                        .with("element", &name)
                        .with("component", &o.reference)
                        .with("sim", me.sim));
                    };
                    let dc = if matches!(b, Builtin::V | Builtin::I) {
                        "dc "
                    } else {
                        ""
                    };
                    me.parts.push(format!(
                        "{name} {nodes} {dc}{v}{}",
                        pairs(&params, Some(key))
                    ));
                    if bound {
                        let mut l = listed();
                        l["how"] = json!("bound");
                        l["builtin"] = json!(b.as_str());
                        l["value"] = json!(text);
                        me.out.parts.push(l);
                    }
                }
                None => {
                    if bound {
                        let mut l = listed();
                        l["how"] = json!("bound");
                        l["builtin"] = json!(b.as_str());
                        if !params.is_empty() {
                            l["params"] = json!(params);
                        }
                        me.out.parts.push(l);
                    }
                    let card = me.elements.take(format!("{name}_m"));
                    me.models
                        .push(format!(".model {card} d{}", pairs(&params, None)));
                    me.parts.push(format!("{name} {nodes} {card}"));
                }
            }
        }
        Model::File(lib, file, def) => {
            let (letter, model_name, counts): (char, &str, Vec<usize>) = match def {
                Def::Subckt(s) => ('x', &s.name, vec![s.ports.len()]),
                Def::Model(card) => {
                    let letter = match card.kind.as_str() {
                        "d" => 'd',
                        "npn" | "pnp" => 'q',
                        "nmos" | "pmos" => 'm',
                        _ => {
                            return Err(binding_fault(
                                me,
                                lib,
                                o,
                                Error::new(
                                    Code::SimModelUnsupported,
                                    format!(
                                        "{} is a .model of type {}, which ryueda doesn't simulate",
                                        card.name, card.kind
                                    ),
                                )
                                .with("file", file)
                                .with("name", &card.name)
                                .with("kind", &card.kind),
                            ));
                        }
                    };
                    let counts = super::check::card_nodes(&card.kind)
                        .map(|x| x.counts)
                        .unwrap_or_default();
                    (letter, &card.name, counts)
                }
            };
            if !counts.contains(&pins.len()) {
                return Err(binding_fault(
                    me,
                    lib,
                    o,
                    Error::new(
                        Code::SimPinMap,
                        format!("{} pins for a model of {counts:?} nodes", pins.len()),
                    )
                    .with("pins", &pins)
                    .with("expected", &counts)
                    .with("pointer", "/sim/pins"),
                ));
            }
            let name = me.element(letter, &local, &o.reference);
            me.parts.push(format!(
                "{name} {} {}{}",
                nodes.join(" "),
                model_name.to_ascii_lowercase(),
                pairs(&params, None)
            ));
            let mut l = listed();
            l["how"] = json!("bound");
            l["model"] = json!(model_name);
            l["file"] = json!(if lib.alias == SELF {
                format!("library/spice/{file}")
            } else {
                format!("lib/{}/spice/{file}", lib.alias)
            });
            if !params.is_empty() {
                l["params"] = json!(params);
            }
            me.out.parts.push(l);
        }
    }
    Ok(())
}

/// A source's values as its card writes them after its nodes: its DC
/// value, its AC magnitude and phase, its wave. A source with a wave and
/// no DC value writes no `dc`: the engine takes the wave's value at 0 for
/// it, as ngspice does. `pointer` is the source's, in the testbench.
fn values(s: &SourceDef, dim: Dim, pointer: &str) -> Result<String> {
    let at = |k: &str| format!("{pointer}/{k}");
    let mut text = String::new();
    match &s.dc {
        Some(v) => text.push_str(&format!(" dc {}", number(v, dim, &at("dc"))?)),
        None if s.wave.is_none() => text.push_str(" dc 0"),
        None => {}
    }
    if let Some(ac) = &s.ac {
        text.push_str(&format!(" ac {}", number(ac, dim, &at("ac"))?));
        if let Some(ph) = s.ac_phase {
            text.push_str(&format!(" {ph}"));
        }
    }
    if let Some(w) = &s.wave {
        text.push(' ');
        text.push_str(&wave(w, dim, &at("wave"))?);
    }
    Ok(text)
}

/// The built-in and value KiCad would infer for a part with no binding:
/// a resistor, capacitor or inductor by category (or prefix), with two
/// pins and a value that reads in its unit.
fn infer(lc: &LibComp, o: &Occurrence) -> Option<(Builtin, String)> {
    let b = match lc.category().0 {
        Category::Resistor => Builtin::R,
        Category::Capacitor => Builtin::C,
        Category::Inductor => Builtin::L,
        _ => return None,
    };
    let (_, dim, _) = super::check::value_key(b)?;
    let value = o.value.as_deref()?;
    (o.pins.len() == 2 && super::value::read(value, dim).is_some()).then(|| (b, value.to_owned()))
}

/// The parts a testbench of design `d` (cut to `scope`) would leave
/// out, by the net index each touches, sorted by reference: `sim nets`'
/// `left_out`. A part whose binding is at fault is listed as left out
/// with `how: "fault"`, since a run would refuse it.
pub fn left_out_by_net(
    p: &Project,
    n: &Netlist,
    d: &Id,
    scope: Option<&str>,
) -> BTreeMap<usize, Vec<LeftOut>> {
    let no_values = BTreeMap::new();
    let mut me = Builder {
        p,
        design: d,
        sim: "",
        nodes: Taken(["0".to_owned(), "gnd".to_owned()].into()),
        node_of: BTreeMap::new(),
        ground: None,
        elements: Taken::default(),
        used: BTreeMap::new(),
        out: Built::default(),
        models: Vec::new(),
        parts: Vec::new(),
        pin_probes: BTreeMap::new(),
        probed: BTreeMap::new(),
        left_out: Vec::new(),
        index: crate::netref::Index::of(n),
        bench_nodes: BTreeMap::new(),
        values: &no_values,
    };
    let prefix = scope.map(|s| format!("{s}/"));
    let mut occs: Vec<&Occurrence> = n
        .occurrences
        .iter()
        .filter(|o| {
            prefix
                .as_ref()
                .is_none_or(|s| crate::board::occ::local(d, &o.reference).starts_with(s.as_str()))
        })
        .collect();
    occs.sort_by(|a, z| a.reference.cmp(&z.reference));
    for o in occs {
        if part(&mut me, n, o).is_err() {
            leave_out(&mut me, o, "fault");
        }
    }
    let mut out: BTreeMap<usize, Vec<LeftOut>> = BTreeMap::new();
    for (i, part) in me.left_out {
        let list = out.entry(i).or_default();
        if !list.contains(&part) {
            list.push(part);
        }
    }
    for list in out.values_mut() {
        list.sort_by(|a, z| a.component.cmp(&z.component));
    }
    out
}

/// Notes the nets `o`, left out of the circuit (`how`), touches.
fn leave_out(me: &mut Builder, o: &Occurrence, how: &'static str) {
    for pin in &o.pins {
        if let Some(i) = pin.net {
            me.left_out.push((
                i,
                LeftOut {
                    component: o.reference.clone(),
                    refdes: o.refdes.clone(),
                    how,
                },
            ));
        }
    }
}

/// Leaves `o` out for want of a model: listed, and `sim_model_missing`.
fn missing(me: &mut Builder, o: &Occurrence, listed: Value, why: &str) -> Result<()> {
    me.out.missing.push(listed.clone());
    let mut v = listed;
    v["how"] = json!("missing");
    v["reason"] = json!(why);
    me.out.parts.push(v);
    leave_out(me, o, "missing");
    me.out.warnings.push(
        Fault::warning(
            Code::SimModelMissing,
            format!(
                "testbench {}: {} ({}) is left out of the circuit: {why}",
                me.sim,
                o.refdes.as_deref().unwrap_or(&o.reference),
                o.of
            ),
        )
        .with("sim", me.sim)
        .with("component", &o.reference)
        .with("refdes", o.refdes.as_deref().unwrap_or(""))
        .with("libcomp", &o.of),
    );
    Ok(())
}

/// A binding's fault as the run's refusal: its message naming the part,
/// and the library component's file as its `path`.
fn binding_fault(me: &Builder, lib: &Library, o: &Occurrence, e: Error) -> Error {
    let id = crate::erc::of_ref(&o.of).map(|r| r.id.to_string());
    let path = join(
        &lib.base,
        &format!("library/components/{}.json", id.unwrap_or_default()),
    );
    let mut out = Error::new(
        e.code,
        format!(
            "testbench {}: {} ({}): {}",
            me.sim,
            o.refdes.as_deref().unwrap_or(&o.reference),
            o.of,
            e.message
        ),
    );
    out.details = e.details;
    out.with("path", path)
}

/// The testbench's own sources, loads and analyses' cards.
fn bench_elements(me: &mut Builder, n: &Netlist, b: &Bench) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut source_names = BTreeMap::new();
    for (i, s) in b.sources.iter().enumerate() {
        let dim = s.kind.dim();
        let plus = me.net(n, &s.at[0])?;
        let minus = me.net(n, &s.at[1])?;
        let stands = format!("sim/{}/source/{}", me.sim, s.id);
        let letter = match s.kind {
            SourceKind::V => 'v',
            SourceKind::I => 'i',
        };
        let name = me.element(letter, s.id.as_str(), &stands);
        let probed = b.probes.iter().any(|p| p.source.as_ref() == Some(&s.id));
        // A current source's current is read through a 0 V source in
        // series, at its minus side.
        let (to, ammeter) = if probed && s.kind == SourceKind::I {
            let mid = me.nodes.take(format!("{}_{}", word(s.id.as_str()), "i"));
            let am = me.element('v', &format!("{}_i", s.id), &stands);
            (mid.clone(), Some(format!("{am} {mid} {minus} 0")))
        } else {
            (minus.clone(), None)
        };
        out.push(format!(
            "{name} {plus} {to}{}",
            values(s, dim, &format!("/sources/{i}"))?
        ));
        let vector = match &ammeter {
            Some(a) => format!("i({})", a.split(' ').next().expect("a name")),
            None => format!("i({name})"),
        };
        if let Some(a) = ammeter {
            out.push(a);
        }
        if probed {
            me.probed.insert(s.id.clone(), vector);
        }
        source_names.insert(s.id.clone(), name);
    }
    for (i, l) in b.loads.iter().enumerate() {
        let a = me.net(n, &l.at[0])?;
        let z = me.net(n, &l.at[1])?;
        if l.kind == LoadKind::S {
            out.extend(switch(me, i, l, &a, &z)?);
            continue;
        }
        let letter = match l.kind {
            LoadKind::R => 'r',
            LoadKind::C => 'c',
            LoadKind::L => 'l',
            LoadKind::S => unreachable!("a switch is written above"),
        };
        let name = me.element(
            letter,
            l.id.as_str(),
            &format!("sim/{}/load/{}", me.sim, l.id),
        );
        let v = number(&l.value, l.kind.dim(), &format!("/loads/{i}/value"))?;
        out.push(format!("{name} {a} {z} {v}"));
    }
    for (i, a) in b.analyses.iter().enumerate() {
        let at = |k: &str| format!("/analyses/{i}/{k}");
        let text = |k: &str, v: &Option<String>| -> Result<String> {
            v.clone().ok_or_else(|| {
                Error::new(
                    Code::InvalidDocument,
                    format!("analysis {} needs {k}", a.id),
                )
                .with("pointer", at(k))
                .with("reason", "missing_param")
            })
        };
        let card = match a.kind {
            AnalysisKind::Op => ".op".to_owned(),
            AnalysisKind::Dc => {
                let dim = b.sweep_dim(a).unwrap_or(Dim::VOLTAGE);
                let src = a
                    .source
                    .as_ref()
                    .and_then(|s| source_names.get(s))
                    .ok_or_else(|| {
                        Error::new(
                            Code::InvalidDocument,
                            format!("analysis {} sweeps no source", a.id),
                        )
                        .with("pointer", at("source"))
                        .with("reason", "missing_param")
                    })?;
                format!(
                    ".dc {src} {} {} {}",
                    number(&text("from", &a.from)?, dim, &at("from"))?,
                    number(&text("to", &a.to)?, dim, &at("to"))?,
                    number(&text("step", &a.step)?, dim, &at("step"))?
                )
            }
            AnalysisKind::Ac => format!(
                ".ac dec {} {} {}",
                a.points_per_decade.unwrap_or(10),
                number(&text("from", &a.from)?, Dim::FREQUENCY, &at("from"))?,
                number(&text("to", &a.to)?, Dim::FREQUENCY, &at("to"))?
            ),
            AnalysisKind::Tran => {
                // `stop: "auto"` writes `max` as its stop (22.E): the
                // engine stops it early, ngspice runs it to `max`.
                let auto = a.stop.as_deref() == Some(super::bench::AUTO);
                let stop = if auto {
                    out.push(format!(
                        "* analysis {} stops when settled (stop \"auto\"); ngspice runs it to max",
                        a.id
                    ));
                    number(&text("max", &a.max)?, Dim::TIME, &at("max"))?
                } else {
                    number(&text("stop", &a.stop)?, Dim::TIME, &at("stop"))?
                };
                let start = match &a.start {
                    Some(s) => number(s, Dim::TIME, &at("start"))?,
                    None => "0".to_owned(),
                };
                let step = match &a.step {
                    Some(s) => number(s, Dim::TIME, &at("step"))?,
                    None => {
                        let f = |s: &str| s.parse::<f64>().unwrap_or(0.0);
                        format!("{:e}", (f(&stop) - f(&start)) / 50.0)
                    }
                };
                let mut card = format!(".tran {step} {stop}");
                match &a.max_step {
                    Some(m) => card.push_str(&format!(
                        " {start} {}",
                        number(m, Dim::TIME, &at("max_step"))?
                    )),
                    None if a.start.is_some() => card.push_str(&format!(" {start}")),
                    None => {}
                }
                card
            }
        };
        out.push(card);
        me.out.analyses.push(a.id.clone());
    }
    Ok(out)
}

/// A transient waveform as SPICE writes it: `pulse(0 3.3 0 1e-8 ...)`.
fn wave(w: &Wave, amp: Dim, pointer: &str) -> Result<String> {
    let (name, values, dims): (&str, Vec<&String>, Vec<Dim>) = match w {
        Wave::Pulse(v) => (
            "pulse",
            v.iter().collect(),
            [amp, amp].into_iter().chain([Dim::TIME; 5]).collect(),
        ),
        Wave::Sin(v) => (
            "sin",
            v.iter().collect(),
            vec![
                amp,
                amp,
                Dim::FREQUENCY,
                Dim::TIME,
                Dim::FREQUENCY,
                Dim::NUMBER,
            ],
        ),
        Wave::Exp(v) => (
            "exp",
            v.iter().collect(),
            [amp, amp].into_iter().chain([Dim::TIME; 4]).collect(),
        ),
        Wave::Pwl(pairs) => (
            "pwl",
            pairs.iter().flat_map(|[t, v]| [t, v]).collect(),
            pairs.iter().flat_map(|_| [Dim::TIME, amp]).collect(),
        ),
    };
    let words = values
        .iter()
        .zip(&dims)
        .enumerate()
        .map(|(k, (v, d))| number(v, *d, &format!("{pointer}/{name}/{k}")))
        .collect::<Result<Vec<_>>>()?;
    Ok(format!("{name}({})", words.join(" ")))
}

#[cfg(test)]
impl Built {
    /// A circuit of `text`, its analyses named `analyses` in order and
    /// its probes reading `(probe, vector)`.
    pub(crate) fn for_tests(text: &str, analyses: &[&str], probes: &[(&str, &str)]) -> Built {
        let id = |s: &str| Id::parse(s, "test").expect("an ID");
        Built {
            head: text.to_owned(),
            analyses: analyses.iter().map(|a| id(a)).collect(),
            probes: probes
                .iter()
                .map(|(p, v)| (id(p), Vector::Named((*v).to_owned())))
                .collect(),
            ..Built::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_lower_case_spice_names() {
        assert_eq!(word("s1/port:SDA"), "s1_port_sda");
        assert_eq!(word("rail:gnd"), "rail_gnd");
        assert_eq!(word(""), "n");
        assert_eq!(word("µ1"), "_1");
    }

    #[test]
    fn includes_are_named_in_the_text_and_absolute_in_a_netlist() {
        let mut b = Built::for_tests("* t\n", &[], &[]);
        b.top.push("lib/passives/spice/a.lib".into());
        b.includes.insert(
            "lib/passives/spice/a.lib".into(),
            Included {
                path: "../passives/library/spice/a.lib".into(),
                blake3: String::new(),
                bytes: Arc::from(&b""[..]),
            },
        );
        b.body = ".op\n.end\n".into();
        assert_eq!(
            b.text(),
            "* t\n.include lib/passives/spice/a.lib\n.op\n.end\n"
        );
        let root = std::path::Path::new("board");
        let abs = ["..", "passives", "library", "spice", "a.lib"]
            .iter()
            .fold(root.to_path_buf(), |at, p| at.join(p));
        assert_eq!(
            b.text_absolute(root),
            format!("* t\n.include \"{}\"\n.op\n.end\n", abs.display())
        );
    }

    #[test]
    fn names_asked_for_twice_take_a_number() {
        let mut t = Taken(["0".to_owned(), "gnd".to_owned()].into());
        assert_eq!(t.take("sda".into()), "sda");
        assert_eq!(t.take("sda".into()), "sda_2");
        assert_eq!(t.take("sda".into()), "sda_3");
        assert_eq!(t.take("gnd".into()), "gnd_2");
    }

    #[test]
    fn waves_and_values_are_written_in_si_units() {
        let w = Wave::Pulse(
            ["0", "3.3 V", "0", "10 ns", "10n", "5 us", "10 us"]
                .map(str::to_owned)
                .to_vec(),
        );
        assert_eq!(
            wave(&w, Dim::VOLTAGE, "/sources/0/wave").unwrap(),
            "pulse(0 3.3 0 1e-8 1e-8 0.000005 0.00001)"
        );
        let pwl = Wave::Pwl(vec![
            ["0".into(), "0".into()],
            ["1 us".into(), "1 mA".into()],
        ]);
        assert_eq!(
            wave(&pwl, Dim::CURRENT, "/w").unwrap(),
            "pwl(0 0 0.000001 0.001)"
        );
        let e = number("lots", Dim::CAPACITANCE, "/loads/0/value").unwrap_err();
        assert_eq!(
            (e.code, &e.details["pointer"]),
            (Code::InvalidDocument, &json!("/loads/0/value"))
        );
        assert_eq!(number("4k7", Dim::RESISTANCE, "/x").unwrap(), "4700");
    }

    /// Round sim-1: a source with a wave and no DC value is written with
    /// no `dc`, so the engine takes the wave's value at 0 for it, as
    /// ngspice does; `dc 0` beside it read as if the operating point
    /// were 0.
    #[test]
    fn a_wave_without_a_dc_value_writes_no_dc() {
        let src = |v: serde_json::Value| -> SourceDef {
            let mut s = json!({"id": "s", "kind": "i", "at": ["a", "rail:gnd"]});
            for (k, x) in v.as_object().unwrap() {
                s[k] = x.clone();
            }
            serde_json::from_value(s).unwrap()
        };
        let pwl = json!({"pwl": [["0", "1 mA"], ["1 us", "0"]]});
        assert_eq!(
            values(&src(json!({"wave": pwl})), Dim::CURRENT, "/s").unwrap(),
            " pwl(0 0.001 0.000001 0)"
        );
        assert_eq!(
            values(&src(json!({"wave": pwl, "dc": "2 mA"})), Dim::CURRENT, "/s").unwrap(),
            " dc 0.002 pwl(0 0.001 0.000001 0)"
        );
        assert_eq!(
            values(&src(json!({"wave": pwl, "ac": "1 mA"})), Dim::CURRENT, "/s").unwrap(),
            " ac 0.001 pwl(0 0.001 0.000001 0)"
        );
        // Without a wave, a source is its DC value, 0 when absent.
        assert_eq!(
            values(&src(json!({})), Dim::CURRENT, "/s").unwrap(),
            " dc 0"
        );
        assert_eq!(
            values(
                &src(json!({"ac": "1 mA", "ac_phase": 90.0})),
                Dim::CURRENT,
                "/s"
            )
            .unwrap(),
            " dc 0 ac 0.001 90"
        );
    }
}
