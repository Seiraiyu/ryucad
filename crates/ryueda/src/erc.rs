//! ERC: a fixed set of checks with stable codes over each design's
//! flattened netlist. Each finding names what it is about by reference
//! and has a stable ID, a hash of its code, design and references, so a
//! waiver survives unrelated edits. The pin-type matrix is KiCad's,
//! built in; severities and waivers are project data (`erc.json`).

use crate::conn::{Direction, Node, exact_value};
use crate::error::{Code, Result};
use crate::fault::{self, Fault, Severity};
use crate::id::Id;
use crate::netlist::{FlatNet, Netlist, flatten};
use crate::project::{Project, SELF};
use crate::symbol::PinType;
use crate::units::Dim;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Every ERC code with its default severity, in the order output lists
/// them. The testbenches' findings (`sim_*`, design 1144) are listed
/// here so `erc.json` can set their severities and waive them, though
/// ERC itself never runs a testbench.
pub const CODES: [(Code, Severity); 29] = [
    (Code::PinConflict, Severity::Error),
    (Code::PowerUndriven, Severity::Error),
    (Code::PinUnconnected, Severity::Warning),
    (Code::NcConnected, Severity::Error),
    (Code::NetSinglePin, Severity::Warning),
    (Code::InputUndriven, Severity::Warning),
    (Code::RefdesDuplicate, Severity::Error),
    (Code::RefdesMissing, Severity::Error),
    (Code::FootprintMissing, Severity::Error),
    (Code::PinWithoutPad, Severity::Error),
    (Code::PinNotFound, Severity::Error),
    (Code::PairUnmatched, Severity::Error),
    (Code::IntentConflict, Severity::Warning),
    (Code::LibraryFault, Severity::Error),
    (Code::PartUnidentified, Severity::Warning),
    (Code::PartUnsourced, Severity::Warning),
    (Code::ParameterInvalid, Severity::Warning),
    (Code::SimMeasure, Severity::Error),
    (Code::SimFailed, Severity::Error),
    (Code::SimModelMissing, Severity::Warning),
    (Code::WaiverUnused, Severity::Warning),
    // Buses and harnesses through the hierarchy (plan 18.C).
    (Code::BusMemberDuplicate, Severity::Error),
    (Code::BusWidthMismatch, Severity::Error),
    (Code::BusPortUnmapped, Severity::Warning),
    (Code::BusMemberUnused, Severity::Warning),
    (Code::HarnessTypeMismatch, Severity::Error),
    (Code::HarnessMemberMissing, Severity::Error),
    (Code::HarnessMemberExtra, Severity::Warning),
    (Code::HarnessPortUnmapped, Severity::Warning),
];

pub const KIND: &str = "ryueda.erc";
/// The newest format read: 2 says what `check` runs beyond its own
/// checks ([`CheckOpts`], 12.C). A file is written at 1 unless it says
/// that ([`format_of`]), so a ryueda before 12.C reads every other.
pub const FORMAT: u64 = 2;

/// A code's severity as `erc.json` sets it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Error,
    Warning,
    /// Not checked.
    Off,
}

/// Why a finding is accepted, and who said so.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Waiver {
    pub reason: String,
    pub by: String,
}

/// What `check` runs beyond its own checks, as `erc.json` says (format
/// 2, 12.C).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckOpts {
    /// Every testbench, as `check --sims` does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sims: bool,
}

/// `erc.json` (kind `ryueda.erc`): severities by code and waivers by
/// finding ID, and what `check` runs besides. The pin-type matrix is
/// built in, never data.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub severity: BTreeMap<String, Level>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub waivers: BTreeMap<String, Waiver>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<CheckOpts>,
}

/// The format `c` is written at: 2 when it says what `check` runs, else
/// 1, which every ryueda reads.
pub fn format_of(c: &Config) -> u64 {
    if c.check.is_some() { 2 } else { 1 }
}

/// The ERC code a name in `erc.json` names.
pub fn code_named(name: &str) -> Option<Code> {
    CODES
        .iter()
        .map(|(c, _)| *c)
        .find(|c| json!(c).as_str() == Some(name))
}

impl Config {
    /// Severities name ERC codes; waivers name finding IDs (16 hex
    /// digits, or a testbench's `sim:<bench>[:<measure>]`) with a reason.
    pub fn check(&self) -> Vec<Fault> {
        let mut out = Vec::new();
        for name in self.severity.keys() {
            if code_named(name).is_none() {
                out.push(
                    Fault::error(Code::InvalidDocument, format!("{name} isn't an ERC code"))
                        .with("pointer", format!("/severity/{name}")),
                );
            }
        }
        for (id, w) in &self.waivers {
            let hex = id.len() == 16
                && id
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
            let sim = crate::sim::finding::parse_id(id).is_some();
            if !(hex || sim) || w.reason.trim().is_empty() {
                out.push(
                    Fault::error(
                        Code::InvalidDocument,
                        format!(
                            "waiver {id} needs a finding's ID (16 hex digits, or sim:<testbench>[:<measure>]) and a reason"
                        ),
                    )
                    .with("pointer", format!("/waivers/{id}")),
                );
            }
        }
        out
    }

    /// `findings` as configured: severities set, codes turned off left
    /// out, waivers marked.
    pub fn apply(&self, findings: Vec<Finding>) -> Vec<Finding> {
        findings
            .into_iter()
            .filter_map(|mut f| {
                let name = json!(f.code).as_str().unwrap_or_default().to_owned();
                match self.severity.get(&name) {
                    Some(Level::Off) => return None,
                    Some(Level::Error) => f.severity = Severity::Error,
                    Some(Level::Warning) => f.severity = Severity::Warning,
                    None => {}
                }
                f.waived = self.waivers.get(&f.id).map(|w| json!(w));
                Some(f)
            })
            .collect()
    }
}

/// What the matrix says of two pin types on one net.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Ok,
    Warn,
    Err,
}

/// The matrix's order of pin types (KiCad's): `no_connect` is
/// `nc_connected`'s, not the matrix's.
const ORDER: [PinType; 11] = [
    PinType::Input,
    PinType::Output,
    PinType::Bidirectional,
    PinType::TriState,
    PinType::Passive,
    PinType::Free,
    PinType::Unspecified,
    PinType::PowerIn,
    PinType::PowerOut,
    PinType::OpenCollector,
    PinType::OpenEmitter,
];

/// KiCad's default pin-to-pin matrix, rows and columns in [`ORDER`].
const MATRIX: [[Verdict; 11]; 11] = {
    use Verdict::{Err as E, Ok as O, Warn as W};
    [
        // I  O  Bi 3S Pas Free UnS PwrI PwrO OC OE
        [O, O, O, O, O, O, W, O, O, O, O], // input
        [O, E, O, W, O, O, W, O, E, E, E], // output
        [O, O, O, O, O, O, W, O, W, O, W], // bidirectional
        [O, W, O, O, O, O, W, W, E, W, W], // tri-state
        [O, O, O, O, O, O, W, O, O, O, O], // passive
        [O, O, O, O, O, O, O, O, O, O, O], // free
        [W, W, W, W, W, O, W, W, W, W, W], // unspecified
        [O, O, O, W, O, O, W, O, O, O, O], // power input
        [O, E, W, E, O, O, W, O, E, E, E], // power output
        [O, E, O, W, O, O, W, O, E, O, O], // open collector
        [O, E, W, W, O, O, W, O, E, O, O], // open emitter
    ]
};

fn verdict(a: PinType, b: PinType) -> Verdict {
    let at = |t| ORDER.iter().position(|x| *x == t);
    match (at(a), at(b)) {
        (Some(i), Some(j)) => MATRIX[i][j],
        _ => Verdict::Ok,
    }
}

fn type_name(t: PinType) -> String {
    serde_json::to_value(t)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// One finding.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    pub id: String,
    pub code: Code,
    pub severity: Severity,
    pub design: Id,
    pub refs: Vec<String>,
    pub message: String,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub details: Value,
    /// The waiver's reason and author, when `erc.json` waives it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waived: Option<Value>,
}

/// A finding's stable ID: 16 hex digits of BLAKE3 over its code, design
/// and sorted references.
pub fn finding_id(code: Code, design: &Id, refs: &[String]) -> String {
    let mut h = blake3::Hasher::new();
    h.update(b"ryueda.finding.1\0");
    h.update(json!(code).as_str().unwrap_or_default().as_bytes());
    h.update(b"\0");
    h.update(design.as_str().as_bytes());
    let mut sorted: Vec<&String> = refs.iter().collect();
    sorted.sort();
    for r in sorted {
        h.update(b"\0");
        h.update(r.as_bytes());
    }
    h.finalize().to_hex()[..16].to_owned()
}

/// Findings as they are made, before severities and waivers.
struct Found<'a> {
    design: &'a Id,
    out: Vec<Finding>,
}

impl Found<'_> {
    fn add(
        &mut self,
        code: Code,
        severity: Option<Severity>,
        refs: Vec<String>,
        message: String,
        details: Value,
    ) {
        let default = CODES
            .iter()
            .find(|(c, _)| *c == code)
            .map_or(Severity::Error, |(_, s)| *s);
        self.out.push(Finding {
            id: finding_id(code, self.design, &refs),
            code,
            severity: severity.unwrap_or(default),
            design: self.design.clone(),
            refs,
            message,
            details,
            waived: None,
        });
    }
}

/// Whether a net reaches an edge of the design: a port of its root
/// block, driven or read from off the board.
fn at_edge(n: &FlatNet) -> bool {
    n.ports.iter().any(|p| p.edge)
}

/// ERC over one design's netlist, with default severities, sorted.
pub fn check_netlist(p: &Project, n: &Netlist) -> Vec<Finding> {
    let mut f = Found {
        design: &n.design,
        out: Vec::new(),
    };
    // A bridged jumper's nets are judged as one (ryueda 16.E): the group's
    // first net, holding every member's pins, ports and voltages; its
    // findings name the nets in `tied`.
    let tied = n.tied();
    let groups = Netlist::tie_groups(&tied);
    for (i, net) in n.nets.iter().enumerate() {
        if tied[i] != i {
            continue;
        }
        let Some(group) = groups.get(&i) else {
            net_checks(&mut f, n, net);
            continue;
        };
        let mut one = net.clone();
        for &g in &group[1..] {
            let o = &n.nets[g];
            one.members.extend(o.members.iter().copied());
            one.ports.extend(o.ports.iter().cloned());
            one.voltages.extend(o.voltages.iter().cloned());
            if one.rail.is_none() {
                one.rail = o.rail.clone();
            }
        }
        one.members.sort_by_key(|a| n.pin_ref(a.0, a.1));
        one.members.dedup();
        let mut names: Vec<&str> = group.iter().map(|g| n.nets[*g].name.as_str()).collect();
        names.sort_unstable();
        let from = f.out.len();
        net_checks(&mut f, n, &one);
        for x in &mut f.out[from..] {
            x.details["tied"] = json!(names);
        }
    }
    pin_checks(&mut f, n);
    refdes_checks(&mut f, n);
    library_checks(&mut f, p, n);
    identification_checks(&mut f, p, n);
    pair_checks(&mut f, p, n);
    hierarchy_checks(&mut f, p, n);
    let mut out = f.out;
    out.sort_by(|a, b| {
        let at = |c: Code| CODES.iter().position(|(x, _)| *x == c);
        at(a.code)
            .cmp(&at(b.code))
            .then_with(|| a.refs.cmp(&b.refs))
    });
    out
}

fn net_checks(f: &mut Found, n: &Netlist, net: &FlatNet) {
    let types: Vec<(PinType, String)> = net
        .members
        .iter()
        .filter_map(|&(c, i)| Some((n.occurrences[c].pins[i].ty?, n.pin_ref(c, i))))
        .collect();
    // pin_conflict: each pair of types the matrix refuses, once per net.
    let mut by_type: BTreeMap<usize, Vec<&String>> = BTreeMap::new();
    for (t, r) in &types {
        if let Some(i) = ORDER.iter().position(|x| x == t) {
            by_type.entry(i).or_default().push(r);
        }
    }
    let present: Vec<usize> = by_type.keys().copied().collect();
    for (k, &a) in present.iter().enumerate() {
        for &b in &present[k..] {
            if a == b && by_type[&a].len() < 2 {
                continue;
            }
            let v = verdict(ORDER[a], ORDER[b]);
            if v == Verdict::Ok {
                continue;
            }
            let mut refs = vec![net.id.clone()];
            refs.extend(by_type[&a].iter().map(|r| (*r).clone()));
            if a != b {
                refs.extend(by_type[&b].iter().map(|r| (*r).clone()));
            }
            let (ta, tb) = (type_name(ORDER[a]), type_name(ORDER[b]));
            f.add(
                Code::PinConflict,
                Some(if v == Verdict::Err {
                    Severity::Error
                } else {
                    Severity::Warning
                }),
                refs,
                format!("net {} joins {ta} and {tb} pins", net.name),
                json!({"net": net.name, "types": [ta, tb]}),
            );
        }
    }
    let has = |t: PinType| types.iter().any(|(x, _)| *x == t);
    let powered = has(PinType::PowerOut)
        || net.rail.is_some()
        || net.ports.iter().any(|p| p.direction == Direction::Power);
    if has(PinType::PowerIn) && !powered {
        let mut refs = vec![net.id.clone()];
        refs.extend(
            types
                .iter()
                .filter(|(t, _)| *t == PinType::PowerIn)
                .map(|(_, r)| r.clone()),
        );
        f.add(
            Code::PowerUndriven,
            None,
            refs,
            format!(
                "net {} has power inputs and nothing to drive them: no power output, rail or power port",
                net.name
            ),
            json!({"net": net.name}),
        );
    }
    if net.members.len() == 1 && !at_edge(net) {
        let (c, i) = net.members[0];
        f.add(
            Code::NetSinglePin,
            None,
            vec![net.id.clone(), n.pin_ref(c, i)],
            format!("net {} has one pin", net.name),
            json!({"net": net.name}),
        );
    }
    if !types.is_empty()
        && types.len() == net.members.len()
        && types.iter().all(|(t, _)| *t == PinType::Input)
        && !at_edge(net)
    {
        let mut refs = vec![net.id.clone()];
        refs.extend(types.iter().map(|(_, r)| r.clone()));
        f.add(
            Code::InputUndriven,
            None,
            refs,
            format!("net {} has only input pins: nothing drives it", net.name),
            json!({"net": net.name}),
        );
    }
    // intent_conflict: what the net or rail and the ports it passes
    // through declare, exactly.
    let values: BTreeSet<(i128, i32)> = net
        .voltages
        .iter()
        .filter_map(|(v, _)| exact_value(v, Dim::VOLTAGE))
        .collect();
    if values.len() > 1 {
        let voltages: Vec<Value> = net
            .voltages
            .iter()
            .map(|(v, at)| json!({"voltage": v, "at": at}))
            .collect();
        f.add(
            Code::IntentConflict,
            None,
            vec![net.id.clone()],
            format!("net {} joins different voltages", net.name),
            json!({"net": net.name, "voltages": voltages}),
        );
    }
}

fn pin_checks(f: &mut Found, n: &Netlist) {
    for (c, o) in n.occurrences.iter().enumerate() {
        for (i, pin) in o.pins.iter().enumerate() {
            let r = n.pin_ref(c, i);
            if !pin.in_symbol {
                if o.library.is_none() && (pin.net.is_some() || pin.nc) {
                    f.add(
                        Code::PinNotFound,
                        None,
                        vec![r],
                        format!(
                            "{} names pin {}, which its symbol doesn't have",
                            o.reference, pin.number
                        ),
                        json!({"pin": pin.number}),
                    );
                }
                continue;
            }
            let no_connect = pin.ty == Some(PinType::NoConnect);
            match pin.net {
                None if !pin.nc && !no_connect => f.add(
                    Code::PinUnconnected,
                    None,
                    vec![r],
                    format!(
                        "pin {} of {} is on no net and not marked not connected",
                        pin.number,
                        o.refdes.as_deref().unwrap_or(&o.reference)
                    ),
                    json!({"pin": pin.number}),
                ),
                Some(net) if no_connect => f.add(
                    Code::NcConnected,
                    None,
                    vec![r, n.nets[net].id.clone()],
                    format!(
                        "pin {} of {} connects to nothing by design, but is on net {}",
                        pin.number,
                        o.refdes.as_deref().unwrap_or(&o.reference),
                        n.nets[net].name
                    ),
                    json!({"pin": pin.number, "net": n.nets[net].name}),
                ),
                _ => {}
            }
        }
    }
}

fn refdes_checks(f: &mut Found, n: &Netlist) {
    let mut by: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for o in &n.occurrences {
        match &o.refdes {
            Some(r) => by.entry(r).or_default().push(&o.reference),
            None => f.add(
                Code::RefdesMissing,
                None,
                vec![o.reference.clone()],
                match &o.refdes_error {
                    Some(e) => {
                        format!("{} has no reference designator: {}", o.reference, e.message)
                    }
                    None => format!("{} has no reference designator", o.reference),
                },
                match &o.refdes_error {
                    Some(e) => json!({"error": e}),
                    None => Value::Null,
                },
            ),
        }
        if o.footprint.is_none() || o.footprint_unlisted {
            f.add(
                Code::FootprintMissing,
                None,
                vec![o.reference.clone()],
                match o.footprint_unlisted {
                    true => format!("{} names a footprint {} doesn't list", o.reference, o.of),
                    false => format!(
                        "{}'s library component {} has no footprint",
                        o.reference, o.of
                    ),
                },
                json!({"libcomp": o.of}),
            );
        }
    }
    for (r, list) in by {
        if list.len() > 1 {
            f.add(
                Code::RefdesDuplicate,
                None,
                list.iter().map(|s| (*s).to_owned()).collect(),
                format!("{} occurrences are all {r}", list.len()),
                json!({"refdes": r}),
            );
        }
    }
}

/// The error faults of what a placed library component reads: its own
/// (but its pin maps', which are `pin_without_pad`), its symbol's and
/// its footprints'.
fn library_errors(p: &Project, of: &str) -> (Vec<Fault>, Vec<Fault>) {
    let mut pads = Vec::new();
    let mut other = Vec::new();
    let Some(r) = of_ref(of) else {
        return (pads, other);
    };
    // A pinned component's own library, as its label has it.
    let Ok(lib) = p.home(&r) else {
        return (pads, other);
    };
    let Some(l) = lib.components.get(&r.id) else {
        return (pads, other);
    };
    for x in l.faults.iter().filter(|x| x.is_error()) {
        match x.error.code {
            Code::PinWithoutPad => pads.push(x.clone()),
            _ => other.push(x.clone()),
        }
    }
    if let Ok(c) = &l.item {
        let symbol_faults = c
            .symbol
            .library
            .is_none()
            .then(|| lib.symbols.get(&c.symbol.id))
            .flatten()
            .map(|s| s.faults.clone())
            .unwrap_or_default();
        other.extend(symbol_faults.into_iter().filter(Fault::is_error));
        for u in &c.footprints {
            let fp_lib = match &u.footprint.library {
                None => Some(lib),
                Some(a) => p.library(a.as_str()).ok(),
            };
            if let Some(fl) = fp_lib.and_then(|l| l.footprints.get(&u.footprint.id)) {
                other.extend(fl.faults.iter().filter(|x| x.is_error()).cloned());
            }
        }
    }
    (pads, other)
}

fn library_checks(f: &mut Found, p: &Project, n: &Netlist) {
    let mut by: BTreeMap<&str, Vec<&crate::netlist::Occurrence>> = BTreeMap::new();
    for o in &n.occurrences {
        by.entry(&o.of).or_default().push(o);
    }
    for (of, list) in by {
        let mut refs = vec![of.to_owned()];
        refs.extend(list.iter().map(|o| o.reference.clone()));
        let (pads, mut other) = library_errors(p, of);
        if let Some(e) = &list[0].library {
            other.insert(
                0,
                Fault {
                    severity: Severity::Error,
                    error: e.clone(),
                },
            );
        }
        if !pads.is_empty() {
            f.add(
                Code::PinWithoutPad,
                None,
                refs.clone(),
                format!("{of} maps a pin to no pad: {}", pads[0].error.message),
                json!({"faults": fault::list(&pads)}),
            );
        }
        if !other.is_empty() {
            f.add(
                Code::LibraryFault,
                None,
                refs,
                format!(
                    "{of} fails its library's checks: {}",
                    other[0].error.message
                ),
                json!({"faults": fault::list(&other)}),
            );
        }
    }
}

/// The library component an occurrence's `of` (`lib/<alias>/libcomp/<id>`)
/// names, as loaded.
pub fn placed_libcomp<'a>(
    p: &'a Project,
    of: &str,
) -> Option<&'a crate::library::Loaded<crate::libcomp::LibComp>> {
    let r = of_ref(of)?;
    p.home(&r).ok()?.components.get(&r.id)
}

/// The placement reference an occurrence's `of`
/// (`lib/<alias>/libcomp/<id>`) is.
pub fn of_ref(of: &str) -> Option<crate::libcomp::LibRef> {
    let (alias, id) = of.strip_prefix("lib/")?.split_once("/libcomp/")?;
    let library = if alias == SELF {
        None
    } else {
        Some(Id::parse(alias, "alias").ok()?)
    };
    Some(crate::libcomp::LibRef {
        library,
        id: Id::parse(id, "libcomp").ok()?,
    })
}

/// part_unidentified, part_unsourced and parameter_invalid, from files
/// alone (design 347): once per placed library component, naming it and
/// the occurrences it covers. Parts marked `dnp` are neither identified
/// nor sourced; connectors and other parts are asked for a part number
/// only when `erc.json` sets part_unidentified's severity.
/// A netlist's occurrences by library component.
fn by_libcomp(n: &Netlist) -> BTreeMap<&str, Vec<&crate::netlist::Occurrence>> {
    let mut by: BTreeMap<&str, Vec<&crate::netlist::Occurrence>> = BTreeMap::new();
    for o in &n.occurrences {
        by.entry(&o.of).or_default().push(o);
    }
    by
}

/// The occurrences a netlist places of each library component that
/// loads, `dnp` ones left out (none at all: the component left out).
pub(crate) fn placed_by_libcomp<'a>(
    p: &'a Project,
    n: &'a Netlist,
) -> Vec<(
    &'a str,
    &'a crate::libcomp::LibComp,
    Vec<&'a crate::netlist::Occurrence>,
)> {
    by_libcomp(n)
        .into_iter()
        .filter_map(|(of, list)| {
            let c = placed_libcomp(p, of)?.item.as_ref().ok()?;
            // Footprint-only parts are never bought (ryueda 18.E).
            if c.footprint_only {
                return None;
            }
            let placed: Vec<_> = list
                .into_iter()
                .filter(|o| !crate::conn::dnp_of(p, o, Some(c)))
                .collect();
            (!placed.is_empty()).then_some((of, c, placed))
        })
        .collect()
}

fn identification_checks(f: &mut Found, p: &Project, n: &Netlist) {
    let every_category = config(p).severity.contains_key("part_unidentified");
    for (of, list) in by_libcomp(n) {
        let Some(l) = placed_libcomp(p, of) else {
            continue;
        };
        let Ok(c) = &l.item else { continue };
        let invalid: Vec<Fault> = l
            .faults
            .iter()
            .filter(|x| x.error.code == Code::ParameterInvalid)
            .cloned()
            .collect();
        if !invalid.is_empty() {
            let mut refs = vec![of.to_owned()];
            refs.extend(list.iter().map(|o| o.reference.clone()));
            f.add(
                Code::ParameterInvalid,
                None,
                refs,
                format!(
                    "{of} has parameters that don't read: {}",
                    invalid[0].error.message
                ),
                json!({"faults": fault::list(&invalid)}),
            );
        }
        let placed: Vec<&crate::netlist::Occurrence> = list
            .iter()
            .copied()
            .filter(|o| !crate::conn::dnp_of(p, o, Some(c)))
            .collect();
        if placed.is_empty() || c.footprint_only {
            continue;
        }
        let mut refs = vec![of.to_owned()];
        refs.extend(placed.iter().map(|o| o.reference.clone()));
        let named = placed
            .iter()
            .map(|o| o.refdes.clone().unwrap_or_else(|| o.reference.clone()))
            .collect::<Vec<_>>()
            .join(", ");
        let (category, _) = c.category();
        if c.mpn.trim().is_empty() {
            if every_category || !category.often_generic() {
                f.add(
                    Code::PartUnidentified,
                    None,
                    refs,
                    format!("{of} has no maker part number; {named} place it"),
                    json!({"libcomp": of, "category": category}),
                );
            }
            continue;
        }
        let unsourced: Vec<&str> = std::iter::once((&c.mpn, &c.offers))
            .chain(c.alternates.iter().map(|a| (&a.mpn, &a.offers)))
            .filter(|(_, offers)| offers.is_empty())
            .map(|(m, _)| m.as_str())
            .collect();
        if !unsourced.is_empty() {
            f.add(
                Code::PartUnsourced,
                None,
                refs,
                format!(
                    "{of}: no supplier offers {}; {named} place it",
                    unsourced.join(", ")
                ),
                json!({"libcomp": of, "mpns": unsourced}),
            );
        }
    }
}

/// Buses' and harnesses' findings through the hierarchy (plan 18.C):
/// every instance below the root, its bus and harness ports' mappings,
/// and every block used, its buses' members.
fn hierarchy_checks(f: &mut Found, p: &Project, n: &Netlist) {
    use crate::conn::{Block, PortKind};
    let block = |id: &Id| -> Option<&Block> {
        p.conn
            .blocks
            .get(id)
            .and_then(|b| b.block.item.as_ref().ok())
    };
    // Each block the design uses, once: an instance's mapping is its
    // block's, the same at every occurrence.
    let mut used: BTreeSet<Id> = BTreeSet::new();
    let mut unmapped: BTreeMap<(Id, Id), Vec<String>> = BTreeMap::new();
    let mut stack: Vec<Id> = vec![n.root.clone()];
    while let Some(bid) = stack.pop() {
        if !used.insert(bid.clone()) {
            continue;
        }
        let (Some(files), Some(parent)) = (p.conn.blocks.get(&bid), block(&bid)) else {
            continue;
        };
        for (iid, i) in &files.instances {
            let Ok(i) = &i.item else { continue };
            stack.push(i.of.clone());
            let Some(child) = block(&i.of) else { continue };
            for (pid, port) in &child.ports {
                if port.kind == PortKind::Net {
                    continue;
                }
                let inst = format!("{bid}/{iid}");
                match i.ports.get(pid) {
                    None | Some(Node::Nc) => {
                        unmapped
                            .entry((i.of.clone(), pid.clone()))
                            .or_default()
                            .push(inst);
                    }
                    Some(Node::Bus(pb)) if port.kind == PortKind::Bus => {
                        let pw = port
                            .bus
                            .as_ref()
                            .and_then(|b| child.buses.get(b))
                            .map_or(0, |x| x.nets.len());
                        let Some(theirs) = parent.buses.get(pb) else {
                            continue;
                        };
                        let bw = theirs.nets.len();
                        if pw != bw {
                            f.add(
                                Code::BusWidthMismatch,
                                None,
                                vec![inst.clone()],
                                format!(
                                    "instance {inst}: bus port {} has {pw} members, bus {} has {bw}: members match by position, so the widths must agree",
                                    port.name, theirs.name
                                ),
                                json!({"instance": inst, "port": port.name, "port_width": pw,
                                       "bus": theirs.name, "bus_width": bw}),
                            );
                        }
                    }
                    Some(Node::Harness(ph)) if port.kind == PortKind::Harness => {
                        harness_mapping(f, p, (&i.of, child, port), (&bid, parent, ph), &inst);
                    }
                    Some(_) => {}
                }
            }
        }
    }
    for ((bid, pid), instances) in unmapped {
        let Some(port) = block(&bid).and_then(|b| b.ports.get(&pid)) else {
            continue;
        };
        let (code, what) = match port.kind {
            PortKind::Harness => (Code::HarnessPortUnmapped, "harness"),
            _ => (Code::BusPortUnmapped, "bus"),
        };
        f.add(
            code,
            None,
            vec![format!("{bid}/port:{pid}")],
            format!(
                "block {bid}: {what} port {} is mapped by no parent ({}): map it with instance edit --port {}={what}:<{what}>",
                port.name,
                instances.join(", "),
                port.name
            ),
            json!({"block": bid, "port": port.name, "instances": instances}),
        );
    }
    harness_bindings(f, p, &used);
    for bid in &used {
        let (Some(files), Some(b)) = (p.conn.blocks.get(bid), block(bid)) else {
            continue;
        };
        let on_pin = |id: &Id| {
            files.components.values().any(|c| {
                c.item.as_ref().is_ok_and(|c| {
                    c.pins
                        .values()
                        .any(|x| matches!(x, Node::Net(m) if m == id))
                })
            }) || files.instances.values().any(|i| {
                i.item.as_ref().is_ok_and(|i| {
                    i.ports
                        .values()
                        .any(|x| matches!(x, Node::Net(m) if m == id))
                })
            })
        };
        for (bus_id, bus) in &b.buses {
            let ported = b.ports.values().any(|x| x.bus.as_ref() == Some(bus_id))
                || files.instances.values().any(|i| {
                    i.item
                        .as_ref()
                        .is_ok_and(|i| i.ports.values().any(|x| x == &Node::Bus(bus_id.clone())))
                });
            for m in bus.net_ids() {
                if ported || on_pin(m) {
                    continue;
                }
                let name = files
                    .nets
                    .get(m)
                    .and_then(|x| x.item.as_ref().ok())
                    .map_or_else(|| m.to_string(), |x| x.name.clone());
                f.add(
                    Code::BusMemberUnused,
                    None,
                    vec![format!("{bid}/{m}")],
                    format!(
                        "block {bid}: {name}, a member of bus {}, has no pin and no port",
                        bus.name
                    ),
                    json!({"block": bid, "bus": bus.name, "net": name}),
                );
            }
        }
    }
}

/// A harness port's mapping judged (plan 18.C): the parent's harness of
/// the port's own type, compared as resolved keys (a library's type is
/// never the project's of the same name).
fn harness_mapping(
    f: &mut Found,
    p: &Project,
    child: (&Id, &crate::conn::Block, &crate::conn::Port),
    parent: (&Id, &crate::conn::Block, &Id),
    inst: &str,
) {
    let (cid, cb, port) = child;
    let (pid, pb, ph) = parent;
    let (Some(mine), Some(theirs)) = (
        port.harness.as_ref().and_then(|h| cb.harnesses.get(h)),
        pb.harnesses.get(ph),
    ) else {
        return;
    };
    let a = crate::harness::type_key(p, cid, &mine.ty);
    let b = crate::harness::type_key(p, pid, &theirs.ty);
    if a != b {
        f.add(
            Code::HarnessTypeMismatch,
            None,
            vec![inst.to_owned()],
            format!(
                "instance {inst}: harness port {} is a {}, harness {} a {}: a harness port maps a harness of its own type",
                port.name, mine.ty, theirs.name, theirs.ty
            ),
            json!({"instance": inst, "port": port.name, "port_type": mine.ty,
                   "harness": theirs.name, "harness_type": theirs.ty}),
        );
    }
}

/// Each used block's harnesses against their types (plan 18.C): a leaf
/// bound to no net of the block, and a binding of no leaf (the type lost
/// a member since).
fn harness_bindings(f: &mut Found, p: &Project, used: &BTreeSet<Id>) {
    let types = crate::harness::types_of(p);
    for bid in used {
        let Some(files) = p.conn.blocks.get(bid) else {
            continue;
        };
        let Ok(b) = &files.block.item else { continue };
        for (hid, h) in &b.harnesses {
            let key = crate::harness::type_key(p, bid, &h.ty);
            // A type that doesn't read is the library's fault, `check`'s.
            let Ok(leaves) = crate::harness::leaves(&types, &key) else {
                continue;
            };
            for leaf in &leaves {
                let bound = h.bind.get(leaf).is_some_and(|n| files.nets.contains_key(n));
                if bound {
                    continue;
                }
                f.add(
                    Code::HarnessMemberMissing,
                    None,
                    vec![format!("{bid}/harness:{hid}")],
                    format!(
                        "block {bid}: harness {}'s {leaf} is no net of the block: bind it with block edit",
                        h.name
                    ),
                    json!({"block": bid, "harness": h.name, "member": leaf}),
                );
            }
            for m in h.bind.keys().filter(|m| !leaves.contains(m)) {
                f.add(
                    Code::HarnessMemberExtra,
                    None,
                    vec![format!("{bid}/harness:{hid}")],
                    format!(
                        "block {bid}: harness {} binds {m}, which {} has no longer",
                        h.name, h.ty
                    ),
                    json!({"block": bid, "harness": h.name, "binding": m}),
                );
            }
        }
    }
}

fn pair_checks(f: &mut Found, p: &Project, n: &Netlist) {
    let ids: BTreeMap<&str, &FlatNet> = n.nets.iter().map(|x| (x.id.as_str(), x)).collect();
    for net in &n.nets {
        let Some((block, nid)) = &net.net else {
            continue;
        };
        let Some(files) = p.conn.blocks.get(block) else {
            continue;
        };
        let pair_of = |id: &Id| {
            files
                .nets
                .get(id)
                .and_then(|l| l.item.as_ref().ok())
                .and_then(|x| x.pair.clone())
        };
        let Some(pair) = pair_of(nid) else { continue };
        let base = &net.id[..net.id.len() - nid.as_str().len()];
        let other = format!("{base}{}", pair.with);
        let back = pair_of(&pair.with);
        let matched = back
            .as_ref()
            .is_some_and(|b| &b.with == nid && b.polarity != pair.polarity);
        // A matched pair's halves carry one impedance target (design
        // 1036), judged once, from the half whose ID sorts first.
        if matched
            && net.id < other
            && let Some(o) = ids.get(other.as_str())
        {
            let z = |x: &FlatNet| {
                x.impedance
                    .as_deref()
                    .and_then(|v| exact_value(v, Dim::RESISTANCE))
            };
            if (net.impedance.is_some() || o.impedance.is_some()) && z(net) != z(o) {
                f.add(
                    Code::IntentConflict,
                    None,
                    vec![net.id.clone(), other.clone()],
                    format!(
                        "pair {} and {} carry different impedance: {} and {}",
                        net.name,
                        o.name,
                        net.impedance.as_deref().unwrap_or("none"),
                        o.impedance.as_deref().unwrap_or("none")
                    ),
                    json!({"net": net.name, "with": o.name, "impedance": [net.impedance, o.impedance]}),
                );
            }
        }
        // A pair that matches, or one already reported from its other half.
        if matched || (back.as_ref().is_some_and(|b| &b.with == nid) && other < net.id) {
            continue;
        }
        let other_name = ids
            .get(other.as_str())
            .map_or(other.clone(), |x| x.name.clone());
        f.add(
            Code::PairUnmatched,
            None,
            vec![net.id.clone(), other.clone()],
            match back {
                Some(b) if &b.with == nid => format!(
                    "nets {} and {other_name} are a pair of one polarity",
                    net.name
                ),
                _ => format!(
                    "net {} pairs with {other_name}, which doesn't pair with it",
                    net.name
                ),
            },
            json!({"net": net.name, "with": other_name}),
        );
    }
}

/// ERC over design `design`, as `erc.json` configures it: its findings,
/// or why its netlist is refused.
pub fn check_design(p: &Project, design: &Id) -> Result<Vec<Finding>> {
    let found = check_netlist(p, &flatten(p, design)?);
    Ok(config(p).apply(found))
}

/// `erc.json` as read; none when it doesn't read (a fault of the project).
pub fn config(p: &Project) -> Config {
    p.erc.item.clone().unwrap_or_default()
}

/// Waivers whose findings no design has, as findings of their own: judged
/// only when every design's netlist reads. A testbench finding's waiver
/// is used while its testbench and measure are in the files
/// (`sim::finding::stands`): ERC runs no testbench.
fn unused(p: &Project, seen: &BTreeSet<String>) -> Vec<Value> {
    let c = config(p);
    let level = c.severity.get("waiver_unused").copied();
    if level == Some(Level::Off) {
        return Vec::new();
    }
    c.waivers
        .iter()
        .filter(|(id, _)| !seen.contains(*id) && !crate::sim::finding::stands(p, id))
        .map(|(id, w)| {
            json!({
                "id": id,
                "code": Code::WaiverUnused,
                "severity": if level == Some(Level::Error) { Severity::Error } else { Severity::Warning },
                "refs": [format!("waiver/{id}")],
                "message": format!("waiver {id} ({}) waives a finding no design has", w.reason),
            })
        })
        .collect()
}

/// What to do about a `part_unidentified` (#2786): give library component
/// `of` its part number, or leave its parts off the board.
fn unidentified_fix(of: &str) -> String {
    let edit = match of.strip_prefix("lib/self/libcomp/") {
        Some(id) => format!("`ryueda libcomp edit {id} --mpn … --manufacturer …`"),
        None => "`libcomp edit … --mpn … --manufacturer …` in its library's project".to_owned(),
    };
    format!("{edit}, or for a part not to be fitted `ryueda tag … --add dnp`")
}

/// The answer for findings: the list and how many errors and warnings.
/// A `part_unidentified` says its fix here and not in the finding itself,
/// which a release's recorded `erc` result hashes (#2786): there, every
/// older release would read as changed.
pub fn report(design: &Id, findings: &[Finding]) -> Value {
    let listed: Vec<Value> = findings
        .iter()
        .map(|x| {
            let mut v = json!(x);
            if x.code == Code::PartUnidentified
                && let Some(of) = x.details["libcomp"].as_str()
            {
                v["details"]["fix"] = json!(unidentified_fix(of));
            }
            v
        })
        .collect();
    let count = |s: Severity| {
        findings
            .iter()
            .filter(|x| x.severity == s && x.waived.is_none())
            .count()
    };
    json!({
        "design": design,
        "findings": listed,
        "errors": count(Severity::Error),
        "warnings": count(Severity::Warning),
        "waived": findings.iter().filter(|x| x.waived.is_some()).count(),
    })
}

/// `check`'s ERC report without each `pin_unconnected` a board gives too,
/// by the pin's reference among the board finding's: the board's is
/// kept, since it locates the pad (ryueda 16.F, Q2382). The counts drop
/// with the findings.
pub fn without_board_pins(erc: &mut Value, boards: &[Value]) {
    let on_board: BTreeSet<&str> = boards
        .iter()
        .flat_map(|b| b["findings"].as_array().into_iter().flatten())
        .filter(|f| f["code"] == "pin_unconnected")
        .flat_map(|f| f["refs"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .collect();
    if on_board.is_empty() {
        return;
    }
    let (mut errors, mut warnings) = (0u64, 0u64);
    for d in erc["designs"].as_array_mut().into_iter().flatten() {
        let (mut e, mut w, mut waived) = (0u64, 0u64, 0u64);
        if let Some(list) = d["findings"].as_array_mut() {
            list.retain(|f| {
                let gone = f["code"] == "pin_unconnected"
                    && f["refs"][0].as_str().is_some_and(|r| on_board.contains(r));
                if gone {
                    match (f["waived"].is_null(), f["severity"].as_str()) {
                        (false, _) => waived += 1,
                        (true, Some("error")) => e += 1,
                        (true, _) => w += 1,
                    }
                }
                !gone
            });
        }
        for (key, n) in [("errors", e), ("warnings", w), ("waived", waived)] {
            if n > 0 {
                d[key] = json!(d[key].as_u64().unwrap_or(0).saturating_sub(n));
            }
        }
        errors += e;
        warnings += w;
    }
    for (key, n) in [("errors", errors), ("warnings", warnings)] {
        if n > 0 {
            erc[key] = json!(erc[key].as_u64().unwrap_or(0).saturating_sub(n));
        }
    }
}

/// `erc`: every design's findings (or the one named), each design whose
/// netlist is refused with its error.
pub fn erc(p: &Project, design: Option<&str>) -> Result<Value> {
    let designs: Vec<Id> = match design {
        Some(d) => vec![crate::netlist::one_design(p, Some(d))?],
        None => p.conn.designs.keys().cloned().collect(),
    };
    let mut list = Vec::new();
    let (mut errors, mut warnings) = (0, 0);
    let mut seen = BTreeSet::new();
    let mut all_read = design.is_none();
    for d in &designs {
        match check_design(p, d) {
            Ok(found) => {
                seen.extend(found.iter().map(|f| f.id.clone()));
                let r = report(d, &found);
                errors += r["errors"].as_u64().unwrap_or(0);
                warnings += r["warnings"].as_u64().unwrap_or(0);
                list.push(r);
            }
            Err(e) => {
                all_read = false;
                errors += 1;
                list.push(json!({"design": d, "error": e}));
            }
        }
    }
    let project = if all_read {
        unused(p, &seen)
    } else {
        Vec::new()
    };
    for f in &project {
        match f["severity"].as_str() {
            Some("error") => errors += 1,
            _ => warnings += 1,
        }
    }
    Ok(json!({"designs": list, "findings": project, "errors": errors, "warnings": warnings}))
}

/// Every finding ID of every design now, or why a design can't say.
fn finding_ids(p: &Project) -> Result<BTreeMap<String, Finding>> {
    let mut out = BTreeMap::new();
    for d in p.conn.designs.keys() {
        let found = check_netlist(p, &flatten(p, d)?);
        out.extend(found.into_iter().map(|f| (f.id.clone(), f)));
    }
    Ok(out)
}

/// Every design's findings now, waived or not; a design that can't
/// flatten has none (ryueda 15.B's rekeys, which move waivers with them).
pub(crate) fn findings_now(p: &Project) -> Vec<Finding> {
    p.conn
        .designs
        .keys()
        .filter_map(|d| flatten(p, d).ok())
        .flat_map(|n| check_netlist(p, &n))
        .collect()
}

/// Writes `c` as `erc.json`, or deletes it when it holds nothing.
fn save(session: &mut crate::session::Session, c: &Config) -> Result<()> {
    let mut w = crate::write::Writes::default();
    if c == &Config::default() {
        w.delete(crate::project::ERC.to_owned());
    } else {
        w.0.push((
            crate::project::ERC.to_owned(),
            Some(crate::doc::to_string(c, KIND, format_of(c))),
        ));
    }
    crate::write::commit(session, "erc.json", w)
}

/// `erc.waive`: accepts a finding a design has now, or a testbench's
/// (`sim:<bench>:<measure>`, `sim:<bench>`) whose testbench and measure
/// are in the files, with no run; with a reason, or with `remove`
/// withdraws a waiver.
pub fn waive(
    session: &mut crate::session::Session,
    finding: &str,
    reason: Option<&str>,
    remove: bool,
    by: &str,
    expected: Option<&str>,
) -> Result<Value> {
    use crate::error::Error;
    let p = session.project();
    crate::server::check_revision("the project", &p.revision, expected)?;
    p.erc.item.as_ref().map_err(|e| e.clone())?;
    let mut c = config(p);
    if remove {
        if c.waivers.remove(finding).is_none() {
            return Err(
                Error::new(Code::NotFound, format!("nothing waives finding {finding}"))
                    .with("finding", finding),
            );
        }
    } else {
        let reason = reason.filter(|r| !r.trim().is_empty()).ok_or_else(|| {
            Error::new(Code::InvalidParam, "a waiver says why").with("param", "reason")
        })?;
        if crate::sim::finding::parse_id(finding).is_some() {
            if !crate::sim::finding::stands(p, finding) {
                return Err(Error::new(
                    Code::NotFound,
                    format!(
                        "no testbench has finding {finding}: `ryueda sim list` lists the testbenches, `sim show` their measures"
                    ),
                )
                .with("finding", finding));
            }
        } else if !finding_ids(p)?.contains_key(finding) {
            return Err(Error::new(
                Code::NotFound,
                format!("no design has finding {finding} now"),
            )
            .with("finding", finding));
        }
        c.waivers.insert(
            finding.to_owned(),
            Waiver {
                reason: reason.to_owned(),
                by: by.to_owned(),
            },
        );
    }
    save(session, &c)?;
    Ok(json!({"erc": config(session.project()), "revision": session.project().revision}))
}

/// `erc.configure`: each code's severity, `error`, `warning` or `off`, or
/// `null` for its default; with `check_sims`, whether `check` runs every
/// testbench (12.C).
pub fn configure(
    session: &mut crate::session::Session,
    severity: &serde_json::Map<String, Value>,
    check_sims: Option<bool>,
    expected: Option<&str>,
) -> Result<Value> {
    use crate::error::Error;
    if severity.is_empty() && check_sims.is_none() {
        return Err(Error::new(
            Code::Usage,
            "erc configure sets severities (--severity) or what check runs (--check-sims)",
        ));
    }
    let p = session.project();
    crate::server::check_revision("the project", &p.revision, expected)?;
    p.erc.item.as_ref().map_err(|e| e.clone())?;
    let mut c = config(p);
    if let Some(sims) = check_sims {
        c.check = sims.then_some(CheckOpts { sims });
    }
    for (name, v) in severity {
        if code_named(name).is_none() {
            return Err(
                Error::new(Code::InvalidParam, format!("{name} isn't an ERC code"))
                    .with("param", format!("severity/{name}"))
                    .with("codes", CODES.iter().map(|(c, _)| *c).collect::<Vec<_>>()),
            );
        }
        match v {
            Value::Null => {
                c.severity.remove(name);
            }
            v => {
                let level: Level = serde_json::from_value(v.clone()).map_err(|_| {
                    Error::new(
                        Code::InvalidParam,
                        format!("{name}'s severity is error, warning or off, not {v}"),
                    )
                    .with("param", format!("severity/{name}"))
                })?;
                c.severity.insert(name.clone(), level);
            }
        }
    }
    save(session, &c)?;
    Ok(json!({"erc": config(session.project()), "revision": session.project().revision}))
}

/// The schematic's warnings, block by block (laid out blocks only):
/// a layout file stale or invalid, and the lint.
pub fn schematic_warnings(p: &Project) -> Vec<Fault> {
    let mut out = Vec::new();
    for b in p.conn.blocks.values() {
        if b.layout.is_none() {
            continue;
        }
        let path = crate::schem::layout_path(&b.id);
        let laid = match crate::schem::lay(p, b, None, &[], ryusch::input::Relayout::None) {
            Ok(l) => l,
            Err(e) => {
                out.push(Fault::warning(e.code, e.message.clone()).with("path", &path));
                continue;
            }
        };
        if let Some(e) = &laid.invalid {
            out.push(Fault::warning(Code::LayoutInvalid, e.message.clone()).with("path", &path));
        }
        if laid.stale {
            out.push(
                Fault::warning(
                    Code::LayoutStale,
                    format!("block {}'s layout file isn't what its connectivity lays out to; `ryueda layout` writes it", b.id),
                )
                .with("path", &path),
            );
        }
        // Neither, yet the file breaks a hard rule (a pin drawn joined to
        // nothing, laid out over itself unchanged; #1093).
        if laid.invalid.is_none()
            && !laid.stale
            && let Some(Ok(l)) = &b.layout
            && let Some(v) = ryusch::rules::check(&laid.built.input, l).first()
        {
            out.push(
                Fault::warning(
                    Code::LayoutInvalid,
                    format!(
                        "block {}'s layout breaks a hard rule ({}): `ryueda layout --relayout {}/{}` lays it out again",
                        b.id, v.rule, b.id, v.sheet
                    ),
                )
                .with("path", &path),
            );
        }
        let prefs = crate::lint::prefs(p);
        // Every fix tried by a dry run before it is offered.
        let (findings, checked, withheld) = crate::schem::checked_findings(&laid, &prefs);
        let names = crate::vocab::Names {
            p,
            b,
            built: &laid.built,
        };
        for ((f, ok), held) in findings.into_iter().zip(checked).zip(withheld) {
            let code: Code = serde_json::from_value(json!(f.code)).expect("lint codes are codes");
            let fixes = names.fixes(&f.fixes);
            let held: Vec<serde_json::Value> = held
                .iter()
                .map(|(batch, why)| {
                    let text = names.fixes(std::slice::from_ref(batch));
                    json!({"fix": text.first().cloned().unwrap_or_default(), "why": why})
                })
                .collect();
            // A rule `lint.json` makes an error fails the check.
            let fault = match f.severity {
                ryusch::lint::Severity::Error => Fault::error(code, f.message),
                _ => Fault::warning(code, f.message),
            };
            let mut fault = fault
                .with("path", &path)
                .with("sheet", &f.sheet)
                .with("refs", &f.refs);
            if !fixes.is_empty() {
                fault = fault.with("fixes", fixes);
            }
            if !ok {
                fault = fault.with("fixes_checked", false);
            }
            if !held.is_empty() {
                fault = fault.with("withheld", held);
            }
            out.push(fault);
        }
        // The rules' findings (ryueda 18.D), never a person's.
        out.extend(crate::rulelang::check_faults(p, b, &laid, &path));
    }
    out.extend(crate::rulelang::project_faults(p));
    out
}

/// `check`: the project loaded from nothing, every fault of every file
/// it holds or names, and every design's ERC. Fails with `check_failed`
/// (the report in its details) on any error a waiver doesn't accept.
///
/// With the working files, doctor's issues too (those the loader doesn't
/// already report: `unknown_file` is one of its faults), and `release`,
/// the release findings (`crate::pdm::release::findings`).
#[allow(clippy::too_many_arguments)]
pub fn check(
    root: &std::path::Path,
    cats: &crate::parts::Catalogues,
    release: &[Value],
    deps: &[Value],
    bom: &[Value],
    documents: &[Fault],
    sims: Option<&[Value]>,
    reads: &crate::dreview::record::Reads,
) -> Result<Value> {
    let p = Project::load(root)?;
    let doctor: Vec<Fault> = crate::doctor::diagnose(root, &p)
        .iter()
        .filter(|i| {
            !matches!(
                i.code,
                Code::UnknownFile
                    | Code::MergeConflict
                    | Code::DependencyUnlocked
                    | Code::LockUnused
            )
        })
        .map(crate::doctor::Issue::fault)
        .collect();
    check_project(
        &p,
        cats,
        &doctor,
        release,
        deps,
        bom,
        Some(documents),
        sims,
        reads,
    )
}

/// `check` of a loaded project, with doctor's issues `doctor`: the working
/// files' (from [`check`]) or a revision's (none: no folder to doctor),
/// and the release findings `release` (each with its `severity`), in a
/// `release` section only when there are any: a project without PDM
/// reports as it always has. `deps`, the library labels' findings
/// (`crate::libdeps::findings`), are a `deps` section likewise, and
/// `bom`, the BOM's findings (`crate::pdm::bom::findings`), a `bom` one.
/// `sims`, every testbench's run when they were run
/// (`crate::sim::run::all`, 12.C), is a `sims` section, each run's
/// unwaived errors and warnings counted, and a testbench that didn't
/// run an error; `None` leaves the report as it was before testbenches.
/// `documents`, the board documents' build and lint findings
/// (`board::document::lint::faults`, 20.E), are a `documents` section
/// when some board has a document; `None`, when they weren't linted (a
/// revision's check), leaves the section out. `reads`, what reviews'
/// adopted findings read now (`dreview::record::reads`, 22.F), leaves
/// out those cleared; empty, every open finding counts as before.
#[allow(clippy::too_many_arguments)]
pub fn check_project(
    p: &Project,
    cats: &crate::parts::Catalogues,
    doctor: &[Fault],
    release: &[Value],
    deps: &[Value],
    bom: &[Value],
    documents: Option<&[Fault]>,
    sims: Option<&[Value]>,
    reads: &crate::dreview::record::Reads,
) -> Result<Value> {
    let linted = documents;
    let documents = documents.unwrap_or_default();
    let faults = p.faults();
    let mut erc = erc(p, None)?;
    let schematic = schematic_warnings(p);
    let symbols = crate::symlint::faults(p, &crate::lint::prefs(p));
    let mut style = crate::stylelint::faults(p, &crate::lint::prefs(p));
    style.extend(crate::title_block::resolve(p).fault);
    let supply = crate::supply::findings(p, cats)?;
    let supply_errors = supply.iter().filter(|f| f["severity"] == "error").count() as u64;
    let release_errors = release.iter().filter(|f| f["severity"] == "error").count() as u64;
    let deps_errors = deps.iter().filter(|f| f["severity"] == "error").count() as u64;
    let bom_errors = bom.iter().filter(|f| f["severity"] == "error").count() as u64;
    let boards = crate::board::drc::section(p);
    without_board_pins(&mut erc, &boards);
    let board_errors: u64 = boards
        .iter()
        .map(|b| b["errors"].as_u64().unwrap_or(0) + b["lint"]["errors"].as_u64().unwrap_or(0))
        .sum();
    let board_warnings: u64 = boards
        .iter()
        .map(|b| b["warnings"].as_u64().unwrap_or(0) + b["lint"]["warnings"].as_u64().unwrap_or(0))
        .sum();
    let sim_errors: u64 = sims
        .unwrap_or_default()
        .iter()
        .map(crate::sim::run::errors)
        .sum();
    let sim_warnings: u64 = sims
        .unwrap_or_default()
        .iter()
        .map(|s| s["warnings"].as_u64().unwrap_or(0))
        .sum();
    // Recorded reviews (ryueda 12.F): open findings of severity error,
    // and findings whose references no longer resolve.
    let review = crate::dreview::record::check_faults(p, None, reads);
    // Comments (ryueda 19.A): open assumptions and outdated comments,
    // warnings both.
    let comments = crate::comment::check_faults(p);
    let errors = faults.iter().filter(|f| f.is_error()).count() as u64
        + erc["errors"].as_u64().unwrap_or(0)
        + schematic.iter().filter(|f| f.is_error()).count() as u64
        + symbols.iter().filter(|f| f.is_error()).count() as u64
        + style.iter().filter(|f| f.is_error()).count() as u64
        + doctor.iter().filter(|f| f.is_error()).count() as u64
        + supply_errors
        + release_errors
        + deps_errors
        + bom_errors
        + board_errors
        + sim_errors
        + documents.iter().filter(|f| f.is_error()).count() as u64
        + review.iter().filter(|f| f.is_error()).count() as u64;
    let warnings = faults.iter().filter(|f| !f.is_error()).count() as u64
        + erc["warnings"].as_u64().unwrap_or(0)
        + schematic.iter().filter(|f| !f.is_error()).count() as u64
        + symbols.iter().filter(|f| !f.is_error()).count() as u64
        + style.iter().filter(|f| !f.is_error()).count() as u64
        + doctor.iter().filter(|f| !f.is_error()).count() as u64
        + (supply.len() as u64 - supply_errors)
        + (release.len() as u64 - release_errors)
        + (deps.len() as u64 - deps_errors)
        + (bom.len() as u64 - bom_errors)
        + board_warnings
        + sim_warnings
        + documents.iter().filter(|f| !f.is_error()).count() as u64
        + review.iter().filter(|f| !f.is_error()).count() as u64
        + comments.len() as u64;
    let mut report = json!({
        "schema": crate::OUTPUT_SCHEMA,
        "faults": fault::list(&faults),
        "erc": erc,
        "schematic": fault::list(&schematic),
        "symbols": fault::list(&symbols),
        "style": fault::list(&style),
        "supply": supply,
        "doctor": fault::list(doctor),
        "errors": errors,
        "warnings": warnings,
    });
    if !release.is_empty() {
        report["release"] = json!(release);
    }
    if !deps.is_empty() {
        report["deps"] = json!(deps);
    }
    if !bom.is_empty() {
        report["bom"] = json!(bom);
    }
    if !p.boards.is_empty() {
        report["boards"] = json!(boards);
    }
    if let Some(s) = sims {
        report["sims"] = json!(s);
    }
    if linted.is_some() && p.boards.values().any(|b| !b.documents.is_empty()) {
        report["documents"] = json!({
            "errors": documents.iter().filter(|f| f.is_error()).count(),
            "warnings": documents.iter().filter(|f| !f.is_error()).count(),
            "findings": fault::list(documents),
        });
    }
    if !review.is_empty() {
        report["review"] = json!(fault::list(&review));
    }
    if !comments.is_empty() {
        report["comments"] = json!(fault::list(&comments));
    }
    // The report is the answer, passing or not (ryueda 22.F): the CLI
    // exits 1 when it doesn't pass.
    report["passed"] = json!(errors == 0);
    Ok(report)
}

/// `check --brief` (ryueda 22.F): `report` short, each section that
/// holds anything as its errors and warnings and its codes, most first,
/// each with its count and first three references (as `merge status`
/// groups `already_failing`, 22.A); waived findings left out. Boards are
/// a section each, under `boards`. `passed`, `errors`, `warnings` and
/// `schema` are the report's.
pub fn brief(report: &Value) -> Value {
    fn section(items: Vec<Value>, errors: Option<u64>, warnings: Option<u64>) -> Option<Value> {
        let live: Vec<Value> = items
            .into_iter()
            .filter(|f| f.get("waived").is_none_or(Value::is_null))
            .collect();
        let counted = live.iter().filter(|f| f["severity"] == "error").count() as u64;
        let errors = errors.unwrap_or(counted);
        let warnings = warnings.unwrap_or(live.len() as u64 - counted);
        if errors == 0 && warnings == 0 && live.is_empty() {
            return None;
        }
        Some(json!({"errors": errors, "warnings": warnings,
                    "codes": crate::validate::grouped(&live, false)["by_code"]}))
    }
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let mut sections = serde_json::Map::new();
    let mut put = |name: &str, s: Option<Value>| {
        if let Some(s) = s {
            sections.insert(name.to_owned(), s);
        }
    };
    for k in [
        "faults",
        "schematic",
        "symbols",
        "style",
        "supply",
        "doctor",
        "release",
        "deps",
        "bom",
        "review",
        "comments",
    ] {
        put(k, section(list(&report[k]), None, None));
    }
    let erc = &report["erc"];
    let mut found: Vec<Value> = erc["designs"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|d| list(&d["findings"]))
        .collect();
    found.extend(list(&erc["findings"]));
    put(
        "erc",
        section(found, erc["errors"].as_u64(), erc["warnings"].as_u64()),
    );
    let mut boards = serde_json::Map::new();
    for b in list(&report["boards"]) {
        let name = b["board"].as_str().unwrap_or_default().to_owned();
        // Its lint with its DRC (ryueda 16.H), as the totals count them.
        let mut found = list(&b["findings"]);
        found.extend(list(&b["lint"]["findings"]));
        let sum = |k: &str| {
            b[k].as_u64()
                .map(|n| n + b["lint"][k].as_u64().unwrap_or(0))
        };
        if let Some(mut s) = section(found, sum("errors"), sum("warnings")) {
            // #2769: its DRC findings past the cap, in the totals and not
            // among the codes' counts.
            if let Some(t) = b.get("truncated") {
                s["truncated"] = t.clone();
            }
            boards.insert(name, s);
        }
    }
    put(
        "boards",
        (!boards.is_empty()).then_some(Value::Object(boards)),
    );
    if let Some(runs) = report["sims"].as_array() {
        let found: Vec<Value> = runs.iter().flat_map(|r| list(&r["findings"])).collect();
        let errors: u64 = runs.iter().map(crate::sim::run::errors).sum();
        let warnings: u64 = runs
            .iter()
            .map(|r| r["warnings"].as_u64().unwrap_or(0))
            .sum();
        put("sims", section(found, Some(errors), Some(warnings)));
    }
    let d = &report["documents"];
    if d.is_object() {
        put(
            "documents",
            section(
                list(&d["findings"]),
                d["errors"].as_u64(),
                d["warnings"].as_u64(),
            ),
        );
    }
    let mut out = json!({
        "schema": report["schema"],
        "passed": report["passed"],
        "errors": report["errors"],
        "warnings": report["warnings"],
        "sections": sections,
    });
    if let Some(a) = report.get("against") {
        out["against"] = a.clone();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netlist::tests::project;

    #[test]
    fn the_brief_groups_by_section_and_code() {
        let f = |code: &str, sev: &str, id: &str| json!({"code": code, "severity": sev, "id": id});
        let report = json!({
            "schema": 3, "passed": false, "errors": 6, "warnings": 2,
            "faults": [{"code": "invalid_json", "severity": "error",
                        "details": {"path": "rails/x.json", "pointer": ""}}],
            "erc": {"errors": 4, "warnings": 1, "findings": [], "designs": [{"findings": [
                f("pin_unconnected", "error", "a"), f("pin_unconnected", "error", "b"),
                f("pin_unconnected", "error", "c"), f("pin_unconnected", "error", "d"),
                f("net_single_pin", "warning", "e"),
                {"code": "net_single_pin", "severity": "warning", "id": "w", "waived": {"reason": "r"}},
            ]}]},
            "schematic": [], "symbols": [], "style": [], "supply": [], "doctor": [],
            "boards": [{"board": "board/main", "errors": 1, "warnings": 0,
                        "findings": [f("board_unplaced", "error", "m")]}],
            "comments": [{"code": "assumption_open", "severity": "warning",
                          "details": {"path": "comments/a1.json", "pointer": ""}}],
        });
        let b = brief(&report);
        assert_eq!(
            (&b["passed"], &b["errors"], &b["schema"]),
            (&json!(false), &json!(6), &json!(3))
        );
        let s = &b["sections"];
        assert!(s.get("schematic").is_none(), "{b}");
        let erc = &s["erc"];
        assert_eq!(
            (&erc["errors"], &erc["warnings"]),
            (&json!(4), &json!(1)),
            "{b}"
        );
        assert_eq!(erc["codes"][0]["code"], "pin_unconnected");
        assert_eq!(erc["codes"][0]["count"], 4);
        assert_eq!(erc["codes"][0]["first"], json!(["a", "b", "c"]));
        assert_eq!(erc["codes"][1]["count"], 1, "the waived one left out: {b}");
        assert_eq!(s["faults"]["codes"][0]["first"], json!(["rails/x.json#"]));
        assert_eq!(s["boards"]["board/main"]["errors"], 1);
        let errors: u64 = ["faults", "erc", "comments"]
            .iter()
            .map(|k| s[*k]["errors"].as_u64().unwrap())
            .sum::<u64>()
            + s["boards"]["board/main"]["errors"].as_u64().unwrap();
        assert_eq!(errors, 6);
        let warnings: u64 = ["faults", "erc", "comments"]
            .iter()
            .map(|k| s[*k]["warnings"].as_u64().unwrap())
            .sum();
        assert_eq!(warnings, 2);
    }

    #[test]
    fn dnp_with_the_component_given_judges_as_without() {
        let (_d, p) = project(&[]);
        let design = p.conn.designs.keys().next().unwrap().clone();
        let n = crate::netlist::flatten(&p, &design).unwrap();
        assert!(!n.occurrences.is_empty());
        for o in &n.occurrences {
            let c = placed_libcomp(&p, &o.of).and_then(|l| l.item.as_ref().ok());
            assert_eq!(
                crate::conn::dnp_of(&p, o, c),
                crate::conn::dnp(&p, o),
                "{}",
                o.reference
            );
        }
    }

    /// #1474, #1573: the `dnp` tag marks a part as the parameter does.
    #[test]
    fn the_dnp_tag_marks_a_part_as_the_parameter_does() {
        let (dir, p) = project(&[]);
        let design = p.conn.designs.keys().next().unwrap().clone();
        let n = crate::netlist::flatten(&p, &design).unwrap();
        let r1 = n
            .occurrences
            .iter()
            .find(|o| o.component.as_str() == "r1")
            .unwrap();
        assert!(!crate::conn::dnp(&p, r1));
        let p = crate::netlist::tests::tag(dir.path(), "r1", "dnp");
        let n = crate::netlist::flatten(&p, &design).unwrap();
        let r1 = n
            .occurrences
            .iter()
            .find(|o| o.component.as_str() == "r1")
            .unwrap();
        assert!(crate::conn::dnp(&p, r1));
        let c = placed_libcomp(&p, &r1.of).and_then(|l| l.item.as_ref().ok());
        assert!(crate::conn::dnp_of(&p, r1, c));
        // Not judged for identification or sourcing.
        let found = check_design(&p, &design).unwrap();
        assert!(
            found
                .iter()
                .filter(|f| matches!(f.code, Code::PartUnidentified | Code::PartUnsourced))
                .all(|f| !f.refs.iter().any(|r| r.ends_with(":r1"))),
            "{found:?}"
        );
    }

    fn id(s: &str) -> Id {
        Id::parse(s, "test").unwrap()
    }

    #[test]
    fn testbench_findings_take_erc_severities() {
        for (name, severity) in [
            ("sim_measure", Severity::Error),
            ("sim_failed", Severity::Error),
            ("sim_model_missing", Severity::Warning),
        ] {
            let code = code_named(name).unwrap();
            assert_eq!(
                CODES.iter().find(|(c, _)| *c == code).map(|(_, s)| *s),
                Some(severity),
                "{name}"
            );
        }
        // An engine refusal is a refusal, never an ERC finding.
        assert_eq!(code_named("sim_no_convergence"), None);
    }

    #[test]
    fn parts_must_be_identified_and_sourced() {
        let lc = |extra: Value| {
            let mut v = json!({"kind": "ryueda.libcomp", "format": 2, "symbol": {"id": "r"}, "prefix": "R",
                               "footprints": [{"footprint": {"id": "r_0402_1005metric"}}]});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        let placed = |of: &str, refdes: &str, params: Value| json!({"kind": "ryueda.component", "format": 1, "of": {"id": of}, "refdes": refdes, "parameters": params});
        let mut files = vec![
            ("library/components/bare.json", lc(json!({}))),
            (
                "library/components/half.json",
                lc(json!({"manufacturer": "A", "mpn": "X1",
                "alternates": [{"manufacturer": "B", "mpn": "X2", "offers": [{"supplier": "LCSC", "sku": "C9"}]}]})),
            ),
            ("library/components/jack.json", lc(json!({"prefix": "J"}))),
            (
                "library/components/bad.json",
                lc(
                    json!({"mpn": "X3", "offers": [{"supplier": "LCSC", "sku": "C8"}],
                "parameters": {"capacitance": "lots"}}),
                ),
            ),
            (
                "blocks/top/components/r7.json",
                placed("bare", "R7", json!({})),
            ),
            (
                "blocks/top/components/r8.json",
                placed("bare", "R8", json!({"dnp": "yes"})),
            ),
            (
                "blocks/top/components/r9.json",
                placed("half", "R9", json!({})),
            ),
            (
                "blocks/top/components/j1.json",
                placed("jack", "J1", json!({})),
            ),
            (
                "blocks/top/components/r6.json",
                placed("bad", "R6", json!({})),
            ),
        ];
        let (_dir, p) = project(&files);
        let found = check_design(&p, &id("d")).unwrap();
        assert_eq!(
            of(&found, Code::PartUnidentified),
            [vec!["lib/self/libcomp/bare", "d:r7"]]
        );
        assert_eq!(
            of(&found, Code::PartUnsourced),
            [vec!["lib/self/libcomp/half", "d:r9"]]
        );
        let unidentified = (found.iter())
            .find(|f| f.code == Code::PartUnidentified)
            .unwrap();
        // Not in the finding, which a release records the hash of.
        assert!(unidentified.details.get("fix").is_none());
        let answer = report(&id("d"), std::slice::from_ref(unidentified));
        let fix = answer["findings"][0]["details"]["fix"].as_str().unwrap();
        assert!(
            fix.contains("ryueda libcomp edit bare --mpn") && fix.contains("--add dnp"),
            "{fix}"
        );
        let unsourced = found
            .iter()
            .find(|f| f.code == Code::PartUnsourced)
            .unwrap();
        assert_eq!(unsourced.details["mpns"], json!(["X1"]));
        assert_eq!(
            of(&found, Code::ParameterInvalid),
            [vec!["lib/self/libcomp/bad", "d:r6"]]
        );
        assert!(
            found
                .iter()
                .filter(|f| matches!(
                    f.code,
                    Code::PartUnidentified | Code::PartUnsourced | Code::ParameterInvalid
                ))
                .all(|f| f.severity == Severity::Warning)
        );
        // An explicit severity for part_unidentified judges connectors too.
        files.push((
            "erc.json",
            json!({"kind": KIND, "format": 1, "severity": {"part_unidentified": "warning"}}),
        ));
        let (_dir, p) = project(&files);
        let found = check_design(&p, &id("d")).unwrap();
        assert_eq!(
            of(&found, Code::PartUnidentified),
            [
                vec!["lib/self/libcomp/bare", "d:r7"],
                vec!["lib/self/libcomp/jack", "d:j1"]
            ]
        );
    }

    #[test]
    fn every_lint_rule_is_a_code() {
        for code in ryusch::lint::RULES
            .iter()
            .chain(crate::symlint::RULES.iter())
            .chain(crate::stylelint::RULES.iter())
            .map(|r| r.code)
        {
            let c: Result<Code, _> = serde_json::from_value(json!(code));
            assert!(c.is_ok(), "{code} isn't a ryu-doc code");
        }
    }

    #[test]
    fn the_matrix_is_symmetric_and_kicads() {
        for a in ORDER {
            for b in ORDER {
                assert_eq!(verdict(a, b), verdict(b, a), "{a:?} {b:?}");
            }
        }
        assert_eq!(verdict(PinType::Output, PinType::Output), Verdict::Err);
        assert_eq!(verdict(PinType::PowerOut, PinType::PowerOut), Verdict::Err);
        assert_eq!(verdict(PinType::Output, PinType::PowerOut), Verdict::Err);
        assert_eq!(
            verdict(PinType::OpenCollector, PinType::OpenEmitter),
            Verdict::Ok
        );
        assert_eq!(verdict(PinType::Unspecified, PinType::Input), Verdict::Warn);
        assert_eq!(verdict(PinType::Free, PinType::Unspecified), Verdict::Ok);
        assert_eq!(verdict(PinType::NoConnect, PinType::Output), Verdict::Ok);
    }

    #[test]
    fn finding_ids_ignore_order_but_not_code_or_design() {
        let a = finding_id(Code::NetSinglePin, &id("d"), &["x".into(), "y".into()]);
        assert_eq!(
            a,
            finding_id(Code::NetSinglePin, &id("d"), &["y".into(), "x".into()])
        );
        assert_ne!(
            a,
            finding_id(Code::InputUndriven, &id("d"), &["x".into(), "y".into()])
        );
        assert_ne!(
            a,
            finding_id(Code::NetSinglePin, &id("e"), &["x".into(), "y".into()])
        );
        assert_eq!(a.len(), 16);
    }

    fn codes(found: &[Finding]) -> Vec<(Code, Vec<&str>)> {
        found
            .iter()
            .map(|f| (f.code, f.refs.iter().map(String::as_str).collect()))
            .collect()
    }

    #[test]
    fn the_test_design_passes_but_for_its_resistors_open_ends() {
        let (_dir, p) = project(&[]);
        let found = check_design(&p, &id("d")).unwrap();
        // 3V3 holds only R1's second pin; GND only the sensors' resistors.
        assert_eq!(
            codes(&found),
            [(Code::NetSinglePin, vec!["d:rail:v3v3", "d:r1/2"])]
        );
        assert_eq!(found[0].severity, Severity::Warning);
    }

    /// A symbol of one pin of each type, numbered by its type's name, a
    /// component on it with no footprint, and `pins` to connect.
    fn typed(pins: Value, extra: &[(&str, Value)]) -> Vec<Finding> {
        let types = [
            "input",
            "output",
            "bidirectional",
            "tri_state",
            "passive",
            "free",
            "unspecified",
            "power_in",
            "power_out",
            "open_collector",
            "open_emitter",
            "no_connect",
        ];
        let symbol_pins: serde_json::Map<String, Value> = types
            .iter()
            .enumerate()
            .map(|(i, t)| {
                (
                    (*t).to_owned(),
                    json!({"name": t, "type": t, "at": [0, i64::try_from(i).unwrap() * 2_540_000], "side": "left", "length_nm": 2_540_000}),
                )
            })
            .collect();
        let mut files = vec![
            (
                "library/symbols/all.json",
                json!({"kind": "ryueda.symbol", "format": 1, "name": "All", "units": 1, "pins": symbol_pins}),
            ),
            (
                "library/components/all.json",
                json!({"kind": "ryueda.libcomp", "format": 1, "symbol": {"id": "all"}, "prefix": "U"}),
            ),
            (
                "blocks/top/components/u9.json",
                json!({"kind": "ryueda.component", "format": 1, "of": {"id": "all"}, "refdes": "U9", "pins": pins}),
            ),
        ];
        files.extend(extra.iter().cloned());
        let (_dir, p) = project(&files);
        check_design(&p, &id("d")).unwrap()
    }

    fn net(name: &str) -> (String, Value) {
        (
            format!("blocks/top/nets/{name}.json"),
            json!({"kind": "ryueda.net", "format": 1, "name": name.to_uppercase()}),
        )
    }

    fn of(found: &[Finding], code: Code) -> Vec<Vec<&str>> {
        found
            .iter()
            .filter(|f| f.code == code)
            .map(|f| f.refs.iter().map(String::as_str).collect())
            .collect()
    }

    /// A two-pin solder jumper SJ1 in block top, its pin 1 on net a and
    /// pin 2 on net b, in `state`.
    fn jumpered(state: &str) -> Vec<(String, Value)> {
        let pin = |i: i64| json!({"name": "~", "type": "passive", "at": [0, i * 2_540_000], "side": "left", "length_nm": 2_540_000});
        vec![
            (
                "library/symbols/sj.json".into(),
                json!({"kind": "ryueda.symbol", "format": 1, "name": "SJ", "units": 1, "pins": {"1": pin(0), "2": pin(1)}}),
            ),
            (
                "library/components/sj.json".into(),
                json!({"kind": "ryueda.libcomp", "format": 7, "symbol": {"id": "sj"}, "prefix": "JP",
                       "category": "jumper", "jumper": {"kind": "solder", "default": "open"}}),
            ),
            (
                "blocks/top/components/sj1.json".into(),
                json!({"kind": "ryueda.component", "format": 3, "of": {"id": "sj"}, "refdes": "SJ1",
                       "pins": {"1": "a", "2": "b"}, "jumper_state": state}),
            ),
        ]
    }

    #[test]
    fn a_bridged_jumper_joins_its_nets_for_erc_and_an_open_one_doesnt() {
        // ryueda 16.E: U9's power input is on b; b's only power output is
        // on a, through SJ1.
        let (a, b) = (net("a"), net("b"));
        let run = |state: &str| {
            let mut extra = vec![a.clone(), b.clone()];
            extra.extend(jumpered(state));
            let extra: Vec<(&str, Value)> =
                extra.iter().map(|(p, v)| (p.as_str(), v.clone())).collect();
            typed(json!({"power_out": "a", "power_in": "b"}), &extra)
        };
        let found = run("bridged");
        assert!(of(&found, Code::PowerUndriven).is_empty(), "{found:?}");
        let found = run("open");
        assert_eq!(
            of(&found, Code::PowerUndriven),
            [vec!["d:b", "d:u9/power_in"]]
        );
    }

    #[test]
    fn a_tied_groups_finding_names_its_nets() {
        // A bridged jumper's nets are judged as one: an input on a and an
        // input on b, with nothing driving either, are one finding.
        let (a, b) = (net("a"), net("b"));
        let pin = |i: i64| json!({"name": "~", "type": "input", "at": [0, i * 2_540_000], "side": "left", "length_nm": 2_540_000});
        let mut extra = vec![a.clone(), b.clone()];
        extra.extend(jumpered("bridged"));
        // An input-only jumper, so the tied group holds only inputs.
        extra[2].1["pins"] = json!({"1": pin(0), "2": pin(1)});
        let extra: Vec<(&str, Value)> =
            extra.iter().map(|(p, v)| (p.as_str(), v.clone())).collect();
        let found = typed(json!({"input": "a"}), &extra);
        let undriven: Vec<&Finding> = found
            .iter()
            .filter(|f| f.code == Code::InputUndriven)
            .collect();
        assert_eq!(undriven.len(), 1, "{found:?}");
        assert_eq!(undriven[0].details["tied"], json!(["A", "B"]));
        assert_eq!(undriven[0].refs[0], "d:a");
    }

    #[test]
    fn every_check_fires_and_holds_its_peace() {
        let (a, b, c) = (net("a"), net("b"), net("c"));
        let extra: Vec<(&str, Value)> = [&a, &b, &c]
            .iter()
            .map(|(p, v)| (p.as_str(), v.clone()))
            .collect();
        let found = typed(
            json!({
                "output": "a", "power_out": "a",
                "power_in": "b", "input": "b",
                "no_connect": "c", "passive": "c",
                "open_collector": {"rail": "gnd"}, "open_emitter": {"rail": "gnd"},
                "bidirectional": "nc", "free": "nc", "tri_state": "nc"
            }),
            &extra,
        );
        assert_eq!(
            of(&found, Code::PinConflict),
            [vec!["d:a", "d:u9/output", "d:u9/power_out"]]
        );
        assert_eq!(
            of(&found, Code::PowerUndriven),
            [vec!["d:b", "d:u9/power_in"]]
        );
        assert_eq!(
            of(&found, Code::NcConnected),
            [vec!["d:u9/no_connect", "d:c"]]
        );
        assert_eq!(of(&found, Code::PinUnconnected), [vec!["d:u9/unspecified"]]);
        assert_eq!(of(&found, Code::FootprintMissing), [vec!["d:u9"]]);
        // Open collector and emitter share GND; input with power input is
        // fine; a net of an input and a power input isn't all inputs.
        assert!(of(&found, Code::InputUndriven).is_empty());
        // A net of inputs alone, and the power input driven by a rail.
        let found = typed(
            json!({"input": "a", "power_in": {"rail": "v3v3"}}),
            &[(a.0.as_str(), a.1.clone())],
        );
        assert_eq!(of(&found, Code::InputUndriven), [vec!["d:a", "d:u9/input"]]);
        assert_eq!(of(&found, Code::NetSinglePin), [vec!["d:a", "d:u9/input"]]);
        assert!(of(&found, Code::PowerUndriven).is_empty());
        // Unspecified pins warn with what they meet.
        let found = typed(
            json!({"unspecified": "a", "input": "a"}),
            &[(a.0.as_str(), a.1.clone())],
        );
        let conflict: Vec<&Finding> = found
            .iter()
            .filter(|f| f.code == Code::PinConflict)
            .collect();
        assert_eq!(conflict[0].severity, Severity::Warning);
    }

    #[test]
    fn refdes_footprints_and_pins_the_symbol_lost() {
        let dup = json!({"kind": "ryueda.component", "format": 1, "of": {"id": "r_100k"}, "refdes": "R1", "pins": {"1": "sda", "2": "sda", "3": "sda"}});
        let none = json!({"kind": "ryueda.component", "format": 1, "of": {"id": "r_100k"}, "pins": {"1": "nc", "2": "nc"}});
        let other = json!({"kind": "ryueda.component", "format": 1, "of": {"id": "r_100k"}, "refdes": "R3",
            "footprint": {"id": "elsewhere"}, "pins": {"1": "nc", "2": "nc"}});
        let (_dir, p) = project(&[
            ("blocks/top/components/r2.json", dup),
            ("blocks/top/components/r0.json", none),
            ("blocks/top/components/r3.json", other),
        ]);
        let found = check_design(&p, &id("d")).unwrap();
        assert_eq!(of(&found, Code::RefdesDuplicate), [vec!["d:r1", "d:r2"]]);
        assert_eq!(of(&found, Code::RefdesMissing), [vec!["d:r0"]]);
        assert_eq!(of(&found, Code::FootprintMissing), [vec!["d:r3"]]);
        assert_eq!(of(&found, Code::PinNotFound), [vec!["d:r2/3"]]);
    }

    #[test]
    fn pairs_must_match_and_intent_must_agree() {
        let p_net = json!({"kind": "ryueda.net", "format": 1, "name": "D_P", "pair": {"with": "dn", "polarity": "p"}});
        let n_net = json!({"kind": "ryueda.net", "format": 1, "name": "D_N", "pair": {"with": "dp", "polarity": "p"}});
        let lone = json!({"kind": "ryueda.net", "format": 1, "name": "X", "pair": {"with": "dp", "polarity": "n"}});
        // The sensor block expects 5 V on SDA; the top's SDA says 3.3 V.
        let s = json!({"kind": "ryueda.block", "format": 1, "name": "Sensor",
            "ports": {"sda": {"name": "SDA", "direction": "bidirectional", "voltage": "5 V"}}});
        let sda = json!({"kind": "ryueda.net", "format": 1, "name": "SDA", "voltage": "3300 mV"});
        let (_dir, p) = project(&[
            ("blocks/top/nets/dp.json", p_net),
            ("blocks/top/nets/dn.json", n_net),
            ("blocks/top/nets/x.json", lone),
            ("blocks/s/block.json", s.clone()),
            ("blocks/top/nets/sda.json", sda),
        ]);
        let found = check_design(&p, &id("d")).unwrap();
        assert_eq!(
            of(&found, Code::PairUnmatched),
            [vec!["d:dn", "d:dp"], vec!["d:x", "d:dp"]]
        );
        let intent: Vec<&Finding> = found
            .iter()
            .filter(|f| f.code == Code::IntentConflict)
            .collect();
        assert_eq!(intent.len(), 1);
        assert_eq!(intent[0].details["voltages"][0]["at"], "top/sda");
        assert_eq!(intent[0].details["voltages"][1]["at"], "d:ch_a/port:sda");
        // 3.3 V and 3300 mV agree.
        let s = json!({"kind": "ryueda.block", "format": 1, "name": "Sensor",
            "ports": {"sda": {"name": "SDA", "direction": "bidirectional", "voltage": "3.3 V"}}});
        let sda = json!({"kind": "ryueda.net", "format": 1, "name": "SDA", "voltage": "3300 mV"});
        let (_dir, p) = project(&[
            ("blocks/s/block.json", s),
            ("blocks/top/nets/sda.json", sda),
        ]);
        assert!(of(&check_design(&p, &id("d")).unwrap(), Code::IntentConflict).is_empty());
    }

    #[test]
    fn a_pairs_halves_with_different_targets_conflict() {
        let net = |name: &str, with: &str, pol: &str, z: &str| {
            json!({"kind": "ryueda.net", "format": 1, "name": name, "impedance": z,
                   "pair": {"with": with, "polarity": pol}})
        };
        let (_dir, p) = project(&[
            ("blocks/top/nets/dp.json", net("D_P", "dn", "p", "90 Ohm")),
            ("blocks/top/nets/dn.json", net("D_N", "dp", "n", "100 Ohm")),
        ]);
        let found = check_design(&p, &id("d")).unwrap();
        let c: Vec<&Finding> = found
            .iter()
            .filter(|f| f.code == Code::IntentConflict)
            .collect();
        assert_eq!(c.len(), 1, "{c:?}");
        assert!(c[0].message.contains("impedance"), "{}", c[0].message);
        assert_eq!(c[0].refs, ["d:dn", "d:dp"]);
        // 90 Ohm and 0.09 kOhm agree.
        let (_dir, p) = project(&[
            ("blocks/top/nets/dp.json", net("D_P", "dn", "p", "90 Ohm")),
            (
                "blocks/top/nets/dn.json",
                net("D_N", "dp", "n", "0.09 kOhm"),
            ),
        ]);
        assert!(of(&check_design(&p, &id("d")).unwrap(), Code::IntentConflict).is_empty());
    }

    #[test]
    fn faulty_library_objects_a_design_places_are_findings() {
        // r_100k's footprint loses its pad 2: pin 2 has no pad; a pad
        // made zero-size is the footprint's own fault.
        let (_dir, p) = project(&[]);
        let fp = p
            .library(SELF)
            .unwrap()
            .footprints
            .values()
            .next()
            .unwrap()
            .item
            .clone()
            .unwrap();
        let mut v = serde_json::to_value(&fp).unwrap();
        v["kind"] = json!("ryueda.footprint");
        v["format"] = json!(1);
        let pads = v["pads"].as_object_mut().unwrap();
        let two = pads
            .iter()
            .find(|(_, x)| x["number"] == "2")
            .unwrap()
            .0
            .clone();
        pads.remove(&two);
        let one = pads.keys().next().unwrap().clone();
        v["pads"][&one]["size"] = json!([0, 0]);
        let (_dir, p) = project(&[("library/footprints/r_0402_1005metric.json", v)]);
        let found = check_design(&p, &id("d")).unwrap();
        let refs = vec!["lib/self/libcomp/r_100k", "d:r1", "d:ch_a/u1", "d:ch_b/u1"];
        assert_eq!(of(&found, Code::PinWithoutPad), std::slice::from_ref(&refs));
        assert_eq!(of(&found, Code::LibraryFault), [refs]);
    }

    #[test]
    fn edges_are_driven_from_off_the_board() {
        let top = json!({"kind": "ryueda.block", "format": 1, "name": "Top",
            "ports": {"rx": {"name": "RX", "direction": "in"}}});
        let r1 = json!({"kind": "ryueda.component", "format": 1, "of": {"id": "r_100k"}, "refdes": "R1",
            "pins": {"1": {"port": "rx"}, "2": {"rail": "v3v3"}}});
        let (_dir, p) = project(&[
            ("blocks/top/block.json", top),
            ("blocks/top/components/r1.json", r1),
        ]);
        let found = check_design(&p, &id("d")).unwrap();
        assert!(!found.iter().any(|f| f.refs[0] == "d:port:rx"), "{found:?}");
    }

    #[test]
    fn severities_and_waivers_are_data() {
        let (_dir, p) = project(&[]);
        let found = check_design(&p, &id("d")).unwrap();
        let single = found[0].id.clone();
        let erc = json!({"kind": KIND, "format": 1,
            "severity": {"net_single_pin": "error", "refdes_missing": "off"},
            "waivers": {single.clone(): {"reason": "a test point", "by": "agent"}, "0123456789abcdef": {"reason": "gone", "by": "agent"}}});
        let (_dir, p) = project(&[("erc.json", erc)]);
        let found = check_design(&p, &id("d")).unwrap();
        assert_eq!(found[0].severity, Severity::Error);
        assert_eq!(
            found[0].waived,
            Some(json!({"reason": "a test point", "by": "agent"}))
        );
        let all = erc_all(&p);
        assert_eq!((&all["errors"], &all["warnings"]), (&json!(0), &json!(1)));
        assert_eq!(all["findings"][0]["code"], "waiver_unused");
        assert_eq!(
            all["findings"][0]["refs"],
            json!(["waiver/0123456789abcdef"])
        );
        assert_eq!(all["designs"][0]["waived"], 1);
        // A bad file is the project's fault, and ERC reads defaults.
        let bad = json!({"kind": KIND, "format": 1, "severity": {"nope": "off"}});
        let (_dir, p) = project(&[("erc.json", bad)]);
        let faults = p.faults();
        assert_eq!(faults[0].error.details["pointer"], "/severity/nope");
    }

    fn erc_all(p: &Project) -> Value {
        erc(p, None).unwrap()
    }

    #[test]
    fn what_check_runs_is_format_2_and_nothing_else_is() {
        let plain = Config::default();
        assert_eq!(format_of(&plain), 1);
        let sims = Config {
            check: Some(CheckOpts { sims: true }),
            ..Config::default()
        };
        assert_eq!(format_of(&sims), 2);
        let text = crate::doc::to_string(&sims, KIND, format_of(&sims));
        assert!(
            text.contains("\"format\": 2") && text.contains("\"sims\": true"),
            "{text}"
        );
        let back: Config = crate::doc::read(text.as_bytes(), "erc.json", KIND, FORMAT).unwrap();
        assert_eq!(back, sims);
        // A ryueda before 12.C reads format 1 alone: format 2 is too new
        // for it, not an unknown field.
        let e = crate::doc::read::<Config>(text.as_bytes(), "erc.json", KIND, 1).unwrap_err();
        assert_eq!(e.code, Code::FormatTooNew);
        // Testbench findings' waivers are well formed.
        let waived = json!({"kind": KIND, "format": 1, "waivers": {
            "sim:i2c:rise": {"reason": "known", "by": "agent"},
            "sim:i2c": {"reason": "known", "by": "agent"},
            "sim:I2C": {"reason": "known", "by": "agent"}}});
        let c: Config = serde_json::from_value(json!({"waivers": waived["waivers"]})).unwrap();
        let faults: Vec<Value> = c
            .check()
            .iter()
            .map(|f| f.error.details["pointer"].clone())
            .collect();
        assert_eq!(faults, [json!("/waivers/sim:I2C")]);
    }

    #[test]
    fn one_thread_and_eight_find_alike() {
        let (_dir, p) = project(&[]);
        let run = |n| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
                .install(|| erc(&p, None).unwrap())
        };
        assert_eq!(run(1), run(8));
    }
}
