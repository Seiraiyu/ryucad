//! IPC-2581 packages as ryueda footprints: each pin a pad (its shape from
//! the dictionary, through or SMD by the drill holes at its placed
//! places), the outline a courtyard, silkscreen and assembly markings
//! drawn on `silk.top` and `fab.top`. Packages are written as on the top
//! side; a bottom placement mirrors them.

use super::board::{Layers, arc_ops};
use crate::board::file::Op;
use crate::error::Code;
use crate::footprint::{
    Anchor, Corner, Drill, Footprint, Graphic, Margins, Mount, Pad, PadKind, PadShape, Shape,
};
use crate::id::Id;
use crate::import::model::{LibFootprint, Note};
use ryu_board::symbol::{CornerSet, StandardSymbol};
use ryu_ipc2581::parse::Doc;
use ryu_ipc2581::parse::dict::{Fill, Primitive};
use ryu_ipc2581::parse::geom::{self, Contour, Drawn, Path, Point, Step, Xform};
use ryu_ipc2581::parse::step::{Function, Package, Pin};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// How far a hole may sit from a pin's placed place and still be its
/// drill: half a mil and a nanometre, as the files write both to three
/// decimals of an inch.
pub(crate) const NEAR: i64 = 12_701;

/// A flattened outline's chords lie within this of its arcs.
const FLATTEN_NM: i64 = 1_000;

/// Every drill hole on the board: its place, diameter, plating and the
/// component its set names, found by place.
pub(crate) struct Holes {
    pub list: Vec<(Point, i64, bool, Option<String>)>,
    /// Each hole's net, by its index in `list`.
    nets: Vec<Option<String>>,
    cells: HashMap<(i64, i64), Vec<usize>>,
}

impl Holes {
    pub(crate) fn of(doc: &Doc) -> Holes {
        let drills: BTreeSet<&str> = doc
            .layers
            .iter()
            .filter(|l| matches!(l.function, Function::Drill { .. }))
            .map(|l| l.name.as_str())
            .collect();
        let mut list = Vec::new();
        let mut nets = Vec::new();
        for f in &doc.step.features {
            if !drills.contains(f.layer.as_str()) {
                continue;
            }
            for s in &f.sets {
                for h in &s.holes {
                    list.push((
                        h.at,
                        h.diameter,
                        h.plating != "NONPLATED",
                        s.component.clone(),
                    ));
                    nets.push(s.net.clone());
                }
            }
        }
        for s in &doc.step.stacks {
            if let Some(h) = &s.hole {
                list.push((h.at, h.diameter, h.plating != "NONPLATED", None));
                nets.push(s.net.clone());
            }
        }
        let mut cells: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        for (i, h) in list.iter().enumerate() {
            cells.entry(Self::cell(h.0)).or_default().push(i);
        }
        Holes { list, nets, cells }
    }

    fn cell(p: Point) -> (i64, i64) {
        (p[0].div_euclid(NEAR), p[1].div_euclid(NEAR))
    }

    /// The hole nearest `p` within [`NEAR`], a hole of `component`'s
    /// first: its diameter and plating.
    fn at(&self, p: Point, component: &str) -> Option<(i64, bool)> {
        self.index_at(p, component)
            .map(|i| (self.list[i].1, self.list[i].2))
    }

    /// The index of the hole nearest `p` within [`NEAR`], a hole of
    /// `component`'s first.
    pub(crate) fn index_at(&self, p: Point, component: &str) -> Option<usize> {
        self.nearest(p, |i| {
            u8::from(self.list[i].3.as_deref() != Some(component))
        })
    }

    /// The index of the hole nearest `p` within [`NEAR`] for a via on
    /// `net` (none when empty): a hole of its own net first, then one of
    /// no net, then any. Blind vias of two nets stack at one place, each
    /// with its own hole (#2381).
    pub(crate) fn index_on(&self, p: Point, net: &str) -> Option<usize> {
        self.nearest(p, |i| match self.net(i) {
            n if n == net => 0,
            "" => 1,
            _ => 2,
        })
    }

    /// The net of hole `i`, empty when it has none.
    pub(crate) fn net(&self, i: usize) -> &str {
        self.nets[i].as_deref().unwrap_or("")
    }

    /// The index of the hole within [`NEAR`] of `p` that `class` puts
    /// first (the lowest), the nearest of those.
    fn nearest(&self, p: Point, class: impl Fn(usize) -> u8) -> Option<usize> {
        let (cx, cy) = Self::cell(p);
        let mut best: Option<(u8, i128, usize)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &i in self.cells.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                    let (q, ..) = self.list[i];
                    let (ex, ey) = (i128::from(q[0] - p[0]), i128::from(q[1] - p[1]));
                    let d2 = ex * ex + ey * ey;
                    if d2 > i128::from(NEAR) * i128::from(NEAR) {
                        continue;
                    }
                    let key = (class(i), d2, i);
                    if best.is_none_or(|b| key < b) {
                        best = Some(key);
                    }
                }
            }
        }
        best.map(|(.., i)| i)
    }
}

/// Whether a package's pins go by `name` rather than `number`: Zuken's
/// numbers are indexes (`0.0`), and its nets name pins by name.
fn by_name(doc: &Doc, pkg: &Package) -> bool {
    let comps: BTreeSet<&str> = doc
        .step
        .components
        .iter()
        .filter(|c| c.package == pkg.name)
        .map(|c| c.refdes.as_str())
        .collect();
    let named: BTreeSet<&str> = doc
        .step
        .nets
        .values()
        .flatten()
        .filter(|(c, _)| comps.contains(c.as_str()))
        .map(|(_, p)| p.as_str())
        .collect();
    let count = |f: fn(&Pin) -> Option<&str>| {
        pkg.pins
            .iter()
            .filter(|p| f(p).is_some_and(|n| named.contains(n)))
            .count()
    };
    count(|p| p.name.as_deref()) > count(|p| Some(p.number.as_str()))
}

/// The corner ryueda calls ODB++'s corner `k` (1 top right, 2 top left,
/// 3 bottom left, 4 bottom right).
fn corner(k: u8) -> Corner {
    match k {
        1 => Corner::TopRight,
        2 => Corner::TopLeft,
        3 => Corner::BottomLeft,
        _ => Corner::BottomRight,
    }
}

fn corners(set: CornerSet) -> Vec<Corner> {
    (1..=4).filter(|k| set.has(*k)).map(corner).collect()
}

/// `part` in millionths of `whole`, ties to even.
fn ratio(part: i64, whole: i64) -> i64 {
    ryu_board::geom::div_round(i128::from(part) * 1_000_000, i128::from(whole.max(1))) as i64
}

/// A standard symbol as one of ryueda's pad shapes and its size, when it
/// is one; otherwise `None` (it becomes a custom pad).
pub(crate) fn simple_pad(s: &StandardSymbol) -> Option<(PadShape, [i64; 2])> {
    match *s {
        StandardSymbol::Round { d } => Some((PadShape::Circle, [d, d])),
        StandardSymbol::Square { s } => Some((PadShape::Rect, [s, s])),
        StandardSymbol::Oval { w, h } if w == h => Some((PadShape::Circle, [w, w])),
        StandardSymbol::Oval { w, h } => Some((PadShape::Oval, [w, h])),
        StandardSymbol::Rect { w, h, corners: c } => {
            let min = w.min(h);
            let shape = if c.is_sharp() {
                PadShape::Rect
            } else if c.chamfered == CornerSet::NONE && c.rounded == CornerSet::ALL {
                PadShape::Roundrect {
                    ratio_ppm: ratio(c.round, min),
                }
            } else if c.chamfered == CornerSet::NONE {
                // Some corners rounded: the square ones "chamfered" by
                // nothing, the rest rounded.
                let square = (1..=4).filter(|k| !c.rounded.has(*k)).map(corner).collect();
                PadShape::Chamfered {
                    ratio_ppm: 0,
                    corners: square,
                    round_ratio_ppm: ratio(c.round, min),
                }
            } else {
                PadShape::Chamfered {
                    ratio_ppm: ratio(c.chamfer, min),
                    corners: corners(c.chamfered),
                    round_ratio_ppm: if c.rounded == CornerSet::NONE {
                        0
                    } else {
                        ratio(c.round, min)
                    },
                }
            };
            Some((shape, [w, h]))
        }
        _ => None,
    }
}

/// A parsed path as an exact ryu-board contour, its arcs about the
/// centres the file gives (a last point off the start closed by a line).
pub(crate) fn board_contour(path: &Path) -> Option<ryu_board::geom::Contour> {
    use ryu_board::geom::{Edge, Point as P};
    let mut edges = board_edges(path);
    let start = P::new(path.start[0], path.start[1]);
    let here = path.steps.last().map_or(path.start, Step::to);
    if here != path.start {
        edges.push(Edge::line(P::new(here[0], here[1]), start));
    }
    ryu_board::geom::Contour::new(edges).ok()
}

/// A parsed path's steps as ryu-board edges, left open.
pub(crate) fn board_edges(path: &Path) -> Vec<ryu_board::geom::Edge> {
    use ryu_board::geom::{Arc, Dir, Edge, Point as P};
    let p = |q: Point| P::new(q[0], q[1]);
    let mut edges = Vec::new();
    let mut here = path.start;
    for step in &path.steps {
        match *step {
            Step::Line(to) => {
                if to != here {
                    edges.push(Edge::line(p(here), p(to)));
                }
                here = to;
            }
            Step::Arc {
                to,
                center,
                clockwise,
            } => {
                if center != here && center != to {
                    edges.push(Edge::Arc(Arc {
                        start: p(here),
                        end: p(to),
                        centre: p(center),
                        dir: if clockwise { Dir::Cw } else { Dir::Ccw },
                    }));
                }
                here = to;
            }
        }
    }
    edges
}

/// Outer rings of a ryu-board shape, flattened (holes are counted in
/// `holes`, as ryueda's custom pads hold none).
pub(crate) fn rings(shape: &ryu_board::shape::Shape, holes: &mut usize) -> Vec<Vec<Point>> {
    use ryu_copper::poly;
    let opts = poly::FlattenOptions::new(FLATTEN_NM);
    let merged = poly::merge_layer(&poly::flatten_shape(shape, &opts), &[]);
    merged
        .polygons
        .iter()
        .map(|p| {
            *holes += p.holes.len();
            p.outer.iter().map(|q| [q.x, q.y]).collect()
        })
        .collect()
}

/// Regions of parsed contours as a ryu-board shape.
pub(crate) fn contours_shape(cs: &[Contour]) -> ryu_board::shape::Shape {
    use ryu_board::geom::Region;
    let regions = cs.iter().filter_map(|c| {
        let outer = board_contour(&c.outer)?;
        let mut r = Region::solid(outer);
        for h in &c.holes {
            if let Some(h) = board_contour(h) {
                r.holes.push(h);
            }
        }
        Some(r)
    });
    ryu_board::shape::Shape::regions(ryu_board::model::Polarity::Positive, regions)
}

/// A custom pad of these outlines: the polygons as its primitives, an
/// anchor circle at its origin half the outline's smaller side across
/// (and at least `drill`).
fn custom(polys: Vec<Vec<Point>>, drill: i64) -> Option<(PadShape, [i64; 2])> {
    let pts: Vec<Point> = polys.iter().flatten().copied().collect();
    let first = *pts.first()?;
    let b = pts
        .iter()
        .fold([first[0], first[1], first[0], first[1]], |b, p| {
            [
                b[0].min(p[0]),
                b[1].min(p[1]),
                b[2].max(p[0]),
                b[3].max(p[1]),
            ]
        });
    let a = ((b[2] - b[0]).min(b[3] - b[1]) / 2).max(drill).max(1_000);
    Some((
        PadShape::Custom {
            anchor: Anchor::Circle,
            primitives: polys
                .into_iter()
                .map(|points| Shape::Polygon {
                    points,
                    width_nm: 0,
                    fill: true,
                })
                .collect(),
        },
        [a, a],
    ))
}

/// What a pin is drawn with: its shape, size and its dictionary entry's
/// own transform, or `None`.
/// A board point taken back into a placed component's package frame:
/// IPC-2581 places by `at + Mx·R(θ)·p`, so `p = R(−θ)·Mx·(q − at)`.
fn unplace(q: Point, c: &ryu_ipc2581::parse::step::Component) -> Point {
    let (mut dx, dy) = (q[0] - c.at[0], q[1] - c.at[1]);
    if c.xform.mirror {
        dx = -dx;
    }
    let turn = ryu_board::geom::Place {
        at: ryu_board::geom::Point::new(0, 0),
        rot: ryu_board::geom::Mdeg::new(-c.xform.rotation_mdeg),
        mirror: false,
        scale: None,
    };
    let p = turn.point(ryu_board::geom::Point::new(dx, dy));
    [p.x, p.y]
}

/// Pin `number`'s copper as the board draws it for the package's first
/// placed component (ryueda's writer draws pads in place, not in the
/// dictionary), taken back into the package's frame about `centre`.
fn placed_contour(doc: &Doc, pkg: &Package, number: &str, centre: Point) -> Option<Contour> {
    for c in doc.step.components.iter().filter(|c| c.package == pkg.name) {
        for f in &doc.step.features {
            for s in &f.sets {
                for pad in &s.pads {
                    if pad.pin.as_ref() != Some(&(c.refdes.clone(), number.to_owned())) {
                        continue;
                    }
                    let Some(contour) = pad.features.iter().find_map(|d| match d {
                        Drawn::Area { contour, .. } => Some(contour),
                        _ => None,
                    }) else {
                        continue;
                    };
                    let back = |q: Point| {
                        let p = unplace(q, c);
                        [p[0] - centre[0], p[1] - centre[1]]
                    };
                    let path = |p: &Path| Path {
                        start: back(p.start),
                        steps: p
                            .steps
                            .iter()
                            .map(|s| match *s {
                                Step::Line(t) => Step::Line(back(t)),
                                Step::Arc {
                                    to,
                                    center,
                                    clockwise,
                                } => Step::Arc {
                                    to: back(to),
                                    center: back(center),
                                    clockwise: clockwise != c.xform.mirror,
                                },
                            })
                            .collect(),
                    };
                    return Some(Contour {
                        outer: path(&contour.outer),
                        holes: contour.holes.iter().map(path).collect(),
                    });
                }
            }
        }
    }
    None
}

/// A pad's outline about its centre as one of ryueda's shapes: a
/// rectangle or circle centred on it when it is one, else custom.
fn shape_of_contour(c: &Contour, drill: i64, holes: &mut usize) -> Option<(PadShape, [i64; 2])> {
    let o = &c.outer;
    let pts: Vec<Point> = std::iter::once(o.start)
        .chain(o.steps.iter().map(Step::to))
        .collect();
    let lines = o.steps.iter().all(|s| matches!(s, Step::Line(_)));
    if c.holes.is_empty() && lines {
        let xs: BTreeSet<i64> = pts.iter().map(|p| p[0]).collect();
        let ys: BTreeSet<i64> = pts.iter().map(|p| p[1]).collect();
        if xs.len() == 2 && ys.len() == 2 {
            let (x0, x1) = (*xs.first()?, *xs.last()?);
            let (y0, y1) = (*ys.first()?, *ys.last()?);
            if (x0 + x1).abs() <= 2 && (y0 + y1).abs() <= 2 {
                return Some((PadShape::Rect, [x1 - x0, y1 - y0]));
            }
        }
    }
    let arcs: Vec<(Point, Point)> = o
        .steps
        .iter()
        .filter_map(|s| match *s {
            Step::Arc { to, center, .. } => Some((to, center)),
            _ => None,
        })
        .collect();
    if c.holes.is_empty() && arcs.len() == o.steps.len() && !arcs.is_empty() {
        let r2 = |p: Point| i128::from(p[0]).pow(2) + i128::from(p[1]).pow(2);
        if arcs
            .iter()
            .all(|(_, ce)| ce[0].abs() <= 2 && ce[1].abs() <= 2)
        {
            let d = 2 * (r2(o.start) as u128).isqrt() as i64;
            return Some((PadShape::Circle, [d, d]));
        }
    }
    custom(
        rings(&contours_shape(std::slice::from_ref(c)), holes),
        drill,
    )
}

/// Where a pin drawn by its outline alone has its pad, in the pin's own
/// frame: the centre its arcs share when every step is an arc of one
/// centre (a round pad), else the middle of the outline's bounds. Zuken
/// writes every pin at `Location` 0,0 with its outline drawn where the
/// pad is, so the pad goes there and not on the package's origin.
fn outline_centre(c: &Contour) -> Point {
    let o = &c.outer;
    // A line to where it already is draws nothing (Zuken ends each full
    // arc with one, #2118); an arc to its own start is a whole circle.
    let mut from = o.start;
    let drawn = o.steps.iter().filter(|s| {
        let here = std::mem::replace(&mut from, s.to());
        !matches!(s, Step::Line(to) if *to == here)
    });
    let mut centres = drawn.map(|s| match *s {
        Step::Arc { center, .. } => Some(center),
        Step::Line(_) => None,
    });
    if let Some(Some(first)) = centres.next()
        && centres.all(|x| x == Some(first))
    {
        return first;
    }
    let pts = std::iter::once(o.start).chain(o.steps.iter().map(Step::to));
    let b = pts.fold([i64::MAX, i64::MAX, i64::MIN, i64::MIN], |b, p| {
        [
            b[0].min(p[0]),
            b[1].min(p[1]),
            b[2].max(p[0]),
            b[3].max(p[1]),
        ]
    });
    [b[0].midpoint(b[2]), b[1].midpoint(b[3])]
}

/// The offset of a pin's pad from its location before its own transform:
/// its outline's centre when the outline alone draws it, else nothing.
fn outline_offset(pin: &Pin, land: Option<&Pin>) -> Point {
    let prim = pin.primitive.is_some() || land.is_some_and(|l| l.primitive.is_some());
    match (&pin.outline, prim) {
        (Some(o), false) => outline_centre(o),
        _ => [0, 0],
    }
}

fn pin_shape(
    doc: &Doc,
    pin: &Pin,
    land: Option<&Pin>,
    drill: i64,
    holes: &mut usize,
    placed: Option<&Contour>,
) -> Option<(PadShape, [i64; 2], Xform)> {
    let prim = pin
        .primitive
        .as_ref()
        .or_else(|| land.and_then(|l| l.primitive.as_ref()));
    if let Some((id, user)) = prim {
        if *user {
            let u = doc.dict.user.get(id)?;
            let areas: Vec<Contour> = u
                .items
                .iter()
                .filter_map(|d| match d {
                    Drawn::Area { contour, fill, .. } if *fill != Fill::Void => {
                        Some(contour.clone())
                    }
                    _ => None,
                })
                .collect();
            let (s, size) = custom(rings(&contours_shape(&areas), holes), drill)?;
            return Some((s, size, Xform::default()));
        }
        let e = doc.dict.standard.get(id)?;
        let (s, size) = match &e.primitive {
            Primitive::Symbol(sym) => match simple_pad(sym) {
                Some(x) => x,
                None => {
                    let shape = ryu_board::shape::symbol_shape(sym).ok()?;
                    custom(rings(&shape, holes), drill)?
                }
            },
            Primitive::Outline(cs) => custom(rings(&contours_shape(cs), holes), drill)?,
        };
        return Some((s, size, e.xform));
    }
    if let Some(outline) = pin.outline.as_ref() {
        let about = Xform {
            offset: {
                let c = outline_centre(outline);
                [-c[0], -c[1]]
            },
            ..Xform::default()
        };
        let moved = Contour {
            outer: outline.outer.placed(&about),
            holes: outline.holes.iter().map(|h| h.placed(&about)).collect(),
        };
        let (s, size) = custom(
            rings(&contours_shape(std::slice::from_ref(&moved)), holes),
            drill,
        )?;
        return Some((s, size, Xform::default()));
    }
    let (s, size) = shape_of_contour(placed?, drill, holes)?;
    Some((s, size, Xform::default()))
}

/// A drawing as footprint shapes on its layer.
pub(crate) fn shapes_of(d: &Drawn) -> Vec<Shape> {
    let path_shapes = |p: &Path, width: i64| {
        let mut out = Vec::new();
        let mut here = p.start;
        for step in &p.steps {
            match *step {
                Step::Line(to) => {
                    if to != here {
                        out.push(Shape::Line {
                            start: here,
                            end: to,
                            width_nm: width,
                        });
                    }
                    here = to;
                }
                Step::Arc {
                    to,
                    center,
                    clockwise,
                } => {
                    if to == here {
                        let r = i128::from(here[0] - center[0]).pow(2)
                            + i128::from(here[1] - center[1]).pow(2);
                        out.push(Shape::Circle {
                            center,
                            radius_nm: (r as u128).isqrt() as i64,
                            width_nm: width,
                            fill: false,
                        });
                    } else {
                        for op in arc_ops(here, to, center, clockwise) {
                            if let Op::Arc { mid, to: end } = op {
                                out.push(Shape::Arc {
                                    start: here,
                                    mid,
                                    end,
                                    width_nm: width,
                                });
                            }
                        }
                    }
                    here = to;
                }
            }
        }
        out
    };
    match d {
        Drawn::Stroke { path, pen } => path_shapes(path, pen.width),
        Drawn::Area { contour, fill, pen } => {
            let filled = *fill == Fill::Solid;
            let width = pen.map_or(0, |p| p.width);
            if !filled {
                return path_shapes(&contour.outer, width.max(1));
            }
            let mut holes = 0;
            rings(&contours_shape(std::slice::from_ref(contour)), &mut holes)
                .into_iter()
                .map(|points| Shape::Polygon {
                    points,
                    width_nm: width,
                    fill: true,
                })
                .collect()
        }
        Drawn::Shape { .. } | Drawn::Primitive { .. } => Vec::new(),
    }
}

/// Every package the board places, as a footprint by the package's name.
pub fn footprints(
    doc: &Doc,
    _layers: &Layers,
    source: &str,
    notes: &mut Vec<Note>,
) -> BTreeMap<String, LibFootprint> {
    let holes = Holes::of(doc);
    let id = |k: &str, n: usize| Id::parse(&format!("{k}{n}"), "footprint object").expect("an ID");
    let mut out = BTreeMap::new();
    let (mut no_shape, mut ring_holes, mut drill_differs) = (Vec::new(), 0, Vec::new());
    let mut grown = Vec::new();
    for pkg in doc.step.packages.values() {
        let names = by_name(doc, pkg);
        let instances: Vec<_> = doc
            .step
            .components
            .iter()
            .filter(|c| c.package == pkg.name)
            .collect();
        let mut f = Footprint {
            name: pkg.name.clone(),
            description: String::new(),
            tags: Vec::new(),
            mount: Mount::Smd,
            flags: Vec::new(),
            margins: Margins::default(),
            pads: BTreeMap::new(),
            graphics: BTreeMap::new(),
            keepouts: BTreeMap::new(),
            fields: Default::default(),
            models: Vec::new(),
            height_nm: None,
            standoff_nm: None,
            jumpers: Vec::new(),
            net_ties: Vec::new(),
            assembly: Default::default(),
        };
        for pin in &pkg.pins {
            let number = if names {
                pin.name.clone().unwrap_or_else(|| pin.number.clone())
            } else {
                pin.number.clone()
            };
            // Its pad's centre: its location, moved by its own transform's
            // offset (testcase6's resistors), and its dictionary entry's
            // offset placed by it.
            let land = pkg.land.iter().find(|l| l.number == pin.number);
            let drawn = outline_offset(pin, land);
            let pad_centre = |entry: &Xform| {
                let o = [entry.offset[0] + drawn[0], entry.offset[1] + drawn[1]];
                let q = geom::place(o, &pin.xform);
                [pin.at[0] + q[0], pin.at[1] + q[1]]
            };
            // Its drill: the holes at its places, the most common if they
            // differ. A pin written SURFACE has none: a hole at it is a
            // via in its pad (Zuken's T4 puts them in 0402s' pads).
            let surface = pin.kind.eq_ignore_ascii_case("SURFACE");
            let mut drills: BTreeMap<(i64, bool), usize> = BTreeMap::new();
            for c in instances.iter().filter(|_| !surface) {
                let x = Xform {
                    offset: c.at,
                    ..c.xform
                };
                if let Some(h) = holes.at(geom::place(pad_centre(&Xform::default()), &x), &c.refdes)
                {
                    *drills.entry(h).or_default() += 1;
                }
            }
            if drills.len() > 1 {
                drill_differs.push(format!("{}.{number}", pkg.name));
            }
            let drill = drills
                .iter()
                .max_by_key(|(k, n)| (**n, std::cmp::Reverse(**k)))
                .map(|(k, _)| *k);
            let d = drill.map_or(0, |d| d.0);
            let placed = (pin.primitive.is_none() && pin.outline.is_none())
                .then(|| placed_contour(doc, pkg, &number, pad_centre(&Xform::default())))
                .flatten();
            let Some((shape, size, entry)) =
                pin_shape(doc, pin, land, d, &mut ring_holes, placed.as_ref())
                    .or_else(|| drill.map(|(d, _)| (PadShape::Circle, [d, d], Xform::default())))
            else {
                no_shape.push(format!("{}.{number}", pkg.name));
                continue;
            };
            let centre = pad_centre(&entry);
            // A non-plated hole is its own pad; a plated pad smaller than
            // its drill (a top pad smaller than the hole) grows to it.
            let (shape, size) = match drill {
                Some((d, false)) => (PadShape::Circle, [d, d]),
                Some((d, true))
                    if !matches!(shape, PadShape::Custom { .. })
                        && (size[0] < d || size[1] < d) =>
                {
                    grown.push(format!("{}.{number}", pkg.name));
                    (PadShape::Circle, [d, d])
                }
                _ => (shape, size),
            };
            let (kind, layers, drill) = match drill {
                Some((d, plated)) => (
                    if plated {
                        PadKind::Through
                    } else {
                        PadKind::Npth
                    },
                    vec![
                        "copper.all".to_owned(),
                        "mask.top".into(),
                        "mask.bottom".into(),
                    ],
                    Some(Drill::Round {
                        diameter_nm: d,
                        offset: [0, 0],
                    }),
                ),
                None => (
                    PadKind::Smd,
                    vec![
                        "copper.top".to_owned(),
                        "mask.top".into(),
                        "paste.top".into(),
                    ],
                    None,
                ),
            };
            if kind == PadKind::Through {
                f.mount = Mount::Through;
            }
            let n = f.pads.len() + 1;
            f.pads.insert(
                id("p", n),
                Pad {
                    stack: None,
                    unused: Default::default(),
                    paste: None,
                    number: Some(number),
                    kind,
                    shape,
                    at: centre,
                    rotation_mdeg: (pin.xform.rotation_mdeg + entry.rotation_mdeg)
                        .rem_euclid(360_000),
                    size,
                    drill,
                    layers,
                    margins: Margins::default(),
                    thermal: None,
                    property: None,
                    die_length_nm: None,
                },
            );
        }
        let graphic = |f: &mut Footprint, layer: &str, d: &Drawn| {
            for shape in shapes_of(d) {
                let n = f.graphics.len() + 1;
                f.graphics.insert(
                    id("g", n),
                    Graphic {
                        layer: layer.to_owned(),
                        shape,
                    },
                );
            }
        };
        if let Some(o) = &pkg.outline {
            let mut holes = 0;
            for points in rings(&contours_shape(std::slice::from_ref(o)), &mut holes) {
                let n = f.graphics.len() + 1;
                f.graphics.insert(
                    id("g", n),
                    Graphic {
                        layer: "courtyard.top".into(),
                        shape: Shape::Polygon {
                            points,
                            width_nm: 50_000,
                            fill: false,
                        },
                    },
                );
            }
        }
        for d in &pkg.silk {
            graphic(&mut f, "silk.top", d);
        }
        for d in &pkg.assembly {
            graphic(&mut f, "fab.top", d);
        }
        out.insert(
            pkg.name.clone(),
            LibFootprint {
                footprint: f,
                models: Vec::new(),
            },
        );
    }
    if !no_shape.is_empty() {
        notes.push(
            Note::warning(
                Code::ImportDropped,
                source,
                &no_shape.join(", "),
                "pins with no pad shape in the file: left out of their footprints",
            )
            .with("reason", "pad_shape"),
        );
    }
    if !grown.is_empty() {
        notes.push(
            Note::warning(
                Code::ImportDropped,
                source,
                &grown.join(", "),
                "plated pins whose pad is smaller than their drill: each pad is its drill's circle",
            )
            .with("reason", "pad_smaller_than_drill"),
        );
    }
    if ring_holes > 0 {
        notes.push(
            Note::warning(
                Code::ImportDropped,
                source,
                "footprints",
                &format!("{ring_holes} holes in custom pad and outline shapes left out"),
            )
            .with("reason", "region_hole"),
        );
    }
    if !drill_differs.is_empty() {
        notes.push(
            Note::warning(
                Code::ImportSymbolDiffers,
                source,
                &drill_differs.join(", "),
                "the components of one package have different drills at a pin: the most common taken",
            )
            .with("kind", "drill"),
        );
    }
    // A package written again under its name with other pins (11.D's
    // rule): a second form, which no component places.
    for name in &doc.step.repeated_packages {
        notes.push(
            Note::warning(
                Code::ImportSymbolDiffers,
                source,
                name,
                &format!("a package written again with other pins: imported as {name}"),
            )
            .with("kind", "footprint"),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import::model::Note;
    use ryu_ipc2581::parse::{parse, samples};

    fn fps(doc: &Doc) -> (BTreeMap<String, LibFootprint>, Vec<Note>) {
        let mut notes = Vec::new();
        let l = super::super::board::layers(doc, "board.xml", &mut notes).unwrap();
        let f = footprints(doc, &l, "board.xml", &mut notes);
        (f, notes)
    }

    #[test]
    fn packages_become_footprints_with_their_drills() {
        let doc = parse(&samples::step_doc()).unwrap();
        let (f, notes) = fps(&doc);
        assert!(notes.is_empty(), "{notes:?}");
        let plcc = &f["PLCC28"].footprint;
        assert_eq!(plcc.pads.len(), 28);
        assert!(
            plcc.pads
                .values()
                .all(|p| p.drill.is_none() && p.kind == PadKind::Smd)
        );
        let p1 = plcc
            .pads
            .values()
            .find(|p| p.number.as_deref() == Some("1"))
            .unwrap();
        assert_eq!(
            (&p1.shape, p1.size, p1.at),
            (&PadShape::Rect, [635_000, 1_905_000], [127_000, 5_334_000])
        );
        assert_eq!(p1.layers, ["copper.top", "mask.top", "paste.top"]);
        let j = &f["ELECTROMECH"].footprint;
        assert_eq!(j.mount, Mount::Through);
        assert!(j.pads.values().all(|p| p.drill
            == Some(Drill::Round {
                diameter_nm: 787_400,
                offset: [0, 0]
            })));
        assert!(
            j.pads
                .values()
                .all(|p| p.shape == PadShape::Circle && p.size == [1_574_800; 2])
        );
        assert!(j.graphics.values().any(|g| g.layer == "courtyard.top"));
        assert!(j.graphics.values().any(|g| g.layer == "fab.top"));
        assert!(
            j.check()
                .iter()
                .all(|x| x.severity != crate::fault::Severity::Error),
            "{:?}",
            j.check()
        );
        assert!(
            plcc.check()
                .iter()
                .all(|x| x.severity != crate::fault::Severity::Error)
        );
    }

    #[test]
    fn rect_rounds_and_chamfers_are_ryuedas_corner_shapes() {
        use ryu_board::symbol::Corners;
        let rr = StandardSymbol::Rect {
            w: 2_000,
            h: 1_000,
            corners: Corners::rounded(250, CornerSet::ALL),
        };
        assert_eq!(
            simple_pad(&rr),
            Some((PadShape::Roundrect { ratio_ppm: 250_000 }, [2_000, 1_000]))
        );
        let some = StandardSymbol::Rect {
            w: 2_000,
            h: 1_000,
            corners: Corners::rounded(100, CornerSet::of(&[1, 4]).unwrap()),
        };
        assert_eq!(
            simple_pad(&some).unwrap().0,
            PadShape::Chamfered {
                ratio_ppm: 0,
                corners: vec![Corner::TopLeft, Corner::BottomLeft],
                round_ratio_ppm: 100_000
            }
        );
        let cham = StandardSymbol::Rect {
            w: 1_000,
            h: 1_000,
            corners: Corners::chamfered(200, CornerSet::of(&[2]).unwrap()),
        };
        assert_eq!(
            simple_pad(&cham).unwrap().0,
            PadShape::Chamfered {
                ratio_ppm: 200_000,
                corners: vec![Corner::TopLeft],
                round_ratio_ppm: 0
            }
        );
        // A thermal is no simple pad: it becomes a custom one.
        assert_eq!(
            simple_pad(&StandardSymbol::Triangle { base: 10, h: 10 }),
            None
        );
    }

    #[test]
    fn a_custom_pad_is_its_outline_and_zukens_pins_go_by_name() {
        // Zuken: a pin named "1" (number 0.0) drawn as a circle outline,
        // its net naming it by name.
        let doc = samples::step_doc()
            .replace(
                r#"<Pin number="1" type="THRU" electricalType="ELECTRICAL"><Location x="0.0" y="0.0"/><StandardPrimitiveRef id="CIRCLE_3"/></Pin>"#,
                r#"<Pin name="1" type="THRU" number="0.0"><Location x="0" y="0"/><Outline><Polygon><PolyBegin x="-0.03" y="0"/><PolyStepCurve x="-0.03" y="0" centerX="0" centerY="0" clockwise="true"/></Polygon><LineDesc lineEnd="ROUND" lineWidth="0"/></Outline></Pin>"#,
            )
            .replace(
                r#"<Pin number="2" type="THRU" electricalType="ELECTRICAL">"#,
                r#"<Pin name="2" type="THRU" number="1.0">"#,
            )
            .replace(
                "<LayerFeature ",
                r#"<LogicalNet name="GND"><PinRef pin="1" componentRef="J1"/><PinRef pin="2" componentRef="J1"/></LogicalNet><LayerFeature "#,
            );
        let doc = parse(&doc).unwrap();
        let (f, _) = fps(&doc);
        let j = &f["ELECTROMECH"].footprint;
        let numbers: Vec<_> = j.pads.values().map(|p| p.number.clone().unwrap()).collect();
        assert_eq!(numbers, ["1", "2"]);
        let p1 = j.pads.values().next().unwrap();
        let PadShape::Custom { primitives, .. } = &p1.shape else {
            panic!("{:?}", p1.shape)
        };
        let Shape::Polygon { points, .. } = &primitives[0] else {
            panic!()
        };
        // A circle of 0.03 in radius, chords within a micrometre.
        assert!(points.len() > 16);
        assert!(points.iter().all(|p| {
            let r2 = i128::from(p[0]).pow(2) + i128::from(p[1]).pow(2);
            let r = (r2 as u128).isqrt() as i64;
            (r - 762_000).abs() <= 1_000
        }));
        assert!(
            p1.size[0] >= 787_400,
            "the anchor holds the drill: {:?}",
            p1.size
        );
        assert!(
            j.check()
                .iter()
                .all(|x| x.severity != crate::fault::Severity::Error),
            "{:?}",
            j.check()
        );
    }

    #[test]
    fn a_package_written_twice_is_a_second_form_and_said() {
        let doc = samples::step_doc().replacen(
            r#"<Package name="PLCC28""#,
            r#"<Package name="ELECTROMECH" type="OTHER"><Pin number="1" type="THRU"><Location x="0.0" y="0.0"/><StandardPrimitiveRef id="CIRCLE_3"/></Pin></Package><Package name="PLCC28""#,
            1,
        );
        let (f, notes) = fps(&parse(&doc).unwrap());
        assert_eq!(f["ELECTROMECH~2"].footprint.pads.len(), 1);
        assert_eq!(f["ELECTROMECH"].footprint.pads.len(), 2);
        let n = notes
            .iter()
            .find(|n| n.0.error.code == Code::ImportSymbolDiffers)
            .expect("said");
        assert_eq!(n.0.error.details["kind"], "footprint");
        assert!(n.0.error.message.contains("ELECTROMECH~2"), "{n:?}");
    }

    #[test]
    fn a_surface_pin_over_a_hole_stays_a_surface_pad() {
        // Zuken's T4: a via in an 0402's pad is a plated hole at the pin's
        // place, and the pin is written SURFACE: its pad has no drill.
        let doc = samples::step_doc().replace(
            r#"<Pin number="2" type="THRU" electricalType="ELECTRICAL">"#,
            r#"<Pin number="2" type="SURFACE" electricalType="ELECTRICAL">"#,
        );
        let doc = parse(&doc).unwrap();
        let (f, _) = fps(&doc);
        let j = &f["ELECTROMECH"].footprint;
        let p2 = j
            .pads
            .values()
            .find(|p| p.number.as_deref() == Some("2"))
            .unwrap();
        assert_eq!((p2.kind, &p2.drill), (PadKind::Smd, &None));
        let p1 = j.pads.values().next().unwrap();
        assert_eq!(p1.kind, PadKind::Through, "a THRU pin keeps its drill");
    }

    #[test]
    fn a_pin_drawn_away_from_its_location_is_a_pad_at_its_outline() {
        // Zuken's T4: every pin at Location 0,0, its outline drawn where
        // the pad is. Pin 2's circle is at 0.4,0, over J1's hole H110
        // (its land pad taken away, as Zuken writes none).
        let doc = samples::step_doc()
            .replace(
                r#"<LandPattern><Pad><PinRef pin="2"/><Xform rotation="180.000"/><Location x="0.4" y="0.0"/><StandardPrimitiveRef id="RECTCENTER_1"/></Pad></LandPattern>"#,
                "",
            )
            .replace(
            r#"<Pin number="2" type="THRU" electricalType="ELECTRICAL"><Location x="0.4" y="0.0"/><StandardPrimitiveRef id="CIRCLE_3"/></Pin>"#,
            r#"<Pin number="2" type="THRU" electricalType="ELECTRICAL"><Location x="0" y="0"/><Outline><Polygon><PolyBegin x="0.431" y="0"/><PolyStepCurve x="0.431" y="0" centerX="0.4" centerY="0" clockwise="true"/></Polygon><LineDesc lineEnd="ROUND" lineWidth="0"/></Outline></Pin>"#,
            );
        let doc = parse(&doc).unwrap();
        let (f, _) = fps(&doc);
        let j = &f["ELECTROMECH"].footprint;
        let p2 = j
            .pads
            .values()
            .find(|p| p.number.as_deref() == Some("2"))
            .unwrap();
        assert_eq!(p2.at, [10_160_000, 0], "the pad sits on its outline");
        assert_eq!(p2.kind, PadKind::Through, "its hole is found there");
        assert_eq!(
            p2.drill,
            Some(Drill::Round {
                diameter_nm: 787_400,
                offset: [0, 0]
            })
        );
        let PadShape::Custom { primitives, .. } = &p2.shape else {
            panic!("{:?}", p2.shape)
        };
        let Shape::Polygon { points, .. } = &primitives[0] else {
            panic!()
        };
        // The circle about the pad's own origin, 0.031 in its radius.
        assert!(points.iter().all(|p| {
            let r2 = i128::from(p[0]).pow(2) + i128::from(p[1]).pow(2);
            let r = (r2 as u128).isqrt() as i64;
            (r - 787_400).abs() <= 1_000
        }));
    }

    /// Pin 2 of J1 drawn by this outline alone, its land pad away: its
    /// pad's place and its custom outline's points.
    fn outlined(outline: &str) -> (Point, Vec<Point>) {
        let doc = samples::step_doc()
            .replace(
                r#"<LandPattern><Pad><PinRef pin="2"/><Xform rotation="180.000"/><Location x="0.4" y="0.0"/><StandardPrimitiveRef id="RECTCENTER_1"/></Pad></LandPattern>"#,
                "",
            )
            .replace(
                r#"<Pin number="2" type="THRU" electricalType="ELECTRICAL"><Location x="0.4" y="0.0"/><StandardPrimitiveRef id="CIRCLE_3"/></Pin>"#,
                &format!(
                    r#"<Pin number="2" type="SURFACE" electricalType="ELECTRICAL"><Location x="0" y="0"/><Outline><Polygon>{outline}</Polygon><LineDesc lineEnd="ROUND" lineWidth="0"/></Outline></Pin>"#
                ),
            );
        let (f, _) = fps(&parse(&doc).unwrap());
        let p2 = f["ELECTROMECH"]
            .footprint
            .pads
            .values()
            .find(|p| p.number.as_deref() == Some("2"))
            .unwrap();
        let PadShape::Custom { primitives, .. } = &p2.shape else {
            panic!("{:?}", p2.shape)
        };
        let Shape::Polygon { points, .. } = &primitives[0] else {
            panic!()
        };
        (p2.at, points.clone())
    }

    #[test]
    fn a_line_of_no_length_doesnt_move_a_round_pad_to_its_rim() {
        // Zuken's T4 closes each ball's one full arc with a line to the
        // point it is already at (#2118): 2,194 pads sat a radius off,
        // their anchor circles over the rim.
        let (at, points) = outlined(
            r#"<PolyBegin x="0.431" y="0"/><PolyStepCurve x="0.431" y="0" centerX="0.4" centerY="0" clockwise="true"/><PolyStepSegment x="0.431" y="0"/>"#,
        );
        assert_eq!(at, [10_160_000, 0], "the arc's centre");
        // One radius (0.031 in) each way, and no further.
        for axis in 0..2 {
            let far = |s: i64| points.iter().map(|p| s * p[axis]).max().unwrap();
            assert!((far(1) - 787_400).abs() <= 1_000, "{points:?}");
            assert!((far(-1) - 787_400).abs() <= 1_000, "{points:?}");
        }
    }

    #[test]
    fn an_outline_of_straight_edges_is_a_pad_at_its_middle() {
        let (at, points) = outlined(
            r#"<PolyBegin x="0.4" y="0"/><PolyStepSegment x="0.5" y="0"/><PolyStepSegment x="0.5" y="0.2"/><PolyStepSegment x="0.4" y="0.2"/><PolyStepSegment x="0.4" y="0"/><PolyStepSegment x="0.4" y="0"/>"#,
        );
        assert_eq!(at, [11_430_000, 2_540_000]);
        assert!(
            points
                .iter()
                .all(|p| p[0].abs() <= 1_270_000 && p[1].abs() <= 2_540_000)
        );
    }
}
