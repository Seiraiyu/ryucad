//! Planes drawn as negative artwork (ryueda 16.K, #2477): an Allegro
//! plane layer's features are what is cleared, and the rest of the board
//! is copper. What joins it is a flash of its own kind at a pin or via
//! (a thermal, or a dot for a full contact), what doesn't has a plain
//! clearance. The copper left between the cleared areas and drawn lines
//! is a pour for each piece, on the one net whose flashes lie in it.

use super::board::Layers;
use super::copper::inside;
use super::footprint::{board_edges, contours_shape};
use crate::altium::board::contour_ok;
use crate::board::file::{Contour, Op};
use crate::board::pour::{Connect, Pour};
use crate::error::Code;
use crate::import::model::{Board, Key, NetRef, Note};
use ryu_board::geom::{Pen, Region, Stroke};
use ryu_board::model::Polarity;
use ryu_board::shape::{Part, Piece, Shape};
use ryu_board::symbol::StandardSymbol;
use ryu_copper::poly::{self, FlattenOptions, Polygon};
use ryu_ipc2581::parse::Doc;
use ryu_ipc2581::parse::dict::{Fill, LineEnd, Primitive};
use ryu_ipc2581::parse::geom::{Drawn, Point};
use ryu_ipc2581::parse::step::{Function, LayerFeature};
use std::collections::{BTreeMap, BTreeSet};

/// The plane layers a file calls negative that came in with no copper: a
/// file may say so of a plane it draws as areas (testcase5, parallella),
/// whose pours are its copper.
pub fn empty(doc: &Doc, layers: &Layers, b: &Board) -> Vec<String> {
    doc.layers
        .iter()
        .filter(|l| !l.positive && l.function == Function::Copper { plane: true })
        .filter(|l| {
            layers
                .copper
                .get(&l.name)
                .is_some_and(|at| b.pours.values().all(|(_, p)| p.layer != *at))
        })
        .map(|l| l.name.clone())
        .collect()
}

/// How a pad's flash joins the plane: `None` for a plain clearance, else
/// whether it is a relief (a thermal, or drawn of several pieces) rather
/// than a full contact.
fn joins(doc: &Doc, (id, user): &(String, bool)) -> Option<bool> {
    if *user {
        return Some(doc.dict.user.get(id).is_some_and(|u| u.items.len() > 1));
    }
    match &doc.dict.standard.get(id)?.primitive {
        Primitive::Symbol(StandardSymbol::Thermal(_)) => Some(true),
        _ => None,
    }
}

/// A negative layer's features: what it clears, and the flashes joining
/// it with their nets.
#[derive(Default)]
struct Artwork {
    cleared: Shape,
    joined: Vec<(Point, String)>,
    /// A relief among them.
    relief: bool,
    /// Something this can't read: copper added back, or a shape that is
    /// neither a line nor an area.
    unread: bool,
}

fn artwork(doc: &Doc, features: &[&LayerFeature]) -> Artwork {
    let mut a = Artwork::default();
    for s in features.iter().flat_map(|f| &f.sets) {
        for p in &s.pads {
            let Some(relief) = p.primitive.as_ref().and_then(|id| joins(doc, id)) else {
                continue;
            };
            if let Some(net) = &s.net {
                a.joined.push((p.at, net.clone()));
                a.relief |= relief;
            }
        }
        a.unread |= s.negative && !s.features.is_empty();
        for d in &s.features {
            let piece = match d {
                Drawn::Area { contour, fill, .. } if *fill != Fill::Void => {
                    let mut shape = contours_shape(std::slice::from_ref(contour));
                    for p in &mut shape.parts {
                        p.polarity = Polarity::Negative;
                    }
                    a.cleared.parts.append(&mut shape.parts);
                    continue;
                }
                Drawn::Stroke { path, pen } => Piece::Stroke(Stroke {
                    path: board_edges(path),
                    pen: match pen.end {
                        LineEnd::Square => Pen::Square(pen.width),
                        _ => Pen::Round(pen.width),
                    },
                }),
                _ => {
                    a.unread = true;
                    continue;
                }
            };
            a.cleared.parts.push(Part {
                polarity: Polarity::Negative,
                piece,
            });
        }
    }
    a
}

/// The board less what `cleared` takes away: a polygon for each piece.
/// `None` where the outline or a cutout doesn't read.
fn pieces(b: &Board, cleared: Shape) -> Option<Vec<Polygon>> {
    let mut whole = Region::solid(crate::board::outline::contour(&b.outline).ok()?);
    for c in &b.cutouts {
        whole.holes.push(crate::board::outline::contour(c).ok()?);
    }
    let mut shape = Shape::regions(Polarity::Positive, [whole]);
    shape.parts.extend(cleared.parts);
    let flat = poly::flatten_shape(&shape, &FlattenOptions::default());
    Some(poly::merge_layer(&flat, &[]).polygons)
}

fn holds(p: &Polygon, at: Point) -> bool {
    let ring = |r: &[ryu_board::geom::Point]| {
        let pts: Vec<Point> = r.iter().map(|q| [q.x, q.y]).collect();
        inside(at, &pts)
    };
    ring(&p.outer) && !p.holes.iter().any(|h| ring(h))
}

fn contour(ring: &[ryu_board::geom::Point]) -> Option<Contour> {
    let (first, rest) = ring.split_first()?;
    let at = |p: &ryu_board::geom::Point| [p.x, p.y];
    let edges = rest.iter().chain([first]).map(|p| Op::Line { to: at(p) });
    let c = Contour {
        start: at(first),
        edges: edges.collect(),
    };
    contour_ok(&c).then_some(c)
}

/// The narrowest gap the artwork leaves about a via that doesn't join:
/// its clearance's width less the via's, halved.
fn narrowest(doc: &Doc, features: &[&LayerFeature], vias: &BTreeMap<Point, i64>) -> Option<i64> {
    let pads = features.iter().flat_map(|f| &f.sets).flat_map(|s| &s.pads);
    pads.filter_map(|p| {
        let id = p.primitive.as_ref().filter(|id| joins(doc, id).is_none())?;
        let clear = super::copper::primitive_width(doc, &id.0, id.1)?;
        Some((clear - vias.get(&p.at)?) / 2)
    })
    .filter(|gap| *gap > 0)
    .min()
}

/// Every negative plane's copper as pours ([`empty`]'s layers): a piece
/// all of whose flashes are of one net is a pour of it. A piece no net
/// joins, or two do, comes in with no copper and is named with a point of
/// it, and so is a layer this can't read.
pub fn pours(
    doc: &Doc,
    layers: &Layers,
    refs: &BTreeMap<String, NetRef>,
    b: &mut Board,
    source: &str,
    notes: &mut Vec<Note>,
) {
    let vias: BTreeMap<Point, i64> = b
        .vias
        .values()
        .map(|(_, v)| (v.at, v.diameter_nm))
        .collect();
    for name in empty(doc, layers, b) {
        let layer = layers.copper[&name];
        let features: Vec<&LayerFeature> = doc
            .step
            .features
            .iter()
            .filter(|f| f.layer == name)
            .collect();
        let art = artwork(doc, &features);
        let mut left = |why: &str, said: String, nets: &BTreeSet<&str>, at: Option<Point>| {
            let mut n = Note::warning(
                Code::ImportDropped,
                source,
                &format!("plane {name}"),
                &format!("negative plane {name}: {said}"),
            )
            .with("reason", why)
            .with("layer", layer.short());
            if !nets.is_empty() {
                n = n.with("nets", nets);
            }
            if let Some(at) = at {
                n = n.with("at", at);
            }
            notes.push(n);
        };
        let nets: BTreeSet<&str> = art.joined.iter().map(|(_, n)| n.as_str()).collect();
        if b.tracks.values().any(|(_, t)| t.layer == layer) || art.unread {
            left(
                "plane_artwork",
                "it draws copper of its own beside what it clears, which isn't read: no copper"
                    .into(),
                &nets,
                None,
            );
            continue;
        }
        if nets.is_empty() {
            let said = "no pin or via of any net joins it: no copper";
            left("plane_nets", said.into(), &nets, None);
            continue;
        }
        let whole = art.cleared.parts.is_empty();
        let Some(pieces) = pieces(b, art.cleared) else {
            let said = "the board's outline or a cutout doesn't read: no copper";
            left("plane_outline", said.into(), &nets, None);
            continue;
        };
        let gap = narrowest(doc, &features, &vias).map(|g| g.max(b.preset.clearance_nm));
        let connect = if art.relief {
            Connect::Thermal
        } else {
            Connect::Solid
        };
        for p in &pieces {
            let nets: BTreeSet<&str> = art
                .joined
                .iter()
                .filter(|(at, _)| holds(p, *at))
                .map(|(_, n)| n.as_str())
                .collect();
            let first = p.outer[0];
            let at = Some([first.x, first.y]);
            let net = match nets.iter().collect::<Vec<_>>()[..] {
                [one] => *one,
                [] => {
                    left(
                        "plane_nets",
                        "a piece no pin or via joins: no copper".into(),
                        &nets,
                        at,
                    );
                    continue;
                }
                _ => {
                    let said = format!("a piece {} nets join: no copper", nets.len());
                    left("plane_nets", said, &nets, at);
                    continue;
                }
            };
            let Some(nr) = refs.get(net) else {
                let said =
                    format!("a piece of {net}, a net no placed pad or rail is on: no copper");
                left("plane_nets", said, &nets, at);
                continue;
            };
            let (outer, cutouts) = (contour(&p.outer), p.holes.iter().map(|h| contour(h)));
            let (Some(outer), Some(cutouts)) = (outer, cutouts.collect::<Option<Vec<_>>>()) else {
                left(
                    "contour",
                    format!("a piece of {net} whose outline touches itself: no copper"),
                    &nets,
                    at,
                );
                continue;
            };
            let pour = Pour {
                contour: (!whole).then_some(outer),
                cutouts: if whole { Vec::new() } else { cutouts },
                whole,
                clearance_nm: gap,
                connect,
                ..Pour::whole("", layer)
            };
            let key = format!("plane:{name}:{},{}", first.x, first.y);
            b.pours.insert(Key::new("pour", key), (nr.clone(), pour));
        }
    }
}
