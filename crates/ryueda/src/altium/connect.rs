//! An Altium sheet's connectivity, as 11.A's KiCad sheet: wires, buses,
//! junctions, labels, power symbols, sheet symbols and pins, every
//! connection point snapped to whole DXP (10 mil, Altium's electrical
//! grid; question 1679), so `kicad::connect` and `kicad::hier` join
//! them by KiCad's rules, which are Altium's on one sheet: coincident
//! points join, a point on a wire's interior joins it, crossing wires
//! don't, a junction joins every wire through it (python-altium
//! `format.md` 525–576, AltiumSharp `SheetGraph.cs` 54–299, Altium's
//! *Creating Circuit Connectivity*).
//!
//! Each placed part is its own symbol for this (`altium:<uid>`), its pins
//! where they are on the sheet (each tip snapped on its own, as the
//! pinned projects need: pins drawn on a millimetre grid miss wire ends
//! by up to 0.8 mil), placed at the origin unturned; the library's
//! symbols are `parts`'s. Power ports are power symbols of their net (a
//! rail); net labels local under a hierarchical scope and global else,
//! or a power symbol when a power port anywhere has their text (one net,
//! as observed); ports hierarchical labels (global under a global scope)
//! at both ends; off-sheet connectors global labels.

use super::sch::{self, Part, SchDoc};
use crate::error::{Code, Error};
use crate::kicad::sch::{
    BusEntry, Label, LabelKind, Line, Mirror, Paper, Point, Sheet, SheetPin, SheetSym, SymbolInst,
};
use crate::kicad::symbol::Item;
use crate::symbol::{PinShape, PinType, Side, Symbol};
use std::collections::{BTreeMap, BTreeSet};

/// The name a power symbol's item is drawn by.
pub const POWER: &str = "altium:power";

/// How a sheet's names join across sheets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    /// Net labels local, ports hierarchical.
    Hierarchical,
    /// Net labels local, ports global by name (Altium's Flat).
    Flat,
    /// Net labels and ports global.
    Global,
}

impl Join {
    /// How files and answers name it.
    pub fn word(self) -> &'static str {
        match self {
            Join::Hierarchical => "hierarchical",
            Join::Flat => "flat",
            Join::Global => "global",
        }
    }
}

/// A raw coordinate (1/10,000 mil) snapped to whole DXP, in nm; one
/// exactly between two grid places is refused (question 1679).
pub fn snap(raw: i64, source: &str, item: &str) -> Result<i64, Error> {
    let rem = raw.rem_euclid(100_000);
    if rem == 50_000 {
        return Err(Error::new(
            Code::ImportConnectionAmbiguous,
            format!(
                "{source}: {item} lies exactly between two 10 mil grid places: which does it meet?"
            ),
        )
        .with("source", source)
        .with("item", item)
        .with("reason", "half_grid"));
    }
    let dxp = (raw - rem) / 100_000 + i64::from(rem > 50_000);
    Ok(dxp * 254_000)
}

/// A raw point snapped.
pub fn snap_point(p: [i64; 2], source: &str, item: &str) -> Result<Point, Error> {
    Ok([snap(p[0], source, item)?, snap(p[1], source, item)?])
}

/// A sheet, translated: KiCad's sheet, the items its symbols draw, and
/// what the hierarchy needs besides.
pub struct Translated {
    pub sheet: Sheet,
    pub items: BTreeMap<String, Item>,
    /// Pins repeated on one part (the same number twice): the symbol's
    /// uid, the number, and the extra pins' numbers, to be one net.
    pub stacked: Vec<(String, String, Vec<String>)>,
    /// Each placed part's symbol uid, by its index in `parts`.
    pub uids: Vec<String>,
    /// Directives: a marker symbol's uid (one pin where the directive
    /// meets a wire) and the directive's parameters.
    pub directives: Vec<Directive>,
    /// Each harness bundle's group text (`NAME{A B}`) and its type's
    /// name and members as the sheet or the project's `.Harness` files
    /// give them (plan 18.C): what becomes a harness type.
    pub harness_types: BTreeMap<String, HarnessType>,
    /// Harness bus entries on a bus whose range they don't match (another
    /// length, or counting the other way): the entry and the bus's label,
    /// nothing joined (ryueda 25.C).
    pub unmatched: Vec<(String, String)>,
}

/// A harness bundle's type: its name and members, each as written (bus
/// notation kept), in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HarnessType {
    pub name: String,
    pub members: Vec<String>,
}

/// A directive: its marker's uid and its parameters.
pub type Directive = (String, Vec<(String, String)>);

/// The marker symbols' item: one passive pin at the origin.
pub const MARKER: &str = "altium:directive";

fn marker_item() -> Item {
    let pin = crate::symbol::Pin {
        name: "~".into(),
        ty: PinType::Passive,
        unit: None,
        at: [0, 0],
        side: Side::Down,
        length_nm: 0,
        shape: PinShape::Line,
        alternates: Vec::new(),
    };
    Item {
        extends: None,
        power: false,
        demorgan: false,
        symbol: Some(Symbol {
            name: "directive".into(),
            units: 1,
            class: None,
            pins: [("1".to_owned(), pin)].into(),
            graphics: BTreeMap::new(),
        }),
        properties: vec![("Reference".into(), "#DIR".into())],
        hidden: BTreeSet::new(),
        exclude_from_sim: false,
    }
}

/// The sign of the turn a→b→c.
fn turn(a: Point, b: Point, c: Point) -> i128 {
    ((b[0] - a[0]) as i128 * (c[1] - a[1]) as i128 - (b[1] - a[1]) as i128 * (c[0] - a[0]) as i128)
        .signum()
}

/// Whether segments a–b and c–d meet (touching counts).
fn segments_meet(a: Point, b: Point, c: Point, d: Point) -> bool {
    let (d1, d2, d3, d4) = (turn(c, d, a), turn(c, d, b), turn(a, b, c), turn(a, b, d));
    (d1 * d2 < 0 && d3 * d4 < 0)
        || on_segment(a, c, d)
        || on_segment(b, c, d)
        || on_segment(c, a, b)
        || on_segment(d, a, b)
}

/// Whether `p` is inside the polygon `poly` (even-odd, edges counted).
fn inside(p: Point, poly: &[Point]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut c = false;
    for i in 0..n {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        if on_segment(p, a, b) {
            return true;
        }
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] as i128
                + (b[0] - a[0]) as i128 * (p[1] - a[1]) as i128 / (b[1] - a[1]) as i128;
            if (p[0] as i128) < x {
                c = !c;
            }
        }
    }
    c
}

/// A sheet's directives (parameter sets 43, blankets 225; AltiumSharp
/// `DirectiveBinder.cs` 23–91; observed: a blanket's parameter set sits on
/// its edge): each a marker where it meets a wire, and its parameters.
fn directives(
    source: &str,
    doc: &SchDoc,
    wires: &[Line],
    s: &mut Sheet,
    items: &mut BTreeMap<String, Item>,
) -> Result<Vec<Directive>, Error> {
    let mut out = Vec::new();
    let params = |recs: &[super::sch::Rec], r: &super::sch::Rec| -> Vec<(String, String)> {
        r.children
            .iter()
            .map(|&c| &recs[c])
            .filter(|c| c.kind == 41)
            .filter_map(|c| {
                Some((
                    c.props.get("Name")?.to_owned(),
                    c.props.get("Text")?.to_owned(),
                ))
            })
            .collect()
    };
    let mut sets: Vec<(Point, Vec<(String, String)>)> = Vec::new();
    for (i, r) in doc.recs.iter().enumerate() {
        if r.kind == 43 {
            let at = snap_point(
                sch::raw_point(&r.props, "Location"),
                source,
                &format!("record {i}"),
            )?;
            sets.push((at, params(&doc.recs, r)));
        }
    }
    let mut marks: Vec<(Point, Vec<(String, String)>)> = Vec::new();
    let mut used = vec![false; sets.len()];
    for (i, r) in doc.additional.iter().enumerate() {
        if r.kind != 225 {
            continue;
        }
        let n = r.props.int("LocationCount").clamp(0, 10_000);
        let poly = (1..=n)
            .map(|n| {
                snap_point(
                    [
                        sch::raw(&r.props, &format!("X{n}")),
                        sch::raw(&r.props, &format!("Y{n}")),
                    ],
                    source,
                    &format!("additional {i}"),
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut ps = params(&doc.additional, r);
        let edge =
            |p: Point| (0..poly.len()).any(|e| on_segment(p, poly[e], poly[(e + 1) % poly.len()]));
        for (k, (at, p)) in sets.iter().enumerate() {
            if edge(*at) {
                ps.extend(p.iter().cloned());
                used[k] = true;
            }
        }
        if ps.is_empty() {
            continue;
        }
        // Every wire inside the blanket or crossing it: a marker on it.
        for w in wires {
            let [a, b] = w.pts;
            let crosses =
                (0..poly.len()).any(|e| segments_meet(a, b, poly[e], poly[(e + 1) % poly.len()]));
            if inside(a, &poly) || inside(b, &poly) || crosses {
                marks.push((a, ps.clone()));
            }
        }
    }
    for (k, (at, p)) in sets.into_iter().enumerate() {
        if !used[k] && !p.is_empty() {
            marks.push((at, p));
        }
    }
    if !marks.is_empty() {
        items.insert(MARKER.to_owned(), marker_item());
    }
    for (k, (at, p)) in marks.into_iter().enumerate() {
        let uid = format!("directive:{k}");
        s.symbols.push(inst(
            MARKER,
            uid.clone(),
            at,
            1,
            vec![("Reference".into(), format!("#DIR{k}"))],
        ));
        out.push((uid, p));
    }
    Ok(out)
}

fn side_of(d: [i64; 2]) -> Side {
    match d {
        [1, 0] => Side::Right,
        [0, 1] => Side::Up,
        [-1, 0] => Side::Left,
        _ => Side::Down,
    }
}

/// The power symbols' item: one hidden power input at its origin.
fn power_item() -> Item {
    let pin = crate::symbol::Pin {
        name: "~".into(),
        ty: PinType::PowerIn,
        unit: None,
        at: [0, 0],
        side: Side::Down,
        length_nm: 0,
        shape: PinShape::Line,
        alternates: Vec::new(),
    };
    Item {
        extends: None,
        power: true,
        demorgan: false,
        symbol: Some(Symbol {
            name: "power".into(),
            units: 1,
            class: None,
            pins: [("1".to_owned(), pin)].into(),
            graphics: BTreeMap::new(),
        }),
        properties: vec![("Reference".into(), "#PWR".into())],
        hidden: BTreeSet::new(),
        exclude_from_sim: false,
    }
}

fn inst(lib: &str, uuid: String, at: Point, unit: u32, props: Vec<(String, String)>) -> SymbolInst {
    SymbolInst {
        lib_id: lib.to_owned(),
        lib_name: lib.to_owned(),
        at,
        angle: 0,
        mirror: Mirror::None,
        unit,
        uuid,
        properties: props,
        dnp: false,
        in_bom: true,
        on_board: true,
        instances: Vec::new(),
    }
}

/// KiCad's shape name of an Altium port's or entry's `IOType`.
fn shape(io: i64) -> String {
    match io {
        1 => "output",
        2 => "input",
        3 => "bidirectional",
        _ => "passive",
    }
    .to_owned()
}

/// A sheet entry's connection point (raw): on its sheet symbol's left
/// edge, or right (`Side=1`), `DistanceFromTop` × 10 DXP below its top;
/// on the top (2) or bottom (3) edge that far from its left. A mirrored
/// sheet symbol swaps left and right.
pub fn entry_point(
    sym: &crate::altium::records::Props,
    e: &crate::altium::records::Props,
) -> [i64; 2] {
    let at = sch::raw_point(sym, "Location");
    let w = sch::count(sym, "XSize") * 100_000;
    let h = sch::count(sym, "YSize") * 100_000;
    let d = sch::count(e, "DistanceFromTop") * 1_000_000
        + e.int("DistanceFromTop_Frac1").clamp(-1_000_000, 1_000_000);
    let mut side = e.int("Side");
    if sym.yes("IsMirrored") {
        side = match side {
            0 => 1,
            1 => 0,
            s => s,
        };
    }
    match side {
        1 => [at[0] + w, at[1] - d],
        2 => [at[0] + d, at[1]],
        3 => [at[0] + d, at[1] - h],
        _ => [at[0], at[1] - d],
    }
}

/// One sheet translated. `power` holds every power port's text in the
/// project, upper-cased (Altium's names are case-free).
pub fn sheet(
    source: &str,
    doc: &SchDoc,
    parts: &[Part],
    join: Join,
    power: &BTreeSet<String>,
    defs: &super::harness_file::Defs,
) -> Result<Translated, Error> {
    let snap_pt = |p: [i64; 2], i: usize| snap_point(p, source, &format!("record {i}"));
    let mut s = Sheet {
        version: 20250114,
        uuid: format!("altium:{source}"),
        ..Sheet::default()
    };
    // The sheet's parameters (Title, DocumentNumber, Revision…) as its
    // title fields (plan 18.A).
    for &c in &doc.recs[0].children {
        let r = &doc.recs[c];
        if r.kind != 41 {
            continue;
        }
        let (Some(name), Some(text)) = (r.props.get("Name"), r.props.get("Text")) else {
            continue;
        };
        if text.is_empty() || text == "*" {
            continue;
        }
        s.title
            .insert(super::template::sheet_property(name), text.to_owned());
    }
    let mut items: BTreeMap<String, Item> = BTreeMap::new();
    let mut stacked = Vec::new();
    let mut uids = Vec::new();
    let mut taken: BTreeSet<String> = BTreeSet::new();
    let power_at = |s: &mut Sheet, name: &str, at: Point, uuid: String| {
        s.symbols.push(inst(
            POWER,
            uuid,
            at,
            1,
            vec![
                ("Reference".into(), "#PWR".into()),
                ("Value".into(), name.to_owned()),
            ],
        ));
    };
    // Parts: each its own symbol, pins where they are.
    for (k, part) in parts.iter().enumerate() {
        let mut uid = if part.unique_id.is_empty() {
            format!("r{}", part.index)
        } else {
            part.unique_id.clone()
        };
        while !taken.insert(uid.clone()) {
            uid = format!("{uid}+");
        }
        let unit = (part.parts > 1).then_some(part.part);
        let mut pins: BTreeMap<String, crate::symbol::Pin> = BTreeMap::new();
        let mut extra: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for pin in &part.pins {
            let at = snap_pt(pin.tip, pin.index)?;
            let r = &doc.recs[pin.index];
            let d = sch::dir(r.pin.as_ref().map_or_else(
                || r.props.int("PinConglomerate"),
                |b| i64::from(b.conglomerate),
            ));
            let p = crate::symbol::Pin {
                name: pin.name.clone(),
                ty: super::schlib::pin_type(pin.electrical),
                unit,
                at,
                side: side_of(d),
                length_nm: 0,
                shape: PinShape::Line,
                alternates: Vec::new(),
            };
            let mut num = pin.number.clone();
            if pins.contains_key(&num) {
                let n = extra.entry(num.clone()).or_default();
                num = format!("{num}\u{1}{}", n.len() + 2);
                n.push(num.clone());
            }
            pins.insert(num, p);
            if pin.hidden {
                let net = pin
                    .hidden_net
                    .clone()
                    .unwrap_or_else(|| pin.name.clone())
                    .to_uppercase();
                if !net.is_empty() {
                    power_at(&mut s, &net, at, format!("{uid}:hidden:{}", pin.index));
                }
            }
        }
        for (n, more) in extra {
            stacked.push((uid.clone(), n, more));
        }
        let lib = format!("altium:{uid}");
        items.insert(
            lib.clone(),
            Item {
                extends: None,
                power: false,
                demorgan: false,
                symbol: Some(Symbol {
                    name: part.lib_ref.clone(),
                    units: part.parts,
                    class: None,
                    pins,
                    graphics: BTreeMap::new(),
                }),
                properties: vec![("Reference".into(), part.designator.clone())],
                hidden: BTreeSet::new(),
                exclude_from_sim: false,
            },
        );
        s.symbols.push(inst(
            &lib,
            uid.clone(),
            [0, 0],
            part.part,
            vec![("Reference".into(), part.designator.clone())],
        ));
        let _ = k;
        uids.push(uid);
    }
    items.insert(POWER.to_owned(), power_item());
    let mut harness = harnesses(source, doc, join, defs)?;
    s.buses.extend(harness.lines.iter().cloned());
    s.labels.extend(harness.labels.iter().cloned());
    for (i, r) in doc.recs.iter().enumerate() {
        let p = &r.props;
        match r.kind {
            27 | 26 => {
                let n = p.int("LocationCount").clamp(0, 100_000);
                let pts = (1..=n)
                    .map(|n| {
                        snap_pt(
                            [sch::raw(p, &format!("X{n}")), sch::raw(p, &format!("Y{n}"))],
                            i,
                        )
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                for w in pts.windows(2) {
                    if w[0] != w[1] {
                        let line = Line { pts: [w[0], w[1]] };
                        if r.kind == 27 {
                            s.wires.push(line);
                        } else {
                            s.buses.push(line);
                        }
                    }
                }
            }
            37 => s.bus_entries.push(BusEntry {
                at: snap_pt(sch::raw_point(p, "Location"), i)?,
                end: snap_pt(sch::raw_point(p, "Corner"), i)?,
            }),
            29 => s.junctions.push(snap_pt(sch::raw_point(p, "Location"), i)?),
            22 => {
                if p.get("IsActive")
                    .is_none_or(|v| v.eq_ignore_ascii_case("T"))
                {
                    s.no_connects
                        .push(snap_pt(sch::raw_point(p, "Location"), i)?);
                }
            }
            25 => {
                let text = p.get("Text").unwrap_or("").trim().to_uppercase();
                if text.is_empty() {
                    continue;
                }
                let at = snap_pt(sch::raw_point(p, "Location"), i)?;
                if power.contains(&text.to_uppercase()) {
                    power_at(&mut s, &text, at, format!("label:{i}"));
                } else {
                    s.labels.push(Label {
                        kind: match join {
                            Join::Hierarchical | Join::Flat => LabelKind::Local,
                            Join::Global => LabelKind::Global,
                        },
                        text,
                        at,
                        shape: None,
                        uuid: format!("label:{i}"),
                    });
                }
            }
            17 => {
                let text = p.get("Text").unwrap_or("").trim().to_uppercase();
                if text.is_empty() {
                    continue;
                }
                let at = snap_pt(sch::raw_point(p, "Location"), i)?;
                if p.yes("IsCrossSheetConnector") {
                    s.labels.push(Label {
                        kind: LabelKind::Global,
                        text,
                        at,
                        shape: Some("passive".into()),
                        uuid: format!("offsheet:{i}"),
                    });
                } else {
                    power_at(&mut s, &text, at, format!("power:{i}"));
                }
            }
            18 => {
                let text = p.get("Name").unwrap_or("").trim().to_uppercase();
                if text.is_empty() {
                    continue;
                }
                let text = harness.ports.get(&i).cloned().unwrap_or(text);
                let a = sch::raw_point(p, "Location");
                let w = sch::count(p, "Width").max(0) * 100_000;
                let b = if p.int("Style") >= 4 {
                    [a[0], a[1] + w]
                } else {
                    [a[0] + w, a[1]]
                };
                for (end, at) in [a, b].into_iter().enumerate() {
                    s.labels.push(Label {
                        kind: match join {
                            Join::Hierarchical => LabelKind::Hierarchical,
                            Join::Flat | Join::Global => LabelKind::Global,
                        },
                        text: text.clone(),
                        at: snap_pt(at, i)?,
                        shape: Some(shape(p.int("IOType"))),
                        uuid: format!("port:{i}:{end}"),
                    });
                }
            }
            15 => {
                let child = |kind: i64| {
                    r.children
                        .iter()
                        .map(|&c| &doc.recs[c])
                        .find(|c| c.kind == kind)
                        .and_then(|c| c.props.get("Text"))
                        .map(str::to_owned)
                };
                let file = child(33)
                    .or_else(|| p.get("FileName").map(str::to_owned))
                    .unwrap_or_default();
                let name = child(32)
                    .or_else(|| p.get("SheetName").map(str::to_owned))
                    .unwrap_or_default();
                let mut pins = Vec::new();
                for &c in &r.children {
                    let e = &doc.recs[c];
                    if e.kind != 16 {
                        continue;
                    }
                    pins.push(SheetPin {
                        name: e.props.get("Name").unwrap_or("").trim().to_uppercase(),
                        shape: shape(e.props.int("IOType")),
                        at: snap_pt(entry_point(p, &e.props), c)?,
                    });
                }
                let at = snap_pt(sch::raw_point(p, "Location"), i)?;
                s.sheets.push(SheetSym {
                    uuid: p
                        .get("UniqueID")
                        .map(str::to_owned)
                        .unwrap_or_else(|| format!("r{i}")),
                    name,
                    file,
                    at,
                    size: [
                        sch::count(p, "XSize") * 254_000,
                        sch::count(p, "YSize") * 254_000,
                    ],
                    pins,
                });
            }
            _ => {}
        }
    }
    let unmatched = by_position(&mut s, harness.lines.len(), join);
    s.paper = Some(paper(&doc.recs[0].props));
    let wires = s.wires.clone();
    let directives = directives(source, doc, &wires, &mut s, &mut items)?;
    Ok(Translated {
        sheet: s,
        items,
        stacked,
        uids,
        directives,
        harness_types: std::mem::take(&mut harness.types),
        unmatched,
    })
}

/// A range's members in the order it counts (`D[7..0]` from `D7`), and
/// whether it counts down; `None` for anything but a range. A range of
/// one member counts neither way: up.
fn range(text: &str) -> Option<(Vec<String>, bool)> {
    let open = text.find('[')?;
    let (a, b) = text[open + 1..].strip_suffix(']')?.split_once("..")?;
    let (a, b): (i64, i64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    let members = crate::kicad::hier::bus_members(text, &BTreeMap::new())?;
    Some((members, a > b))
}

/// Joins each harness connector's bus entry to the bus it sits on, by
/// position in the range (ryueda 25.C, #1396): titan's entry `DB[0..7]`
/// on a bus labelled `DDR3_D[8..15]` carries `DDR3_D8` as `DB0`. Only
/// ranges of one length counting the same way join; an entry on a bus
/// labelled with any other range is given back with that label, and
/// nothing is guessed. `harness` is how many of the sheet's buses, from
/// the first, are signal harnesses, which carry no range.
///
/// Members join as two labels at one point beside the sheet, so a member
/// no wire here is labelled with still joins. Every range of one shape on
/// a bus an entry sits on is the first such entry's, so the labels added
/// are linear in the ranges' members.
fn by_position(s: &mut Sheet, harness: usize, join: Join) -> Vec<(String, String)> {
    let entry = |l: &Label| l.uuid.starts_with("harness:");
    let on: Vec<(usize, Vec<String>, bool)> = s
        .labels
        .iter()
        .enumerate()
        .filter(|(_, l)| entry(l) || l.uuid.starts_with("label:"))
        .filter_map(|(i, l)| range(&l.text).map(|(m, down)| (i, m, down)))
        .collect();
    if !on.iter().any(|(i, ..)| entry(&s.labels[*i])) {
        return Vec::new();
    }
    // The buses alone, joined as wires are; each label under a name of its
    // own, so none joins by name.
    let buses = Sheet {
        wires: s.buses[harness..].to_vec(),
        labels: on
            .iter()
            .enumerate()
            .map(|(k, (i, ..))| Label {
                text: k.to_string(),
                ..s.labels[*i].clone()
            })
            .collect(),
        ..Sheet::default()
    };
    let mut joined = crate::kicad::connect::connect(&buses, &[]);
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for k in 0..on.len() {
        groups.entry(joined.label_group(k)).or_default().push(k);
    }
    let kind = match join {
        Join::Hierarchical | Join::Flat => LabelKind::Local,
        Join::Global => LabelKind::Global,
    };
    let (mut more, mut unmatched) = (Vec::new(), Vec::new());
    for ks in groups.values() {
        let (entries, labels): (Vec<usize>, Vec<usize>) =
            ks.iter().partition(|&&k| entry(&s.labels[on[k].0]));
        if labels.is_empty() {
            continue;
        }
        let mut shapes: BTreeMap<(usize, bool), (Vec<usize>, Vec<usize>)> = BTreeMap::new();
        for &k in &entries {
            shapes
                .entry((on[k].1.len(), on[k].2))
                .or_default()
                .0
                .push(k);
        }
        for &k in &labels {
            shapes
                .entry((on[k].1.len(), on[k].2))
                .or_default()
                .1
                .push(k);
        }
        let text = |k: usize| s.labels[on[k].0].text.clone();
        for (shape, (entries, same)) in &shapes {
            // An entry's first label of another shape is said once.
            if let Some(&other) = labels.iter().find(|&&k| (on[k].1.len(), on[k].2) != *shape) {
                unmatched.extend(entries.iter().map(|&e| (text(e), text(other))));
            }
            let Some((&first, rest)) = entries.split_first() else {
                continue;
            };
            if same.is_empty() {
                continue;
            }
            let mut seen = BTreeSet::from([text(first)]);
            for &k in rest.iter().chain(same) {
                if !seen.insert(text(k)) {
                    continue;
                }
                for (a, b) in on[first].1.iter().zip(&on[k].1) {
                    let n = more.len() as i64 / 2;
                    for t in [a, b] {
                        more.push(Label {
                            kind,
                            text: t.clone(),
                            at: super::design::aside(-1 - n),
                            shape: None,
                            uuid: format!("range:{n}"),
                        });
                    }
                }
            }
        }
    }
    s.labels.extend(more);
    unmatched
}

/// What a sheet's harnesses add: signal harnesses as buses, a bus label
/// per bundle of its members (`NAME{A B}`, KiCad's bus group), each
/// connector entry a label `NAME.A`, and each harness port's text as
/// its bundle's group.
#[derive(Default)]
struct Harnesses {
    lines: Vec<Line>,
    labels: Vec<Label>,
    /// Harness ports' texts, by record.
    ports: BTreeMap<usize, String>,
    /// Bundles' types, by group text.
    types: BTreeMap<String, HarnessType>,
}

/// A harness bundle's things: its connectors, harness ports' names,
/// harness entries' names, net labels' texts, harness ports' records and
/// the harness types its ports and entries name.
type Bundle = (
    Vec<usize>,
    Vec<String>,
    Vec<String>,
    Vec<String>,
    Vec<usize>,
    Vec<String>,
);

/// A point on a segment, ends included (exact integers).
fn on_segment(p: Point, a: Point, b: Point) -> bool {
    let cross = (b[0] - a[0]) as i128 * (p[1] - a[1]) as i128
        - (b[1] - a[1]) as i128 * (p[0] - a[0]) as i128;
    cross == 0
        && p[0] >= a[0].min(b[0])
        && p[0] <= a[0].max(b[0])
        && p[1] >= a[1].min(b[1])
        && p[1] <= a[1].max(b[1])
}

/// A sheet's harnesses (`Additional`: connectors 215, entries 216, type
/// labels 217, signal harnesses 218; AltiumSharp `SchDocReader.cs`
/// 573–668, `HarnessResolver.cs` 22–60; observed on titan): connector
/// bundle points, harness ports and harness sheet entries joined by
/// signal harnesses are a bundle, named by its harness port, else its
/// harness sheet entry, else a net label on it, else a connector's type
/// label; its connectors' entries of one name are one net.
fn harnesses(
    source: &str,
    doc: &SchDoc,
    join: Join,
    defs: &super::harness_file::Defs,
) -> Result<Harnesses, Error> {
    let mut h = Harnesses::default();
    let a = &doc.additional;
    if a.is_empty() {
        return Ok(h);
    }
    let snap_pt = |p: [i64; 2], i: usize| snap_point(p, source, &format!("additional {i}"));
    // Segments of the signal harnesses.
    let mut segs: Vec<(Point, Point)> = Vec::new();
    for (i, r) in a.iter().enumerate() {
        if r.kind != 218 {
            continue;
        }
        let n = r.props.int("LocationCount").clamp(0, 100_000);
        let pts = (1..=n)
            .map(|n| {
                snap_pt(
                    [
                        sch::raw(&r.props, &format!("X{n}")),
                        sch::raw(&r.props, &format!("Y{n}")),
                    ],
                    i,
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        for w in pts.windows(2) {
            if w[0] != w[1] {
                segs.push((w[0], w[1]));
            }
        }
    }
    // Things on the harnesses: (point, what).
    enum On {
        Connector(usize),
        Port(usize, String),
        Entry(String, String),
        Label(String),
    }
    let mut on: Vec<(Point, On)> = Vec::new();
    for (i, r) in a.iter().enumerate() {
        if r.kind != 215 {
            continue;
        }
        let p = &r.props;
        let at = sch::raw_point(p, "Location");
        let w = sch::raw(p, "XSize");
        let y = at[1] - sch::raw(p, "PrimaryConnectionPosition");
        let x = if p.int("HarnessConnectorSide") == 1 {
            at[0] + w
        } else {
            at[0]
        };
        on.push((snap_pt([x, y], i)?, On::Connector(i)));
    }
    for (i, r) in doc.recs.iter().enumerate() {
        let p = &r.props;
        let harness = p.get("HarnessType").is_some_and(|t| !t.trim().is_empty());
        match r.kind {
            18 if harness => {
                let name = p.get("Name").unwrap_or("").trim().to_uppercase();
                let a0 = sch::raw_point(p, "Location");
                let w = sch::count(p, "Width").max(0) * 100_000;
                let b = if p.int("Style") >= 4 {
                    [a0[0], a0[1] + w]
                } else {
                    [a0[0] + w, a0[1]]
                };
                for pt in [a0, b] {
                    on.push((
                        snap_point(pt, source, &format!("record {i}"))?,
                        On::Port(i, name.clone()),
                    ));
                }
            }
            16 if harness => {
                if let Some(o) = r.owner {
                    let at = entry_point(&doc.recs[o].props, p);
                    on.push((
                        snap_point(at, source, &format!("record {i}"))?,
                        On::Entry(
                            p.get("Name").unwrap_or("").trim().to_uppercase(),
                            p.get("HarnessType").unwrap_or("").trim().to_uppercase(),
                        ),
                    ));
                }
            }
            25 => {
                on.push((
                    snap_point(
                        sch::raw_point(p, "Location"),
                        source,
                        &format!("record {i}"),
                    )?,
                    On::Label(p.get("Text").unwrap_or("").trim().to_uppercase()),
                ));
            }
            _ => {}
        }
    }
    // Union-find over segments and things.
    let n = segs.len() + on.len();
    let mut up: Vec<usize> = (0..n).collect();
    fn find(up: &mut [usize], mut i: usize) -> usize {
        while up[i] != i {
            up[i] = up[up[i]];
            i = up[i];
        }
        i
    }
    let unite = |up: &mut Vec<usize>, a: usize, b: usize| {
        let (a, b) = (find(up, a), find(up, b));
        if a != b {
            up[a.max(b)] = a.min(b);
        }
    };
    for i in 0..segs.len() {
        for j in i + 1..segs.len() {
            let (a, b) = (segs[i], segs[j]);
            if on_segment(b.0, a.0, a.1)
                || on_segment(b.1, a.0, a.1)
                || on_segment(a.0, b.0, b.1)
                || on_segment(a.1, b.0, b.1)
            {
                unite(&mut up, i, j);
            }
        }
    }
    let mut touches = vec![false; on.len()];
    for (k, (pt, _)) in on.iter().enumerate() {
        for (i, (a, b)) in segs.iter().enumerate() {
            if on_segment(*pt, *a, *b) {
                unite(&mut up, i, segs.len() + k);
                touches[k] = true;
            }
        }
    }
    // A port's two ends are one thing.
    for k1 in 0..on.len() {
        for k2 in k1 + 1..on.len() {
            if let (On::Port(a, _), On::Port(b, _)) = (&on[k1].1, &on[k2].1)
                && a == b
            {
                unite(&mut up, segs.len() + k1, segs.len() + k2);
            }
        }
    }
    for (k1, (p1, w1)) in on.iter().enumerate() {
        for (k2, (p2, w2)) in on.iter().enumerate().skip(k1 + 1) {
            // A connector's bundle point on a port's end joins with no
            // harness between.
            if p1 == p2 && !matches!((w1, w2), (On::Label(_), _) | (_, On::Label(_))) {
                unite(&mut up, segs.len() + k1, segs.len() + k2);
                touches[k1] = true;
                touches[k2] = true;
            }
        }
    }
    // Bundles: by group, their connectors and names.
    let mut bundles: BTreeMap<usize, Bundle> = BTreeMap::new();
    for (k, (_, w)) in on.iter().enumerate() {
        let g = find(&mut up, segs.len() + k);
        let b = bundles.entry(g).or_default();
        match w {
            On::Connector(i) => b.0.push(*i),
            On::Port(i, name) => {
                b.1.push(name.clone());
                b.4.push(*i);
                b.5.push(
                    doc.recs[*i]
                        .props
                        .get("HarnessType")
                        .unwrap_or("")
                        .trim()
                        .to_uppercase(),
                );
            }
            On::Entry(name, ty) => {
                b.2.push(name.clone());
                b.5.push(ty.clone());
            }
            On::Label(name) if touches[k] => b.3.push(name.clone()),
            On::Label(_) => {}
        }
    }
    let kind = match join {
        Join::Hierarchical | Join::Flat => LabelKind::Local,
        Join::Global => LabelKind::Global,
    };
    let mut synthetic = 0;
    for (g, (conns, ports, entries, labels, port_recs, tys)) in bundles {
        if conns.is_empty() && ports.is_empty() && entries.is_empty() {
            continue;
        }
        let type_label = conns.iter().find_map(|&c| {
            a[c].children
                .iter()
                .map(|&x| &a[x])
                .find(|x| x.kind == 217)
                .and_then(|x| x.props.get("Text"))
                .map(str::trim)
                .filter(|t| !t.is_empty() && *t != "*")
                .map(str::to_uppercase)
        });
        let name = ports
            .first()
            .or(entries.first())
            .or(labels.first())
            .cloned()
            .or(type_label.clone())
            .unwrap_or_else(|| {
                synthetic += 1;
                format!("HARNESS{synthetic}")
            });
        let mut members: Vec<String> = Vec::new();
        // The connectors' entries as written (bus notation kept).
        let mut conn_members: Vec<String> = Vec::new();
        for &c in &conns {
            let at = sch::raw_point(&a[c].props, "Location");
            let w = sch::raw(&a[c].props, "XSize");
            for &e in &a[c].children {
                let ep = &a[e].props;
                if a[e].kind != 216 {
                    continue;
                }
                let m = ep.get("Name").unwrap_or("").trim().to_uppercase();
                if m.is_empty() {
                    continue;
                }
                let d = sch::count(ep, "DistanceFromTop") * 1_000_000
                    + ep.int("DistanceFromTop_Frac1").clamp(-1_000_000, 1_000_000);
                let x = if ep.int("Side") == 1 {
                    at[0] + w
                } else {
                    at[0]
                };
                let pt = snap_pt([x, at[1] - d], e)?;
                h.labels.push(Label {
                    kind,
                    text: format!("{name}.{m}"),
                    at: pt,
                    shape: None,
                    uuid: format!("harness:{e}"),
                });
                if !conn_members.contains(&m) {
                    conn_members.push(m.clone());
                }
                // A bus entry's members, so the group is KiCad's.
                let expanded = crate::kicad::hier::bus_members(&m, &BTreeMap::new())
                    .unwrap_or_else(|| vec![m.clone()]);
                for m in expanded {
                    if !members.contains(&m) {
                        members.push(m);
                    }
                }
            }
        }
        // The type its ports and entries name, else its connector's type
        // label, else the bundle's own name.
        let ty = tys
            .iter()
            .find(|t| !t.is_empty())
            .cloned()
            .or(type_label.clone())
            .unwrap_or_else(|| name.clone());
        let def = defs.get(&ty);
        // No connector here: the members are the type's, from the
        // project's `.Harness` files (titan's sheets pass harnesses
        // through with no connector of their own).
        if members.is_empty() && def.is_some() {
            members = super::harness_file::leaves(&ty, defs, crate::harness::MAX_DEPTH);
        }
        let group = format!("{name}{{{}}}", members.join(" "));
        if !members.is_empty() {
            let typed = match def {
                Some(d) => d.members.iter().map(|m| m.to_uppercase()).collect(),
                None => conn_members.clone(),
            };
            h.types.insert(
                group.clone(),
                HarnessType {
                    name: def.map_or(ty.clone(), |d| d.name.to_uppercase()),
                    members: typed,
                },
            );
        }
        // The bundle's own bus label, where its first thing touches it.
        if let Some((pt, _)) = on
            .iter()
            .enumerate()
            .find(|(k, _)| find(&mut up, segs.len() + k) == g)
            .map(|(_, x)| x)
            && !members.is_empty()
        {
            h.labels.push(Label {
                kind: LabelKind::Local,
                text: group.clone(),
                at: *pt,
                shape: None,
                uuid: format!("bundle:{g}"),
            });
        }
        for i in port_recs {
            h.ports.insert(i, group.clone());
        }
    }
    h.lines = segs
        .into_iter()
        .map(|(a, b)| Line { pts: [a, b] })
        .collect();
    Ok(h)
}

/// A sheet's paper: its `SheetStyle` by KiCad's name, or its custom size
/// (`UseCustomSheet`), width and height swapped in portrait.
pub fn paper(p: &crate::altium::records::Props) -> Paper {
    if p.yes("UseCustomSheet") {
        let (w, h) = (sch::raw(p, "CustomX"), sch::raw(p, "CustomY"));
        let (w, h) = if p.int("WorkspaceOrientation") == 1 {
            (h, w)
        } else {
            (w, h)
        };
        return Paper::User(w * 127 / 50, h * 127 / 50);
    }
    let name = match p.int("SheetStyle") {
        1 => "A3",
        2 => "A2",
        3 => "A1",
        4 => "A0",
        5 => "A",
        6 => "B",
        7 => "C",
        8 => "D",
        9 => "E",
        10 => "USLetter",
        11 => "USLegal",
        12 => "USLedger",
        13 => "A",
        14 => "B",
        15 => "C",
        16 => "D",
        17 => "E",
        _ => "A4",
    };
    Paper::Named(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::altium::sch::{parts, read, tests::schdoc};

    const SHEET: &str = "|RECORD=31|SheetStyle=1";

    #[test]
    fn points_snap_to_whole_dxp_and_a_half_is_refused() {
        assert_eq!(snap(4_960_000, "s", "x").unwrap(), 50 * 254_000);
        assert_eq!(snap(-4_960_000, "s", "x").unwrap(), -50 * 254_000);
        assert_eq!(snap(4_920_000, "s", "x").unwrap(), 49 * 254_000);
        let e = snap(4_950_000, "s", "record 3").unwrap_err();
        assert_eq!(e.code, Code::ImportConnectionAmbiguous);
        assert_eq!(e.details["reason"], "half_grid");
        assert_eq!(e.details["item"], "record 3");
    }

    fn joined(recs: &[&str], join: Join) -> (Translated, crate::kicad::connect::Connect) {
        let d = read(&schdoc(recs, None)).unwrap();
        let ps = parts(&d);
        let t = sheet(
            "a.SchDoc",
            &d,
            &ps,
            join,
            &["GND".to_owned()].into(),
            &Default::default(),
        )
        .unwrap();
        let mut pins = Vec::new();
        for (i, si) in t.sheet.symbols.iter().enumerate() {
            let it = &t.items[&si.lib_name];
            for (n, p) in &it.symbol.as_ref().unwrap().pins {
                pins.push(crate::kicad::connect::PinEnd {
                    symbol: i,
                    number: n.clone(),
                    at: crate::kicad::place::pin_at(
                        si.at,
                        crate::kicad::place::matrix(si.angle, si.mirror),
                        p.at,
                    ),
                });
            }
        }
        let c = crate::kicad::connect::connect(&t.sheet, &pins);
        (t, c)
    }

    #[test]
    fn flat_makes_ports_global_and_net_labels_local() {
        let recs = [
            SHEET,
            "|RECORD=27|LocationCount=2|X1=0|Y1=0|X2=100|Y2=0",
            "|RECORD=25|Location.X=0|Location.Y=0|Text=LOCAL",
            "|RECORD=18|Location.X=100|Location.Y=0|Width=50|Name=BUS|IOType=2",
        ];
        let (t, _) = joined(&recs, Join::Flat);
        let kinds: Vec<(&str, LabelKind)> = t
            .sheet
            .labels
            .iter()
            .map(|l| (l.text.as_str(), l.kind))
            .collect();
        assert!(kinds.contains(&("LOCAL", LabelKind::Local)), "{kinds:?}");
        assert!(
            kinds
                .iter()
                .filter(|k| k.0 == "BUS")
                .all(|k| k.1 == LabelKind::Global),
            "{kinds:?}"
        );
    }

    #[test]
    fn a_sheet_joins_as_altium_joins_it() {
        // A wire (0,0)→(100,0)→(100,50); R1's pin 1 tip on the vertex
        // (100,0), pin 2 tip on the segment at (50,0) drawn 0.4 mil off;
        // R2's pin 1 tip off the wire at (60,10); a wire crossing at x=50
        // with no junction at x=70; a label at (100,50); a power port GND at R2's
        // pin 2 tip; a net label GND on the crossing wire's end.
        let recs = [
            SHEET,
            "|RECORD=1|LibReference=R|UniqueID=A|PartCount=2|CurrentPartId=1",
            "|RECORD=2|OwnerIndex=1|Location.X=110|Location.Y=0|PinLength=10|PinConglomerate=2|Designator=1",
            "|RECORD=2|OwnerIndex=1|Location.X=40|Location.Y=0|Location.Y_Frac=4000|PinLength=10|PinConglomerate=0|Designator=2",
            "|RECORD=34|OwnerIndex=1|Text=R1",
            "|RECORD=1|LibReference=R|UniqueID=B|PartCount=2|CurrentPartId=1",
            "|RECORD=2|OwnerIndex=5|Location.X=60|Location.Y=20|PinLength=10|PinConglomerate=3|Designator=1",
            "|RECORD=2|OwnerIndex=5|Location.X=200|Location.Y=20|PinLength=10|PinConglomerate=3|Designator=2",
            "|RECORD=34|OwnerIndex=5|Text=R2",
            "|RECORD=27|LocationCount=3|X1=0|Y1=0|X2=100|Y2=0|X3=100|Y3=50",
            "|RECORD=27|LocationCount=2|X1=70|Y1=-10|X2=70|Y2=10",
            "|RECORD=25|Location.X=100|Location.Y=50|Text=CLK",
            "|RECORD=17|Location.X=200|Location.Y=10|Text=GND",
            "|RECORD=25|Location.X=70|Location.Y=-10|Text=GND",
        ];
        let (t, mut c) = joined(&recs, Join::Hierarchical);
        let g = c.pin_groups();
        // Pins in item order: R1.1, R1.2, R2.1, R2.2, then power pins.
        assert_eq!(g[0], g[1], "a vertex and a segment's interior");
        assert_ne!(g[0], g[2], "off the wire");
        assert_eq!(t.sheet.labels.len(), 1, "GND's label is the power net");
        assert_eq!(t.sheet.labels[0].kind, LabelKind::Local);
        assert_eq!(c.label_group(0), g[0]);
        let powers: Vec<&SymbolInst> = t
            .sheet
            .symbols
            .iter()
            .filter(|s| s.lib_name == POWER)
            .collect();
        assert_eq!(powers.len(), 2);
        assert_eq!(g[3], g[4], "a power port on a pin's tip");
        assert_ne!(g[1], g[5], "the crossing wire isn't joined");
        let (t, _) = joined(&recs, Join::Global);
        assert_eq!(t.sheet.labels[0].kind, LabelKind::Global);
        assert!(matches!(t.sheet.paper, Some(Paper::Named(ref n)) if n == "A3"));
    }

    #[test]
    fn sheet_entries_sit_on_their_edges() {
        let d = read(&schdoc(
            &[
                SHEET,
                "|RECORD=15|Location.X=100|Location.Y=200|XSize=50|YSize=40|UniqueID=S1",
                "|RECORD=16|OwnerIndex=1|Name=A|DistanceFromTop=1",
                "|RECORD=16|OwnerIndex=1|Name=B|Side=1|DistanceFromTop=2|DistanceFromTop_Frac1=500000",
                "|RECORD=16|OwnerIndex=1|Name=C|Side=3|DistanceFromTop=3",
                "|RECORD=32|OwnerIndex=1|Text=Child",
                "|RECORD=33|OwnerIndex=1|Text=child.SchDoc",
                "|RECORD=15|Location.X=0|Location.Y=0|XSize=50|YSize=40|IsMirrored=T|UniqueID=S2",
                "|RECORD=16|OwnerIndex=7|Name=A|DistanceFromTop=1",
            ],
            None,
        ))
        .unwrap();
        let t = sheet(
            "a",
            &d,
            &[],
            Join::Hierarchical,
            &BTreeSet::new(),
            &Default::default(),
        )
        .unwrap();
        let s = &t.sheet.sheets[0];
        assert_eq!(
            (s.name.as_str(), s.file.as_str()),
            ("Child", "child.SchDoc")
        );
        let at = |x: i64, y: i64| [x * 254_000, y * 254_000];
        assert_eq!(s.pins[0].at, at(100, 190));
        assert_eq!(s.pins[1].at, at(150, 175));
        assert_eq!(s.pins[2].at, at(130, 160));
        assert_eq!(
            t.sheet.sheets[1].pins[0].at,
            at(50, -10),
            "mirrored: on the right"
        );
    }
}

#[cfg(test)]
mod hostile {
    use super::*;
    use crate::altium::records::Props;

    fn props(pairs: &[(&str, &str)]) -> Props {
        Props(
            pairs
                .iter()
                .map(|(k, v)| (k.to_ascii_uppercase(), (*v).to_owned()))
                .collect(),
        )
    }

    #[test]
    fn a_sheet_entry_of_hostile_sizes_neither_overflows_nor_panics() {
        let max = i64::MAX.to_string();
        let min = i64::MIN.to_string();
        let sym = props(&[
            ("XSize", &max),
            ("YSize", &min),
            ("Location.X", &max),
            ("Location.Y", &min),
        ]);
        for side in ["0", "1", "2", "3"] {
            let e = props(&[
                ("DistanceFromTop", &max),
                ("DistanceFromTop_Frac1", &min),
                ("Side", side),
            ]);
            let _ = entry_point(&sym, &e);
        }
    }
}
