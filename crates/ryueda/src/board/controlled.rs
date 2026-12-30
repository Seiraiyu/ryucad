//! Controlled tracks judged (design 1036, ryueda 8.C): every segment of
//! a net with an impedance target against it (`drc_impedance`; a pair's
//! half only where it runs coupled with the other, never its fan-outs),
//! and its reference copper under it (`drc_reference_void`), with the
//! warnings that say why a track can't be judged (`impedance_no_data`,
//! `impedance_unreachable`, `impedance_out_of_range`). A board without
//! targets judges nothing and costs nothing (the buck's rule-change bar).

use ryu_board::geom::{Edge, Pen, Point, Rect, Stroke};
use ryu_board::impedance as z;
use ryu_board::shape::{Part, Piece, Shape};
use ryu_copper::connect::Copper;
use ryu_copper::layout::Layout;
use ryu_copper::measure::Verdict;
use ryu_copper::poly::{self, Polygons, flatten_shape, merge_layer};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

use super::drc::{Finding, finding};
use super::grid::{self, Grid};
use super::layout::Key;
use super::pairs::edges;
use super::rules::{Rules, Solved};
use super::shapes::{BoardShapes, TrackInfo};
use crate::error::Code;
use crate::fault::Severity;

/// The layers a track on `l` is referenced to (`stackup::references`, its
/// rules' [`Rules::refs`]), with how far off each is.
fn references(rules: &Rules, g: &z::Geometry, l: usize) -> Vec<(usize, f64)> {
    let [above, below] = rules.refs[l];
    match *g {
        z::Geometry::Microstrip { h, .. } | z::Geometry::CoatedMicrostrip { h, .. } => {
            above.or(below).map(|r| (r, h)).into_iter().collect()
        }
        z::Geometry::Stripline { h1, h2, .. } => above
            .map(|r| (r, h1))
            .into_iter()
            .chain(below.map(|r| (r, h2)))
            .collect(),
    }
}

fn stroke(path: Vec<Edge>, w: i64) -> Shape {
    Shape {
        parts: vec![Part {
            polarity: ryu_board::model::Polarity::Positive,
            piece: Piece::Stroke(Stroke {
                path,
                pen: Pen::Round(w),
            }),
        }],
        ..Shape::default()
    }
}

/// A track's stroke grown by `h` each side, as the pieces whose union it
/// is: each edge's own outline (a straight edge's capsule, one region; an
/// arc's stroke), so their union is never taken. The union is covered
/// exactly when every piece is (ryueda 8.D: the union of a track's round
/// caps cost about 6 ms a track on the RP2040).
fn grown(t: &TrackInfo, h: f64) -> Vec<Polygons> {
    let w = t.width_nm + 2 * (h as i64);
    let opts = ryu_copper::fill::opts();
    edges(t)
        .into_iter()
        .map(|e| {
            let shape = match &e {
                Edge::Segment(g) => match ryu_board::shape::line_outline(g.a, g.b, Pen::Round(w)) {
                    Some(r) => Shape::regions(ryu_board::model::Polarity::Positive, [r]),
                    None => stroke(vec![e], w),
                },
                Edge::Arc(_) => stroke(vec![e], w),
            };
            merge_layer(&flatten_shape(&shape, &opts), &[])
        })
        .collect()
}

fn meets(a: &Rect, b: &Rect) -> bool {
    a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y
}

/// The copper on layer `l` whose box meets `region`'s, as polygons: any
/// net's pads, tracks, vias and fills, with `extra` shapes added.
fn copper_near(layout: &Layout<Key>, l: usize, region: &Polygons, extra: &[Shape]) -> Polygons {
    let Some(b) = region.bounds() else {
        return Polygons::default();
    };
    let parts: Vec<_> = layout
        .items
        .values()
        .filter(|i| i.layer == l && i.shape.bounds().is_some_and(|x| meets(&x, &b)))
        .map(|i| &*i.shape)
        .chain(extra)
        .flat_map(|shape| flatten_shape(shape, &ryu_copper::fill::opts()))
        .collect();
    merge_layer(&parts, &[])
}

/// The holes reference layer `r`'s copper leaves round net `net`'s own
/// vias, as discs: each via's copper grown by the clearance a pour of
/// another net keeps from it, or its drill by the hole clearance,
/// whichever reaches further, as far as the fill cuts them (`pour::reach`
/// and its outline's bound). A track's own via voids nothing under it: else every
/// layer change of a controlled track would be `drc_reference_void`
/// (ryueda 8.D, round 1's finding 3).
fn own_via_holes(
    s: &BoardShapes,
    rules: &Rules,
    net: &str,
    r: usize,
    n: usize,
    region: &Polygons,
) -> Vec<Shape> {
    let Some(b) = region.bounds() else {
        return Vec::new();
    };
    let inner = r != 0 && r + 1 != n;
    let pours: Vec<&super::pour::PourInfo> = s
        .pours
        .iter()
        .filter(|p| p.layer == r && p.net != net)
        .collect();
    let mut copper = rules.clearance(Some(net)).value;
    let mut hole = rules.hole_clearance(Some(net)).map_or(0, |x| x.value);
    for p in &pours {
        copper = copper
            .max(p.rules.clearance.value)
            .max(rules.pair_clearance(&[p.net.as_str()], &[net]).value);
        hole = hole.max(
            rules
                .hole_clearance(Some(p.net.as_str()))
                .map_or(0, |x| x.value),
        );
    }
    hole = hole.max(
        rules
            .preset
            .hole_clearance(super::preset::HoleKind::Via, inner),
    );
    s.vias
        .iter()
        .filter(|v| v.net == net && v.from <= r && r <= v.to)
        .filter_map(|v| {
            // As far as the fill cuts: its reach past the rule (its bound
            // and seam snap), and its grown outline's own bound
            // (round rp2040-2).
            let reach = super::pour::reach((v.diameter_nm / 2 + copper).max(v.drill_nm / 2 + hole))
                + ryu_copper::fill::BOUND;
            let x = Rect::new(
                Point::new(v.at.x - reach, v.at.y - reach),
                Point::new(v.at.x + reach, v.at.y + reach),
            );
            meets(&x, &b).then(|| super::shapes::disc(v.at, 2 * reach))
        })
        .collect()
}

/// The vias of other nets whose holes in layer `r`'s copper reach a
/// controlled track's region (ryueda 17.D's round, finding 6): what made
/// its void, by reference, so a certificate can refuse the write that
/// added one. A via of a net poured on `r` cuts no hole there and isn't
/// named. Its reach is as far as a fill cuts, as [`own_via_holes`] has it.
fn voiding_vias(
    s: &BoardShapes,
    rules: &Rules,
    net: &str,
    r: usize,
    board: &str,
    regions: &[Polygons],
) -> Vec<String> {
    let bounds: Vec<Rect> = regions.iter().filter_map(Polygons::bounds).collect();
    if bounds.is_empty() {
        return Vec::new();
    }
    let n = s.n();
    let inner = r != 0 && r + 1 != n;
    let poured: Vec<&super::pour::PourInfo> = s.pours.iter().filter(|p| p.layer == r).collect();
    let mut out: Vec<String> = s
        .vias
        .iter()
        .filter(|v| v.net != net && v.from <= r && r <= v.to)
        .filter(|v| !poured.iter().any(|p| p.net == v.net))
        .filter(|v| {
            let mut copper = rules.clearance(Some(v.net.as_str())).value;
            let mut hole = rules
                .hole_clearance(Some(v.net.as_str()))
                .map_or(0, |x| x.value);
            for p in &poured {
                copper = copper.max(p.rules.clearance.value);
                hole = hole.max(
                    rules
                        .hole_clearance(Some(p.net.as_str()))
                        .map_or(0, |x| x.value),
                );
            }
            hole = hole.max(
                rules
                    .preset
                    .hole_clearance(super::preset::HoleKind::Via, inner),
            );
            let reach = super::pour::reach((v.diameter_nm / 2 + copper).max(v.drill_nm / 2 + hole))
                + ryu_copper::fill::BOUND;
            let x = Rect::new(
                Point::new(v.at.x - reach, v.at.y - reach),
                Point::new(v.at.x + reach, v.at.y + reach),
            );
            bounds.iter().any(|b| meets(&x, b))
        })
        .map(|v| format!("{board}:via/{}", v.id))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Where `net`'s vias would void another net's controlled reference
/// (ryueda 23.D, #1710): per reference layer, the box of each controlled
/// track's region grown by the via's reach less its radius, so a via
/// centre outside it reaches no region, as [`voiding_vias`]' box test
/// judges, with the track's ID. None on layers `net` is poured on (its
/// own plane), and none for `net`'s own tracks.
pub(crate) fn void_guards(
    s: &BoardShapes,
    rules: &Rules,
    net: &str,
    diameter: i64,
    drill: i64,
) -> Vec<(usize, Rect, String)> {
    if rules.target_of.is_empty() || rules.lines.is_empty() {
        return Vec::new();
    }
    let n = s.n();
    let mut out = Vec::new();
    for cnet in rules.target_of.keys() {
        if cnet == net {
            continue;
        }
        for t in s.tracks.iter().filter(|t| &t.net == cnet) {
            let Some(l) = t.layer.index(n).filter(|l| *l < rules.lines.len()) else {
                continue;
            };
            let Ok(g) = &rules.lines[l] else {
                continue;
            };
            for (r, h) in references(rules, g, l) {
                let poured: Vec<&super::pour::PourInfo> =
                    s.pours.iter().filter(|p| p.layer == r).collect();
                if poured.iter().any(|p| p.net == net) {
                    continue;
                }
                let inner = r != 0 && r + 1 != n;
                let mut copper = rules.clearance(Some(net)).value;
                let mut hole = rules.hole_clearance(Some(net)).map_or(0, |x| x.value);
                for p in &poured {
                    copper = copper.max(p.rules.clearance.value);
                    hole = hole.max(
                        rules
                            .hole_clearance(Some(p.net.as_str()))
                            .map_or(0, |x| x.value),
                    );
                }
                hole = hole.max(
                    rules
                        .preset
                        .hole_clearance(super::preset::HoleKind::Via, inner),
                );
                let reach = super::pour::reach((diameter / 2 + copper).max(drill / 2 + hole))
                    + ryu_copper::fill::BOUND;
                let grow = (reach - diameter / 2).max(1);
                for region in grown(t, h) {
                    let Some(b) = region.bounds() else {
                        continue;
                    };
                    out.push((
                        r,
                        Rect::new(
                            Point::new(b.min.x - grow, b.min.y - grow),
                            Point::new(b.max.x + grow, b.max.y + grow),
                        ),
                        t.id.to_string(),
                    ));
                }
            }
        }
    }
    out
}

/// A segment judged: its model, its impedance in milliohms, and whether
/// its geometry is in the model's range.
pub type Judged = (z::Model, i64, bool);

/// Each segment of a controlled track: its index, and its model and
/// impedance in milliohms with whether its geometry is in the model's
/// range, or `None` where it isn't judged (a pair half's fan-out).
pub fn segments(
    rules: &Rules,
    g: &z::Geometry,
    net: &str,
    t: &TrackInfo,
    partner: &[&TrackInfo],
    n: usize,
) -> Vec<(usize, Option<Judged>)> {
    let w = t.width_nm as f64;
    let l = t.layer.index(n).unwrap_or(0);
    edges(t)
        .iter()
        .enumerate()
        .map(|(k, e)| {
            if !rules.pair_of.contains_key(net) {
                let (m, z0) = g.single(w);
                return (k, Some((m, z::mohm(z0), g.in_range(w, None))));
            }
            let this = TrackInfo::new(
                t.id.clone(),
                t.net.clone(),
                t.layer,
                t.width_nm,
                std::sync::Arc::new(stroke(vec![*e], t.width_nm)),
                t.locked,
            );
            let gap = rules.pair_on(net, l).gap.value;
            let run = super::pairs::coupled(&[&this], partner, gap, n)
                .into_iter()
                .next();
            (
                k,
                run.map(|r| {
                    let s = r.gap_nm as f64;
                    let (m, zd) = g.diff(w, s);
                    (m, z::mohm(zd), g.in_range(w, Some(s)))
                }),
            )
        })
        .collect()
}

/// The segments of `t` that neck into a pad of its own net within the
/// neck rule (#1997, ryueda 16.F): the edge leaving the pad, and any
/// inside it, when the track is at least the rule's least width and the
/// edge runs at most its longest length past the pad's outline. The neck
/// rule judges them, not impedance, as Altium's and Allegro's neck-down
/// allowances do.
fn necks(s: &BoardShapes, rules: &Rules, net: &str, t: &TrackInfo) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    let layer = t.layer.short();
    let mut subject = rules.subject_net(Some(net));
    subject.kind = Some(crate::query::Kind::Track);
    subject.layer = Some(&layer);
    let Some((rule, _)) = rules.neck_of(&subject) else {
        return out;
    };
    if t.width_nm < rule.width_min_nm {
        return out;
    }
    let path = super::pairs::edges(t);
    let on = |p: &&super::shapes::PadInfo| match t.layer {
        super::file::CopperLayer::Top => p.top,
        super::file::CopperLayer::Bottom => p.bottom,
        _ => false,
    };
    for pd in s
        .pads
        .iter()
        .filter(|p| p.net.as_deref() == Some(net))
        .filter(on)
    {
        let Some(e) = super::pad_frame::entry(pd, t) else {
            continue;
        };
        let Some(edge) = path.get(e.edge) else {
            continue;
        };
        let far = if e.from_end { edge.start() } else { edge.end() };
        let (dx, dy) = ((far.x - e.crossing.x) as f64, (far.y - e.crossing.y) as f64);
        if (ryu_math::sqrt(dx * dx + dy * dy).round() as i64) <= rule.length_max_nm {
            if e.from_end {
                out.extend(e.edge..path.len());
            } else {
                out.extend(0..=e.edge);
            }
        }
    }
    out
}

/// Each reference layer's copper flattened once per check, with each
/// piece's box: a track's region then takes only the pieces it meets, cut
/// to its box (ryueda 8.D: the whole-board in1 plane was flattened and
/// merged again for every controlled track, 96 ms of a 119 ms write on
/// the RP2040).
struct Flat<'a> {
    layout: &'a Layout<Key>,
    layers: std::sync::Mutex<BTreeMap<usize, std::sync::Arc<FlatLayer>>>,
}

/// A layer's copper flattened: each item's box and its pieces.
type FlatLayer = Vec<(Rect, Vec<(ryu_board::model::Polarity, poly::Rings)>)>;

impl<'a> Flat<'a> {
    fn new(layout: &'a Layout<Key>) -> Flat<'a> {
        Flat {
            layout,
            layers: Default::default(),
        }
    }

    fn layer(&self, l: usize) -> std::sync::Arc<FlatLayer> {
        if let Some(x) = self.layers.lock().unwrap().get(&l) {
            return x.clone();
        }
        let flat: Vec<_> = self
            .layout
            .items
            .values()
            .filter(|i| i.layer == l)
            .filter_map(|i| {
                Some((
                    i.shape.bounds()?,
                    flatten_shape(&i.shape, &ryu_copper::fill::opts()),
                ))
            })
            .collect();
        let flat = std::sync::Arc::new(flat);
        self.layers.lock().unwrap().insert(l, flat.clone());
        flat
    }

    /// As [`copper_near`], cut to `region`'s box grown by [`MARGIN`]: the
    /// cut moves edges only on the box's sides, which lie outside the
    /// region, so a cover's verdict over the region is the same.
    fn near(&self, l: usize, region: &Polygons, extra: &[Shape]) -> Polygons {
        let Some(b) = region.bounds() else {
            return Polygons::default();
        };
        let bx = Rect::new(
            Point::new(b.min.x - MARGIN, b.min.y - MARGIN),
            Point::new(b.max.x + MARGIN, b.max.y + MARGIN),
        );
        let opts = ryu_copper::fill::opts();
        let parts: Vec<_> = self
            .layer(l)
            .iter()
            .filter(|(x, _)| meets(x, &bx))
            .flat_map(|(_, f)| f.iter().map(|(pol, r)| (*pol, poly::clip(r, bx))))
            .chain(
                extra
                    .iter()
                    .flat_map(|shape| flatten_shape(shape, &opts))
                    .map(|(pol, r)| (pol, poly::clip(&r, bx))),
            )
            .collect();
        merge_layer(&parts, &[])
    }
}

/// The copper layers next to layer `l` of `n` (ryueda 16.C): where a
/// signal's return current runs. Outer layers have one, inner ones two;
/// a one-layer board has none. [`references`] keeps the impedance
/// model's choice; the split check judges every track by position.
pub fn reference_layers(l: usize, n: usize) -> Vec<usize> {
    let mut out = Vec::new();
    if l > 0 && l < n {
        out.push(l - 1);
    }
    if l + 1 < n {
        out.push(l + 1);
    }
    out
}

/// The points an edge is judged at: along its chord every
/// [`VOID_SAMPLE_NM`], ends included ([`void_share`]'s walk, shared with
/// [`split`]).
fn samples(e: &Edge) -> Vec<Point> {
    let (a, b) = (e.start(), e.end());
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let len = ryu_math::sqrt(dx * dx + dy * dy);
    let k = ((len / VOID_SAMPLE_NM as f64).ceil() as i64).max(1);
    (0..=k)
        .map(|i| {
            let f = i as f64 / k as f64;
            Point::new(a.x + (dx * f).round() as i64, a.y + (dy * f).round() as i64)
        })
        .collect()
}

/// A track crossing a split in the copper next to it (ryueda 16.C).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Split {
    pub track: String,
    pub net: String,
    pub layer: usize,
    pub reference: usize,
    /// The pours its samples lie over, in the order it meets them, the
    /// first of each net: two or more, of as many nets.
    pub pours: Vec<String>,
    /// The pours' nets, in the same order.
    pub nets: Vec<String>,
    /// The last sample over the first pour before the next one.
    pub at: Point,
}

/// Every track whose samples lie over two or more pours of a layer next
/// to it (ryueda 16.C): its return current must jump the gap between
/// them. A gap inside one pour (a via's antipad, a slot) isn't a split:
/// that is a reference void, judged on controlled nets. A sample on a
/// pour's own edge is passed over; one on a seam between its tiles is
/// over it.
pub fn split(s: &BoardShapes) -> Vec<Split> {
    split_of(s, None)
}

/// [`split`] of the tracks in `only` (by ID) when given (ryueda 25.A):
/// an edit's check judges again only the tracks it reached.
pub fn split_of(s: &BoardShapes, only: Option<&BTreeSet<String>>) -> Vec<Split> {
    let n = s.n();
    // Each reference layer's pour pieces, with their boxes: a sample asks
    // only the pieces whose box holds it.
    let mut pieces: BTreeMap<usize, Vec<(Rect, usize, &poly::Polygon, i64)>> = BTreeMap::new();
    for (k, p) in s.pours.iter().enumerate() {
        for q in &p.polygons.polygons {
            pieces
                .entry(p.layer)
                .or_default()
                .push((q.bounds(), k, q, p.polygons.bound));
        }
    }
    // A layer whose pieces are all of one net can't hold a split (the
    // scale board's live check, 16.C: its planes are one net a layer).
    pieces.retain(|_, all| {
        let net = &s.pours[all[0].1].net;
        all.iter().any(|(_, k, _, _)| &s.pours[*k].net != net)
    });
    if pieces.is_empty() {
        return Vec::new();
    }
    // Each layer's pieces in a grid of cells by box, so a track asks only
    // the cells its box meets, not every piece of the layer.
    let grids: BTreeMap<usize, Grid> = pieces
        .iter()
        .map(|(l, all)| {
            (
                *l,
                Grid::of(all.iter().map(|(b, _, _, bound)| grid::grown(b, *bound))),
            )
        })
        .collect();
    let mut out = Vec::new();
    for t in &s.tracks {
        if only.is_some_and(|o| !o.contains(t.id.as_str())) {
            continue;
        }
        let Some(l) = t.layer.index(n) else { continue };
        // The track's box, which holds every sample on it: a sample is
        // over a piece only inside the piece's box, so the pieces whose
        // boxes miss it can't hold any (the pair bar's cost, 16.C). The
        // samples are made only for a track some layer below can split.
        let Some(tb) = t.shape.bounds() else { continue };
        let mut pts: Option<Vec<Vec<Point>>> = None;
        for r in reference_layers(l, n) {
            let (Some(all), Some(grid)) = (pieces.get(&r), grids.get(&r)) else {
                continue;
            };
            let layer: Vec<&(Rect, usize, &poly::Polygon, i64)> = grid
                .near(&tb)
                .into_iter()
                .map(|i| &all[i])
                .filter(|(b, _, _, bound)| {
                    tb.max.x >= b.min.x - bound
                        && tb.min.x <= b.max.x + bound
                        && tb.max.y >= b.min.y - bound
                        && tb.min.y <= b.max.y + bound
                })
                .collect();
            // A split is a change of net: pieces of one net alone can't
            // make one.
            let mut nets = layer.iter().map(|(_, k, _, _)| &s.pours[*k].net);
            let Some(one) = nets.next() else {
                continue;
            };
            if nets.all(|x| x == one) {
                continue;
            }
            // The pours whose net the reference changes to, one per net:
            // a split is a change of net, not of pour (review of 16.C), so
            // two pours of one net abutting are continuous copper.
            let pts = pts.get_or_insert_with(|| edges(t).iter().map(samples).collect());
            let mut seen: Vec<usize> = Vec::new();
            let mut at = None;
            let mut last = None;
            for e in pts.iter() {
                for &p in e {
                    // Over a pour when one of its pieces holds the
                    // sample, or two of them hold it uncertainly: it lies
                    // on a seam between tiles, inside their union. One
                    // uncertain piece alone is the fill's own edge.
                    let mut votes: BTreeMap<usize, (bool, u32)> = BTreeMap::new();
                    for &(b, k, q, bound) in &layer {
                        if p.x < b.min.x - bound
                            || p.x > b.max.x + bound
                            || p.y < b.min.y - bound
                            || p.y > b.max.y + bound
                        {
                            continue;
                        }
                        let v = votes.entry(*k).or_default();
                        match q.holds(p, *bound) {
                            Verdict::Yes => v.0 = true,
                            Verdict::Uncertain => v.1 += 1,
                            Verdict::No => {}
                        }
                    }
                    let over = votes.iter().find(|(_, (yes, unsure))| *yes || *unsure >= 2);
                    if let Some((k, _)) = over {
                        let net = &s.pours[*k].net;
                        if !seen.iter().any(|j| &s.pours[*j].net == net) {
                            if seen.len() == 1 && at.is_none() {
                                at = last;
                            }
                            seen.push(*k);
                        }
                        if seen.len() == 1 {
                            last = Some(p);
                        }
                    }
                }
            }
            if seen.len() >= 2 {
                out.push(Split {
                    track: t.id.to_string(),
                    net: t.net.clone(),
                    layer: l,
                    reference: r,
                    pours: seen.iter().map(|k| s.pours[*k].id.to_string()).collect(),
                    nets: seen.iter().map(|k| s.pours[*k].net.clone()).collect(),
                    at: at.unwrap_or_default(),
                });
            }
        }
    }
    out.sort_by(|a, b| (&a.track, a.reference).cmp(&(&b.track, b.reference)));
    out
}

/// Whether a capacitor joins nets `a` and `b` within `reach` of `at`
/// (ryueda 16.C, Q2102: a stitched crossing raises nothing): a part
/// whose designator is `C` and digits, with a pad on each net, both
/// within `reach`.
pub fn stitched(s: &BoardShapes, a: &str, b: &str, at: Point, reach: i64) -> bool {
    let near = |p: Point| {
        let (dx, dy) = (i128::from(p.x - at.x), i128::from(p.y - at.y));
        dx * dx + dy * dy <= i128::from(reach) * i128::from(reach)
    };
    let cap = |occ: &str| {
        s.pads
            .iter()
            .find(|p| p.occurrence == occ)
            .is_some_and(|p| {
                let label = p.reference.split_once(':').map_or("", |(_, r)| r);
                let refdes = label.split_once('/').map_or(label, |(r, _)| r);
                refdes
                    .strip_prefix('C')
                    .is_some_and(|d| !d.is_empty() && d.bytes().all(|x| x.is_ascii_digit()))
            })
    };
    let on = |net: &str, occ: &str| {
        s.pads
            .iter()
            .any(|p| p.occurrence == occ && p.net.as_deref() == Some(net) && near(p.at))
    };
    let occs: std::collections::BTreeSet<&str> =
        s.pads.iter().map(|p| p.occurrence.as_str()).collect();
    occs.into_iter().any(|o| cap(o) && on(a, o) && on(b, o))
}

/// The split findings of a board (ryueda 16.C): each track over two or
/// more pours of a layer next to it, at its net's `return_path`
/// severity, unless a capacitor stitches the first two pours' nets near
/// the crossing.
pub fn splits(
    s: &BoardShapes,
    board: &str,
    rules: &Rules,
    only: Option<&BTreeSet<String>>,
) -> Vec<Finding> {
    let n = s.n();
    let mut out = Vec::new();
    for x in split_of(s, only) {
        // Its track's rules, by all a track knows (ryueda 27.A).
        let me = format!("{board}:track/{}", x.track);
        let lname = super::file::CopperLayer::at(x.layer, n).short();
        let subject = rules.subject_object(
            Some(&x.net),
            crate::query::Kind::Track,
            super::rules::On::One(&lname),
            None,
            &me,
        );
        let reach = rules.return_stitch_max_of(&subject);
        let Some((sev, source)) = rules.return_path_of(&subject) else {
            continue;
        };
        if stitched(s, &x.nets[0], &x.nets[1], x.at, reach) {
            continue;
        }
        let name = |l: usize| super::file::CopperLayer::at(l, n).short();
        out.push(finding(
            Code::DrcReferenceSplit,
            sev,
            board,
            vec![format!("{board}:track/{}", x.track)],
            format!(
                "track {} on {} crosses a split in {} (pours {}): its return current has no \
                 path across; route it over one pour, join the pours, or stitch their nets \
                 with a capacitor within {}",
                x.track,
                name(x.layer),
                name(x.reference),
                x.pours.join(", "),
                crate::textconv::mm(reach)
            ),
            json!({
                "track": x.track,
                "net": x.net,
                "layer": name(x.layer),
                "reference": name(x.reference),
                "pours": x.pours,
                "nets": x.nets,
                "at": [x.at.x, x.at.y],
                "rule": source,
                "rule_kind": "return_path",
            }),
        ));
    }
    out
}

/// The tracks (by ID) an edit's check judges for splits again (ryueda
/// 25.A): each one dirty, or whose box, grown by its net's stitch search
/// and a sample step, meets a box the edit marked. A split turns on the
/// track, the pours under it (a changed pour region is marked) and the
/// capacitors within the stitch search of its crossing (a moved part is
/// marked); beyond every mark all three are as they were, so its last
/// finding, or none, stands.
pub fn split_dirty(
    s: &BoardShapes,
    rules: &Rules,
    board: &str,
    d: &super::drc::Dirty,
) -> Option<BTreeSet<String>> {
    // No layer's pours are of two nets: nothing can split, so the whole
    // rule returns before it reads a track, and no last finding stands.
    let mut net_of: BTreeMap<usize, &str> = BTreeMap::new();
    let splits = s
        .pours
        .iter()
        .filter(|p| !p.polygons.polygons.is_empty())
        .any(|p| *net_of.entry(p.layer).or_insert(&p.net) != p.net.as_str());
    if !splits {
        #[cfg(test)]
        SPLIT_JUDGED.with(|c| c.set(Some((s.tracks.len(), s.tracks.len()))));
        return None;
    }
    // The dirty tracks' IDs, read once from the references.
    let prefix = format!("{board}:track/");
    let named: std::collections::HashSet<&str> = d
        .refs
        .iter()
        .filter_map(|r| r.strip_prefix(prefix.as_str()))
        .map(|r| r.split_once('#').map_or(r, |(a, _)| a))
        .collect();
    let mut reach: BTreeMap<&str, i64> = BTreeMap::new();
    let mut out = BTreeSet::new();
    for t in &s.tracks {
        let id = t.id.as_str();
        if named.contains(id) {
            out.insert(id.to_owned());
            continue;
        }
        // A scoped rule may hold one track of a net and not another: the
        // widest any level sets then, so none it may reach is missed.
        let g = *reach.entry(t.net.as_str()).or_insert_with(|| {
            let own = rules.return_stitch_max_of(&rules.subject_net(Some(&t.net)));
            own.max(rules.scoped_return_stitch_max()) + VOID_SAMPLE_NM
        });
        let near = t.shape.bounds().is_none_or(|b| {
            d.marks.iter().any(|m| {
                b.min.x - g <= m.max.x
                    && b.max.x + g >= m.min.x
                    && b.min.y - g <= m.max.y
                    && b.max.y + g >= m.min.y
            })
        });
        if near {
            out.insert(id.to_owned());
        }
    }
    #[cfg(test)]
    SPLIT_JUDGED.with(|c| c.set(Some((out.len(), s.tracks.len()))));
    Some(out)
}

#[cfg(test)]
thread_local! {
    /// How many tracks the last edit's check on this thread judged for
    /// splits again, of how many (ryueda 25.A's tests).
    pub(crate) static SPLIT_JUDGED: std::cell::Cell<Option<(usize, usize)>> =
        const { std::cell::Cell::new(None) };
}

/// How far apart [`void_share`]'s samples are: 100 µm.
pub const VOID_SAMPLE_NM: i64 = 100_000;

/// The share of track `t`'s centreline over no copper of reference layer
/// `r` (ryueda 12.D: a channel's line over a void): each edge sampled
/// every [`VOID_SAMPLE_NM`] along its chord, ends included, against the
/// layer's copper near it with the holes round the net's own vias filled
/// (as [`judge`] judges a reference); a sample within an edge's bound of
/// copper counts as covered.
pub(crate) fn void_share(
    s: &BoardShapes,
    layout: &Layout<Key>,
    rules: &Rules,
    t: &TrackInfo,
    r: usize,
) -> f64 {
    let n = s.n();
    let (mut total, mut void) = (0u64, 0u64);
    for (e, region) in edges(t).iter().zip(grown(t, 0.0)) {
        let holes = own_via_holes(s, rules, &t.net, r, n, &region);
        let cover = copper_near(layout, r, &region, &holes);
        for p in samples(e) {
            total += 1;
            if cover.contains(p) == Verdict::No {
                void += 1;
            }
        }
    }
    if total == 0 {
        0.0
    } else {
        void as f64 / total as f64
    }
}

/// How far past a region's box its copper is cut: well beyond the
/// fill's bounds, so the cut's rounding never reaches the region.
const MARGIN: i64 = 10_000;

/// The impedance findings of a board.
pub fn judge(s: &BoardShapes, layout: &Layout<Key>, board: &str, rules: &Rules) -> Vec<Finding> {
    let flat = Flat::new(layout);
    judge_with(s, board, rules, None, &|r, region, extra| {
        flat.near(r, region, extra)
    })
}

/// The codes [`judge`] makes, each naming its net in `details.net`: an
/// edit keeps those of nets [`dirty_nets`] leaves out (ryueda 21.C).
pub const CODES: &[Code] = &[
    Code::ImpedanceNoData,
    Code::ImpedanceUnreachable,
    Code::ImpedanceOutOfRange,
    Code::DrcImpedance,
    Code::DrcReferenceVoid,
];

/// [`judge`] of the nets in `only` (ryueda 21.C), each reference region's
/// copper found through the copper's index, as [`Flat::near`] finds it:
/// the items on the layer whose shape's box meets the region's box grown
/// by [`MARGIN`], in key order, clipped to it.
pub fn judge_nets(
    s: &BoardShapes,
    layout: &Layout<Key>,
    copper: &Copper<Key>,
    board: &str,
    rules: &Rules,
    only: &BTreeSet<String>,
) -> Vec<Finding> {
    if only.is_empty() {
        return Vec::new();
    }
    judge_with(s, board, rules, Some(only), &|l, region, extra| {
        let Some(b) = region.bounds() else {
            return Polygons::default();
        };
        let bx = Rect::new(
            Point::new(b.min.x - MARGIN, b.min.y - MARGIN),
            Point::new(b.max.x + MARGIN, b.max.y + MARGIN),
        );
        let mut keys = copper.bodies().in_box(l, &bx);
        keys.sort();
        keys.dedup();
        let opts = ryu_copper::fill::opts();
        let parts: Vec<_> = keys
            .iter()
            .filter_map(|k| layout.items.get(k))
            .filter(|i| i.layer == l && i.shape.bounds().is_some_and(|x| meets(&x, &bx)))
            .flat_map(|i| flatten_shape(&i.shape, &opts))
            .map(|(pol, r)| (pol, poly::clip(&r, bx)))
            .chain(
                extra
                    .iter()
                    .flat_map(|shape| flatten_shape(shape, &opts))
                    .map(|(pol, r)| (pol, poly::clip(&r, bx))),
            )
            .collect();
        merge_layer(&parts, &[])
    })
}

/// How far past a via's copper or hole the hole it cuts in a plane goes, at
/// the most: [`voiding_vias`] names a via by that hole, over a reference
/// layer with no copper too, where no refill marks it.
fn widest_cut(s: &BoardShapes, rules: &Rules) -> i64 {
    let hole = |inner| (rules.preset).hole_clearance(super::preset::HoleKind::Via, inner);
    let widest = (s.pours.iter())
        .map(|p| p.rules.clearance.value)
        .chain([
            rules.widest_clearance(),
            rules.widest_hole_clearance(),
            hole(true),
            hole(false),
        ])
        .max()
        .unwrap_or(0);
    super::pour::reach(widest) + ryu_copper::fill::BOUND
}

/// The controlled nets an edit may have changed the findings of (ryueda
/// 21.C): those the edit touched, or whose partner it did (some findings
/// are said once a net, by the first track they hold for, so one track gone
/// makes another's), and those whose
/// tracks' box, grown by the furthest reference plane, [`MARGIN`] and
/// [`widest_cut`], meets a box the copper edit marked (any item's body or
/// hole before or after, on any layer: a reference plane's refill, a via's
/// move). All of them, when a layer's pours cut a via's hole there by other
/// terms ([`Dirty::planes`](super::drc::Dirty)).
pub fn dirty_nets(
    s: &BoardShapes,
    rules: &Rules,
    board: &str,
    d: &super::drc::Dirty,
) -> BTreeSet<String> {
    if rules.target_of.is_empty() || rules.lines.is_empty() {
        return BTreeSet::new();
    }
    if d.planes {
        return rules.target_of.keys().cloned().collect();
    }
    let reach = rules
        .lines
        .iter()
        .filter_map(|g| g.as_ref().ok())
        .map(|g| match *g {
            z::Geometry::Microstrip { h, .. } | z::Geometry::CoatedMicrostrip { h, .. } => h,
            z::Geometry::Stripline { h1, h2, .. } => h1.max(h2),
        })
        .fold(0.0f64, f64::max)
        .ceil() as i64
        + MARGIN
        + widest_cut(s, rules);
    let scope = super::drc::Scope::Dirty(d);
    let mut by_net: BTreeMap<&str, Vec<&TrackInfo>> = BTreeMap::new();
    for t in &s.tracks {
        by_net.entry(t.net.as_str()).or_default().push(t);
    }
    let mut out = BTreeSet::new();
    for net in rules.target_of.keys() {
        let partner = rules.pair_of.get(net).map(|(q, _)| q.as_str());
        let ts: Vec<&TrackInfo> = [Some(net.as_str()), partner]
            .into_iter()
            .flatten()
            .flat_map(|x| by_net.get(x).into_iter().flatten().copied())
            .collect();
        let touched = |x: &str| d.nets.contains(x);
        let dirty = touched(net)
            || partner.is_some_and(touched)
            || ts
                .iter()
                .any(|t| scope.reference(&format!("{board}:track/{}", t.id)))
            || ts.iter().filter_map(|t| t.shape.bounds()).any(|b| {
                let bx = Rect::new(
                    Point::new(b.min.x - reach, b.min.y - reach),
                    Point::new(b.max.x + reach, b.max.y + reach),
                );
                d.marks.iter().any(|m| meets(m, &bx))
            });
        if dirty {
            out.insert(net.clone());
        }
    }
    out
}

/// [`judge`] gathering each region's copper afresh from the whole layer,
/// as 8.C did: the reference the cached judge is held equal to.
#[doc(hidden)]
pub fn judge_uncached(
    s: &BoardShapes,
    layout: &Layout<Key>,
    board: &str,
    rules: &Rules,
) -> Vec<Finding> {
    judge_with(s, board, rules, None, &|r, region, extra| {
        copper_near(layout, r, region, extra)
    })
}

/// The reference layer's copper near a region, with extra shapes.
type Near<'a> = dyn Fn(usize, &Polygons, &[Shape]) -> Polygons + 'a;

fn judge_with(
    s: &BoardShapes,
    board: &str,
    rules: &Rules,
    only: Option<&BTreeSet<String>>,
    near: &Near,
) -> Vec<Finding> {
    if rules.target_of.is_empty() || rules.lines.is_empty() {
        return Vec::new();
    }
    let _stage = crate::profile::stage("drc.impedance");
    let n = s.n();
    let mut out = Vec::new();
    for (net, &target) in &rules.target_of {
        if only.is_some_and(|o| !o.contains(net)) {
            continue;
        }
        let tol = rules.impedance_tolerance(Some(net));
        let partner: Vec<&TrackInfo> = match rules.pair_of.get(net) {
            Some((q, _)) => s.tracks.iter().filter(|t| &t.net == q).collect(),
            None => Vec::new(),
        };
        let mut warned: std::collections::BTreeSet<(&str, usize)> = Default::default();
        for t in s.tracks.iter().filter(|t| &t.net == net) {
            let Some(l) = t.layer.index(n).filter(|l| *l < rules.lines.len()) else {
                continue;
            };
            let lname = super::file::CopperLayer::at(l, n).short();
            let me = format!("{board}:track/{}", t.id);
            let g = match &rules.lines[l] {
                Ok(g) => *g,
                Err(e) => {
                    if warned.insert(("no_data", l)) {
                        out.push(finding(
                            Code::ImpedanceNoData,
                            Severity::Warning,
                            board,
                            vec![me.clone()],
                            format!(
                                "net {net}'s track on {lname} lies over a dielectric with no εr (stackup entry {}): its impedance can't be computed",
                                e.entry
                            ),
                            json!({"net": net, "layer": lname, "entry": e.entry,
                                   "pointer": format!("/stackup/layers/{}", e.entry)}),
                        ));
                    }
                    continue;
                }
            };
            if let Some(Solved::Unreachable {
                closest_mohm,
                at_nm,
                solved,
                held,
                ..
            }) = rules.solved.get(&(net.clone(), l))
                && warned.insert(("unreachable", l))
            {
                let mut details = json!({"net": net, "layer": lname, "target_mohm": target,
                                         "closest_mohm": closest_mohm, "at_nm": at_nm,
                                         "solved": solved});
                if let Some(h) = held {
                    details["held"] = json!(super::rules::other_of(solved));
                    details["held_nm"] = json!(h.value);
                    details["held_source"] = json!(h.source);
                }
                out.push(finding(
                    Code::ImpedanceUnreachable,
                    Severity::Warning,
                    board,
                    vec![me.clone()],
                    unreachable_message(
                        &lname,
                        net,
                        target,
                        *closest_mohm,
                        *at_nm,
                        solved,
                        held.as_ref(),
                    ),
                    details,
                ));
            }
            // The worst judged segment of this track; a neck into its own
            // pad within the neck rule is the neck rule's (#1997).
            let excused = necks(s, rules, net, t);
            let mut necked: Vec<usize> = Vec::new();
            let mut worst: Option<(usize, i64, &'static str)> = None;
            let mut out_of_range = None;
            for (k, judged) in segments(rules, &g, net, t, &partner, n) {
                if excused.contains(&k) {
                    necked.push(k);
                    continue;
                }
                let Some((model, got, ok)) = judged else {
                    continue;
                };
                if !ok {
                    out_of_range = Some(model);
                    continue;
                }
                let off = (got - target).abs();
                if (off as i128) * 1_000_000 > (target as i128) * (tol.value as i128)
                    && worst.is_none_or(|(_, g0, _)| off > (g0 - target).abs())
                {
                    worst = Some((k, got, model.name()));
                }
            }
            if let Some(model) = out_of_range
                && warned.insert(("out_of_range", l))
            {
                out.push(finding(
                    Code::ImpedanceOutOfRange,
                    Severity::Warning,
                    board,
                    vec![me.clone()],
                    format!(
                        "net {net}'s track on {lname} is outside the {} model's range ({}): not judged",
                        model.name(),
                        model.range()
                    ),
                    json!({"net": net, "layer": lname, "model": model.name(), "range": model.range()}),
                ));
            }
            if let Some((k, got, model)) = worst {
                let mut details = json!({"net": net, "layer": lname, "segment": k, "impedance_mohm": got,
                       "target_mohm": target, "tolerance_ppm": tol.value,
                       "high": got > target, "model": model});
                if !necked.is_empty() {
                    details["necks_excused"] = json!(necked);
                }
                out.push(finding(
                    Code::DrcImpedance,
                    Severity::Error,
                    board,
                    vec![me.clone()],
                    format!(
                        "track {} of net {net} is {:.3} Ω on {lname}, off its {:.3} Ω by more than {} ppm",
                        t.id,
                        got as f64 / 1000.0,
                        target as f64 / 1000.0,
                        tol.value
                    ),
                    details,
                ));
            }
            // Its reference copper.
            for (r, h) in references(rules, &g, l) {
                // Each piece judged; the track's verdict is its worst.
                let mut v = Verdict::Yes;
                for region in grown(t, h) {
                    let holes = own_via_holes(s, rules, net, r, n, &region);
                    match poly::covers(&near(r, &region, &holes), &region) {
                        Verdict::No => {
                            v = Verdict::No;
                            break;
                        }
                        Verdict::Uncertain => v = Verdict::Uncertain,
                        Verdict::Yes => {}
                    }
                }
                if v != Verdict::Yes {
                    let rname = super::file::CopperLayer::at(r, n).short();
                    let by = voiding_vias(s, rules, net, r, board, &grown(t, h));
                    out.push(finding(
                        Code::DrcReferenceVoid,
                        Severity::Error,
                        board,
                        vec![me.clone(), format!("{board}:layer/{rname}")],
                        format!(
                            "track {} of net {net} on {lname} isn't covered by copper on {rname} within {} nm of it",
                            t.id, h as i64
                        ),
                        json!({"net": net, "layer": lname, "reference": rname,
                               "uncertain": v == Verdict::Uncertain, "by": by}),
                    ));
                }
            }
        }
    }
    out
}

/// `impedance_unreachable`'s message (#1284): what the solve searched,
/// what it held and at what, the closest it came, and for a pair the way
/// out.
fn unreachable_message(
    lname: &str,
    net: &str,
    target: i64,
    closest_mohm: i64,
    at_nm: i64,
    solved: &str,
    held: Option<&super::rules::Resolved>,
) -> String {
    let ohm = |m: i64| format!("{:.3} Ω", m as f64 / 1000.0);
    let mm = |nm: i64| format!("{} mm", nm as f64 / 1_000_000.0);
    match held {
        None => format!(
            "no {solved} on {lname} meets net {net}'s {}: the closest the rules allow is {} at a {solved} of {}",
            ohm(target),
            ohm(closest_mohm),
            mm(at_nm)
        ),
        Some(h) => format!(
            "no {solved} on {lname} meets net {net}'s {} with the {} held at {} ({}): the closest is {} at a {solved} of {}; set pair.width or pair.gap for its class to hold the other",
            ohm(target),
            super::rules::other_of(solved),
            mm(h.value),
            h.source,
            ohm(closest_mohm),
            mm(at_nm)
        ),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    /// ryueda 16.C: the layers next to a signal layer, by position: the
    /// outer layers have one, an inner layer two.
    #[test]
    fn reference_layers_by_position() {
        assert_eq!(super::reference_layers(0, 2), vec![1]);
        assert_eq!(super::reference_layers(1, 2), vec![0]);
        assert_eq!(super::reference_layers(0, 4), vec![1]);
        assert_eq!(super::reference_layers(3, 4), vec![2]);
        assert_eq!(super::reference_layers(1, 4), vec![0, 2]);
        assert_eq!(super::reference_layers(2, 6), vec![1, 3]);
        assert!(super::reference_layers(0, 1).is_empty());
    }

    use super::*;
    use crate::board::pairs::tests::track;
    use ryu_board::model::Side;
    use ryu_copper::layout::{Item, Layer};
    use std::collections::BTreeMap;

    fn controlled_on(s: &crate::board::stackup::Stackup) -> Rules {
        let mut r = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_4L.clone()),
            None,
            BTreeMap::new(),
        );
        r.target_of.insert("sig".into(), 50_000);
        r.with_stackup(s)
    }

    #[test]
    fn an_unreachable_message_names_what_was_held_and_what_was_searched() {
        // #1284: the buck's BOOT/PH pair at 90 Ω.
        let held = super::super::rules::Resolved {
            value: 200_000,
            source: "preset:jlc-4l".into(),
        };
        assert_eq!(
            unreachable_message("top", "boot", 90_000, 97_792, 90_000, "gap", Some(&held)),
            "no gap on top meets net boot's 90.000 Ω with the width held at 0.2 mm \
             (preset:jlc-4l): the closest is 97.792 Ω at a gap of 0.09 mm; set \
             pair.width or pair.gap for its class to hold the other"
        );
        assert_eq!(
            unreachable_message("top", "sig", 5_000, 20_000, 3_000_000, "width", None),
            "no width on top meets net sig's 5.000 Ω: the closest the rules allow \
             is 20.000 Ω at a width of 3 mm"
        );
    }

    fn controlled() -> Rules {
        controlled_on(&crate::board::preset::jlc_4l_stackup())
    }

    fn layout(items: Vec<(usize, Shape)>) -> Layout<Key> {
        let mut l = Layout {
            layers: (0..4)
                .map(|i| Layer {
                    name: crate::board::stackup::names(4)[i].clone(),
                    side: Side::Top,
                    copper: true,
                })
                .collect(),
            ..Layout::default()
        };
        for (k, (layer, shape)) in items.into_iter().enumerate() {
            l.items.insert(
                Key::Track(format!("plane{k}")),
                Item {
                    layer,
                    shape: std::sync::Arc::new(shape),
                    net: Some("rail:gnd".into()),
                },
            );
        }
        l
    }

    fn judge_tracks(
        rules: Rules,
        tracks: Vec<TrackInfo>,
        items: Vec<(usize, Shape)>,
    ) -> Vec<Finding> {
        let s = BoardShapes {
            tracks,
            copper_layers: 4,
            ..Default::default()
        };
        judge(&s, &layout(items), "b", &rules)
    }

    pub(crate) fn rect(x0: i64, y0: i64, x1: i64, y1: i64) -> Shape {
        let r = ryu_board::geom::Point::new;
        Shape {
            parts: vec![Part {
                polarity: ryu_board::model::Polarity::Positive,
                piece: Piece::Region(ryu_board::geom::Region {
                    outer: ryu_board::geom::Contour::new(vec![
                        Edge::line(r(x0, y0), r(x1, y0)),
                        Edge::line(r(x1, y0), r(x1, y1)),
                        Edge::line(r(x1, y1), r(x0, y1)),
                        Edge::line(r(x0, y1), r(x0, y0)),
                    ])
                    .unwrap(),
                    holes: Vec::new(),
                }),
            }],
            ..Shape::default()
        }
    }

    fn plane() -> (usize, Shape) {
        (1, rect(-1_000_000, -1_000_000, 7_000_000, 1_000_000))
    }

    #[test]
    fn a_track_at_its_solved_width_is_on_target() {
        let f = judge_tracks(
            controlled(),
            vec![track("t", "sig", 0, &[[0, 0], [5_000_000, 0]], 359_000)],
            vec![plane()],
        );
        assert!(f.is_empty(), "{f:?}");
    }

    /// #1997 (ryueda 16.F): an RP2040-style neck, 0.2 mm into a 0.2 mm
    /// pad of a fine-pitch part, is the neck rule's to judge, not
    /// impedance's: clean within the rule, `drc_impedance` without it or a
    /// nanometre past its length.
    #[test]
    fn a_neck_into_its_own_pad_within_the_neck_rule_is_not_judged() {
        let mut pad = crate::board::length::tests::pad_on("b:u3/46", "sig", [0, 0], true, false);
        pad.size = [400_000, 200_000];
        pad.copper = std::sync::Arc::new(rect(-200_000, -100_000, 200_000, 100_000));
        let tracks = vec![
            // 0.3 mm outside the pad, at the pad's own 0.2 mm.
            track("n", "sig", 0, &[[0, 0], [500_000, 0]], 200_000),
            track("t", "sig", 0, &[[500_000, 0], [5_000_000, 0]], 359_000),
        ];
        let judged = |neck: Option<crate::board::rules::NeckRule>| {
            let mut r = controlled();
            r.file.defaults.neck = neck;
            let s = BoardShapes {
                pads: vec![pad.clone()],
                tracks: tracks.clone(),
                copper_layers: 4,
                ..Default::default()
            };
            judge(&s, &layout(vec![plane()]), "b", &r)
        };
        let rule = |length_max_nm| {
            Some(crate::board::rules::NeckRule {
                width_min_nm: 200_000,
                length_max_nm,
            })
        };
        let f = judged(rule(300_000));
        assert!(f.is_empty(), "{f:?}");
        for f in [judged(None), judged(rule(299_999))] {
            assert_eq!(f.len(), 1, "{f:?}");
            assert_eq!(f[0].code, Code::DrcImpedance);
            assert_eq!(f[0].refs, ["b:track/n"]);
        }
        // A neck narrower than the rule's least width is judged.
        let narrow = crate::board::rules::NeckRule {
            width_min_nm: 250_000,
            length_max_nm: 300_000,
        };
        assert_eq!(judged(Some(narrow)).len(), 1);
    }

    /// #1997: a track whose other segments are judged says which it
    /// excused as necks.
    #[test]
    fn an_excused_neck_is_named_on_its_tracks_finding() {
        let mut pad = crate::board::length::tests::pad_on("b:u3/46", "sig", [0, 0], true, false);
        pad.size = [400_000, 200_000];
        pad.copper = std::sync::Arc::new(rect(-200_000, -100_000, 200_000, 100_000));
        let mut r = controlled();
        r.file.defaults.neck = Some(crate::board::rules::NeckRule {
            width_min_nm: 200_000,
            length_max_nm: 300_000,
        });
        let s = BoardShapes {
            pads: vec![pad],
            // One 0.2 mm track: its neck excused, its long run judged.
            tracks: vec![track(
                "n",
                "sig",
                0,
                &[[0, 0], [500_000, 0], [5_000_000, 0]],
                200_000,
            )],
            copper_layers: 4,
            ..Default::default()
        };
        let f = judge(&s, &layout(vec![plane()]), "b", &r);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].details["segment"], 1);
        assert_eq!(f[0].details["necks_excused"], serde_json::json!([0]));
    }

    #[test]
    fn a_narrow_track_is_off_target() {
        // 200 µm on top, coated (#1246): 65.9 Ω against 50 ± 10 %.
        let f = judge_tracks(
            controlled(),
            vec![track("t", "sig", 0, &[[0, 0], [5_000_000, 0]], 200_000)],
            vec![plane()],
        );
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::DrcImpedance);
        assert_eq!(f[0].details["impedance_mohm"], 65_889);
        assert_eq!(f[0].details["high"], true);
        assert_eq!(f[0].details["model"], "coated-microstrip");
    }

    #[test]
    fn a_track_with_no_plane_under_it_has_a_void() {
        let f = judge_tracks(
            controlled(),
            vec![track("t", "sig", 0, &[[0, 0], [5_000_000, 0]], 359_000)],
            vec![],
        );
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::DrcReferenceVoid);
        assert_eq!(f[0].details["reference"], "in1");
        // A plane short of the track's far end by a millimetre: a void.
        let short = (1, rect(-1_000_000, -1_000_000, 4_000_000, 1_000_000));
        let f = judge_tracks(
            controlled(),
            vec![track("t", "sig", 0, &[[0, 0], [5_000_000, 0]], 359_000)],
            vec![short],
        );
        assert!(f.iter().any(|x| x.code == Code::DrcReferenceVoid), "{f:?}");
    }

    /// The in1 plane with a round hole of radius `r` at `at`.
    fn plane_with_hole(at: Point, r: i64) -> (usize, Shape) {
        let mut p = rect(-1_000_000, -1_000_000, 7_000_000, 1_000_000);
        if let Piece::Region(g) = &mut p.parts[0].piece {
            g.holes.push(ryu_board::shape::circle(at, r).unwrap());
        }
        (1, p)
    }

    /// A track ending on a via of its own net: the plane's hole round the
    /// via (the pour's clearance from its copper, 300 + 90 µm here, wider
    /// than the hole clearance from its drill, 150 + 200 µm) voids
    /// nothing, as it would void every layer change (ryueda 8.D, round 1's
    /// finding 3). A hole wider than that is a void still.
    #[test]
    fn a_tracks_own_via_hole_in_the_plane_is_no_void() {
        let end = Point::new(5_000_000, 0);
        let via = super::super::shapes::ViaInfo {
            id: crate::id::Id::parse("v1", "via").unwrap(),
            from: 0,
            to: 3,
            net: "sig".into(),
            at: end,
            drill_nm: 300_000,
            diameter_nm: 600_000,
            shape: std::sync::Arc::new(super::super::shapes::disc(end, 600_000)),
            locked: false,
            layers: vec![
                Some(std::sync::Arc::new(super::super::shapes::disc(
                    end, 600_000
                )));
                4
            ],
            diameters: vec![600_000; 4],
            unused: Default::default(),
            mask: Default::default(),
        };
        let judge_with = |hole: i64| {
            let s = BoardShapes {
                tracks: vec![track("t", "sig", 0, &[[0, 0], [5_000_000, 0]], 359_000)],
                vias: vec![via.clone()],
                copper_layers: 4,
                ..Default::default()
            };
            judge(
                &s,
                &layout(vec![plane_with_hole(end, hole)]),
                "b",
                &controlled(),
            )
        };
        let f = judge_with(390_000);
        assert!(f.is_empty(), "{f:?}");
        // As the fill really cuts it: the rule, then its bound and seam
        // snap, then its outline's own bound (round rp2040-2: every via on
        // a controlled net was still an `uncertain` void).
        let f = judge_with(390_000 + 2 * ryu_copper::fill::BOUND + 2);
        assert!(f.is_empty(), "{f:?}");
        let f = judge_with(700_000);
        assert!(f.iter().any(|x| x.code == Code::DrcReferenceVoid), "{f:?}");
    }

    fn via(id: &str, at: Point) -> super::super::shapes::ViaInfo {
        super::super::shapes::ViaInfo {
            id: crate::id::Id::parse(id, "via").unwrap(),
            from: 0,
            to: 3,
            net: "other".into(),
            at,
            drill_nm: 300_000,
            diameter_nm: 600_000,
            shape: std::sync::Arc::new(super::super::shapes::disc(at, 600_000)),
            locked: false,
            layers: vec![Some(std::sync::Arc::new(super::super::shapes::disc(at, 600_000))); 4],
            diameters: vec![600_000; 4],
            unused: Default::default(),
            mask: Default::default(),
        }
    }

    /// ryueda 17.D's round (finding 6): a void names the vias of other
    /// nets whose holes in the plane made it, in `details.by`, so a write
    /// that added one of them (a fanout's via, a route's) is refused by its
    /// certificate; a via far off is not named.
    #[test]
    fn a_void_names_the_vias_that_made_it() {
        let near = Point::new(2_500_000, 500_000);
        let s = BoardShapes {
            tracks: vec![track("t", "sig", 0, &[[0, 0], [5_000_000, 0]], 359_000)],
            vias: vec![via("v2", near), via("v9", Point::new(6_500_000, 5_000_000))],
            copper_layers: 4,
            ..Default::default()
        };
        let f = judge(
            &s,
            &layout(vec![plane_with_hole(near, 700_000)]),
            "b",
            &controlled(),
        );
        let void = f
            .iter()
            .find(|x| x.code == Code::DrcReferenceVoid)
            .expect("a void");
        assert_eq!(void.details["by"], json!(["b:via/v2"]), "{void:?}");
    }

    /// In a dirty scope (ryueda 21.C) a controlled net is judged again
    /// when its track is dirty or the copper edit marked a box within its
    /// reach, through the copper's index, as the whole judge judges it;
    /// a mark far off leaves it out.
    #[test]
    fn controlled_nets_are_judged_again_when_an_edit_reaches_them() {
        let near = Point::new(2_500_000, 500_000);
        let s = BoardShapes {
            tracks: vec![track("t", "sig", 0, &[[0, 0], [5_000_000, 0]], 359_000)],
            copper_layers: 4,
            ..Default::default()
        };
        let l = layout(vec![plane_with_hole(near, 700_000)]);
        let copper = Copper::new(&l, ryu_copper::measure::BodyOptions::default());
        let rules = controlled();
        let whole = judge(&s, &l, "b", &rules);
        assert!(!whole.is_empty(), "a void to judge");
        let sig: BTreeSet<String> = ["sig".to_owned()].into();
        assert_eq!(judge_nets(&s, &l, &copper, "b", &rules, &sig), whole);
        assert!(judge_nets(&s, &l, &copper, "b", &rules, &BTreeSet::new()).is_empty());
        let mut d = super::super::drc::Dirty::default();
        assert!(dirty_nets(&s, &rules, "b", &d).is_empty());
        d.refs.insert("b:track/t".into());
        assert_eq!(dirty_nets(&s, &rules, "b", &d), sig);
        let mut d = super::super::drc::Dirty::default();
        d.marks
            .push(Rect::new(near, Point::new(near.x + 1, near.y + 1)));
        assert_eq!(dirty_nets(&s, &rules, "b", &d), sig);
        // A via whose copper stops short of the track's reference region,
        // but whose hole in the plane doesn't: the void names it.
        let mut s = s;
        for (gap, named) in [(50_000, true), (4_000_000, false)] {
            let region = grown(&s.tracks[0], 0.0)[0].bounds().unwrap();
            let h = references(&rules, rules.lines[0].as_ref().unwrap(), 0)[0].1 as i64;
            let y = region.max.y + h + gap + 300_000;
            s.vias = vec![via("v", Point::new(2_500_000, y))];
            let by: Vec<_> = judge(&s, &l, "b", &rules)
                .iter()
                .filter(|f| f.code == Code::DrcReferenceVoid)
                .map(|f| f.details["by"].clone())
                .collect();
            assert_eq!(by == [json!(["b:via/v"])], named, "{by:?}");
            let at = s.vias[0].at;
            d.marks = vec![Rect::new(
                Point::new(at.x - 300_000, at.y - 300_000),
                Point::new(at.x + 300_000, at.y + 300_000),
            )];
            assert_eq!(!dirty_nets(&s, &rules, "b", &d).is_empty(), named);
        }
        let far = Point::new(50_000_000, 50_000_000);
        d.marks = vec![Rect::new(far, Point::new(far.x + 1, far.y + 1))];
        assert!(dirty_nets(&s, &rules, "b", &d).is_empty());
        // A pour far off, of another clearance, widens every hole on its
        // layer.
        d.planes = true;
        assert_eq!(dirty_nets(&s, &rules, "b", &d), sig);
    }

    #[test]
    fn a_dielectric_without_er_is_no_data() {
        let r = controlled_on(&crate::board::preset::JLC_2L.stackup());
        let f = judge_tracks(
            r,
            vec![track("t", "sig", 0, &[[0, 0], [5_000_000, 0]], 359_000)],
            vec![],
        );
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::ImpedanceNoData);
        assert_eq!(f[0].details["entry"], 1);
    }

    #[test]
    fn a_board_without_targets_judges_nothing() {
        let r = Rules::plain(&crate::board::preset::JLC_4L)
            .with_stackup(&crate::board::preset::jlc_4l_stackup());
        assert!(
            judge_tracks(
                r,
                vec![track("t", "sig", 0, &[[0, 0], [5_000_000, 0]], 200_000)],
                vec![]
            )
            .is_empty()
        );
    }
}
