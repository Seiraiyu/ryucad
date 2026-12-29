//! Track ends and what touches them (ryueda 16.D's antennae).
//!
//! An end is held when other copper covers its point on its layer: a
//! pad, a via, a pour's fill, another track (a tee onto a track's side
//! too), or a copper graphic. Copper of another net holds it too: that
//! is a short, `net_short`'s to say, not a stub. An uncertain cover counts as held, so no end is guessed
//! open. A track's stub runs from an open end along its centreline to
//! the first point anything else of its net meets: another track's
//! centreline, or the copper of anything else.

use super::drc::{Finding, Scope, finding};
use super::grid::{Grid, grown};
use super::layout::Key;
use super::pairs::edges;
use super::shapes::{BoardShapes, TrackInfo};
use crate::error::Code;
use crate::fault::Severity;
use ryu_board::geom::{Arc, Dir, Edge, Pen, Point, Rect, Stroke};
use ryu_board::model::Polarity;
use ryu_board::shape::{Part, Piece, Shape};
use ryu_copper::connect::Copper;
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use serde_json::json;
use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::BTreeSet;

/// A track end no copper holds but its own track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenEnd {
    pub track: String,
    pub net: String,
    pub layer: usize,
    pub at: Point,
    /// Whether it is the track's last point, not its first.
    pub last: bool,
    /// From the end, along the track, to the nearest point anything else
    /// of its net touches; the whole track where nothing does.
    pub stub_nm: i64,
    /// The track's half width: an end is held by what reaches its cap.
    pub half_nm: i64,
}

/// Copper on one layer: its net (none for a graphic), its shape, and the
/// track it is, if it is one.
struct Item<'a> {
    net: Option<&'a str>,
    shape: &'a Shape,
    /// The track or via it is, by ID.
    track: Option<Cow<'a, str>>,
    via: Option<Cow<'a, str>>,
    body: OnceCell<Body>,
    core: OnceCell<Body>,
}

impl Item<'_> {
    fn body(&self) -> &Body {
        self.body
            .get_or_init(|| Body::of_shape(self.shape, &BodyOptions::default()))
    }

    /// A track's centreline; anything else's copper.
    fn core(&self) -> &Body {
        match self.track {
            Some(_) => self.core.get_or_init(|| {
                let path: Vec<Edge> = strokes(self.shape).copied().collect();
                centreline(&path)
            }),
            None => self.body(),
        }
    }
}

/// The edges a shape's strokes draw, read in place.
fn strokes(shape: &Shape) -> impl Iterator<Item = &Edge> {
    (shape.parts.iter())
        .filter_map(|p| match &p.piece {
            Piece::Stroke(s) => Some(s.path.iter()),
            _ => None,
        })
        .flatten()
}

/// What [`TrackInfo::ends`] keeps, worked out.
pub(super) fn ends_of(t: &TrackInfo) -> Option<([Point; 2], i64)> {
    let ends = [
        strokes(&t.shape).next()?.start(),
        strokes(&t.shape).last()?.end(),
    ];
    // A closed loop holds itself.
    (ends[0] != ends[1]).then(|| (ends, strokes(&t.shape).map(length).sum()))
}

fn centreline(path: &[Edge]) -> Body {
    Body::of_shape(
        &Shape {
            parts: vec![Part {
                polarity: Polarity::Positive,
                piece: Piece::Stroke(Stroke {
                    path: path.to_vec(),
                    pen: Pen::Round(0),
                }),
            }],
            ..Shape::default()
        },
        &BodyOptions::default(),
    )
}

fn yes(v: Verdict) -> bool {
    v != Verdict::No
}

/// Every layer's copper, indexed by box.
struct Index<'a> {
    items: Vec<Vec<Item<'a>>>,
    boxes: Vec<Vec<Option<Rect>>>,
    grids: Vec<Grid>,
}

impl<'a> Index<'a> {
    /// The board's copper by layer; with `region`, only the copper whose
    /// box meets one of its boxes, all a query inside them can see (an
    /// edit's live check asks about a few places, not the whole board:
    /// ryueda 16.D's bars).
    fn of(s: &'a BoardShapes, region: Option<&[Rect]>) -> Index<'a> {
        let n = s.n();
        let mut items: Vec<Vec<Item>> = (0..n).map(|_| Vec::new()).collect();
        let mut boxes: Vec<Vec<Option<Rect>>> = (0..n).map(|_| Vec::new()).collect();
        // Each item's box is tested as it is met, so copper outside the
        // region is never stored (the same items, in the same order).
        let g = region.map(|r| Grid::of(r.iter().copied()));
        // The region's own box first: most items lie outside it, and are
        // left without asking the grid (which allocates).
        let hull = region.and_then(|r| r.iter().copied().reduce(|a, b| a.union(b)));
        let meets = |r: &Rect, b: &Rect| {
            r.min.x <= b.max.x && b.min.x <= r.max.x && r.min.y <= b.max.y && b.min.y <= r.max.y
        };
        let keep = |b: Option<Rect>| match (region, &g) {
            (Some(region), Some(g)) => b.is_some_and(|b| {
                hull.is_some_and(|h| meets(&h, &b))
                    && g.near(&b).into_iter().any(|i| meets(&region[i], &b))
            }),
            _ => true,
        };
        let mut push = |l: usize, net, shape: &'a Shape, track, via| {
            let b = shape.bounds();
            if keep(b) {
                items[l].push(Item {
                    net,
                    shape,
                    track,
                    via,
                    body: OnceCell::new(),
                    core: OnceCell::new(),
                });
                boxes[l].push(b);
            }
        };
        for l in 0..n {
            for p in &s.pads {
                if let Some(c) = p.copper_on(l, n) {
                    push(l, p.net.as_deref(), c, None, None);
                }
            }
            for v in &s.vias {
                if let Some(c) = v.copper_on(l, n) {
                    push(l, Some(v.net.as_str()), c, None, Some(v.id.as_str().into()));
                }
            }
        }
        for p in &s.pours {
            if p.layer < n {
                for r in &p.regions {
                    push(p.layer, Some(p.net.as_str()), r, None, None);
                }
            }
        }
        for gr in s.copper_graphics.iter().filter(|g| g.layer < n) {
            push(gr.layer, None, &gr.shape, None, None);
        }
        for t in &s.tracks {
            if let Some(l) = t.layer.index(n) {
                push(
                    l,
                    Some(t.net.as_str()),
                    &t.shape,
                    Some(t.id.as_str().into()),
                    None,
                );
            }
        }
        Index::over(items, boxes)
    }

    /// The copper meeting `region`, found by the connectivity's own index
    /// (#2192): an edit's check asks about a few places, and testing every
    /// object of a big board was three quarters of the rule. At least what
    /// [`Index::of`] holds for the region that a query inside it can see,
    /// in another order, which no answer depends on.
    fn within(n: usize, copper: &'a Copper<Key>, region: &[Rect]) -> Index<'a> {
        let mut items: Vec<Vec<Item>> = (0..n).map(|_| Vec::new()).collect();
        let mut boxes: Vec<Vec<Option<Rect>>> = (0..n).map(|_| Vec::new()).collect();
        for l in 0..n {
            // A little past each box: a body may stand off its shape.
            let found: BTreeSet<Key> = (region.iter())
                .flat_map(|b| copper.bodies().in_box(l, &grown(b, 1_000)))
                .collect();
            for k in &found {
                let Some(it) = copper.item(k) else {
                    continue;
                };
                let (track, via) = match k {
                    Key::Track(id) => (Some(Cow::Owned(id.clone())), None),
                    Key::Via(id, _) => (None, Some(Cow::Owned(id.clone()))),
                    _ => (None, None),
                };
                items[l].push(Item {
                    net: it.net.as_deref(),
                    shape: &it.shape,
                    track,
                    via,
                    body: OnceCell::new(),
                    core: OnceCell::new(),
                });
                boxes[l].push(it.shape.bounds());
            }
        }
        Index::over(items, boxes)
    }

    fn over(items: Vec<Vec<Item<'a>>>, boxes: Vec<Vec<Option<Rect>>>) -> Index<'a> {
        let grids = boxes
            .iter()
            .map(|on| {
                Grid::of(
                    on.iter()
                        .map(|b| b.unwrap_or(Rect::of_point(Point::new(0, 0)))),
                )
            })
            .collect();
        Index {
            items,
            boxes,
            grids,
        }
    }

    /// The copper on layer `l` whose box may meet `r`.
    fn near(&self, l: usize, r: &Rect) -> impl Iterator<Item = &Item<'a>> {
        self.grids[l]
            .near(r)
            .into_iter()
            .filter(move |&i| self.boxes[l][i].is_some())
            .map(move |i| &self.items[l][i])
    }
}

/// The open ends of the board's tracks, judged only where `scope`'s edit
/// may have changed them ([`Scope::judges`], reaching the stub and the
/// track's half width). Ordered by track id, then by point.
pub fn open_ends(s: &BoardShapes, board: &str, scope: &Scope) -> Vec<OpenEnd> {
    let wanted = wanted_ends(s, board, scope);
    if wanted.is_empty() {
        return Vec::new();
    }
    let ix = Index::of(s, region(scope, wanted_boxes(s, &wanted)).as_deref());
    judge_ends(s, board, scope, wanted, &ix)
}

/// A track to judge the ends of: its index, layer, two ends and path.
type Wanted = (usize, usize, [Point; 2], Vec<Edge>);

/// The tracks whose ends an edit may have changed, by id: before
/// anything is built, so a live check far from every track costs nothing.
fn wanted_ends(s: &BoardShapes, board: &str, scope: &Scope) -> Vec<Wanted> {
    let n = s.n();
    let mut wanted: Vec<Wanted> = Vec::new();
    // The dirty tracks' IDs, read once: a track is asked by ID, not by a
    // reference made for every track (`Scope::reference`; a track's has
    // no `#`).
    let track = format!("{board}:track/");
    let dirty: std::collections::BTreeSet<&str> = match scope {
        Scope::All => Default::default(),
        Scope::Dirty(d) => d
            .refs
            .iter()
            .filter_map(|r| r.strip_prefix(track.as_str()))
            .collect(),
    };
    for k in 0..s.tracks.len() {
        let t = &s.tracks[k];
        let Some(l) = t.layer.index(n) else { continue };
        let Some((ends, whole)) = t.ends() else {
            continue;
        };
        // The stub is at most the whole track: an end farther from every
        // mark than that, its track clean, stands as it was.
        // (`Scope::judges`, its reference named only when no end is near.)
        let wanted_here = match scope {
            Scope::All => true,
            Scope::Dirty(_) => {
                ends.iter()
                    .any(|&at| scope.near(at, whole + t.width_nm / 2))
                    || dirty.contains(t.id.as_str())
            }
        };
        if wanted_here {
            wanted.push((k, l, ends, edges(t)));
        }
    }
    // In id order (the findings' order): only the wanted are sorted.
    wanted.sort_by_cached_key(|w| s.tracks[w.0].id.to_string());
    wanted
}

/// The boxes `judge_ends` asks the index about: each wanted track's,
/// grown by one.
fn wanted_boxes(s: &BoardShapes, wanted: &[Wanted]) -> Vec<Rect> {
    wanted
        .iter()
        .filter_map(|(k, ..)| s.tracks[*k].shape.bounds().map(|b| grown(&b, 1)))
        .collect()
}

/// An index's region: the boxes in an edit's check, the whole board in a
/// whole one.
fn region(scope: &Scope, boxes: Vec<Rect>) -> Option<Vec<Rect>> {
    match scope {
        Scope::All => None,
        Scope::Dirty(_) => Some(boxes),
    }
}

/// The wanted tracks' open ends, against an index holding at least the
/// copper meeting [`wanted_boxes`]. Ordered by track id, then by point.
fn judge_ends(
    s: &BoardShapes,
    board: &str,
    scope: &Scope,
    wanted: Vec<Wanted>,
    ix: &Index,
) -> Vec<OpenEnd> {
    let mut out = Vec::new();
    for (k, l, ends, path) in wanted {
        let t = &s.tracks[k];
        let half = t.width_nm / 2;
        // What else lies near the track: any net's copper holds an end
        // (another net's is a short, net_short's to say, not a stub);
        // its own net's measures the stub.
        let Some(tb) = t.shape.bounds() else { continue };
        let around: Vec<&Item> = ix
            .near(l, &grown(&tb, 1))
            .filter(|i| i.track.as_deref() != Some(t.id.as_str()))
            .collect();
        let near: Vec<&Item> = around
            .iter()
            .copied()
            .filter(|i| i.net.is_none_or(|net| net == t.net))
            .collect();
        let mut found: Vec<OpenEnd> = Vec::new();
        for (e, at) in ends.into_iter().enumerate() {
            let pin = Rect::of_point(at);
            let held = around.iter().any(|i| {
                i.shape
                    .bounds()
                    .is_some_and(|b| grown(&b, 1).contains(pin.min))
                    && yes(measure::contains(i.body(), at))
            });
            if held {
                continue;
            }
            let walk: Vec<Edge> = if e == 0 {
                path.clone()
            } else {
                path.iter().rev().map(Edge::reversed).collect()
            };
            let own = Body::of_shape(&t.shape, &BodyOptions::default());
            let stub = near
                .iter()
                .filter(|i| yes(measure::touches(i.body(), &own)))
                .filter_map(|i| {
                    first_touch(&walk, i.core()).or_else(|| first_touch(&walk, i.body()))
                })
                .min()
                .unwrap_or_else(|| walk.iter().map(length).sum());
            if !scope.judges(&[format!("{board}:track/{}", t.id)], at, stub + half) {
                continue;
            }
            found.push(OpenEnd {
                track: t.id.to_string(),
                net: t.net.clone(),
                layer: l,
                at,
                last: e == 1,
                stub_nm: stub,
                half_nm: half,
            });
        }
        found.sort_by_key(|o| (o.at.x, o.at.y));
        out.extend(found);
    }
    out
}

/// The board's antennae (ryueda 16.D): each open track end, its stub
/// from the end to its last junction, and each via only one layer's
/// copper of its net touches. Warnings; judged near `scope`'s edit, whose
/// copper `copper` finds.
pub fn antennae(s: &BoardShapes, copper: &Copper<Key>, board: &str, scope: &Scope) -> Vec<Finding> {
    let n = s.n();
    let ends = wanted_ends(s, board, scope);
    // Vias joined on one layer only: a stub through the board.
    // `Scope::judges` on each via's reference, its dirty IDs read once
    // rather than a reference made for every via (a via's has no `#`).
    let via_ref = format!("{board}:via/");
    let dirty_vias: std::collections::BTreeSet<&str> = match scope {
        Scope::All => Default::default(),
        Scope::Dirty(d) => d
            .refs
            .iter()
            .filter_map(|r| r.strip_prefix(via_ref.as_str()))
            .collect(),
    };
    let vias: Vec<usize> = (0..s.vias.len())
        .filter(|&k| {
            let v = &s.vias[k];
            v.to > v.from
                && match scope {
                    Scope::All => true,
                    Scope::Dirty(d) => {
                        d.near(v.at, v.diameter_nm / 2) || dirty_vias.contains(v.id.as_str())
                    }
                }
        })
        .collect();
    if ends.is_empty() && vias.is_empty() {
        return Vec::new();
    }
    // One index for both, holding the copper every query below can see:
    // each wanted track's box, and each wanted via's copper, grown by one.
    let mut boxes = wanted_boxes(s, &ends);
    boxes.extend(vias.iter().flat_map(|&k| {
        let v = &s.vias[k];
        (v.from..=v.to.min(n.saturating_sub(1)))
            .filter_map(move |l| v.copper_on(l, n)?.bounds().map(|b| grown(&b, 1)))
    }));
    match region(scope, boxes) {
        None => judge(s, board, scope, ends, vias, &Index::of(s, None)),
        Some(boxes) => {
            let ix = Index::within(n, copper, &boxes);
            let out = judge(s, board, scope, ends.clone(), vias.clone(), &ix);
            debug_assert_eq!(
                out,
                judge(s, board, scope, ends, vias, &Index::of(s, Some(&boxes))),
                "the copper's index isn't the board's"
            );
            out
        }
    }
}

/// [`antennae`]'s findings: the wanted tracks' open ends and the wanted
/// vias (by index) joined on one layer only.
fn judge(
    s: &BoardShapes,
    board: &str,
    scope: &Scope,
    ends: Vec<Wanted>,
    vias: Vec<usize>,
    ix: &Index,
) -> Vec<Finding> {
    let n = s.n();
    let names = super::stackup::names(n);
    let lname = |l: usize| {
        names
            .get(l)
            .map(|x| x.trim_start_matches("copper.").to_owned())
            .unwrap_or_default()
    };
    let mm = crate::textconv::mm;
    let mut out: Vec<Finding> = judge_ends(s, board, scope, ends, ix)
        .into_iter()
        .map(|e| {
            // Each end its own finding: the track, and which end.
            let me = format!("{board}:track/{}", e.track);
            let end = format!("{me}#{}", if e.last { "end" } else { "start" });
            finding(
                Code::CopperAntenna,
                Severity::Warning,
                board,
                vec![end],
                format!(
                    "{me}'s end at ({}, {}) on {} touches nothing: a stub {} long; remove it, \
                     or route it on to what it should reach",
                    mm(e.at.x),
                    mm(e.at.y),
                    lname(e.layer),
                    mm(e.stub_nm)
                ),
                json!({"net": e.net, "layer": lname(e.layer), "at": [e.at.x, e.at.y],
                       "length_nm": e.stub_nm, "reach_nm": e.stub_nm + e.half_nm}),
            )
        })
        .collect();
    let opts = BodyOptions::default();
    let mut order = vias;
    order.sort_by_key(|&k| s.vias[k].id.to_string());
    for k in order {
        let v = &s.vias[k];
        let joined: Vec<usize> = (v.from..=v.to.min(n.saturating_sub(1)))
            .filter(|&l| {
                let Some(c) = v.copper_on(l, n) else {
                    return false;
                };
                let (Some(b), body) = (c.bounds(), Body::of_shape(c, &opts)) else {
                    return false;
                };
                ix.near(l, &grown(&b, 1)).any(|i| {
                    i.via.as_deref() != Some(v.id.as_str())
                        && i.net.is_none_or(|net| net == v.net)
                        && yes(measure::touches(i.body(), &body))
                })
            })
            .collect();
        if let [l] = joined[..] {
            let me = format!("{board}:via/{}", v.id);
            out.push(finding(
                Code::CopperAntenna,
                Severity::Warning,
                board,
                vec![me.clone()],
                format!(
                    "{me} at ({}, {}) joins its net only on {}: a stub through the board; \
                     remove it, or connect it on another layer",
                    mm(v.at.x),
                    mm(v.at.y),
                    lname(l)
                ),
                json!({"net": v.net, "layer": lname(l), "at": [v.at.x, v.at.y],
                       "via": v.id.to_string(), "reach_nm": v.diameter_nm / 2}),
            ));
        }
    }
    out
}

/// An edge's length, to the nanometre.
fn length(e: &Edge) -> i64 {
    match e {
        Edge::Segment(g) => {
            let (dx, dy) = ((g.b.x - g.a.x) as f64, (g.b.y - g.a.y) as f64);
            ryu_math::sqrt(dx * dx + dy * dy).round() as i64
        }
        Edge::Arc(a) => (a.radius() * a.sweep()).round() as i64,
    }
}

/// The first `d` of the edge, as a centreline.
fn prefix(e: &Edge, d: i64, len: i64) -> Body {
    if d <= 0 || len <= 0 {
        return Body::point(e.start());
    }
    if d >= len {
        return centreline(std::slice::from_ref(e));
    }
    let f = d as f64 / len as f64;
    match e {
        Edge::Segment(g) => {
            let p = Point::new(
                g.a.x + ((g.b.x - g.a.x) as f64 * f).round() as i64,
                g.a.y + ((g.b.y - g.a.y) as f64 * f).round() as i64,
            );
            Body::stroke(g.a, p, 0)
        }
        Edge::Arc(a) => {
            let (sx, sy) = (
                (a.start.x - a.centre.x) as f64,
                (a.start.y - a.centre.y) as f64,
            );
            let turn = a.sweep() * f * if a.dir == Dir::Ccw { 1.0 } else { -1.0 };
            let (sn, cs) = ryu_math::sin_cos(turn);
            let p = Point::new(
                a.centre.x + (sx * cs - sy * sn).round() as i64,
                a.centre.y + (sx * sn + sy * cs).round() as i64,
            );
            if p == a.start {
                return Body::point(a.start);
            }
            centreline(&[Edge::Arc(Arc { end: p, ..*a })])
        }
    }
}

/// How far along `walk` its centreline first meets `target`, to the
/// nanometre; `None` when it never does. An uncertain meeting counts.
fn first_touch(walk: &[Edge], target: &Body) -> Option<i64> {
    let mut before = 0;
    for e in walk {
        let len = length(e);
        if yes(measure::touches(
            &centreline(std::slice::from_ref(e)),
            target,
        )) {
            if yes(measure::touches(&prefix(e, 0, len), target)) {
                return Some(before);
            }
            // The least d whose prefix meets it: a longer prefix holds a
            // shorter, so the meeting is monotone in d.
            let (mut lo, mut hi) = (0, len);
            while hi - lo > 1 {
                let mid = lo + (hi - lo) / 2;
                if yes(measure::touches(&prefix(e, mid, len), target)) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            return Some(before + hi);
        }
        before += len;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::testing::*;

    #[test]
    fn an_end_is_open_unless_its_nets_copper_holds_it() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (2 * MM, 5 * MM), (MM, MM), Some("a"))
            .track(
                "t1",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(2 * MM, 5 * MM), (8 * MM, 5 * MM)],
            )
            .track(
                "t2",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(8 * MM, 5 * MM), (8 * MM, 8 * MM)],
            )
            .track(
                "t3",
                "b",
                CopperLayer::Top,
                200 * UM,
                &[(12 * MM, 5 * MM), (14 * MM, 5 * MM)],
            );
        s.id = "b".into();
        let open = open_ends(&s, "b", &Scope::All);
        // t1's start is in r1/1 and its end meets t2; t2's far end and both
        // of t3's ends are open.
        let got: Vec<(String, [i64; 2])> = open
            .iter()
            .map(|e| (e.track.clone(), [e.at.x, e.at.y]))
            .collect();
        assert_eq!(
            got,
            vec![
                ("t2".into(), [8 * MM, 8 * MM]),
                ("t3".into(), [12 * MM, 5 * MM]),
                ("t3".into(), [14 * MM, 5 * MM]),
            ]
        );
        // t2's stub runs from its open end to the junction with t1: 3 mm.
        assert_eq!(open[0].stub_nm, 3 * MM);
    }
}
