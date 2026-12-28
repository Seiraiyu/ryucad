//! Copper narrower than the least (ryueda 16.D's `copper_sliver`).
//!
//! The opening of a union holds the union of its parts' openings, so
//! whatever the opening by the least width takes from a net's merged
//! copper, it takes from some part. A track at least the least wide, a
//! via, a pad no side of which is under it, or a pour's fill (opened at
//! its own least width) loses only its corners' remnants, each within a
//! box half the least across. So slivers lie at the other parts: tracks
//! and pads under the least, and copper graphics. Each such part is
//! judged in a window round it, holding all its net's copper there; a
//! piece is its finding where it lies inside the window by the least and
//! meets the part's box. That makes each answer depend only on the copper
//! within the least of the piece and on the parts beside it, so a live
//! check judges again exactly what an edit's marks reach
//! ([`Scope::judges`]).

use super::drc::{Finding, Scope, finding};
use super::grid::{Grid, grown};
use super::rules::{On, Rules};
use super::shapes::BoardShapes;
use crate::error::Code;
use crate::fault::Severity;
use crate::query::Kind;
use ryu_board::geom::{Point, Rect};
use ryu_board::shape::Shape;
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use ryu_copper::poly::{self, Polygons, flatten_shape, merge_layer};
use serde_json::json;
use std::collections::BTreeMap;

/// A width within this of the least isn't under it: the flattening's
/// bounds and the search's 1 µm step.
const SLACK: i64 = 2_000;

/// A part of a net's copper on one layer.
struct Part<'a> {
    net: &'a str,
    kind: Kind,
    /// The part it is of, a pad's or a graphic's.
    occ: Option<&'a str>,
    reference: String,
    copper: Copper<'a>,
    bounds: Rect,
    /// The narrowest it is across, where it is a simple part: a track's
    /// width, a pad's shorter side, a via's diameter. `None` for a
    /// graphic, which may be any shape.
    across: Option<i64>,
}

enum Copper<'a> {
    Shape(&'a Shape),
    Fill(&'a poly::Polygon, i64),
}

impl Part<'_> {
    fn polygons(&self) -> Polygons {
        match &self.copper {
            Copper::Shape(s) => merge_layer(&flatten_shape(s, &ryu_copper::fill::opts()), &[]),
            Copper::Fill(p, bound) => Polygons {
                polygons: vec![(*p).clone()],
                bound: *bound,
            },
        }
    }

    fn holds(&self, at: Point) -> bool {
        match &self.copper {
            Copper::Shape(s) => {
                measure::contains(&Body::of_shape(s, &BodyOptions::default()), at) != Verdict::No
            }
            Copper::Fill(p, bound) => p.holds(at, *bound) != Verdict::No,
        }
    }
}

/// The square from `b`'s corners.
fn square(b: &Rect) -> Polygons {
    let ring = vec![
        b.min,
        Point::new(b.max.x, b.min.y),
        b.max,
        Point::new(b.min.x, b.max.y),
    ];
    poly::simplify(&poly::Rings::new(vec![ring], 0), poly::FillRule::NonZero)
}

fn inside(a: &Rect, b: &Rect) -> bool {
    b.min.x <= a.min.x && b.min.y <= a.min.y && a.max.x <= b.max.x && a.max.y <= b.max.y
}

fn meets(a: &Rect, b: &Rect) -> bool {
    a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y
}

fn half_diagonal(b: &Rect) -> i64 {
    let (w, h) = ((b.max.x - b.min.x) as f64, (b.max.y - b.min.y) as f64);
    ryu_math::sqrt(w * w + h * h).ceil() as i64 / 2 + 1
}

/// How far the farthest corner of `b` is from `at`.
fn farthest(b: &Rect, at: Point) -> i64 {
    let (w, h) = (
        (at.x - b.min.x).max(b.max.x - at.x) as f64,
        (at.y - b.min.y).max(b.max.y - at.y) as f64,
    );
    ryu_math::sqrt(w * w + h * h).ceil() as i64
}

/// The board's slivers: copper of a net on a layer narrower than its
/// `copper_sliver_min` (ryueda 16.D, Q2184: the preset's least track
/// width by default; 0 is off). Warnings, judged where `scope`'s edit
/// reaches them.
pub fn slivers<'s>(s: &'s BoardShapes, board: &str, rules: &Rules, scope: &Scope) -> Vec<Finding> {
    let n = s.n();
    let names = super::stackup::names(n);
    let lname = |l: usize| {
        names
            .get(l)
            .map(|x| x.trim_start_matches("copper.").to_owned())
            .unwrap_or_default()
    };
    // Each net's least, asked once. A scoped rule's is each object's own
    // (ryueda 27.A): then any copper under the largest is looked at.
    let scoped = rules.scoped_sets(|x| x.copper_sliver_min_nm.is_some());
    let mut leasts: BTreeMap<&'s str, i64> = BTreeMap::new();
    // No least is above this: copper as wide is never narrow, and isn't
    // looked up by net.
    let most = rules.copper_sliver_min_max();
    let mut narrow = |net: &'s str, across: Option<i64>| -> bool {
        if across.is_some_and(|a| a >= most - SLACK) {
            return false;
        }
        if scoped {
            return most > 0;
        }
        let r = *leasts.entry(net).or_insert_with(|| {
            rules
                .copper_sliver_min_of(&rules.subject_net(Some(net)))
                .value
        });
        r > 0 && across.is_none_or(|a| a < r - SLACK)
    };
    // Only a part narrower than its least is judged below, so a layer
    // with none builds nothing: the same findings, and an edit's check on
    // a board of wide copper costs next to nothing (ryueda 16.D's bars).
    let mut judged = vec![false; n];
    for (l, j) in judged.iter_mut().enumerate() {
        // The cheap test first: a pad's width is its size's.
        *j = s.pads.iter().any(|p| {
            p.net.as_deref().is_some_and(|net| {
                narrow(net, Some(p.size[0].min(p.size[1])))
                    && p.copper_on(l, n).and_then(|c| c.bounds()).is_some()
            })
        }) || s.vias.iter().any(|v| {
            v.copper_on(l, n)
                .and_then(|c| c.bounds())
                .is_some_and(|b| narrow(v.net.as_str(), Some(b.max.x - b.min.x)))
        });
    }
    for t in &s.tracks {
        if let Some(l) = t.layer.index(n)
            && !judged[l]
            && narrow(t.net.as_str(), Some(t.width_nm))
            && t.shape.bounds().is_some()
        {
            judged[l] = true;
        }
    }
    // A graphic has no width of its own (`across: None`): any layer with
    // one is judged. A board drawing is on no net, so never a part here.
    for g in s.copper_graphics.iter().filter(|g| g.layer < n) {
        judged[g.layer] |= g.occurrence().is_some();
    }
    // Every judged layer's parts.
    let mut parts: Vec<Vec<Part>> = (0..n).map(|_| Vec::new()).collect();
    for (l, at) in parts.iter_mut().enumerate() {
        if !judged[l] {
            continue;
        }
        for p in &s.pads {
            let (Some(net), Some(c)) = (p.net.as_deref(), p.copper_on(l, n)) else {
                continue;
            };
            if let Some(b) = c.bounds() {
                at.push(Part {
                    net,
                    kind: if p.inner || (p.top && p.bottom) {
                        Kind::ThPad
                    } else {
                        Kind::SmdPad
                    },
                    occ: Some(&p.occurrence),
                    reference: p.reference.clone(),
                    copper: Copper::Shape(c),
                    bounds: b,
                    across: Some(p.size[0].min(p.size[1])),
                });
            }
        }
        for v in &s.vias {
            if let Some(c) = v.copper_on(l, n)
                && let Some(b) = c.bounds()
            {
                at.push(Part {
                    net: v.net.as_str(),
                    kind: Kind::Via,
                    occ: None,
                    reference: format!("{board}:via/{}", v.id),
                    copper: Copper::Shape(c),
                    bounds: b,
                    across: Some(b.max.x - b.min.x),
                });
            }
        }
    }
    for t in &s.tracks {
        if let (Some(l), Some(b)) = (t.layer.index(n), t.shape.bounds())
            && judged[l]
        {
            parts[l].push(Part {
                net: t.net.as_str(),
                kind: Kind::Track,
                occ: None,
                reference: format!("{board}:track/{}", t.id),
                copper: Copper::Shape(&t.shape),
                bounds: b,
                across: Some(t.width_nm),
            });
        }
    }
    for f in s.pours.iter().filter(|f| f.layer < n && judged[f.layer]) {
        for (k, p) in f.polygons.polygons.iter().enumerate() {
            parts[f.layer].push(Part {
                net: f.net.as_str(),
                kind: if f.whole { Kind::Plane } else { Kind::Pour },
                occ: None,
                reference: format!("{board}:pour/{}#{k}", f.id),
                copper: Copper::Fill(p, f.polygons.bound),
                bounds: p.bounds(),
                // A fill is opened at its own least width.
                across: Some(i64::MAX),
            });
        }
    }
    // A graphic is its part's: the net of the first of that part's pads
    // on its layer it touches.
    for g in s.copper_graphics.iter().filter(|g| g.layer < n) {
        let (Some(b), Some(occ)) = (g.shape.bounds(), g.occurrence()) else {
            continue;
        };
        let body = Body::of_shape(&g.shape, &BodyOptions::default());
        let net = s.pads.iter().find_map(|p| {
            let c = p.copper_on(g.layer, n)?;
            (p.occurrence == occ
                && measure::touches(&Body::of_shape(c, &BodyOptions::default()), &body)
                    != Verdict::No)
                .then_some(p.net.as_deref())
                .flatten()
        });
        if let Some(net) = net {
            parts[g.layer].push(Part {
                net,
                kind: Kind::Graphic,
                occ: Some(occ),
                reference: g.reference.clone(),
                copper: Copper::Shape(&g.shape),
                bounds: b,
                across: None,
            });
        }
    }
    let mut found: BTreeMap<(usize, String, (i64, i64)), Finding> = BTreeMap::new();
    for (l, on) in parts.iter().enumerate() {
        let grid = Grid::of(on.iter().map(|p| p.bounds));
        let layer = lname(l);
        for x in on {
            if x.across.is_some_and(|a| a >= most - SLACK) {
                continue;
            }
            let rule = rules.copper_sliver_min_of(&rules.subject_object(
                Some(x.net),
                x.kind,
                On::One(&layer),
                x.occ,
                x.reference.split('#').next().unwrap_or(""),
            ));
            let r = rule.value;
            if r <= 0 || x.across.is_some_and(|a| a >= r - SLACK) {
                continue;
            }
            // The window: the part's box grown by twice the least and a
            // little, so a piece inside it by the least sees all the
            // copper that shapes it.
            let window = grown(&x.bounds, 2 * r + SLACK);
            let near: Vec<&Part> = grid
                .near(&window)
                .into_iter()
                .map(|i| &on[i])
                .filter(|p| p.net == x.net && meets(&p.bounds, &window))
                .collect();
            if let Scope::Dirty(_) = scope {
                // Judged again only where an edit may reach a piece of it.
                let h = half_diagonal(&window);
                let c = Point::new(
                    window.min.x / 2 + window.max.x / 2,
                    window.min.y / 2 + window.max.y / 2,
                );
                let refs: Vec<String> = near.iter().map(|p| p.reference.clone()).collect();
                if !scope.judges(&refs, c, 3 * h + r) {
                    continue;
                }
            }
            let copper = poly::intersection(
                &ryu_copper::fill::union_all(
                    &near.iter().map(|p| p.polygons()).collect::<Vec<_>>(),
                ),
                &square(&window),
            );
            let safe = grown(&window, -r);
            for piece in ryu_copper::fill::slivers(&copper, r) {
                if piece.width >= r - SLACK
                    || !inside(&piece.bounds, &safe)
                    || !meets(&piece.bounds, &x.bounds)
                {
                    continue;
                }
                let at = piece.at;
                let mut refs: Vec<String> = near
                    .iter()
                    .filter(|p| p.bounds.contains(at) && p.holds(at))
                    .map(|p| p.reference.clone())
                    .collect();
                if refs.is_empty() {
                    refs.push(x.reference.clone());
                }
                refs.sort();
                refs.dedup();
                // `at` is the narrowest place, which may be at an end: from
                // there to the piece's farthest corner.
                let reach = farthest(&piece.bounds, at) + r + 1;
                if !scope.judges(&refs, at, reach) {
                    continue;
                }
                let key = (l, x.net.to_owned(), (at.x, at.y));
                if found.contains_key(&key) {
                    continue;
                }
                let mm = crate::textconv::mm;
                found.insert(
                    key,
                    finding(
                        Code::CopperSliver,
                        Severity::Warning,
                        board,
                        refs,
                        format!(
                            "{}'s copper on {layer} narrows to {} at ({}, {}), under the {} \
                             least ({}): widen it or take it away",
                            x.net,
                            mm(piece.width),
                            mm(at.x),
                            mm(at.y),
                            mm(r),
                            rule.source
                        ),
                        json!({"net": x.net, "layer": layer, "at": [at.x, at.y],
                               "width_nm": piece.width, "rule_nm": r,
                               "rule": rule.source, "rule_kind": "copper_sliver_min",
                               "reach_nm": reach}),
                    ),
                );
            }
        }
    }
    found.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::testing::*;

    fn rules() -> Rules {
        Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_2L),
            None,
            Default::default(),
        )
    }

    #[test]
    fn a_narrow_copper_graphic_is_a_sliver_and_a_track_at_the_least_isnt() {
        let mut s = board(20 * MM, 10 * MM);
        // A pad with an 80 µm copper finger drawn off it (its part's
        // graphic), and a track at the preset's least width.
        let least = crate::board::preset::JLC_2L.track_width_min_nm;
        s.smd("r1", "1", (5 * MM, 5 * MM), (MM, MM), Some("a"))
            .copper_graphic("r1", "g1", 0, (6_500_000, 5 * MM), (2 * MM, 80 * UM))
            .track(
                "t1",
                "b",
                CopperLayer::Top,
                least,
                &[(10 * MM, 5 * MM), (15 * MM, 5 * MM)],
            );
        s.id = "b".into();
        let f = slivers(&s, "b", &rules(), &Scope::All);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::CopperSliver);
        assert_eq!(f[0].details["net"], "a");
        let w = f[0].details["width_nm"].as_i64().unwrap();
        assert!((78_000..=80_000).contains(&w), "{:?}", f[0]);
        assert_eq!(f[0].refs, vec!["b:r1#graphic/g1".to_owned()]);
    }
}
