//! Copper under parts (ryueda 16.E, design 1360's DFA): a track or via of
//! a net a part has no pad on, on the part's side, under its courtyard.
//! `under_parts` says what it is: allowed, a warning (the default) or an
//! error, as the built-in `rule:ryueda-fine-pitch` makes it under parts
//! whose pads are closer than 0.8 mm.

use super::drc::{Finding, Scope, finding};
use super::grid::Grid;
use super::rules::Rules;
use super::shapes::BoardShapes;
use crate::error::Code;
use ryu_board::geom::{Edge, Point};
use ryu_board::shape::{Piece, Shape};
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

/// The pitch under which a part is fine-pitch (ryueda 16.E): 0.8 mm.
pub const FINE_PITCH_NM: i64 = 800_000;

/// How far an arc's chords may stray when a length is measured along it.
const CHORD_NM: i64 = 1_000;

/// The distance between two points, to the nanometre.
fn dist(a: Point, b: Point) -> i64 {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    ryu_math::sqrt(dx * dx + dy * dy).round() as i64
}

/// The least centre distance between two of a part's pads (ryueda 16.E).
pub fn pitch(pads: &[Point]) -> Option<i64> {
    let mut best: Option<i64> = None;
    for (i, a) in pads.iter().enumerate() {
        for b in &pads[i + 1..] {
            let d = dist(*a, *b);
            best = Some(best.map_or(d, |x| x.min(d)));
        }
    }
    best
}

/// A footprint's pitch: the least of its sides' (a through pad is on
/// both), `None` when no side has two pads.
pub fn footprint_pitch(f: &crate::footprint::Footprint) -> Option<i64> {
    let on = |side: &str| -> Vec<Point> {
        f.pads
            .values()
            .filter(|p| {
                p.layers
                    .iter()
                    .any(|l| l == "copper.all" || l == &format!("copper.{side}"))
            })
            .map(|p| Point::new(p.at[0], p.at[1]))
            .collect()
    };
    [pitch(&on("top")), pitch(&on("bottom"))]
        .into_iter()
        .flatten()
        .min()
}

/// A path's points: its segments' ends, an arc's chords within
/// [`CHORD_NM`].
fn points(path: &[Edge]) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::new();
    for e in path {
        let pts = match e {
            Edge::Segment(s) => vec![s.a, s.b],
            Edge::Arc(a) => measure::chords(a, CHORD_NM).0,
        };
        for p in pts {
            if out.last() != Some(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// A shape's regions' rings, flattened (outer and holes alike: inside is
/// odd crossings).
fn rings(shape: &Shape) -> Vec<Vec<Point>> {
    let mut out = Vec::new();
    for part in &shape.parts {
        if let Piece::Region(r) = &part.piece {
            for c in std::iter::once(&r.outer).chain(&r.holes) {
                out.push(points(c.edges()));
            }
        }
    }
    out
}

/// Whether a point lies inside the rings (even-odd).
fn inside(p: (f64, f64), rings: &[Vec<Point>]) -> bool {
    let mut odd = false;
    for r in rings {
        let n = r.len();
        for i in 0..n {
            let (a, b) = (r[i], r[(i + 1) % n]);
            let (ax, ay, bx, by) = (a.x as f64, a.y as f64, b.x as f64, b.y as f64);
            if (ay > p.1) != (by > p.1) {
                let x = ax + (p.1 - ay) * (bx - ax) / (by - ay);
                if p.0 < x {
                    odd = !odd;
                }
            }
        }
    }
    odd
}

/// The length of a polyline inside the rings, to the nanometre: each
/// segment cut where it crosses a ring's edge, the pieces whose middles
/// are inside summed.
pub fn length_inside(line: &[Point], rings: &[Vec<Point>]) -> i64 {
    let mut total = 0.0;
    for w in line.windows(2) {
        let (a, b) = (w[0], w[1]);
        let (ax, ay) = (a.x as f64, a.y as f64);
        let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
        let len = ryu_math::sqrt(dx * dx + dy * dy);
        if len == 0.0 {
            continue;
        }
        let mut ts = vec![0.0, 1.0];
        for r in rings {
            let n = r.len();
            for i in 0..n {
                let (c, d) = (r[i], r[(i + 1) % n]);
                let (cx, cy) = (c.x as f64, c.y as f64);
                let (ex, ey) = ((d.x - c.x) as f64, (d.y - c.y) as f64);
                let den = dx * ey - dy * ex;
                if den == 0.0 {
                    continue;
                }
                let t = ((cx - ax) * ey - (cy - ay) * ex) / den;
                let u = ((cx - ax) * dy - (cy - ay) * dx) / den;
                if (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u) {
                    ts.push(t);
                }
            }
        }
        ts.sort_by(f64::total_cmp);
        for p in ts.windows(2) {
            let m = (p[0] + p[1]) / 2.0;
            if p[1] > p[0] && inside((ax + m * dx, ay + m * dy), rings) {
                total += (p[1] - p[0]) * len;
            }
        }
    }
    total.round() as i64
}

/// A track's centreline: its strokes' paths, flattened.
fn centreline(shape: &Shape) -> Vec<Vec<Point>> {
    shape
        .parts
        .iter()
        .filter_map(|p| match &p.piece {
            Piece::Stroke(s) => Some(points(&s.path)),
            _ => None,
        })
        .collect()
}

/// `drc_under_part` (ryueda 16.E): each track and via of a net a part has
/// no pad on, on the part's outer layer, under its courtyard, at the
/// level `under_parts` resolves for the part and the net. A track's
/// finding gives the length of its centreline under the courtyard; a
/// via's says `via`. Each names the item and the part, so an edit of
/// either judges the pair again.
pub fn findings(s: &BoardShapes, rules: &Rules, board: &str, scope: Scope) -> Vec<Finding> {
    let n = s.n();
    let opts = BodyOptions::default();
    // Built only when a pair is judged: an edit's check of the scale
    // board judges a handful, and these walk every part and pad.
    let labels = std::cell::OnceCell::new();
    let mut out = Vec::new();
    // Each outer layer's tracks and vias' copper, indexed by place once,
    // so a courtyard asks only the items whose boxes meet its cells, in
    // their order (the scale board: thousands of courtyards, 40k tracks).
    struct Side<'a> {
        tracks: Vec<(usize, String)>,
        track_grid: Grid,
        vias: Vec<(usize, &'a Shape, String)>,
        via_grid: Grid,
    }
    // In an edit's check a pair is judged only when its part or its item
    // is dirty, and a part's items are those whose boxes meet its
    // courtyard's: so the only items worth indexing are the dirty ones
    // and those meeting a dirty part's courtyard (exact; the scale
    // board's live check indexed all 40k tracks for a handful).
    let dirty: Option<(Vec<ryu_board::geom::Rect>, BTreeSet<&str>, BTreeSet<&str>)> = match scope {
        Scope::All => None,
        Scope::Dirty(d) => {
            let boxes = s
                .courtyards
                .iter()
                .filter(|c| scope.reference(&c.owner))
                .filter_map(|c| c.shape.bounds())
                .collect();
            let ids = |kind: &str| -> BTreeSet<&str> {
                let pre = format!("{board}:{kind}/");
                d.refs
                    .iter()
                    .filter_map(|r| r.strip_prefix(pre.as_str()))
                    .collect()
            };
            Some((boxes, ids("track"), ids("via")))
        }
    };
    // Whether an item is worth indexing, its box computed only when the
    // answer needs it (a track write dirties no part: no box is asked).
    let wanted = |id: &str,
                  bounds: &dyn Fn() -> Option<ryu_board::geom::Rect>,
                  via: bool|
     -> Option<ryu_board::geom::Rect> {
        match &dirty {
            None => bounds(),
            Some((boxes, tracks, vias)) => {
                if (if via { vias } else { tracks }).contains(id) {
                    return bounds();
                }
                if boxes.is_empty() {
                    return None;
                }
                let b = bounds()?;
                boxes
                    .iter()
                    .any(|c| {
                        b.min.x <= c.max.x
                            && c.min.x <= b.max.x
                            && b.min.y <= c.max.y
                            && c.min.y <= b.max.y
                    })
                    .then_some(b)
            }
        }
    };
    let side = |layer: usize| -> Side<'_> {
        let tracks: Vec<(usize, String, ryu_board::geom::Rect)> = s
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.layer.index(n) == Some(layer))
            .filter_map(|(i, t)| {
                let b = wanted(t.id.as_str(), &|| t.shape.bounds(), false)?;
                Some((i, format!("{board}:track/{}", t.id), b))
            })
            .collect();
        let vias: Vec<(usize, &Shape, String, ryu_board::geom::Rect)> = s
            .vias
            .iter()
            .enumerate()
            .filter_map(|(i, v)| {
                let c = v.copper_on(layer, n)?;
                let b = wanted(v.id.as_str(), &|| c.bounds(), true)?;
                Some((i, c, format!("{board}:via/{}", v.id), b))
            })
            .collect();
        Side {
            track_grid: Grid::of(tracks.iter().map(|t| t.2)),
            tracks: tracks.into_iter().map(|(i, r, _)| (i, r)).collect(),
            via_grid: Grid::of(vias.iter().map(|v| v.3)),
            vias: vias.into_iter().map(|(i, c, r, _)| (i, c, r)).collect(),
        }
    };
    let sides: BTreeMap<usize, Side<'_>> = s
        .courtyards
        .iter()
        .map(|c| if c.bottom { n - 1 } else { 0 })
        .collect::<BTreeSet<usize>>()
        .into_iter()
        .map(|l| (l, side(l)))
        .collect();
    let nets_on = std::cell::OnceCell::new();
    let nets_on = || {
        nets_on.get_or_init(|| {
            let mut m: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
            for p in &s.pads {
                if let Some(net) = p.net.as_deref() {
                    m.entry(p.occurrence.as_str()).or_default().insert(net);
                }
            }
            m
        })
    };
    for c in &s.courtyards {
        let Some(cb) = c.shape.bounds() else {
            continue;
        };
        let layer = if c.bottom { n - 1 } else { 0 };
        let side = &sides[&layer];
        let (near_tracks, near_vias) = (side.track_grid.near(&cb), side.via_grid.near(&cb));
        if near_tracks.is_empty() && near_vias.is_empty() {
            continue;
        }
        let own = nets_on().get(c.occurrence.as_str());
        let foreign = |net: &str| !own.is_some_and(|o| o.contains(net));
        let near = |b: Option<ryu_board::geom::Rect>| {
            b.is_some_and(|b| {
                b.min.x <= cb.max.x
                    && cb.min.x <= b.max.x
                    && b.min.y <= cb.max.y
                    && cb.min.y <= b.max.y
            })
        };
        let mut ring: Option<Vec<Vec<Point>>> = None;
        let mut area: Option<Body> = None;
        let whole = scope.reference(&c.owner);
        for k in near_tracks {
            let (i, tref) = &side.tracks[k];
            let t = &s.tracks[*i];
            if !whole && !scope.reference(tref) {
                continue;
            }
            if !foreign(&t.net) || !near(t.shape.bounds()) {
                continue;
            }
            scope.judging();
            let r = ring.get_or_insert_with(|| rings(&c.shape));
            let len: i64 = centreline(&t.shape)
                .iter()
                .map(|l| length_inside(l, r))
                .sum();
            if len == 0 {
                continue;
            }
            let (level, src) = rules.under_parts_of(&rules.subject_under(
                &c.owner,
                &t.net,
                labels.get_or_init(|| rules.labels()),
                c.bottom,
            ));
            let Some(sev) = level.severity() else {
                continue;
            };
            out.push(finding(
                Code::DrcUnderPart,
                sev,
                board,
                vec![tref.clone(), c.owner.clone()],
                format!(
                    "{} runs {:.3} mm under {}, which has no pad on it",
                    t.net,
                    len as f64 / 1e6,
                    c.owner
                ),
                json!({"part": c.owner, "net": t.net, "length_nm": len, "rule": src}),
            ));
        }
        for k in near_vias {
            let (i, copper, vref) = &side.vias[k];
            let (v, copper) = (&s.vias[*i], *copper);
            if !whole && !scope.reference(vref) {
                continue;
            }
            if !foreign(&v.net) || !near(copper.bounds()) {
                continue;
            }
            scope.judging();
            let a = area.get_or_insert_with(|| Body::of_shape(&c.shape, &opts));
            if measure::touches(a, &Body::of_shape(copper, &opts)) == Verdict::No {
                continue;
            }
            let (level, src) = rules.under_parts_of(&rules.subject_under(
                &c.owner,
                &v.net,
                labels.get_or_init(|| rules.labels()),
                c.bottom,
            ));
            let Some(sev) = level.severity() else {
                continue;
            };
            out.push(finding(
                Code::DrcUnderPart,
                sev,
                board,
                vec![vref.clone(), c.owner.clone()],
                format!(
                    "a via of {} is under {}, which has no pad on it",
                    v.net, c.owner
                ),
                json!({"part": c.owner, "net": v.net, "length_nm": 0, "via": true, "rule": src}),
            ));
        }
    }
    out
}

/// The courtyards within `reach` of `at`, but the part `own`'s, on the outer
/// layers of `span` (ryueda 16.K): what a fanout's via keeps from under,
/// whether `under_parts` would find it there or its net is the part's too.
pub(crate) fn courts_beside(
    s: &BoardShapes,
    own: &str,
    span: &[usize],
    at: Point,
    reach: i64,
) -> Vec<Body> {
    (s.courtyards.iter())
        .filter(|c| c.occurrence != own && span.contains(&if c.bottom { s.n() - 1 } else { 0 }))
        .filter(|c| {
            c.shape.bounds().is_some_and(|b| {
                b.min.x <= at.x + reach
                    && at.x - reach <= b.max.x
                    && b.min.y <= at.y + reach
                    && at.y - reach <= b.max.y
            })
        })
        .map(|c| Body::of_shape(&c.shape, &BodyOptions::default()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::preset::JLC_2L;
    use crate::board::rules::{PartFacts, Rules};
    use crate::board::testing::{MM, UM, board};
    use crate::fault::Severity;
    use serde_json::json;

    fn rules_for(file: serde_json::Value, parts: &[(&str, &[&str])]) -> Rules {
        let mut r = Rules::from_parts(
            std::sync::Arc::new(JLC_2L),
            Some(serde_json::from_value(file).unwrap()),
            Default::default(),
        );
        for (p, classes) in parts {
            r.parts.insert(
                p.to_lowercase(),
                PartFacts {
                    refdes: Some((*p).into()),
                    classes: classes.iter().map(|c| (*c).to_owned()).collect(),
                    ..PartFacts::default()
                },
            );
        }
        r
    }

    #[test]
    fn a_foreign_track_under_a_part_is_a_warning_with_its_length() {
        let mut s = board(20 * MM, 10 * MM);
        s.courtyard("R1", (10 * MM, 5 * MM), (2200 * UM, 1200 * UM), false)
            .smd(
                "R1",
                "1",
                (9500 * UM, 5 * MM),
                (500 * UM, 600 * UM),
                Some("X"),
            )
            .track(
                "t1",
                "SIG",
                CopperLayer::Top,
                150 * UM,
                &[(7 * MM, 5 * MM), (13 * MM, 5 * MM)],
            );
        let rules = rules_for(json!({}), &[("R1", &[])]);
        let f = findings(&s, &rules, "b", Scope::All);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].code, Code::DrcUnderPart);
        assert_eq!(f[0].severity, Severity::Warning);
        assert_eq!(f[0].details["part"], "b:R1");
        assert_eq!(f[0].details["net"], "SIG");
        assert_eq!(
            f[0].details["length_nm"],
            2200 * UM,
            "the courtyard's width"
        );
        assert_eq!(f[0].details["rule"], "ryueda");
    }

    #[test]
    fn a_nets_own_part_and_the_other_side_are_not_found() {
        let mut s = board(20 * MM, 10 * MM);
        s.courtyard("R1", (10 * MM, 5 * MM), (2200 * UM, 1200 * UM), false)
            .smd(
                "R1",
                "1",
                (9500 * UM, 5 * MM),
                (500 * UM, 600 * UM),
                Some("SIG"),
            )
            .track(
                "t1",
                "SIG",
                CopperLayer::Top,
                150 * UM,
                &[(7 * MM, 5 * MM), (13 * MM, 5 * MM)],
            )
            .track(
                "t2",
                "Y",
                CopperLayer::Bottom,
                150 * UM,
                &[(7 * MM, 5 * MM), (13 * MM, 5 * MM)],
            );
        let rules = rules_for(json!({}), &[("R1", &[])]);
        assert!(findings(&s, &rules, "b", Scope::All).is_empty());
    }

    #[test]
    fn under_a_fine_pitch_part_is_an_error_by_the_built_in_rule() {
        let mut s = board(20 * MM, 10 * MM);
        s.courtyard("U1", (10 * MM, 5 * MM), (4 * MM, 4 * MM), false)
            .track(
                "t1",
                "SIG",
                CopperLayer::Top,
                100 * UM,
                &[(6 * MM, 5 * MM), (14 * MM, 5 * MM)],
            );
        let rules = rules_for(json!({}), &[("U1", &[super::super::rules::FINE_PITCH])]);
        let f = findings(&s, &rules, "b", Scope::All);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].severity, Severity::Error);
        assert_eq!(f[0].details["rule"], "rule:ryueda-fine-pitch");
        // Any board rule outranks the built-in one: allow turns it off.
        let rules = rules_for(
            json!({"scoped": {"ok": {"priority": 0, "scope": {"part": "U1"},
                "set": {"under_parts": "allow"}}}}),
            &[("U1", &[super::super::rules::FINE_PITCH])],
        );
        assert!(findings(&s, &rules, "b", Scope::All).is_empty());
        // So does the board's default.
        let rules = rules_for(
            json!({"defaults": {"under_parts": "allow"}}),
            &[("U1", &[super::super::rules::FINE_PITCH])],
        );
        assert!(findings(&s, &rules, "b", Scope::All).is_empty());
    }

    #[test]
    fn a_via_under_a_part_is_found() {
        let mut s = board(20 * MM, 10 * MM);
        s.courtyard("R1", (10 * MM, 5 * MM), (2200 * UM, 1200 * UM), false)
            .via("v1", "SIG", (10 * MM, 5 * MM), 300 * UM, 600 * UM);
        let rules = rules_for(json!({}), &[("R1", &[])]);
        let f = findings(&s, &rules, "b", Scope::All);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].details["via"], true);
        assert!(f[0].refs.contains(&"b:via/v1".to_owned()));
    }

    #[test]
    fn a_part_under_0_8_mm_pitch_is_in_the_built_in_class() {
        let facts = |pitch| PartFacts {
            refdes: Some("U1".into()),
            pitch_nm: Some(pitch),
            ..PartFacts::default()
        };
        let classes = |file: serde_json::Value, pitch| {
            let mut r = rules_for(file, &[]);
            r.parts.insert("u1".into(), facts(pitch));
            r.classify_parts();
            r.parts["u1"].classes.clone()
        };
        let fine = super::super::rules::FINE_PITCH.to_owned();
        assert_eq!(classes(json!({}), 500 * UM), vec![fine.clone()]);
        assert!(
            classes(json!({}), FINE_PITCH_NM).is_empty(),
            "0.8 mm is not fine"
        );
        // A board's own class of that name is the board's.
        let own = json!({"part_classes": {"ryueda-fine-pitch": {"part": "Q*"}}});
        assert!(classes(own, 500 * UM).is_empty());
    }

    #[test]
    fn pitch_is_the_least_pad_centre_distance() {
        let pads = [
            Point::new(0, 0),
            Point::new(500 * UM, 0),
            Point::new(1000 * UM, 0),
            Point::new(0, 3 * MM),
        ];
        assert_eq!(pitch(&pads), Some(500 * UM));
        assert_eq!(pitch(&pads[..1]), None);
    }

    #[test]
    fn a_lines_length_inside_a_square() {
        let sq = vec![vec![
            Point::new(0, 0),
            Point::new(10, 0),
            Point::new(10, 10),
            Point::new(0, 10),
        ]];
        let l = |a: (i64, i64), b: (i64, i64)| {
            length_inside(&[Point::new(a.0, a.1), Point::new(b.0, b.1)], &sq)
        };
        assert_eq!(l((-5, 5), (15, 5)), 10, "through it");
        assert_eq!(l((2, 5), (8, 5)), 6, "wholly inside");
        assert_eq!(l((-5, 20), (15, 20)), 0, "outside");
        assert_eq!(l((5, 5), (5, 30)), 5, "from inside out");
    }
}
