//! EDIF libraries' cells: every cell with its interface's ports and
//! properties, and the parts among them as ryueda symbols.

use super::tree::{Name, bad, children, first, first_string, is, name, own_name, pt, unit_nm};
use crate::error::{Code, Result};
use crate::import::model::Note;
use crate::kicad::sexpr::Sexpr;
use crate::symbol::{Fill, Graphic, Pin, PinShape, PinType, Side, Symbol};
use std::collections::BTreeMap;

/// A cell's port: its identifier and text, its pin number (the port's
/// `designator`, else its text), its pin name (the `Name` property, else
/// its text) and type.
#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    pub id: String,
    pub text: String,
    pub number: String,
    pub name: String,
    pub ty: PinType,
    /// `direction` (`INPUT`, `OUTPUT`, `INOUT`), on hierarchical ports.
    pub direction: Option<String>,
    /// A page port's `PORTTYPE` (`supply`).
    pub port_type: Option<String>,
}

/// A library cell and its first schematic (or graphic) view.
#[derive(Clone, Debug)]
pub struct Cell<'a> {
    pub lib: Name,
    pub name: Name,
    /// The distance unit of its library, nm.
    pub unit: i64,
    /// Its views: the first is the one read; the rest are De Morgan
    /// forms (or, in the design library, the other views of the cell).
    pub views: Vec<&'a Sexpr>,
    pub ports: Vec<Port>,
    /// The interface's `designator` (`R?`).
    pub designator: Option<String>,
    /// Cell, interface and symbol properties, by their text, in order.
    pub props: Vec<(String, String)>,
}

impl Cell<'_> {
    pub fn view(&self) -> &Sexpr {
        self.views[0]
    }

    pub fn prop(&self, key: &str) -> Option<&str> {
        self.props
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }

    /// Whether the cell is a part: not one of Capture's own libraries' or
    /// a page port, a schematic view with ports, and no view of it with
    /// pages (the design's cell: Clay's blocks are views of it).
    pub fn is_part(&self) -> bool {
        let lib = self.lib.id.to_ascii_uppercase();
        lib != "DEFAULT"
            && lib != "CAPSYM"
            && !self
                .prop("CELLTYPE")
                .is_some_and(|c| c.eq_ignore_ascii_case("pagePort"))
            && !self.ports.is_empty()
            && view_type(self.view()).is_some_and(|t| t.eq_ignore_ascii_case("SCHEMATIC"))
            && !self.views.iter().any(|v| has_pages(v))
            && !self
                .prop("HIERARCHICALBLOCK")
                .is_some_and(|v| v.eq_ignore_ascii_case("YES"))
    }

    /// Its symbol's key in the import's library: `<library> <cell>`.
    pub fn key(&self) -> String {
        format!("{} {}", self.lib.text, self.name.text)
    }

    /// The designator's prefix: its letters before `?` or a digit.
    pub fn prefix(&self) -> String {
        self.designator
            .as_deref()
            .unwrap_or("U?")
            .chars()
            .take_while(|c| *c != '?' && !c.is_ascii_digit())
            .collect()
    }

    /// How many sections its package holds.
    pub fn devices(&self) -> u32 {
        self.prop("Number devices in Package")
            .and_then(|v| v.trim().parse().ok())
            .filter(|n| *n >= 1)
            .unwrap_or(1)
    }
}

/// A view's `viewType`.
pub fn view_type(v: &Sexpr) -> Option<&str> {
    first(v, "viewType")?.items().first()?.text()
}

/// Whether a view's `contents` holds pages.
pub fn has_pages(v: &Sexpr) -> bool {
    first(v, "contents").is_some_and(|c| children(c, "page").next().is_some())
}

/// A property: its name's text and its value's first string (or atom).
pub fn property(p: &Sexpr) -> Result<(String, String)> {
    let n = own_name(p)?;
    let value = p
        .items()
        .get(1)
        .map(|v| match first_string(v) {
            Some(s) => s.to_owned(),
            None => v
                .items()
                .first()
                .and_then(Sexpr::text)
                .unwrap_or("")
                .to_owned(),
        })
        .unwrap_or_default();
    Ok((n.text, value))
}

/// Capture's pin types.
fn pin_type(t: Option<&str>) -> PinType {
    match t.map(str::trim).map(str::to_ascii_uppercase).as_deref() {
        Some("PAS" | "PASSIVE") => PinType::Passive,
        Some("IN" | "INPUT") => PinType::Input,
        Some("OUT" | "OUTPUT") => PinType::Output,
        Some("BI" | "IO" | "BIDIRECTIONAL") => PinType::Bidirectional,
        Some("OC" | "OPEN COLLECTOR") => PinType::OpenCollector,
        Some("OE" | "OPEN EMITTER") => PinType::OpenEmitter,
        Some("POWER" | "PWR") => PinType::PowerIn,
        Some("3S" | "3 STATE") => PinType::TriState,
        _ => PinType::Unspecified,
    }
}

fn port(p: &Sexpr) -> Result<Port> {
    let n = own_name(p)?;
    let props: Vec<(String, String)> = children(p, "property")
        .map(property)
        .collect::<Result<_>>()?;
    let get = |k: &str| {
        props
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(k))
            .map(|(_, v)| v.clone())
    };
    let number = first(p, "designator")
        .and_then(first_string)
        .map(str::to_owned)
        .unwrap_or_else(|| n.text.clone());
    Ok(Port {
        number,
        name: get("Name")
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| n.text.clone()),
        ty: pin_type(get("Type").as_deref()),
        direction: first(p, "direction")
            .and_then(|d| d.items().first())
            .and_then(Sexpr::text)
            .map(str::to_ascii_uppercase),
        port_type: get("PORTTYPE"),
        id: n.id,
        text: n.text,
    })
}

/// A `port`'s ports: itself, or an array port's members (ryueda 22.C,
/// #1535), each a pin named and numbered by its member's text, with the
/// array's type and direction.
fn ports_of(p: &Sexpr) -> Result<Vec<Port>> {
    let one = port(p)?;
    let Some(members) = p
        .items()
        .first()
        .map(super::tree::array_members)
        .transpose()?
        .flatten()
    else {
        return Ok(vec![one]);
    };
    Ok(members
        .into_iter()
        .map(|m| Port {
            id: m.id,
            number: m.text.clone(),
            name: m.text.clone(),
            text: m.text,
            ..one.clone()
        })
        .collect())
}

/// Every library's cells, by (library id, cell id); the design's
/// library's cells among them.
pub fn cells(edif: &Sexpr) -> Result<BTreeMap<(String, String), Cell<'_>>> {
    let mut out = BTreeMap::new();
    for lib in edif
        .items()
        .iter()
        .filter(|s| is(s, "library") || is(s, "external"))
    {
        let lname = own_name(lib)?;
        let unit = unit_nm(first(lib, "technology"))?;
        for c in children(lib, "cell") {
            let cname = own_name(c)?;
            let views: Vec<&Sexpr> = children(c, "view").collect();
            if views.is_empty() {
                continue;
            }
            let mut props: Vec<(String, String)> = children(c, "property")
                .map(property)
                .collect::<Result<_>>()?;
            let iface = first(views[0], "interface");
            let mut ports = Vec::new();
            let mut designator = None;
            if let Some(i) = iface {
                for p in children(i, "port") {
                    ports.extend(ports_of(p)?);
                }
                designator = first(i, "designator")
                    .and_then(first_string)
                    .map(str::to_owned);
                for p in children(i, "property") {
                    props.push(property(p)?);
                }
                if let Some(sym) = first(i, "symbol") {
                    for p in children(sym, "property") {
                        props.push(property(p)?);
                    }
                }
            }
            out.insert(
                (lname.id.clone(), cname.id.clone()),
                Cell {
                    lib: lname.clone(),
                    name: cname,
                    unit,
                    views,
                    ports,
                    designator,
                    props,
                },
            );
        }
    }
    Ok(out)
}

/// The point list of a `path`, `polygon` or `pointList`-holding form.
fn points(s: &Sexpr, unit: i64) -> Result<Vec<[i64; 2]>> {
    let list = first(s, "pointList").unwrap_or(s);
    children(list, "pt").map(|p| pt(p, unit)).collect()
}

/// A figure's shapes as symbol graphics.
fn graphics(fig: &Sexpr, unit: i64, out: &mut Vec<Graphic>) -> Result<()> {
    for g in fig.items() {
        match super::tree::head(g).as_deref() {
            Some("path") => {
                let p = points(g, unit)?;
                if p.len() >= 2 {
                    out.push(Graphic::Polyline {
                        points: p,
                        fill: Fill::None,
                        unit: None,
                    });
                }
            }
            Some("polygon") => {
                let mut p = points(g, unit)?;
                if p.len() >= 3 {
                    p.push(p[0]);
                    out.push(Graphic::Polyline {
                        points: p,
                        fill: Fill::None,
                        unit: None,
                    });
                }
            }
            Some("rectangle") => {
                let p: Vec<[i64; 2]> = children(g, "pt")
                    .map(|p| pt(p, unit))
                    .collect::<Result<_>>()?;
                if let [a, b] = p[..] {
                    out.push(Graphic::Rect {
                        start: a,
                        end: b,
                        fill: Fill::None,
                        unit: None,
                    });
                }
            }
            Some("circle") => {
                let p: Vec<[i64; 2]> = children(g, "pt")
                    .map(|p| pt(p, unit))
                    .collect::<Result<_>>()?;
                if let [a, b] = p[..] {
                    let c = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
                    let d2 = i128::from(a[0] - b[0]).pow(2) + i128::from(a[1] - b[1]).pow(2);
                    out.push(Graphic::Circle {
                        center: c,
                        radius_nm: ((d2 as u128).isqrt() / 2) as i64,
                        fill: Fill::None,
                        unit: None,
                    });
                }
            }
            Some("openshape") => graphics(g, unit, out)?,
            Some("arc") => {
                let p: Vec<[i64; 2]> = children(g, "pt")
                    .map(|p| pt(p, unit))
                    .collect::<Result<_>>()?;
                if let [a, m, b] = p[..] {
                    out.push(Graphic::Arc {
                        start: a,
                        mid: m,
                        end: b,
                        fill: Fill::None,
                        unit: None,
                    });
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The side of the body a pin leaves by, from its body end toward its
/// connection point, and its length.
fn side_of(from: [i64; 2], to: [i64; 2]) -> (Side, i64) {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    if dx.abs() >= dy.abs() {
        (if dx < 0 { Side::Left } else { Side::Right }, dx.abs())
    } else {
        (if dy < 0 { Side::Down } else { Side::Up }, dy.abs())
    }
}

/// A port's pin: placed at its `portImplementation`'s connect dot,
/// leaving the body along its `PIN` figure.
fn pin_at(sym: Option<&Sexpr>, p: &Port, unit: i64) -> Result<([i64; 2], Side, i64)> {
    let Some(imp) = sym.and_then(|s| {
        children(s, "portImplementation").find(|i| {
            i.items()
                .first()
                .and_then(|n| name(n).ok())
                .is_some_and(|n| n.id == p.id)
        })
    }) else {
        return Ok(([0, 0], Side::Left, 0));
    };
    let dot = first(imp, "connectLocation")
        .and_then(|c| c.items().iter().find_map(|f| first(f, "dot")))
        .and_then(|d| first(d, "pt"));
    let at = match dot {
        Some(d) => pt(d, unit)?,
        None => return Ok(([0, 0], Side::Left, 0)),
    };
    // The PIN figure's other end is the body's.
    let body = children(imp, "figure")
        .find_map(|f| first(f, "path"))
        .map(|path| points(path, unit))
        .transpose()?
        .and_then(|ps| ps.into_iter().find(|q| *q != at));
    Ok(match body {
        Some(b) => {
            let (side, len) = side_of(b, at);
            (at, side, len)
        }
        None => (at, Side::Left, 0),
    })
}

/// A part cell as a symbol: a pin per port, its body figures.
pub fn symbol(cell: &Cell) -> Result<Symbol> {
    let unit = cell.unit;
    let sym = first(cell.view(), "interface").and_then(|i| first(i, "symbol"));
    let mut pins = BTreeMap::new();
    for p in &cell.ports {
        let (at, side, len) = pin_at(sym, p, unit)?;
        if pins
            .insert(
                p.number.clone(),
                Pin {
                    name: p.name.clone(),
                    ty: p.ty,
                    unit: None,
                    at,
                    side,
                    length_nm: len,
                    shape: PinShape::default(),
                    alternates: Vec::new(),
                },
            )
            .is_some()
        {
            return Err(bad(
                cell.view().pos(),
                format!("{}: two ports numbered {}", cell.key(), p.number),
            ));
        }
    }
    let mut gs = Vec::new();
    if let Some(s) = sym {
        for f in children(s, "figure") {
            graphics(f, unit, &mut gs)?;
        }
    }
    Ok(Symbol {
        name: cell.name.text.clone(),
        units: 1,
        class: None,
        pins,
        graphics: gs
            .into_iter()
            .enumerate()
            .map(|(i, g)| {
                (
                    crate::id::Id::parse(&format!("g{}", i + 1), "graphic").expect("an ID"),
                    g,
                )
            })
            .collect(),
    })
}

/// The notes a part's cells give: De Morgan views left out.
pub fn view_notes(cell: &Cell, source: &str, notes: &mut Vec<Note>) {
    if cell.views.len() > 1 {
        let names: Vec<String> = cell.views[1..]
            .iter()
            .filter_map(|v| own_name(v).ok().map(|n| n.text))
            .collect();
        notes.push(Note::warning(
            Code::ImportDemorganDropped,
            source,
            &cell.key(),
            &format!(
                "its other views ({}) left out: the first is the symbol",
                names.join(", ")
            ),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kicad::sexpr::{Dialect, parse_with};

    pub(crate) fn fixture() -> Sexpr {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/data/edif/capture-small.edf"),
        )
        .unwrap();
        parse_with(&text, Dialect::Edif).unwrap()
    }

    #[test]
    fn an_array_port_is_a_pin_per_member() {
        // RESISTOR given a two-member array port (ryueda 22.C, #1535).
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/data/edif/capture-small.edf"),
        )
        .unwrap()
        .replacen(
            "(interface\n          (port &2",
            "(interface\n          (port (array (rename D \"D[0:1]\") 2) (direction INPUT))\n          (port &2",
            1,
        );
        let e = parse_with(&text, Dialect::Edif).unwrap();
        let cells = cells(&e).unwrap();
        let r = &cells[&("MYLIB".to_owned(), "RESISTOR".to_owned())];
        let ids: Vec<&str> = r.ports.iter().map(|p| p.id.as_str()).collect();
        assert!(ids.contains(&"D[0]") && ids.contains(&"D[1]"), "{ids:?}");
        let s = symbol(r).unwrap();
        assert_eq!(
            s.pins.keys().collect::<Vec<_>>(),
            ["1", "2", "D[0]", "D[1]"]
        );
    }

    #[test]
    fn a_parts_cell_is_a_symbol_of_its_ports() {
        let e = fixture();
        let cells = cells(&e).unwrap();
        let r = &cells[&("MYLIB".to_owned(), "RESISTOR".to_owned())];
        assert!(r.is_part());
        assert_eq!(
            (r.key().as_str(), r.prefix().as_str()),
            ("C:/LIB/MY.OLB RESISTOR", "R")
        );
        let s = symbol(r).unwrap();
        assert_eq!(s.pins.keys().collect::<Vec<_>>(), ["1", "2"]);
        let p1 = &s.pins["1"];
        assert_eq!(
            (p1.ty, p1.at, p1.side, p1.length_nm),
            (
                PinType::Passive,
                [-2_540_000, -2_540_000],
                Side::Left,
                2_540_000
            )
        );
        assert_eq!(s.pins["2"].side, Side::Right);
        assert_eq!(s.graphics.len(), 1);
        assert_eq!(r.prop("Value"), Some("10K"));
        // The op-amp: pins by their designators, named, typed.
        let u = &cells[&("MYLIB".to_owned(), "LM358".to_owned())];
        let s = symbol(u).unwrap();
        assert_eq!(s.pins["3"].name, "+");
        assert_eq!(s.pins["8"].ty, PinType::PowerIn);
        assert_eq!(s.pins["8"].side, Side::Up);
        assert_eq!(u.devices(), 2);
        assert_eq!(u.prop("Manufacturer Part Number"), Some("LM358DR"));
        // Capture's own cells and the design's aren't parts.
        for k in [
            ("CAPSYM", "GND"),
            ("DEFAULT", "JUNCTION"),
            ("CAPSYM", "TITLEBLOCK0"),
            ("SMALL", "SCHEMATIC1"),
        ] {
            assert!(!cells[&(k.0.to_owned(), k.1.to_owned())].is_part(), "{k:?}");
        }
        let mut notes = Vec::new();
        view_notes(
            &cells[&("MYLIB".to_owned(), "CAP_NP".to_owned())],
            "x.edf",
            &mut notes,
        );
        assert_eq!(notes[0].0.error.code, Code::ImportDemorganDropped);
    }
}
