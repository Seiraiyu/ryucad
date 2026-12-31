//! `.kicad_pcb` boards (KiCad 6 to 9), read as they are: the layers and
//! stackup, the net table, footprints placed (their bodies read by the
//! footprint reader: `embedded`), tracks, arcs, vias, zones and the
//! board's graphics, every coordinate in nanometres with y up (KiCad's
//! points down: negated as read) and angles counterclockwise in
//! millidegrees.

use super::Notes;
use super::sexpr::{self, Sexpr, unreadable};
use crate::error::{Code, Error, Result};
use std::collections::BTreeMap;

/// The newest board format read, as KiCad 10.0.9 writes it.
pub const BOARD_VERSION: u64 = 20260206;

pub type Point = [i64; 2];

/// A stackup layer: its name, type (`copper`, `core`, `prepreg`, …) and
/// what it says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StackItem {
    pub name: String,
    pub kind: String,
    pub thickness: Option<i64>,
    pub material: Option<String>,
    /// Relative permittivity and loss tangent, in millionths.
    pub epsilon_r: Option<i64>,
    pub loss_tangent: Option<i64>,
    /// A dielectric's further sublayers (`addsublayer`), each its own.
    pub sublayers: Vec<StackItem>,
}

/// A track's or via's net: KiCad 9's number, or a later KiCad's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetId {
    Number(u32),
    Name(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub uuid: String,
    pub start: Point,
    pub end: Point,
    /// Through this point, for an arc.
    pub mid: Option<Point>,
    pub width: i64,
    pub layer: String,
    pub net: NetId,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Via {
    pub uuid: String,
    pub at: Point,
    pub size: i64,
    pub drill: i64,
    pub layers: (String, String),
    pub net: NetId,
    /// `blind` or `micro`, when it is one.
    pub kind: Option<String>,
    /// `remove_unused_layers` and `keep_end_layers` (ryueda 22.B).
    pub unused: crate::footprint::Unused,
    /// `padstack`'s sizes: `Inner` (every inner layer), `B.Cu`, or named
    /// layers (ryueda 22.B).
    pub stack: Vec<(String, i64)>,
    /// Its own filling and capping, where it says either (KiCad 9's
    /// IPC-4761 protection; ryueda 23.C): both `yes` is protected.
    pub protected: Option<bool>,
    /// Its own tenting, front and back, where it says (ryueda 25.B).
    pub tented: [Option<bool>; 2],
}

/// A zone: a copper pour, or a rule area (`keepout`).
#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    pub uuid: String,
    /// Its name, which custom rules know a rule area by; often empty.
    pub name: String,
    pub net: NetId,
    pub layers: Vec<String>,
    pub priority: i64,
    /// `None` (thermal), `yes` (solid), `no`, `thru_hole_only`.
    pub connect: Option<String>,
    pub clearance: Option<i64>,
    pub min_thickness: Option<i64>,
    pub thermal_gap: Option<i64>,
    pub thermal_bridge: Option<i64>,
    pub island_removal: Option<i64>,
    /// The outline: points, and where an arc passes (`(arc (start) (mid)
    /// (end))` in KiCad 7's `pts`): each `(point, Some(mid))` ends an arc.
    pub polygon: Vec<(Point, Option<Point>)>,
    /// A rule area's restrictions: what is `not_allowed`.
    pub keepout: Option<Vec<String>>,
    /// A teardrop KiCad 8 and 9 made (`(attr (teardrop …))`).
    pub teardrop: bool,
}

/// A board file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pcb {
    pub version: u64,
    pub thickness: Option<i64>,
    /// Copper layers, top first: `F.Cu`, `In1.Cu` …, `B.Cu`.
    pub copper: Vec<String>,
    pub stackup: Vec<StackItem>,
    pub pad_to_mask: Option<i64>,
    pub pad_to_paste: Option<i64>,
    /// KiCad 9's setup: every via filled and capped (`filling yes`,
    /// `capping yes`; ryueda 23.C).
    pub via_protected: bool,
    /// The setup's via tenting, front and back (ryueda 25.B): KiCad 9's
    /// `tenting`, else the plot options' `viasonmask`; tented where
    /// neither says.
    pub via_tented: [Option<bool>; 2],
    pub nets: BTreeMap<u32, String>,
    /// Groups by name, each its members' UUIDs.
    pub groups: Vec<(String, Vec<String>)>,
    /// Footprints as read, for the footprint reader.
    pub footprints: Vec<Sexpr>,
    pub segments: Vec<Segment>,
    pub vias: Vec<Via>,
    pub zones: Vec<Zone>,
    /// The board's graphics (`gr_line`, `gr_arc`, `gr_text` …), each with
    /// its layer, as read.
    pub graphics: Vec<(String, Sexpr)>,
    /// Dimensions, images and the like: how many, by what they are.
    pub dropped: BTreeMap<String, usize>,
}

impl Pcb {
    /// A net's name.
    pub fn net_name(&self, n: &NetId) -> Option<String> {
        match n {
            NetId::Number(0) => None,
            NetId::Number(k) => self.nets.get(k).cloned().filter(|s| !s.is_empty()),
            NetId::Name(s) if s.is_empty() => None,
            NetId::Name(s) => Some(s.clone()),
        }
    }
}

pub fn point(node: &Sexpr, notes: &mut Notes) -> Result<Point> {
    Ok([notes.mm_at(node, 0, "x")?, -notes.mm_at(node, 1, "y")?])
}

pub fn point_of(node: &Sexpr, name: &str, notes: &mut Notes) -> Result<Point> {
    match node.child(name) {
        Some(c) => point(c, notes),
        None => Err(unreadable(node.pos(), format!("({name} …) is missing"))),
    }
}

fn mm_of(node: &Sexpr, name: &str, notes: &mut Notes) -> Result<Option<i64>> {
    match node.child(name) {
        Some(c) => Ok(Some(notes.mm_at(c, 0, name)?)),
        None => Ok(None),
    }
}

/// A `yes`/`no` child's value (KiCad 9's via protection).
fn yes_no(node: &Sexpr, head: &str) -> Option<bool> {
    match node
        .child(head)
        .and_then(|c| c.items().first())
        .and_then(Sexpr::text)
    {
        Some("yes") => Some(true),
        Some("no") => Some(false),
        _ => None,
    }
}

/// `tenting`'s sides, front then back: KiCad 9's `(tenting front back)`,
/// `(tenting none)`, or KiCad 10's `(tenting (front yes) (back no))`. A
/// side is `None` where it is left to the board (ryueda 25.B).
fn tenting(node: &Sexpr) -> [Option<bool>; 2] {
    let Some(t) = node.child("tenting") else {
        return [None, None];
    };
    ["front", "back"].map(|side| match t.child(side) {
        Some(_) => yes_no(t, side),
        None if t.items().iter().any(|i| i.head().is_some()) => None,
        None => Some(t.items().iter().any(|i| i.text() == Some(side))),
    })
}

fn text_of(node: &Sexpr, name: &str) -> Option<String> {
    node.child(name)
        .and_then(|c| c.items().first())
        .and_then(Sexpr::text)
        .map(str::to_owned)
}

fn uuid(node: &Sexpr) -> String {
    text_of(node, "uuid")
        .or_else(|| text_of(node, "tstamp"))
        .unwrap_or_default()
}

/// An item's `(net …)`.
pub fn net_of(node: &Sexpr) -> NetId {
    net(node)
}

fn net(node: &Sexpr) -> NetId {
    match node.child("net").and_then(|n| n.items().first()) {
        Some(Sexpr::Str(s, _)) => NetId::Name(s.clone()),
        Some(Sexpr::Atom(a, _)) => a
            .parse()
            .map(NetId::Number)
            .unwrap_or_else(|_| NetId::Name(a.clone())),
        _ => NetId::Number(0),
    }
}

/// A ratio as KiCad writes it (`4.5`), in millionths.
fn ppm(node: &Sexpr, name: &str, notes: &mut Notes) -> Result<Option<i64>> {
    match node.child(name).and_then(|c| c.items().first()) {
        Some(v) => Ok(Some(notes.scaled(v, 1_000_000)?)),
        None => Ok(None),
    }
}

fn stack_item(node: &Sexpr, notes: &mut Notes) -> Result<StackItem> {
    let mut it = StackItem {
        name: node.arg(0, "the layer's name")?.to_owned(),
        kind: text_of(node, "type").unwrap_or_default(),
        thickness: mm_of(node, "thickness", notes)?,
        material: text_of(node, "material"),
        epsilon_r: ppm(node, "epsilon_r", notes)?,
        loss_tangent: ppm(node, "loss_tangent", notes)?,
        sublayers: Vec::new(),
    };
    // `(addsublayer)` starts the next sublayer: its fields follow it.
    let mut sub: Option<StackItem> = None;
    for c in node.items() {
        match c.head().or(c.text()) {
            Some("addsublayer") => {
                if let Some(s) = sub.take() {
                    it.sublayers.push(s);
                }
                sub = Some(StackItem {
                    name: it.name.clone(),
                    kind: it.kind.clone(),
                    ..StackItem::default()
                });
            }
            Some("thickness") if sub.is_some() => {
                sub.as_mut().expect("some").thickness = Some(notes.mm_at(c, 0, "thickness")?);
            }
            Some("material") if sub.is_some() => {
                sub.as_mut().expect("some").material = c.arg(0, "material").ok().map(str::to_owned);
            }
            Some("epsilon_r") if sub.is_some() => {
                let v = c
                    .items()
                    .first()
                    .map(|v| notes.scaled(v, 1_000_000))
                    .transpose()?;
                sub.as_mut().expect("some").epsilon_r = v;
            }
            Some("loss_tangent") if sub.is_some() => {
                let v = c
                    .items()
                    .first()
                    .map(|v| notes.scaled(v, 1_000_000))
                    .transpose()?;
                sub.as_mut().expect("some").loss_tangent = v;
            }
            _ => {}
        }
    }
    if let Some(s) = sub {
        it.sublayers.push(s);
    }
    Ok(it)
}

fn zone(node: &Sexpr, notes: &mut Notes) -> Result<Zone> {
    let mut layers: Vec<String> = Vec::new();
    if let Some(l) = node.child("layer") {
        layers.push(l.arg(0, "the zone's layer")?.to_owned());
    }
    if let Some(l) = node.child("layers") {
        layers.extend(l.items().iter().filter_map(Sexpr::text).map(str::to_owned));
    }
    let connect = node.child("connect_pads");
    let fill = node.child("fill");
    let mut polygon = Vec::new();
    if let Some(p) = node.child("polygon").and_then(|p| p.child("pts")) {
        for item in p.items() {
            match item.head() {
                Some("xy") => polygon.push((point(item, notes)?, None)),
                Some("arc") => {
                    let start = point_of(item, "start", notes)?;
                    let mid = point_of(item, "mid", notes)?;
                    let end = point_of(item, "end", notes)?;
                    if polygon.last().map(|(p, _)| *p) != Some(start) {
                        polygon.push((start, None));
                    }
                    polygon.push((end, Some(mid)));
                }
                _ => {}
            }
        }
    }
    let keepout = node.child("keepout").map(|k| {
        k.items()
            .iter()
            .filter(|c| c.items().first().and_then(Sexpr::text) == Some("not_allowed"))
            .filter_map(|c| c.head().map(str::to_owned))
            .collect()
    });
    Ok(Zone {
        uuid: uuid(node),
        name: text_of(node, "name").unwrap_or_default(),
        net: net(node),
        layers,
        priority: match node.child("priority") {
            Some(p) => p.arg(0, "the priority")?.parse().unwrap_or(0),
            None => 0,
        },
        connect: connect.and_then(|c| c.items().first().and_then(Sexpr::text).map(str::to_owned)),
        // A clearance of 0 is no zone rule of its own: the net's.
        clearance: match connect {
            Some(c) => mm_of(c, "clearance", notes)?.filter(|v| *v > 0),
            None => None,
        },
        min_thickness: mm_of(node, "min_thickness", notes)?,
        thermal_gap: match fill {
            Some(f) => mm_of(f, "thermal_gap", notes)?,
            None => None,
        },
        thermal_bridge: match fill {
            Some(f) => mm_of(f, "thermal_bridge_width", notes)?,
            None => None,
        },
        island_removal: fill
            .and_then(|f| text_of(f, "island_removal_mode"))
            .and_then(|s| s.parse().ok()),
        polygon,
        keepout,
        teardrop: node
            .child("attr")
            .and_then(|a| a.child("teardrop"))
            .is_some(),
    })
}

/// Reads a `.kicad_pcb` file. KiCad 4's `PCBNEW-BOARD` is
/// `kicad_legacy_unsupported`; anything not a `kicad_pcb` list is
/// `kicad_unreadable`.
pub fn read(text: &str) -> Result<(Pcb, Notes)> {
    if text.trim_start().starts_with("PCBNEW-BOARD") {
        return Err(Error::new(
            Code::KicadLegacyUnsupported,
            "a KiCad 4 board; open and save it in KiCad 6 or later",
        ));
    }
    let top = sexpr::parse(text)?;
    if top.head() != Some("kicad_pcb") {
        return Err(unreadable(top.pos(), "not a KiCad board (kicad_pcb)"));
    }
    let mut notes = Notes::default();
    let mut b = Pcb {
        version: super::version(&top, BOARD_VERSION, &mut notes)?.unwrap_or(0),
        ..Pcb::default()
    };
    for node in top.items() {
        let Some(head) = node.head() else {
            return Err(unreadable(node.pos(), "a list was expected"));
        };
        match head {
            "general" => b.thickness = mm_of(node, "thickness", &mut notes)?,
            "layers" => {
                let mut inner: Vec<(u32, String)> = Vec::new();
                let (mut front, mut back) = (false, false);
                for l in node.items() {
                    let Some(name) = l.items().first().and_then(Sexpr::text) else {
                        continue;
                    };
                    match name {
                        "F.Cu" => front = true,
                        "B.Cu" => back = true,
                        _ => {
                            if let Some(k) =
                                name.strip_prefix("In").and_then(|r| r.strip_suffix(".Cu"))
                                && let Ok(k) = k.parse()
                            {
                                inner.push((k, name.to_owned()));
                            }
                        }
                    }
                }
                inner.sort();
                if front {
                    b.copper.push("F.Cu".into());
                }
                b.copper.extend(inner.into_iter().map(|(_, n)| n));
                if back {
                    b.copper.push("B.Cu".into());
                }
            }
            "setup" => {
                if let Some(s) = node.child("stackup") {
                    for l in s.children("layer") {
                        b.stackup.push(stack_item(l, &mut notes)?);
                    }
                }
                b.pad_to_mask = mm_of(node, "pad_to_mask_clearance", &mut notes)?;
                b.pad_to_paste = mm_of(node, "pad_to_paste_clearance", &mut notes)?;
                b.via_protected =
                    yes_no(node, "filling") == Some(true) && yes_no(node, "capping") == Some(true);
                b.via_tented = tenting(node);
                // Before KiCad 9: vias plotted on the mask are open.
                if b.via_tented == [None, None]
                    && let Some(open) = node
                        .child("pcbplotparams")
                        .and_then(|p| text_of(p, "viasonmask"))
                {
                    b.via_tented = [Some(!matches!(open.as_str(), "yes" | "true")); 2];
                }
            }
            "net" => {
                let n: u32 = node
                    .arg(0, "the net's number")?
                    .parse()
                    .map_err(|_| unreadable(node.pos(), "a net's number"))?;
                b.nets
                    .insert(n, node.arg(1, "the net's name").unwrap_or("").to_owned());
            }
            "footprint" => b.footprints.push(node.clone()),
            "module" => {
                return Err(Error::new(
                    Code::KicadLegacyUnsupported,
                    "a KiCad 5 board (module); open and save it in KiCad 6 or later",
                ));
            }
            "segment" | "arc" => b.segments.push(Segment {
                uuid: uuid(node),
                start: point_of(node, "start", &mut notes)?,
                end: point_of(node, "end", &mut notes)?,
                mid: match head {
                    "arc" => Some(point_of(node, "mid", &mut notes)?),
                    _ => None,
                },
                width: mm_of(node, "width", &mut notes)?.unwrap_or(0),
                layer: text_of(node, "layer").unwrap_or_default(),
                net: net(node),
            }),
            "via" => {
                let layers: Vec<String> = node
                    .child("layers")
                    .map(|l| {
                        l.items()
                            .iter()
                            .filter_map(Sexpr::text)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                let kind = node
                    .items()
                    .iter()
                    .filter_map(Sexpr::text)
                    .find(|t| matches!(*t, "blind" | "micro"))
                    .map(str::to_owned);
                let flag = |h: &str| {
                    node.child(h)
                        .and_then(|c| c.items().first())
                        .and_then(Sexpr::text)
                        == Some("yes")
                };
                let unused = match (flag("remove_unused_layers"), flag("keep_end_layers")) {
                    (true, true) => crate::footprint::Unused::RemoveKeepEnds,
                    (true, false) => crate::footprint::Unused::Remove,
                    _ => crate::footprint::Unused::Keep,
                };
                let mut stack = Vec::new();
                if let Some(ps) = node.child("padstack") {
                    for l in ps.items().iter().filter(|c| c.head() == Some("layer")) {
                        if let (Some(name), Some(size)) = (
                            l.items().first().and_then(Sexpr::text),
                            mm_of(l, "size", &mut notes)?,
                        ) {
                            stack.push((name.to_owned(), size));
                        }
                    }
                }
                b.vias.push(Via {
                    unused,
                    stack,
                    protected: match (yes_no(node, "filling"), yes_no(node, "capping")) {
                        (None, None) => None,
                        (f, c) => Some(f == Some(true) && c == Some(true)),
                    },
                    tented: tenting(node),
                    uuid: uuid(node),
                    at: point_of(node, "at", &mut notes)?,
                    size: mm_of(node, "size", &mut notes)?.unwrap_or(0),
                    drill: mm_of(node, "drill", &mut notes)?.unwrap_or(0),
                    layers: (
                        layers.first().cloned().unwrap_or_else(|| "F.Cu".into()),
                        layers.last().cloned().unwrap_or_else(|| "B.Cu".into()),
                    ),
                    net: net(node),
                    kind,
                });
            }
            "zone" => b.zones.push(zone(node, &mut notes)?),
            h if h.starts_with("gr_") => {
                let layer = text_of(node, "layer").unwrap_or_default();
                b.graphics.push((layer, node.clone()));
            }
            "dimension" | "image" | "target" | "table" | "generated" => {
                *b.dropped.entry(head.to_owned()).or_default() += 1;
            }
            // Groups' members stay, and rules name them.
            "group" => b.groups.push((
                node.arg(0, "").unwrap_or("").to_owned(),
                node.child("members")
                    .map(|m| m.items().iter().filter_map(Sexpr::text))
                    .into_iter()
                    .flatten()
                    .map(str::to_owned)
                    .collect(),
            )),
            // Bookkeeping and the editor's settings.
            "version" | "generator" | "generator_version" | "paper" | "title_block"
            | "embedded_fonts" | "embedded_files" | "property" => {}
            h => notes.ignore(h),
        }
    }
    Ok((b, notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ryueda 25.B: the board's via tenting in each file's words.
    #[test]
    fn the_setups_via_tenting_is_read() {
        let read_setup = |s: &str| {
            read(&format!("(kicad_pcb (version 20241229) (setup {s}))"))
                .unwrap()
                .0
                .via_tented
        };
        let (y, n) = (Some(true), Some(false));
        for (text, want) in [
            ("", [None, None]),
            ("(tenting front back)", [y, y]),
            ("(tenting none)", [n, n]),
            ("(tenting (front yes) (back no))", [y, n]),
            ("(pcbplotparams (viasonmask false))", [y, y]),
            ("(pcbplotparams (viasonmask yes))", [n, n]),
            (
                "(tenting front back) (pcbplotparams (viasonmask yes))",
                [y, y],
            ),
        ] {
            assert_eq!(read_setup(text), want, "{text}");
        }
    }

    const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew")
      (general (thickness 1.6))
      (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
      (setup
        (stackup
          (layer "F.SilkS" (type "Top Silk Screen"))
          (layer "F.Cu" (type "copper") (thickness 0.035))
          (layer "dielectric 1" (type "prepreg") (thickness 0.2104) (material "FR4") (epsilon_r 4.4) (loss_tangent 0.02))
          (layer "In1.Cu" (type "copper") (thickness 0.0152))
          (layer "dielectric 2" (type "core") (thickness 0.5) (material "FR4") (epsilon_r 4.6) (loss_tangent 0.02)
            addsublayer (thickness 0.5) (material "FR4") (epsilon_r 4.6) (loss_tangent 0.02))
          (layer "B.Cu" (type "copper") (thickness 0.035)))
        (pad_to_mask_clearance 0.05))
      (net 0 "") (net 1 "GND") (net 2 "SDA")
      (footprint "Ryu_Test:R_0402" (layer "F.Cu") (at 10 10 90))
      (gr_line (start 0 0) (end 30 0) (stroke (width 0.05) (type default)) (layer "Edge.Cuts") (uuid "g1"))
      (gr_text "hello" (at 5 5 0) (layer "F.SilkS") (uuid "t1"))
      (segment (start 1 2) (end 3 2) (width 0.25) (layer "In1.Cu") (net 2) (uuid "s1"))
      (arc (start 3 2) (mid 4 3) (end 5 2) (width 0.25) (layer "F.Cu") (net "SDA") (uuid "a1"))
      (via (at 5 2) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 2) (uuid "v1"))
      (via blind (at 6 2) (size 0.6) (drill 0.3) (layers "F.Cu" "In2.Cu") (net 2) (uuid "v2"))
      (zone (net 1) (net_name "GND") (layers "F.Cu" "B.Cu") (uuid "z1") (priority 2)
        (connect_pads yes (clearance 0.3)) (min_thickness 0.25)
        (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.4) (island_removal_mode 1))
        (polygon (pts (xy 0 0) (xy 10 0) (arc (start 10 0) (mid 11 5) (end 10 10)) (xy 0 10))))
      (zone (net 0) (net_name "") (layers "*.Cu") (uuid "k1")
        (keepout (tracks not_allowed) (vias not_allowed) (pads allowed) (copperpour not_allowed) (footprints allowed))
        (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1))))
      (dimension (type aligned) (layer "Dwgs.User")))"#;

    #[test]
    fn a_board_reads_its_items() {
        let (b, _) = read(BOARD).unwrap();
        assert_eq!(b.version, 20241229);
        assert_eq!(b.copper, ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"]);
        assert_eq!(b.thickness, Some(1_600_000));
        assert_eq!(b.pad_to_mask, Some(50_000));
        assert_eq!(b.stackup.len(), 6);
        let d1 = &b.stackup[2];
        assert_eq!(
            (d1.thickness, d1.epsilon_r, d1.loss_tangent),
            (Some(210_400), Some(4_400_000), Some(20_000))
        );
        assert_eq!(b.stackup[4].sublayers.len(), 1);
        assert_eq!(b.nets[&2], "SDA");
        assert_eq!(b.footprints.len(), 1);
        assert_eq!(b.segments[0].start, [1_000_000, -2_000_000]);
        assert_eq!(b.segments[1].mid, Some([4_000_000, -3_000_000]));
        assert_eq!(b.net_name(&b.segments[1].net).as_deref(), Some("SDA"));
        assert_eq!(b.net_name(&b.segments[0].net).as_deref(), Some("SDA"));
        assert_eq!(b.vias[1].kind.as_deref(), Some("blind"));
        assert_eq!(b.vias[1].layers.1, "In2.Cu");
        let z = &b.zones[0];
        assert_eq!(
            (z.priority, z.connect.as_deref(), z.clearance),
            (2, Some("yes"), Some(300_000))
        );
        assert_eq!(z.polygon.len(), 4);
        assert_eq!(
            z.polygon[2],
            ([10_000_000, -10_000_000], Some([11_000_000, -5_000_000]))
        );
        assert_eq!(
            b.zones[1].keepout.as_deref(),
            Some(
                &[
                    "tracks".to_owned(),
                    "vias".to_owned(),
                    "copperpour".to_owned()
                ][..]
            )
        );
        assert_eq!(b.graphics.len(), 2);
        assert_eq!(b.dropped["dimension"], 1);
    }

    #[test]
    fn legacy_and_foreign_boards_are_refused() {
        assert_eq!(
            read("PCBNEW-BOARD Version 1\n").unwrap_err().code,
            Code::KicadLegacyUnsupported
        );
        assert_eq!(read("(kicad_sch)").unwrap_err().code, Code::KicadUnreadable);
    }

    #[test]
    fn via_protection_is_read_from_the_setup_and_each_via() {
        // KiCad 9's IPC-4761 protection (ryueda 23.C, #1709): filling and
        // capping both yes is a protected via.
        let text = r#"(kicad_pcb (version 20241229) (generator "pcbnew")
          (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
          (setup (tenting front back) (capping yes) (filling yes))
          (net 0 "") (net 1 "GND")
          (via (at 1 1) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (capping no) (filling yes) (net 1) (uuid "v1"))
          (via (at 2 1) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (capping yes) (filling yes) (net 1) (uuid "v2"))
          (via (at 3 1) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 1) (uuid "v3")))"#;
        let b = read(text).unwrap().0;
        assert!(b.via_protected);
        assert_eq!(
            b.vias.iter().map(|v| v.protected).collect::<Vec<_>>(),
            [Some(false), Some(true), None]
        );
        let b = read(&text.replace(
            "(capping yes) (filling yes))",
            "(capping no) (filling yes))",
        ))
        .unwrap()
        .0;
        assert!(!b.via_protected);
    }
}
