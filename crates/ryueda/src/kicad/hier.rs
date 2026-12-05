//! A KiCad project's schematics as ryueda connectivity. Each sheet file
//! is a block and each sheet symbol an instance of it, so a file placed
//! twice is one block placed twice. On each sheet the pins' groups
//! (`connect`) become nets, ports (hierarchical labels), rails (power
//! symbols, hidden power inputs) or carried nets: a global label's (a net
//! of the root block, carried by a port through every block between it
//! and a block using it), and a part's whose units sit on several sheets
//! (its pins there carried the same way to the sheet holding the part).
//! Components are symbols grouped by designator, units joined. Keys are
//! the source's identities (files, UUIDs, names), so the same project
//! gives the same keys.

use super::connect::{self, PinEnd};
use super::names;
use super::place::{matrix, pin_at};
use super::sch::{self, LabelKind, Sheet, SymbolInst};
use super::symbol::Item;
use crate::conn::{Direction, refdes_ok, refdes_placeholder};
use crate::error::{Code, Error, Result};
use crate::import::model::{self, Key, Note, To};
use crate::symbol::PinType;
use std::collections::{BTreeMap, BTreeSet};

/// A project's schematic files, read.
pub struct Files {
    /// The project's name: the root block's and the design's.
    pub name: String,
    /// The root sheet's path, relative to the project's folder.
    pub root: String,
    /// Every sheet file reached, by its path relative to the project's
    /// folder (`/` between parts).
    pub sheets: BTreeMap<String, Sheet>,
    /// Each file's embedded symbols, by the name its symbols draw them by
    /// (`Device:R`).
    pub symbols: BTreeMap<String, BTreeMap<String, Item>>,
}

/// What the library grouping needs of each component.
#[derive(Clone, Debug, PartialEq)]
pub struct CompInfo {
    pub file: String,
    /// Its embedded symbol, by the name its file draws it by.
    pub lib_name: String,
    /// `Device:R`.
    pub lib_id: String,
    /// Its lowest unit's properties, KiCad 6's value and footprint per
    /// instance laid over them.
    pub properties: Vec<(String, String)>,
}

/// The design, and what each component draws from.
pub struct Built {
    pub design: model::Design,
    pub comps: BTreeMap<Key, CompInfo>,
    pub notes: Vec<Note>,
    /// Each part's place on its sheet, for the drawing: by file, the
    /// component's key, its unit and the symbol placed.
    pub placed: BTreeMap<String, Vec<(Key, Option<u32>, usize)>>,
}

/// How a sheet's group of joined items resolves.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Res {
    Rail(String),
    /// A carried net: a global label's name, or a part's pin carried to
    /// its sheet.
    Carried(String),
    Port(String),
    Local,
}

/// One sheet file, joined.
struct BlockState {
    pins: Vec<PinEnd>,
    groups: Vec<usize>,
    nc: Vec<bool>,
    res: BTreeMap<usize, Res>,
    /// Each group's local and hierarchical labels' names.
    labels: BTreeMap<usize, BTreeSet<String>>,
    sheet_pin_groups: BTreeMap<(usize, usize), usize>,
}

fn bad(file: &str, msg: String) -> Error {
    Error::new(Code::KicadUnreadable, format!("{file}: {msg}")).with("path", file)
}

/// A port's direction from a label's or sheet pin's shape.
fn direction(shape: Option<&str>) -> Direction {
    match shape {
        Some("input") => Direction::In,
        Some("output") => Direction::Out,
        Some("passive") => Direction::Passive,
        _ => Direction::Bidirectional,
    }
}

/// A bus label's members: `D[0..3]` is `D0`…`D3`; `{SDA SCL}` is `SDA`,
/// `SCL`; `I2C{SDA SCL}` is `I2C.SDA`, `I2C.SCL`; an alias its members;
/// anything else none.
pub fn bus_members(text: &str, aliases: &BTreeMap<String, Vec<String>>) -> Option<Vec<String>> {
    if let Some(open) = text.find('[')
        && let Some(close) = text.rfind(']')
        && close > open
    {
        let prefix = &text[..open];
        let (a, b) = text[open + 1..close].split_once("..")?;
        let (a, b): (i64, i64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
        if (a - b).abs() > 1024 {
            return None;
        }
        let range: Vec<i64> = if a <= b {
            (a..=b).collect()
        } else {
            (b..=a).rev().collect()
        };
        return Some(range.into_iter().map(|i| format!("{prefix}{i}")).collect());
    }
    if let Some(open) = text.find('{')
        && text.ends_with('}')
    {
        let prefix = &text[..open];
        let mut out = Vec::new();
        for m in text[open + 1..text.len() - 1].split_whitespace() {
            let members = match aliases.get(m) {
                Some(list) => list.clone(),
                None => bus_members(m, aliases).unwrap_or_else(|| vec![m.to_owned()]),
            };
            for x in members {
                out.push(if prefix.is_empty() {
                    x
                } else {
                    format!("{prefix}.{x}")
                });
            }
        }
        return Some(out);
    }
    aliases.get(text).cloned()
}

/// A global power pin: a power input that is hidden, or any power input
/// of a power symbol (KiCad's rule).
fn global_power(it: &Item, number: &str, ty: PinType) -> bool {
    ty == PinType::PowerIn && (it.power || it.hidden.contains(number))
}

/// A symbol's instance at an occurrence: KiCad 7's in the symbol, by its
/// `/<root uuid>/<sheet uuid>…` path, else KiCad 6's in the root, by
/// `/<sheet uuid>…/<symbol uuid>`.
fn instance_at<'a>(
    s: &'a SymbolInst,
    kpath: &str,
    old: &str,
    root_instances: &'a [sch::InstanceRef],
) -> Option<&'a sch::InstanceRef> {
    let old = format!("{old}/{}", s.uuid);
    s.instances
        .iter()
        .find(|i| i.path == kpath)
        .or_else(|| root_instances.iter().find(|i| i.path == old))
}

/// One occurrence of a sheet file.
struct Occ {
    file: String,
    /// `/<root uuid>/<sheet uuid>…`.
    kpath: String,
    /// `/<sheet uuid>…`.
    old: String,
    /// Our instances' keys from the root.
    instances: Vec<Key>,
}

/// An instance's key: its sheet symbol in its file.
fn instance_key(file: &str, uuid: &str) -> Key {
    Key::new("instance", format!("{file}:{uuid}"))
}

/// Builds the design.
pub fn build(f: &Files) -> Result<Built> {
    let mut notes: Vec<Note> = Vec::new();
    let root_sheet = f.sheets.get(&f.root).ok_or_else(|| {
        Error::new(
            Code::NotFound,
            format!("the root sheet {} wasn't read", f.root),
        )
    })?;
    let rinst = &root_sheet.root_instances;
    // Every occurrence of every file, depth first.
    let mut occs: Vec<Occ> = Vec::new();
    let mut stack: Vec<(Occ, Vec<String>)> = vec![(
        Occ {
            file: f.root.clone(),
            kpath: format!("/{}", root_sheet.uuid),
            old: String::new(),
            instances: Vec::new(),
        },
        vec![f.root.clone()],
    )];
    while let Some((o, chain)) = stack.pop() {
        let s = f.sheets.get(&o.file).ok_or_else(|| {
            Error::new(Code::NotFound, format!("sheet file {} wasn't read", o.file))
                .with("path", &o.file)
        })?;
        for sh in s.sheets.iter().rev() {
            if chain.contains(&sh.file) {
                return Err(Error::new(
                    Code::BlockCycle,
                    format!("{} places {}, which places it again", o.file, sh.file),
                )
                .with("path", &o.file));
            }
            let mut instances = o.instances.clone();
            instances.push(instance_key(&o.file, &sh.uuid));
            let mut c = chain.clone();
            c.push(sh.file.clone());
            stack.push((
                Occ {
                    file: sh.file.clone(),
                    kpath: format!("{}/{}", o.kpath, sh.uuid),
                    old: format!("{}/{}", o.old, sh.uuid),
                    instances,
                },
                c,
            ));
        }
        occs.push(o);
    }
    let block_key = |file: &str| -> Key {
        if file == f.root {
            Key::new("block", "/")
        } else {
            Key::new("block", file)
        }
    };
    let files: BTreeSet<String> = occs.iter().map(|o| o.file.clone()).collect();
    let mut occ_of: BTreeMap<&str, Vec<&Occ>> = BTreeMap::new();
    for o in &occs {
        occ_of.entry(o.file.as_str()).or_default().push(o);
    }
    let empty = BTreeMap::new();
    let item_of = |file: &str, si: &SymbolInst| -> Result<&Item> {
        f.symbols
            .get(file)
            .unwrap_or(&empty)
            .get(&si.lib_name)
            .ok_or_else(|| {
                bad(
                    file,
                    format!(
                        "{} draws {}, which its lib_symbols lack",
                        si.uuid, si.lib_name
                    ),
                )
            })
    };

    // Designators at each file's first occurrence; parts whose units sit
    // in several files.
    let mut refs: BTreeMap<(String, usize), String> = BTreeMap::new();
    let mut files_of_ref: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for file in &files {
        let s = &f.sheets[file];
        let first = occ_of[file.as_str()][0];
        for (i, si) in s.symbols.iter().enumerate() {
            if item_of(file, si)?.power {
                continue;
            }
            let r = instance_at(si, &first.kpath, &first.old, rinst)
                .map(|x| x.reference.clone())
                .or_else(|| si.property("Reference").map(str::to_owned))
                .unwrap_or_default();
            if refdes_ok(&r) {
                files_of_ref
                    .entry(r.clone())
                    .or_default()
                    .insert(file.clone());
            }
            refs.insert((file.clone(), i), r);
        }
    }
    // A part across files: its home is the file of its lowest unit.
    let mut home: BTreeMap<String, String> = BTreeMap::new();
    for (r, fs) in &files_of_ref {
        if fs.len() < 2 {
            continue;
        }
        for file in fs {
            if occ_of[file.as_str()].len() > 1 {
                return Err(Error::new(
                    Code::ImportUnsupported,
                    format!(
                        "{r}'s units are on several sheets, and {file} is placed more than once: which placement holds it?"
                    ),
                )
                .with("item", r)
                .with("files", fs));
            }
        }
        let lowest = fs
            .iter()
            .flat_map(|file| {
                f.sheets[file]
                    .symbols
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| refs.get(&(file.clone(), *i)) == Some(r))
                    .map(move |(_, si)| (si.unit, file.clone()))
            })
            .min()
            .map(|(_, file)| file)
            .expect("in some file");
        home.insert(r.clone(), lowest);
    }
    let carried_pin = |r: &str, pin: &str| format!("{r}.{pin}");

    // Each file's sheet joined, its groups resolved.
    let mut blocks: BTreeMap<String, BlockState> = BTreeMap::new();
    for file in &files {
        let s = &f.sheets[file];
        let mut pins = Vec::new();
        let mut power: Vec<bool> = Vec::new();
        for (i, si) in s.symbols.iter().enumerate() {
            let it = item_of(file, si)?;
            let Some(sym) = &it.symbol else {
                return Err(bad(
                    file,
                    format!("{} isn't drawn in lib_symbols", si.lib_name),
                ));
            };
            let m = matrix(si.angle, si.mirror);
            for (num, p) in &sym.pins {
                if p.unit.is_some_and(|u| u != si.unit) {
                    continue;
                }
                pins.push(PinEnd {
                    symbol: i,
                    number: num.clone(),
                    at: pin_at(si.at, m, p.at),
                });
                power.push(global_power(it, num, p.ty));
            }
        }
        let mut c = connect::connect(s, &pins);
        let groups = c.pin_groups();
        let nc: Vec<bool> = (0..pins.len()).map(|i| c.nc(i)).collect();
        let mut rails: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        let mut globals: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        let mut ports: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        let mut labels: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        for (i, p) in pins.iter().enumerate() {
            if !power[i] {
                continue;
            }
            let si = &s.symbols[p.symbol];
            let it = item_of(file, si)?;
            let name = if it.power && s.version >= sch::POWER_BY_VALUE {
                si.property("Value").unwrap_or_default().to_owned()
            } else {
                it.symbol
                    .as_ref()
                    .and_then(|x| x.pins.get(&p.number))
                    .map(|x| x.name.clone())
                    .unwrap_or_default()
            };
            if name.is_empty() {
                continue;
            }
            rails.entry(groups[i]).or_default().insert(name.clone());
            if !it.power {
                let r = refs
                    .get(&(file.clone(), p.symbol))
                    .cloned()
                    .unwrap_or_default();
                notes.push(
                    Note::warning(
                        Code::ImportImplicitPower,
                        file,
                        &format!("{r}.{}", p.number),
                        &format!("a hidden power input, joined to {name} as KiCad joins it"),
                    )
                    .with("rail", &name),
                );
            }
        }
        // Hierarchical bus labels' members are ports, and local labels of
        // their names join them.
        let aliases: BTreeMap<String, Vec<String>> = s.bus_aliases.iter().cloned().collect();
        let mut bus_ports: BTreeSet<String> = BTreeSet::new();
        for l in &s.labels {
            if l.kind == LabelKind::Hierarchical
                && let Some(m) = bus_members(&l.text, &aliases)
            {
                bus_ports.extend(m);
            }
        }
        for (li, l) in s.labels.iter().enumerate() {
            let g = c.label_group(li);
            match l.kind {
                LabelKind::Local => {
                    labels.entry(g).or_default().insert(l.text.clone());
                    if bus_ports.contains(&l.text) {
                        ports.entry(g).or_default().insert(l.text.clone());
                    }
                }
                LabelKind::Hierarchical => {
                    if bus_members(&l.text, &aliases).is_none() {
                        ports.entry(g).or_default().insert(l.text.clone());
                        labels.entry(g).or_default().insert(l.text.clone());
                    }
                }
                LabelKind::Global => {
                    if bus_members(&l.text, &aliases).is_none() {
                        globals.entry(g).or_default().insert(l.text.clone());
                    }
                }
            }
        }
        let mut sheet_pin_groups = BTreeMap::new();
        for (si, sh) in s.sheets.iter().enumerate() {
            for pi in 0..sh.pins.len() {
                sheet_pin_groups.insert((si, pi), c.sheet_pin_group(si, pi));
            }
        }
        // A part's pins on a sheet not its home are carried there.
        let mut carried: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        for (i, p) in pins.iter().enumerate() {
            if let Some(r) = refs.get(&(file.clone(), p.symbol))
                && home.get(r).is_some_and(|h| h != file)
            {
                carried
                    .entry(groups[i])
                    .or_default()
                    .insert(carried_pin(r, &p.number));
            }
        }
        let all: BTreeSet<usize> = groups
            .iter()
            .copied()
            .chain(labels.keys().copied())
            .chain(globals.keys().copied())
            .chain(ports.keys().copied())
            .chain(sheet_pin_groups.values().copied())
            .collect();
        let mut res = BTreeMap::new();
        for g in all {
            let first = |m: &BTreeMap<usize, BTreeSet<String>>| {
                m.get(&g).and_then(|x| x.iter().next().cloned())
            };
            let r = if let Some(r) = rails.get(&g) {
                if r.len() > 1 {
                    notes.push(
                        Note::warning(
                            Code::ImportDropped,
                            file,
                            &r.iter().cloned().collect::<Vec<_>>().join(" + "),
                            "two power nets drawn joined: ryueda keeps them apart; the first by name takes the pins",
                        )
                        .with("reason", "rails_joined"),
                    );
                }
                Res::Rail(r.iter().next().expect("one").clone())
            } else if let Some(n) = first(&globals) {
                Res::Carried(n)
            } else if let Some(n) = first(&ports) {
                Res::Port(n)
            } else if let Some(n) = first(&carried) {
                Res::Carried(n)
            } else {
                Res::Local
            };
            if let (Some(c), Res::Port(_)) = (carried.get(&g), &r) {
                notes.push(
                    Note::warning(
                        Code::ImportDropped,
                        file,
                        &c.iter().cloned().collect::<Vec<_>>().join(" + "),
                        "a part's pin on another sheet meets a hierarchical label: it is joined to the port's net only",
                    )
                    .with("reason", "carried_and_port"),
                );
            }
            res.insert(g, r);
        }
        blocks.insert(
            file.clone(),
            BlockState {
                pins,
                groups,
                nc,
                res,
                labels,
                sheet_pin_groups,
            },
        );
    }

    // Global labels named as a power net are that rail.
    let rail_names: BTreeSet<String> = blocks
        .values()
        .flat_map(|b| b.res.values())
        .filter_map(|r| match r {
            Res::Rail(n) => Some(n.clone()),
            _ => None,
        })
        .collect();
    for b in blocks.values_mut() {
        for r in b.res.values_mut() {
            if let Res::Carried(n) = r
                && rail_names.contains(n)
            {
                *r = Res::Rail(n.clone());
            }
        }
    }
    // Which files use each carried name, and which carry it (a user, or
    // the parent of a carrier).
    let mut carries: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (file, b) in &blocks {
        for r in b.res.values() {
            if let Res::Carried(n) = r {
                carries.entry(n.clone()).or_default().insert(file.clone());
            }
        }
    }
    for (r, h) in &home {
        for name in carries.clone().keys() {
            if name.starts_with(&format!("{r}.")) {
                carries.get_mut(name).expect("listed").insert(h.clone());
            }
        }
    }
    // A part's pin on a sheet not its home, in a group carried by name (a
    // global label's), is bound at the home through a port of that name:
    // the home carries it too (#1354).
    for (file, b) in &blocks {
        for (i, p) in b.pins.iter().enumerate() {
            let Some(r) = refs.get(&(file.clone(), p.symbol)) else {
                continue;
            };
            let Some(h) = home.get(r).filter(|h| *h != file) else {
                continue;
            };
            if let Some(Res::Carried(n)) = b.res.get(&b.groups[i]) {
                carries.entry(n.clone()).or_default().insert(h.clone());
            }
        }
    }
    let mut children: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for file in &files {
        for sh in &f.sheets[file].sheets {
            children
                .entry(file.clone())
                .or_default()
                .insert(sh.file.clone());
        }
    }
    for set in carries.values_mut() {
        loop {
            let more: Vec<String> = files
                .iter()
                .filter(|p| !set.contains(*p))
                .filter(|p| {
                    children
                        .get(*p)
                        .is_some_and(|c| c.iter().any(|x| set.contains(x)))
                })
                .cloned()
                .collect();
            if more.is_empty() {
                break;
            }
            set.extend(more);
        }
        set.insert(f.root.clone());
    }
    let carried_key = |file: &str, name: &str| -> Key {
        if file == f.root {
            Key::new("net", format!("/:carried:{name}"))
        } else {
            Key::new("port", format!("{file}:carried:{name}"))
        }
    };
    let carried_to = |file: &str, name: &str| -> To {
        let k = carried_key(file, name);
        if file == f.root {
            To::Net(k)
        } else {
            To::Port(k)
        }
    };

    // Each file's groups as nodes.
    let mut node_of: BTreeMap<String, BTreeMap<usize, To>> = BTreeMap::new();
    let mut design = model::Design {
        name: f.name.clone(),
        root: block_key(&f.root),
        blocks: BTreeMap::new(),
        rails: rail_names.clone(),
        classes: BTreeMap::new(),
    };
    for file in &files {
        let s = &f.sheets[file];
        let b = &blocks[file];
        let mut block = model::Block {
            name: if *file == f.root {
                f.name.clone()
            } else {
                f.sheets
                    .values()
                    .flat_map(|x| &x.sheets)
                    .filter(|x| x.file == *file)
                    .map(|x| x.name.clone())
                    .min()
                    .unwrap_or_else(|| file.clone())
            },
            ..Default::default()
        };
        let aliases: BTreeMap<String, Vec<String>> = s.bus_aliases.iter().cloned().collect();
        for l in &s.labels {
            if l.kind != LabelKind::Hierarchical {
                continue;
            }
            let members = bus_members(&l.text, &aliases).unwrap_or_else(|| vec![l.text.clone()]);
            for m in members {
                block
                    .ports
                    .entry(Key::new("port", format!("{file}:{m}")))
                    .or_insert(model::Port {
                        name: m,
                        direction: direction(l.shape.as_deref()),
                    });
            }
        }
        for (n, set) in &carries {
            if !set.contains(file) {
                continue;
            }
            if *file == f.root {
                block.nets.insert(
                    carried_key(file, n),
                    model::Net {
                        name: n.clone(),
                        ..Default::default()
                    },
                );
            } else {
                block.ports.insert(
                    carried_key(file, n),
                    model::Port {
                        name: n.clone(),
                        direction: Direction::Bidirectional,
                    },
                );
            }
        }
        let mut group_pins: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (i, g) in b.groups.iter().enumerate() {
            group_pins.entry(*g).or_default().push(i);
        }
        let sheet_groups: BTreeSet<usize> = b.sheet_pin_groups.values().copied().collect();
        let mut nodes = BTreeMap::new();
        for (g, r) in &b.res {
            let to = match r {
                Res::Rail(n) => To::Rail(n.clone()),
                Res::Carried(n) => carried_to(file, n),
                Res::Port(n) => To::Port(Key::new("port", format!("{file}:{n}"))),
                Res::Local => {
                    let pins = group_pins.get(g).map_or(&[][..], Vec::as_slice);
                    let joins = pins.len() >= 2
                        || (!pins.is_empty()
                            && (b.labels.contains_key(g) || sheet_groups.contains(g)))
                        || (pins.is_empty()
                            && sheet_groups.contains(g)
                            && b.labels.contains_key(g));
                    if !joins {
                        continue;
                    }
                    let key = pins
                        .iter()
                        .map(|&i| {
                            let p = &b.pins[i];
                            format!("{}/{}", s.symbols[p.symbol].uuid, p.number)
                        })
                        .min()
                        .or_else(|| b.labels.get(g).and_then(|x| x.iter().next().cloned()))
                        .unwrap_or_default();
                    let k = Key::new("net", format!("{file}:{key}"));
                    let labels: Vec<String> = b
                        .labels
                        .get(g)
                        .map(|x| x.iter().cloned().collect())
                        .unwrap_or_default();
                    let by_pin = pins
                        .iter()
                        .filter_map(|&i| {
                            let p = &b.pins[i];
                            let r = refs.get(&(file.clone(), p.symbol))?;
                            refdes_ok(r).then(|| (r.clone(), p.number.clone()))
                        })
                        .min_by(names::by_designator);
                    let name = labels
                        .first()
                        .cloned()
                        .or_else(|| by_pin.map(|(r, p)| format!("N_{r}_{p}")))
                        .unwrap_or_else(|| format!("N_{g}"));
                    if labels.len() > 1 {
                        notes.push(
                            Note::warning(
                                Code::ImportRenamed,
                                file,
                                &labels.join(" + "),
                                "one net drawn with several names: the first by name is kept",
                            )
                            .with("to", &labels[0])
                            .with("names", &labels),
                        );
                    }
                    block.nets.insert(
                        k.clone(),
                        model::Net {
                            name,
                            ..Default::default()
                        },
                    );
                    To::Net(k)
                }
            };
            nodes.insert(*g, to);
        }
        // Buses: each bus label's members found among the block's nets.
        for l in &s.labels {
            if l.kind == LabelKind::Global {
                continue;
            }
            let Some(members) = bus_members(&l.text, &aliases) else {
                continue;
            };
            let nets: Vec<Key> = members
                .iter()
                .filter_map(|m| {
                    let g = b
                        .labels
                        .iter()
                        .find(|(_, n)| n.contains(m))
                        .map(|(g, _)| *g)?;
                    match nodes.get(&g)? {
                        To::Net(k) => Some(k.clone()),
                        _ => None,
                    }
                })
                .collect();
            if nets.is_empty() {
                continue;
            }
            let name = l.text.split(['[', '{']).next().unwrap_or(&l.text);
            let name = if name.is_empty() {
                l.text.clone()
            } else {
                name.to_owned()
            };
            block.buses.insert(
                Key::new("bus", format!("{file}:{}", l.text)),
                model::Bus { name, nets },
            );
        }
        names::unique(file, &mut block, &mut notes);
        node_of.insert(file.clone(), nodes);
        design.blocks.insert(block_key(file), block);
    }

    // Components, and the instances.
    let mut comps: BTreeMap<Key, CompInfo> = BTreeMap::new();
    let mut placed: BTreeMap<String, Vec<(Key, Option<u32>, usize)>> = BTreeMap::new();
    let mut overrides: Vec<(Vec<Key>, Key, String)> = Vec::new();
    for file in &files {
        let s = &f.sheets[file];
        let b = &blocks[file];
        let first = occ_of[file.as_str()][0];
        // Symbols by designator (unnumbered ones apart); a part across
        // files only in its home, with its units from every file.
        let mut by_ref: BTreeMap<String, Vec<(String, usize)>> = BTreeMap::new();
        for (i, si) in s.symbols.iter().enumerate() {
            let it = item_of(file, si)?;
            if it.power {
                let flag = it
                    .symbol
                    .as_ref()
                    .is_some_and(|x| x.pins.values().all(|p| p.ty != PinType::PowerIn));
                if flag {
                    notes.push(
                        Note::warning(
                            Code::ImportDropped,
                            file,
                            si.property("Value").unwrap_or(&si.lib_id),
                            "a power flag: ryueda's ERC needs none",
                        )
                        .with("reason", "power_flag"),
                    );
                }
                continue;
            }
            let r = refs[&(file.clone(), i)].clone();
            match home.get(&r) {
                Some(h) if h != file => continue,
                Some(_) => {
                    for (ofile, os) in &f.sheets {
                        if !files.contains(ofile) {
                            continue;
                        }
                        for (j, _) in os.symbols.iter().enumerate() {
                            if refs.get(&(ofile.clone(), j)) == Some(&r)
                                && !by_ref
                                    .get(&r)
                                    .is_some_and(|v| v.contains(&(ofile.clone(), j)))
                            {
                                by_ref
                                    .entry(r.clone())
                                    .or_default()
                                    .push((ofile.clone(), j));
                            }
                        }
                    }
                }
                None => {
                    let k = if refdes_ok(&r) {
                        r.clone()
                    } else {
                        format!("{r}\u{0}{}", si.uuid)
                    };
                    by_ref.entry(k).or_default().push((file.clone(), i));
                }
            }
        }
        let mut pins_of: BTreeMap<(String, usize), Vec<usize>> = BTreeMap::new();
        for (ofile, ob) in &blocks {
            for (i, p) in ob.pins.iter().enumerate() {
                pins_of
                    .entry((ofile.clone(), p.symbol))
                    .or_default()
                    .push(i);
            }
        }
        let mut comps_here = BTreeMap::new();
        for (_, mut units) in by_ref {
            units.sort_by_key(|(uf, i)| {
                (
                    f.sheets[uf].symbols[*i].unit,
                    uf.clone(),
                    f.sheets[uf].symbols[*i].uuid.clone(),
                )
            });
            let (lf, li) = units[0].clone();
            let lead = &f.sheets[&lf].symbols[li];
            let ck = Key::new("component", format!("{file}:{}", lead.uuid));
            let inst = instance_at(lead, &first.kpath, &first.old, rinst);
            let mut refdes = refs[&(lf.clone(), li)].clone();
            if !(refdes_ok(&refdes) || refdes_placeholder(&refdes)) {
                let letters: String = refdes
                    .chars()
                    .take_while(char::is_ascii_alphabetic)
                    .collect();
                let to = if letters.is_empty() {
                    "U?".to_owned()
                } else {
                    format!("{letters}?")
                };
                notes.push(
                    Note::warning(
                        Code::ImportRenamed,
                        file,
                        &refdes,
                        "not a designator ryueda takes: annotate numbers it",
                    )
                    .with("to", &to),
                );
                refdes = to;
            }
            let mut properties = lead.properties.clone();
            if let Some(i) = inst {
                for (k, v) in [("Value", &i.value), ("Footprint", &i.footprint)] {
                    if let Some(v) = v {
                        match properties.iter_mut().find(|(x, _)| x == k) {
                            Some(slot) => slot.1 = v.clone(),
                            None => properties.push((k.to_owned(), v.clone())),
                        }
                    }
                }
            }
            let mut pins: BTreeMap<String, To> = BTreeMap::new();
            for (uf, u) in &units {
                let ub = &blocks[uf];
                for &pi in pins_of
                    .get(&(uf.clone(), *u))
                    .map_or(&[][..], Vec::as_slice)
                {
                    let num = ub.pins[pi].number.clone();
                    let to = if uf == file {
                        node_of[uf].get(&ub.groups[pi]).cloned()
                    } else {
                        match ub.res.get(&ub.groups[pi]) {
                            Some(Res::Rail(n)) => Some(To::Rail(n.clone())),
                            Some(Res::Carried(n)) => Some(carried_to(file, n)),
                            _ => None,
                        }
                    };
                    let to = match to {
                        Some(t) => Some(t),
                        None if ub.nc[pi] => Some(To::Nc),
                        None => None,
                    };
                    if let Some(t) = to {
                        pins.entry(num).or_insert(t);
                    }
                }
                placed.entry(uf.clone()).or_default().push((
                    ck.clone(),
                    Some(f.sheets[uf].symbols[*u].unit),
                    *u,
                ));
            }
            let mut tags = BTreeSet::new();
            if units.iter().any(|(uf, u)| {
                let x = &f.sheets[uf].symbols[*u];
                x.dnp || !x.on_board
            }) {
                tags.insert("dnp".to_owned());
            }
            comps_here.insert(
                ck.clone(),
                model::Component {
                    of: String::new(),
                    refdes: refdes.clone(),
                    footprint: None,
                    value: None,
                    parameters: BTreeMap::new(),
                    tags,
                    pins,
                },
            );
            comps.insert(
                ck.clone(),
                CompInfo {
                    file: lf.clone(),
                    lib_name: lead.lib_name.clone(),
                    lib_id: lead.lib_id.clone(),
                    properties,
                },
            );
            for o in occ_of[file.as_str()].iter().skip(1) {
                if let Some(i) = instance_at(lead, &o.kpath, &o.old, rinst)
                    && i.reference != refdes
                    && refdes_ok(&i.reference)
                {
                    overrides.push((o.instances.clone(), ck.clone(), i.reference.clone()));
                }
            }
        }
        let nodes = &node_of[file];
        let mut instances = BTreeMap::new();
        for (si, sh) in s.sheets.iter().enumerate() {
            let child = &f.sheets[&sh.file];
            let caliases: BTreeMap<String, Vec<String>> =
                child.bus_aliases.iter().cloned().collect();
            let mut ports = BTreeMap::new();
            for (pi, pin) in sh.pins.iter().enumerate() {
                let label = child
                    .labels
                    .iter()
                    .find(|l| l.kind == LabelKind::Hierarchical && l.text == pin.name);
                let Some(label) = label else {
                    notes.push(
                        Note::warning(
                            Code::ImportDropped,
                            file,
                            &format!("{}:{}", sh.name, pin.name),
                            &format!("a sheet pin {} has no hierarchical label for", sh.file),
                        )
                        .with("reason", "no_label"),
                    );
                    continue;
                };
                match bus_members(&label.text, &caliases) {
                    None => {
                        let g = b.sheet_pin_groups[&(si, pi)];
                        if let Some(to) = nodes.get(&g) {
                            ports.insert(
                                Key::new("port", format!("{}:{}", sh.file, pin.name)),
                                to.clone(),
                            );
                        }
                    }
                    Some(members) => {
                        // A bus pin: each member to the parent's net of
                        // that name.
                        for m in members {
                            let g = b
                                .labels
                                .iter()
                                .find(|(_, n)| n.contains(&m))
                                .map(|(g, _)| *g);
                            if let Some(to) = g.and_then(|g| nodes.get(&g)) {
                                ports.insert(
                                    Key::new("port", format!("{}:{m}", sh.file)),
                                    to.clone(),
                                );
                            }
                        }
                    }
                }
            }
            for (n, set) in &carries {
                if set.contains(&sh.file) {
                    ports.insert(carried_key(&sh.file, n), carried_to(file, n));
                }
            }
            instances.insert(
                instance_key(file, &sh.uuid),
                model::Instance {
                    of: block_key(&sh.file),
                    name: sh.name.clone(),
                    ports,
                    overrides: BTreeMap::new(),
                },
            );
        }
        let block = design.blocks.get_mut(&block_key(file)).expect("made above");
        block.components.extend(comps_here);
        block.instances.extend(instances);
    }
    for (instances, ck, r) in overrides {
        let Some((outer, rest)) = instances.split_first() else {
            continue;
        };
        let mut path: Vec<Key> = rest.to_vec();
        path.push(ck);
        if let Some(i) = design
            .blocks
            .get_mut(&block_key(&f.root))
            .and_then(|b| b.instances.get_mut(outer))
        {
            i.overrides.insert(path, r);
        }
    }
    // Each block's drawing: its file's sheet, each part where the file
    // draws it (a part's unit on another sheet is the engine's to place).
    for file in &files {
        let bk = block_key(file);
        let s = &f.sheets[file];
        let Some(block) = design.blocks.get_mut(&bk) else {
            continue;
        };
        let (size, (_, h)) = paper_of(s.paper.as_ref());
        // From KiCad's paper (y down from its top) to the drawing area (y
        // up from its lower left), by whole grid steps, so a part on
        // KiCad's 50 mil grid stays on ryueda's.
        let grid = ryusch::geom::GRID;
        let border = crate::schem::BORDER;
        let off = [
            border.div_euclid(grid) * grid + if border % grid == 0 { 0 } else { grid },
            (h - border - crate::schem::TITLE_BAND).div_euclid(grid) * grid,
        ];
        let mut d = model::Drawing {
            sheets: vec![(block.name.clone(), size.to_owned())],
            parts: BTreeMap::new(),
        };
        for (ck, unit, i) in placed.get(file).into_iter().flatten() {
            if !block.components.contains_key(ck) {
                continue;
            }
            let si = &s.symbols[*i];
            d.parts.insert(
                (ck.clone(), *unit),
                model::Drawn {
                    sheet: 0,
                    at: [si.at[0] - off[0], si.at[1] + off[1]],
                    matrix: matrix(si.angle, si.mirror),
                },
            );
        }
        block.drawing = Some(d);
    }
    Ok(Built {
        design,
        comps,
        notes,
        placed,
    })
}

/// ryueda's paper for a KiCad sheet's (`A4` unless it says), and its
/// width and height landscape: a size KiCad names by its ryueda name, a
/// user size the smallest that holds it.
pub fn paper_of(p: Option<&sch::Paper>) -> (&'static str, (i64, i64)) {
    use crate::project::{PaperSize, Sheet as Paper};
    let dims = |size: PaperSize| {
        Paper {
            size,
            ..Paper::default()
        }
        .size_nm()
    };
    let size = match p {
        None => PaperSize::A4,
        Some(sch::Paper::Named(n)) => match n.as_str() {
            "A3" => PaperSize::A3,
            "A2" => PaperSize::A2,
            "A1" => PaperSize::A1,
            "A0" => PaperSize::A0,
            "A" | "USLetter" | "USLegal" => PaperSize::AnsiA,
            "B" | "USLedger" => PaperSize::AnsiB,
            "C" => PaperSize::AnsiC,
            "D" => PaperSize::AnsiD,
            "E" => PaperSize::AnsiE,
            _ => PaperSize::A4,
        },
        Some(sch::Paper::User(w, h)) => {
            let (long, short) = ((*w).max(*h), (*w).min(*h));
            let mut all = PaperSize::ALL.to_vec();
            all.sort_by_key(|s| dims(*s).0);
            all.into_iter()
                .find(|s| {
                    let (a, b) = dims(*s);
                    a >= long && b >= short
                })
                .unwrap_or(PaperSize::A0)
        }
    };
    (size.as_str(), dims(size))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::import::model::{Import, LibCompSpec, SourceKind};
    use crate::kicad::Notes;

    pub(crate) const LIB: &str = r##"(lib_symbols
      (symbol "Device:R" (property "Reference" "R") (property "Value" "R")
        (symbol "R_0_1" (rectangle (start -1.016 -2.54) (end 1.016 2.54)))
        (symbol "R_1_1"
          (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
          (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2"))))
      (symbol "power:GND" (power) (property "Reference" "#PWR") (property "Value" "GND")
        (symbol "GND_1_1" (pin power_in line (at 0 0 270) (length 0) (hide yes) (name "GND") (number "1"))))
      (symbol "power:PWR_FLAG" (power) (property "Reference" "#FLG") (property "Value" "PWR_FLAG")
        (symbol "PWR_FLAG_0_1" (pin power_out line (at 0 0 90) (length 0) (name "pwr") (number "1")))))"##;

    pub(crate) fn res(r: &str, uuid: &str, x: f64, y: f64, paths: &[(&str, &str)]) -> String {
        let inst: String = paths
            .iter()
            .map(|(p, d)| format!("(path \"{p}\" (reference \"{d}\") (unit 1))"))
            .collect();
        format!(
            "(symbol (lib_id \"Device:R\") (at {x} {y} 0) (unit 1) (uuid \"{uuid}\") \
             (property \"Reference\" \"{r}\" (at 0 0 0)) (property \"Value\" \"10k\" (at 0 0 0)) \
             (instances (project \"demo\" {inst})))"
        )
    }

    /// `LIB` with a two-unit part: unit 1's pin 1 and unit 2's pin 2,
    /// each 3.81 mm above the symbol's origin.
    pub(crate) const LIB2: &str = r##"(lib_symbols
      (symbol "Device:Q2" (property "Reference" "U") (property "Value" "Q")
        (symbol "Q2_1_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "A") (number "1")))
        (symbol "Q2_2_1" (pin passive line (at 0 3.81 270) (length 1.27) (name "B") (number "2"))))
      (symbol "Device:R" (property "Reference" "R") (property "Value" "R")
        (symbol "R_1_1"
          (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
          (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2")))))"##;

    /// A unit of `Device:Q2`, as [`res`] places a resistor.
    pub(crate) fn unit(
        r: &str,
        uuid: &str,
        n: u32,
        x: f64,
        y: f64,
        paths: &[(&str, &str)],
    ) -> String {
        let inst: String = paths
            .iter()
            .map(|(p, d)| format!("(path \"{p}\" (reference \"{d}\") (unit {n}))"))
            .collect();
        format!(
            "(symbol (lib_id \"Device:Q2\") (at {x} {y} 0) (unit {n}) (uuid \"{uuid}\") \
             (property \"Reference\" \"{r}\" (at 0 0 0)) (property \"Value\" \"Q\" (at 0 0 0)) \
             (instances (project \"demo\" {inst})))"
        )
    }

    pub(crate) fn power(v: &str, uuid: &str, x: f64, y: f64) -> String {
        format!(
            "(symbol (lib_id \"power:{v}\") (at {x} {y} 0) (unit 1) (uuid \"{uuid}\") \
             (property \"Reference\" \"#PWR{uuid}\" (at 0 0 0)) (property \"Value\" \"{v}\" (at 0 0 0)))"
        )
    }

    pub(crate) fn files(sheets: &[(&str, String)]) -> Files {
        let mut out = Files {
            name: "demo".into(),
            root: sheets[0].0.to_owned(),
            sheets: BTreeMap::new(),
            symbols: BTreeMap::new(),
        };
        for (name, text) in sheets {
            let (s, _) = sch::read(text).unwrap();
            let mut notes = Notes::default();
            let items = s
                .lib_symbols
                .as_ref()
                .map(|n| super::super::symbol::embedded(n, &mut notes))
                .unwrap_or_default();
            out.symbols.insert(
                (*name).to_owned(),
                items
                    .into_iter()
                    .map(|((l, n), it)| {
                        let key = if l.is_empty() { n } else { format!("{l}:{n}") };
                        (key, it.unwrap())
                    })
                    .collect(),
            );
            out.sheets.insert((*name).to_owned(), s);
        }
        out
    }

    /// A root placing `chan` twice (A, B), R1 and R2, a GND symbol on
    /// R1's pin 2, a global SCL on R2's pin 1, and a PWR_FLAG; `chan`
    /// holds R10 (IN to GND, R11 under B) and R12 (on SCL, its pin 2 not
    /// connected; R13 under B).
    pub(crate) fn demo() -> Files {
        let root = format!(
            r#"(kicad_sch (version 20250114) (uuid "r") {LIB}
              {r1} {r2} {gnd} {flag}
              (wire (pts (xy 50 46.19) (xy 100 45)))
              (wire (pts (xy 70 53.81) (xy 100 65)))
              (global_label "SCL" (shape bidirectional) (at 70 46.19 0))
              (sheet (at 100 40) (size 20 10) (uuid "sa")
                (property "Sheetname" "A" (at 0 0 0)) (property "Sheetfile" "chan.kicad_sch" (at 0 0 0))
                (pin "IN" input (at 100 45 180)))
              (sheet (at 100 60) (size 20 10) (uuid "sb")
                (property "Sheetname" "B" (at 0 0 0)) (property "Sheetfile" "chan.kicad_sch" (at 0 0 0))
                (pin "IN" input (at 100 65 180))))"#,
            r1 = res("R1", "u1", 50.0, 50.0, &[("/r", "R1")]),
            r2 = res("R2", "u2", 70.0, 50.0, &[("/r", "R2")]),
            gnd = power("GND", "p1", 50.0, 53.81),
            flag = power("PWR_FLAG", "f1", 0.0, 0.0),
        );
        let chan = format!(
            r#"(kicad_sch (version 20250114) (uuid "c") {LIB}
              {r10} {r12} {gnd}
              (hierarchical_label "IN" (shape input) (at 20 16.19 0))
              (global_label "SCL" (shape bidirectional) (at 40 16.19 0))
              (no_connect (at 40 23.81)))"#,
            r10 = res(
                "R10",
                "u10",
                20.0,
                20.0,
                &[("/r/sa", "R10"), ("/r/sb", "R11")]
            ),
            r12 = res(
                "R12",
                "u12",
                40.0,
                20.0,
                &[("/r/sa", "R12"), ("/r/sb", "R13")]
            ),
            gnd = power("GND", "p2", 20.0, 23.81),
        );
        files(&[("demo.kicad_sch", root), ("chan.kicad_sch", chan)])
    }

    /// `b`'s design as an import, every component a 10k resistor.
    pub(crate) fn as_import(b: &Built) -> Import {
        let mut m = Import::new(SourceKind::Kicad);
        m.library
            .symbols
            .insert("Device R".into(), crate::symbol::tests::resistor());
        m.library.components.insert(
            "Device R".into(),
            LibCompSpec {
                symbol: "Device R".into(),
                footprints: Vec::new(),
                fields: crate::libcomp::tests::r_100k(),
            },
        );
        let mut d = b.design.clone();
        for block in d.blocks.values_mut() {
            for c in block.components.values_mut() {
                c.of = "Device R".into();
            }
        }
        m.design = Some(d);
        m
    }

    fn set(items: &[(&str, &str)]) -> BTreeSet<(String, String)> {
        items
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn a_sheet_file_placed_twice_is_one_block_placed_twice() {
        let b = build(&demo()).unwrap();
        let d = &b.design;
        assert_eq!(d.blocks.len(), 2);
        let root = &d.blocks[&d.root];
        assert_eq!(root.instances.len(), 2);
        let bi = root.instances.values().find(|i| i.name == "B").unwrap();
        let mut overrides: Vec<&str> = bi.overrides.values().map(String::as_str).collect();
        overrides.sort();
        assert_eq!(overrides, ["R11", "R13"]);
        let chan = &d.blocks[&bi.of];
        assert!(
            chan.ports
                .values()
                .any(|p| p.name == "IN" && p.direction == Direction::In)
        );
        assert!(
            chan.ports.values().any(|p| p.name == "SCL"),
            "SCL carried into chan"
        );
        assert_eq!(d.rails, ["GND".to_owned()].into());
        assert!(
            b.notes
                .iter()
                .any(|n| n.0.error.details["reason"] == "power_flag")
        );
        // R12's pin 2 is marked not connected.
        let r12 = chan
            .components
            .values()
            .find(|c| c.refdes == "R12")
            .unwrap();
        assert_eq!(r12.pins["2"], To::Nc);
    }

    #[test]
    fn the_demo_flattens_to_kicads_nets() {
        let b = build(&demo()).unwrap();
        let m = as_import(&b);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        crate::project::tests::manifest(&root, crate::project::ProjectKind::Design, &[]);
        let mut s = crate::session::Session::open(&root).unwrap();
        let name = crate::id::Id::parse("demo", "import").unwrap();
        let p = crate::import::write::plan(&s, &name, &m, &Default::default()).unwrap();
        crate::write::commit(&mut s, "t", p.writes).unwrap();
        let design = crate::import::ident::derived("demo", "design", "demo");
        let nl = crate::netlist::flatten(s.project(), &design).unwrap();
        let want: BTreeSet<_> = [
            set(&[("R1", "1"), ("R10", "1")]),
            set(&[("R1", "2"), ("R10", "2"), ("R11", "2")]),
            set(&[("R2", "2"), ("R11", "1")]),
            set(&[("R2", "1"), ("R12", "1"), ("R13", "1")]),
        ]
        .into();
        assert_eq!(crate::import::write::tests::pin_sets(&nl), want);
    }

    #[test]
    fn a_cycle_of_sheets_is_refused() {
        let a = r#"(kicad_sch (version 20250114) (uuid "r")
          (sheet (at 0 0) (size 1 1) (uuid "s") (property "Sheetname" "x" (at 0 0 0)) (property "Sheetfile" "b.kicad_sch" (at 0 0 0))))"#;
        let b = r#"(kicad_sch (version 20250114) (uuid "b")
          (sheet (at 0 0) (size 1 1) (uuid "t") (property "Sheetname" "y" (at 0 0 0)) (property "Sheetfile" "a.kicad_sch" (at 0 0 0))))"#;
        let f = files(&[("a.kicad_sch", a.into()), ("b.kicad_sch", b.into())]);
        assert_eq!(build(&f).err().unwrap().code, Code::BlockCycle);
    }

    #[test]
    fn kicad_6_designators_come_from_the_root() {
        let root = format!(
            r#"(kicad_sch (version 20211123) (uuid "r") {LIB}
              (symbol (lib_id "Device:R") (at 0 0 0) (unit 1) (uuid "u1")
                (property "Reference" "R?" (id 0) (at 0 0 0)) (property "Value" "R" (id 1) (at 0 0 0)))
              (symbol_instances (path "/u1" (reference "R7") (unit 1) (value "4k7") (footprint "R:R_0402"))))"#
        );
        let b = build(&files(&[("demo.kicad_sch", root)])).unwrap();
        let root = &b.design.blocks[&b.design.root];
        let c = root.components.values().next().unwrap();
        assert_eq!(c.refdes, "R7");
        let info = b.comps.values().next().unwrap();
        assert!(info.properties.contains(&("Value".into(), "4k7".into())));
        assert!(
            info.properties
                .contains(&("Footprint".into(), "R:R_0402".into()))
        );
    }

    #[test]
    fn a_hidden_power_input_joins_its_rail() {
        let lib = r##"(lib_symbols
          (symbol "X:U" (property "Reference" "U")
            (symbol "U_1_1"
              (pin input line (at 0 0 0) (length 2.54) (name "A") (number "1"))
              (pin power_in line (at 0 5 0) (length 2.54) (hide yes) (name "VCC") (number "2")))))"##;
        let root = format!(
            r#"(kicad_sch (version 20250114) (uuid "r") {lib}
              (symbol (lib_id "X:U") (at 0 0 0) (unit 1) (uuid "u1")
                (property "Reference" "U1" (at 0 0 0)) (property "Value" "U" (at 0 0 0))
                (instances (project "demo" (path "/r" (reference "U1") (unit 1))))))"#
        );
        let b = build(&files(&[("demo.kicad_sch", root)])).unwrap();
        let c = b.design.blocks[&b.design.root]
            .components
            .values()
            .next()
            .unwrap();
        assert_eq!(c.pins["2"], To::Rail("VCC".into()));
        assert!(
            b.notes
                .iter()
                .any(|n| n.0.error.code == Code::ImportImplicitPower)
        );
    }

    #[test]
    fn a_parts_units_on_two_sheets_are_one_part() {
        let lib = r##"(lib_symbols
          (symbol "X:Q" (property "Reference" "U")
            (symbol "Q_1_1" (pin input line (at 0 0 0) (length 2.54) (name "A") (number "1")))
            (symbol "Q_2_1" (pin input line (at 0 0 0) (length 2.54) (name "B") (number "2")))))"##;
        let unit = |u: u32, uuid: &str, path: &str| {
            format!(
                "(symbol (lib_id \"X:Q\") (at 0 0 0) (unit {u}) (uuid \"{uuid}\") \
                 (property \"Reference\" \"U1\" (at 0 0 0)) (property \"Value\" \"Q\" (at 0 0 0)) \
                 (instances (project \"demo\" (path \"{path}\" (reference \"U1\") (unit {u})))))"
            )
        };
        let lib = LIB.replace(
            "(lib_symbols",
            &format!("(lib_symbols {}", &lib["(lib_symbols".len()..lib.len() - 1]),
        );
        let root = format!(
            r#"(kicad_sch (version 20250114) (uuid "r") {lib} {u1} {r1}
              (wire (pts (xy 0 0) (xy 30 46.19)))
              (sheet (at 100 40) (size 20 10) (uuid "sp")
                (property "Sheetname" "P" (at 0 0 0)) (property "Sheetfile" "p.kicad_sch" (at 0 0 0))))"#,
            u1 = unit(1, "a1", "/r"),
            r1 = res("R1", "u1", 30.0, 50.0, &[("/r", "R1")]),
        );
        let child = format!(
            r#"(kicad_sch (version 20250114) (uuid "c") {lib} {u2} {r2}
              (wire (pts (xy 0 0) (xy 30 46.19))))"#,
            u2 = unit(2, "a2", "/r/sp"),
            r2 = res("R2", "u2", 30.0, 50.0, &[("/r/sp", "R2")]),
        );
        let b = build(&files(&[("demo.kicad_sch", root), ("p.kicad_sch", child)])).unwrap();
        let root = &b.design.blocks[&b.design.root];
        let u1: Vec<_> = root
            .components
            .values()
            .filter(|c| c.refdes == "U1")
            .collect();
        assert_eq!(u1.len(), 1);
        assert_eq!(u1[0].pins.len(), 2);
        let child = &b.design.blocks[&Key::new("block", "p.kicad_sch")];
        assert!(child.components.values().all(|c| c.refdes != "U1"));
        assert!(
            child.ports.values().any(|p| p.name == "U1.2"),
            "{:?}",
            child.ports
        );
    }

    #[test]
    fn the_demo_is_laid_out_where_kicad_drew_it() {
        let b = build(&demo()).unwrap();
        let m = as_import(&b);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        crate::project::tests::manifest(&root, crate::project::ProjectKind::Design, &[]);
        let mut s = crate::session::Session::open(&root).unwrap();
        let name = crate::id::Id::parse("demo", "import").unwrap();
        let p = crate::import::write::plan(&s, &name, &m, &Default::default()).unwrap();
        assert!(
            p.notes
                .iter()
                .all(|n| n.0.error.code != Code::ImportPartMoved),
            "{:?}",
            p.notes
        );
        crate::write::commit(&mut s, "t", p.writes).unwrap();
        let rb = crate::import::ident::derived("demo", "block", "/");
        let text = std::fs::read(root.join(crate::schem::layout_path(&rb))).unwrap();
        let l = crate::schem::read_layout(&text, "layout.json").unwrap();
        let r1 = crate::import::ident::derived("demo", "component", "demo.kicad_sch:u1");
        let r2 = crate::import::ident::derived("demo", "component", "demo.kicad_sch:u2");
        let (a, c) = (&l.placed[r1.as_str()], &l.placed[r2.as_str()]);
        // KiCad draws R2 20 mm right of R1, level with it (the demo's
        // places are off the 50 mil grid: each snaps to it).
        let snap = crate::import::seed::snap;
        assert_eq!(c.at[1], a.at[1]);
        // R1 at (50, 50) mm on A4: x less 10.16 mm, y up from the area's
        // lower left, on whole grid steps.
        assert_eq!(a.at[0], snap(50_000_000 - 10_160_000));
        assert_eq!(c.at[0], snap(70_000_000 - 10_160_000));
        // Fresh: no seed written; the block is laid out from nothing when
        // first shown (ryueda 11.B, the owner's choice).
        let dir2 = tempfile::tempdir().unwrap();
        let root2 = dir2.path().join("p");
        crate::project::tests::manifest(&root2, crate::project::ProjectKind::Design, &[]);
        let s2 = crate::session::Session::open(&root2).unwrap();
        let opts = crate::import::record::Options {
            layout: crate::import::record::Layout::Fresh,
            ..Default::default()
        };
        let p2 = crate::import::write::plan(&s2, &name, &m, &opts).unwrap();
        let path = crate::schem::layout_path(&rb);
        assert!(p2.writes.0.iter().all(|(x, _)| *x != path));
    }

    #[test]
    fn bus_members_expand() {
        let none = BTreeMap::new();
        assert_eq!(
            bus_members("D[0..3]", &none).unwrap(),
            ["D0", "D1", "D2", "D3"]
        );
        assert_eq!(bus_members("{SDA SCL}", &none).unwrap(), ["SDA", "SCL"]);
        assert_eq!(
            bus_members("I2C{SDA SCL}", &none).unwrap(),
            ["I2C.SDA", "I2C.SCL"]
        );
        assert!(bus_members("SDA", &none).is_none());
    }

    #[test]
    fn a_units_pin_on_a_global_is_carried_to_its_parts_home() {
        // The root places sheets A and B. A holds U1's unit 1 (its home,
        // the lowest unit); B holds unit 2, whose pin 2 is on global label
        // G, which only B and the root name (osm-l-bmc-som's U2, #1354).
        let root = format!(
            r#"(kicad_sch (version 20250114) (uuid "r") {LIB2} {r9}
              (global_label "G" (shape bidirectional) (at 0 3.81 0))
              (sheet (at 100 40) (size 20 10) (uuid "sa")
                (property "Sheetname" "A" (at 0 0 0)) (property "Sheetfile" "a.kicad_sch" (at 0 0 0)))
              (sheet (at 100 60) (size 20 10) (uuid "sb")
                (property "Sheetname" "B" (at 0 0 0)) (property "Sheetfile" "b.kicad_sch" (at 0 0 0))))"#,
            r9 = res("R9", "u9", 0.0, 0.0, &[("/r", "R9")])
        );
        let a = format!(
            r#"(kicad_sch (version 20250114) (uuid "a") {LIB2} {u1})"#,
            u1 = unit("U1", "q1", 1, 50.0, 50.0, &[("/r/sa", "U1")])
        );
        let b = format!(
            r#"(kicad_sch (version 20250114) (uuid "b") {LIB2} {u1}
              (global_label "G" (shape bidirectional) (at 80 46.19 0)))"#,
            u1 = unit("U1", "q2", 2, 80.0, 50.0, &[("/r/sb", "U1")])
        );
        let f = files(&[
            ("demo.kicad_sch", root),
            ("a.kicad_sch", a),
            ("b.kicad_sch", b),
        ]);
        let built = build(&f).unwrap();
        let blk = &built.design.blocks[&Key::new("block", "a.kicad_sch")];
        assert!(
            blk.ports
                .contains_key(&Key::new("port", "a.kicad_sch:carried:G")),
            "{:?}",
            blk.ports.keys()
        );
        // Every port a component's pin names is its block's.
        for (bk, blk) in &built.design.blocks {
            for c in blk.components.values() {
                for t in c.pins.values() {
                    if let To::Port(k) = t {
                        assert!(blk.ports.contains_key(k), "{bk:?}: {k:?}");
                    }
                }
            }
        }
    }
}
