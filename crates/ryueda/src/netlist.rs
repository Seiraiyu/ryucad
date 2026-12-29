//! The flattened netlist of a design: every component at every instance
//! path, with its reference designator after channel rules and
//! overrides, and every net of every block occurrence joined through
//! ports to what its parent connects them to, and every rail. Derived
//! data, never written into the project.
//!
//! A design reads as its files are or not at all: a fault in any file it
//! reads (its blocks', the rails') refuses it, naming them. What the
//! library makes of a component (its pins' types, its pads) is read as
//! far as it resolves; ERC judges the rest.
//!
//! References: an occurrence is `<design>:<instance>/…/<component>`, a
//! pin `…/<component>/<pin>`; a flattened net `<design>:<instance>/…/<net>`
//! (or `…/port:<port>` for an edge no net holds) and a rail
//! `<design>:rail:<rail>`. A net's name is its highest node's: a rail's
//! name, or the instance path and the net's (or port's) name.

use crate::conn::{Direction, Node};
use crate::design::BlockFiles;
use crate::error::{Code, Error, Result};
use crate::fault::{self, Fault};
use crate::id::Id;
use crate::libcomp::LibRef;
use crate::library::ObjKind;
use crate::project::{Project, SELF, ref_text};
use crate::symbol::PinType;
use rayon::prelude::*;
use serde::Serialize;
use std::collections::BTreeMap;

/// A block where a design uses it.
struct BlockOcc<'a> {
    /// Instance IDs from the root.
    path: Vec<Id>,
    files: &'a BlockFiles,
    /// The occurrence holding it, and the instance there.
    parent: Option<(usize, &'a crate::conn::Instance)>,
}

/// A block occurrence still to walk: its path, block and parent.
type Walk<'a> = (Vec<Id>, Id, Option<(usize, &'a crate::conn::Instance)>);

/// What a flattened net is, by its highest node.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Rail(Id),
    Net(usize, Id),
    Port(usize, Id),
}

/// Occurrence `occ`'s nets that are its parent's (plan 18.C), each to
/// the parent's node it is: every member of a bus port its instance maps
/// to a bus of the parent, by position. Widths that differ (a file
/// written by hand; writes refuse it) pair as far as the shorter goes,
/// and ERC says `bus_width_mismatch`.
fn aliases_up(occ: &BlockOcc, occs: &[BlockOcc]) -> BTreeMap<Id, Node> {
    let mut out = BTreeMap::new();
    let (Some((parent, inst)), Ok(child)) = (occ.parent, &occ.files.block.item) else {
        return out;
    };
    let Ok(parent) = &occs[parent].files.block.item else {
        return out;
    };
    for (pid, node) in &inst.ports {
        let Some(port) = child.ports.get(pid) else {
            continue;
        };
        if let (crate::conn::PortKind::Bus, Node::Bus(pb)) = (port.kind, node) {
            let (Some(mine), Some(theirs)) = (
                port.bus.as_ref().and_then(|b| child.buses.get(b)),
                parent.buses.get(pb),
            ) else {
                continue;
            };
            for (m, t) in mine.nets.iter().zip(&theirs.nets) {
                if let Node::Net(m) = m {
                    out.insert(m.clone(), t.clone());
                }
            }
        }
        // A harness port mapped to a harness of the parent: leaf by leaf,
        // by name; a leaf one side lacks stays the child's own net (ERC
        // says so).
        if let (crate::conn::PortKind::Harness, Node::Harness(ph)) = (port.kind, node) {
            let (Some(mine), Some(theirs)) = (
                port.harness.as_ref().and_then(|h| child.harnesses.get(h)),
                parent.harnesses.get(ph),
            ) else {
                continue;
            };
            for (leaf, net) in &mine.bind {
                if let Some(t) = theirs.bind.get(leaf) {
                    out.insert(net.clone(), Node::Net(t.clone()));
                }
            }
        }
    }
    out
}

/// A pin of a component occurrence.
#[derive(Clone, Debug, Serialize)]
pub struct PinOcc {
    pub number: String,
    /// From the symbol, when it resolves and has the pin.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The name without its overline markup (plan 18.A), only when it
    /// has some: what a BOM or a message reads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub ty: Option<PinType>,
    /// The pads it connects to on the component's footprint.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pads: Vec<String>,
    /// The flattened net's index, when on one.
    #[serde(skip)]
    pub net: Option<usize>,
    /// Marked not connected.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub nc: bool,
    /// Whether the symbol has the pin (`false` when the component names a
    /// pin its symbol lost, or the symbol doesn't resolve).
    #[serde(skip)]
    pub in_symbol: bool,
}

/// A component at an instance path.
#[derive(Clone, Debug, Serialize)]
pub struct Occurrence {
    pub reference: String,
    pub block: Id,
    pub component: Id,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refdes: Option<String>,
    /// Why a format gave it none, when one couldn't.
    #[serde(skip)]
    pub refdes_error: Option<Error>,
    /// `lib/<alias>/libcomp/<id>`.
    pub of: String,
    /// `lib/<alias>/footprint/<id>`, when it has one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub footprint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    pub pins: Vec<PinOcc>,
    /// Why the library doesn't give the component's pins, if it doesn't.
    #[serde(skip)]
    pub library: Option<Error>,
    /// The faults of its library component (pin maps and footprints).
    #[serde(skip)]
    pub libcomp_faults: Vec<Fault>,
    /// Whether it names a footprint its library component doesn't list.
    #[serde(skip)]
    pub footprint_unlisted: bool,
    #[serde(skip)]
    pub file: String,
    /// A jumper's state and its library component's jumper (ryueda 16.E).
    #[serde(skip)]
    pub jumper: Option<(crate::libcomp::JumperState, crate::libcomp::Jumper)>,
    /// Where that state came from: the component's own, or its library
    /// component's default.
    #[serde(skip)]
    pub jumper_from: Option<crate::conn::JumperFrom>,
    /// Its library component's assembly corrections, by form (ryueda
    /// 23.F, #1608): they override its footprint's.
    #[serde(skip)]
    pub assembly: BTreeMap<String, i64>,
}

/// Nets a bridged jumper joins (ryueda 16.E): one net for ERC, review
/// checks, PI and SI; both names stay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Tie {
    /// The jumper's designator, else its occurrence's reference.
    pub part: String,
    /// Its occurrence's reference.
    pub occurrence: String,
    /// The tied nets' names, sorted.
    pub nets: Vec<String>,
    /// The tied nets' indexes, in `nets`' order.
    #[serde(skip)]
    pub ids: Vec<usize>,
}

/// A port a flattened net passes through.
#[derive(Clone, Debug, Serialize)]
pub struct PortAt {
    /// `<design>:<path>/port:<port>`.
    pub port: String,
    pub direction: Direction,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voltage: Option<String>,
    /// Whether it is an edge of the design: a port of the root block.
    pub edge: bool,
}

/// A net's differential partner (design 1036): the other half's flat ID
/// and which half this is.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FlatPair {
    pub with: String,
    pub polarity: crate::conn::Polarity,
}

/// A flattened net.
#[derive(Clone, Debug, Serialize)]
pub struct FlatNet {
    pub id: String,
    pub name: String,
    /// The rail, for a rail.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rail: Option<Id>,
    /// Its net class (`classes/<id>.json`), from its rail or block net:
    /// what a board's rules (design 924) select it by.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<Id>,
    /// Its differential pair partner (ryueda 8.C), from its block net's
    /// `pair` intent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pair: Option<FlatPair>,
    /// Its impedance intent as written (`"90 Ohm"`): single-ended for an
    /// unpaired net, differential for a pair's half.
    #[serde(skip)]
    pub impedance: Option<String>,
    /// Its pins, as `(occurrence index, pin index)`, sorted by reference.
    #[serde(skip)]
    pub members: Vec<(usize, usize)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<PortAt>,
    /// The voltages its net or rail and its ports declare, with where.
    #[serde(skip)]
    pub voltages: Vec<(String, String)>,
    /// The block net it is, with its pair, for a block net:
    /// `(block, net)`.
    #[serde(skip)]
    pub net: Option<(Id, Id)>,
    /// Its voltage and how it was found (ryueda 18.E); not written in the
    /// netlist's JSON.
    #[serde(skip)]
    pub level: Option<Level>,
}

/// A net's voltage (ryueda 18.E): its rail's, or the domain rail of the
/// pin that drives it. `from` says how it was found: `rail`,
/// `domain U3/37 (IOVDD on +3V3)`, or `supply U3 (+3V3, its highest)`.
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub volts: f64,
    pub text: String,
    pub from: String,
}

/// Pin types that set a net's level.
pub fn drives(t: Option<PinType>) -> bool {
    matches!(
        t,
        Some(PinType::Output | PinType::Bidirectional | PinType::TriState | PinType::PowerOut)
    )
}

/// The rail net `n`'s voltage above zero, with its name.
fn rail_volts(nets: &[FlatNet], n: usize) -> Option<(f64, String)> {
    let net = &nets[n];
    net.rail.as_ref()?;
    net.voltages
        .iter()
        .find_map(|(v, _)| crate::si::channel::quantity(v, ryu_doc::units::Dim::VOLTAGE))
        .filter(|v| *v > 0.0)
        .map(|v| (v, net.name.clone()))
}

/// Pin `i` of `occ`'s I/O data, from its library component, by number
/// then by name (ryueda 18.E).
pub fn pin_data(p: &Project, occ: &Occurrence, i: usize) -> Option<crate::libcomp::PinData> {
    let pin = &occ.pins[i];
    crate::erc::placed_libcomp(p, &occ.of)
        .and_then(|l| l.item.as_ref().ok())
        .and_then(|c| {
            c.pin_data
                .get(&pin.number)
                .or_else(|| pin.name.as_ref().and_then(|n| c.pin_data.get(n)))
                .cloned()
        })
}

/// The voltage pin `i` of occurrence `o` works at, and how it was found:
/// its domain pin's rail (`pin_data`), else its part's highest supply
/// rail (a core rail is the lower one: the RP2040's DVDD at 1.1 V beside
/// IOVDD at 3.3 V; question 2211).
pub fn pin_supply(
    p: &Project,
    occs: &[Occurrence],
    nets: &[FlatNet],
    o: usize,
    i: usize,
) -> Option<(f64, String)> {
    let occ = &occs[o];
    let who = occ.refdes.as_deref().unwrap_or(&occ.reference);
    let data = pin_data(p, occ, i);
    if let Some(domain) = data.and_then(|d| d.domain)
        && let Some(d) = occ
            .pins
            .iter()
            .find(|q| q.number == domain || q.name.as_deref() == Some(domain.as_str()))
        && let Some((v, rail)) = d.net.and_then(|n| rail_volts(nets, n))
    {
        return Some((v, format!("domain {who}/{} ({domain} on {rail})", d.number)));
    }
    occ.pins
        .iter()
        .filter(|q| q.ty == Some(PinType::PowerIn))
        .filter_map(|q| q.net.and_then(|n| rail_volts(nets, n)))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(v, rail)| (v, format!("supply {who} ({rail}, its highest)")))
}

/// A design's levels, by what a block's answer asks for: every rail's, and
/// each block's nets', one per distinct level in its occurrences' order.
/// Kept in the project's memo ([`design_levels`]) and carried by a write
/// that only renames nets ([`Project::carry_levels`]): a level comes from
/// rails, pins and occurrences, never from a net's name.
#[derive(Debug, Default, PartialEq)]
pub struct DesignLevels {
    rails: Vec<(Id, Level)>,
    nets: BTreeMap<Id, BTreeMap<Id, Vec<Level>>>,
}

/// Design `design`'s levels, worked out once a project value (#1975);
/// `None` for a design that doesn't flatten.
fn design_levels(p: &Project, design: &Id) -> Option<std::sync::Arc<DesignLevels>> {
    if let Some(l) = p.memo.levels(design) {
        return Some(l);
    }
    let nl = flattened(p, design).ok()?;
    let mut out = DesignLevels::default();
    for n in &nl.nets {
        let Some(l) = &n.level else { continue };
        match (&n.rail, &n.net) {
            (Some(r), _) => out.rails.push((r.clone(), l.clone())),
            (None, Some((b, id))) => {
                let have = out
                    .nets
                    .entry(b.clone())
                    .or_default()
                    .entry(id.clone())
                    .or_default();
                if !have.contains(l) {
                    have.push(l.clone());
                }
            }
            _ => {}
        }
    }
    let out = std::sync::Arc::new(out);
    p.memo
        .put_levels(design.clone(), std::sync::Arc::clone(&out));
    Some(out)
}

/// The levels of block `block`'s nets (by net ID) and of every rail
/// (`rail:<id>`), over each design that flattens (ryueda 18.E): one per
/// distinct level, as the block's occurrences give them.
pub fn block_levels(p: &Project, block: &Id) -> BTreeMap<String, Vec<Level>> {
    let mut out: BTreeMap<String, Vec<Level>> = BTreeMap::new();
    let mut add = |key: String, l: &Level| {
        let have = out.entry(key).or_default();
        if !have.contains(l) {
            have.push(l.clone());
        }
    };
    for d in p.conn.designs.keys() {
        let Some(levels) = design_levels(p, d) else {
            continue;
        };
        for (r, l) in &levels.rails {
            add(format!("rail:{r}"), l);
        }
        for (id, list) in levels.nets.get(block).into_iter().flatten() {
            for l in list {
                add(id.to_string(), l);
            }
        }
    }
    out
}

/// Levels as an answer's fields: `level` for one, `levels` for several.
pub fn level_fields(v: &mut serde_json::Value, levels: &[Level]) {
    let one = |l: &Level| serde_json::json!({"text": l.text, "volts": l.volts, "from": l.from});
    match levels {
        [] => {}
        [l] => v["level"] = one(l),
        many => v["levels"] = serde_json::Value::Array(many.iter().map(one).collect()),
    }
}

/// A voltage as text: `3.3 V`.
pub fn volts_text(v: f64) -> String {
    format!("{} V", (v * 1000.0).round() / 1000.0)
}

/// Every net's level: a rail's own voltage; any other net the highest
/// working voltage among the pins that drive it, naming them.
fn net_levels(p: &Project, occs: &[Occurrence], nets: &mut [FlatNet]) {
    let found: Vec<Option<Level>> = (0..nets.len())
        .map(|n| {
            if nets[n].rail.is_some() {
                // A ground rail needn't say its voltage: it is 0 V.
                return rail_volts(nets, n)
                    .map(|(v, _)| Level {
                        volts: v,
                        text: nets[n]
                            .voltages
                            .first()
                            .map_or_else(|| volts_text(v), |(t, _)| t.clone()),
                        from: "rail".into(),
                    })
                    .or_else(|| {
                        crate::board::pi::is_ground(&nets[n].name, None).then(|| Level {
                            volts: 0.0,
                            text: volts_text(0.0),
                            from: "ground".into(),
                        })
                    });
            }
            let mut by: Vec<(f64, String)> = Vec::new();
            for &(o, i) in &nets[n].members {
                // A DNP part is electrically absent: it sets no level.
                if drives(occs[o].pins[i].ty)
                    && !crate::conn::dnp(p, &occs[o])
                    && let Some(s) = pin_supply(p, occs, nets, o, i)
                {
                    by.push(s);
                }
            }
            let top = by.iter().map(|(v, _)| *v).fold(f64::NAN, f64::max);
            if top.is_nan() {
                return None;
            }
            let mut from: Vec<String> = by
                .into_iter()
                .filter(|(v, _)| *v == top)
                .map(|(_, f)| f)
                .collect();
            from.dedup();
            Some(Level {
                volts: top,
                text: volts_text(top),
                from: from.join(" and "),
            })
        })
        .collect();
    for (n, l) in nets.iter_mut().zip(found) {
        n.level = l;
    }
}

/// A design's netlist.
#[derive(Clone, Debug)]
pub struct Netlist {
    pub design: Id,
    pub root: Id,
    pub occurrences: Vec<Occurrence>,
    pub nets: Vec<FlatNet>,
    /// The nets bridged jumpers join, by occurrence (ryueda 16.E).
    pub ties: Vec<Tie>,
}

/// The ties a netlist's bridged jumpers make: for each group of a
/// bridged jumper (every pin, when it lists none), the distinct nets its
/// pins are on, when there are two or more (ryueda 16.E).
pub fn ties_of(occurrences: &[Occurrence], nets: &[FlatNet]) -> Vec<Tie> {
    let mut out = Vec::new();
    for o in occurrences {
        let Some((crate::libcomp::JumperState::Bridged, j)) = &o.jumper else {
            continue;
        };
        let all: Vec<String> = o.pins.iter().map(|p| p.number.clone()).collect();
        let groups: Vec<&[String]> = if j.groups.is_empty() {
            vec![all.as_slice()]
        } else {
            j.groups.iter().map(Vec::as_slice).collect()
        };
        for g in groups {
            let mut ids: Vec<usize> = o
                .pins
                .iter()
                .filter(|p| g.contains(&p.number))
                .filter_map(|p| p.net)
                .collect();
            ids.sort_by(|a, b| nets[*a].name.cmp(&nets[*b].name).then(a.cmp(b)));
            ids.dedup();
            if ids.len() < 2 {
                continue;
            }
            out.push(Tie {
                part: o.refdes.clone().unwrap_or_else(|| o.reference.clone()),
                occurrence: o.reference.clone(),
                nets: ids.iter().map(|i| nets[*i].name.clone()).collect(),
                ids,
            });
        }
    }
    out.sort_by(|a, b| {
        a.occurrence
            .cmp(&b.occurrence)
            .then_with(|| a.nets.cmp(&b.nets))
    });
    out
}

/// A design's file, sound, or why not.
pub fn design_root(p: &Project, design: &Id) -> Result<Id> {
    let d = p.conn.designs.get(design).ok_or_else(|| {
        Error::new(Code::NotFound, format!("there is no design {design}")).with("design", design)
    })?;
    let item = d
        .item
        .as_ref()
        .map_err(|e| e.clone().with("design", design))?;
    Ok(item.root.clone())
}

/// Every error in the files design `design` reads: its own, its blocks'
/// and the rails'.
pub fn faults(p: &Project, design: &Id) -> Vec<Fault> {
    let mut out: Vec<Fault> = Vec::new();
    if let Some(d) = p.conn.designs.get(design) {
        if let Err(e) = &d.item {
            out.push(Fault {
                severity: fault::Severity::Error,
                error: e.clone(),
            });
        }
        out.extend(d.faults.iter().cloned());
        if let Ok(d) = &d.item {
            for b in p.conn.reached(&d.root) {
                if let Some(files) = p.conn.blocks.get(b) {
                    out.extend(files.faults());
                }
            }
        }
    }
    for (id, r) in &p.conn.rails {
        if let Err(e) = &r.item {
            out.push(Fault {
                severity: fault::Severity::Error,
                error: e
                    .clone()
                    .with("path", crate::design::top_path(crate::conn::RAILS, id)),
            });
        }
        out.extend(r.faults.iter().cloned());
    }
    out.retain(Fault::is_error);
    out
}

/// An instance's place among the instances of its block in the block
/// holding it, in ID order: its index (from 1) and their count. A block
/// placed several times there is a stack, each instance a layer.
pub fn stack_of(parent: &BlockFiles, instance: &Id) -> (u64, u64) {
    let of = parent
        .instances
        .get(instance)
        .and_then(|i| i.item.as_ref().ok())
        .map(|i| &i.of);
    let mut index = 0;
    let mut count = 0;
    for (id, i) in &parent.instances {
        if i.item.as_ref().is_ok_and(|i| Some(&i.of) == of) {
            count += 1;
            if id == instance {
                index = count;
            }
        }
    }
    (index, count)
}

/// The levels whose properties a component at block occurrence `o`
/// reads, innermost first: its own parameters, then each instance and
/// its block out to the root block, then the project.
fn levels<'a>(
    p: &'a Project,
    occs: &[BlockOcc<'a>],
    o: usize,
    c: &'a crate::conn::Component,
) -> Vec<&'a crate::props::Properties> {
    let mut out = vec![&c.parameters];
    let mut q = Some(o);
    while let Some(at) = q {
        let occ = &occs[at];
        if let Some((_, inst)) = occ.parent {
            out.push(&inst.properties);
        }
        if let Ok(b) = &occ.files.block.item {
            out.push(&b.properties);
        }
        q = occ.parent.map(|(up, _)| up);
    }
    out.push(&p.manifest.properties);
    out
}

/// A component's designator under the formats and overrides of the
/// instances above it, innermost first: each instance's override for it
/// replaces what its format would give, and outer formats still apply.
/// Why it has none, when a format can't give one.
#[allow(clippy::too_many_arguments)]
fn refdes(
    p: &Project,
    design: &Id,
    occs: &[BlockOcc],
    o: usize,
    cid: &Id,
    c: &crate::conn::Component,
    value: Option<&str>,
) -> std::result::Result<Option<String>, Error> {
    if let Some(r) = c
        .refdes
        .as_deref()
        .filter(|r| crate::conn::refdes_placeholder(r))
    {
        return Err(Error::new(
            Code::RefdesMissing,
            format!("{r} is a placeholder: `ryueda annotate` numbers it"),
        )
        .with("placeholder", r));
    }
    let mut r = c.refdes.clone();
    let path = &occs[o].path;
    let levels = levels(p, occs, o, c);
    let design_name = p
        .conn
        .designs
        .get(design)
        .and_then(|d| d.item.as_ref().ok())
        .map_or_else(|| design.to_string(), |d| d.name.clone());
    let mut q = o;
    while let Some((up, inst)) = occs[q].parent {
        let depth = occs[q].path.len();
        let below: Vec<&str> = path[depth..]
            .iter()
            .map(Id::as_str)
            .chain(std::iter::once(cid.as_str()))
            .collect();
        if let Some(over) = inst.overrides.get(&below.join("/")) {
            r = Some(over.clone());
        } else if let (Some(f), Some(x)) = (&inst.refdes, &r) {
            let mut built_in = std::collections::BTreeMap::new();
            crate::props::designator(x, &mut built_in);
            built_in.insert("design", design_name.clone());
            if let Some(v) = value {
                built_in.insert("value", v.to_owned());
            }
            if let Ok(b) = &occs[q].files.block.item {
                built_in.insert("block", b.name.clone());
            }
            let iid = &occs[q].path[depth - 1];
            let (index, count) = stack_of(occs[up].files, iid);
            built_in.insert("stack_index", index.to_string());
            built_in.insert("stack_letter", crate::props::letter(index));
            built_in.insert("stack_count", count.to_string());
            built_in.insert("stack_path", stack_path(occs, q));
            let lookup = crate::props::Levels {
                levels: levels.clone(),
                built_in,
            };
            let text = crate::props::Template::parse(&f.0)?.render(&|n| lookup.get(n))?;
            if !crate::conn::refdes_ok(&text) {
                return Err(Error::new(
                    Code::RefdesFormatInvalid,
                    format!("{} gives {text:?} for {x}, not a reference designator", f.0),
                )
                .with("format", &f.0));
            }
            r = Some(text);
        }
        q = up;
    }
    Ok(r)
}

/// The layers from the root down to block occurrence `q`: each stacked
/// level's letter (a level of one instance has none), joined by `/`.
fn stack_path(occs: &[BlockOcc], q: usize) -> String {
    let mut letters = Vec::new();
    let mut at = q;
    while let Some((up, _)) = occs[at].parent {
        let iid = occs[at]
            .path
            .last()
            .expect("a placed occurrence has a path");
        let (index, count) = stack_of(occs[up].files, iid);
        if count > 1 {
            letters.push(crate::props::letter(index));
        }
        at = up;
    }
    letters.reverse();
    letters.join("/")
}

/// `<design>:` and the instance path, each segment followed by `/`.
fn prefix(design: &Id, path: &[Id]) -> String {
    let mut s = format!("{design}:");
    for i in path {
        s.push_str(i.as_str());
        s.push('/');
    }
    s
}

/// The names of a path's instances, joined, with a trailing `/`.
fn name_prefix(path: &[Id]) -> String {
    path.iter().map(|i| format!("{i}/")).collect()
}

#[cfg(test)]
thread_local! {
    /// How many designs this thread flattened (a test's count).
    pub(crate) static FLATTENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Flattens design `design`. Refused (with the first fault's code and
/// every fault in the details) when any file it reads has an error.
pub fn flatten(p: &Project, design: &Id) -> Result<Netlist> {
    #[cfg(test)]
    FLATTENS.with(|c| c.set(c.get() + 1));
    design_root(p, design)?;
    let errors = faults(p, design);
    if !errors.is_empty() {
        let first = &errors[0].error;
        return Err(Error::new(
            first.code,
            format!(
                "design {design} reads {} file fault(s); `ryueda check` lists them: {}",
                errors.len(),
                first.message
            ),
        )
        .with("design", design)
        .with("faults", fault::list(&errors)));
    }
    flatten_ungated(p, design)
}

/// [`flatten`], once per project value (ryueda 21.B, #1126): kept in the
/// project's memo, which a board write carries, so a board write
/// flattens nothing. The same result as [`flatten`], shared.
pub fn flattened(p: &Project, design: &Id) -> Result<std::sync::Arc<Netlist>> {
    if let Some(n) = p.memo.get(design) {
        return n;
    }
    let _s = crate::profile::stage("netlist.flatten");
    let n = flatten(p, design).map(std::sync::Arc::new);
    p.memo.put(design, n.clone());
    n
}

/// [`flatten`] without its refusal of file faults: what a merge's status
/// reads designators from while a pin still names a net the merge lost
/// (`clash`). Connectivity through a faulty file is whatever the file
/// names; nothing else should read it.
pub(crate) fn flatten_ungated(p: &Project, design: &Id) -> Result<Netlist> {
    let root = design_root(p, design)?;
    // Every block occurrence, depth first, instances in ID order.
    let mut occs: Vec<BlockOcc> = Vec::new();
    let mut stack: Vec<Walk> = vec![(Vec::new(), root.clone(), None)];
    while let Some((path, block, parent)) = stack.pop() {
        let files = p.conn.block(&block)?;
        let at = occs.len();
        if path.len() > 64 {
            return Err(Error::new(
                Code::BlockCycle,
                format!("design {design} nests blocks more than 64 deep"),
            ));
        }
        let children: Vec<Walk> = files
            .instances
            .iter()
            .rev()
            .filter_map(|(iid, i)| {
                let i = i.item.as_ref().ok()?;
                let mut path: Vec<Id> = path.clone();
                path.push(iid.clone());
                Some((path, i.of.clone(), Some((at, i))))
            })
            .collect();
        occs.push(BlockOcc {
            path,
            files,
            parent,
        });
        stack.extend(children);
    }
    // Each occurrence's nets that are its parent's (plan 18.C): a bus
    // port's members, matched by position to the members of the bus its
    // instance maps it to, are the parent's members.
    let up: Vec<BTreeMap<Id, Node>> = occs.iter().map(|occ| aliases_up(occ, &occs)).collect();
    // Each node's highest node: a port climbs to what its instance maps
    // it to, unless that is nothing or `nc`; a net a bus port carries
    // climbs to the parent's member it is.
    let key = |o: usize, n: &Node| -> Option<Key> {
        let (mut o, mut n) = (o, n.clone());
        loop {
            return match n {
                Node::Nc | Node::Bus(_) | Node::Harness(_) => None,
                Node::Rail(r) => Some(Key::Rail(r)),
                Node::Net(id) => match (up[o].get(&id), occs[o].parent) {
                    (Some(m), Some((parent, _))) => {
                        (o, n) = (parent, m.clone());
                        continue;
                    }
                    _ => Some(Key::Net(o, id)),
                },
                Node::Port(port) => match occs[o].parent {
                    Some((up, inst)) => match inst.ports.get(&port) {
                        Some(Node::Nc) | None => Some(Key::Port(o, port)),
                        Some(m) => {
                            (o, n) = (up, m.clone());
                            continue;
                        }
                    },
                    None => Some(Key::Port(o, port)),
                },
            };
        }
    };
    // Components, by block occurrence in parallel, in order.
    let comps: Vec<Vec<(Occurrence, Vec<Option<Key>>)>> = occs
        .par_iter()
        .enumerate()
        .map(|(o, occ)| {
            occ.files
                .components
                .iter()
                .filter_map(|(cid, c)| Some((cid, c.item.as_ref().ok()?)))
                .map(|(cid, c)| {
                    let (occurrence, keys) = component(p, design, &occs, o, cid, c, &key);
                    (occurrence, keys)
                })
                .collect()
        })
        .collect();
    let mut occurrences = Vec::new();
    let mut pin_keys: Vec<Vec<Option<Key>>> = Vec::new();
    for list in comps {
        for (occ, keys) in list {
            occurrences.push(occ);
            pin_keys.push(keys);
        }
    }
    // The flattened nets: every rail, every block net of every
    // occurrence, and every edge port pins reach.
    let mut nets: BTreeMap<Key, FlatNet> = BTreeMap::new();
    for (rid, r) in &p.conn.rails {
        let Ok(r) = &r.item else { continue };
        nets.insert(
            Key::Rail(rid.clone()),
            FlatNet {
                id: format!("{design}:rail:{rid}"),
                name: r.name.clone(),
                rail: Some(rid.clone()),
                class: r.class.clone(),
                pair: None,
                impedance: r.impedance.clone(),
                members: Vec::new(),
                ports: Vec::new(),
                voltages: r
                    .voltage
                    .iter()
                    .map(|v| (v.clone(), format!("rail/{rid}")))
                    .collect(),
                net: None,
                level: None,
            },
        );
    }
    for (o, occ) in occs.iter().enumerate() {
        for (nid, n) in &occ.files.nets {
            let Ok(n) = &n.item else { continue };
            // A net that is its parent's is flattened as the parent's.
            if up[o].contains_key(nid) {
                continue;
            }
            nets.insert(
                Key::Net(o, nid.clone()),
                FlatNet {
                    id: format!("{}{nid}", prefix(design, &occ.path)),
                    name: format!("{}{}", name_prefix(&occ.path), n.name),
                    rail: None,
                    class: n.class.clone(),
                    pair: n.pair.as_ref().map(|x| FlatPair {
                        with: format!("{}{}", prefix(design, &occ.path), x.with),
                        polarity: x.polarity,
                    }),
                    impedance: n.impedance.clone(),
                    members: Vec::new(),
                    ports: Vec::new(),
                    voltages: n
                        .voltage
                        .iter()
                        .map(|v| (v.clone(), format!("{}/{nid}", occ.files.id)))
                        .collect(),
                    net: Some((occ.files.id.clone(), nid.clone())),
                    level: None,
                },
            );
        }
    }
    // A pin on a net or rail that isn't there reads as unconnected: only
    // a flatten without the fault gate (`flatten_ungated`) meets one.
    for k in pin_keys.iter_mut().flatten() {
        if matches!(k, Some(Key::Net(..) | Key::Rail(_)))
            && k.as_ref().is_some_and(|x| !nets.contains_key(x))
        {
            *k = None;
        }
    }
    for (c, keys) in pin_keys.iter().enumerate() {
        for (i, k) in keys.iter().enumerate() {
            let Some(k) = k else { continue };
            let net = nets.entry(k.clone()).or_insert_with(|| {
                let Key::Port(o, port) = k else {
                    unreachable!("rails and nets are listed")
                };
                let occ = &occs[*o];
                let name = occ
                    .files
                    .block
                    .item
                    .as_ref()
                    .ok()
                    .and_then(|b| b.ports.get(port))
                    .map_or(port.to_string(), |x| x.name.clone());
                FlatNet {
                    id: format!("{}port:{port}", prefix(design, &occ.path)),
                    name: format!("{}{name}", name_prefix(&occ.path)),
                    rail: None,
                    class: None,
                    pair: None,
                    impedance: None,
                    members: Vec::new(),
                    ports: Vec::new(),
                    voltages: Vec::new(),
                    net: None,
                    level: None,
                }
            });
            net.members.push((c, i));
        }
    }
    // Each port a net passes through: every port of every occurrence
    // that reaches one.
    for (o, occ) in occs.iter().enumerate() {
        let Ok(block) = &occ.files.block.item else {
            continue;
        };
        for (pid, port) in &block.ports {
            let Some(k) = key(o, &Node::Port(pid.clone())) else {
                continue;
            };
            let Some(net) = nets.get_mut(&k) else {
                continue;
            };
            let at = format!("{}port:{pid}", prefix(design, &occ.path));
            if let Some(v) = &port.voltage {
                net.voltages.push((v.clone(), at.clone()));
            }
            net.ports.push(PortAt {
                port: at,
                direction: port.direction,
                voltage: port.voltage.clone(),
                edge: o == 0,
            });
        }
    }
    let mut nets: Vec<(Key, FlatNet)> = nets.into_iter().collect();
    nets.sort_by(|a, b| a.1.name.cmp(&b.1.name).then_with(|| a.1.id.cmp(&b.1.id)));
    let index: BTreeMap<&Key, usize> = nets.iter().enumerate().map(|(i, (k, _))| (k, i)).collect();
    for (c, keys) in pin_keys.iter().enumerate() {
        for (i, k) in keys.iter().enumerate() {
            occurrences[c].pins[i].net = k.as_ref().map(|k| index[k]);
        }
    }
    let mut nets: Vec<FlatNet> = nets.into_iter().map(|(_, n)| n).collect();
    for n in &mut nets {
        n.members.sort_by(|a, b| {
            let r = |(c, i): (usize, usize)| {
                (
                    occurrences[c].reference.as_str(),
                    occurrences[c].pins[i].number.as_str(),
                )
            };
            r(*a).cmp(&r(*b))
        });
        n.ports.sort_by(|a, b| a.port.cmp(&b.port));
        n.voltages.sort();
    }
    net_levels(p, &occurrences, &mut nets);
    let ties = ties_of(&occurrences, &nets);
    Ok(Netlist {
        design: design.clone(),
        root,
        occurrences,
        nets,
        ties,
    })
}

/// A component at block occurrence `o`: its occurrence, and each of its
/// pins' highest node.
fn component(
    p: &Project,
    design: &Id,
    occs: &[BlockOcc],
    o: usize,
    cid: &Id,
    c: &crate::conn::Component,
    key: &(dyn Fn(usize, &Node) -> Option<Key> + Sync),
) -> (Occurrence, Vec<Option<Key>>) {
    let alias = c.of.library.as_ref().map_or(SELF, Id::as_str);
    let lc = p.libcomp(SELF, &c.of).ok();
    let symbol = lc.map(|lc| p.placed_symbol(&c.of, &lc.symbol));
    let libcomp_faults = p
        .home(&c.of)
        .ok()
        .and_then(|l| l.components.get(&c.of.id))
        .map(|l| l.faults.clone())
        .unwrap_or_default();
    // The footprint taken: the one named, else the library component's
    // first.
    let uses = lc.map(|lc| lc.footprints.as_slice()).unwrap_or_default();
    let chosen = match &c.footprint {
        Some(f) => uses.iter().find(|u| &u.footprint == f),
        None => uses.first(),
    };
    let fp_text = |f: &LibRef| {
        let a = f.library.as_ref().map_or(alias, Id::as_str);
        ref_text(a, ObjKind::Footprint, &f.id)
    };
    let mut pins: Vec<PinOcc> = Vec::new();
    let mut keys = Vec::new();
    let symbol_pins = symbol
        .as_ref()
        .and_then(|s| s.as_ref().ok())
        .map(|s| &s.pins);
    let mut numbers: Vec<&String> = symbol_pins.map(|s| s.keys().collect()).unwrap_or_default();
    for n in c.pins.keys() {
        if !numbers.contains(&n) {
            numbers.push(n);
        }
    }
    numbers.sort();
    for n in numbers {
        let sp = symbol_pins.and_then(|s| s.get(n));
        let node = c.pins.get(n);
        keys.push(node.and_then(|x| key(o, x)));
        pins.push(PinOcc {
            number: n.clone(),
            name: sp.map(|x| x.name.clone()),
            text: sp
                .filter(|x| ryusch::markup::has(&x.name))
                .map(|x| ryusch::markup::plain(&x.name).into_owned()),
            ty: sp.map(|x| x.ty),
            pads: chosen
                .map(|u| u.pads_of(n).into_iter().map(str::to_owned).collect())
                .unwrap_or_default(),
            net: None,
            nc: node == Some(&Node::Nc),
            in_symbol: sp.is_some(),
        });
    }
    let library = match (lc, symbol) {
        (None, _) => Some(Error::new(
            Code::NotFound,
            "the library component doesn't resolve",
        )),
        (_, Some(Err(e))) => Some(e),
        _ => None,
    };
    let occ = &occs[o];
    let reference = format!("{}{cid}", prefix(design, &occ.path));
    let value = c
        .value
        .clone()
        .or_else(|| lc.map(|l| l.value.clone()).filter(|v| !v.is_empty()));
    let (refdes, refdes_error) = match refdes(p, design, occs, o, cid, c, value.as_deref()) {
        Ok(r) => (r, None),
        Err(e) => (None, Some(e)),
    };
    let jumper = crate::conn::jumper_state_of(p, c);
    let occurrence = Occurrence {
        reference,
        block: occ.files.id.clone(),
        component: cid.clone(),
        refdes,
        refdes_error,
        of: ref_text(alias, ObjKind::Libcomp, &c.of.id),
        footprint: chosen.map(|u| fp_text(&u.footprint)),
        value,
        pins,
        library,
        libcomp_faults,
        footprint_unlisted: c.footprint.is_some() && chosen.is_none(),
        file: crate::design::part_path(&occ.files.id, crate::design::Part::Component, cid),
        jumper: jumper.as_ref().map(|(s, _, j)| (*s, j.clone())),
        jumper_from: jumper.map(|(_, f, _)| f),
        assembly: lc
            .map(|l| l.assembly.rotation_mdeg.clone())
            .unwrap_or_default(),
    };
    (occurrence, keys)
}

impl Netlist {
    /// Each net's representative: the least index in the group bridged
    /// jumpers tie it into, else its own (ryueda 16.E).
    pub fn tied(&self) -> Vec<usize> {
        let mut up: Vec<usize> = (0..self.nets.len()).collect();
        fn root(up: &mut [usize], mut i: usize) -> usize {
            while up[i] != i {
                up[i] = up[up[i]];
                i = up[i];
            }
            i
        }
        for t in &self.ties {
            for w in t.ids.windows(2) {
                let (a, b) = (root(&mut up, w[0]), root(&mut up, w[1]));
                let (lo, hi) = (a.min(b), a.max(b));
                up[hi] = lo;
            }
        }
        (0..up.len()).map(|i| root(&mut up, i)).collect()
    }

    /// The groups of two nets or more that bridged jumpers tie, each by
    /// its representative ([`Netlist::tied`]), its members ascending:
    /// one pass, so a check can ask a net's group without scanning every
    /// net (#1976 review: ERC had been O(nets²)).
    pub fn tie_groups(tied: &[usize]) -> BTreeMap<usize, Vec<usize>> {
        let mut out: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        // A representative is its group's least index, so it comes first.
        for (i, r) in tied.iter().enumerate() {
            if *r != i {
                out.entry(*r).or_insert_with(|| vec![*r]).push(i);
            }
        }
        out
    }

    /// A pin's reference.
    pub fn pin_ref(&self, c: usize, i: usize) -> String {
        format!(
            "{}/{}",
            self.occurrences[c].reference, self.occurrences[c].pins[i].number
        )
    }

    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::json;
        let occurrences: Vec<serde_json::Value> = self
            .occurrences
            .iter()
            .map(|o| {
                let mut v = json!(o);
                for (i, pin) in o.pins.iter().enumerate() {
                    if let Some(n) = pin.net {
                        v["pins"][i]["net"] = json!(self.nets[n].id);
                    }
                }
                v
            })
            .collect();
        let nets: Vec<serde_json::Value> = self
            .nets
            .iter()
            .map(|n| {
                let mut v = json!(n);
                v["members"] = n
                    .members
                    .iter()
                    .map(|&(c, i)| {
                        let o = &self.occurrences[c];
                        json!({
                            "pin": self.pin_ref(c, i),
                            "refdes": o.refdes,
                            "number": o.pins[i].number,
                            "pads": o.pins[i].pads,
                        })
                    })
                    .collect();
                v
            })
            .collect();
        let mut v = json!({
            "design": self.design,
            "root": self.root,
            "occurrences": occurrences,
            "nets": nets,
        });
        if !self.ties.is_empty() {
            v["ties"] = json!(self.ties);
        }
        v
    }
}

/// `netlist`: a design's flattened netlist (the project's one design
/// when none is named).
pub fn netlist(p: &Project, design: Option<&str>) -> Result<serde_json::Value> {
    let id = one_design(p, design)?;
    Ok(flatten(p, &id)?.to_json())
}

/// The design a request names (by ID or name), or the project's only one.
pub fn one_design(p: &Project, design: Option<&str>) -> Result<Id> {
    match design {
        Some(text) => {
            let by_id = p.conn.designs.keys().find(|k| k.as_str() == text);
            let by_name = || {
                let mut hits = p
                    .conn
                    .designs
                    .iter()
                    .filter(|(_, d)| d.item.as_ref().is_ok_and(|d| d.name == text));
                let first = hits.next().map(|(id, _)| id);
                first.filter(|_| hits.next().is_none())
            };
            by_id.or_else(by_name).cloned().ok_or_else(|| {
                Error::new(Code::NotFound, format!("there is no design {text}"))
                    .with("design", text)
            })
        }
        None => match p.conn.designs.keys().collect::<Vec<_>>().as_slice() {
            [one] => Ok((*one).clone()),
            [] => Err(Error::new(
                Code::NotFound,
                "the project has no design; `ryueda design create` makes one",
            )),
            many => Err(Error::new(
                Code::InvalidParam,
                format!("the project has {} designs: name one", many.len()),
            )
            .with("designs", many)),
        },
    }
}

#[cfg(test)]
pub(crate) mod tests {

    #[test]
    fn a_netlist_reads_a_pinned_components_objects() {
        use crate::project::{Manifest, Project, resolve};
        let (_d, board, fake) = crate::project::tests::pinned_board();
        let m =
            Manifest::read(&std::fs::read(board.join(crate::project::MANIFEST)).unwrap()).unwrap();
        let load = |pins: &dyn crate::pin::Resolve| {
            Project::load_from(
                &board,
                &crate::source::Folder(&board),
                &resolve(&board, &m),
                pins,
            )
            .unwrap()
        };
        let p = load(&fake);
        let n = flatten(&p, &Id::parse("d", "d").unwrap()).unwrap();
        let o = n
            .occurrences
            .iter()
            .find(|o| o.of == "lib/passives/libcomp/r_100k")
            .expect("a pinned placement");
        assert!(o.library.is_none(), "{:?}", o.library);
        assert!(o.pins.iter().all(|x| x.in_symbol));
        // ERC judges the pinned library, not the working one.
        assert!(crate::erc::placed_libcomp(&p, &o.of).is_some());
        // A pin that doesn't resolve is its placement's fault, as a
        // working library that doesn't is.
        let q = load(&crate::pin::NoPins);
        let e = flatten(&q, &Id::parse("d", "d").unwrap()).unwrap_err();
        assert_eq!(e.details["faults"][0]["code"], "not_a_git_repo", "{e:?}");
        assert!(crate::erc::placed_libcomp(&q, "lib/passives/libcomp/r_100k").is_none());
    }
    #[test]
    fn a_designs_refusal_declares_its_details() {
        // The eda fuzzer's crash (#1499): a design whose file is unsound is
        // refused under its file's code (`invalid_document` there), with the
        // design named, and that code didn't declare `design`, so a debug
        // build's check panicked as the error left ryueda.
        let (dir, _) = project(&[]);
        let board = dir.path().join("board");
        write_atomic(&board.join("designs/d.json"), "{\"kind\":\"design\"}").unwrap();
        let q = Project::load(&board).unwrap();
        let e = flatten(&q, &Id::parse("d", "d").unwrap()).unwrap_err();
        assert_eq!(e.details["design"], "d", "{e:?}");
        assert!(crate::error::details::keys(e.code).is_some(), "{e:?}");
        let problems = crate::error::details::problems(e.code, &e.details);
        assert!(problems.is_empty(), "{e:?}: {problems:?}");
    }
    use super::*;
    use crate::project::ProjectKind;
    use crate::project::tests::{design_in, library_in, manifest};
    use crate::source::write_atomic;
    use serde_json::json;

    /// A project holding the test library and design, with `extra` files.
    pub fn project(extra: &[(&str, serde_json::Value)]) -> (tempfile::TempDir, Project) {
        let dir = tempfile::tempdir().unwrap();
        let board = dir.path().join("board");
        manifest(&board, ProjectKind::Design, &[]);
        library_in(&board);
        design_in(&board);
        for (path, v) in extra {
            write_atomic(&board.join(path), crate::canonical::to_string(v)).unwrap();
        }
        let p = Project::load(&board).unwrap();
        (dir, p)
    }

    /// The CLI fixture `name` (`tests/data/cli-fixtures/<name>`) copied
    /// into a temporary folder and loaded, with its one design.
    pub fn fixture(name: &str) -> (tempfile::TempDir, Project, Id) {
        fn copy(from: &std::path::Path, to: &std::path::Path) {
            std::fs::create_dir_all(to).unwrap();
            for e in std::fs::read_dir(from).unwrap() {
                let e = e.unwrap();
                let at = to.join(e.file_name());
                if e.file_type().unwrap().is_dir() {
                    copy(&e.path(), &at);
                } else {
                    std::fs::copy(e.path(), at).unwrap();
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/cli-fixtures")
            .join(name);
        copy(&from, dir.path());
        let p = Project::load(&dir.path().join("board")).unwrap();
        let design = one_design(&p, None).unwrap();
        (dir, p, design)
    }

    /// Sets library component `id`'s pin data for `pin` (a JSON object) in
    /// the project at `dir/board`, and loads it again.
    pub fn set_pin_data(
        dir: &std::path::Path,
        id: &str,
        pin: &str,
        data: serde_json::Value,
    ) -> Project {
        let board = dir.join("board");
        let path = board.join(format!("library/components/{id}.json"));
        let mut c: serde_json::Value =
            crate::canonical::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        c["pin_data"][pin] = data;
        c["format"] = json!(5);
        write_atomic(&path, crate::canonical::to_string(&c)).unwrap();
        Project::load(&board).unwrap()
    }

    /// Every block's levels, as `net show` and `schematic show` ask them.
    fn all_levels(p: &Project) -> BTreeMap<Id, BTreeMap<String, Vec<Level>>> {
        p.conn
            .blocks
            .keys()
            .map(|b| (b.clone(), block_levels(p, b)))
            .collect()
    }

    /// The CLI fixture `name` in a session, with one block and one net of
    /// it that has a level and isn't a rail.
    fn leveled(name: &str) -> (tempfile::TempDir, crate::session::Session, Id, Id) {
        let (dir, p, _) = fixture(name);
        let (b, n) = all_levels(&p)
            .iter()
            .find_map(|(b, l)| {
                let n = l.keys().find(|k| !k.starts_with("rail:"))?;
                Some((b.clone(), Id::parse(n, "net").unwrap()))
            })
            .expect("a driven net");
        let s = crate::session::Session::open(&dir.path().join("board")).unwrap();
        (dir, s, b, n)
    }

    /// #1975: once a project's levels were asked, renaming a net and
    /// showing it flattens no design; an edit of anything else about the
    /// net does. With the block drawn, the write lays the drawing out
    /// again, which reads designators, and the show still flattens nothing.
    #[test]
    fn a_rename_and_a_show_flatten_nothing() {
        let (_dir, mut s, b, n) = leveled("rp2040");
        let at = format!("{b}/{n}");
        let count = || FLATTENS.with(|c| c.get());
        crate::partcmd::net_show(s.project(), &at).unwrap();
        let shown = count();
        crate::partcmd::net_show(s.project(), &at).unwrap();
        assert_eq!(count(), shown, "a second show flattened again");
        let before = block_levels(s.project(), &b);
        crate::partcmd::net_rename(&mut s, &at, "RENAMED", None).unwrap();
        let renamed = count();
        let v = crate::partcmd::net_show(s.project(), &at).unwrap();
        assert_eq!(count(), renamed, "the show after a rename flattened");
        assert_eq!(renamed, shown, "the rename flattened");
        assert_eq!(v["net"]["name"], "RENAMED");
        assert!(v["level"].is_object(), "{v}");
        assert_eq!(block_levels(s.project(), &b), before);
        // A tag isn't a name: nothing is carried.
        let mut net = s.project().conn.blocks[&b].nets[&n].item.clone().unwrap();
        net.tags.insert("critical".into());
        let mut w = crate::write::Writes::default();
        w.put(
            crate::design::part_path(&b, crate::design::Part::Net, &n),
            &net,
            crate::conn::NET_KIND,
        );
        crate::write::commit(&mut s, "a tag", w).unwrap();
        crate::partcmd::net_show(s.project(), &at).unwrap();
        assert!(count() > renamed, "an edit that isn't a rename carried");
        // Drawn: the rename writes the drawing too.
        crate::schemcmd::layout(&mut s, None, None, None, false, None, None).unwrap();
        crate::partcmd::net_show(s.project(), &at).unwrap();
        let drawn = s.project().conn.blocks[&b].layout.clone();
        assert!(drawn.is_some());
        crate::partcmd::net_rename(&mut s, &at, "RENAMED_AGAIN", None).unwrap();
        let renamed = count();
        crate::partcmd::net_show(s.project(), &at).unwrap();
        assert_eq!(count(), renamed, "the show after a drawn rename flattened");
    }

    /// Kept and carried levels are a freshly loaded project's, after
    /// seeded renames, class changes, pin moves and rail edits.
    #[test]
    fn carried_levels_are_a_fresh_projects() {
        for (name, steps) in [("rp2040", 24), ("breakout", 40)] {
            let (dir, mut s, ..) = leveled(name);
            let board = dir.path().join("board");
            let mut seed = 0x27b2_u64;
            let mut next = |n: usize| {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                (seed >> 33) as usize % n
            };
            let mut done = [0; 5];
            for step in 0..steps {
                // Asked before every write, so there is something to carry.
                all_levels(s.project());
                let p = s.project();
                let blocks: Vec<&Id> = p
                    .conn
                    .blocks
                    .iter()
                    .filter(|(_, b)| !b.nets.is_empty() && !b.components.is_empty())
                    .map(|(id, _)| id)
                    .collect();
                let bid = blocks[next(blocks.len())].clone();
                let b = &p.conn.blocks[&bid];
                let nid = b.nets.keys().nth(next(b.nets.len())).unwrap().clone();
                let mut net = b.nets[&nid].item.clone().unwrap();
                let net_path = crate::design::part_path(&bid, crate::design::Part::Net, &nid);
                let mut w = crate::write::Writes::default();
                let kind = step % 5;
                match kind {
                    // Two of five are renames, one straight after another.
                    0 | 1 => {
                        net.name = format!("N_{step}");
                        w.put(net_path, &net, crate::conn::NET_KIND);
                    }
                    2 => {
                        net.tags.insert(format!("t{step}"));
                        w.put(net_path, &net, crate::conn::NET_KIND);
                    }
                    3 => {
                        // A pin of the part with most, moved to another net.
                        let wired = |c: &crate::conn::Component| {
                            c.pins
                                .values()
                                .filter(|n| matches!(n, Node::Net(_)))
                                .count()
                        };
                        let (cid, c) = b
                            .components
                            .iter()
                            .max_by_key(|(_, c)| c.item.as_ref().map_or(0, wired))
                            .unwrap();
                        let mut c = c.item.clone().unwrap();
                        let on: Vec<String> = c
                            .pins
                            .iter()
                            .filter(|(_, n)| matches!(n, Node::Net(_)))
                            .map(|(k, _)| k.clone())
                            .collect();
                        let pin = on[next(on.len())].clone();
                        c.pins.insert(pin, Node::Net(nid.clone()));
                        w.put(
                            crate::design::part_path(&bid, crate::design::Part::Component, cid),
                            &c,
                            crate::conn::COMPONENT_KIND,
                        );
                    }
                    _ => {
                        let rails: Vec<(&Id, crate::conn::Rail)> = p
                            .conn
                            .rails
                            .iter()
                            .filter_map(|(id, r)| Some((id, r.item.clone().ok()?)))
                            .filter(|(_, r)| r.voltage.is_some())
                            .collect();
                        let (id, mut r) = rails[next(rails.len())].clone();
                        r.voltage = Some(format!("{}.{} V", 1 + next(5), next(10)));
                        w.put(crate::topcmd::rail_path(id), &r, crate::conn::RAIL_KIND);
                    }
                }
                crate::write::commit_own(&mut s, "a step", w).unwrap();
                done[kind] += 1;
                let fresh = Project::load(&board).unwrap();
                assert_eq!(
                    all_levels(s.project()),
                    all_levels(&fresh),
                    "{name}, step {step} (kind {kind})"
                );
            }
            assert!(done.iter().all(|n| *n > 3), "{done:?}");
            // A rename onto another net's name is a fault, so the design
            // flattens no longer: its levels aren't carried past that.
            all_levels(s.project());
            let (bid, b) = s
                .project()
                .conn
                .blocks
                .iter()
                .find(|(_, b)| b.nets.len() > 1)
                .unwrap();
            let mut nets = b.nets.iter();
            let (nid, net) = nets.next().unwrap();
            let mut net = net.item.clone().unwrap();
            net.name = nets.next().unwrap().1.item.clone().unwrap().name;
            let mut w = crate::write::Writes::default();
            w.put(
                crate::design::part_path(bid, crate::design::Part::Net, nid),
                &net,
                crate::conn::NET_KIND,
            );
            crate::write::commit_own(&mut s, "a clash", w).unwrap();
            let clashed = all_levels(s.project());
            assert_eq!(clashed, all_levels(&Project::load(&board).unwrap()));
            assert!(clashed.values().all(BTreeMap::is_empty), "{clashed:?}");
        }
    }

    /// ryueda 18.E: a rail's level is its voltage; a driven net's is its
    /// driver's highest supply rail, or its domain pin's with pin data; a
    /// net nothing drives has none.
    #[test]
    fn every_net_has_a_level_from_its_rail_or_its_driver() {
        let (dir, p, design) = fixture("rp2040");
        let nl = flatten(&p, &design).unwrap();
        let named =
            |nl: &Netlist, name: &str| nl.nets.iter().find(|n| n.name == name).cloned().unwrap();
        let v3 = named(&nl, "+3V3").level.unwrap();
        assert_eq!((v3.volts, v3.from.as_str()), (3.3, "rail"));
        // GPIO25: the RP2040's pin 37 (bidirectional), a jumper and a
        // header. +3V3 (IOVDD) over +1V1 (DVDD).
        let l = named(&nl, "GPIO25")
            .level
            .expect("a driven net has a level");
        assert_eq!((l.volts, l.text.as_str()), (3.3, "3.3 V"));
        assert_eq!(l.from, "supply U3 (+3V3, its highest)");
        let p = set_pin_data(
            dir.path(),
            "rp2040_rp2040",
            "GPIO25",
            json!({"domain": "IOVDD"}),
        );
        let nl = flatten(&p, &design).unwrap();
        let l = named(&nl, "GPIO25").level.unwrap();
        assert!(
            l.from.starts_with("domain U3/") && l.from.ends_with("(IOVDD on +3V3)"),
            "{l:?}"
        );
        // A domain on the core rail sets the level to it.
        let p = set_pin_data(
            dir.path(),
            "rp2040_rp2040",
            "GPIO25",
            json!({"domain": "DVDD"}),
        );
        let nl = flatten(&p, &design).unwrap();
        assert_eq!(named(&nl, "GPIO25").level.unwrap().volts, 1.1);
        // USB_BOOT: a jumper and a resistor, nothing that drives.
        assert_eq!(named(&nl, "USB_BOOT").level, None);
    }

    /// ryueda 18.E (review of #1929): a DNP part is electrically absent,
    /// so its drivers set no net's level. With U3 DNP, GPIO25 (driven by
    /// U3 alone) has none, and no other net's level names U3.
    #[test]
    fn a_dnp_driver_sets_no_level() {
        let (dir, p, design) = fixture("rp2040");
        let nl = flatten(&p, &design).unwrap();
        let gpio = |nl: &Netlist| {
            nl.nets
                .iter()
                .find(|n| n.name == "GPIO25")
                .cloned()
                .unwrap()
        };
        assert!(gpio(&nl).level.is_some());
        let p = tag_in(dir.path(), "mitayi", "u3", "dnp");
        let nl = flatten(&p, &design).unwrap();
        assert_eq!(gpio(&nl).level, None);
        for n in &nl.nets {
            if let Some(l) = &n.level {
                assert!(!l.from.contains("U3"), "{}: {l:?}", n.name);
            }
        }
    }

    /// Adds `tag` to block `top`'s component `name` in the project at
    /// `dir/board` (a component with tags is format 2), and loads it again.
    pub fn tag(dir: &std::path::Path, name: &str, tag: &str) -> Project {
        tag_in(dir, "top", name, tag)
    }

    /// [`tag`] on block `block`'s component.
    pub fn tag_in(dir: &std::path::Path, block: &str, name: &str, tag: &str) -> Project {
        let board = dir.join("board");
        let path = board.join(format!("blocks/{block}/components/{name}.json"));
        let mut c: serde_json::Value =
            crate::canonical::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let mut tags: Vec<serde_json::Value> = c["tags"].as_array().cloned().unwrap_or_default();
        tags.push(json!(tag));
        c["tags"] = serde_json::Value::Array(tags);
        c["format"] = json!(2);
        write_atomic(&path, crate::canonical::to_string(&c)).unwrap();
        Project::load(&board).unwrap()
    }

    #[test]
    fn a_bridged_jumper_ties_its_nets_and_an_open_one_doesnt() {
        // ryueda 16.E: SJ1's pins on A and B.
        let pin = |i: i64| json!({"name": "~", "type": "passive", "at": [0, i * 2_540_000], "side": "left", "length_nm": 2_540_000});
        let files = |state: Option<&str>| {
            let mut c = json!({"kind": "ryueda.component", "format": 1, "of": {"id": "sj"}, "refdes": "SJ1",
                               "pins": {"1": "a", "2": "b"}});
            if let Some(s) = state {
                c["format"] = json!(3);
                c["jumper_state"] = json!(s);
            }
            vec![
                (
                    "blocks/top/nets/a.json",
                    json!({"kind": "ryueda.net", "format": 1, "name": "A"}),
                ),
                (
                    "blocks/top/nets/b.json",
                    json!({"kind": "ryueda.net", "format": 1, "name": "B"}),
                ),
                (
                    "library/symbols/sj.json",
                    json!({"kind": "ryueda.symbol", "format": 1, "name": "SJ", "units": 1, "pins": {"1": pin(0), "2": pin(1)}}),
                ),
                (
                    "library/components/sj.json",
                    json!({"kind": "ryueda.libcomp", "format": 7, "symbol": {"id": "sj"}, "prefix": "JP",
                           "category": "jumper", "jumper": {"kind": "solder", "default": "bridged"}}),
                ),
                ("blocks/top/components/sj1.json", c),
            ]
        };
        // The library component's default is bridged.
        let (_d, p) = project(&files(None));
        let d = one_design(&p, None).unwrap();
        let n = flatten(&p, &d).unwrap();
        assert_eq!(n.ties.len(), 1, "{:?}", n.ties);
        assert_eq!(n.ties[0].part, "SJ1");
        assert_eq!(n.ties[0].nets, ["A", "B"]);
        let tied = n.tied();
        let ia = n.nets.iter().position(|x| x.name == "A").unwrap();
        let ib = n.nets.iter().position(|x| x.name == "B").unwrap();
        assert_eq!(tied[ia], tied[ib]);
        assert_eq!(tied[ia], ia.min(ib));
        assert_eq!(
            Netlist::tie_groups(&tied),
            BTreeMap::from([(ia.min(ib), vec![ia.min(ib), ia.max(ib)])])
        );
        assert_eq!(
            Netlist::tie_groups(&[0, 0, 2, 3, 0, 2]),
            BTreeMap::from([(0, vec![0, 1, 4]), (2, vec![2, 5])]),
            "untied nets are no group"
        );
        assert_eq!(n.to_json()["ties"][0]["nets"], json!(["A", "B"]));
        // An override to open unties them, and the netlist says nothing.
        let (_d, p) = project(&files(Some("open")));
        let n = flatten(&p, &d).unwrap();
        assert!(n.ties.is_empty());
        assert!(n.to_json().get("ties").is_none());
        assert!(n.tied().iter().enumerate().all(|(i, r)| i == *r));
    }

    #[test]
    fn nets_and_rails_carry_their_class() {
        let (_dir, p) = project(&[
            (
                "classes/power.json",
                json!({"format": 1, "kind": "ryueda.class", "name": "Power"}),
            ),
            (
                "rails/gnd.json",
                json!({"format": 1, "kind": "ryueda.rail", "name": "GND", "class": "power"}),
            ),
        ]);
        let d = one_design(&p, None).unwrap();
        let n = flatten(&p, &d).unwrap();
        let classed: Vec<&FlatNet> = n.nets.iter().filter(|x| x.class.is_some()).collect();
        assert_eq!(
            classed.len(),
            1,
            "{:?}",
            n.nets.iter().map(|x| (&x.id, &x.class)).collect::<Vec<_>>()
        );
        assert_eq!(classed[0].rail.as_ref().unwrap().as_str(), "gnd");
        assert_eq!(classed[0].class.as_ref().unwrap().as_str(), "power");
        assert_eq!(serde_json::to_value(classed[0]).unwrap()["class"], "power");
        let plain = n.nets.iter().find(|x| x.class.is_none()).unwrap();
        assert!(serde_json::to_value(plain).unwrap().get("class").is_none());
    }

    #[test]
    fn paired_nets_carry_their_partner_and_target() {
        let (dir, _) = project(&[]);
        let board = dir.path().join("board");
        let net = |name: &str, with: &str, pol: &str| {
            json!({"kind": "ryueda.net", "format": 1, "name": name, "impedance": "90 Ohm",
                   "pair": {"with": with, "polarity": pol}})
        };
        for (path, v) in [
            ("blocks/top/nets/dp.json", net("D_P", "dn", "p")),
            ("blocks/top/nets/dn.json", net("D_N", "dp", "n")),
        ] {
            write_atomic(&board.join(path), crate::canonical::to_string(&v)).unwrap();
        }
        let p = Project::load(&board).unwrap();
        let d = one_design(&p, None).unwrap();
        let n = flatten(&p, &d).unwrap();
        let dp = n.nets.iter().find(|x| x.name == "D_P").unwrap();
        let pair = dp.pair.as_ref().unwrap();
        assert_eq!(pair.polarity, crate::conn::Polarity::P);
        let dn = n.nets.iter().find(|x| x.name == "D_N").unwrap();
        assert_eq!(pair.with, dn.id);
        assert_eq!(dp.impedance.as_deref(), Some("90 Ohm"));
        let v = serde_json::to_value(dp).unwrap();
        assert_eq!(v["pair"]["polarity"], "p");
        assert!(v.get("impedance").is_none(), "{v}");
        let plain = n.nets.iter().find(|x| x.pair.is_none()).unwrap();
        assert!(serde_json::to_value(plain).unwrap().get("pair").is_none());
    }

    /// [`project`] with manifest properties `props` (plan 2.E's title
    /// block).
    pub fn project_with_properties(props: &[(&str, &str)]) -> (tempfile::TempDir, Project) {
        let (dir, _) = project(&[]);
        let board = dir.path().join("board");
        let mut m = crate::project::Manifest::read(
            &std::fs::read(board.join(crate::project::MANIFEST)).unwrap(),
        )
        .unwrap();
        for (k, v) in props {
            m.properties.insert((*k).to_owned(), (*v).to_owned());
        }
        write_atomic(&board.join(crate::project::MANIFEST), m.to_text()).unwrap();
        let p = Project::load(&board).unwrap();
        (dir, p)
    }

    fn id(s: &str) -> Id {
        Id::parse(s, "test").unwrap()
    }

    /// A design is flattened once per project value (ryueda 21.B): the
    /// memo gives the very netlist again, equal to `flatten`'s, and a
    /// clone (which may be changed) flattens afresh.
    #[test]
    fn a_design_is_flattened_once_per_project() {
        let (_dir, p) = project(&[]);
        let a = flattened(&p, &id("d")).unwrap();
        let b = flattened(&p, &id("d")).unwrap();
        assert!(std::sync::Arc::ptr_eq(&a, &b));
        assert_eq!(
            format!("{a:?}"),
            format!("{:?}", flatten(&p, &id("d")).unwrap())
        );
        let q = p.clone();
        let c = flattened(&q, &id("d")).unwrap();
        assert!(!std::sync::Arc::ptr_eq(&a, &c));
        assert_eq!(format!("{a:?}"), format!("{c:?}"));
        // Its net index is kept beside it, the netlist's own (ryueda
        // 25.A), and never outlives it.
        let nets = |p: &Project| crate::board::route::nets(p, &id("d")).unwrap();
        let x = nets(&p);
        assert!(std::sync::Arc::ptr_eq(&x, &nets(&p)));
        let of = |n: &Netlist| format!("{:?}", crate::netref::Index::of(n));
        assert_eq!(format!("{x:?}"), of(&a));
        let mut renamed = p.clone();
        let conn = std::sync::Arc::make_mut(&mut renamed.conn);
        for r in conn.rails.values_mut() {
            r.item.as_mut().unwrap().name = "RENAMED".into();
        }
        let y = nets(&renamed);
        assert!(!std::sync::Arc::ptr_eq(&x, &y));
        assert!(x.find("RENAMED").unwrap().is_none());
        assert_eq!(format!("{y:?}"), of(&flatten(&renamed, &id("d")).unwrap()));
        // A design that doesn't flatten keeps its refusal.
        assert!(flattened(&p, &id("nope")).is_err());
        assert!(flattened(&p, &id("nope")).is_err());
    }

    #[test]
    fn a_design_flattens_through_its_instances() {
        let (_dir, p) = project(&[]);
        let n = flatten(&p, &id("d")).unwrap();
        let refs: Vec<(&str, Option<&str>)> = n
            .occurrences
            .iter()
            .map(|o| (o.reference.as_str(), o.refdes.as_deref()))
            .collect();
        assert_eq!(
            refs,
            [
                ("d:r1", Some("R1")),
                ("d:ch_a/u1", Some("U1_A")),
                ("d:ch_b/u1", Some("U1_B")),
            ]
        );
        let names: Vec<(&str, &str)> = n
            .nets
            .iter()
            .map(|x| (x.name.as_str(), x.id.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("3V3", "d:rail:v3v3"),
                ("GND", "d:rail:gnd"),
                ("SDA", "d:sda")
            ]
        );
        let v = n.to_json();
        let sda = &v["nets"][2];
        let pins: Vec<&serde_json::Value> = sda["members"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| &m["pin"])
            .collect();
        assert_eq!(
            pins,
            [
                &json!("d:ch_a/u1/1"),
                &json!("d:ch_b/u1/1"),
                &json!("d:r1/1")
            ]
        );
        assert_eq!(sda["members"][2]["pads"], json!(["1"]));
        assert_eq!(sda["ports"][0]["port"], "d:ch_a/port:sda");
        assert_eq!(sda["ports"][0]["edge"], false);
        assert_eq!(v["occurrences"][0]["pins"][1]["net"], "d:rail:v3v3");
        assert_eq!(
            v["occurrences"][0]["footprint"],
            "lib/self/footprint/r_0402_1005metric"
        );
        assert_eq!(v["occurrences"][0]["value"], "100k");
        assert_eq!(
            n.nets[0].voltages,
            [("3.3 V".to_owned(), "rail/v3v3".to_owned())]
        );
    }

    #[test]
    fn channel_rules_compose_outward_and_overrides_replace() {
        let mut ch_a = json!({"kind": "ryueda.instance", "format": 1, "of": "s", "ports": {"sda": "sda"},
            "refdes": {"rule": "offset", "value": 100}, "overrides": {"u1": "U7"}});
        let (_dir, p) = project(&[("blocks/top/instances/ch_a.json", ch_a.clone())]);
        let n = flatten(&p, &id("d")).unwrap();
        assert_eq!(n.occurrences[1].refdes.as_deref(), Some("U7"));
        ch_a["overrides"] = json!({});
        let (_dir, p) = project(&[("blocks/top/instances/ch_a.json", ch_a)]);
        let n = flatten(&p, &id("d")).unwrap();
        assert_eq!(n.occurrences[1].refdes.as_deref(), Some("U101"));
        // Nested: the inner rule first, then the outer, as phase 0 gave.
        let (_dir, p) = project(&[
            (
                "blocks/top/instances/ch_a.json",
                json!({"kind": "ryueda.instance", "format": 1, "of": "m",
                    "refdes": {"rule": "suffix", "value": "_A"}}),
            ),
            (
                "blocks/m/block.json",
                json!({"kind": "ryueda.block", "format": 1, "name": "Mid"}),
            ),
            (
                "blocks/m/instances/x.json",
                json!({"kind": "ryueda.instance", "format": 1, "of": "s",
                    "refdes": {"rule": "offset", "value": 100}}),
            ),
        ]);
        let n = flatten(&p, &id("d")).unwrap();
        let r = |reference: &str| {
            n.occurrences
                .iter()
                .find(|o| o.reference == reference)
                .and_then(|o| o.refdes.clone())
        };
        assert_eq!(r("d:ch_a/x/u1").as_deref(), Some("U101_A"));
    }

    #[test]
    fn formats_read_properties_from_every_level_and_stack_layers() {
        let inst = |of: &str, refdes: &str| json!({"kind": "ryueda.instance", "format": 2, "of": of, "refdes": refdes});
        let (_dir, p) = project(&[
            (
                "blocks/top/instances/ch_a.json",
                inst("s", "{prefix}{number + base * stack_index}{rest}"),
            ),
            (
                "blocks/s/block.json",
                json!({"kind": "ryueda.block", "format": 2, "name": "Sensor",
                    "ports": {"sda": {"name": "SDA", "direction": "bidirectional"}},
                    "properties": {"base": "100"}}),
            ),
        ]);
        let n = flatten(&p, &id("d")).unwrap();
        let r = |reference: &str| {
            let o = n
                .occurrences
                .iter()
                .find(|o| o.reference == reference)
                .unwrap();
            (o.refdes.clone(), o.refdes_error.as_ref().map(|e| e.code))
        };
        assert_eq!(r("d:ch_a/u1"), (Some("U101".into()), None));
        assert_eq!(r("d:ch_b/u1"), (Some("U1_B".into()), None));
        // A format naming no property leaves no designator, and says why.
        let (_dir, p) = project(&[(
            "blocks/top/instances/ch_b.json",
            inst("s", "{refdes}_{stack_letter}{missing}"),
        )]);
        let n = flatten(&p, &id("d")).unwrap();
        let o = n
            .occurrences
            .iter()
            .find(|o| o.reference == "d:ch_b/u1")
            .unwrap();
        assert_eq!(
            (o.refdes.as_deref(), o.refdes_error.as_ref().map(|e| e.code)),
            (None, Some(Code::PropertyUnknown))
        );
        let (_dir, p) = project(&[(
            "blocks/top/instances/ch_b.json",
            inst("s", "{refdes}_{stack_letter}{stack_count}"),
        )]);
        let n = flatten(&p, &id("d")).unwrap();
        let o = n
            .occurrences
            .iter()
            .find(|o| o.reference == "d:ch_b/u1")
            .unwrap();
        assert_eq!(o.refdes.as_deref(), Some("U1_B2"));
    }

    #[test]
    fn edges_and_unmapped_ports_are_nets_of_their_own() {
        // The root has an edge port pins reach; a sensor's port left
        // unmapped is its own net.
        let top = json!({"kind": "ryueda.block", "format": 1, "name": "Top",
            "ports": {"vin": {"name": "VIN", "direction": "power", "voltage": "5 V"}}});
        let r1 = json!({"kind": "ryueda.component", "format": 1, "of": {"id": "r_100k"}, "refdes": "R1",
            "pins": {"1": {"port": "vin"}, "2": "nc"}});
        let ch_b = json!({"kind": "ryueda.instance", "format": 1, "of": "s"});
        let (_dir, p) = project(&[
            ("blocks/top/block.json", top),
            ("blocks/top/components/r1.json", r1),
            ("blocks/top/instances/ch_b.json", ch_b),
        ]);
        let n = flatten(&p, &id("d")).unwrap();
        let ids: Vec<&str> = n.nets.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "d:rail:v3v3",
                "d:rail:gnd",
                "d:sda",
                "d:port:vin",
                "d:ch_b/port:sda"
            ]
        );
        let vin = &n.nets[3];
        assert_eq!((vin.name.as_str(), vin.ports[0].edge), ("VIN", true));
        assert_eq!(vin.voltages, [("5 V".to_owned(), "d:port:vin".to_owned())]);
        assert_eq!(n.nets[4].name, "ch_b/SDA");
        assert!(n.occurrences[0].pins[1].nc);
    }

    #[test]
    fn a_design_reading_a_broken_file_is_refused() {
        let bad = json!({"kind": "ryueda.component", "format": 1, "of": {"id": "r_100k"}, "pins": {"1": "gone"}});
        let (_dir, p) = project(&[("blocks/s/components/u2.json", bad)]);
        let e = flatten(&p, &id("d")).unwrap_err();
        assert_eq!(e.code, Code::NetNotFound);
        assert_eq!(
            e.details["faults"][0]["details"]["path"],
            "blocks/s/components/u2.json"
        );
        assert_eq!(flatten(&p, &id("nope")).unwrap_err().code, Code::NotFound);
        assert_eq!(one_design(&p, None).unwrap(), id("d"));
        assert_eq!(one_design(&p, Some("Breakout")).unwrap(), id("d"));
    }

    #[test]
    fn one_thread_and_eight_flatten_alike() {
        let (_dir, p) = project(&[]);
        let run = |n| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
                .install(|| flatten(&p, &id("d")).unwrap().to_json())
        };
        assert_eq!(run(1), run(8));
    }
}
