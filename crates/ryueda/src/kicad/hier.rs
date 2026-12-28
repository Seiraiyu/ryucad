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
    /// Each group's ports' names (hierarchical labels and bus members).
    ports: BTreeMap<usize, BTreeSet<String>>,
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

/// The most members a KiCad bus range may have: the import's reading
/// before plan 18.C (`|a - b| <= 1024`), past ryueda's native
/// [`crate::busname::MAX`], so no KiCad project imports differently.
const KICAD_MAX: usize = 1025;

/// A bus label's members, read as `ryueda::busname` reads them with
/// KiCad's range limit.
pub(crate) fn bus_members(
    text: &str,
    aliases: &BTreeMap<String, Vec<String>>,
) -> Option<Vec<String>> {
    crate::busname::members_up_to(text, aliases, KICAD_MAX)
}

use crate::busname::member_local;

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
/// Every sheet's bus aliases, as one table: KiCad resolves an alias a
/// sheet uses wherever in the schematic it is declared (osm-l-bmc-som
/// declares `I2C` in its root and uses it in its children). The first
/// file by path declaring a name wins.
fn aliases_of(f: &Files) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    for s in f.sheets.values() {
        for (name, members) in &s.bus_aliases {
            out.entry(name.clone()).or_insert_with(|| members.clone());
        }
    }
    out
}

/// The buses of a sheet: each bus sheet pin's bus, as a number shared by
/// the pins one bus joins. Bus lines join where an end of one lies on
/// the other, a bus pin where it lies on a line, and bus labels of one
/// name join their lines (KiCad joins a bus's members by name along it).
fn bus_groups(
    s: &Sheet,
    aliases: &BTreeMap<String, Vec<String>>,
) -> BTreeMap<(usize, usize), usize> {
    fn on(p: [i64; 2], a: [i64; 2], b: [i64; 2]) -> bool {
        let cross = i128::from(b[0] - a[0]) * i128::from(p[1] - a[1])
            - i128::from(b[1] - a[1]) * i128::from(p[0] - a[0]);
        cross == 0
            && (a[0].min(b[0])..=a[0].max(b[0])).contains(&p[0])
            && (a[1].min(b[1])..=a[1].max(b[1])).contains(&p[1])
    }
    fn find(up: &mut [usize], mut i: usize) -> usize {
        while up[i] != i {
            up[i] = up[up[i]];
            i = up[i];
        }
        i
    }
    let lines = &s.buses;
    let pins: Vec<((usize, usize), [i64; 2])> = s
        .sheets
        .iter()
        .enumerate()
        .flat_map(|(si, sh)| {
            sh.pins
                .iter()
                .enumerate()
                .filter(|(_, p)| bus_members(&p.name, aliases).is_some())
                .map(move |(pi, p)| ((si, pi), p.at))
        })
        .collect();
    let n = lines.len();
    let mut up: Vec<usize> = (0..n + pins.len()).collect();
    let join = |up: &mut Vec<usize>, a: usize, b: usize| {
        let (a, b) = (find(up, a), find(up, b));
        if a != b {
            up[a.max(b)] = a.min(b);
        }
    };
    for i in 0..n {
        for j in i + 1..n {
            let (a, b) = (&lines[i].pts, &lines[j].pts);
            if a.iter().any(|&p| on(p, b[0], b[1])) || b.iter().any(|&p| on(p, a[0], a[1])) {
                join(&mut up, i, j);
            }
        }
    }
    for (k, (_, at)) in pins.iter().enumerate() {
        for (i, l) in lines.iter().enumerate() {
            if on(*at, l.pts[0], l.pts[1]) {
                join(&mut up, n + k, i);
            }
        }
    }
    let mut by_name: BTreeMap<&str, usize> = BTreeMap::new();
    for l in &s.labels {
        if l.kind == LabelKind::Global || bus_members(&l.text, aliases).is_none() {
            continue;
        }
        if let Some(i) = lines.iter().position(|x| on(l.at, x.pts[0], x.pts[1])) {
            match by_name.get(l.text.as_str()) {
                Some(&j) => join(&mut up, i, j),
                None => {
                    by_name.insert(&l.text, i);
                }
            }
        }
    }
    pins.iter()
        .enumerate()
        .map(|(k, (key, _))| (*key, find(&mut up, n + k)))
        .collect()
}

/// Block `bk`'s (of `file`) hierarchical bus label `text`, its members'
/// ports `members`, made one bus port where it can be (plan 18.C): the
/// members are its ports only, named apart from its nets, each in order,
/// and every instance of it maps each member to a net. Then the child's
/// members are nets of a bus, its port that bus's, and each instance
/// maps it to a bus of the parent's member nets: a bus over the same nets
/// already, else a new one. The netlist is the same: a bus port joins
/// member by member, in order.
fn bus_port(
    design: &mut model::Design,
    bk: &Key,
    file: &str,
    text: &str,
    members: &[String],
    dir: Direction,
) {
    let port_of = |m: &str| Key::new("port", format!("{file}:{m}"));
    let unique: BTreeSet<&String> = members.iter().collect();
    if members.len() < 2 || unique.len() != members.len() {
        return;
    }
    let Some(child) = design.blocks.get(bk) else {
        return;
    };
    let bus_key = Key::new("port", format!("{file}:{text}"));
    if members.iter().any(|m| m == text)
        || child.ports.contains_key(&bus_key)
        || members
            .iter()
            .any(|m| !child.ports.contains_key(&port_of(m)))
        || child.nets.values().any(|n| unique.contains(&n.name))
    {
        return;
    }
    // Every instance maps every member to a net of its block.
    let mut uses: Vec<(Key, Key, Vec<Key>)> = Vec::new();
    for (pk, pb) in &design.blocks {
        for (ik, i) in &pb.instances {
            if &i.of != bk {
                continue;
            }
            let mut nets = Vec::new();
            for m in members {
                match i.ports.get(&port_of(m)) {
                    Some(To::Net(n)) if !nets.contains(n) => nets.push(n.clone()),
                    _ => return,
                }
            }
            uses.push((pk.clone(), ik.clone(), nets));
        }
    }
    if uses.is_empty() {
        return;
    }
    let child = design.blocks.get_mut(bk).expect("found above");
    let mut nets = Vec::new();
    let mut to: BTreeMap<Key, To> = BTreeMap::new();
    for m in members {
        let pk = port_of(m);
        child.ports.remove(&pk);
        let nk = Key::new("net", format!("{file}:bus_port:{m}"));
        child.nets.insert(
            nk.clone(),
            model::Net {
                name: m.clone(),
                ..Default::default()
            },
        );
        to.insert(pk, To::Net(nk.clone()));
        nets.push(nk);
    }
    let swap = |t: &mut To| {
        if let To::Port(k) = t
            && let Some(n) = to.get(k)
        {
            *t = n.clone();
        }
    };
    for c in child.components.values_mut() {
        c.pins.values_mut().for_each(swap);
    }
    for i in child.instances.values_mut() {
        i.ports.values_mut().for_each(swap);
    }
    let name = crate::busname::base(text).to_owned();
    let name = if name.is_empty() {
        text.to_owned()
    } else {
        name
    };
    let bus = Key::new("bus", format!("{file}:bus_port:{text}"));
    child.buses.insert(
        bus.clone(),
        model::Bus {
            name: name.clone(),
            nets,
        },
    );
    child.ports.insert(
        bus_key.clone(),
        model::Port {
            name: text.to_owned(),
            direction: dir,
            bus: Some(bus),
        },
    );
    for (pk, ik, nets) in uses {
        let pb = design.blocks.get_mut(&pk).expect("found above");
        let found = pb
            .buses
            .iter()
            .find(|(_, b)| b.nets == nets)
            .map(|(k, _)| k.clone());
        let bus = match found {
            Some(k) => k,
            None => {
                let k = Key::new("bus", format!("{}:{}:{text}", pk.key, ik.key));
                let mut named = name.clone();
                let mut n = 2;
                while pb.buses.values().any(|b| b.name == named) {
                    named = format!("{name}_{n}");
                    n += 1;
                }
                pb.buses.insert(k.clone(), model::Bus { name: named, nets });
                k
            }
        };
        let i = pb.instances.get_mut(&ik).expect("found above");
        for m in members {
            i.ports.remove(&port_of(m));
        }
        i.ports.insert(bus_key.clone(), To::Bus(bus));
    }
}

fn instance_key(file: &str, uuid: &str) -> Key {
    Key::new("instance", format!("{file}:{uuid}"))
}

/// Builds the design.
pub fn build(f: &Files) -> Result<Built> {
    let mut notes: Vec<Note> = Vec::new();
    let all_aliases = aliases_of(f);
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
    // Ports whose group holds a part's pin from another sheet: (file,
    // port, the carried name its group now takes).
    let mut converted: Vec<(String, String, String)> = Vec::new();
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
                // A pin of type not-connected joins nothing, as KiCad
                // keeps it (osm-l-bmc-som's flash RFU pins, hidden and
                // stacked, each its own net in KiCad's netlist).
                if p.ty == PinType::NoConnect {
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
        let aliases = &all_aliases;
        // A global bus label's members are global nets likewise
        // (osm-l-bmc-som's BOOT_SEL[0..1]).
        let mut bus_ports: BTreeSet<String> = BTreeSet::new();
        let mut bus_globals: BTreeSet<String> = BTreeSet::new();
        for l in &s.labels {
            match (l.kind, bus_members(&l.text, aliases)) {
                (LabelKind::Hierarchical, Some(m)) => bus_ports.extend(m),
                (LabelKind::Global, Some(m)) => bus_globals.extend(m),
                _ => {}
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
                    if bus_globals.contains(&l.text) {
                        globals.entry(g).or_default().insert(l.text.clone());
                    }
                }
                LabelKind::Hierarchical => {
                    if bus_members(&l.text, aliases).is_none() {
                        ports.entry(g).or_default().insert(l.text.clone());
                        labels.entry(g).or_default().insert(l.text.clone());
                    }
                }
                LabelKind::Global => {
                    if bus_members(&l.text, aliases).is_none() {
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
            // A part's pin from another sheet on a port's net: the net is
            // carried by the pin's name instead, and the port's net in the
            // parent joins it (below), so the pin, the port's pins here
            // and the parent's all meet (osm-l-bmc-som's U2 on MEM_A).
            // Two or more ports on one net and no such pin: carried by the
            // first port's name, each port's parent net joining it, as
            // KiCad joins two labels on one wire (osm-l-bmc-som's
            // JTAG_{IN}.TDO and JTAG_{OUT}.TDO, #1384). Only for a sheet
            // placed once (a carried name is the design's, so it would join
            // the placements), and never under a global label's name.
            let many_ports = ports.get(&g).is_some_and(|p| p.len() > 1);
            let r = match (first(&carried), r) {
                (Some(c), Res::Port(_)) => {
                    for p in &ports[&g] {
                        converted.push((file.clone(), p.clone(), c.clone()));
                    }
                    Res::Carried(c)
                }
                // A port on a power net: the rail is carried up through
                // it, so the parent's net the port meets is that rail too
                // (KiCad joins them; Altium's boards do: MiroCard's V_IN+
                // on VSRC).
                (_, Res::Rail(n)) => {
                    for p in ports.get(&g).into_iter().flatten() {
                        converted.push((file.clone(), p.clone(), format!("{RAIL}{n}")));
                    }
                    Res::Rail(n)
                }
                (None, Res::Port(n))
                    if many_ports
                        && occ_of[file.as_str()].len() == 1
                        && !f.sheets.values().any(|s| {
                            s.labels
                                .iter()
                                .any(|l| l.kind == LabelKind::Global && l.text == n)
                        }) =>
                {
                    for p in &ports[&g] {
                        converted.push((file.clone(), p.clone(), n.clone()));
                    }
                    Res::Carried(n)
                }
                (_, r) => r,
            };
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
                ports,
            },
        );
    }

    // The parents of a port carried by name: the group its sheet pin is
    // in takes the name too (a port there passes it up again), and a bus
    // member's, the bus's member of that name (`bus_carried`). A group
    // already a rail or another carried net keeps it, and the pin is
    // joined to its own sheet's net only.
    let mut bus_carried: BTreeMap<(String, usize, String), String> = BTreeMap::new();
    let mut also_carry: Vec<(String, String)> = Vec::new();
    // Carried names that meet are one (two split parts' pins on one bus,
    // osm-l-bmc-som's U2 and U19), and one meeting a rail is that rail
    // (`RAIL` before its name): each name's representative.
    const RAIL: char = '\u{1}';
    let mut same: BTreeMap<String, String> = BTreeMap::new();
    fn canon(same: &BTreeMap<String, String>, n: &str) -> String {
        let mut n = n.to_owned();
        while let Some(up) = same.get(&n) {
            n = up.clone();
        }
        n
    }
    // `a` joins `b`'s name, a rail's winning either way.
    let join = |same: &mut BTreeMap<String, String>, a: &str, b: &str| {
        let (a, b) = (canon(same, a), canon(same, b));
        if a == b {
            return;
        }
        if a.starts_with(RAIL) && !b.starts_with(RAIL) {
            same.insert(b, a);
        } else {
            same.insert(a, b);
        }
    };
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    while let Some((cf, port, c)) = converted.pop() {
        if !seen.insert((cf.clone(), port.clone())) {
            continue;
        }
        for file in &files {
            let s = &f.sheets[file];
            let buses = bus_groups(s, &all_aliases);
            let b = blocks.get_mut(file).expect("every file joined");
            let mut groups: Vec<usize> = Vec::new();
            for (si, sh) in s.sheets.iter().enumerate() {
                if sh.file != cf {
                    continue;
                }
                for (pi, pin) in sh.pins.iter().enumerate() {
                    if pin.name == port {
                        groups.push(b.sheet_pin_groups[&(si, pi)]);
                        continue;
                    }
                    let Some(members) = bus_members(&pin.name, &all_aliases) else {
                        continue;
                    };
                    if !members.contains(&port) {
                        continue;
                    }
                    let local = member_local(&pin.name, &port).to_owned();
                    let Some(&bg) = buses.get(&(si, pi)) else {
                        continue;
                    };
                    match bus_carried.get(&(file.clone(), bg, local.clone())) {
                        Some(e) => join(&mut same, &c, e),
                        None => {
                            bus_carried.insert((file.clone(), bg, local.clone()), c.clone());
                        }
                    }
                    also_carry.push((c.clone(), file.clone()));
                    // The member's other names on this bus: labels of
                    // them join, and a port of them passes it up.
                    for (&(sj, pj), &g2) in &buses {
                        if g2 != bg {
                            continue;
                        }
                        let other = &s.sheets[sj].pins[pj].name;
                        for m in bus_members(other, &all_aliases).unwrap_or_default() {
                            if member_local(other, &m) != local {
                                continue;
                            }
                            for (lg, names) in &b.labels {
                                if names.contains(&m) {
                                    groups.push(*lg);
                                }
                            }
                            for (pg, names) in &b.ports {
                                if names.contains(&m) {
                                    groups.push(*pg);
                                }
                            }
                            // A hierarchical bus label's member here is a
                            // port with no group: it passes the name up.
                            if s.labels.iter().any(|l| {
                                l.kind == LabelKind::Hierarchical
                                    && bus_members(&l.text, &all_aliases)
                                        .is_some_and(|x| x.contains(&m))
                            }) {
                                converted.push((file.clone(), m.clone(), c.clone()));
                            }
                        }
                    }
                }
            }
            for g in groups {
                match b.res.get(&g).cloned() {
                    Some(Res::Local) | None => {
                        b.res.insert(g, Res::Carried(c.clone()));
                    }
                    Some(Res::Port(_)) => {
                        for p in b.ports.get(&g).into_iter().flatten() {
                            converted.push((file.clone(), p.clone(), c.clone()));
                        }
                        b.res.insert(g, Res::Carried(c.clone()));
                    }
                    Some(Res::Carried(n)) => join(&mut same, &c, &n),
                    Some(Res::Rail(n)) => join(&mut same, &c, &format!("{RAIL}{n}")),
                }
            }
        }
    }
    // Every carried name its representative: a rail's, that rail. A rail
    // carried up a port to another rail is that one, everywhere (titan's
    // regulator: its VOUT through the sheet entry on 3.3V; the board's
    // one net), said once a pair.
    let mut merged: BTreeSet<(String, String)> = BTreeSet::new();
    for b in blocks.values_mut() {
        for r in b.res.values_mut() {
            match r {
                Res::Carried(n) => {
                    let k = canon(&same, n);
                    *r = match k.strip_prefix(RAIL) {
                        Some(rail) => Res::Rail(rail.to_owned()),
                        None => Res::Carried(k),
                    };
                }
                Res::Rail(n) => {
                    let k = canon(&same, &format!("{RAIL}{n}"));
                    if let Some(rail) = k.strip_prefix(RAIL)
                        && rail != n
                    {
                        merged.insert((n.clone(), rail.to_owned()));
                        *r = Res::Rail(rail.to_owned());
                    }
                }
                _ => {}
            }
        }
    }
    for (from, to) in merged {
        notes.push(
            Note::warning(
                Code::ImportDropped,
                &f.root,
                &format!("{from} + {to}"),
                &format!("two power nets joined through a sheet's port: {to} takes {from}'s pins"),
            )
            .with("reason", "rails_joined"),
        );
    }
    for v in bus_carried.values_mut() {
        *v = canon(&same, v);
    }
    let also_carry: Vec<(String, String)> = also_carry
        .into_iter()
        .map(|(c, file)| (canon(&same, &c), file))
        .filter(|(c, _)| !c.starts_with(RAIL))
        .collect();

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
    for (c, file) in &also_carry {
        carries.entry(c.clone()).or_default().insert(file.clone());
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
    // Each file's bus members between sheet pins that no label names, by
    // the bus's group and the member.
    #[allow(clippy::type_complexity)]
    let mut bus_of: BTreeMap<
        String,
        (
            BTreeMap<(usize, usize), usize>,
            BTreeMap<(usize, String), To>,
        ),
    > = BTreeMap::new();
    let mut design = model::Design {
        name: f.name.clone(),
        root: block_key(&f.root),
        blocks: BTreeMap::new(),
        rails: rail_names.clone(),
        classes: BTreeMap::new(),
        harnesses: Default::default(),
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
            properties: if *file == f.root {
                s.title.clone()
            } else {
                BTreeMap::new()
            },
            ..Default::default()
        };
        let aliases = &all_aliases;
        for l in &s.labels {
            if l.kind != LabelKind::Hierarchical {
                continue;
            }
            let members = bus_members(&l.text, aliases).unwrap_or_else(|| vec![l.text.clone()]);
            for m in members {
                block
                    .ports
                    .entry(Key::new("port", format!("{file}:{m}")))
                    .or_insert(model::Port {
                        bus: None,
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
                        bus: None,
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
        let mut sheet_pins_in: BTreeMap<usize, usize> = BTreeMap::new();
        for g in b.sheet_pin_groups.values() {
            *sheet_pins_in.entry(*g).or_default() += 1;
        }
        let sheet_groups: BTreeSet<usize> = sheet_pins_in.keys().copied().collect();
        let mut nodes = BTreeMap::new();
        for (g, r) in &b.res {
            let to = match r {
                Res::Rail(n) => To::Rail(n.clone()),
                Res::Carried(n) => carried_to(file, n),
                Res::Port(n) => To::Port(Key::new("port", format!("{file}:{n}"))),
                Res::Local => {
                    let pins = group_pins.get(g).map_or(&[][..], Vec::as_slice);
                    // Two sheet pins wired together join, as two pins do.
                    let joins = pins.len() >= 2
                        || sheet_pins_in.get(g).is_some_and(|&n| n >= 2)
                        || (!pins.is_empty()
                            && (b.labels.contains_key(g) || sheet_groups.contains(g)))
                        || (pins.is_empty()
                            && sheet_groups.contains(g)
                            && b.labels.contains_key(g));
                    if !joins {
                        continue;
                    }
                    // The group's sheet pins, `<sheet uuid>/<pin>`, and their
                    // names: what keys and names a net of sheet pins alone.
                    let sheet_pins: BTreeSet<(String, &str)> = b
                        .sheet_pin_groups
                        .iter()
                        .filter(|(_, x)| *x == g)
                        .map(|(&(si, pi), _)| {
                            let (sh, pin) = (&s.sheets[si], &s.sheets[si].pins[pi]);
                            (format!("{}/{}", sh.uuid, pin.name), pin.name.as_str())
                        })
                        .collect();
                    let key = pins
                        .iter()
                        .map(|&i| {
                            let p = &b.pins[i];
                            format!("{}/{}", s.symbols[p.symbol].uuid, p.number)
                        })
                        .min()
                        .or_else(|| b.labels.get(g).and_then(|x| x.iter().next().cloned()))
                        .or_else(|| sheet_pins.first().map(|(k, _)| k.clone()))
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
                        .or_else(|| sheet_pins.iter().map(|(_, n)| (*n).to_owned()).min())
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
            let Some(members) = bus_members(&l.text, aliases) else {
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
        // A bus joining sheet pins joins their members by name, as KiCad
        // joins them, though no label names a member (osm-l-bmc-som's
        // `I2C_3V3_2{I2C}` between two sheets): a member a label names is
        // that label's net, one a hierarchical bus label names that port,
        // else a net of the bus's own, keyed by its first sheet pin.
        let buses = bus_groups(s, aliases);
        // Each bus's members by their name in their group: KiCad joins
        // `I2C_I3C_1V8_12{I3C}` and `OSM_I2C_B{I2C}` on one bus SCL to SCL.
        // Each with the full names met, and its first pin.
        let mut met: BTreeMap<(usize, String), (Vec<String>, String)> = BTreeMap::new();
        for (si, sh) in s.sheets.iter().enumerate() {
            for (pi, pin) in sh.pins.iter().enumerate() {
                let (Some(members), Some(&g)) =
                    (bus_members(&pin.name, aliases), buses.get(&(si, pi)))
                else {
                    continue;
                };
                for m in members {
                    let e = met
                        .entry((g, member_local(&pin.name, &m).to_owned()))
                        .or_insert_with(|| (Vec::new(), format!("{}/{}", sh.uuid, pin.name)));
                    if !e.0.contains(&m) {
                        e.0.push(m);
                    }
                }
            }
        }
        // A member a label names is that label's net; one a hierarchical
        // bus label names is that port; else a net of the bus's own.
        let mut bus_nets: BTreeMap<(usize, String), To> = BTreeMap::new();
        for ((g, local), (fulls, first)) in met {
            let labelled = fulls.iter().find_map(|m| {
                let (lg, _) = b.labels.iter().find(|(_, n)| n.contains(m))?;
                nodes.get(lg).cloned()
            });
            let port = fulls
                .iter()
                .map(|m| Key::new("port", format!("{file}:{m}")))
                .find(|p| block.ports.contains_key(p));
            let carried = bus_carried.get(&(file.clone(), g, local.clone()));
            let to = match (labelled, port) {
                _ if carried.is_some() => {
                    let c = carried.expect("some");
                    match c.strip_prefix(RAIL) {
                        Some(rail) => To::Rail(rail.to_owned()),
                        None => carried_to(file, c),
                    }
                }
                (Some(t), _) => t,
                (None, Some(p)) => To::Port(p),
                (None, None) => {
                    let k = Key::new("net", format!("{file}:{first}:{local}"));
                    block.nets.insert(
                        k.clone(),
                        model::Net {
                            name: fulls[0].clone(),
                            ..Default::default()
                        },
                    );
                    To::Net(k)
                }
            };
            bus_nets.insert((g, local), to);
        }
        bus_of.insert(file.clone(), (buses, bus_nets));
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
                match bus_members(&label.text, &all_aliases) {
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
                        let (buses, bus_nets) = &bus_of[file];
                        let bus = buses.get(&(si, pi));
                        for m in members {
                            let g = b
                                .labels
                                .iter()
                                .find(|(_, n)| n.contains(&m))
                                .map(|(g, _)| *g);
                            let local = member_local(&pin.name, &m).to_owned();
                            let to = bus
                                .and_then(|bus| bus_nets.get(&(*bus, local)))
                                .or_else(|| g.and_then(|g| nodes.get(&g)));
                            if let Some(to) = to {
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
    // Plan 18.C: a hierarchical bus label is one bus port, its members
    // the child's nets, which every parent maps to a bus of its own nets
    // in the same order; else (a member a port or rail somewhere, or named
    // apart) the members stay ports one by one, as before.
    for file in &files {
        if *file == f.root {
            continue;
        }
        let bk = block_key(file);
        let mut done: BTreeSet<String> = BTreeSet::new();
        for l in &f.sheets[file].labels {
            if l.kind != LabelKind::Hierarchical || !done.insert(l.text.clone()) {
                continue;
            }
            let Some(members) = bus_members(&l.text, &all_aliases) else {
                continue;
            };
            bus_port(
                &mut design,
                &bk,
                file,
                &l.text,
                &members,
                direction(l.shape.as_deref()),
            );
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
    fn a_part_moved_off_its_drawn_place_names_the_rule_it_broke() {
        // Two parts drawn on one spot: each place breaks a hard rule, and
        // the note says which (ryueda 11.F, round gate-kicad-1: "breaks a
        // hard rule here" didn't say which).
        let b = build(&demo()).unwrap();
        let mut m = as_import(&b);
        let d = m.design.as_mut().unwrap();
        let drawing = d
            .blocks
            .values_mut()
            .find_map(|bl| bl.drawing.as_mut().filter(|dr| dr.parts.len() >= 2))
            .expect("a drawn block");
        let first = drawing.parts.values().next().unwrap().clone();
        for v in drawing.parts.values_mut() {
            v.at = first.at;
            v.matrix = first.matrix;
            v.sheet = first.sheet;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("p");
        crate::project::tests::manifest(&root, crate::project::ProjectKind::Design, &[]);
        let s = crate::session::Session::open(&root).unwrap();
        let name = crate::id::Id::parse("demo", "import").unwrap();
        let p = crate::import::write::plan(&s, &name, &m, &Default::default()).unwrap();
        let moved: Vec<_> = p
            .notes
            .iter()
            .filter(|n| n.0.error.code == Code::ImportPartMoved)
            .collect();
        assert!(!moved.is_empty(), "{:?}", p.notes);
        for n in moved {
            let rule = n.0.error.details["rule"].as_str().expect("a rule");
            assert!(!rule.is_empty());
            assert!(n.0.error.message.contains(rule), "{}", n.0.error.message);
            // #2150: the parts by designator, never by an ID just made up.
            let item = n.0.error.details["item"].as_str().unwrap();
            let parts = n.0.error.details["parts"].as_array().unwrap();
            assert!(parts.iter().any(|p| p == item), "{:?}", n.0.error);
            for p in parts {
                let p = p.as_str().unwrap();
                assert!(p.starts_with(|c: char| c.is_ascii_uppercase()), "{p}");
                assert!(n.0.error.message.contains(p), "{}", n.0.error.message);
            }
        }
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
    fn a_bus_alias_declared_in_the_root_serves_its_children() {
        // osm-l-bmc-som declares `I2C` in its root sheet and uses
        // `I2C_3V3_2{I2C}` in its children's hierarchical labels.
        let root = format!(
            r#"(kicad_sch (version 20250114) (uuid "r") {LIB}
              (bus_alias "I2C" (members "SCL" "SDA"))
              (sheet (at 100 40) (size 20 10) (uuid "sa")
                (property "Sheetname" "A" (at 0 0 0)) (property "Sheetfile" "chan.kicad_sch" (at 0 0 0))
                (pin "X{{I2C}}" bidirectional (at 100 45 180)))
              (sheet (at 100 60) (size 20 10) (uuid "sb")
                (property "Sheetname" "B" (at 0 0 0)) (property "Sheetfile" "chan.kicad_sch" (at 0 0 0))
                (pin "X{{I2C}}" bidirectional (at 100 65 180)))
              (bus (pts (xy 100 45) (xy 90 45)))
              (bus (pts (xy 90 45) (xy 90 65)))
              (bus (pts (xy 90 65) (xy 100 65))))"#
        );
        let chan = format!(
            r#"(kicad_sch (version 20250114) (uuid "c") {LIB} {r10}
              (hierarchical_label "X{{I2C}}" (shape bidirectional) (at 10 10 0))
              (label "X.SCL" (at 20 16.19 0)))"#,
            r10 = res(
                "R10",
                "u10",
                20.0,
                20.0,
                &[("/r/sa", "R10"), ("/r/sb", "R11")]
            )
        );
        let built = build(&files(&[
            ("demo.kicad_sch", root),
            ("chan.kicad_sch", chan),
        ]))
        .unwrap();
        // Plan 18.C: the hierarchical label is one bus port over X.SCL and
        // X.SDA.
        let blk = &built.design.blocks[&Key::new("block", "chan.kicad_sch")];
        let names: Vec<&str> = blk.ports.values().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["X{I2C}"], "{names:?}");
        let port = blk.ports.values().next().unwrap();
        let members: Vec<&str> = blk.buses[port.bus.as_ref().unwrap()]
            .nets
            .iter()
            .map(|n| blk.nets[n].name.as_str())
            .collect();
        assert_eq!(members, ["X.SCL", "X.SDA"]);
        // The bus between the two sheet pins joins each member by name,
        // though no label in the root names one: both instances carry the
        // port to one bus, whose first member is X.SCL.
        let root = &built.design.blocks[&built.design.root];
        let pk = blk.ports.keys().next().unwrap();
        let to: Vec<&To> = root.instances.values().map(|i| &i.ports[pk]).collect();
        assert_eq!(to.len(), 2);
        assert_eq!(to[0], to[1]);
        let To::Bus(b) = to[0] else { panic!("{to:?}") };
        assert_eq!(root.nets[&root.buses[b].nets[0]].name, "X.SCL");
    }

    /// Plan 18.C (Task 18): a child's hierarchical bus label is one bus
    /// port over its member nets, each parent's sheet pin a bus of the
    /// parent's member nets, and the flattened nets are those of the
    /// members one by one.
    #[test]
    fn a_hierarchical_bus_label_is_a_bus_port() {
        let root = format!(
            r#"(kicad_sch (version 20250114) (uuid "r") {LIB} {r1} {r2}
              (sheet (at 100 40) (size 20 10) (uuid "sa")
                (property "Sheetname" "A" (at 0 0 0)) (property "Sheetfile" "chan.kicad_sch" (at 0 0 0))
                (pin "D[0..1]" bidirectional (at 100 45 180)))
              (bus (pts (xy 100 45) (xy 90 45)))
              (label "D[0..1]" (at 95 45 0))
              (label "D0" (at 50 16.19 0))
              (label "D1" (at 60 16.19 0)))"#,
            r1 = res("R1", "u1", 50.0, 20.0, &[("/r", "R1")]),
            r2 = res("R2", "u2", 60.0, 20.0, &[("/r", "R2")]),
        );
        let chan = format!(
            r#"(kicad_sch (version 20250114) (uuid "c") {LIB} {r10} {r11}
              (hierarchical_label "D[0..1]" (shape bidirectional) (at 10 10 0))
              (label "D0" (at 20 16.19 0))
              (label "D1" (at 30 16.19 0)))"#,
            r10 = res("R10", "u10", 20.0, 20.0, &[("/r/sa", "R10")]),
            r11 = res("R11", "u11", 30.0, 20.0, &[("/r/sa", "R11")]),
        );
        let built = build(&files(&[
            ("demo.kicad_sch", root),
            ("chan.kicad_sch", chan),
        ]))
        .unwrap();
        let blk = &built.design.blocks[&Key::new("block", "chan.kicad_sch")];
        let ports: Vec<(&str, bool)> = blk
            .ports
            .values()
            .map(|p| (p.name.as_str(), p.bus.is_some()))
            .collect();
        assert_eq!(ports, [("D[0..1]", true)], "{ports:?}");
        let root = &built.design.blocks[&built.design.root];
        let port = blk.ports.keys().next().unwrap();
        let i = root.instances.values().next().unwrap();
        let Some(To::Bus(pb)) = i.ports.get(port) else {
            panic!("{:?}", i.ports)
        };
        let names: Vec<&str> = root.buses[pb]
            .nets
            .iter()
            .map(|n| root.nets[n].name.as_str())
            .collect();
        assert_eq!(names, ["D0", "D1"]);
        // Flattened, each member joins its parent's net, as before.
        let m = as_import(&built);
        let dir = tempfile::tempdir().unwrap();
        let dir_root = dir.path().join("p");
        crate::project::tests::manifest(&dir_root, crate::project::ProjectKind::Design, &[]);
        let mut s = crate::session::Session::open(&dir_root).unwrap();
        let name = crate::id::Id::parse("demo", "import").unwrap();
        let p = crate::import::write::plan(&s, &name, &m, &Default::default()).unwrap();
        crate::write::commit(&mut s, "t", p.writes).unwrap();
        let design = crate::import::ident::derived("demo", "design", "demo");
        let nl = crate::netlist::flatten(s.project(), &design).unwrap();
        let sets = crate::import::write::tests::pin_sets(&nl);
        assert!(
            sets.contains(&set(&[("R1", "1"), ("R10", "1")])),
            "{sets:?}"
        );
        assert!(
            sets.contains(&set(&[("R2", "1"), ("R11", "1")])),
            "{sets:?}"
        );
    }

    #[test]
    fn two_sheet_pins_wired_together_are_one_net() {
        // osm-l-bmc-som's ESPI_ALERT: a wire between two sheets' pins, no
        // part or label on it in the root.
        let root = format!(
            r#"(kicad_sch (version 20250114) (uuid "r") {LIB}
              (sheet (at 100 40) (size 20 10) (uuid "sa")
                (property "Sheetname" "A" (at 0 0 0)) (property "Sheetfile" "chan.kicad_sch" (at 0 0 0))
                (pin "IN" input (at 100 45 180)))
              (sheet (at 100 60) (size 20 10) (uuid "sb")
                (property "Sheetname" "B" (at 0 0 0)) (property "Sheetfile" "chan.kicad_sch" (at 0 0 0))
                (pin "IN" input (at 100 65 180)))
              (wire (pts (xy 100 45) (xy 100 65))))"#
        );
        let chan = format!(
            r#"(kicad_sch (version 20250114) (uuid "c") {LIB} {r10}
              (hierarchical_label "IN" (shape input) (at 20 16.19 0)))"#,
            r10 = res(
                "R10",
                "u10",
                20.0,
                20.0,
                &[("/r/sa", "R10"), ("/r/sb", "R11")]
            )
        );
        let built = build(&files(&[
            ("demo.kicad_sch", root),
            ("chan.kicad_sch", chan),
        ]))
        .unwrap();
        let root = &built.design.blocks[&built.design.root];
        let port = Key::new("port", "chan.kicad_sch:IN");
        let to: Vec<&To> = root
            .instances
            .values()
            .filter_map(|i| i.ports.get(&port))
            .collect();
        assert_eq!(to.len(), 2, "{:?}", root.instances);
        assert_eq!(to[0], to[1]);
        let To::Net(k) = to[0] else { panic!("{to:?}") };
        assert_eq!(k, &Key::new("net", "demo.kicad_sch:sa/IN"));
        assert_eq!(root.nets[k].name, "IN");
    }

    /// What sheet file `file`'s member `m` meets in the root, through
    /// the root's first instance of it: its port's mapping, or, for a
    /// member of a bus port (plan 18.C), the root bus's member in its place.
    fn member_at_root(built: &Built, file: &str, m: &str) -> To {
        let d = &built.design;
        let root = &d.blocks[&d.root];
        let bk = Key::new("block", file);
        let i = root
            .instances
            .values()
            .find(|i| i.of == bk)
            .expect("placed");
        if let Some(t) = i.ports.get(&Key::new("port", format!("{file}:{m}"))) {
            return t.clone();
        }
        let child = &d.blocks[&bk];
        for (pk, port) in &child.ports {
            let Some(b) = &port.bus else { continue };
            let Some(j) = child.buses[b]
                .nets
                .iter()
                .position(|n| child.nets[n].name == m)
            else {
                continue;
            };
            let Some(To::Bus(pb)) = i.ports.get(pk) else {
                panic!("{pk:?} isn't carried to a bus")
            };
            return To::Net(root.buses[pb].nets[j].clone());
        }
        panic!("{file}'s {m} meets nothing")
    }

    #[test]
    fn group_buses_of_two_names_join_by_member() {
        // osm-l-bmc-som's `JTAG_{IN}{JTAG}` and `OSM_JTAG{JTAG}` on one bus.
        let root = format!(
            r#"(kicad_sch (version 20250114) (uuid "r") {LIB}
              (sheet (at 100 40) (size 20 10) (uuid "sa")
                (property "Sheetname" "A" (at 0 0 0)) (property "Sheetfile" "a.kicad_sch" (at 0 0 0))
                (pin "J_{{IN}}{{TCK TMS}}" bidirectional (at 100 45 180)))
              (sheet (at 100 60) (size 20 10) (uuid "sb")
                (property "Sheetname" "B" (at 0 0 0)) (property "Sheetfile" "b.kicad_sch" (at 0 0 0))
                (pin "OSM{{TCK TMS}}" bidirectional (at 100 65 180)))
              (bus (pts (xy 100 45) (xy 100 65))))"#
        );
        let a = format!(
            r#"(kicad_sch (version 20250114) (uuid "a") {LIB} {r1}
              (hierarchical_label "J_{{IN}}{{TCK TMS}}" (shape bidirectional) (at 10 10 0))
              (label "J_{{IN}}.TCK" (at 20 16.19 0)))"#,
            r1 = res("R1", "u1", 20.0, 20.0, &[("/r/sa", "R1")])
        );
        let b = format!(
            r#"(kicad_sch (version 20250114) (uuid "b") {LIB} {r2}
              (hierarchical_label "OSM{{TCK TMS}}" (shape bidirectional) (at 10 10 0))
              (label "OSM.TCK" (at 20 16.19 0)))"#,
            r2 = res("R2", "u2", 20.0, 20.0, &[("/r/sb", "R2")])
        );
        let built = build(&files(&[
            ("demo.kicad_sch", root),
            ("a.kicad_sch", a),
            ("b.kicad_sch", b),
        ]))
        .unwrap();
        let port = |file: &str, m: &str| member_at_root(&built, file, m);
        assert_eq!(
            port("a.kicad_sch", "J_{IN}.TCK"),
            port("b.kicad_sch", "OSM.TCK")
        );
        assert_eq!(
            port("a.kicad_sch", "J_{IN}.TMS"),
            port("b.kicad_sch", "OSM.TMS")
        );
        assert_ne!(
            port("a.kicad_sch", "J_{IN}.TCK"),
            port("a.kicad_sch", "J_{IN}.TMS")
        );
    }

    #[test]
    fn a_global_bus_labels_members_are_global_nets() {
        // osm-l-bmc-som's BOOT_SEL[0..1] on two sheets, each with a local
        // label BOOT_SEL1 on a part's pin.
        let root = format!(
            r#"(kicad_sch (version 20250114) (uuid "r") {LIB}
              (sheet (at 100 40) (size 20 10) (uuid "sa")
                (property "Sheetname" "A" (at 0 0 0)) (property "Sheetfile" "a.kicad_sch" (at 0 0 0)))
              (sheet (at 100 60) (size 20 10) (uuid "sb")
                (property "Sheetname" "B" (at 0 0 0)) (property "Sheetfile" "b.kicad_sch" (at 0 0 0))))"#
        );
        let sheet = |u: &str, r: &str, path: &str| {
            format!(
                r#"(kicad_sch (version 20250114) (uuid "{u}") {LIB} {r1}
                  (global_label "BOOT_SEL[0..1]" (shape input) (at 5 5 0))
                  (label "BOOT_SEL1" (at 20 16.19 0)))"#,
                r1 = res(r, &format!("q{u}"), 20.0, 20.0, &[(path, r)])
            )
        };
        let built = build(&files(&[
            ("demo.kicad_sch", root),
            ("a.kicad_sch", sheet("a", "R1", "/r/sa")),
            ("b.kicad_sch", sheet("b", "R2", "/r/sb")),
        ]))
        .unwrap();
        let pin1 = |file: &str| {
            built.design.blocks[&Key::new("block", file)]
                .components
                .values()
                .next()
                .unwrap()
                .pins["1"]
                .clone()
        };
        let (a, b) = (pin1("a.kicad_sch"), pin1("b.kicad_sch"));
        assert!(
            matches!(&a, To::Port(k) if k.key.contains("carried:BOOT_SEL1")),
            "{a:?}"
        );
        assert!(
            matches!(&b, To::Port(k) if k.key.contains("carried:BOOT_SEL1")),
            "{b:?}"
        );
    }

    #[test]
    fn not_connected_pins_join_nothing() {
        // Two hidden not-connected pins stacked at one place (a flash's
        // RFU pins): KiCad keeps each its own; a power input pin stacked
        // with its twin joins it.
        let lib = r#"(lib_symbols
          (symbol "X:F" (property "Reference" "U") (property "Value" "F")
            (symbol "F_1_1"
              (pin no_connect line (at 0 0 0) (length 2.54) (hide yes) (name "RFU") (number "A3"))
              (pin no_connect line (at 0 0 0) (length 2.54) (hide yes) (name "RFU") (number "A5"))
              (pin power_in line (at 0 5.08 0) (length 2.54) (name "V") (number "B1"))
              (pin power_in line (at 0 5.08 0) (length 2.54) (name "V") (number "B2")))))"#;
        let root = format!(
            r#"(kicad_sch (version 20250114) (uuid "r") {lib}
              (symbol (lib_id "X:F") (at 50 50 0) (unit 1) (uuid "u1")
                (property "Reference" "U1" (at 0 0 0)) (property "Value" "F" (at 0 0 0))
                (instances (project "demo" (path "/r" (reference "U1") (unit 1))))))"#
        );
        let built = build(&files(&[("demo.kicad_sch", root)])).unwrap();
        let root = &built.design.blocks[&built.design.root];
        let u1 = root.components.values().find(|c| c.refdes == "U1").unwrap();
        assert!(!u1.pins.contains_key("A3"), "{:?}", u1.pins);
        assert!(!u1.pins.contains_key("A5"), "{:?}", u1.pins);
        assert_eq!(u1.pins.get("B1"), u1.pins.get("B2"));
        assert!(u1.pins.contains_key("B1"), "{:?}", u1.pins);
    }

    #[test]
    fn stacked_pins_of_any_type_are_one_net() {
        // KiCad 9.0.8's netlist joins every stack of pins at one place,
        // power_out with a hidden passive too (osm-l-bmc-som's V_BAT AA18
        // and AB18; kicad-cli on a fixture of five stacks, #1386).
        let lib = r#"(lib_symbols
          (symbol "X:B" (property "Reference" "U") (property "Value" "B")
            (symbol "B_1_1"
              (pin power_out line (at 0 0 0) (length 2.54) (name "V_BAT") (number "AA18"))
              (pin passive line (at 0 0 0) (length 2.54) (hide yes) (name "V_BAT") (number "AB18")))))"#;
        let root = format!(
            r#"(kicad_sch (version 20250114) (uuid "r") {lib}
              (symbol (lib_id "X:B") (at 50 50 0) (unit 1) (uuid "u1")
                (property "Reference" "U1" (at 0 0 0)) (property "Value" "B" (at 0 0 0))
                (instances (project "demo" (path "/r" (reference "U1") (unit 1)))))
              (no_connect (at 50 50)))"#
        );
        let built = build(&files(&[("demo.kicad_sch", root)])).unwrap();
        let root = &built.design.blocks[&built.design.root];
        let u1 = root.components.values().find(|c| c.refdes == "U1").unwrap();
        assert!(u1.pins.contains_key("AA18"), "{:?}", u1.pins);
        assert_eq!(u1.pins.get("AA18"), u1.pins.get("AB18"));
    }

    #[test]
    fn bus_pins_on_separate_buses_stay_apart() {
        let sheet = |extra: &str| {
            let text = format!(
                r#"(kicad_sch (version 20250114) (uuid "r")
                  (sheet (at 100 40) (size 20 10) (uuid "sa")
                    (property "Sheetname" "A" (at 0 0 0)) (property "Sheetfile" "c.kicad_sch" (at 0 0 0))
                    (pin "X{{SCL SDA}}" bidirectional (at 100 45 180)))
                  (sheet (at 100 60) (size 20 10) (uuid "sb")
                    (property "Sheetname" "B" (at 0 0 0)) (property "Sheetfile" "c.kicad_sch" (at 0 0 0))
                    (pin "X{{SCL SDA}}" bidirectional (at 100 65 180)))
                  (bus (pts (xy 100 45) (xy 90 45)))
                  (bus (pts (xy 100 65) (xy 90 65))) {extra})"#
            );
            sch::read(&text).unwrap().0
        };
        let none = BTreeMap::new();
        let g = bus_groups(&sheet(""), &none);
        assert_ne!(g[&(0, 0)], g[&(1, 0)]);
        // A bus label of one name on each joins them.
        let g = bus_groups(
            &sheet(r#"(label "X{SCL SDA}" (at 95 45 0)) (label "X{SCL SDA}" (at 95 65 0))"#),
            &none,
        );
        assert_eq!(g[&(0, 0)], g[&(1, 0)]);
        // A line from the middle of one to the other's end joins them.
        let g = bus_groups(&sheet("(bus (pts (xy 95 45) (xy 90 65)))"), &none);
        assert_eq!(g[&(0, 0)], g[&(1, 0)]);
    }

    #[test]
    fn two_ports_on_one_wire_join_their_parents_nets() {
        // A sheet whose one wire carries hierarchical labels IN and OUT
        // and no pin (osm-l-bmc-som's JTAG_{IN}.TDO and JTAG_{OUT}.TDO on
        // one wire of the ap sheet, #1384): KiCad joins the parent's nets
        // on the IN and OUT sheet pins, so R1.1 and R2.1 are one net.
        let root = format!(
            r#"(kicad_sch (version 20250114) (uuid "r") {LIB} {r1} {r2}
              (wire (pts (xy 50 46.19) (xy 100 45)))
              (wire (pts (xy 70 46.19) (xy 100 55)))
              (sheet (at 100 40) (size 20 20) (uuid "sa")
                (property "Sheetname" "A" (at 0 0 0)) (property "Sheetfile" "c.kicad_sch" (at 0 0 0))
                (pin "IN" bidirectional (at 100 45 180))
                (pin "OUT" bidirectional (at 100 55 180))))"#,
            r1 = res("R1", "u1", 50.0, 50.0, &[("/r", "R1")]),
            r2 = res("R2", "u2", 70.0, 50.0, &[("/r", "R2")]),
        );
        let child = r#"(kicad_sch (version 20250114) (uuid "c")
              (wire (pts (xy 10 10) (xy 40 10)))
              (hierarchical_label "IN" (shape bidirectional) (at 10 10 180))
              (hierarchical_label "OUT" (shape bidirectional) (at 40 10 0)))"#
            .to_owned();
        let built = build(&files(&[("demo.kicad_sch", root), ("c.kicad_sch", child)])).unwrap();
        let blk = &built.design.blocks[&built.design.root];
        let pin = |r: &str, n: &str| {
            blk.components
                .values()
                .find(|c| c.refdes == r)
                .unwrap()
                .pins
                .get(n)
                .cloned()
        };
        assert!(pin("R1", "1").is_some(), "{:?}", blk.components);
        assert_eq!(pin("R1", "1"), pin("R2", "1"), "IN and OUT are one net");
        assert_ne!(pin("R1", "1"), pin("R1", "2"));
        assert_ne!(pin("R2", "1"), pin("R2", "2"));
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
