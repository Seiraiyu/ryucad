//! Test points (ryueda 16.G, design 1360 phase 12): which pads and vias
//! are test points, and what DRC judges of them. Their style
//! (`testpoint_style`: size, side, grid, distance to the edge and to other
//! parts, under parts, spacing) and their usage per net
//! (`testpoint_missing`, `testpoint_extra`). Both are whole-board checks:
//! test points are few, and a count or a pair over the board must be
//! judged whole so a live edit equals a rebuild (16.F's `via_counts`).

use super::drc::{Finding, finding, finding_id};
use super::file::PlacementSide;
use super::rules::{Rules, TestpointRule, TestpointUnder};
use super::shapes::BoardShapes;
use crate::error::Code;
use crate::fault::Severity;
use ryu_board::geom::{Point, Rect};
use ryu_board::shape::Shape;
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use serde_json::{Value, json};
use std::sync::Arc;

/// One test point, as the checks see it.
pub struct Testpoint<'a> {
    /// `<board>:<refdes>/<pad>` or `<board>:via/<id>`.
    pub reference: String,
    pub net: Option<&'a str>,
    /// The occurrence owning it: `None` for a via.
    pub occurrence: Option<&'a str>,
    pub at: Point,
    /// The pad's smaller side, or the via's diameter.
    pub size_nm: i64,
    /// Probed from the top, from the bottom.
    pub sides: [bool; 2],
    pub copper: Arc<Shape>,
    /// Why it is one (`footprint`, `pad`, `category`, `rule:<id>`…).
    pub by: String,
    /// Its style rule, and that rule's source.
    pub rule: Option<(TestpointRule, String)>,
}

impl Testpoint<'_> {
    fn sides_json(&self) -> Value {
        json!(side_names(self.sides))
    }
}

fn side_names(s: [bool; 2]) -> Vec<&'static str> {
    let mut v = Vec::new();
    if s[0] {
        v.push("top");
    }
    if s[1] {
        v.push("bottom");
    }
    v
}

/// Every test point of the board, in reference order: pads first by the
/// pads' order, then vias.
pub fn testpoints<'a>(s: &'a BoardShapes, board: &str, rules: &'a Rules) -> Vec<Testpoint<'a>> {
    let n = s.n();
    let mut out = Vec::new();
    for pd in &s.pads {
        let Some(by) = rules.testpoint_of_pad(pd) else {
            continue;
        };
        let subject = rules.subject_pad(pd);
        out.push(Testpoint {
            reference: pd.reference.clone(),
            net: pd.net.as_deref(),
            occurrence: Some(&pd.occurrence),
            at: pd.at,
            size_nm: pd.size[0].min(pd.size[1]),
            // A surface pad is probed from its side, a through pad from
            // both.
            sides: [pd.top, pd.bottom],
            copper: pd.copper.clone(),
            by,
            rule: rules.testpoint_of(&subject),
        });
    }
    for v in &s.vias {
        let reference = format!("{board}:via/{}", v.id);
        let Some(by) = rules.testpoint_of_via(v, &reference) else {
            continue;
        };
        let mut subject = rules.subject_net(Some(&v.net));
        subject.kind = Some(crate::query::Kind::Via);
        rules.in_rooms(&mut subject, &reference);
        let rule = rules.testpoint_of(&subject);
        out.push(Testpoint {
            reference,
            net: Some(&v.net),
            occurrence: None,
            at: v.at,
            size_nm: v.diameter_nm,
            // A via is probed from a surface its barrel reaches.
            sides: [v.from == 0, v.to + 1 == n],
            copper: v.shape.clone(),
            by,
            rule,
        });
    }
    out
}

/// A `testpoint_style` finding: its ID marked with its fact, so one test
/// point's several facts are several findings.
fn style(board: &str, refs: Vec<String>, fact: &str, message: String, details: Value) -> Finding {
    let mut f = finding(
        Code::TestpointStyle,
        Severity::Error,
        board,
        refs,
        message,
        details,
    );
    f.id = fact_id(board, &f.refs, fact);
    f
}

/// The ID of a `testpoint_style` finding of `fact`.
pub fn fact_id(board: &str, refs: &[String], fact: &str) -> String {
    let mut r = refs.to_vec();
    r.push(format!("#{fact}"));
    finding_id(Code::TestpointStyle, board, &r)
}

/// The facts a `testpoint_style` finding can be of.
pub const FACTS: [&str; 7] = [
    "size",
    "side",
    "grid",
    "to_edge",
    "to_part",
    "under_part",
    "spacing",
];

fn base(t: &Testpoint, fact: &str, source: &str) -> Value {
    json!({"fact": fact, "testpoint": t.by, "rule": source, "rule_kind": "testpoint"})
}

/// The squared gap between two boxes, 0 when they touch.
fn gap2(a: &Rect, b: &Rect) -> i128 {
    let d = |lo: i64, hi: i64| i128::from(lo.saturating_sub(hi).max(0));
    let dx = d(a.min.x, b.max.x).max(d(b.min.x, a.max.x));
    let dy = d(a.min.y, b.max.y).max(d(b.min.y, a.max.y));
    dx * dx + dy * dy
}

/// The board's `testpoint_style` findings (ryueda 16.G): each test point
/// against its resolved rule, a finding a fact it breaks.
pub fn style_findings(s: &BoardShapes, board: &str, rules: &Rules) -> Vec<Finding> {
    if !rules.sets(|x| x.testpoint.is_some()) {
        return Vec::new();
    }
    let tps = testpoints(s, board, rules);
    if tps.iter().all(|t| t.rule.is_none()) {
        return Vec::new();
    }
    let opts = BodyOptions::default();
    let edge = Body::of_shape(&s.edges, &opts);
    let courts: Vec<(Option<Rect>, std::sync::OnceLock<Body>)> = s
        .courtyards
        .iter()
        .map(|c| (c.shape.bounds(), std::sync::OnceLock::new()))
        .collect();
    let mut out = Vec::new();
    for t in &tps {
        let Some((rule, source)) = &t.rule else {
            continue;
        };
        let refs = vec![t.reference.clone()];
        if let Some(min) = rule.size_min_nm
            && t.size_nm < min
        {
            let mut d = base(t, "size", source);
            d["measured_nm"] = json!(t.size_nm);
            d["limit_nm"] = json!(min);
            out.push(style(
                board,
                refs.clone(),
                "size",
                format!(
                    "test point {} is {} nm across; {source} asks at least {min} nm",
                    t.reference, t.size_nm
                ),
                d,
            ));
        }
        if let Some(allowed) = &rule.sides {
            let ok = allowed.iter().any(|a| match a {
                PlacementSide::Top => t.sides[0],
                PlacementSide::Bottom => t.sides[1],
            });
            if !ok {
                let names: Vec<&str> = allowed
                    .iter()
                    .map(|a| match a {
                        PlacementSide::Top => "top",
                        PlacementSide::Bottom => "bottom",
                    })
                    .collect();
                let mut d = base(t, "side", source);
                d["sides"] = t.sides_json();
                d["allowed"] = json!(names);
                out.push(style(
                    board,
                    refs.clone(),
                    "side",
                    format!(
                        "test point {} can't be probed from {}: {source} asks for it",
                        t.reference,
                        names.join(" or ")
                    ),
                    d,
                ));
            }
        }
        if let Some(g) = rule.grid_nm.filter(|g| *g > 0) {
            let off = |v: i64| {
                let r = v.rem_euclid(g);
                r.min(g - r)
            };
            let worst = off(t.at.x).max(off(t.at.y));
            if worst > 0 {
                let mut d = base(t, "grid", source);
                d["measured_nm"] = json!(worst);
                d["limit_nm"] = json!(g);
                out.push(style(
                    board,
                    refs.clone(),
                    "grid",
                    format!(
                        "test point {} at ({}, {}) is {worst} nm off {source}'s {g} nm grid",
                        t.reference, t.at.x, t.at.y
                    ),
                    d,
                ));
            }
        }
        let body = std::sync::OnceLock::new();
        let body = || body.get_or_init(|| Body::of_shape(&t.copper, &opts));
        if let Some(min) = rule.to_edge_min_nm
            && !edge.is_empty()
        {
            let v = measure::closer(body(), &edge, min);
            if v != Verdict::No {
                let mut d = base(t, "to_edge", source);
                d["measured_nm"] = json!(measure::distance(body(), &edge).map(|x| x.nm));
                d["limit_nm"] = json!(min);
                d["uncertain"] = json!(v == Verdict::Uncertain);
                out.push(style(
                    board,
                    refs.clone(),
                    "to_edge",
                    format!(
                        "test point {} is under {min} nm from the board's edge ({source})",
                        t.reference
                    ),
                    d,
                ));
            }
        }
        let forbid = rule.under_part == Some(TestpointUnder::Forbid);
        if forbid || rule.to_part_min_nm.is_some() {
            let reach = rule.to_part_min_nm.unwrap_or(0).max(0);
            let tb = t.copper.bounds();
            for (k, c) in s.courtyards.iter().enumerate() {
                if Some(c.occurrence.as_str()) == t.occurrence {
                    continue;
                }
                let side = usize::from(c.bottom);
                if !t.sides[side] {
                    continue;
                }
                let (Some(cb), Some(tb)) = (courts[k].0, tb) else {
                    continue;
                };
                if gap2(&cb, &tb) > i128::from(reach) * i128::from(reach) {
                    continue;
                }
                let cbody = courts[k].1.get_or_init(|| Body::of_shape(&c.shape, &opts));
                let part = c.owner.split_once(':').map_or(c.owner.as_str(), |(_, l)| l);
                let mut prefs = refs.clone();
                prefs.push(c.owner.clone());
                let under = !c.open && measure::contains(cbody, t.at) != Verdict::No;
                if under {
                    if forbid {
                        let mut d = base(t, "under_part", source);
                        d["sides"] = t.sides_json();
                        d["part"] = json!(part);
                        out.push(style(
                            board,
                            prefs,
                            "under_part",
                            format!(
                                "test point {} is under {part}, probed from its side; {source} forbids it",
                                t.reference
                            ),
                            d,
                        ));
                    }
                    continue;
                }
                let Some(min) = rule.to_part_min_nm else {
                    continue;
                };
                let v = measure::closer(body(), cbody, min);
                if v == Verdict::No {
                    continue;
                }
                let mut d = base(t, "to_part", source);
                d["measured_nm"] = json!(measure::distance(body(), cbody).map(|x| x.nm));
                d["limit_nm"] = json!(min);
                d["sides"] = t.sides_json();
                d["part"] = json!(part);
                d["uncertain"] = json!(v == Verdict::Uncertain);
                out.push(style(
                    board,
                    prefs,
                    "to_part",
                    format!(
                        "test point {} is under {min} nm from {part}'s courtyard ({source})",
                        t.reference
                    ),
                    d,
                ));
            }
        }
    }
    out.extend(spacing(&tps, board));
    out
}

/// Two test points probed from a side they share, centre to centre under
/// the smaller of their rules' `spacing_min_nm`: one finding a pair.
fn spacing(tps: &[Testpoint], board: &str) -> Vec<Finding> {
    let limit = |t: &Testpoint| t.rule.as_ref().and_then(|(r, _)| r.spacing_min_nm);
    let reach = tps.iter().filter_map(limit).max().unwrap_or(0);
    if reach <= 0 {
        return Vec::new();
    }
    let mut order: Vec<usize> = (0..tps.len()).collect();
    order.sort_by_key(|&i| (tps[i].at.x, tps[i].at.y, i));
    let mut out = Vec::new();
    for (k, &i) in order.iter().enumerate() {
        for &j in &order[k + 1..] {
            let (a, b) = (&tps[i], &tps[j]);
            if b.at.x - a.at.x >= reach {
                break;
            }
            let min = match (limit(a), limit(b)) {
                (Some(x), Some(y)) => x.min(y),
                (Some(x), None) | (None, Some(x)) => x,
                (None, None) => continue,
            };
            let shared = [a.sides[0] && b.sides[0], a.sides[1] && b.sides[1]];
            if !shared.iter().any(|x| *x) {
                continue;
            }
            let dx = i128::from(b.at.x - a.at.x);
            let dy = i128::from(b.at.y - a.at.y);
            let d2 = dx * dx + dy * dy;
            if d2 >= i128::from(min) * i128::from(min) {
                continue;
            }
            // Nanometres, rounded down: under `min` either way.
            let d = isqrt(d2);
            let (first, second) = if a.reference <= b.reference {
                (a, b)
            } else {
                (b, a)
            };
            let source = first
                .rule
                .as_ref()
                .or(second.rule.as_ref())
                .map(|(_, s)| s.as_str())
                .unwrap_or("board");
            let mut det = base(first, "spacing", source);
            det["measured_nm"] = json!(d);
            det["limit_nm"] = json!(min);
            det["sides"] = json!(side_names(shared));
            out.push(style(
                board,
                vec![first.reference.clone(), second.reference.clone()],
                "spacing",
                format!(
                    "test points {} and {} are {d} nm apart, centre to centre; their rule asks at least {min} nm",
                    first.reference, second.reference
                ),
                det,
            ));
        }
    }
    out
}

/// The integer square root of `n`, rounded down.
fn isqrt(n: i128) -> i64 {
    if n <= 0 {
        return 0;
    }
    // Newton's method from above: it falls to the root and stops.
    let mut x = n;
    let mut y = (x + 1) / 2;
    while y < x {
        x = y;
        y = (x + n / x) / 2;
    }
    x as i64
}

/// The board's `testpoint_missing` and `testpoint_extra` findings
/// (ryueda 16.G): each net against its resolved `testpoint_required` and
/// `testpoint_max`.
pub fn usage_findings(
    s: &BoardShapes,
    stackup: &super::stackup::Stackup,
    board: &str,
    rules: &Rules,
) -> Vec<Finding> {
    use super::rules::TestpointRequired as Req;
    if !rules.sets(|x| x.testpoint_required.is_some() || x.testpoint_max.is_some()) {
        return Vec::new();
    }
    let tps = testpoints(s, board, rules);
    let mut nets: std::collections::BTreeSet<&str> =
        s.pads.iter().filter_map(|p| p.net.as_deref()).collect();
    nets.extend(s.vias.iter().map(|v| v.net.as_str()));
    let mut out = Vec::new();
    for net in nets {
        let subject = rules.subject_net(Some(net));
        let on: Vec<&Testpoint> = tps.iter().filter(|t| t.net == Some(net)).collect();
        if let Some((max, source)) = rules.testpoint_max_of(&subject)
            && on.len() > max as usize
        {
            out.push(finding(
                Code::TestpointExtra,
                Severity::Warning,
                board,
                on.iter().map(|t| t.reference.clone()).collect(),
                format!(
                    "{net} holds {} test points; {source} allows {max}",
                    on.len()
                ),
                json!({"net": net, "count": on.len(), "max": max, "rule": source,
                       "rule_kind": "testpoint_max"}),
            ));
        }
        let Some((req, source)) = rules.testpoint_required_of(&subject) else {
            continue;
        };
        let mut pads: Vec<&str> = s
            .pads
            .iter()
            .filter(|p| p.net.as_deref() == Some(net) && p.hole.is_none())
            .map(|p| p.reference.as_str())
            .collect();
        pads.sort_unstable();
        let Some(first) = pads.first() else {
            continue;
        };
        let missing = |at: &str, end: Option<&str>, routed: Option<bool>, why: String| {
            let mut d = json!({"net": net, "required": req, "count": on.len(),
                               "rule": source, "rule_kind": "testpoint_required"});
            if let Some(e) = end {
                d["end"] = json!(e);
            }
            if let Some(r) = routed {
                d["routed"] = json!(r);
            }
            finding(
                Code::TestpointMissing,
                Severity::Warning,
                board,
                vec![at.to_owned()],
                why,
                d,
            )
        };
        match req {
            Req::None => {}
            Req::One => {
                if on.is_empty() {
                    out.push(missing(
                        first,
                        None,
                        None,
                        format!("{net} has no test point; {source} asks for one"),
                    ));
                }
            }
            Req::EachEnd => out.extend(each_end(s, stackup, net, &on, first, &source, &missing)),
        }
    }
    out
}

/// A `testpoint_missing` finding at a pad: its reference, the end it
/// lacks, whether the net's ends were found, and its message.
type Missing<'a> = dyn Fn(&str, Option<&str>, Option<bool>, String) -> Finding + 'a;

/// A pad's graph node and reference.
type End<'a> = (usize, &'a str);

/// `each_end` (Q2442): the ends of `net`'s longest pad-to-pad path, each
/// needing a test point nearer it than the other end by routed distance.
/// A net whose pads don't all meet through its routing is judged by count
/// (two), and says so.
fn each_end(
    s: &BoardShapes,
    stackup: &super::stackup::Stackup,
    net: &str,
    on: &[&Testpoint],
    first: &str,
    source: &str,
    missing: &Missing,
) -> Vec<Finding> {
    let g = super::length::graph_of(s, stackup, net, false);
    let pad_nodes: Vec<(usize, &str)> = g
        .pads
        .iter()
        .map(|&(node, i)| (node, s.pads[i].reference.as_str()))
        .collect();
    let mut ends: Option<(End, End, i64)> = None;
    let mut all = pad_nodes.len() >= 2;
    for (i, &a) in pad_nodes.iter().enumerate() {
        let d = g.g.from(a.0);
        for &b in &pad_nodes[i + 1..] {
            match d[b.0] {
                None => all = false,
                Some(x) => {
                    let x = (x + 0.5) as i64;
                    // The longest; ties to the first pair by reference.
                    let (p, q) = if a.1 <= b.1 { (a, b) } else { (b, a) };
                    let better =
                        ends.is_none_or(|(e, f, l)| x > l || (x == l && (p.1, q.1) < (e.1, f.1)));
                    if better {
                        ends = Some((p, q, x));
                    }
                }
            }
        }
    }
    let Some((a, b, _)) = ends.filter(|_| all) else {
        if on.len() >= 2 {
            return Vec::new();
        }
        return vec![missing(
            first,
            None,
            Some(false),
            format!(
                "{net} holds {} test point{}; {source} asks one near each end, and its routing doesn't join its pads, so two",
                on.len(),
                if on.len() == 1 { "" } else { "s" }
            ),
        )];
    };
    // Each test point's node: a pad's own node, a via's where it stands.
    let node_of = |t: &Testpoint| -> Option<usize> {
        if let Some(&(n, _)) = pad_nodes.iter().find(|(_, r)| *r == t.reference) {
            return Some(n);
        }
        g.at.iter().position(|x| x.is_some_and(|(p, _)| p == t.at))
    };
    let (da, db) = (g.g.from(a.0), g.g.from(b.0));
    let mut out = Vec::new();
    for (end, mine, other) in [(a, &da, &db), (b, &db, &da)] {
        let served = on
            .iter()
            .filter_map(|t| node_of(t))
            .any(|n| matches!((mine[n], other[n]), (Some(x), Some(y)) if x < y));
        if !served {
            out.push(missing(
                end.1,
                Some(end.1),
                Some(true),
                format!(
                    "{net} has no test point nearer its end {} than its other end; {source} asks one near each end",
                    end.1
                ),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::testing::board;
    use serde_json::json;

    const MM: i64 = 1_000_000;

    fn rules(file: Value) -> Rules {
        Rules::from_parts(
            Arc::new(crate::board::preset::JLC_4L.clone()),
            Some(serde_json::from_value(file).unwrap()),
            Default::default(),
        )
    }

    /// A test point pad of `occ` (its footprint's flag), `size` square.
    fn tp(s: &mut BoardShapes, occ: &str, at: (i64, i64), size: i64) {
        s.smd(occ, "1", at, (size, size), Some("sig"));
        s.pads.last_mut().unwrap().testpoint = Some("footprint");
    }

    /// Each finding's fact, references and measure.
    fn facts(s: &BoardShapes, r: &Rules) -> Vec<(String, Vec<String>, Option<i64>)> {
        let mut v: Vec<_> = style_findings(s, "b", r)
            .into_iter()
            .map(|f| {
                assert_eq!(f.code, Code::TestpointStyle);
                (
                    f.details["fact"].as_str().unwrap().to_owned(),
                    f.refs.clone(),
                    f.details["measured_nm"].as_i64(),
                )
            })
            .collect();
        v.sort();
        v
    }

    fn one(fact: &str, refs: &[&str], m: Option<i64>) -> (String, Vec<String>, Option<i64>) {
        (
            fact.to_owned(),
            refs.iter().map(|r| (*r).to_owned()).collect(),
            m,
        )
    }

    #[test]
    fn each_style_fact_is_its_finding_at_its_edge() {
        let r = rules(json!({"defaults": {"testpoint": {
            "size_min_nm": 800_000, "grid_nm": 50_000, "to_edge_min_nm": MM,
            "to_part_min_nm": MM, "spacing_min_nm": 2_500_000}}}));
        // Each at its limit: clean.
        let mut s = board(40 * MM, 20 * MM);
        tp(&mut s, "TP1", (1_500_000, 10 * MM), MM);
        tp(&mut s, "TP2", (10 * MM, 10 * MM), 800_000);
        tp(&mut s, "TP3", (10 * MM + 2_500_000, 10 * MM), 800_000);
        // A part whose courtyard is a millimetre from TP4's copper.
        tp(&mut s, "TP4", (20 * MM, 10 * MM), MM);
        s.courtyard("U1", (22 * MM, 10 * MM), (MM, MM), false);
        assert_eq!(facts(&s, &r), [], "every fact at its limit");
        // Each a nanometre past it.
        let mut s = board(40 * MM, 20 * MM);
        tp(&mut s, "TP1", (1_500_000 - 50_000, 10 * MM), MM);
        tp(&mut s, "TP2", (10 * MM, 10 * MM), 800_000 - 2);
        tp(&mut s, "TP3", (10 * MM + 2_450_000, 10 * MM), 800_000);
        tp(&mut s, "TP4", (20 * MM, 10 * MM), MM);
        s.courtyard("U1", (22 * MM - 50_000, 10 * MM), (MM, MM), false);
        tp(&mut s, "TP5", (30 * MM + 1, 10 * MM), MM);
        assert_eq!(
            facts(&s, &r),
            [
                one("grid", &["b:TP5/1"], Some(1)),
                one("size", &["b:TP2/1"], Some(800_000 - 2)),
                one("spacing", &["b:TP2/1", "b:TP3/1"], Some(2_450_000)),
                one("to_edge", &["b:TP1/1"], Some(950_000)),
                one("to_part", &["b:TP4/1", "b:U1"], Some(950_000)),
            ]
        );
    }

    #[test]
    fn sides_and_parts_judge_the_sides_a_test_point_is_probed_from() {
        let r = rules(json!({"defaults": {"testpoint": {
            "sides": ["bottom"], "under_part": "forbid", "to_part_min_nm": MM}}}));
        let mut s = board(40 * MM, 20 * MM);
        tp(&mut s, "TP1", (5 * MM, 5 * MM), MM);
        // Through: probed from the bottom too, and under U1 there.
        s.through("TP2", "1", (15 * MM, 5 * MM), MM, 500_000, Some("sig"));
        s.pads.last_mut().unwrap().testpoint = Some("pad");
        s.courtyard("U1", (15 * MM, 5 * MM), (4 * MM, 4 * MM), false);
        s.courtyards.last_mut().unwrap().bottom = true;
        // Its own courtyard never counts.
        s.courtyard("TP1", (5 * MM, 5 * MM), (3 * MM, 3 * MM), false);
        assert_eq!(
            facts(&s, &r),
            [
                one("side", &["b:TP1/1"], None),
                one("under_part", &["b:TP2/1", "b:U1"], None),
            ]
        );
    }

    #[test]
    fn no_rule_judges_nothing_and_a_scoped_rule_only_its_scope() {
        let mut s = board(40 * MM, 20 * MM);
        tp(&mut s, "TP1", (5 * MM, 5 * MM), MM / 2);
        tp(&mut s, "TP2", (15 * MM, 5 * MM), MM / 2);
        assert!(facts(&s, &rules(json!({}))).is_empty());
        let r = rules(
            json!({"scoped": {"tp2": {"priority": 1, "scope": {"part": "TP2"},
            "set": {"testpoint": {"size_min_nm": MM}}}}}),
        );
        // Parts' designators come from the rules' facts.
        let mut r = r;
        for o in ["TP1", "TP2"] {
            r.parts.insert(
                o.into(),
                crate::board::rules::PartFacts {
                    refdes: Some(o.into()),
                    ..Default::default()
                },
            );
        }
        let f = style_findings(&s, "b", &r);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].refs, ["b:TP2/1"]);
        assert_eq!(f[0].details["rule"], "rule:tp2");
        assert_eq!(f[0].details["testpoint"], "footprint");
    }

    #[test]
    fn a_via_named_by_testpoint_pads_is_judged_and_facts_have_their_own_ids() {
        let mut s = board(40 * MM, 20 * MM);
        s.via("v1", "swd", (5 * MM + 7, 5 * MM), 300_000, 600_000);
        let r = rules(json!({"defaults": {
            "testpoint_pads": {"kind": "via"},
            "testpoint": {"size_min_nm": MM, "grid_nm": 50_000}}}));
        let f = style_findings(&s, "b", &r);
        assert_eq!(f.len(), 2, "{f:#?}");
        assert_ne!(f[0].id, f[1].id);
        for x in &f {
            assert_eq!(x.details["testpoint"], "board");
            assert!(crate::board::drc::is_finding_id(
                &x.id, x.code, "b", &x.refs
            ));
        }
    }

    #[test]
    fn isqrt_rounds_down() {
        for n in [0i128, 1, 2, 3, 4, 15, 16, 17, 2_540_000 * 2_540_000 - 1] {
            let r = i128::from(isqrt(n));
            assert!(r * r <= n && (r + 1) * (r + 1) > n, "{n}");
        }
    }
}

#[cfg(test)]
mod usage_tests {
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::length::tests::st;
    use crate::board::testing::board;
    use serde_json::json;

    const MM: i64 = 1_000_000;

    fn rules(file: Value) -> Rules {
        Rules::from_parts(
            Arc::new(crate::board::preset::JLC_4L.clone()),
            Some(serde_json::from_value(file).unwrap()),
            Default::default(),
        )
    }

    fn pad(s: &mut BoardShapes, occ: &str, x: i64, testpoint: bool) {
        s.smd(occ, "1", (x, 5 * MM), (MM, MM), Some("sig"));
        if testpoint {
            s.pads.last_mut().unwrap().testpoint = Some("footprint");
        }
    }

    /// Each finding's code, references and `end`.
    fn run(s: &BoardShapes, r: &Rules) -> Vec<(Code, Vec<String>, Option<String>)> {
        usage_findings(s, &st(), "b", r)
            .into_iter()
            .map(|f| {
                (
                    f.code,
                    f.refs.clone(),
                    f.details["end"].as_str().map(str::to_owned),
                )
            })
            .collect()
    }

    #[test]
    fn a_net_without_its_test_point_is_testpoint_missing() {
        let mut s = board(30 * MM, 10 * MM);
        pad(&mut s, "R1", 2 * MM, false);
        pad(&mut s, "R2", 8 * MM, false);
        assert!(run(&s, &rules(json!({}))).is_empty(), "off until set");
        let r = rules(json!({"defaults": {"testpoint_required": "one"}}));
        assert_eq!(
            run(&s, &r),
            [(Code::TestpointMissing, vec!["b:R1/1".to_owned()], None)]
        );
        pad(&mut s, "TP1", 14 * MM, true);
        assert!(run(&s, &r).is_empty());
        // A class's `none` turns the board's off for its nets.
        let r = rules(json!({"defaults": {"testpoint_required": "one"},
                             "scoped": {"off": {"priority": 1, "scope": {"net": "sig"},
                                                "set": {"testpoint_required": "none"}}}}));
        s.pads.pop();
        assert!(run(&s, &r).is_empty());
    }

    #[test]
    fn each_end_wants_one_nearer_each_end() {
        let r = rules(json!({"defaults": {"testpoint_required": "each_end"}}));
        let top = CopperLayer::Top;
        let mut s = board(30 * MM, 10 * MM);
        pad(&mut s, "J1", 0, false);
        pad(&mut s, "TP1", 5 * MM, true);
        pad(&mut s, "R1", 20 * MM, false);
        s.track("t1", "sig", top, 200_000, &[(0, 5 * MM), (5 * MM, 5 * MM)]);
        s.track(
            "t2",
            "sig",
            top,
            200_000,
            &[(5 * MM, 5 * MM), (20 * MM, 5 * MM)],
        );
        // TP1 serves J1's end; R1's has none.
        assert_eq!(
            run(&s, &r),
            [(
                Code::TestpointMissing,
                vec!["b:R1/1".to_owned()],
                Some("b:R1/1".to_owned())
            )]
        );
        pad(&mut s, "TP2", 15 * MM, true);
        s.tracks.pop();
        s.track(
            "t2",
            "sig",
            top,
            200_000,
            &[(5 * MM, 5 * MM), (15 * MM, 5 * MM)],
        );
        s.track(
            "t3",
            "sig",
            top,
            200_000,
            &[(15 * MM, 5 * MM), (20 * MM, 5 * MM)],
        );
        assert!(run(&s, &r).is_empty());
    }

    #[test]
    fn an_unrouted_each_end_net_is_judged_by_count() {
        let r = rules(json!({"defaults": {"testpoint_required": "each_end"}}));
        let mut s = board(30 * MM, 10 * MM);
        pad(&mut s, "J1", 0, false);
        pad(&mut s, "TP1", 5 * MM, true);
        pad(&mut s, "R1", 20 * MM, false);
        let f = usage_findings(&s, &st(), "b", &r);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].details["routed"], false);
        pad(&mut s, "TP2", 15 * MM, true);
        assert!(run(&s, &r).is_empty());
    }

    #[test]
    fn over_its_max_is_testpoint_extra() {
        let r = rules(json!({"defaults": {"testpoint_max": 1}}));
        let mut s = board(30 * MM, 10 * MM);
        pad(&mut s, "TP1", 2 * MM, true);
        assert!(run(&s, &r).is_empty());
        pad(&mut s, "TP2", 8 * MM, true);
        assert_eq!(
            run(&s, &r),
            [(
                Code::TestpointExtra,
                vec!["b:TP1/1".to_owned(), "b:TP2/1".to_owned()],
                None
            )]
        );
    }
}

/// `board rules severity testpoint_missing=error` is how a rule makes a
/// missing test point an error: the codes are DRC's, so severities take
/// them.
#[test]
fn the_testpoint_codes_take_a_severity() {
    let f: super::rules::RulesFile = serde_json::from_value(serde_json::json!({
        "severity": {"testpoint_missing": "error", "testpoint_extra": "off",
                     "testpoint_style": "warning"}
    }))
    .unwrap();
    let faults = super::rules::judge(&f, &crate::board::preset::JLC_2L, &Default::default(), 2);
    assert!(faults.is_empty(), "{faults:?}");
}
