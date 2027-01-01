//! An IPC-2581 board's copper and drawings onto the import model: tracks
//! and arcs from strokes, vias from via pads and their holes (Zuken's
//! placed pad stacks too), board holes, pours from areas, and the rest
//! (teardrops, copper text, thieving, clearances, stray primitives) left
//! out and said, one note a kind.
//!
//! Every item is keyed by its contents, as 11.D's Altium copper is: an
//! untouched one keeps its key through an update.

use super::board::{Layers, arc_ops, contour_of};
use super::footprint::{Holes, contours_shape, rings, shapes_of, simple_pad};
use crate::altium::board::Left;
use crate::board::file::{Contour, CopperLayer, Hole, Op, Track, Via};
use crate::board::pour::{Islands, Pour};
use crate::error::Code;
use crate::import::model::{Board, Key, NetRef, Note};
use rayon::prelude::*;
use ryu_copper::poly;
use ryu_ipc2581::parse::Doc;
use ryu_ipc2581::parse::dict::{Fill, LineEnd, Primitive};
use ryu_ipc2581::parse::geom::{Contour as AreaContour, Drawn, Path, Point, Step};
use ryu_ipc2581::parse::step::{Function, Set};
use std::collections::{BTreeMap, BTreeSet};

/// Each net's pins (component, pin): its `LogicalNet`'s, and those of
/// every pin pad drawn in a set of the net (KiCad 10 writes no logical
/// nets, only its pads' sets).
pub fn pin_nets(doc: &Doc) -> BTreeMap<String, BTreeSet<(String, String)>> {
    let mut out: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();
    for (net, pins) in &doc.step.nets {
        out.entry(net.clone())
            .or_default()
            .extend(pins.iter().cloned());
    }
    for f in &doc.step.features {
        for s in &f.sets {
            let Some(net) = &s.net else { continue };
            for p in &s.pads {
                if let Some((c, pin)) = &p.pin
                    && !c.is_empty()
                {
                    out.entry(net.clone())
                        .or_default()
                        .insert((c.clone(), pin.clone()));
                }
            }
        }
    }
    out
}

/// Each net's reference: a placed pad on it (the least by occurrence and
/// number), else the rail of its name.
pub fn net_refs(
    doc: &Doc,
    occ: &BTreeMap<String, Vec<Key>>,
    rails: &BTreeSet<String>,
) -> BTreeMap<String, NetRef> {
    let mut out: BTreeMap<String, NetRef> = BTreeMap::new();
    for (net, pins) in &pin_nets(doc) {
        for (c, pin) in pins {
            let Some(path) = occ.get(c) else {
                continue;
            };
            let cand = NetRef::Pad(path.clone(), pin.clone());
            match out.get(net) {
                Some(held) if *held <= cand => {}
                _ => {
                    out.insert(net.clone(), cand);
                }
            }
        }
        let up = net.to_uppercase();
        if !out.contains_key(net) && rails.contains(&up) {
            out.insert(net.clone(), NetRef::Rail(up));
        }
    }
    out
}

/// A path's steps as tracks: one a segment, an arc each curve (a curve
/// whose three points fall in a line a segment), each keyed by layer, net,
/// ends (and centre) and width.
fn path_tracks(
    path: &Path,
    layer: CopperLayer,
    lname: &str,
    net: &str,
    width: i64,
    out: &mut Vec<(Key, Track)>,
) -> usize {
    let mut degenerate = 0;
    let mut here = path.start;
    for step in &path.steps {
        let to = step.to();
        match *step {
            Step::Line(_) if to == here => degenerate += 1,
            Step::Line(_) => out.push((
                Key::new(
                    "track",
                    format!(
                        "{lname}:{net}:{},{}:{},{}:{width}",
                        here[0], here[1], to[0], to[1]
                    ),
                ),
                Track::straight(String::new(), layer, width, vec![here, to]),
            )),
            Step::Arc {
                center, clockwise, ..
            } => {
                let key = Key::new(
                    "track",
                    format!(
                        "{lname}:{net}:arc:{},{}:{},{}:{},{}:{clockwise}:{width}",
                        here[0], here[1], to[0], to[1], center[0], center[1]
                    ),
                );
                if center == here || (to == here && center == to) {
                    degenerate += 1;
                } else {
                    let edges = arc_ops(here, to, center, clockwise);
                    let flat = match edges[..] {
                        [Op::Arc { mid, to: end }] => {
                            i128::from(mid[0] - here[0]) * i128::from(end[1] - here[1])
                                == i128::from(mid[1] - here[1]) * i128::from(end[0] - here[0])
                        }
                        _ => false,
                    };
                    let t = if flat {
                        Track::straight(String::new(), layer, width, vec![here, to])
                    } else {
                        Track {
                            net: String::new(),
                            layer,
                            width_nm: width,
                            points: Vec::new(),
                            path: Some(Contour { start: here, edges }),
                            locked: false,
                        }
                    };
                    out.push((key, t));
                }
            }
        }
        here = to;
    }
    degenerate
}

/// Whether a set's strokes are tracks: no geometry usage, not a
/// clearance. Its pad usage doesn't count, as its pads are apart from its
/// features: KiCad 10 draws a net's tracks in the set of its vias
/// (`padUsage="VIA"`).
fn strokes(s: &Set) -> bool {
    s.geometry_usage.is_none() && !s.negative
}

/// Every copper stroke of a net as tracks (ryu-eda 11.E Task 16). A stroke
/// on no net, or on a net no placed pad or rail is on, is left out and
/// counted; a square pen is taken as round, said.
pub fn tracks(
    doc: &Doc,
    layers: &Layers,
    refs: &BTreeMap<String, NetRef>,
    b: &mut Board,
    source: &str,
    notes: &mut Vec<Note>,
) {
    let mut left = Left::default();
    let mut square = 0usize;
    for f in &doc.step.features {
        let Some(&layer) = layers.copper.get(&f.layer) else {
            continue;
        };
        for s in f.sets.iter().filter(|s| strokes(s)) {
            for d in &s.features {
                let Drawn::Stroke { path, pen } = d else {
                    continue;
                };
                let Some(net) = &s.net else {
                    left.add("no_net");
                    continue;
                };
                let Some(nr) = refs.get(net) else {
                    left.add("no_pad");
                    continue;
                };
                if pen.end == LineEnd::Square {
                    square += 1;
                }
                let mut made = Vec::new();
                for _ in 0..path_tracks(path, layer, &f.layer, net, pen.width, &mut made) {
                    left.add("degenerate");
                }
                for (k, t) in made {
                    if b.tracks.insert(k, (nr.clone(), t)).is_some() {
                        left.add("duplicate");
                    }
                }
            }
        }
    }
    left.notes(source, "tracks", notes);
    if square > 0 {
        notes.push(
            Note::warning(
                Code::ImportDropped,
                source,
                "tracks",
                &format!("{square} strokes drawn with a square pen: their tracks are round"),
            )
            .with("reason", "square_pen")
            .with("count", square),
        );
    }
}

/// A primitive's width across: a pad's size where it is one, else its
/// outline's box.
pub(crate) fn primitive_width(doc: &Doc, id: &str, user: bool) -> Option<i64> {
    if user {
        return None;
    }
    match &doc.dict.standard.get(id)?.primitive {
        Primitive::Symbol(s) => match simple_pad(s) {
            Some((_, size)) => Some(size[0].min(size[1])),
            None => {
                let r = ryu_board::shape::symbol_shape(s).ok()?.bounds()?;
                Some((r.max.x - r.min.x).min(r.max.y - r.min.y))
            }
        },
        Primitive::Outline(_) => None,
    }
}

/// A via's pad: its copper layer's rank (top first) and width.
type ViaPad = (usize, Option<i64>);

/// A closed path of arcs about one centre: the circle's centre and
/// diameter.
fn circle_of(p: &Path) -> Option<(Point, i64)> {
    let mut centre = None;
    for s in &p.steps {
        let Step::Arc { center, .. } = *s else {
            return None;
        };
        if centre.is_some_and(|c| c != center) {
            return None;
        }
        centre = Some(center);
    }
    let c = centre?;
    let (dx, dy) = (i128::from(p.start[0] - c[0]), i128::from(p.start[1] - c[1]));
    Some((c, 2 * ((dx * dx + dy * dy) as u128).isqrt() as i64))
}

/// The copper layers' order, top first.
fn rank(layers: &Layers, l: &str) -> Option<usize> {
    layers.order.iter().position(|x| x == l)
}

/// A path's corners, an arc by its ends (as a chord).
fn corners(p: &Path) -> Vec<Point> {
    std::iter::once(p.start)
        .chain(p.steps.iter().map(Step::to))
        .collect()
}

/// Whether `p` is within `r` of the segment `a`–`b`.
fn near_segment(p: Point, a: Point, b: Point, r: i64) -> bool {
    let (px, py) = ((p[0] - a[0]) as f64, (p[1] - a[1]) as f64);
    let (dx, dy) = ((b[0] - a[0]) as f64, (b[1] - a[1]) as f64);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        ((px * dx + py * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (ex, ey) = (px - t * dx, py - t * dy);
    let r = r as f64;
    ex * ex + ey * ey <= r * r
}

/// Whether `p` is within `r` of a path's line (its arcs as chords).
fn near_path(p: Point, pts: &[Point], r: i64) -> bool {
    match pts {
        [one] => near_segment(p, *one, *one, r),
        _ => pts.windows(2).any(|w| near_segment(p, w[0], w[1], r)),
    }
}

/// Whether `p` is inside a closed path (its arcs as chords), by the
/// crossings of a ray to +x, exact in integers.
pub(crate) fn inside(p: Point, pts: &[Point]) -> bool {
    let mut odd = false;
    let n = pts.len();
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        if (a[1] > p[1]) != (b[1] > p[1]) {
            // x of the edge at p's y, against p's x, without dividing.
            let lhs = i128::from(p[0] - a[0]) * i128::from(b[1] - a[1]);
            let rhs = i128::from(b[0] - a[0]) * i128::from(p[1] - a[1]);
            if (b[1] > a[1] && lhs < rhs) || (b[1] < a[1] && lhs > rhs) {
                odd = !odd;
            }
        }
    }
    odd
}

/// The nets whose copper touches each place's pad (#1520): a net's pad
/// within reach of it, a stroke passing within its radius and the pen's,
/// an area holding its centre (outside the area's holes) or passing
/// within its radius. Only copper layers; clearances don't count.
fn touching_nets(
    doc: &Doc,
    layers: &Layers,
    places: &[(Point, i64)],
) -> BTreeMap<Point, BTreeSet<String>> {
    let mut out: BTreeMap<Point, BTreeSet<String>> = BTreeMap::new();
    if places.is_empty() {
        return out;
    }
    let reach = places.iter().map(|p| p.1).max().unwrap_or(0);
    // Which places a box (grown by the largest radius) may touch.
    let within = |pts: &[Point], grow: i64| -> Vec<usize> {
        let (mut lo, mut hi) = ([i64::MAX; 2], [i64::MIN; 2]);
        for q in pts {
            for k in 0..2 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
        }
        let g = grow + reach;
        places
            .iter()
            .enumerate()
            .filter(|(_, (at, _))| {
                (0..2).all(|k| at[k] >= lo[k].saturating_sub(g) && at[k] <= hi[k].saturating_add(g))
            })
            .map(|(i, _)| i)
            .collect()
    };
    for f in &doc.step.features {
        if !layers.copper.contains_key(&f.layer) {
            continue;
        }
        for s in f.sets.iter().filter(|s| !s.negative) {
            let Some(net) = &s.net else { continue };
            let mut touch = |i: usize| {
                out.entry(places[i].0).or_default().insert(net.clone());
            };
            for pad in &s.pads {
                let w = pad
                    .primitive
                    .as_ref()
                    .and_then(|(id, user)| primitive_width(doc, id, *user))
                    .unwrap_or(0);
                for i in within(&[pad.at], w / 2) {
                    let (at, r) = places[i];
                    if near_segment(at, pad.at, pad.at, r + w / 2) {
                        touch(i);
                    }
                }
            }
            for d in &s.features {
                match d {
                    Drawn::Stroke { path, pen } => {
                        let pts = corners(path);
                        for i in within(&pts, pen.width / 2) {
                            let (at, r) = places[i];
                            if near_path(at, &pts, r + pen.width / 2) {
                                touch(i);
                            }
                        }
                    }
                    Drawn::Area { contour, fill, .. } if *fill != Fill::Void => {
                        let pts = corners(&contour.outer);
                        for i in within(&pts, 0) {
                            let (at, r) = places[i];
                            let held = inside(at, &pts)
                                && !contour.holes.iter().any(|h| inside(at, &corners(h)));
                            let mut ring = pts.clone();
                            ring.push(pts[0]);
                            if held || near_path(at, &ring, r) {
                                touch(i);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

/// Vias from via pads and their holes, and the board's holes (Task 17):
/// each `VIA` set's pads at one place (and Zuken's placed pad stacks with
/// a hole at no pin) one via, its copper from its top pad, its drill the
/// hole there of its own net (#2381), its span its pads' first and last
/// layers. A via the file
/// leaves on no net takes the net whose copper touches its pad when
/// exactly one net's does, counted in one `import_via_net_inferred` note
/// (#1520); otherwise it is left out. A non-plated hole at no pin and no
/// via is a board hole; a plated one a via of no net, left out.
/// `pin_holes` are the holes placed pins took.
pub fn vias(
    doc: &Doc,
    layers: &Layers,
    refs: &BTreeMap<String, NetRef>,
    pin_holes: &BTreeSet<usize>,
    b: &mut Board,
    source: &str,
    notes: &mut Vec<Note>,
) {
    let holes = Holes::of(doc);
    let mut used: BTreeSet<usize> = pin_holes.clone();
    let mut left = Left::default();
    // (net, place) → each pad's layer rank and width.
    let mut found: BTreeMap<(String, Point), Vec<ViaPad>> = BTreeMap::new();
    // Each drill's own span, by its hole's net and place (two nets' blind
    // vias stack at one place, #2381): its drill layer's, or a placed
    // stack's.
    let mut spans: BTreeMap<(&str, Point), (usize, usize)> = BTreeMap::new();
    let span_of = |from: &Option<String>, to: &Option<String>| {
        let r = |l: &Option<String>| l.as_deref().and_then(|l| rank(layers, l));
        let (a, b) = (r(from)?, r(to)?);
        Some((a.min(b), a.max(b)))
    };
    for l in &doc.layers {
        let Function::Drill { from, to } = &l.function else {
            continue;
        };
        let Some(span) = span_of(from, to) else {
            continue;
        };
        for f in doc.step.features.iter().filter(|f| f.layer == l.name) {
            for s in &f.sets {
                for h in &s.holes {
                    spans.insert((s.net.as_deref().unwrap_or(""), h.at), span);
                }
            }
        }
    }
    for st in &doc.step.stacks {
        if let (Some(h), Some((from, to))) = (&st.hole, &st.span)
            && let Some(span) = span_of(from, to)
        {
            spans.insert((st.net.as_deref().unwrap_or(""), h.at), span);
        }
    }
    for f in &doc.step.features {
        let Some(r) = rank(layers, &f.layer) else {
            continue;
        };
        for s in &f.sets {
            if s.pad_usage.as_deref() != Some("VIA") {
                continue;
            }
            for p in &s.pads {
                let w = p
                    .primitive
                    .as_ref()
                    .and_then(|(id, user)| primitive_width(doc, id, *user));
                found
                    .entry((s.net.clone().unwrap_or_default(), p.at))
                    .or_default()
                    .push((r, w));
            }
            // A via drawn as its circle (ryueda's own writer).
            for d in &s.features {
                if let Drawn::Area { contour, .. } = d
                    && let Some((at, w)) = circle_of(&contour.outer)
                {
                    found
                        .entry((s.net.clone().unwrap_or_default(), at))
                        .or_default()
                        .push((r, Some(w)));
                }
            }
        }
    }
    for st in &doc.step.stacks {
        let Some(h) = &st.hole else {
            continue;
        };
        if holes
            .index_at(h.at, "")
            .is_some_and(|i| pin_holes.contains(&i))
        {
            continue;
        }
        let pads: Vec<ViaPad> = st
            .pads
            .iter()
            .filter_map(|(l, p)| {
                let r = rank(layers, l)?;
                let w = p
                    .primitive
                    .as_ref()
                    .and_then(|(id, user)| primitive_width(doc, id, *user));
                Some((r, w))
            })
            .collect();
        if !pads.is_empty() {
            found
                .entry((st.net.clone().unwrap_or_default(), h.at))
                .or_default()
                .extend(pads);
        }
    }
    let last = layers.order.len().saturating_sub(1);
    let copper_at = |r: usize| layers.copper[&layers.order[r]];
    // #1520: the places of vias of no net, with their pads' radii.
    let netless: Vec<(Point, i64)> = found
        .iter()
        .filter(|((net, _), _)| net.is_empty())
        .filter_map(|((_, at), pads)| {
            let drill = holes.list[holes.index_on(*at, "")?].1;
            let d = pads.iter().find_map(|p| p.1).unwrap_or(drill).max(drill);
            Some((*at, d / 2))
        })
        .collect();
    let touching = touching_nets(doc, layers, &netless);
    let mut inferred = 0usize;
    for ((net, at), mut pads) in found {
        pads.sort();
        let Some(i) = holes.index_on(at, &net) else {
            left.add("via_without_drill");
            continue;
        };
        used.insert(i);
        let net = if net.is_empty() {
            let one = touching
                .get(&at)
                .filter(|nets| nets.len() == 1)
                .and_then(|nets| nets.first())
                .filter(|n| refs.contains_key(*n));
            match one {
                Some(n) => {
                    inferred += 1;
                    n.clone()
                }
                None => {
                    left.add("no_net");
                    continue;
                }
            }
        } else {
            net
        };
        let Some(nr) = refs.get(&net) else {
            left.add("no_pad");
            continue;
        };
        let drill = holes.list[i].1;
        let diameter = pads.iter().find_map(|p| p.1).unwrap_or(drill).max(drill);
        let (mut from, mut to) = (pads[0].0, pads[pads.len() - 1].0);
        if let Some(&(a, z)) = spans.get(&(holes.net(i), holes.list[i].0)) {
            (from, to) = (from.min(a), to.max(z));
        }
        if from == to {
            // A drill with copper on one layer and no span of its own
            // (Zuken's): through the board.
            (from, to) = (0, last);
        }
        let through = from == 0 && to == last;
        let v = Via {
            backdrill: None,
            layers: Default::default(),
            unused: Default::default(),
            net: String::new(),
            at,
            drill_nm: drill,
            diameter_nm: diameter,
            from: (!through).then(|| copper_at(from)),
            to: (!through).then(|| copper_at(to)),
            locked: false,
        };
        let key = Key::new(
            "via",
            format!("{net}:{},{}:{drill}:{diameter}:{from}-{to}", at[0], at[1]),
        );
        if b.vias.insert(key, (nr.clone(), v)).is_some() {
            left.add("duplicate");
        }
    }
    left.notes(source, "vias", notes);
    if inferred > 0 {
        notes.push(
            Note::warning(
                Code::ImportViaNetInferred,
                source,
                "vias",
                &format!(
                    "{inferred} vias on no net: each took the one net whose copper touches its pad"
                ),
            )
            .with("count", inferred),
        );
    }
    let mut stray = Left::default();
    for (i, (at, d, plated, _)) in holes.list.iter().enumerate() {
        if used.contains(&i) {
            continue;
        }
        if *plated {
            stray.add("no_net");
            continue;
        }
        b.holes.insert(
            Key::new("hole", format!("{},{}:{d}", at[0], at[1])),
            (
                None,
                Hole {
                    at: *at,
                    drill_nm: *d,
                    plated: false,
                    pad_nm: None,
                    net: None,
                    unused: Default::default(),
                    tented: false,
                    mcad: None,
                },
            ),
        );
    }
    stray.notes(source, "plated holes at no pin or via", notes);
    let slots: usize = doc
        .step
        .features
        .iter()
        .flat_map(|f| &f.sets)
        .map(|s| s.slots)
        .sum();
    if slots > 0 {
        notes.push(
            Note::warning(
                Code::ImportFeatureDropped,
                source,
                "slots",
                &format!("{slots} slots: ryueda's boards hold round holes"),
            )
            .with("layer", "drill")
            .with("reason", "slot")
            .with("count", slots),
        );
    }
}

/// The places of placed pins' drills, as indexes into the board's holes.
pub fn pin_holes(doc: &Doc, placed: &[(Point, String)]) -> BTreeSet<usize> {
    let holes = Holes::of(doc);
    placed
        .iter()
        .filter_map(|(at, comp)| holes.index_at(*at, comp))
        .collect()
}

/// The largest side of a copper area left out rather than poured: 3 mm.
const SMALL_AREA_NM: i64 = 3_000_000;

/// A drawing's key: its layer and its shape.
fn drawing_key(layer: &str, shape: &crate::footprint::Shape) -> Key {
    Key::new(
        "drawing",
        format!(
            "{layer}:{}",
            serde_json::to_string(shape).unwrap_or_default()
        ),
    )
}

/// The areas poured, and what was left out of them.
#[derive(Default)]
struct Pours {
    left: Left,
    /// Each poured area, by its layer and net.
    own: BTreeMap<(String, String), Vec<AreaContour>>,
}

impl Pours {
    /// Pours an area of a net on a layer, its outline `c`.
    fn pour(
        &mut self,
        b: &mut Board,
        (lname, layer): (&str, CopperLayer),
        (net, nr): (&str, &NetRef),
        contour: &AreaContour,
        c: Contour,
    ) {
        let made = outlines(lname, net, contour, c);
        if made.is_empty() {
            self.left.add("contour");
            return;
        }
        self.own
            .entry((lname.to_owned(), net.to_owned()))
            .or_default()
            .push(contour.clone());
        for (key, c) in made {
            let pour = Pour {
                contour: Some(c),
                whole: false,
                priority: 1,
                islands: Islands::Keep,
                ..Pour::whole("", layer)
            };
            if b.pours.insert(key, (nr.clone(), pour)).is_some() {
                self.left.add("duplicate");
            }
        }
    }
}

/// An area's outline alone, its holes filled (as a pour's are).
fn outline_alone(contour: &AreaContour) -> poly::Polygons {
    let whole = AreaContour {
        outer: contour.outer.clone(),
        holes: Vec::new(),
    };
    let shape = contours_shape(std::slice::from_ref(&whole));
    poly::merge_layer(
        &poly::flatten_shape(&shape, &poly::FlattenOptions::default()),
        &[],
    )
}

/// Whether an area lies wholly within these pours' outlines.
fn lies_in(contour: &AreaContour, pours: &[AreaContour]) -> bool {
    let span = |c: &AreaContour| {
        let pts = corners(&c.outer);
        [0, 1].map(|k| {
            let v = || pts.iter().map(move |p| p[k]);
            (v().min().unwrap_or(0), v().max().unwrap_or(0))
        })
    };
    // Its corners inside one pour's, before the outlines are cut.
    let (me, mine) = (span(contour), corners(&contour.outer));
    pours.iter().any(|p| {
        let at = span(p);
        let ring = corners(&p.outer);
        (0..2).all(|k| at[k].0 <= me[k].0 && me[k].1 <= at[k].1)
            && mine.iter().any(|q| inside(*q, &ring))
            && poly::difference(&outline_alone(contour), &outline_alone(p)).is_empty()
    })
}

/// An area's outline `c` as pours' contours by key. An outline touching
/// itself (KiCad's zone fills run in to each hole and back along a slit)
/// is its region's outer rings, a pour each: a pour's holes are filled
/// again, as a contour's cutouts are.
fn outlines(lname: &str, net: &str, contour: &AreaContour, c: Contour) -> Vec<(Key, Contour)> {
    let key = Key::new(
        "pour",
        format!(
            "{lname}:{net}:{},{}:{}",
            c.start[0],
            c.start[1],
            c.edges.len()
        ),
    );
    if crate::altium::board::contour_ok(&c) {
        return vec![(key, c)];
    }
    let whole = AreaContour {
        outer: contour.outer.clone(),
        holes: Vec::new(),
    };
    let mut holes = 0;
    rings(&contours_shape(std::slice::from_ref(&whole)), &mut holes)
        .into_iter()
        .enumerate()
        .filter(|(_, r)| r.len() >= 3)
        .map(|(i, r)| {
            let edges = r[1..]
                .iter()
                .chain(std::iter::once(&r[0]))
                .map(|&to| Op::Line { to })
                .collect();
            let k = Key::new("pour", format!("{}#{i}", key.key));
            (k, Contour { start: r[0], edges })
        })
        .filter(|(_, c)| crate::altium::board::contour_ok(c))
        .collect()
}

/// A small copper area as filled polygons, or why it stays out: with a
/// hole (`area_hole`), which a drawing would fill, or hatched or of no
/// extent (`small_area`).
fn small_area(d: &Drawn) -> Result<Vec<crate::footprint::Shape>, &'static str> {
    match d {
        Drawn::Area { contour, .. } if !contour.holes.is_empty() => Err("area_hole"),
        Drawn::Area {
            fill: Fill::Solid, ..
        } => Some(shapes_of(d))
            .filter(|m| !m.is_empty())
            .ok_or("small_area"),
        _ => Err("small_area"),
    }
}

/// Copper areas as pours, the features ryueda doesn't hold left out and
/// said, and silkscreen and document layers' drawings (Task 18).
pub fn shapes(
    doc: &Doc,
    layers: &Layers,
    refs: &BTreeMap<String, NetRef>,
    b: &mut Board,
    source: &str,
    notes: &mut Vec<Note>,
) {
    let mut dropped: BTreeMap<String, usize> = BTreeMap::new();
    let mut pours = Pours::default();
    // The small areas of sets with no pads (#2118), held till every pour
    // is known.
    let mut small = Vec::new();
    let function: BTreeMap<&str, (&Function, &str)> = doc
        .layers
        .iter()
        .map(|l| (l.name.as_str(), (&l.function, l.side.as_str())))
        .collect();
    for f in &doc.step.features {
        if let Some(&layer) = layers.copper.get(&f.layer) {
            for s in &f.sets {
                if let Some(u) = &s.geometry_usage {
                    *dropped.entry(u.to_ascii_lowercase()).or_default() += s.features.len().max(1);
                    continue;
                }
                if s.negative {
                    *dropped.entry("clearance".into()).or_default() += s.features.len();
                    continue;
                }
                if s.pad_usage.as_deref().is_none_or(|u| u == "NONE") {
                    let free = s.pads.iter().filter(|p| p.pin.is_none()).count();
                    if free > 0 {
                        *dropped.entry("primitive".into()).or_default() += free;
                    }
                }
                // Its features whatever its pad usage: KiCad 10 draws a
                // net's zone fills in the set of its vias.
                for d in &s.features {
                    let contour = match d {
                        Drawn::Area { contour, fill, .. } if *fill != Fill::Void => contour,
                        Drawn::Shape { .. } | Drawn::Primitive { .. } => {
                            *dropped.entry("primitive".into()).or_default() += 1;
                            continue;
                        }
                        _ => continue,
                    };
                    let Some(net) = &s.net else {
                        pours.left.add("free_copper");
                        continue;
                    };
                    let Some(nr) = refs.get(net) else {
                        pours.left.add("no_pad");
                        continue;
                    };
                    let Some(c) = contour_of(&contour.outer) else {
                        pours.left.add("degenerate");
                        continue;
                    };
                    // A small area in a set with no pads is a pad's or a
                    // taper's copper drawn beside its tracks (Zuken,
                    // Allegro and Cadence write thousands so): a copper
                    // drawing of its outline, not a pour (#2118: Zuken
                    // joins its tracks and their necks by them alone). A
                    // set with pads (a net's vias, KiCad's way) holds a
                    // zone's fill, however small, and it is poured
                    // (#1534).
                    let pts: Vec<Point> = std::iter::once(contour.outer.start)
                        .chain(contour.outer.steps.iter().map(Step::to))
                        .collect();
                    let side = |k: usize| {
                        pts.iter().map(|p| p[k]).max().unwrap_or(0)
                            - pts.iter().map(|p| p[k]).min().unwrap_or(0)
                    };
                    if s.pads.is_empty() && side(0) <= SMALL_AREA_NM && side(1) <= SMALL_AREA_NM {
                        small.push((&f.layer, layer, net, nr, contour, d));
                        continue;
                    }
                    pours.pour(b, (&f.layer, layer), (net, nr), contour, c);
                }
            }
            continue;
        }
        // Drawings: silkscreen, assembly and document layers' own (a
        // component's are its footprint's).
        let Some((func, side)) = function.get(f.layer.as_str()) else {
            continue;
        };
        let kind = match func {
            Function::Silkscreen => "silk",
            Function::Document | Function::Assembly => "fab",
            _ => continue,
        };
        let bottom = side.eq_ignore_ascii_case("BOTTOM");
        let layer = format!("{kind}.{}", if bottom { "bottom" } else { "top" });
        for s in f.sets.iter().filter(|s| s.component.is_none()) {
            for d in &s.features {
                for shape in shapes_of(d) {
                    b.drawings.insert(
                        drawing_key(&f.layer, &shape),
                        crate::footprint::Graphic {
                            layer: layer.clone(),
                            shape,
                        },
                    );
                }
            }
        }
    }
    // Each copper layer's small areas kept as drawings (#2118). One in
    // the outline of a pour of its own net is marked: the planner leaves
    // it out where it adds nothing to the copper there.
    let mut drawn: BTreeMap<String, usize> = BTreeMap::new();
    let small: Vec<_> = small
        .into_par_iter()
        .map(|(lname, layer, net, nr, contour, d)| {
            let own = pours.own.get(&(lname.clone(), net.clone()));
            let inside = own.is_some_and(|own| lies_in(contour, own));
            (lname, layer, inside.then_some(nr), small_area(d))
        })
        .collect();
    for (lname, layer, inside, made) in small {
        let made = match made {
            Ok(made) => made,
            Err(why) => {
                *dropped.entry(why.into()).or_default() += 1;
                continue;
            }
        };
        *drawn.entry(lname.clone()).or_default() += 1;
        for shape in made {
            let key = drawing_key(lname, &shape);
            if let Some(nr) = inside {
                b.in_pours.insert(key.clone(), nr.clone());
            }
            b.drawings.insert(
                key,
                crate::footprint::Graphic {
                    layer: format!("copper.{}", layer.short()),
                    shape,
                },
            );
        }
    }
    pours.left.notes(source, "copper shapes", notes);
    // One note a layer: its pours' nets.
    let mut by_layer: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (layer, net) in pours.own.keys() {
        by_layer.entry(layer).or_default().push(net);
    }
    for (layer, nets) in by_layer {
        let l = layers.copper[layer];
        let what = match nets.as_slice() {
            [one] => format!("copper of {one} drawn as shapes on {layer}: pours of its net"),
            many => format!(
                "copper of {} nets ({}{}) drawn as shapes on {layer}: pours of their nets",
                many.len(),
                many.iter().take(5).copied().collect::<Vec<_>>().join(", "),
                if many.len() > 5 { ", …" } else { "" }
            ),
        };
        notes.push(
            Note::warning(Code::ImportShapeAsPour, source, layer, &what)
                .with("net", nets[0])
                .with("layer", l.short())
                .with("count", nets.len()),
        );
    }
    for (layer, n) in drawn {
        notes.push(
            Note::warning(
                Code::ImportIgnored,
                source,
                &layer,
                &format!(
                    "{n} small copper areas on {layer} are copper drawings: a drawing holds no net of its own, only the net of the copper it touches"
                ),
            )
            .with("fields", ["area.net"])
            .with("layer", layers.copper[&layer].short())
            .with("count", n),
        );
    }
    for (reason, n) in dropped {
        notes.push(
            Note::warning(
                Code::ImportFeatureDropped,
                source,
                &format!("{reason} features"),
                &format!("{n} copper features of kind {reason}: left out"),
            )
            .with("layer", "copper")
            .with("reason", reason)
            .with("count", n),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_ipc2581::parse::{parse, samples};

    /// The sets sample on its own layers, with its nets' pads placed.
    fn board(text: &str) -> (Doc, Layers, BTreeMap<String, NetRef>) {
        let text = text.replace(
            "<CadData>",
            r#"<CadData><Layer name="TOP" layerFunction="CONDUCTOR" side="TOP" polarity="POSITIVE"/><Layer name="IS1" layerFunction="SIGNAL" side="INTERNAL" polarity="POSITIVE"/><Layer name="BOTTOM" layerFunction="CONDUCTOR" side="BOTTOM" polarity="POSITIVE"/><Layer name="DRILL_1-6" layerFunction="DRILL" side="ALL" polarity="POSITIVE"/><Layer name="SS_TOP" layerFunction="SILKSCREEN" side="TOP" polarity="POSITIVE"/>"#,
        );
        let doc = parse(&text).unwrap();
        let layers = super::super::board::layers(&doc, "b.xml", &mut Vec::new()).unwrap();
        let occ: BTreeMap<String, Vec<Key>> = [("U13", "c13"), ("U14", "c14")]
            .into_iter()
            .map(|(r, k)| (r.to_owned(), vec![Key::new("component", k)]))
            .collect();
        let refs = net_refs(&doc, &occ, &BTreeSet::new());
        (doc, layers, refs)
    }

    fn empty() -> Board {
        Board {
            name: "b".into(),
            outline: Contour {
                start: [0, 0],
                edges: Vec::new(),
            },
            cutouts: Vec::new(),
            stackup: None,
            preset: crate::board::preset::base_for(2),
            rules: Default::default(),
            class_rules: BTreeMap::new(),
            scoped: BTreeMap::new(),
            severity: BTreeMap::new(),
            checks_off: Vec::new(),
            part_classes: BTreeMap::new(),
            match_groups: BTreeMap::new(),
            rooms: BTreeMap::new(),
            placements: BTreeMap::new(),
            tracks: BTreeMap::new(),
            vias: BTreeMap::new(),
            holes: BTreeMap::new(),
            pours: BTreeMap::new(),
            keepouts: BTreeMap::new(),
            drawings: BTreeMap::new(),
            in_pours: BTreeMap::new(),
            approximate: BTreeMap::new(),
            in_file: Default::default(),
            via_in_pad_from: None,
        }
    }

    #[test]
    fn strokes_are_tracks_and_arcs_on_their_nets() {
        let text = samples::SETS_DOC.replace(
            r#"<PolyStepSegment x="1.650" y="0.475"/><LineDescRef id="ROUND_8"/>"#,
            r#"<PolyStepSegment x="1.650" y="0.475"/><PolyStepSegment x="1.650" y="0.475"/><PolyStepCurve x="1.658" y="0.483" centerX="1.658" centerY="0.475" clockwise="true"/><LineDescRef id="ROUND_8"/>"#,
        ).replace(
            "</LayerFeature>\n        <LayerFeature layerRef=\"DRILL_1-6\">",
            "</LayerFeature><LayerFeature layerRef=\"IS1\"><Set net=\"ZEROCROSS\"><Features><Line startX=\"0\" startY=\"0\" endX=\"0.1\" endY=\"0\"><LineDesc lineWidth=\"0.005\" lineEnd=\"SQUARE\"/></Line></Features></Set></LayerFeature>\n        <LayerFeature layerRef=\"DRILL_1-6\">",
        );
        let (doc, layers, refs) = board(&text);
        let mut b = empty();
        let mut notes = Vec::new();
        tracks(&doc, &layers, &refs, &mut b, "b.xml", &mut notes);
        let on: Vec<_> = b
            .tracks
            .values()
            .map(|(_, t)| (t.layer, t.width_nm, t.path.is_some()))
            .collect();
        assert_eq!(
            on,
            [
                (CopperLayer::Inner(1), 127_000, false),
                (CopperLayer::Top, 203_200, false),
                (CopperLayer::Top, 203_200, true),
            ]
        );
        assert!(
            b.tracks
                .values()
                .all(|(nr, _)| matches!(nr, NetRef::Pad(..)))
        );
        let reasons: Vec<_> = notes
            .iter()
            .map(|n| n.0.error.details["reason"].clone())
            .collect();
        assert_eq!(reasons, ["degenerate", "no_net", "square_pen"], "{notes:?}");
    }

    #[test]
    fn strokes_and_areas_in_a_via_set_are_tracks_and_pours_too() {
        // KiCad 10 writes a net's strokes and zone fills beside its vias
        // in a set of padUsage VIA, wrapped in a UserSpecial (PDNLab's
        // pad_shapes and thermal_relief).
        let text = samples::SETS_DOC.replace(
            "</LayerFeature>\n        <LayerFeature layerRef=\"DRILL_1-6\">",
            "</LayerFeature><LayerFeature layerRef=\"BOTTOM\"><Set net=\"ZEROCROSS\" padUsage=\"VIA\"><Features><UserSpecial><Line startX=\"0\" startY=\"0\" endX=\"0.1\" endY=\"0\"><LineDesc lineWidth=\"0.008\" lineEnd=\"ROUND\"/></Line><Line startX=\"0.1\" startY=\"0\" endX=\"0.1\" endY=\"0.1\"><LineDesc lineWidth=\"0.008\" lineEnd=\"ROUND\"/></Line><Contour><Polygon><PolyBegin x=\"1\" y=\"1\"/><PolyStepSegment x=\"1.2\" y=\"1\"/><PolyStepSegment x=\"1.2\" y=\"1.2\"/><PolyStepSegment x=\"1\" y=\"1.2\"/><PolyStepSegment x=\"1\" y=\"1\"/></Polygon></Contour></UserSpecial></Features></Set></LayerFeature>\n        <LayerFeature layerRef=\"DRILL_1-6\">",
        );
        let (doc, layers, refs) = board(&text);
        let mut b = empty();
        tracks(&doc, &layers, &refs, &mut b, "b.xml", &mut Vec::new());
        let bottom = b
            .tracks
            .values()
            .filter(|(_, t)| t.layer == CopperLayer::Bottom)
            .count();
        assert_eq!(bottom, 2, "{:?}", b.tracks);
        let mut notes = Vec::new();
        shapes(&doc, &layers, &refs, &mut b, "b.xml", &mut notes);
        let pours: Vec<_> = b
            .pours
            .values()
            .filter(|(_, p)| p.layer == CopperLayer::Bottom)
            .collect();
        assert_eq!(pours.len(), 1, "{notes:?}");
    }

    #[test]
    fn a_fractured_area_is_a_pour_of_its_outer_ring() {
        // KiCad writes a zone fill with a hole as one outline that runs
        // in to the hole and back along a slit (thermal_relief): it
        // touches itself, so its outer ring is the pour.
        let keyhole = "<PolyBegin x=\"0\" y=\"0\"/><PolyStepSegment x=\"0.5\" y=\"0\"/><PolyStepSegment x=\"0.5\" y=\"0.4\"/><PolyStepSegment x=\"0.4\" y=\"0.4\"/><PolyStepSegment x=\"0.4\" y=\"0.6\"/><PolyStepSegment x=\"0.6\" y=\"0.6\"/><PolyStepSegment x=\"0.6\" y=\"0.4\"/><PolyStepSegment x=\"0.5\" y=\"0.4\"/><PolyStepSegment x=\"0.5\" y=\"0\"/><PolyStepSegment x=\"1\" y=\"0\"/><PolyStepSegment x=\"1\" y=\"1\"/><PolyStepSegment x=\"0\" y=\"1\"/><PolyStepSegment x=\"0\" y=\"0\"/>";
        let text = samples::SETS_DOC.replace(
            "</LayerFeature>\n        <LayerFeature layerRef=\"DRILL_1-6\">",
            &format!("</LayerFeature><LayerFeature layerRef=\"BOTTOM\"><Set net=\"ZEROCROSS\"><Features><Contour><Polygon>{keyhole}</Polygon></Contour></Features></Set></LayerFeature>\n        <LayerFeature layerRef=\"DRILL_1-6\">"),
        );
        let (doc, layers, refs) = board(&text);
        let mut b = empty();
        let mut notes = Vec::new();
        shapes(&doc, &layers, &refs, &mut b, "b.xml", &mut notes);
        let pours: Vec<_> = b
            .pours
            .values()
            .filter(|(_, p)| p.layer == CopperLayer::Bottom)
            .collect();
        assert_eq!(pours.len(), 1, "{notes:?}");
        let c = pours[0].1.contour.as_ref().unwrap();
        let mut at: Vec<[i64; 2]> = std::iter::once(c.start)
            .chain(c.edges.iter().map(|e| match e {
                Op::Line { to } | Op::Arc { to, .. } => *to,
            }))
            .collect();
        at.sort();
        at.dedup();
        assert_eq!(
            at,
            [
                [0, 0],
                [0, 25_400_000],
                [25_400_000, 0],
                [25_400_000, 25_400_000]
            ]
        );
    }

    #[test]
    fn a_parts_unplated_hole_at_no_pin_is_a_board_hole() {
        // A connector's unplated mounting hole: a Hole in a set naming the
        // part, at none of its pins.
        let text = samples::SETS_DOC.replace(
            r#"<Set net="ZEROCROSS" geometry="VIA"><ColorRef id="COLOR_DRILL_1-6"/>"#,
            r#"<Set componentRef="J1"><Hole name="M2" diameter="0.1" platingStatus="NONPLATED" x="2.5" y="2.5"/></Set><Set net="ZEROCROSS" geometry="VIA"><ColorRef id="COLOR_DRILL_1-6"/>"#,
        );
        let (doc, layers, refs) = board(&text);
        let mut b = empty();
        vias(
            &doc,
            &layers,
            &refs,
            &BTreeSet::new(),
            &mut b,
            "b.xml",
            &mut Vec::new(),
        );
        assert!(
            b.holes
                .values()
                .any(|(_, h)| h.at == [63_500_000, 63_500_000] && h.drill_nm == 2_540_000),
            "{:?}",
            b.holes
        );
    }

    #[test]
    fn a_blind_vias_span_is_its_drill_layers() {
        // A drill layer spanning TOP to IS1 holding the via's hole: the
        // via runs from top to in1, not through the board.
        let text = samples::SETS_DOC
            .replace(
                "<Content roleRef=\"Owner\">",
                "<Content roleRef=\"Owner\"><DictionaryStandard units=\"INCH\"><EntryStandard id=\"CIRCLE_1\"><Circle diameter=\"0.035\"/></EntryStandard></DictionaryStandard>",
            )
            .replace(
                "<LayerFeature layerRef=\"DRILL_1-6\">",
                r#"<LayerFeature layerRef="IS1"><Set net="ZEROCROSS" padUsage="VIA"><Pad padstackDefRef="VIA"><Location x="1.650" y="0.475"/><StandardPrimitiveRef id="CIRCLE_1"/></Pad></Set></LayerFeature><LayerFeature layerRef="DRILL_1-2"><Set net="ZEROCROSS" geometry="VIA"><Hole name="B1" diameter="0.010" platingStatus="VIA" x="1.650" y="0.475"/></Set></LayerFeature><LayerFeature layerRef="DRILL_1-6">"#,
            );
        let text = text.replace(
            "<CadData>",
            r#"<CadData><Layer name="DRILL_1-2" layerFunction="DRILL" side="ALL" polarity="POSITIVE"><Span fromLayer="TOP" toLayer="IS1"/></Layer>"#,
        );
        let (doc, layers, refs) = board(&text);
        let mut b = empty();
        vias(
            &doc,
            &layers,
            &refs,
            &BTreeSet::new(),
            &mut b,
            "b.xml",
            &mut Vec::new(),
        );
        let spans: Vec<_> = b
            .vias
            .values()
            .map(|(_, v)| (v.at, v.drill_nm, v.from, v.to))
            .collect();
        assert!(
            spans.contains(&(
                [41_910_000, 12_065_000],
                254_000,
                Some(CopperLayer::Top),
                Some(CopperLayer::Inner(1))
            )),
            "{spans:?}"
        );
    }

    /// #2381: a four-layer board with a blind via of net A on L3 to L4
    /// and one of net B on L1 to L2 stacked at (1, 1), each with its own
    /// drill size, drawn as placed pad stacks (Zuken's way) or as sets
    /// with drill layers (Allegro's), either via first.
    fn stacked_board(sets: bool, a_first: bool) -> String {
        let via = |net: &str, from: &str, to: &str, d: &str| {
            let pad = |l: &str| {
                format!(
                    r#"<LayerFeature layerRef="{l}"><Set net="{net}" padUsage="VIA"><Pad padstackDefRef="V"><Location x="1" y="1"/><StandardPrimitiveRef id="C"/></Pad></Set></LayerFeature>"#
                )
            };
            if sets {
                format!(
                    r#"{}{}<LayerFeature layerRef="D_{from}_{to}"><Set net="{net}"><Hole name="H" diameter="{d}" platingStatus="VIA" x="1" y="1"/></Set></LayerFeature>"#,
                    pad(from),
                    pad(to)
                )
            } else {
                let pad = |l: &str| {
                    format!(
                        r#"<LayerPad layerRef="{l}"><Location x="1" y="1"/><StandardPrimitiveRef id="C"/></LayerPad>"#
                    )
                };
                format!(
                    r#"<PadStack net="{net}"><LayerHole x="1" y="1" name="H" diameter="{d}" platingStatus="PLATED"><Span fromLayer="{from}" toLayer="{to}"/></LayerHole>{}{}</PadStack>"#,
                    pad(from),
                    pad(to)
                )
            }
        };
        let mut vias = [via("A", "L3", "L4", "0.2"), via("B", "L1", "L2", "0.1")];
        if !a_first {
            vias.reverse();
        }
        let copper: String = (1..=4)
            .map(|k| format!(r#"<Layer name="L{k}" layerFunction="CONDUCTOR" side="INTERNAL" polarity="POSITIVE"/>"#))
            .collect();
        let drills: String = [("L1", "L2"), ("L3", "L4")]
            .map(|(a, b)| format!(r#"<Layer name="D_{a}_{b}" layerFunction="DRILL" side="ALL" polarity="POSITIVE"><Span fromLayer="{a}" toLayer="{b}"/></Layer>"#))
            .concat();
        format!(
            r#"<IPC-2581 revision="C" xmlns="http://webstds.ipc.org/2581"><Content roleRef="Owner"><DictionaryStandard units="MILLIMETER"><EntryStandard id="C"><Circle diameter="0.35"/></EntryStandard></DictionaryStandard></Content><Ecad name="e"><CadHeader units="MILLIMETER"/><CadData>{copper}{drills}<Step name="s"><LogicalNet name="A"><PinRef pin="1" componentRef="U1"/></LogicalNet><LogicalNet name="B"><PinRef pin="2" componentRef="U1"/></LogicalNet>{}</Step></CadData></Ecad></IPC-2581>"#,
            vias.concat()
        )
    }

    #[test]
    fn stacked_vias_of_two_nets_keep_their_own_spans_and_drills() {
        for (sets, a_first) in [(false, true), (false, false), (true, true), (true, false)] {
            let doc = parse(&stacked_board(sets, a_first)).unwrap();
            let layers = super::super::board::layers(&doc, "b.xml", &mut Vec::new()).unwrap();
            let occ = BTreeMap::from([("U1".to_owned(), vec![Key::new("component", "u1")])]);
            let refs = net_refs(&doc, &occ, &BTreeSet::new());
            let (mut b, mut notes) = (empty(), Vec::new());
            vias(
                &doc,
                &layers,
                &refs,
                &BTreeSet::new(),
                &mut b,
                "b.xml",
                &mut notes,
            );
            let mut got: Vec<_> = b
                .vias
                .values()
                .map(|(net, v)| {
                    let NetRef::Pad(_, pin) = net else {
                        panic!("{net:?}")
                    };
                    (pin.as_str(), v.from, v.to, v.drill_nm)
                })
                .collect();
            got.sort_by_key(|v| v.0);
            let inner = |k| Some(CopperLayer::Inner(k));
            assert_eq!(
                got,
                [
                    ("1", inner(2), Some(CopperLayer::Bottom), 200_000),
                    ("2", Some(CopperLayer::Top), inner(1), 100_000),
                ],
                "sets {sets}, A first {a_first}"
            );
            // Neither drill is said to be left out.
            assert!(notes.is_empty(), "{notes:?}");
        }
    }

    #[test]
    fn via_pads_and_their_holes_are_vias_and_free_holes_board_holes() {
        let text = samples::SETS_DOC
            .replace(
                r#"<Set net="ZEROCROSS" geometry="VIA"><ColorRef id="COLOR_DRILL_1-6"/>"#,
                r#"<Set><Hole name="M1" diameter="0.125" platingStatus="NONPLATED" x="2.0" y="2.0"/></Set><Set net="ZEROCROSS" geometry="VIA"><ColorRef id="COLOR_DRILL_1-6"/>"#,
            )
            .replace(
                "<Content roleRef=\"Owner\">",
                "<Content roleRef=\"Owner\"><DictionaryStandard units=\"INCH\"><EntryStandard id=\"CIRCLE_1\"><Circle diameter=\"0.035\"/></EntryStandard></DictionaryStandard>",
            )
            .replace(
                "<LayerFeature layerRef=\"DRILL_1-6\">",
                r#"<LayerFeature layerRef="BOTTOM"><Set net="ZEROCROSS" plate="true" padUsage="VIA"><Pad padstackDefRef="VIA"><Location x="1.650" y="0.475"/><StandardPrimitiveRef id="CIRCLE_1"/></Pad></Set></LayerFeature><LayerFeature layerRef="DRILL_1-6">"#,
            );
        let (doc, layers, refs) = board(&text);
        let mut b = empty();
        let mut notes = Vec::new();
        vias(
            &doc,
            &layers,
            &refs,
            &BTreeSet::new(),
            &mut b,
            "b.xml",
            &mut notes,
        );
        let v: Vec<_> = b.vias.values().map(|(_, v)| v.clone()).collect();
        assert_eq!(
            v,
            [Via {
                backdrill: None,
                layers: Default::default(),
                unused: Default::default(),
                net: String::new(),
                at: [41_910_000, 12_065_000],
                drill_nm: 609_600,
                diameter_nm: 889_000,
                from: None,
                to: None,
                locked: false,
            }]
        );
        assert_eq!(
            b.holes
                .values()
                .map(|(_, h)| h.drill_nm)
                .collect::<Vec<_>>(),
            [3_175_000]
        );
        assert!(notes.iter().any(|n| n.0.error.details["reason"] == "slot"));
    }

    #[test]
    fn areas_are_pours_and_the_rest_is_said() {
        let text = samples::SETS_DOC.replace(
            "</LayerFeature>\n        <LayerFeature layerRef=\"DRILL_1-6\">",
            r#"<Set net="ZEROCROSS"><Features><Contour><Polygon><PolyBegin x="0" y="0"/><PolyStepSegment x="1" y="0"/><PolyStepSegment x="1" y="1"/><PolyStepSegment x="0" y="0"/></Polygon><Cutout><PolyBegin x="0.5" y="0.2"/><PolyStepSegment x="0.6" y="0.2"/><PolyStepSegment x="0.6" y="0.3"/><PolyStepSegment x="0.5" y="0.2"/></Cutout></Contour></Features></Set><Set><Features><Contour><Polygon><PolyBegin x="2" y="0"/><PolyStepSegment x="3" y="0"/><PolyStepSegment x="3" y="1"/><PolyStepSegment x="2" y="0"/></Polygon></Contour></Features></Set></LayerFeature><LayerFeature layerRef="SS_TOP"><Set><Features><Line startX="0" startY="0" endX="1" endY="0"><LineDescRef id="ROUND_8"/></Line></Features></Set><Set componentRef="U13"><Features><Line startX="0" startY="1" endX="1" endY="1"><LineDescRef id="ROUND_8"/></Line></Features></Set></LayerFeature>
        <LayerFeature layerRef="DRILL_1-6">"#,
        );
        let (doc, layers, refs) = board(&text);
        let mut b = empty();
        let mut notes = Vec::new();
        shapes(&doc, &layers, &refs, &mut b, "b.xml", &mut notes);
        assert_eq!(b.pours.len(), 1);
        let (_, p) = b.pours.values().next().unwrap();
        assert_eq!(
            (p.layer, p.islands, p.priority, p.cutouts.len()),
            (CopperLayer::Top, Islands::Keep, 1, 0)
        );
        assert_eq!(b.drawings.len(), 1);
        assert_eq!(b.drawings.values().next().unwrap().layer, "silk.top");
        let said: BTreeSet<(String, String)> = notes
            .iter()
            .map(|n| {
                (
                    serde_json::to_value(n.0.error.code)
                        .unwrap()
                        .as_str()
                        .unwrap()
                        .to_owned(),
                    n.0.error.details["reason"]
                        .as_str()
                        .unwrap_or("")
                        .to_owned(),
                )
            })
            .collect();
        for want in [
            ("import_shape_as_pour", ""),
            ("import_dropped", "free_copper"),
            ("import_feature_dropped", "teardrop"),
            ("import_feature_dropped", "clearance"),
        ] {
            assert!(
                said.contains(&(want.0.to_owned(), want.1.to_owned())),
                "{want:?} in {said:?}"
            );
        }
    }

    /// The sets sample with these sets drawn on TOP, its shapes read.
    fn shapes_with(sets: &str) -> (Board, Vec<Note>) {
        let text = samples::SETS_DOC.replace(
            "</LayerFeature>\n        <LayerFeature layerRef=\"DRILL_1-6\">",
            &format!("{sets}</LayerFeature>\n        <LayerFeature layerRef=\"DRILL_1-6\">"),
        );
        let (doc, layers, refs) = board(&text);
        let mut b = empty();
        let mut notes = Vec::new();
        shapes(&doc, &layers, &refs, &mut b, "b.xml", &mut notes);
        (b, notes)
    }

    /// An area of ZEROCROSS in a set of no pads, from `(x, y)` to
    /// `(x + w, y + w)` inches.
    fn area(x: f64, y: f64, w: f64, more: &str) -> String {
        let (r, t) = (x + w, y + w);
        format!(
            r#"<Set net="ZEROCROSS"><Features><Contour><Polygon><PolyBegin x="{x}" y="{y}"/><PolyStepSegment x="{r}" y="{y}"/><PolyStepSegment x="{r}" y="{t}"/><PolyStepSegment x="{x}" y="{t}"/><PolyStepSegment x="{x}" y="{y}"/></Polygon>{more}</Contour></Features></Set>"#
        )
    }

    #[test]
    fn a_small_area_in_a_set_with_no_pads_is_a_copper_drawing() {
        // A 2 mm square of ZEROCROSS at (2, 2) inch in a set of no pads,
        // as Zuken draws the taper between a track and its neck (#2118):
        // copper drawn where it lies, neither poured nor left out.
        let (b, notes) = shapes_with(&area(2.0, 2.0, 0.08, ""));
        assert!(b.pours.is_empty());
        let drawn: Vec<_> = b.drawings.values().collect();
        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0].layer, "copper.top");
        let crate::footprint::Shape::Polygon {
            points,
            width_nm: 0,
            fill: true,
        } = &drawn[0].shape
        else {
            panic!("{:?}", drawn[0].shape)
        };
        let mut at = points.clone();
        at.sort();
        assert_eq!(
            at,
            [
                [50_800_000, 50_800_000],
                [50_800_000, 52_832_000],
                [52_832_000, 50_800_000],
                [52_832_000, 52_832_000]
            ]
        );
        let n = notes
            .iter()
            .find(|n| n.0.error.details["fields"][0] == "area.net")
            .expect("said");
        assert_eq!(n.0.error.code, Code::ImportIgnored);
        assert_eq!(
            (&n.0.error.details["count"], &n.0.error.details["layer"]),
            (&serde_json::json!(1), &serde_json::json!("top"))
        );
        assert!(
            notes
                .iter()
                .all(|n| n.0.error.details["reason"] != "small_area")
        );
    }

    #[test]
    fn a_small_area_with_a_hole_is_left_out_and_counted() {
        // A drawing would fill the hole.
        let hole = r#"<Cutout><PolyBegin x="2.02" y="2.02"/><PolyStepSegment x="2.04" y="2.02"/><PolyStepSegment x="2.04" y="2.04"/><PolyStepSegment x="2.02" y="2.02"/></Cutout>"#;
        let (b, notes) = shapes_with(&area(2.0, 2.0, 0.08, hole));
        assert!(b.pours.is_empty() && b.drawings.is_empty());
        let n = notes
            .iter()
            .find(|n| n.0.error.details["reason"] == "area_hole")
            .expect("said");
        assert_eq!(n.0.error.details["count"], 1);
    }

    #[test]
    fn a_small_area_in_a_pour_of_its_own_net_is_marked() {
        // For the planner, which knows the fill. Written before the pour
        // or after; one across the pour's edge, or apart, isn't.
        let zone = area(4.0, 4.0, 1.0, "");
        for (x, marked) in [(4.4, 1), (4.96, 0), (5.1, 0)] {
            let small = area(x, 4.4, 0.08, "");
            for sets in [format!("{zone}{small}"), format!("{small}{zone}")] {
                let (b, _) = shapes_with(&sets);
                assert_eq!((b.pours.len(), b.drawings.len()), (1, 1), "{x}");
                assert_eq!(b.in_pours.len(), marked, "{x}");
            }
        }
    }

    #[test]
    fn a_small_area_in_a_set_with_pads_is_poured() {
        // The same square in the set of a ZEROCROSS via, as KiCad writes a
        // zone's small fill beside its net's vias (#1534): a pour.
        let text = samples::SETS_DOC.replace(
            "</LayerFeature>\n        <LayerFeature layerRef=\"DRILL_1-6\">",
            r#"<Set net="ZEROCROSS" padUsage="VIA"><Pad padstackDefRef="VIA"><Location x="1.650" y="0.475"/><StandardPrimitiveRef id="CIRCLE_1"/></Pad><Features><Contour><Polygon><PolyBegin x="2" y="2"/><PolyStepSegment x="2.08" y="2"/><PolyStepSegment x="2.08" y="2.08"/><PolyStepSegment x="2" y="2"/></Polygon></Contour></Features></Set></LayerFeature>
        <LayerFeature layerRef="DRILL_1-6">"#,
        );
        let (doc, layers, refs) = board(&text);
        let mut b = empty();
        let mut notes = Vec::new();
        shapes(&doc, &layers, &refs, &mut b, "b.xml", &mut notes);
        assert_eq!(b.pours.len(), 1);
        assert!(
            notes
                .iter()
                .all(|n| n.0.error.details["reason"] != "small_area")
        );
    }
}
