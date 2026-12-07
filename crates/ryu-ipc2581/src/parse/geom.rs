//! Polygons, contours, polylines, lines, arcs and transforms, in
//! nanometres and millidegrees as the file wrote them: arcs keep their
//! centres, and nothing is placed until a caller asks.

use ryu_board::geom::{Mdeg, Place};

use super::dict::{Fill, LineDesc, Primitive};
use super::{Cx, ParseError, child, name};

pub type Point = [i64; 2];

/// A step along a path: a straight segment to a point, or a circular arc
/// to `to` about `center`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Line(Point),
    Arc {
        to: Point,
        center: Point,
        clockwise: bool,
    },
}

impl Step {
    /// Where the step ends.
    pub fn to(&self) -> Point {
        match *self {
            Step::Line(p) | Step::Arc { to: p, .. } => p,
        }
    }
}

/// A path from `start` (`Polygon`, `Polyline`, `Cutout`, `Line`, `Arc`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Path {
    pub start: Point,
    pub steps: Vec<Step>,
}

/// A closed outline and its holes (`Contour`; a `Polygon` alone has none).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contour {
    pub outer: Path,
    pub holes: Vec<Path>,
}

/// `Xform`: an offset, a counterclockwise turn, a mirror and a scale in
/// millionths. IPC-2581 turns before it mirrors (`Mx·R(rotation)`), the
/// other way round from ODB++ (#1422).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Xform {
    pub offset: Point,
    pub rotation_mdeg: i64,
    pub mirror: bool,
    pub scale_ppm: Option<i64>,
}

impl Xform {
    /// The same placement in ryu-board's order (scale, mirror, turn,
    /// move): `Mx·R(θ)` is `R(−θ)·Mx`.
    pub fn to_place(&self) -> Place {
        Place {
            at: ryu_board::geom::Point::new(self.offset[0], self.offset[1]),
            rot: Mdeg::new(if self.mirror {
                -self.rotation_mdeg
            } else {
                self.rotation_mdeg
            }),
            mirror: self.mirror,
            scale: self.scale_ppm,
        }
    }
}

/// `p` placed by `x`: scaled, turned, mirrored (x negated), then moved.
/// Quarter turns are exact; other angles round each coordinate to the
/// nearest nanometre, ties to even.
pub fn place(p: Point, x: &Xform) -> Point {
    let q = x.to_place().point(ryu_board::geom::Point::new(p[0], p[1]));
    [q.x, q.y]
}

/// What a feature or a user primitive draws.
#[derive(Clone, Debug, PartialEq)]
pub enum Drawn {
    /// A stroke (`Line`, `Arc` as a path of one step, `Polyline`,
    /// `Outline`) and its pen.
    Stroke { path: Path, pen: LineDesc },
    /// An area (`Polygon`, `Contour`): filled, or drawn hollow with its pen.
    Area {
        contour: Contour,
        fill: Fill,
        pen: Option<LineDesc>,
    },
    /// A standard primitive written in place (`Circle`, `RectCenter` and
    /// the rest inside `UserSpecial`), centred on its `xform`'s offset.
    Shape {
        primitive: Primitive,
        xform: Xform,
        fill: Fill,
        pen: Option<LineDesc>,
    },
    /// A dictionary primitive (`StandardPrimitiveRef`, `UserPrimitiveRef`)
    /// placed at a point.
    Primitive {
        id: String,
        user: bool,
        at: Point,
        xform: Xform,
    },
}

impl Path {
    /// The path moved by `by`.
    pub fn moved(&self, by: Point) -> Path {
        let m = |p: Point| [p[0] + by[0], p[1] + by[1]];
        Path {
            start: m(self.start),
            steps: self
                .steps
                .iter()
                .map(|s| match *s {
                    Step::Line(p) => Step::Line(m(p)),
                    Step::Arc {
                        to,
                        center,
                        clockwise,
                    } => Step::Arc {
                        to: m(to),
                        center: m(center),
                        clockwise,
                    },
                })
                .collect(),
        }
    }
}

impl Path {
    /// The path placed by `x` (a mirror runs its arcs the other way).
    pub fn placed(&self, x: &Xform) -> Path {
        Path {
            start: place(self.start, x),
            steps: self
                .steps
                .iter()
                .map(|s| match *s {
                    Step::Line(p) => Step::Line(place(p, x)),
                    Step::Arc {
                        to,
                        center,
                        clockwise,
                    } => Step::Arc {
                        to: place(to, x),
                        center: place(center, x),
                        clockwise: clockwise != x.mirror,
                    },
                })
                .collect(),
        }
    }
}

impl Drawn {
    /// The drawing of a `Features` element at `at` under its `Xform`: a
    /// primitive or shape takes the transform as its own (when it has
    /// none; otherwise its own is kept and the case counted, as no file
    /// seen nests them), strokes and areas are placed by it.
    pub(crate) fn in_features(self, x: &Xform, at: Point, cx: &mut Cx) -> Drawn {
        if *x == Xform::default() {
            return self.moved(at);
        }
        match self {
            Drawn::Stroke { path, pen } => Drawn::Stroke {
                path: path.placed(x),
                pen,
            }
            .moved(at),
            Drawn::Area { contour, fill, pen } => Drawn::Area {
                contour: Contour {
                    outer: contour.outer.placed(x),
                    holes: contour.holes.iter().map(|h| h.placed(x)).collect(),
                },
                fill,
                pen,
            }
            .moved(at),
            Drawn::Primitive {
                id,
                user,
                at: inner,
                xform,
            } if xform == Xform::default() && inner == [0, 0] => Drawn::Primitive {
                id,
                user,
                at,
                xform: *x,
            },
            Drawn::Shape {
                primitive,
                xform,
                fill,
                pen,
            } if xform == Xform::default() => Drawn::Shape {
                primitive,
                xform: *x,
                fill,
                pen,
            }
            .moved(at),
            other => {
                cx.unknown("Xform");
                other.moved(at)
            }
        }
    }

    /// The drawing moved by `by` (a `Features` or `Marking` element's
    /// `Location`).
    pub fn moved(self, by: Point) -> Drawn {
        if by == [0, 0] {
            return self;
        }
        match self {
            Drawn::Stroke { path, pen } => Drawn::Stroke {
                path: path.moved(by),
                pen,
            },
            Drawn::Area { contour, fill, pen } => Drawn::Area {
                contour: Contour {
                    outer: contour.outer.moved(by),
                    holes: contour.holes.iter().map(|h| h.moved(by)).collect(),
                },
                fill,
                pen,
            },
            Drawn::Shape {
                primitive,
                mut xform,
                fill,
                pen,
            } => {
                xform.offset = [xform.offset[0] + by[0], xform.offset[1] + by[1]];
                Drawn::Shape {
                    primitive,
                    xform,
                    fill,
                    pen,
                }
            }
            Drawn::Primitive {
                id,
                user,
                at,
                xform,
            } => Drawn::Primitive {
                id,
                user,
                at: [at[0] + by[0], at[1] + by[1]],
                xform,
            },
        }
    }
}

/// A point from two length attributes.
pub(crate) fn point(
    cx: &mut Cx,
    n: roxmltree::Node,
    x: &str,
    y: &str,
) -> Result<Point, ParseError> {
    Ok([cx.len(n, x)?, cx.len(n, y)?])
}

/// The arc from `from` to `to` about `center`: kept, its radii compared
/// (a mismatch over a micrometre is counted, not refused: three-decimal
/// inch files miss by up to 25 µm).
fn arc(cx: &mut Cx, from: Point, to: Point, center: Point, clockwise: bool) -> Step {
    let r = |p: Point| {
        let (dx, dy) = (i128::from(p[0] - center[0]), i128::from(p[1] - center[1]));
        ((dx * dx + dy * dy) as u128).isqrt() as i64
    };
    let miss = (r(from) - r(to)).abs();
    if miss > 1_000 {
        cx.arcs.0 += 1;
        cx.arcs.1 = cx.arcs.1.max(miss);
    }
    Step::Arc {
        to,
        center,
        clockwise,
    }
}

/// A `Polygon`, `Polyline` or `Cutout`: `PolyBegin` and its steps. Other
/// children (its pen, its fill) are left to the caller.
pub(crate) fn path(cx: &mut Cx, n: roxmltree::Node) -> Result<Path, ParseError> {
    let mut start = None;
    let mut steps = Vec::new();
    let mut at = [0, 0];
    for c in n.children().filter(|c| c.is_element()) {
        match name(c) {
            "PolyBegin" => {
                if start.is_some() {
                    return Err(ParseError::new("number", "a second PolyBegin").at(c));
                }
                at = point(cx, c, "x", "y")?;
                start = Some(at);
            }
            "PolyStepSegment" | "PolyStepCurve" if start.is_none() => {
                return Err(ParseError::new("missing", "a step before PolyBegin").at(c));
            }
            "PolyStepSegment" => {
                at = point(cx, c, "x", "y")?;
                steps.push(Step::Line(at));
            }
            "PolyStepCurve" => {
                let to = point(cx, c, "x", "y")?;
                let center = point(cx, c, "centerX", "centerY")?;
                let cw = cx.boolean(c, "clockwise")?.unwrap_or(false);
                steps.push(arc(cx, at, to, center, cw));
                at = to;
            }
            _ => {}
        }
    }
    let start = start.ok_or_else(|| ParseError::new("missing", "no PolyBegin").at(n))?;
    Ok(Path { start, steps })
}

/// A `Contour`: its `Polygon` and its `Cutout`s.
pub(crate) fn contour(cx: &mut Cx, n: roxmltree::Node) -> Result<Contour, ParseError> {
    let outer = child(n, "Polygon")
        .ok_or_else(|| ParseError::new("missing", "a Contour with no Polygon").at(n))?;
    let outer = path(cx, outer)?;
    let mut holes = Vec::new();
    for c in n
        .children()
        .filter(|c| c.is_element() && name(*c) == "Cutout")
    {
        holes.push(path(cx, c)?);
    }
    Ok(Contour { outer, holes })
}

/// An `Xform`, or the identity when `n` has none.
pub(crate) fn xform(cx: &mut Cx, n: Option<roxmltree::Node>) -> Result<Xform, ParseError> {
    let Some(n) = n else {
        return Ok(Xform::default());
    };
    Ok(Xform {
        offset: [cx.len_or(n, "xOffset", 0)?, cx.len_or(n, "yOffset", 0)?],
        rotation_mdeg: match n.attribute("rotation") {
            Some(r) => super::angle(r).map_err(|e| e.at(n))?,
            None => 0,
        },
        mirror: cx.boolean(n, "mirror")?.unwrap_or(false),
        scale_ppm: match n.attribute("scale") {
            Some(s) => Some(super::fixed(s, 1_000_000, &mut (0, 0)).map_err(|e| e.at(n))?),
            None => None,
        },
    })
}

/// An element's pen: its `LineDesc`, else its `LineDescRef` resolved
/// against the dictionary, else none.
pub(crate) fn pen(cx: &mut Cx, n: roxmltree::Node) -> Result<Option<LineDesc>, ParseError> {
    if let Some(d) = child(n, "LineDesc") {
        return super::dict::line_desc(cx, d).map(Some);
    }
    match child(n, "LineDescRef") {
        Some(r) => {
            let id = r.attribute("id").unwrap_or("");
            cx.lines.get(id).copied().map(Some).ok_or_else(|| {
                ParseError::new("reference", format!("no line descriptor {id:?}")).at(r)
            })
        }
        None => Ok(None),
    }
}

/// An element's fill: its `FillDesc`, else its `FillDescRef`, else solid.
pub(crate) fn fill(cx: &mut Cx, n: roxmltree::Node) -> Result<Fill, ParseError> {
    if let Some(d) = child(n, "FillDesc") {
        return super::dict::fill_desc(d);
    }
    match child(n, "FillDescRef") {
        Some(r) => {
            let id = r.attribute("id").unwrap_or("");
            cx.fills.get(id).copied().ok_or_else(|| {
                ParseError::new("reference", format!("no fill descriptor {id:?}")).at(r)
            })
        }
        None => Ok(Fill::Solid),
    }
}

fn stroke(cx: &mut Cx, n: roxmltree::Node, path: Path) -> Result<Drawn, ParseError> {
    let pen = pen(cx, n)?
        .ok_or_else(|| ParseError::new("missing", format!("a {} with no pen", name(n))).at(n))?;
    Ok(Drawn::Stroke { path, pen })
}

/// What `n` draws, pushed onto `out`: a stroke, an area, a primitive in
/// place or by reference, or (a `UserSpecial`) everything in it. Elements
/// that draw nothing here (`Location`, `Xform`, pens, fills) are passed
/// over; `Text` and unknown shapes are counted in `cx.unknown`.
pub(crate) fn drawn(
    cx: &mut Cx,
    n: roxmltree::Node,
    out: &mut Vec<Drawn>,
) -> Result<(), ParseError> {
    match name(n) {
        "Line" => {
            let start = point(cx, n, "startX", "startY")?;
            let end = point(cx, n, "endX", "endY")?;
            let d = stroke(
                cx,
                n,
                Path {
                    start,
                    steps: vec![Step::Line(end)],
                },
            )?;
            out.push(d);
        }
        "Arc" => {
            let start = point(cx, n, "startX", "startY")?;
            let end = point(cx, n, "endX", "endY")?;
            let center = point(cx, n, "centerX", "centerY")?;
            let cw = cx.boolean(n, "clockwise")?.unwrap_or(false);
            let step = arc(cx, start, end, center, cw);
            let d = stroke(
                cx,
                n,
                Path {
                    start,
                    steps: vec![step],
                },
            )?;
            out.push(d);
        }
        "Polyline" => {
            let p = path(cx, n)?;
            out.push(stroke(cx, n, p)?);
        }
        "Outline" => {
            let poly = child(n, "Polygon")
                .ok_or_else(|| ParseError::new("missing", "an Outline with no Polygon").at(n))?;
            let p = path(cx, poly)?;
            out.push(stroke(cx, n, p)?);
        }
        "Polygon" => {
            let outer = path(cx, n)?;
            let fill = fill(cx, n)?;
            let pen = pen(cx, n)?;
            out.push(Drawn::Area {
                contour: Contour {
                    outer,
                    holes: Vec::new(),
                },
                fill,
                pen,
            });
        }
        "Contour" => {
            let contour = contour(cx, n)?;
            // Allegro writes a contour's fill and pen in its Polygon.
            let poly = child(n, "Polygon").unwrap_or(n);
            let has = |e: roxmltree::Node, a: &str, b: &str| {
                child(e, a).is_some() || child(e, b).is_some()
            };
            let fill = fill(
                cx,
                if has(n, "FillDesc", "FillDescRef") {
                    n
                } else {
                    poly
                },
            )?;
            let pen = pen(
                cx,
                if has(n, "LineDesc", "LineDescRef") {
                    n
                } else {
                    poly
                },
            )?;
            out.push(Drawn::Area { contour, fill, pen });
        }
        "StandardPrimitiveRef" | "UserPrimitiveRef" => {
            let id = n
                .attribute("id")
                .ok_or_else(|| ParseError::new("missing", "a reference with no id").at(n))?;
            let xform = xform(cx, child(n, "Xform"))?;
            out.push(Drawn::Primitive {
                id: id.to_owned(),
                user: name(n) == "UserPrimitiveRef",
                at: [0, 0],
                xform,
            });
        }
        "UserSpecial" => {
            for c in n.children().filter(|c| c.is_element()) {
                drawn(cx, c, out)?;
            }
        }
        "Location"
        | "Xform"
        | "LineDesc"
        | "LineDescRef"
        | "FillDesc"
        | "FillDescRef"
        | "ColorRef"
        | "Color"
        | "NonstandardAttribute" => {}
        other => match super::dict::standard(cx, n)? {
            Some(primitive) => {
                let xform = xform(cx, child(n, "Xform"))?;
                let fill = fill(cx, n)?;
                let pen = pen(cx, n)?;
                out.push(Drawn::Shape {
                    primitive,
                    xform,
                    fill,
                    pen,
                });
            }
            None => cx.unknown(other),
        },
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::parse::{Cx, Units};

    pub(crate) fn with<T>(xml: &str, u: Units, f: impl FnOnce(&mut Cx, roxmltree::Node) -> T) -> T {
        let doc = roxmltree::Document::parse(xml).unwrap();
        let mut cx = Cx::new(u);
        f(&mut cx, doc.root_element())
    }

    fn path_of(xml: &str, u: Units) -> Path {
        with(xml, u, |cx, n| path(cx, n).unwrap())
    }

    fn xform_of(xml: &str) -> Xform {
        with(xml, Units::Millimeter, |cx, n| xform(cx, Some(n)).unwrap())
    }

    #[test]
    fn polylines_and_contours_keep_their_arcs() {
        let p = path_of(
            r#"<Polyline><PolyBegin x="1.750" y="0.212"/><PolyStepSegment x="1.750" y="0.242"/><PolyStepCurve x="1.742" y="0.250" centerX="1.742000" centerY="0.242000" clockwise="false"/><LineDescRef id="R8"/></Polyline>"#,
            Units::Inch,
        );
        assert_eq!(p.start, [44_450_000, 5_384_800]);
        assert_eq!(p.steps[0], Step::Line([44_450_000, 6_146_800]));
        assert_eq!(
            p.steps[1],
            Step::Arc {
                to: [44_246_800, 6_350_000],
                center: [44_246_800, 6_146_800],
                clockwise: false
            }
        );
        let x = xform_of(r#"<Xform rotation="82.601" mirror="true"/>"#);
        assert_eq!((x.rotation_mdeg, x.mirror), (82_601, true));
        let x = xform_of(r#"<Xform xOffset="1" yOffset="-0.5" rotation="90.0005" scale="2"/>"#);
        assert_eq!(x.offset, [1_000_000, -500_000]);
        assert_eq!(x.rotation_mdeg, 90_000);
        assert_eq!(x.scale_ppm, Some(2_000_000));
        assert_eq!(xform_of("<Xform/>"), Xform::default());

        let c = with(
            r#"<Contour><Polygon><PolyBegin x="0" y="0"/><PolyStepSegment x="2" y="0"/><PolyStepSegment x="2" y="2"/><PolyStepSegment x="0" y="0"/></Polygon><Cutout><PolyBegin x="1" y="0.5"/><PolyStepCurve x="1" y="0.5" centerX="1" centerY="1" clockwise="true"/></Cutout></Contour>"#,
            Units::Millimeter,
            |cx, n| contour(cx, n).unwrap(),
        );
        assert_eq!(c.outer.steps.len(), 3);
        assert_eq!(c.holes.len(), 1);
        assert!(matches!(
            c.holes[0].steps[0],
            Step::Arc {
                clockwise: true,
                ..
            }
        ));
    }

    #[test]
    fn a_path_needs_its_beginning_and_an_arc_that_misses_is_counted() {
        with(
            r#"<Polygon><PolyStepSegment x="1" y="0"/></Polygon>"#,
            Units::Millimeter,
            |cx, n| {
                assert_eq!(path(cx, n).unwrap_err().reason, "missing");
            },
        );
        with(r#"<Polygon/>"#, Units::Millimeter, |cx, n| {
            assert_eq!(path(cx, n).unwrap_err().reason, "missing");
        });
        // testcase3 rev B's worst: radii 13 and 12.4 mils.
        with(
            r#"<Polyline><PolyBegin x="0.488" y="0.150"/><PolyStepCurve x="0.500" y="0.138" centerX="0.487" centerY="0.138" clockwise="true"/></Polyline>"#,
            Units::Inch,
            |cx, n| {
                path(cx, n).unwrap();
                assert_eq!(cx.arcs.0, 1);
                assert!((24_000..25_000).contains(&cx.arcs.1), "{:?}", cx.arcs);
            },
        );
    }

    #[test]
    fn strokes_need_a_pen_that_resolves() {
        with(
            r#"<Line startX="0" startY="0" endX="1" endY="0"><LineDescRef id="NOPE"/></Line>"#,
            Units::Millimeter,
            |cx, n| {
                let e = drawn(cx, n, &mut Vec::new()).unwrap_err();
                assert_eq!(e.reason, "reference");
            },
        );
        with(
            r#"<Arc startX="1" startY="0" endX="0" endY="1" centerX="0" centerY="0" clockwise="false"/>"#,
            Units::Millimeter,
            |cx, n| {
                let e = drawn(cx, n, &mut Vec::new()).unwrap_err();
                assert_eq!(e.reason, "missing");
            },
        );
        with(
            r#"<Line startX="0" startY="0" endX="1" endY="0"><LineDesc lineWidth="0.2" lineEnd="SQUARE"/></Line>"#,
            Units::Millimeter,
            |cx, n| {
                let mut out = Vec::new();
                drawn(cx, n, &mut out).unwrap();
                let Drawn::Stroke { path, pen } = &out[0] else {
                    panic!("{out:?}")
                };
                assert_eq!(path.steps, [Step::Line([1_000_000, 0])]);
                assert_eq!(pen.width, 200_000);
            },
        );
    }

    /// testcase3 (Allegro 17.2, rev C) U11: a PLCC28 on the bottom,
    /// turned 82.601° and mirrored, its pins against the pads Allegro drew
    /// for them (inches to three decimals, so each within half a mil).
    #[test]
    fn a_mirrored_component_places_its_pins_as_allegro_drew_them() {
        const PINS: [([f64; 2], [f64; 2]); 28] = [
            ([0.0, 0.210], [1.958, 1.377]),
            ([-0.050, 0.210], [1.965, 1.327]),
            ([-0.100, 0.210], [1.971, 1.278]),
            ([-0.150, 0.210], [1.978, 1.228]),
            ([-0.210, 0.150], [1.926, 1.161]),
            ([-0.210, 0.100], [1.876, 1.155]),
            ([-0.210, 0.050], [1.827, 1.148]),
            ([-0.210, 0.0], [1.777, 1.142]),
            ([-0.210, -0.050], [1.727, 1.135]),
            ([-0.210, -0.100], [1.678, 1.129]),
            ([-0.210, -0.150], [1.628, 1.122]),
            ([-0.150, -0.210], [1.561, 1.174]),
            ([-0.100, -0.210], [1.555, 1.224]),
            ([-0.050, -0.210], [1.548, 1.273]),
            ([0.0, -0.210], [1.542, 1.323]),
            ([0.050, -0.210], [1.535, 1.373]),
            ([0.100, -0.210], [1.529, 1.422]),
            ([0.150, -0.210], [1.522, 1.472]),
            ([0.210, -0.150], [1.574, 1.539]),
            ([0.210, -0.100], [1.624, 1.545]),
            ([0.210, -0.050], [1.673, 1.552]),
            ([0.210, 0.0], [1.723, 1.558]),
            ([0.210, 0.050], [1.773, 1.565]),
            ([0.210, 0.100], [1.822, 1.571]),
            ([0.210, 0.150], [1.872, 1.578]),
            ([0.150, 0.210], [1.939, 1.526]),
            ([0.100, 0.210], [1.945, 1.476]),
            ([0.050, 0.210], [1.952, 1.427]),
        ];
        let mils = |v: f64| (v * 25_400_000.0).round() as i64;
        let x = Xform {
            offset: [mils(1.750), mils(1.350)],
            rotation_mdeg: 82_601,
            mirror: true,
            scale_ppm: None,
        };
        for (pin, pad) in PINS {
            let got = place([mils(pin[0]), mils(pin[1])], &x);
            for k in 0..2 {
                assert!(
                    (got[k] - mils(pad[k])).abs() <= 12_701,
                    "{pin:?} placed at {got:?}, Allegro's pad at {pad:?}"
                );
            }
        }
        // The other conventions miss by tens of mils.
        let odb = Place {
            at: ryu_board::geom::Point::new(x.offset[0], x.offset[1]),
            rot: Mdeg::new(x.rotation_mdeg),
            mirror: true,
            scale: None,
        };
        let p = odb.point(ryu_board::geom::Point::new(mils(-0.210), 0));
        assert!((p.y - mils(1.142)).abs() > 1_000_000);
    }

    #[test]
    fn quarter_turns_place_exactly() {
        let x = Xform {
            offset: [10, 20],
            rotation_mdeg: 90_000,
            mirror: true,
            scale_ppm: None,
        };
        // Turn (1, 2) to (-2, 1), mirror to (2, 1), move.
        assert_eq!(place([1, 2], &x), [12, 21]);
        let x = Xform { mirror: false, ..x };
        assert_eq!(place([1, 2], &x), [8, 21]);
    }
}
