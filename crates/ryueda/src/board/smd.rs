//! SMT pad rules (ryueda 16.D): how a track leaves an SMD pad.

use super::drc::{Finding, Scope, finding};
use super::pad_frame::{self, Entry};
use super::rules::Rules;
use super::shapes::{BoardShapes, PadInfo, TrackInfo};
use crate::error::Code;
use crate::fault::Severity;
use ryu_board::geom::{Edge, Point, V};
use serde_json::json;
use std::collections::BTreeSet;

/// Every SMT pad finding: for each SMD pad with a net, each of its net's
/// tracks that leaves it, where the scope holds the pad or the track.
pub fn judge(s: &BoardShapes, board: &str, rules: &Rules, scope: &Scope) -> Vec<Finding> {
    let drilled: BTreeSet<&str> = s.holes.iter().map(|h| h.owner.as_str()).collect();
    let mut out = Vec::new();
    for pd in &s.pads {
        let Some(net) = pd.net.as_deref() else {
            continue;
        };
        if drilled.contains(pd.reference.as_str()) || pd.inner || (pd.top && pd.bottom) {
            continue;
        }
        for t in s.tracks.iter().filter(|t| t.net == net) {
            let on = if pd.top {
                t.layer == super::file::CopperLayer::Top
            } else {
                t.layer == super::file::CopperLayer::Bottom
            };
            if !on {
                continue;
            }
            let tref = format!("{board}:track/{}", t.id);
            let refs = vec![tref, pd.reference.clone()];
            if !scope.any(&refs) {
                continue;
            }
            let Some(e) = pad_frame::entry(pd, t) else {
                continue;
            };
            scope.judging();
            let layer = format!("copper.{}", t.layer.short());
            let subject = super::drc::pad_subject(rules, pd, &layer);
            if let Some(f) = to_corner(s, board, rules, pd, t, &e, &subject, &refs) {
                out.push(f);
            }
            if let Some(f) = neck(board, rules, pd, t, &subject, &refs) {
                out.push(f);
            }
        }
    }
    out
}

/// A segment's length, rounded to the nanometre.
fn len(a: Point, b: Point) -> i64 {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    ryu_math::sqrt(dx * dx + dy * dy).round() as i64
}

/// The track outward from its crossing, as segments, the first from the
/// crossing: an arc ends the walk (it turns from its start).
fn outward(t: &TrackInfo, e: &Entry) -> Vec<(Point, Point)> {
    let path = super::pairs::edges(t);
    let idx: Vec<usize> = if e.from_end {
        (0..=e.edge).rev().collect()
    } else {
        (e.edge..path.len()).collect()
    };
    let mut segs = Vec::new();
    for (k, i) in idx.into_iter().enumerate() {
        let Edge::Segment(g) = &path[i] else {
            break;
        };
        let (a, b) = if e.from_end { (g.b, g.a) } else { (g.a, g.b) };
        segs.push((if k == 0 { e.crossing } else { a }, b));
    }
    segs
}

/// Whether `v` runs the way `first` does: under 1 µm off a millimetre.
fn straight_on(first: V, v: V) -> bool {
    let c = first.cross(v).abs() as f64;
    let l = ryu_math::sqrt(first.len2() as f64) * ryu_math::sqrt(v.len2() as f64);
    first.dot(v) > 0 && c * 1_000.0 <= l
}

/// Copper of the net that holds a bend: a via's disc or another pad.
fn held(s: &BoardShapes, net: &str, pd: &PadInfo, at: Point) -> bool {
    s.vias.iter().filter(|v| v.net == net).any(|v| {
        let r = (v.diameter_nm / 2) as i128;
        at.minus(v.at).len2() <= r * r
    }) || s
        .pads
        .iter()
        .filter(|p| p.net.as_deref() == Some(net) && p.reference != pd.reference)
        .any(|p| {
            let f = pad_frame::frame(p);
            let q = pad_frame::to_own(&f, at);
            q.x.abs() <= f.half[0] && q.y.abs() <= f.half[1]
        })
}

/// `smd_to_corner`: a track's first bend nearer its pad than the rule.
#[allow(clippy::too_many_arguments)]
fn to_corner(
    s: &BoardShapes,
    board: &str,
    rules: &Rules,
    pd: &PadInfo,
    t: &TrackInfo,
    e: &Entry,
    subject: &crate::query::Subject,
    refs: &[String],
) -> Option<Finding> {
    let rule = rules.smd_to_corner_of(subject)?;
    let segs = outward(t, e);
    let (first_a, first_b) = *segs.first()?;
    let first = first_b.minus(first_a);
    if first.is_zero() {
        return None;
    }
    let mut run = 0i64;
    let mut bend = None;
    for (i, (a, b)) in segs.iter().enumerate() {
        if i > 0 && !straight_on(first, b.minus(*a)) {
            bend = Some(*a);
            break;
        }
        run += len(*a, *b);
        if run >= rule.value {
            return None;
        }
    }
    // A track that ends straight, or bends where an arc starts past its
    // run, has no corner to judge.
    let ahead = if e.from_end {
        e.edge + 1
    } else {
        super::pairs::edges(t).len() - e.edge
    };
    let at = match bend {
        Some(at) => at,
        // The walk stopped at an arc: it turns where it starts.
        None if segs.len() < ahead => segs.last()?.1,
        None => return None,
    };
    if run >= rule.value || held(s, &t.net, pd, at) {
        return None;
    }
    Some(finding(
        Code::SmdToCorner,
        Severity::Warning,
        board,
        refs.to_vec(),
        format!(
            "track {} bends {} from pad {}, under its {}",
            t.id,
            crate::textconv::mm(run),
            pd.reference,
            crate::textconv::mm(rule.value)
        ),
        json!({
            "net": t.net,
            "layer": t.layer.short(),
            "at": [at.x, at.y],
            "length_nm": run,
            "rule_nm": rule.value,
            "rule": rule.source,
            "rule_kind": "smd_to_corner",
        }),
    ))
}

/// `smd_neck`: a track wider than its rule's share of the pad's
/// narrower side.
fn neck(
    board: &str,
    rules: &Rules,
    pd: &PadInfo,
    t: &TrackInfo,
    subject: &crate::query::Subject,
    refs: &[String],
) -> Option<Finding> {
    let rule = rules.smd_neck_of(subject)?;
    let narrow = pad_frame::frame(pd).narrow_nm;
    if narrow <= 0
        || i128::from(t.width_nm) * 1_000_000 <= i128::from(rule.value) * i128::from(narrow)
    {
        return None;
    }
    let share = (i128::from(t.width_nm) * 1_000_000 / i128::from(narrow)) as i64;
    Some(finding(
        Code::SmdNeck,
        Severity::Warning,
        board,
        refs.to_vec(),
        format!(
            "track {} is {} wide into pad {}, {} wide: over {} ppm of it",
            t.id,
            crate::textconv::mm(t.width_nm),
            pd.reference,
            crate::textconv::mm(narrow),
            rule.value
        ),
        json!({
            "net": t.net,
            "width_nm": t.width_nm,
            "pad_nm": narrow,
            "share_ppm": share,
            "rule_ppm": rule.value,
            "rule": rule.source,
            "rule_kind": "smd_neck",
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::testing::{MM, UM, board};

    fn rules() -> Rules {
        Rules::plain(&crate::board::preset::JLC_2L)
    }

    #[test]
    fn a_bend_too_near_the_pad_is_smd_to_corner() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("u1", "1", (5 * MM, 5 * MM), (MM, 600 * UM), Some("a"))
            // Out of the pad's right end (x = 5.5 mm), bending 0.1 mm later.
            .track(
                "t1",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(5 * MM, 5 * MM), (5_600_000, 5 * MM), (6_600_000, 6 * MM)],
            )
            .smd("u1", "2", (5 * MM, 8 * MM), (MM, 600 * UM), Some("b"))
            // Out 0.3 mm straight first: clear of the 0.2 mm default.
            .track(
                "t2",
                "b",
                CopperLayer::Top,
                200 * UM,
                &[(5 * MM, 8 * MM), (5_800_000, 8 * MM), (6_800_000, 9 * MM)],
            );
        s.id = "b".into();
        let f = judge(&s, "b", &rules(), &Scope::All);
        let c: Vec<_> = f.iter().filter(|f| f.code == Code::SmdToCorner).collect();
        assert_eq!(c.len(), 1, "{f:?}");
        assert_eq!(c[0].details["length_nm"], 100_000);
        assert_eq!(c[0].details["at"], json!([5_600_000, 5 * MM]));
        assert_eq!(c[0].refs, ["b:track/t1", "b:u1/1"]);
    }

    fn rules_of(json: &str) -> Rules {
        Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_2L),
            Some(serde_json::from_str(json).unwrap()),
            Default::default(),
        )
    }

    #[test]
    fn a_track_wider_than_its_pad_is_smd_neck() {
        let necks = |w: i64, r: &Rules| {
            let mut s = board(20 * MM, 10 * MM);
            s.smd("u1", "1", (5 * MM, 5 * MM), (MM, 300 * UM), Some("a"))
                .track(
                    "t1",
                    "a",
                    CopperLayer::Top,
                    w,
                    &[(5 * MM, 5 * MM), (8 * MM, 5 * MM)],
                );
            s.id = "b".into();
            judge(&s, "b", r, &Scope::All)
                .into_iter()
                .filter(|f| f.code == Code::SmdNeck)
                .collect::<Vec<_>>()
        };
        let f = necks(400 * UM, &rules());
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].details["share_ppm"], 1_333_333);
        assert_eq!(f[0].details["rule_ppm"], 1_000_000);
        assert_eq!(f[0].details["pad_nm"], 300_000);
        assert!(necks(300 * UM, &rules()).is_empty());
        let half = rules_of(r#"{"defaults":{"smd_neck":{"width_max_ppm":500000}}}"#);
        assert_eq!(necks(200 * UM, &half).len(), 1);
        // A neck rule is stored for the router and judged by nothing here.
        let neck =
            rules_of(r#"{"defaults":{"neck":{"width_min_nm":100000,"length_max_nm":500000}}}"#);
        let subject = neck.subject_net(Some("a"));
        assert_eq!(neck.neck_of(&subject).unwrap().0.width_min_nm, 100_000);
        assert!(necks(100 * UM, &neck).is_empty());
    }
}
