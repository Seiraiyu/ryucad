//! The file's dictionaries: standard and user primitives, line and fill
//! descriptors, each read in its own `units`.
//!
//! IPC-2581's standard primitives are ODB++'s standard symbols under other
//! names, so they are read straight into ryu-board's [`StandardSymbol`]:
//! `Circle` is `Round`, `RectRound` and `RectCham` are `Rect` with their
//! corners, `Thermal` is a thermal whose gaps are its spokes' width. A
//! `Contour` or `RectCorner` stays an outline. `Hexagon`, `Octagon` and
//! the hexagonal and octagonal donuts and thermals, which no file seen
//! holds, are counted as unknown.

use std::collections::BTreeMap;

use ryu_board::geom::Mdeg;
use ryu_board::symbol::{CornerSet, Corners, StandardSymbol, Thermal, ThermalForm};

use super::geom::{self, Contour, Drawn, Path, Step, Xform};
use super::{Cx, ParseError, Units, child, name};

/// A standard primitive in its own frame, centred on its origin.
#[derive(Clone, Debug, PartialEq)]
pub enum Primitive {
    Symbol(StandardSymbol),
    /// A `Contour` or a `RectCorner`, as its outlines.
    Outline(Vec<Contour>),
}

/// A dictionary's standard primitive, its own `Xform` and its fill.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub primitive: Primitive,
    pub xform: Xform,
    pub fill: Fill,
}

/// A user primitive: what it draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct User {
    pub items: Vec<Drawn>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineEnd {
    Round,
    Square,
    None,
}

/// A pen: its ends and width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineDesc {
    pub end: LineEnd,
    pub width: i64,
}

/// `FillDesc@fillProperty`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fill {
    /// `FILL`, and what a shape with no fill descriptor is.
    #[default]
    Solid,
    /// `HOLLOW`: its outline drawn with its pen.
    Hollow,
    /// `HATCH` and `MESH`.
    Hatch,
    /// `VOID`: drawn as nothing.
    Void,
}

/// Every dictionary the file holds, by id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dictionaries {
    pub standard: BTreeMap<String, Entry>,
    pub user: BTreeMap<String, User>,
    pub line: BTreeMap<String, LineDesc>,
    pub fill: BTreeMap<String, Fill>,
}

/// A `LineDesc` element.
pub(crate) fn line_desc(cx: &mut Cx, n: roxmltree::Node) -> Result<LineDesc, ParseError> {
    let end = match n.attribute("lineEnd").map(str::trim) {
        None | Some("ROUND") => LineEnd::Round,
        Some("SQUARE") => LineEnd::Square,
        Some("NONE") => LineEnd::None,
        Some(e) => return Err(ParseError::new("number", format!("lineEnd {e:?}")).at(n)),
    };
    Ok(LineDesc {
        end,
        width: cx.len_or(n, "lineWidth", 0)?,
    })
}

/// A `FillDesc` element.
pub(crate) fn fill_desc(n: roxmltree::Node) -> Result<Fill, ParseError> {
    match n.attribute("fillProperty").map(str::trim) {
        None | Some("FILL") => Ok(Fill::Solid),
        Some("HOLLOW") => Ok(Fill::Hollow),
        Some("HATCH" | "MESH") => Ok(Fill::Hatch),
        Some("VOID") => Ok(Fill::Void),
        Some(f) => Err(ParseError::new("number", format!("fillProperty {f:?}")).at(n)),
    }
}

/// The corners a `RectRound` or `RectCham` names, by ODB++'s numbers.
fn corners(cx: &mut Cx, n: roxmltree::Node) -> Result<CornerSet, ParseError> {
    let mut which = Vec::new();
    for (k, attr) in [
        (1, "upperRight"),
        (2, "upperLeft"),
        (3, "lowerLeft"),
        (4, "lowerRight"),
    ] {
        if cx.boolean(n, attr)?.unwrap_or(false) {
            which.push(k);
        }
    }
    Ok(CornerSet::of(&which).expect("corners 1 to 4"))
}

/// A standard primitive element, or `None` for an element that is none
/// (or one this reader doesn't draw; the caller counts it).
pub(crate) fn standard(cx: &mut Cx, n: roxmltree::Node) -> Result<Option<Primitive>, ParseError> {
    let sym = |s| Ok(Some(Primitive::Symbol(s)));
    match name(n) {
        "Circle" => sym(StandardSymbol::Round {
            d: cx.len(n, "diameter")?,
        }),
        "RectCenter" => sym(StandardSymbol::Rect {
            w: cx.len(n, "width")?,
            h: cx.len(n, "height")?,
            corners: Corners::SHARP,
        }),
        "RectRound" => {
            let (w, h, r) = (
                cx.len(n, "width")?,
                cx.len(n, "height")?,
                cx.len(n, "radius")?,
            );
            let which = corners(cx, n)?;
            let corners = if r == 0 || which == CornerSet::NONE {
                Corners::SHARP
            } else {
                Corners::rounded(r, which)
            };
            sym(StandardSymbol::Rect { w, h, corners })
        }
        "RectCham" => {
            let (w, h, c) = (
                cx.len(n, "width")?,
                cx.len(n, "height")?,
                cx.len(n, "chamfer")?,
            );
            let which = corners(cx, n)?;
            let corners = if c == 0 || which == CornerSet::NONE {
                Corners::SHARP
            } else {
                Corners::chamfered(c, which)
            };
            sym(StandardSymbol::Rect { w, h, corners })
        }
        "RectCorner" => {
            let [x0, y0] = geom::point(cx, n, "lowerLeftX", "lowerLeftY")?;
            let [x1, y1] = geom::point(cx, n, "upperRightX", "upperRightY")?;
            let outer = Path {
                start: [x0, y0],
                steps: vec![
                    Step::Line([x1, y0]),
                    Step::Line([x1, y1]),
                    Step::Line([x0, y1]),
                    Step::Line([x0, y0]),
                ],
            };
            Ok(Some(Primitive::Outline(vec![Contour {
                outer,
                holes: Vec::new(),
            }])))
        }
        "Oval" => sym(StandardSymbol::Oval {
            w: cx.len(n, "width")?,
            h: cx.len(n, "height")?,
        }),
        "Diamond" => sym(StandardSymbol::Diamond {
            w: cx.len(n, "width")?,
            h: cx.len(n, "height")?,
        }),
        "Ellipse" => sym(StandardSymbol::Ellipse {
            w: cx.len(n, "width")?,
            h: cx.len(n, "height")?,
        }),
        "Triangle" => sym(StandardSymbol::Triangle {
            base: cx.len(n, "base")?,
            h: cx.len(n, "height")?,
        }),
        "Donut" => {
            let (od, id) = (cx.len(n, "outerDiameter")?, cx.len(n, "innerDiameter")?);
            match n.attribute("shape").map(str::trim) {
                Some("ROUND") => sym(StandardSymbol::DonutRound { od, id }),
                Some("SQUARE") => sym(StandardSymbol::DonutSquare {
                    od,
                    id,
                    corners: Corners::SHARP,
                }),
                _ => Ok(None),
            }
        }
        "Thermal" => {
            let (od, id) = (cx.len(n, "outerDiameter")?, cx.len(n, "innerDiameter")?);
            // Revision C's `spokeWidth`; Allegro's revisions A and B write `gap`.
            let gap = match n.attribute("spokeWidth") {
                Some(_) => cx.len(n, "spokeWidth")?,
                None => cx.len_or(n, "gap", 0)?,
            };
            let spokes = match n.attribute("spokeCount") {
                None => 4,
                Some(s) => s
                    .trim()
                    .parse()
                    .map_err(|_| ParseError::new("number", format!("spokeCount {s:?}")).at(n))?,
            };
            let angle = match n.attribute("spokeStartAngle") {
                Some(a) => super::angle(a).map_err(|e| e.at(n))?,
                None => 0,
            };
            let form = match n.attribute("shape").map(str::trim) {
                Some("ROUND") => ThermalForm::RoundSquared { od, id },
                Some("SQUARE") => ThermalForm::Square {
                    os: od,
                    is: id,
                    corners: Corners::SHARP,
                    open: false,
                },
                _ => return Ok(None),
            };
            sym(StandardSymbol::Thermal(Thermal {
                form,
                angle: Mdeg::new(angle),
                spokes,
                gap,
            }))
        }
        "Butterfly" => match n.attribute("shape").map(str::trim) {
            Some("ROUND") => sym(StandardSymbol::ButterflyRound {
                d: cx.len(n, "diameter")?,
            }),
            Some("SQUARE") => sym(StandardSymbol::ButterflySquare {
                s: cx.len(n, "side")?,
            }),
            _ => Ok(None),
        },
        "Moire" => {
            let rings = n
                .attribute("ringNumber")
                .and_then(|r| r.trim().parse().ok())
                .ok_or_else(|| ParseError::new("number", "a Moire's ringNumber").at(n))?;
            let diameter = cx.len(n, "diameter")?;
            sym(StandardSymbol::Moire {
                ring_width: cx.len(n, "ringWidth")?,
                ring_gap: cx.len(n, "ringGap")?,
                rings,
                line_width: cx.len_or(n, "lineWidth", 0)?,
                line_length: cx.len_or(n, "lineLength", diameter)?,
                line_angle: Mdeg::new(match n.attribute("lineAngle") {
                    Some(a) => super::angle(a).map_err(|e| e.at(n))?,
                    None => 0,
                }),
            })
        }
        "Contour" => Ok(Some(Primitive::Outline(vec![geom::contour(cx, n)?]))),
        _ => Ok(None),
    }
}

/// Reads `f` in the dictionary's own `units`, else the file's.
fn in_units<T>(
    cx: &mut Cx,
    d: roxmltree::Node,
    f: impl FnOnce(&mut Cx) -> Result<T, ParseError>,
) -> Result<T, ParseError> {
    let file = cx.units;
    if let Some(u) = d.attribute("units") {
        cx.units = Units::from_attr(u)
            .ok_or_else(|| ParseError::new("number", format!("unknown units {u:?}")).at(d))?;
    }
    let r = f(cx);
    cx.units = file;
    r
}

/// Each entry of a dictionary: its id and its element children.
fn entries<'a, 'i>(
    d: roxmltree::Node<'a, 'i>,
) -> impl Iterator<Item = (Option<&'a str>, roxmltree::Node<'a, 'i>)> {
    d.children()
        .filter(|e| e.is_element())
        .map(|e| (e.attribute("id"), e))
}

fn id_of<'a>(id: Option<&'a str>, e: roxmltree::Node) -> Result<&'a str, ParseError> {
    id.ok_or_else(|| ParseError::new("missing", format!("a {} with no id", name(e))).at(e))
}

/// Every dictionary in `content`: pens and fills first, as primitives
/// refer to them.
pub(crate) fn read(cx: &mut Cx, content: roxmltree::Node) -> Result<Dictionaries, ParseError> {
    let mut out = Dictionaries::default();
    if let Some(d) = child(content, "DictionaryLineDesc") {
        in_units(cx, d, |cx| {
            for (id, e) in entries(d) {
                let id = id_of(id, e)?;
                if let Some(l) = child(e, "LineDesc") {
                    let l = line_desc(cx, l)?;
                    out.line.insert(id.to_owned(), l);
                }
            }
            Ok(())
        })?;
    }
    if let Some(d) = child(content, "DictionaryFillDesc") {
        for (id, e) in entries(d) {
            let id = id_of(id, e)?;
            if let Some(f) = child(e, "FillDesc") {
                out.fill.insert(id.to_owned(), fill_desc(f)?);
            }
        }
    }
    cx.lines = out.line.clone();
    cx.fills = out.fill.clone();
    if let Some(d) = child(content, "DictionaryStandard") {
        in_units(cx, d, |cx| {
            for (id, e) in entries(d) {
                let id = id_of(id, e)?;
                for p in e.children().filter(|p| p.is_element()) {
                    match standard(cx, p)? {
                        Some(primitive) => {
                            let xform = geom::xform(cx, child(p, "Xform"))?;
                            let fill = geom::fill(cx, p)?;
                            out.standard.insert(
                                id.to_owned(),
                                Entry {
                                    primitive,
                                    xform,
                                    fill,
                                },
                            );
                        }
                        None => cx.unknown(name(p)),
                    }
                }
            }
            Ok(())
        })?;
    }
    if let Some(d) = child(content, "DictionaryUser") {
        in_units(cx, d, |cx| {
            for (id, e) in entries(d) {
                let id = id_of(id, e)?;
                let mut items = Vec::new();
                for p in e.children().filter(|p| p.is_element()) {
                    geom::drawn(cx, p, &mut items)?;
                }
                out.user.insert(id.to_owned(), User { items });
            }
            Ok(())
        })?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    /// Allegro's style: inch dictionaries in a millimetre file.
    const DICT_DOC: &str = r#"<IPC-2581 revision="C" xmlns="http://webstds.ipc.org/2581">
  <Content roleRef="Owner">
    <DictionaryStandard units="INCH">
      <EntryStandard id="CIRCLE_1"><Circle diameter="0.025"/></EntryStandard>
      <EntryStandard id="RECT_2"><RectCenter width="0.050" height="0.025"/></EntryStandard>
      <EntryStandard id="RR"><RectRound width="0.050" height="0.025" radius="0.005" upperRight="true" upperLeft="false" lowerLeft="false" lowerRight="true"/></EntryStandard>
      <EntryStandard id="OVAL_3"><Oval width="0.060" height="0.030"><Xform rotation="90.0"/></Oval></EntryStandard>
      <EntryStandard id="TH"><Thermal gap="0.010" shape="ROUND" spokeCount="4" innerDiameter="0.050" outerDiameter="0.070" spokeStartAngle="45"/></EntryStandard>
      <EntryStandard id="OCT"><Octagon length="0.05"/></EntryStandard>
      <EntryStandard id="SHAPE_9"><Contour><Polygon><PolyBegin x="0" y="0"/><PolyStepSegment x="0.01" y="0"/><PolyStepSegment x="0" y="0.01"/><PolyStepSegment x="0" y="0"/></Polygon></Contour></EntryStandard>
    </DictionaryStandard>
    <DictionaryLineDesc units="INCH">
      <EntryLineDesc id="ROUND_8"><LineDesc lineWidth="0.008" lineEnd="ROUND"/></EntryLineDesc>
    </DictionaryLineDesc>
    <DictionaryFillDesc units="INCH">
      <EntryFillDesc id="HOLLOW"><FillDesc fillProperty="HOLLOW"/></EntryFillDesc>
    </DictionaryFillDesc>
    <DictionaryUser units="MILLIMETER">
      <EntryUser id="FIG"><UserSpecial><Polyline><PolyBegin x="0" y="0"/><PolyStepSegment x="1" y="0"/><LineDescRef id="ROUND_8"/></Polyline></UserSpecial></EntryUser>
      <EntryUser id="RING"><UserSpecial><Circle diameter="1.5"><LineDesc lineWidth="0.1" lineEnd="ROUND"/><FillDescRef id="HOLLOW"/></Circle><Text textString="X"/></UserSpecial></EntryUser>
    </DictionaryUser>
  </Content>
  <Ecad name="x"><CadHeader units="MILLIMETER"/></Ecad>
</IPC-2581>"#;

    #[test]
    fn dictionaries_read_every_kind_in_their_own_units() {
        let doc = parse(DICT_DOC).unwrap();
        let d = &doc.dict;
        assert_eq!(
            d.standard["CIRCLE_1"].primitive,
            Primitive::Symbol(StandardSymbol::Round { d: 635_000 })
        );
        assert_eq!(
            d.standard["RECT_2"].primitive,
            Primitive::Symbol(StandardSymbol::Rect {
                w: 1_270_000,
                h: 635_000,
                corners: Corners::SHARP
            })
        );
        assert_eq!(
            d.standard["RR"].primitive,
            Primitive::Symbol(StandardSymbol::Rect {
                w: 1_270_000,
                h: 635_000,
                corners: Corners::rounded(127_000, CornerSet::of(&[1, 4]).unwrap())
            })
        );
        assert_eq!(d.standard["OVAL_3"].xform.rotation_mdeg, 90_000);
        let Primitive::Symbol(StandardSymbol::Thermal(t)) = d.standard["TH"].primitive else {
            panic!("{:?}", d.standard["TH"])
        };
        assert_eq!((t.spokes, t.gap, t.angle), (4, 254_000, Mdeg::new(45_000)));
        assert_eq!(
            t.form,
            ThermalForm::RoundSquared {
                od: 1_778_000,
                id: 1_270_000
            }
        );
        assert!(
            matches!(d.standard["SHAPE_9"].primitive, Primitive::Outline(ref c) if c[0].outer.steps.len() == 3)
        );
        assert!(!d.standard.contains_key("OCT"));
        assert_eq!(
            d.line["ROUND_8"],
            LineDesc {
                end: LineEnd::Round,
                width: 203_200
            }
        );
        assert_eq!(d.fill["HOLLOW"], Fill::Hollow);
        assert_eq!(d.user["FIG"].items.len(), 1);
        let Drawn::Stroke { path, pen } = &d.user["FIG"].items[0] else {
            panic!()
        };
        assert_eq!(path.steps, [Step::Line([1_000_000, 0])]);
        assert_eq!(pen.width, 203_200);
        let [Drawn::Shape { fill, pen, .. }] = &d.user["RING"].items[..] else {
            panic!("{:?}", d.user["RING"])
        };
        assert_eq!((*fill, pen.unwrap().width), (Fill::Hollow, 100_000));
        assert_eq!(doc.unknown.get("Octagon"), Some(&1));
        assert_eq!(doc.unknown.get("Text"), Some(&1));
    }

    #[test]
    fn a_dictionary_in_unknown_units_or_an_entry_with_no_id_is_refused() {
        let bad = DICT_DOC.replace(
            r#"<DictionaryStandard units="INCH">"#,
            r#"<DictionaryStandard units="CUBIT">"#,
        );
        assert_eq!(parse(&bad).unwrap_err().reason, "number");
        let bad = DICT_DOC.replace(r#"<EntryStandard id="RECT_2">"#, "<EntryStandard>");
        let e = parse(&bad).unwrap_err();
        assert_eq!((e.reason, e.line), ("missing", Some(5)));
    }
}
