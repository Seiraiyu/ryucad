//! Track ends and what touches them (ryueda 16.D's antennae).
//!
//! An end is held when other copper of its track's net covers its point
//! on its layer: a pad, a via, a pour's fill, another track (a tee onto a
//! track's side too), or a copper graphic (graphics carry no net, so any
//! one holds). An uncertain cover counts as held, so no end is guessed
//! open. A track's stub runs from an open end along its centreline to
//! the first point anything else of its net meets: another track's
//! centreline, or the copper of anything else.

use super::drc::Scope;
use super::grid::{Grid, grown};
use super::pairs::edges;
use super::shapes::BoardShapes;
use ryu_board::geom::{Arc, Dir, Edge, Pen, Point, Rect, Stroke};
use ryu_board::model::Polarity;
use ryu_board::shape::{Part, Piece, Shape};
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use std::cell::OnceCell;

/// A track end no copper of its net holds but its own track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenEnd {
    pub track: String,
    pub net: String,
    pub layer: usize,
    pub at: Point,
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
    track: Option<usize>,
    body: OnceCell<Body>,
    core: OnceCell<Body>,
}

impl Item<'_> {
    fn body(&self) -> &Body {
        self.body
            .get_or_init(|| Body::of_shape(self.shape, &BodyOptions::default()))
    }

    /// A track's centreline; anything else's copper.
    fn core(&self, s: &BoardShapes) -> &Body {
        match self.track {
            Some(k) => self.core.get_or_init(|| centreline(&edges(&s.tracks[k]))),
            None => self.body(),
        }
    }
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

/// The open ends of the board's tracks, judged only near `scope`'s edit.
/// Ordered by track id, then by point.
pub fn open_ends(s: &BoardShapes, scope: &Scope) -> Vec<OpenEnd> {
    let n = s.n();
    let mut order: Vec<usize> = (0..s.tracks.len()).collect();
    order.sort_by_key(|&k| s.tracks[k].id.to_string());
    // The ends to judge, before anything is built: a live check far from
    // every track costs nothing.
    let mut wanted: Vec<(usize, usize, [Point; 2], Vec<Edge>)> = Vec::new();
    for &k in &order {
        let t = &s.tracks[k];
        let Some(l) = t.layer.index(n) else { continue };
        let path = edges(t);
        let (Some(first), Some(last)) = (path.first(), path.last()) else {
            continue;
        };
        let ends = [first.start(), last.end()];
        // A closed loop holds itself.
        if ends[0] == ends[1] {
            continue;
        }
        if ends.iter().any(|&at| scope.near(at, t.width_nm / 2)) {
            wanted.push((k, l, ends, path));
        }
    }
    if wanted.is_empty() {
        return Vec::new();
    }
    // Every layer's copper, indexed by box.
    let mut items: Vec<Vec<Item>> = (0..n).map(|_| Vec::new()).collect();
    let item = |net, shape, track| Item {
        net,
        shape,
        track,
        body: OnceCell::new(),
        core: OnceCell::new(),
    };
    for l in 0..n {
        for p in &s.pads {
            if let Some(c) = p.copper_on(l, n) {
                items[l].push(item(p.net.as_deref(), c, None));
            }
        }
        for v in &s.vias {
            if let Some(c) = v.copper_on(l, n) {
                items[l].push(item(Some(v.net.as_str()), c, None));
            }
        }
    }
    for p in &s.pours {
        if p.layer < n {
            for r in &p.regions {
                items[p.layer].push(item(Some(p.net.as_str()), r, None));
            }
        }
    }
    for g in s.copper_graphics.iter().filter(|g| g.layer < n) {
        items[g.layer].push(item(None, &g.shape, None));
    }
    for (k, t) in s.tracks.iter().enumerate() {
        if let Some(l) = t.layer.index(n) {
            items[l].push(item(Some(t.net.as_str()), &t.shape, Some(k)));
        }
    }
    let boxes: Vec<Vec<Option<Rect>>> = items
        .iter()
        .map(|on| on.iter().map(|i| i.shape.bounds()).collect())
        .collect();
    let grids: Vec<Grid> = boxes
        .iter()
        .map(|on| {
            Grid::of(
                on.iter()
                    .map(|b| b.unwrap_or(Rect::of_point(Point::new(0, 0)))),
            )
        })
        .collect();
    let mut out = Vec::new();
    for (k, l, ends, path) in wanted {
        let t = &s.tracks[k];
        let half = t.width_nm / 2;
        // What else of its net lies near the track.
        let Some(tb) = t.shape.bounds() else { continue };
        let near: Vec<&Item> = grids[l]
            .near(&grown(&tb, 1))
            .into_iter()
            .filter(|&i| boxes[l][i].is_some())
            .map(|i| &items[l][i])
            .filter(|i| i.track != Some(k) && i.net.is_none_or(|net| net == t.net))
            .collect();
        let mut found: Vec<OpenEnd> = Vec::new();
        for (e, at) in ends.into_iter().enumerate() {
            if !scope.near(at, half) {
                continue;
            }
            let pin = Rect::of_point(at);
            let held = near.iter().any(|i| {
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
                    first_touch(&walk, i.core(s)).or_else(|| first_touch(&walk, i.body()))
                })
                .min()
                .unwrap_or_else(|| walk.iter().map(length).sum());
            found.push(OpenEnd {
                track: t.id.to_string(),
                net: t.net.clone(),
                layer: l,
                at,
                stub_nm: stub,
                half_nm: half,
            });
        }
        found.sort_by_key(|o| (o.at.x, o.at.y));
        out.extend(found);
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
        let open = open_ends(&s, &Scope::All);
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
