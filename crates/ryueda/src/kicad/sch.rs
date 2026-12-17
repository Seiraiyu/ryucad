//! `.kicad_sch` schematics (KiCad 6 to 9), read as they are: symbols
//! placed, wires, buses, junctions, labels, no-connects and sheet
//! symbols, every coordinate in nanometres with y pointing up (KiCad's
//! points down: negated as read). What a sheet means (its nets, its
//! hierarchy) is worked out elsewhere (`connect`, `hier`).

use super::sexpr::{self, Sexpr, unreadable};
use super::{Notes, yes};
use crate::error::{Code, Error, Result};

/// The newest schematic format read, as KiCad 10.0.9 writes it.
pub const SCHEMATIC_VERSION: u64 = 20260306;
/// KiCad 8's first schematic format: from it on, a power symbol's net is
/// its value; before, its hidden pin's name.
pub const POWER_BY_VALUE: u64 = 20231120;

/// A point in nanometres, y up.
pub type Point = [i64; 2];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mirror {
    #[default]
    None,
    /// `(mirror x)`: about the x axis, y negated.
    X,
    /// `(mirror y)`: about the y axis, x negated.
    Y,
}

/// A sheet's paper: a size KiCad names (`A4`, `USLetter`), or `User`'s
/// width and height.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Paper {
    Named(String),
    User(i64, i64),
}

/// A symbol's instance at one occurrence path (KiCad 7 on, in the
/// symbol; KiCad 6, in the root's `symbol_instances`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceRef {
    /// The occurrence path: `/<root uuid>/<sheet uuid>…` (KiCad 7 on), or
    /// `/<sheet uuid>…/<symbol uuid>` (KiCad 6).
    pub path: String,
    pub reference: String,
    pub unit: Option<u32>,
    /// KiCad 6 keeps these per instance.
    pub value: Option<String>,
    pub footprint: Option<String>,
}

/// A symbol placed on the sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct SymbolInst {
    /// `Device:R`.
    pub lib_id: String,
    /// The `lib_symbols` entry it draws: `lib_name` when the sheet keeps
    /// its own copy under another name, else `lib_id`.
    pub lib_name: String,
    pub at: Point,
    /// 0, 90, 180 or 270.
    pub angle: u16,
    pub mirror: Mirror,
    pub unit: u32,
    pub uuid: String,
    pub properties: Vec<(String, String)>,
    pub dnp: bool,
    pub in_bom: bool,
    pub on_board: bool,
    pub instances: Vec<InstanceRef>,
}

impl SymbolInst {
    pub fn property(&self, name: &str) -> Option<&str> {
        self.properties
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelKind {
    Local,
    Global,
    Hierarchical,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    pub kind: LabelKind,
    pub text: String,
    pub at: Point,
    /// `input`, `output`, `bidirectional`, `tri_state`, `passive` for
    /// global and hierarchical labels.
    pub shape: Option<String>,
    pub uuid: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetPin {
    pub name: String,
    pub shape: String,
    pub at: Point,
}

/// A sheet symbol: a child sheet placed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetSym {
    pub uuid: String,
    pub name: String,
    /// The child's file, relative to this one's folder.
    pub file: String,
    pub at: Point,
    pub size: [i64; 2],
    pub pins: Vec<SheetPin>,
}

/// A wire or a bus: its two ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub pts: [Point; 2],
}

/// A bus entry: its corner and the other end (`at` + `size`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BusEntry {
    pub at: Point,
    pub end: Point,
}

/// One schematic file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    pub version: u64,
    pub uuid: String,
    pub paper: Option<Paper>,
    /// `lib_symbols`, as read (the symbol reader takes them).
    pub lib_symbols: Option<Sexpr>,
    pub symbols: Vec<SymbolInst>,
    pub wires: Vec<Line>,
    pub buses: Vec<Line>,
    pub bus_entries: Vec<BusEntry>,
    pub junctions: Vec<Point>,
    pub no_connects: Vec<Point>,
    pub labels: Vec<Label>,
    pub sheets: Vec<SheetSym>,
    /// `bus_alias`es: a name and its members.
    pub bus_aliases: Vec<(String, Vec<String>)>,
    /// KiCad 6's `symbol_instances`, in the root.
    pub root_instances: Vec<InstanceRef>,
    /// Its title block's fields as properties (plan 18.A): `title`,
    /// `date`, `rev`, `organisation` (KiCad's company), `comment<n>`; an
    /// Altium sheet's parameters likewise.
    pub title: std::collections::BTreeMap<String, String>,
}

fn point(node: &Sexpr, notes: &mut Notes) -> Result<Point> {
    let x = notes.mm_at(node, 0, "x")?;
    let y = notes.mm_at(node, 1, "y")?;
    Ok([x, -y])
}

fn at_of(node: &Sexpr, notes: &mut Notes) -> Result<(Point, u16)> {
    let at = node
        .child("at")
        .ok_or_else(|| unreadable(node.pos(), "its place (at) is missing"))?;
    let p = point(at, notes)?;
    let angle = match at.items().get(2) {
        None => 0,
        Some(a) => {
            let m = notes.deg(a)?;
            match m.rem_euclid(360_000) {
                0 => 0,
                90_000 => 90,
                180_000 => 180,
                270_000 => 270,
                _ => {
                    return Err(unreadable(
                        a.pos(),
                        format!(
                            "an angle of {} degrees: schematics turn by quarters",
                            m as f64 / 1000.0
                        ),
                    ));
                }
            }
        }
    };
    Ok((p, angle))
}

fn pts(node: &Sexpr, notes: &mut Notes) -> Result<Vec<Point>> {
    let p = node
        .child("pts")
        .ok_or_else(|| unreadable(node.pos(), "its points (pts) are missing"))?;
    p.children("xy").map(|xy| point(xy, notes)).collect()
}

fn line(node: &Sexpr, notes: &mut Notes) -> Result<Line> {
    let p = pts(node, notes)?;
    match p.as_slice() {
        [a, b] => Ok(Line { pts: [*a, *b] }),
        _ => Err(unreadable(node.pos(), "a wire or bus has two points")),
    }
}

fn uuid(node: &Sexpr) -> String {
    node.child("uuid")
        .and_then(|u| u.items().first())
        .and_then(Sexpr::text)
        .unwrap_or_default()
        .to_owned()
}

fn flag(node: &Sexpr, name: &str, default: bool) -> bool {
    node.child(name).map_or(default, yes)
}

fn instance_ref(path: &Sexpr) -> Result<InstanceRef> {
    let text = |n: &str| {
        path.child(n)
            .and_then(|c| c.items().first())
            .and_then(Sexpr::text)
            .map(str::to_owned)
    };
    Ok(InstanceRef {
        path: path.arg(0, "the instance's path")?.to_owned(),
        reference: text("reference").unwrap_or_default(),
        unit: text("unit").and_then(|u| u.parse().ok()),
        value: text("value"),
        footprint: text("footprint"),
    })
}

fn symbol(node: &Sexpr, notes: &mut Notes) -> Result<SymbolInst> {
    let lib_id = node
        .child("lib_id")
        .ok_or_else(|| {
            unreadable(
                node.pos(),
                "a placed symbol names its library symbol (lib_id)",
            )
        })?
        .arg(0, "the lib_id")?
        .to_owned();
    let lib_name = match node.child("lib_name") {
        Some(n) => n.arg(0, "the lib_name")?.to_owned(),
        None => lib_id.clone(),
    };
    let (at, angle) = at_of(node, notes)?;
    let mirror = match node
        .child("mirror")
        .and_then(|m| m.items().first())
        .and_then(Sexpr::text)
    {
        None => Mirror::None,
        Some("x") => Mirror::X,
        Some("y") => Mirror::Y,
        Some(m) => return Err(unreadable(node.pos(), format!("mirror {m}: x or y"))),
    };
    let unit = match node.child("unit") {
        Some(u) => u
            .arg(0, "the unit")?
            .parse()
            .map_err(|_| unreadable(u.pos(), "a unit is a number"))?,
        None => 1,
    };
    let mut properties = Vec::new();
    for p in node.children("property") {
        properties.push((
            p.arg(0, "the property's name")?.to_owned(),
            p.arg(1, "the property's value")?.to_owned(),
        ));
    }
    let mut instances = Vec::new();
    if let Some(i) = node.child("instances") {
        for project in i.children("project") {
            for path in project.children("path") {
                instances.push(instance_ref(path)?);
            }
        }
    }
    for child in node.items() {
        match child.head() {
            Some(
                "lib_id" | "lib_name" | "at" | "mirror" | "unit" | "uuid" | "property" | "pin"
                | "instances" | "in_bom" | "on_board" | "dnp" | "exclude_from_sim"
                | "fields_autoplaced" | "convert" | "body_style" | "default_instance",
            ) => {}
            Some(h) => notes.ignore(format!("symbol.{h}")),
            None => {}
        }
    }
    Ok(SymbolInst {
        lib_id,
        lib_name,
        at,
        angle,
        mirror,
        unit,
        uuid: uuid(node),
        properties,
        dnp: flag(node, "dnp", false),
        in_bom: flag(node, "in_bom", true),
        on_board: flag(node, "on_board", true),
        instances,
    })
}

fn label(node: &Sexpr, kind: LabelKind, notes: &mut Notes) -> Result<Label> {
    let (at, _) = at_of(node, notes)?;
    let shape = match node.child("shape") {
        Some(s) => Some(s.arg(0, "the shape")?.to_owned()),
        None => None,
    };
    Ok(Label {
        kind,
        text: node.arg(0, "the label's text")?.to_owned(),
        at,
        shape,
        uuid: uuid(node),
    })
}

fn sheet_sym(node: &Sexpr, notes: &mut Notes) -> Result<SheetSym> {
    let at = node
        .child("at")
        .ok_or_else(|| unreadable(node.pos(), "a sheet's place (at) is missing"))?;
    let at = point(at, notes)?;
    let size = node
        .child("size")
        .ok_or_else(|| unreadable(node.pos(), "a sheet's size is missing"))?;
    let size = [
        notes.mm_at(size, 0, "width")?,
        notes.mm_at(size, 1, "height")?,
    ];
    let prop = |names: &[&str]| -> Option<String> {
        node.children("property")
            .find(|p| p.arg(0, "").is_ok_and(|n| names.contains(&n)))
            .and_then(|p| p.arg(1, "").ok())
            .map(str::to_owned)
    };
    let name = prop(&["Sheetname", "Sheet name"]).unwrap_or_default();
    let file = prop(&["Sheetfile", "Sheet file"])
        .ok_or_else(|| unreadable(node.pos(), "a sheet names its file (Sheetfile)"))?;
    let mut pins = Vec::new();
    for p in node.children("pin") {
        let (pat, _) = at_of(p, notes)?;
        pins.push(SheetPin {
            name: p.arg(0, "the sheet pin's name")?.to_owned(),
            shape: p
                .arg(1, "the sheet pin's shape")
                .unwrap_or("passive")
                .to_owned(),
            at: pat,
        });
    }
    Ok(SheetSym {
        uuid: uuid(node),
        name,
        file,
        at,
        size,
        pins,
    })
}

/// Reads a `.kicad_sch` file. KiCad 5's `EESchema Schematic File` is
/// `kicad_legacy_unsupported`; anything not a `kicad_sch` list is
/// `kicad_unreadable`.
pub fn read(text: &str) -> Result<(Sheet, Notes)> {
    if text.trim_start().starts_with("EESchema Schematic File") {
        return Err(Error::new(
            Code::KicadLegacyUnsupported,
            "a KiCad 5 schematic (.sch); open and save it in KiCad 6 or later",
        ));
    }
    let top = sexpr::parse(text)?;
    if top.head() != Some("kicad_sch") {
        return Err(unreadable(top.pos(), "not a KiCad schematic (kicad_sch)"));
    }
    let mut notes = Notes::default();
    let version = super::version(&top, SCHEMATIC_VERSION, &mut notes)?.unwrap_or(0);
    let mut s = Sheet {
        version,
        uuid: uuid(&top),
        ..Sheet::default()
    };
    for node in top.items() {
        let Some(head) = node.head() else {
            return Err(unreadable(node.pos(), "a list was expected"));
        };
        match head {
            "paper" => {
                let name = node.arg(0, "the paper")?;
                s.paper = Some(if name == "User" {
                    Paper::User(
                        notes.mm_at(node, 1, "width")?,
                        notes.mm_at(node, 2, "height")?,
                    )
                } else {
                    Paper::Named(name.to_owned())
                });
            }
            "lib_symbols" => s.lib_symbols = Some(node.clone()),
            "symbol" => s.symbols.push(symbol(node, &mut notes)?),
            "wire" => s.wires.push(line(node, &mut notes)?),
            "bus" => s.buses.push(line(node, &mut notes)?),
            "bus_entry" => {
                let (at, _) = at_of(node, &mut notes)?;
                let size = node
                    .child("size")
                    .ok_or_else(|| unreadable(node.pos(), "a bus entry's size is missing"))?;
                let (dx, dy) = (notes.mm_at(size, 0, "dx")?, notes.mm_at(size, 1, "dy")?);
                s.bus_entries.push(BusEntry {
                    at,
                    end: [at[0] + dx, at[1] - dy],
                });
            }
            "junction" => {
                let (at, _) = at_of(node, &mut notes)?;
                s.junctions.push(at);
            }
            "no_connect" => {
                let (at, _) = at_of(node, &mut notes)?;
                s.no_connects.push(at);
            }
            "label" => s.labels.push(label(node, LabelKind::Local, &mut notes)?),
            "global_label" => s.labels.push(label(node, LabelKind::Global, &mut notes)?),
            "hierarchical_label" => {
                s.labels
                    .push(label(node, LabelKind::Hierarchical, &mut notes)?)
            }
            "sheet" => s.sheets.push(sheet_sym(node, &mut notes)?),
            "bus_alias" => {
                let name = node.arg(0, "the alias's name")?.to_owned();
                let members = node
                    .child("members")
                    .map(|m| {
                        m.items()
                            .iter()
                            .filter_map(Sexpr::text)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                s.bus_aliases.push((name, members));
            }
            "symbol_instances" => {
                for path in node.children("path") {
                    s.root_instances.push(instance_ref(path)?);
                }
            }
            // Bookkeeping and the drawing's look.
            "title_block" => {
                for f in node.items() {
                    let Some(h) = f.head() else { continue };
                    let (key, value) = match h {
                        "title" | "date" | "rev" => (h.to_owned(), f.arg(0, h)?),
                        "company" => ("organisation".to_owned(), f.arg(0, h)?),
                        "comment" => (
                            format!("comment{}", f.arg(0, "the comment's number")?),
                            f.arg(1, "the comment")?,
                        ),
                        _ => continue,
                    };
                    if !value.is_empty() && crate::props::name_ok(&key) {
                        s.title.insert(key, value.to_owned());
                    }
                }
            }
            "version" | "generator" | "generator_version" | "uuid" | "sheet_instances"
            | "embedded_fonts" => {}
            "text" | "text_box" | "image" | "polyline" | "rectangle" | "circle" | "arc"
            | "bezier" | "netclass_flag" | "directive_label" | "rule_area" | "table" | "group"
            | "embedded_files" => notes.ignore(head),
            h => notes.ignore(h),
        }
    }
    Ok((s, notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sheets_title_block_reads_into_properties() {
        let (s, _) = read(
            r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "0001") (paper "A4")
  (title_block (title "Sensor board") (date "2026-12-15") (rev "B") (company "Acme") (comment 1 "Checked: DS")))"#,
        )
        .unwrap();
        assert_eq!(s.title["title"], "Sensor board");
        assert_eq!(s.title["rev"], "B");
        assert_eq!(s.title["date"], "2026-12-15");
        assert_eq!(s.title["organisation"], "Acme");
        assert_eq!(s.title["comment1"], "Checked: DS");
    }

    #[test]
    fn a_sheet_reads_its_items() {
        let (s, notes) = read(
            r#"(kicad_sch (version 20250114) (generator "eeschema") (uuid "0001")
      (paper "A4")
      (lib_symbols)
      (wire (pts (xy 10.16 20.32) (xy 15.24 20.32)) (stroke (width 0)) (uuid "w1"))
      (bus (pts (xy 1 1) (xy 2 1)) (uuid "b1"))
      (bus_entry (at 2 1) (size 2.54 2.54) (uuid "e1"))
      (junction (at 15.24 20.32) (diameter 0) (uuid "j1"))
      (no_connect (at 30.48 30.48) (uuid "n1"))
      (label "SDA" (at 15.24 20.32 0) (uuid "l1"))
      (global_label "SCL" (shape input) (at 1 2 0) (uuid "g1"))
      (hierarchical_label "OUT" (shape output) (at 3 4 180) (uuid "h1"))
      (text "a note" (at 0 0 0))
      (symbol (lib_id "Device:R") (at 50.8 50.8 90) (mirror y) (unit 1) (dnp no) (uuid "s1")
        (property "Reference" "R1" (at 0 0 0)) (property "Value" "10k" (at 0 0 0))
        (pin "1" (uuid "p1"))
        (instances (project "demo" (path "/0001" (reference "R1") (unit 1)))))
      (sheet (at 100 100) (size 20 10) (uuid "sh1")
        (property "Sheetname" "Power" (at 0 0 0)) (property "Sheetfile" "power.kicad_sch" (at 0 0 0))
        (pin "VIN" input (at 100 105 180) (uuid "p1"))))"#,
        )
        .unwrap();
        assert_eq!(s.version, 20250114);
        assert_eq!(
            s.wires[0].pts,
            [[10_160_000, -20_320_000], [15_240_000, -20_320_000]]
        );
        assert_eq!(s.bus_entries[0].end, [4_540_000, -3_540_000]);
        assert_eq!(s.labels.len(), 3);
        assert_eq!(s.labels[1].kind, LabelKind::Global);
        assert_eq!(s.labels[1].shape.as_deref(), Some("input"));
        let r = &s.symbols[0];
        assert_eq!((r.angle, r.mirror), (90, Mirror::Y));
        assert_eq!(r.lib_name, "Device:R");
        assert_eq!(r.property("Value"), Some("10k"));
        assert_eq!(r.instances[0].path, "/0001");
        assert_eq!(r.instances[0].reference, "R1");
        assert_eq!(s.sheets[0].file, "power.kicad_sch");
        assert_eq!(s.sheets[0].name, "Power");
        assert_eq!(s.sheets[0].pins[0].name, "VIN");
        assert_eq!(s.sheets[0].pins[0].at, [100_000_000, -105_000_000]);
        assert_eq!(s.paper, Some(Paper::Named("A4".into())));
        assert!(notes.ignored.contains("text"));
    }

    #[test]
    fn ignored_items_are_noted_once_each_in_one_warning() {
        let (_, notes) = read(
            r#"(kicad_sch (version 20250114) (generator eeschema) (uuid "r")
      (text "a" (at 0 0 0)) (text "b" (at 5 0 0)) (text "c" (at 10 0 0))
      (polyline (pts (xy 0 0) (xy 1 1))) (polyline (pts (xy 2 2) (xy 3 3)))
      (image (at 0 0) (data "")) (rule_area (polyline (pts (xy 0 0) (xy 1 1)))))"#,
        )
        .unwrap();
        let faults = notes.faults("x.kicad_sch");
        let ignored: Vec<_> = faults
            .iter()
            .filter(|f| f.error.code == Code::ImportIgnored)
            .collect();
        assert_eq!(ignored.len(), 1, "{faults:?}");
        assert_eq!(
            ignored[0].error.details["fields"],
            serde_json::json!(["image", "polyline", "rule_area", "text"])
        );
        assert!(!ignored[0].is_error());
    }

    #[test]
    fn version_6_keeps_instances_at_the_root() {
        let (s, _) = read(
            r#"(kicad_sch (version 20211123) (generator eeschema) (uuid "r")
      (paper "User" 200 150)
      (sheet (at 0 0) (size 10 10) (uuid "c")
        (property "Sheet name" "Chan" (id 0) (at 0 0 0)) (property "Sheet file" "chan.kicad_sch" (id 1) (at 0 0 0)))
      (symbol_instances (path "/c/s1" (reference "R1") (unit 1) (value "10k") (footprint "R:R_0402"))))"#,
        )
        .unwrap();
        assert_eq!(s.paper, Some(Paper::User(200_000_000, 150_000_000)));
        assert_eq!(s.sheets[0].name, "Chan");
        assert_eq!(s.root_instances[0].path, "/c/s1");
        assert_eq!(s.root_instances[0].footprint.as_deref(), Some("R:R_0402"));
    }

    #[test]
    fn a_legacy_schematic_is_refused_and_a_turn_off_the_quarters_too() {
        assert_eq!(
            read("EESchema Schematic File Version 4\n")
                .unwrap_err()
                .code,
            Code::KicadLegacyUnsupported
        );
        let e = read(r#"(kicad_sch (version 20250114) (symbol (lib_id "x:y") (at 0 0 45)))"#)
            .unwrap_err();
        assert_eq!(e.code, Code::KicadUnreadable);
        assert_eq!(read("(kicad_pcb)").unwrap_err().code, Code::KicadUnreadable);
    }
}
