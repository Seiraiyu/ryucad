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
    /// Net labels and ports global.
    Global,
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
    let w = sym.int("XSize") * 100_000;
    let h = sym.int("YSize") * 100_000;
    let d = e.int("DistanceFromTop") * 1_000_000 + e.int("DistanceFromTop_Frac1");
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
/// project; `refs` each part's designator to write (by part index).
pub fn sheet(
    source: &str,
    doc: &SchDoc,
    parts: &[Part],
    join: Join,
    power: &BTreeSet<String>,
) -> Result<Translated, Error> {
    let snap_pt = |p: [i64; 2], i: usize| snap_point(p, source, &format!("record {i}"));
    let mut s = Sheet {
        version: 20250114,
        uuid: format!("altium:{source}"),
        ..Sheet::default()
    };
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
                let net = pin.hidden_net.clone().unwrap_or_else(|| pin.name.clone());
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
                let text = p.get("Text").unwrap_or("").trim().to_owned();
                if text.is_empty() {
                    continue;
                }
                let at = snap_pt(sch::raw_point(p, "Location"), i)?;
                if power.contains(&text) {
                    power_at(&mut s, &text, at, format!("label:{i}"));
                } else {
                    s.labels.push(Label {
                        kind: match join {
                            Join::Hierarchical => LabelKind::Local,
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
                let text = p.get("Text").unwrap_or("").trim().to_owned();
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
                let text = p.get("Name").unwrap_or("").trim().to_owned();
                if text.is_empty() {
                    continue;
                }
                let a = sch::raw_point(p, "Location");
                let w = p.int("Width").max(0) * 100_000;
                let b = if p.int("Style") >= 4 {
                    [a[0], a[1] + w]
                } else {
                    [a[0] + w, a[1]]
                };
                for (end, at) in [a, b].into_iter().enumerate() {
                    s.labels.push(Label {
                        kind: match join {
                            Join::Hierarchical => LabelKind::Hierarchical,
                            Join::Global => LabelKind::Global,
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
                        name: e.props.get("Name").unwrap_or("").trim().to_owned(),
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
                    size: [p.int("XSize") * 254_000, p.int("YSize") * 254_000],
                    pins,
                });
            }
            _ => {}
        }
    }
    s.paper = Some(paper(&doc.recs[0].props));
    Ok(Translated {
        sheet: s,
        items,
        stacked,
        uids,
    })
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
        let t = sheet("a.SchDoc", &d, &ps, join, &["GND".to_owned()].into()).unwrap();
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
        let t = sheet("a", &d, &[], Join::Hierarchical, &BTreeSet::new()).unwrap();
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
