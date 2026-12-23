//! The document, in the schema's order (read from the consortium's
//! IPC-2581C XSD): `Content`, `LogisticHeader`, `HistoryRecord`, `Bom`,
//! `Ecad` and `Avl`. Units are millimetres; the function mode is
//! `ASSEMBLY` (fabrication and assembly data; revision C has no `FULL`).

use crate::fmt::{degrees, mm, ppm};
use crate::geom::{features, polygon};
use crate::xml::Xml;
use crate::{Board, Component, DrillLayer, Error, Layer, Package, Software, StackLayer};
use ryu_board::model::Polarity;
use ryu_board::shape::line_outline;
use std::collections::BTreeMap;

/// The one enterprise the file names: its sender.
const ENTERPRISE: &str = "sender";

/// The board as IPC-2581 revision C.
pub fn write(b: &Board, sw: &Software) -> Result<String, Error> {
    let mut x = Xml::new();
    x.open(
        "IPC-2581",
        &[("revision", "C"), ("xmlns", "http://webstds.ipc.org/2581")],
    );
    let lines = bom_lines(b);
    content(&mut x, b, &lines);
    x.open("LogisticHeader", &[]);
    x.empty("Role", &[("id", "Owner"), ("roleFunction", "SENDER")]);
    x.empty(
        "Enterprise",
        &[
            ("id", ENTERPRISE),
            ("name", &sw.vendor),
            ("code", "UNKNOWN"),
        ],
    );
    // The schema wants a person; the file names none (design 1037).
    x.empty(
        "Person",
        &[
            ("name", ""),
            ("enterpriseRef", ENTERPRISE),
            ("roleRef", "Owner"),
        ],
    );
    x.close("LogisticHeader");
    x.open(
        "HistoryRecord",
        &[
            ("number", "1"),
            ("origination", &b.time),
            ("software", &sw.name),
            ("lastChange", &b.time),
        ],
    );
    x.open("FileRevision", &[("fileRevisionId", "1"), ("comment", "")]);
    x.open(
        "SoftwarePackage",
        &[
            ("name", &sw.name),
            ("vendor", &sw.vendor),
            ("revision", &sw.version),
        ],
    );
    x.empty("Certification", &[("certificationStatus", "SELFTEST")]);
    x.close("SoftwarePackage");
    x.close("FileRevision");
    x.close("HistoryRecord");
    bom(&mut x, b, &lines);
    ecad(&mut x, b)?;
    avl(&mut x, b, &lines);
    x.close("IPC-2581");
    Ok(x.finish())
}

/// The BOM as written: each line with the designators of components the
/// board has (each designator once, in its first line), then a line per
/// component no line names, keyed by its package and part. The schema
/// keys every `Component@refDes` and `PinRef@componentRef` to a `RefDes`
/// of the BOM, so every component is in it.
fn bom_lines(b: &Board) -> Vec<crate::BomLine> {
    let mut left: BTreeMap<&str, &Component> = b
        .components
        .iter()
        .map(|c| (c.refdes.as_str(), c))
        .collect();
    let mut out = Vec::new();
    for l in &b.bom {
        let refdes: Vec<String> = l
            .refdes
            .iter()
            .filter(|r| left.remove(r.as_str()).is_some())
            .cloned()
            .collect();
        if !refdes.is_empty() {
            out.push(crate::BomLine {
                refdes,
                ..l.clone()
            });
        }
    }
    let mut rest: BTreeMap<String, crate::BomLine> = BTreeMap::new();
    for c in left.into_values() {
        let key = format!("{}:{}", c.package, c.part);
        let line = rest.entry(key.clone()).or_insert_with(|| crate::BomLine {
            key,
            value: c.part.clone(),
            ..crate::BomLine::default()
        });
        line.refdes.push(c.refdes.clone());
    }
    out.extend(rest.into_values());
    out
}

fn has_avl(lines: &[crate::BomLine]) -> bool {
    lines.iter().any(|l| !l.mpn.is_empty())
}

/// The designators the BOM names: what a `PinRef` may name.
fn designators(b: &Board) -> std::collections::BTreeSet<&str> {
    b.components.iter().map(|c| c.refdes.as_str()).collect()
}

/// Each dielectric's layer name, top to bottom.
fn dielectrics(b: &Board) -> impl Iterator<Item = &StackLayer> {
    b.stackup
        .iter()
        .filter(|l| matches!(l, StackLayer::Dielectric { .. }))
}

fn content(x: &mut Xml, b: &Board, lines: &[crate::BomLine]) {
    x.open("Content", &[("roleRef", "Owner")]);
    x.empty("FunctionMode", &[("mode", "ASSEMBLY")]);
    x.empty("StepRef", &[("name", &b.name)]);
    for l in &b.layers {
        x.empty("LayerRef", &[("name", &l.name)]);
    }
    for d in dielectrics(b) {
        if let StackLayer::Dielectric { name, .. } = d {
            x.empty("LayerRef", &[("name", name)]);
        }
    }
    for d in &b.drills {
        x.empty("LayerRef", &[("name", &d.name)]);
    }
    if !lines.is_empty() {
        x.empty("BomRef", &[("name", &b.name)]);
    }
    if has_avl(lines) {
        x.empty("AvlRef", &[("name", &b.name)]);
    }
    x.close("Content");
}

fn bom(x: &mut Xml, b: &Board, lines: &[crate::BomLine]) {
    if lines.is_empty() {
        return;
    }
    let unfitted: std::collections::BTreeSet<&str> = b
        .components
        .iter()
        .filter(|c| !c.populate)
        .map(|c| c.refdes.as_str())
        .collect();
    x.open("Bom", &[("name", &b.name)]);
    x.open("BomHeader", &[("assembly", &b.name), ("revision", "1")]);
    x.empty("StepRef", &[("name", &b.name)]);
    x.close("BomHeader");
    for l in lines {
        x.open(
            "BomItem",
            &[
                ("OEMDesignNumberRef", &l.key),
                ("quantity", &l.refdes.len().to_string()),
                ("category", "ELECTRICAL"),
            ],
        );
        for r in &l.refdes {
            let fitted = if unfitted.contains(r.as_str()) {
                "false"
            } else {
                "true"
            };
            x.empty("RefDes", &[("name", r), ("populate", fitted)]);
        }
        x.open("Characteristics", &[("category", "ELECTRICAL")]);
        x.empty(
            "Textual",
            &[
                ("textualCharacteristicName", "value"),
                ("textualCharacteristicValue", &l.value),
            ],
        );
        x.close("Characteristics");
        x.close("BomItem");
    }
    x.close("Bom");
}

fn avl(x: &mut Xml, b: &Board, lines: &[crate::BomLine]) {
    if !has_avl(lines) {
        return;
    }
    x.open("Avl", &[("name", &b.name)]);
    x.empty(
        "AvlHeader",
        &[
            ("title", &b.name),
            ("source", &b.name),
            ("author", ""),
            ("datetime", &b.time),
            ("version", "1"),
        ],
    );
    for l in lines.iter().filter(|l| !l.mpn.is_empty()) {
        x.open("AvlItem", &[("OEMDesignNumber", &l.key)]);
        x.open("AvlVmpn", &[("qualified", "true"), ("chosen", "true")]);
        x.empty("AvlMpn", &[("name", &l.mpn)]);
        x.empty("AvlVendor", &[("enterpriseRef", ENTERPRISE)]);
        x.close("AvlVmpn");
        x.close("AvlItem");
    }
    x.close("Avl");
}

fn function(f: crate::Function) -> &'static str {
    use crate::Function::*;
    match f {
        Signal => "SIGNAL",
        Plane => "PLANE",
        SolderMask => "SOLDERMASK",
        SolderPaste => "SOLDERPASTE",
        Silkscreen => "SILKSCREEN",
        BoardOutline => "BOARD_OUTLINE",
    }
}

fn side(s: crate::Side) -> &'static str {
    use crate::Side::*;
    match s {
        Top => "TOP",
        Bottom => "BOTTOM",
        Internal => "INTERNAL",
        All => "ALL",
        None => "NONE",
    }
}

fn ecad(x: &mut Xml, b: &Board) -> Result<(), Error> {
    x.open("Ecad", &[("name", &b.name)]);
    cad_header(x, b);
    x.open("CadData", &[]);
    for l in &b.layers {
        x.empty(
            "Layer",
            &[
                ("name", &l.name),
                ("layerFunction", function(l.function)),
                ("side", side(l.side)),
                ("polarity", "POSITIVE"),
            ],
        );
    }
    for d in dielectrics(b) {
        if let StackLayer::Dielectric { name, .. } = d {
            x.empty(
                "Layer",
                &[
                    ("name", name),
                    ("layerFunction", "DIELCORE"),
                    ("side", "INTERNAL"),
                    ("polarity", "POSITIVE"),
                ],
            );
        }
    }
    for d in &b.drills {
        x.open(
            "Layer",
            &[
                ("name", &d.name),
                ("layerFunction", "DRILL"),
                ("side", "ALL"),
                ("polarity", "POSITIVE"),
            ],
        );
        x.empty("Span", &[("fromLayer", &d.from), ("toLayer", &d.to)]);
        x.close("Layer");
    }
    stackup(x, b);
    x.open("Step", &[("name", &b.name)]);
    x.empty("Datum", &[("x", "0"), ("y", "0")]);
    if let Some(p) = &b.profile {
        x.open("Profile", &[]);
        polygon(x, "Polygon", &p.outer);
        for h in &p.holes {
            polygon(x, "Cutout", h);
        }
        x.close("Profile");
    }
    for p in &b.packages {
        package(x, p)?;
    }
    let layer_of = |bottom: bool| {
        let want = if bottom {
            crate::Side::Bottom
        } else {
            crate::Side::Top
        };
        b.layers
            .iter()
            .find(|l| l.function == crate::Function::Signal && l.side == want)
            .map(|l| l.name.as_str())
            .unwrap_or(if bottom { "bottom" } else { "top" })
    };
    for c in &b.components {
        component(x, c, layer_of(c.bottom));
    }
    nets(x, b);
    let known = designators(b);
    for l in &b.layers {
        layer_feature(x, l, &known)?;
    }
    for d in &b.drills {
        drill_feature(x, d)?;
    }
    x.close("Step");
    x.close("CadData");
    x.close("Ecad");
    Ok(())
}

/// `CadHeader`, with a `Spec` per dielectric that has data: its constant,
/// loss tangent and material.
fn cad_header(x: &mut Xml, b: &Board) {
    let specs: Vec<_> = dielectrics(b)
        .filter(|d| {
            matches!(d, StackLayer::Dielectric { material, er_ppm, loss_ppm, .. }
                if material.is_some() || er_ppm.is_some() || loss_ppm.is_some())
        })
        .collect();
    if specs.is_empty() {
        x.empty("CadHeader", &[("units", "MILLIMETER")]);
        return;
    }
    x.open("CadHeader", &[("units", "MILLIMETER")]);
    for d in specs {
        let StackLayer::Dielectric {
            name,
            material,
            er_ppm,
            loss_ppm,
            ..
        } = d
        else {
            continue;
        };
        x.open("Spec", &[("name", name)]);
        if let Some(er) = er_ppm {
            x.open("Dielectric", &[("type", "DIELECTRIC_CONSTANT")]);
            x.empty("Property", &[("value", &ppm(*er))]);
            x.close("Dielectric");
        }
        if let Some(loss) = loss_ppm {
            x.open("Dielectric", &[("type", "LOSS_TANGENT")]);
            x.empty("Property", &[("value", &ppm(*loss))]);
            x.close("Dielectric");
        }
        if let Some(m) = material {
            x.open("Dielectric", &[("type", "PRODUCT_NAME")]);
            x.empty("Property", &[("text", m)]);
            x.close("Dielectric");
        }
        x.close("Spec");
    }
    x.close("CadHeader");
}

fn has_spec(d: &StackLayer) -> bool {
    matches!(d, StackLayer::Dielectric { material, er_ppm, loss_ppm, .. }
        if material.is_some() || er_ppm.is_some() || loss_ppm.is_some())
}

fn stackup(x: &mut Xml, b: &Board) {
    if b.stackup.is_empty() {
        return;
    }
    let total: i64 = b
        .stackup
        .iter()
        .map(|l| match l {
            StackLayer::Copper { thickness, .. } | StackLayer::Dielectric { thickness, .. } => {
                *thickness
            }
        })
        .sum();
    let total = mm(total);
    x.open(
        "Stackup",
        &[
            ("name", &b.name),
            ("overallThickness", &total),
            ("tolPlus", "0"),
            ("tolMinus", "0"),
            ("whereMeasured", "METAL"),
            ("stackupStatus", "SPECIFIED"),
        ],
    );
    x.open(
        "StackupGroup",
        &[
            ("name", &b.name),
            ("thickness", &total),
            ("tolPlus", "0"),
            ("tolMinus", "0"),
        ],
    );
    for (i, l) in b.stackup.iter().enumerate() {
        let (name, thickness) = match l {
            StackLayer::Copper { layer, thickness } => (layer, thickness),
            StackLayer::Dielectric {
                name, thickness, ..
            } => (name, thickness),
        };
        let attrs = [
            ("layerOrGroupRef", name.as_str()),
            ("thickness", &mm(*thickness)),
            ("tolPlus", "0"),
            ("tolMinus", "0"),
            ("sequence", &(i + 1).to_string()),
        ];
        if has_spec(l) {
            x.open("StackupLayer", &attrs);
            x.empty("SpecRef", &[("id", name)]);
            x.close("StackupLayer");
        } else {
            x.empty("StackupLayer", &attrs);
        }
    }
    x.close("StackupGroup");
    x.close("Stackup");
}

fn package(x: &mut Xml, p: &Package) -> Result<(), Error> {
    x.open(
        "Package",
        &[
            ("name", &p.name),
            ("type", "OTHER"),
            ("pinOneOrientation", "OTHER"),
        ],
    );
    x.open("Outline", &[]);
    polygon(x, "Polygon", &p.outline.outer);
    x.empty("LineDesc", &[("lineEnd", "ROUND"), ("lineWidth", "0.05")]);
    x.close("Outline");
    for pin in &p.pins {
        // A pin's shape is one feature: its copper's first piece.
        let Some(part) = pin.shape.parts.first() else {
            return Err(Error::Unsupported("a pin with no copper"));
        };
        let at = [mm(pin.at.x), mm(pin.at.y)];
        let kind = if pin.through { "THRU" } else { "SURFACE" };
        let mut first = true;
        features(&part.piece, &mut |f| {
            if !std::mem::replace(&mut first, false) {
                return;
            }
            x.open("Pin", &[("number", &pin.number), ("type", kind)]);
            x.empty("Location", &[("x", &at[0]), ("y", &at[1])]);
            f(x);
            x.close("Pin");
        })?;
    }
    x.close("Package");
    Ok(())
}

fn component(x: &mut Xml, c: &Component, layer: &str) {
    x.open(
        "Component",
        &[
            ("refDes", &c.refdes),
            ("packageRef", &c.package),
            ("part", &c.part),
            ("layerRef", layer),
            ("mountType", if c.through { "THMT" } else { "SMT" }),
        ],
    );
    // IPC-2581's readers place a mirrored component as Mx·R(rot): turned,
    // then mirrored (Allegro's and KiCad 10's own files place their pins
    // so, #1422). ryueda's is R(r)·Mx, which is Mx·R(-r): a bottom part's
    // turn is written as -r.
    let turn = if c.bottom {
        (360_000 - c.rotation_mdeg.rem_euclid(360_000)).rem_euclid(360_000)
    } else {
        c.rotation_mdeg
    };
    let rot = degrees(turn);
    if c.bottom {
        x.empty("Xform", &[("rotation", &rot), ("mirror", "true")]);
    } else {
        x.empty("Xform", &[("rotation", &rot)]);
    }
    x.empty("Location", &[("x", &mm(c.at.x)), ("y", &mm(c.at.y))]);
    x.close("Component");
}

fn nets(x: &mut Xml, b: &Board) {
    let mut by: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for c in &b.components {
        for (pin, net) in &c.nets {
            by.entry(net).or_default().push((&c.refdes, pin));
        }
    }
    for (net, pins) in by {
        x.open("LogicalNet", &[("name", net)]);
        for (refdes, pin) in pins {
            x.empty("PinRef", &[("componentRef", refdes), ("pin", pin)]);
        }
        x.close("LogicalNet");
    }
}

fn usage(u: crate::Usage) -> Option<&'static str> {
    match u {
        crate::Usage::Termination => Some("TERMINATION"),
        crate::Usage::Via => Some("VIA"),
        crate::Usage::None => None,
    }
}

/// A layer's items, each run of an item's parts of one polarity a `Set`:
/// pads as `Pad`s with their pin, everything else as `Features`.
fn layer_feature(
    x: &mut Xml,
    l: &Layer,
    known: &std::collections::BTreeSet<&str>,
) -> Result<(), Error> {
    if l.items.iter().all(|i| i.shape.parts.is_empty()) {
        return Ok(());
    }
    x.open("LayerFeature", &[("layerRef", &l.name)]);
    for it in &l.items {
        let mut i = 0;
        while i < it.shape.parts.len() {
            let pol = it.shape.parts[i].polarity;
            let mut j = i;
            while j < it.shape.parts.len() && it.shape.parts[j].polarity == pol {
                j += 1;
            }
            let mut attrs: Vec<(&str, &str)> = Vec::new();
            if let Some(n) = &it.net {
                attrs.push(("net", n));
            }
            if pol == Polarity::Negative {
                attrs.push(("polarity", "NEGATIVE"));
            }
            if let Some(u) = usage(it.usage) {
                attrs.push(("padUsage", u));
            }
            x.open("Set", &attrs);
            for part in &it.shape.parts[i..j] {
                // A pin of a component the board doesn't place is written
                // as a pad without it: the schema keys every PinRef to a
                // designator of the BOM.
                let pad = it.pin.is_some();
                let pin = it.pin.as_ref().filter(|(r, _)| known.contains(r.as_str()));
                features(&part.piece, &mut |f| {
                    if pad {
                        x.open("Pad", &[]);
                        x.empty("Location", &[("x", "0"), ("y", "0")]);
                        f(x);
                        if let Some((refdes, pin)) = pin {
                            x.empty("PinRef", &[("componentRef", refdes), ("pin", pin)]);
                        }
                        x.close("Pad");
                    } else {
                        x.open("Features", &[]);
                        f(x);
                        x.close("Features");
                    }
                })?;
            }
            x.close("Set");
            i = j;
        }
    }
    x.close("LayerFeature");
    Ok(())
}

fn drill_feature(x: &mut Xml, d: &DrillLayer) -> Result<(), Error> {
    if d.holes.is_empty() {
        return Ok(());
    }
    x.open("LayerFeature", &[("layerRef", &d.name)]);
    x.open("Set", &[]);
    for (i, h) in d.holes.iter().enumerate() {
        let name = format!("h{}", i + 1);
        let plating = match (h.via, h.capped, h.plated) {
            (true, true, _) => "VIA_CAPPED",
            (true, false, _) => "VIA",
            (false, _, true) => "PLATED",
            (false, _, false) => "NONPLATED",
        };
        match h.to {
            None => x.empty(
                "Hole",
                &[
                    ("name", &name),
                    ("diameter", &mm(h.diameter)),
                    ("platingStatus", plating),
                    ("plusTol", "0"),
                    ("minusTol", "0"),
                    ("x", &mm(h.at.x)),
                    ("y", &mm(h.at.y)),
                ],
            ),
            Some(to) => {
                let r = line_outline(h.at, to, ryu_board::geom::Pen::Round(h.diameter))
                    .ok_or(Error::Unsupported("a slot of no width"))?;
                x.open(
                    "SlotCavity",
                    &[
                        ("name", &name),
                        ("platingStatus", plating),
                        ("plusTol", "0"),
                        ("minusTol", "0"),
                    ],
                );
                x.empty("Location", &[("x", "0"), ("y", "0")]);
                crate::geom::contour(x, &r);
                x.close("SlotCavity");
            }
        }
    }
    x.close("Set");
    x.close("LayerFeature");
    Ok(())
}

/// Boards for tests, here and in ryueda's and the fuzz target's.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use crate::*;
    use ryu_board::geom::{Contour, Edge};
    use ryu_board::model::Polarity;

    /// A rectangle `w` by `h` centred on `at`.
    pub fn rect_region(at: Point, w: i64, h: i64) -> Region {
        let (x0, y0, x1, y1) = (at.x - w / 2, at.y - h / 2, at.x + w / 2, at.y + h / 2);
        let p = [
            Point::new(x0, y0),
            Point::new(x1, y0),
            Point::new(x1, y1),
            Point::new(x0, y1),
        ];
        Region::solid(
            Contour::new((0..4).map(|i| Edge::line(p[i], p[(i + 1) % 4])).collect()).unwrap(),
        )
    }

    pub fn rect_shape(at: Point, w: i64, h: i64) -> Shape {
        Shape::regions(Polarity::Positive, [rect_region(at, w, h)])
    }

    pub fn sw() -> Software {
        Software {
            vendor: "Seiraiyu".into(),
            name: "ryueda".into(),
            version: "0.0.0".into(),
        }
    }

    /// A 10 mm square two-layer board: R1 (an 0402) with one pad on
    /// `gnd`, a dielectric with data, a via's hole and a slot.
    pub fn two_layer() -> Board {
        let pad = rect_shape(Point::new(1_000_000, 1_000_000), 600_000, 600_000);
        Board {
            name: "b".into(),
            time: "2026-11-30T00:00:00Z".into(),
            profile: Some(rect_region(
                Point::new(5_000_000, 5_000_000),
                10_000_000,
                10_000_000,
            )),
            layers: vec![
                Layer {
                    name: "top".into(),
                    function: Function::Signal,
                    side: Side::Top,
                    items: vec![Item {
                        shape: pad,
                        usage: Usage::Termination,
                        net: Some("gnd".into()),
                        pin: Some(("R1".into(), "1".into())),
                    }],
                },
                Layer {
                    name: "bottom".into(),
                    function: Function::Signal,
                    side: Side::Bottom,
                    items: vec![],
                },
            ],
            stackup: vec![
                StackLayer::Copper {
                    layer: "top".into(),
                    thickness: 35_000,
                },
                StackLayer::Dielectric {
                    name: "d1".into(),
                    thickness: 1_530_000,
                    material: Some("FR4".into()),
                    er_ppm: Some(4_300_000),
                    loss_ppm: None,
                },
                StackLayer::Copper {
                    layer: "bottom".into(),
                    thickness: 35_000,
                },
            ],
            packages: vec![Package {
                name: "r0402".into(),
                outline: rect_region(Point::ORIGIN, 1_000_000, 500_000),
                pins: vec![Pin {
                    number: "1".into(),
                    through: false,
                    at: Point::new(-480_000, 0),
                    shape: rect_shape(Point::ORIGIN, 560_000, 620_000),
                }],
            }],
            components: vec![Component {
                refdes: "R1".into(),
                package: "r0402".into(),
                part: "10k".into(),
                at: Point::new(1_000_000, 1_000_000),
                rotation_mdeg: 90_000,
                bottom: false,
                through: false,
                populate: true,
                nets: vec![("1".into(), "gnd".into())],
            }],
            bom: vec![BomLine {
                key: "r-10k".into(),
                refdes: vec!["R1".into()],
                value: "10k".into(),
                mpn: "RC0402FR-0710KL".into(),
            }],
            drills: vec![DrillLayer {
                name: "drill.pth".into(),
                from: "top".into(),
                to: "bottom".into(),
                holes: vec![
                    Hole {
                        at: Point::new(5_000_000, 5_000_000),
                        to: None,
                        diameter: 300_000,
                        plated: true,
                        via: true,
                        capped: false,
                    },
                    Hole {
                        at: Point::new(7_000_000, 5_000_000),
                        to: Some(Point::new(8_000_000, 5_000_000)),
                        diameter: 600_000,
                        plated: true,
                        via: false,
                        capped: false,
                    },
                ],
            }],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    /// ryueda 16.F: a back-drill's DRILL layer reads back with its span
    /// from the drilled surface, its holes non-plated.
    #[test]
    fn a_backdrill_span_reads_back() {
        let mut b = two_layer();
        b.drills.push(DrillLayer {
            name: "drill.backdrill-l2-l2".into(),
            from: "bottom".into(),
            to: "bottom".into(),
            holes: vec![crate::Hole {
                at: ryu_board::geom::Point::new(5_000_000, 5_000_000),
                to: None,
                diameter: 500_000,
                plated: false,
                via: false,
                capped: false,
            }],
        });
        let text = write(&b, &sw()).unwrap();
        let doc = crate::parse::parse(&text).unwrap();
        let l = doc
            .layers
            .iter()
            .find(|l| l.name == "drill.backdrill-l2-l2")
            .expect("the back-drill layer");
        assert_eq!(
            l.function,
            crate::parse::step::Function::Drill {
                from: Some("bottom".into()),
                to: Some("bottom".into()),
            }
        );
        assert!(
            text.contains(r#"<Hole name="h1" diameter="0.5" platingStatus="NONPLATED""#),
            "{text}"
        );
    }

    #[test]
    fn a_capped_via_is_written_via_capped() {
        let mut b = two_layer();
        let d = b
            .drills
            .iter_mut()
            .find(|d| d.holes.iter().any(|h| h.via))
            .expect("a via drill layer");
        let h = d.holes.iter_mut().find(|h| h.via).unwrap();
        h.capped = true;
        let text = write(&b, &sw()).unwrap();
        assert!(text.contains(r#"platingStatus="VIA_CAPPED""#), "{text}");
    }

    #[test]
    fn the_head_says_who_when_and_what() {
        let t = write(&two_layer(), &sw()).unwrap();
        assert!(t.starts_with(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<IPC-2581 revision=\"C\" xmlns=\"http://webstds.ipc.org/2581\">"
        ));
        for want in [
            "<FunctionMode mode=\"ASSEMBLY\"/>",
            "<HistoryRecord number=\"1\" origination=\"2026-11-30T00:00:00Z\" software=\"ryueda\" lastChange=\"2026-11-30T00:00:00Z\">",
            "<SoftwarePackage name=\"ryueda\" vendor=\"Seiraiyu\" revision=\"0.0.0\">",
            "<BomItem OEMDesignNumberRef=\"r-10k\" quantity=\"1\" category=\"ELECTRICAL\">",
            "<AvlMpn name=\"RC0402FR-0710KL\"/>",
        ] {
            assert!(t.contains(want), "{want} missing from\n{t}");
        }
    }

    #[test]
    fn the_step_holds_profile_packages_components_nets_and_features() {
        let t = write(&two_layer(), &sw()).unwrap();
        for want in [
            "<Layer name=\"top\" layerFunction=\"SIGNAL\" side=\"TOP\" polarity=\"POSITIVE\"/>",
            "<Layer name=\"d1\" layerFunction=\"DIELCORE\" side=\"INTERNAL\" polarity=\"POSITIVE\"/>",
            "<Stackup name=\"b\" overallThickness=\"1.6\" tolPlus=\"0\" tolMinus=\"0\" whereMeasured=\"METAL\" stackupStatus=\"SPECIFIED\">",
            "<SpecRef id=\"d1\"/>",
            "<Dielectric type=\"DIELECTRIC_CONSTANT\">",
            "<Property value=\"4.3\"/>",
            "<Step name=\"b\">",
            "<Datum x=\"0\" y=\"0\"/>",
            "<Package name=\"r0402\" type=\"OTHER\" pinOneOrientation=\"OTHER\">",
            "<Pin number=\"1\" type=\"SURFACE\">",
            "<Component refDes=\"R1\" packageRef=\"r0402\" part=\"10k\" layerRef=\"top\" mountType=\"SMT\">",
            "<Xform rotation=\"90\"/>",
            "<LogicalNet name=\"gnd\">",
            "<PinRef componentRef=\"R1\" pin=\"1\"/>",
            "<LayerFeature layerRef=\"top\">",
            "<Set net=\"gnd\" padUsage=\"TERMINATION\">",
            "<Hole name=\"h1\" diameter=\"0.3\" platingStatus=\"VIA\" plusTol=\"0\" minusTol=\"0\" x=\"5\" y=\"5\"/>",
            "<SlotCavity name=\"h2\" platingStatus=\"PLATED\" plusTol=\"0\" minusTol=\"0\">",
        ] {
            assert!(t.contains(want), "{want} missing from\n{t}");
        }
        // The empty bottom layer has no LayerFeature (a Set is required).
        assert!(!t.contains("<LayerFeature layerRef=\"bottom\">"));
    }

    #[test]
    fn every_component_is_in_the_bom_and_pins_name_only_components() {
        let mut b = two_layer();
        // R2 is in no BOM line, and unfitted; a pad names U9, which isn't
        // placed.
        let mut r2 = b.components[0].clone();
        r2.refdes = "R2".into();
        r2.populate = false;
        b.components.push(r2);
        let mut pad = b.layers[0].items[0].clone();
        pad.pin = Some(("U9".into(), "1".into()));
        b.layers[0].items.push(pad);
        let t = write(&b, &sw()).unwrap();
        assert!(t.contains(
            "<BomItem OEMDesignNumberRef=\"r0402:10k\" quantity=\"1\" category=\"ELECTRICAL\">"
        ));
        assert!(t.contains("<RefDes name=\"R2\" populate=\"false\"/>"));
        assert!(t.contains("<RefDes name=\"R1\" populate=\"true\"/>"));
        assert!(!t.contains("componentRef=\"U9\""));
        assert_eq!(
            t.matches("<Pad>").count(),
            2,
            "U9's pad is kept, without its pin"
        );
    }

    #[test]
    fn a_bottom_part_is_mirrored_and_named_on_the_bottom_layer() {
        let mut b = two_layer();
        b.components[0].bottom = true;
        b.components[0].rotation_mdeg = -45_500;
        let t = write(&b, &sw()).unwrap();
        assert!(t.contains("layerRef=\"bottom\" mountType=\"SMT\">"));
        // ryueda's -45.5° on the bottom is written as 45.5 (#1422).
        assert!(t.contains("<Xform rotation=\"45.5\" mirror=\"true\"/>"));
    }
}
