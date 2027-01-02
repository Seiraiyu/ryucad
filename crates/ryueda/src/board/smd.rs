//! SMT pad rules (ryueda 16.D): how a track leaves an SMD pad.

use super::drc::{Finding, Scope, finding};
use super::pad_frame::{self, Entry};
use super::rules::Rules;
use super::shapes::{BoardShapes, PadInfo, TrackInfo};
use crate::error::Code;
use crate::fault::Severity;
use ryu_board::geom::{Edge, Point, Rect, V};
use serde_json::json;
use std::collections::BTreeSet;

/// Every SMT pad finding: for each SMD pad with a net, each of its net's
/// tracks that leaves it, where the scope holds the pad or the track.
pub fn judge(s: &BoardShapes, board: &str, rules: &Rules, scope: &Scope) -> Vec<Finding> {
    let mut out = Vec::new();
    // An edit's check walks from a few pads, a whole check from every one.
    let ends = matches!(scope, Scope::All).then(|| Ends::of(s));
    entries(s, board, scope, |pd, t, e, refs| {
        scope.judging();
        let layer = format!("copper.{}", t.layer.short());
        let subject = super::drc::pad_subject(rules, pd, &layer);
        out.extend(to_corner(
            s,
            ends.as_ref(),
            board,
            rules,
            pd,
            t,
            e,
            &subject,
            refs,
        ));
        out.extend(neck(board, rules, pd, t, &subject, refs));
        out.extend(entering(board, rules, pd, t, e, &subject, refs));
        out.extend(acute_corner(board, rules, pd, t, e, refs));
    });
    out
}

/// Whether `smd_entry` finds this entry against its rule.
pub(crate) fn entry_ruled(rules: &Rules, pd: &PadInfo, t: &TrackInfo, e: &Entry) -> bool {
    let layer = format!("copper.{}", t.layer.short());
    let subject = super::drc::pad_subject(rules, pd, &layer);
    entering("", rules, pd, t, e, &subject, &[]).is_some()
}

/// Whether `smd_entry` or `smd_to_corner` finds against a track of the
/// pad's net that isn't on the board yet: a fanout's stub (ryueda 16.K).
pub(crate) fn stub_ruled(s: &BoardShapes, rules: &Rules, pd: &PadInfo, t: &TrackInfo) -> bool {
    let Some(e) = pad_frame::entry(pd, t) else {
        return false;
    };
    let layer = format!("copper.{}", t.layer.short());
    let subject = super::drc::pad_subject(rules, pd, &layer);
    entry_ruled(rules, pd, t, &e)
        || to_corner(s, None, "", rules, pd, t, &e, &subject, &[]).is_some()
}

/// Every entry of a track into an SMD pad of its net, where the scope
/// holds the pad or the track, given with the two's references (the
/// track's first).
pub(crate) fn entries(
    s: &BoardShapes,
    board: &str,
    scope: &Scope,
    mut each: impl FnMut(&PadInfo, &TrackInfo, &Entry, &[String]),
) {
    // Asked of the few pads a track is near.
    let drilled = std::cell::OnceCell::<BTreeSet<&str>>::new();
    // A track enters a pad only from an end inside it (`pad_frame::entry`),
    // so each pad asks only the tracks with an end in its cells: indexed by
    // their two ends, not scanned whole for every pad (ryueda 16.D's bars).
    // A pair is judged only when its track or its pad is dirty: in an
    // edit's check the index holds only the dirty tracks, and a dirty pad
    // asks every track instead.
    let all = matches!(scope, Scope::All);
    // The dirty tracks' IDs, not every track's reference made to ask.
    let dirty: BTreeSet<&str> = match scope {
        Scope::All => BTreeSet::new(),
        Scope::Dirty(d) => d
            .refs
            .iter()
            .filter_map(|r| r.strip_prefix(board)?.strip_prefix(":track/"))
            .collect(),
    };
    let indexed: Vec<usize> = (0..s.tracks.len())
        .filter(|&k| all || dirty.contains(s.tracks[k].id.as_str()))
        .collect();
    let boxes = indexed.iter().flat_map(|&k| {
        let path = super::pairs::edges(&s.tracks[k]);
        let (a, b) = match (path.first(), path.last()) {
            (Some(f), Some(l)) => (f.start(), l.end()),
            _ => (Point::new(0, 0), Point::new(0, 0)),
        };
        [Rect::of_point(a), Rect::of_point(b)]
    });
    let ends = boxes.clone().reduce(Rect::union);
    let index = super::grid::Grid::of(boxes);
    for pd in &s.pads {
        let Some(net) = pd.net.as_deref() else {
            continue;
        };
        if pd.inner || (pd.top && pd.bottom) {
            continue;
        }
        let mut ks: Vec<usize> = if !all && scope.reference(&pd.reference) {
            (0..s.tracks.len()).collect()
        } else {
            // The frame's every point lies within its half sides' sum of its
            // centre (one more for `to_own`'s rounding).
            let r = pd.size[0] / 2 + pd.size[1] / 2 + 2;
            let b = Rect::new(
                Point::new(pd.at.x - r, pd.at.y - r),
                Point::new(pd.at.x + r, pd.at.y + r),
            );
            // An edit's few ends lie together: most pads are clear of all.
            if ends.is_none_or(|e: Rect| {
                b.max.x < e.min.x || e.max.x < b.min.x || b.max.y < e.min.y || e.max.y < b.min.y
            }) {
                continue;
            }
            let near = index.near(&b);
            near.into_iter().map(|i| indexed[i / 2]).collect()
        };
        ks.dedup();
        if ks.is_empty()
            || drilled
                .get_or_init(|| s.holes.iter().map(|h| h.owner.as_str()).collect())
                .contains(pd.reference.as_str())
        {
            continue;
        }
        for t in ks
            .into_iter()
            .map(|k| &s.tracks[k])
            .filter(|t| t.net == net)
        {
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
            each(pd, t, &e, &refs);
        }
    }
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

/// Where a track whose path starts and ends straight does so: what another
/// may go on from.
fn straight_ends(u: &TrackInfo) -> Option<(Point, Point)> {
    let path = super::pairs::edges(u);
    match (path.first()?, path.last()?) {
        (Edge::Segment(f), Edge::Segment(l)) => Some((f.a, l.b)),
        _ => None,
    }
}

/// Every track by the exact points it starts and ends at, sorted by point,
/// then in the board's order.
struct Ends(Vec<(i64, i64, usize)>);

impl Ends {
    fn of(s: &BoardShapes) -> Ends {
        let mut at = Vec::with_capacity(2 * s.tracks.len());
        for (k, u) in s.tracks.iter().enumerate() {
            if let Some((f, l)) = straight_ends(u) {
                at.push((f.x, f.y, k));
                if l != f {
                    at.push((l.x, l.y, k));
                }
            }
        }
        at.sort_unstable();
        Ends(at)
    }

    /// The tracks that start or end at `p`, in the board's order.
    fn at<'a>(&'a self, s: &'a BoardShapes, p: Point) -> impl Iterator<Item = &'a TrackInfo> {
        let from = self.0.partition_point(|e| (e.0, e.1) < (p.x, p.y));
        (self.0[from..].iter())
            .take_while(move |e| (e.0, e.1) == (p.x, p.y))
            .map(|e| &s.tracks[e.2])
    }
}

/// How a walk outward from a pad ended.
enum Walked {
    /// Where it was told to.
    Stopped,
    /// At an arc.
    Arc,
    /// Where no one track goes on.
    Ended,
}

/// The track outward from its crossing (see [`outward`]), and on through
/// each joint where it ends at exactly one other track of its net and
/// layer, unheld by a via or another pad: a route is often several tracks
/// end to end. Each segment is given to `on` until that says no. `ends`
/// finds the next track; without it every track is asked.
fn walk(
    s: &BoardShapes,
    ends: Option<&Ends>,
    pd: &PadInfo,
    t: &TrackInfo,
    e: &Entry,
    mut on: impl FnMut(Point, Point) -> bool,
) -> Walked {
    let segs = outward(t, e);
    let ahead = if e.from_end {
        e.edge + 1
    } else {
        super::pairs::edges(t).len() - e.edge
    };
    let Some(&(_, mut end)) = segs.last() else {
        return Walked::Arc;
    };
    for &(a, b) in &segs {
        if !on(a, b) {
            return Walked::Stopped;
        }
    }
    if segs.len() < ahead {
        return Walked::Arc;
    }
    let mut seen = vec![t.id.as_str()];
    loop {
        let goes_on =
            |u: &&TrackInfo| u.net == t.net && u.layer == t.layer && !seen.contains(&u.id.as_str());
        let next: Vec<(&TrackInfo, bool)> = match ends {
            Some(x) => x.at(s, end).filter(goes_on).collect(),
            None => s.tracks.iter().filter(goes_on).collect::<Vec<_>>(),
        }
        .into_iter()
        .filter_map(|u| {
            let (f, l) = straight_ends(u)?;
            (f == end || l == end).then_some((u, f == end))
        })
        .collect();
        let [(u, forward)] = next[..] else {
            return Walked::Ended;
        };
        if held(s, &t.net, pd, end) {
            return Walked::Ended;
        }
        seen.push(u.id.as_str());
        let path = super::pairs::edges(u);
        let order: Vec<&Edge> = if forward {
            path.iter().collect()
        } else {
            path.iter().rev().collect()
        };
        for g in order {
            let Edge::Segment(g) = g else {
                return Walked::Arc;
            };
            let (a, b) = if forward { (g.a, g.b) } else { (g.b, g.a) };
            end = b;
            if !on(a, b) {
                return Walked::Stopped;
            }
        }
    }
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
    ends: Option<&Ends>,
    board: &str,
    rules: &Rules,
    pd: &PadInfo,
    t: &TrackInfo,
    e: &Entry,
    subject: &crate::query::Subject,
    refs: &[String],
) -> Option<Finding> {
    let rule = rules.smd_to_corner_of(subject)?;
    // The way out of the pad, once a segment has given it.
    let mut first: Option<V> = None;
    let (mut run, mut last) = (0i64, None);
    let mut bend = None;
    let walked = walk(s, ends, pd, t, e, |a, b| {
        let v = b.minus(a);
        match first {
            None => first = Some(v),
            Some(f) if !straight_on(f, v) => {
                bend = Some(a);
                return false;
            }
            Some(_) => {}
        }
        run += len(a, b);
        last = Some(b);
        // Far enough, or no way at all: no bend after this is judged.
        run < rule.value && first.is_some_and(|f| !f.is_zero())
    });
    if first?.is_zero() || run >= rule.value {
        return None;
    }
    // A track that ends straight has no corner to judge.
    let at = match (bend, walked) {
        (Some(at), _) => at,
        // The walk stopped at an arc: it turns where it starts.
        (None, Walked::Arc) => last?,
        (None, _) => return None,
    };
    if held(s, &t.net, pd, at) {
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

/// `smd_entry`: a track entering by a side, a corner or at an angle its
/// rule doesn't allow; one finding an entry, naming what it breaks.
fn entering(
    board: &str,
    rules: &Rules,
    pd: &PadInfo,
    t: &TrackInfo,
    e: &Entry,
    subject: &crate::query::Subject,
    refs: &[String],
) -> Option<Finding> {
    use super::rules::{EntryAngle, EntryCorners, EntrySides};
    use pad_frame::Side;
    let (rule, source) = rules.smd_entry_of(subject)?;
    let mut broken = Vec::new();
    match (rule.sides, e.side) {
        (EntrySides::Ends, Side::Side) | (EntrySides::Sides, Side::End) => broken.push("sides"),
        _ => {}
    }
    if rule.corners == EntryCorners::Forbid && e.corner {
        broken.push("corner");
    }
    if rule.angle == EntryAngle::Axis && e.off_mdeg > 0 {
        broken.push("angle");
    }
    if broken.is_empty() {
        return None;
    }
    let side = match e.side {
        Side::End => "end",
        Side::Side => "side",
        Side::Round => "round",
    };
    Some(finding(
        Code::SmdEntry,
        Severity::Warning,
        board,
        refs.to_vec(),
        format!(
            "track {} enters pad {} by its {side}{} at {} off its normal ({})",
            t.id,
            pd.reference,
            if e.corner { " corner" } else { "" },
            super::angle::deg(e.off_mdeg),
            broken.join(", ")
        ),
        json!({
            "net": t.net,
            "side": side,
            "corner": e.corner,
            "angle_mdeg": e.off_mdeg,
            "at": [e.crossing.x, e.crossing.y],
            "wanted": rule,
            "broken": broken,
            "rule": source,
            "rule_kind": "smd_entry",
        }),
    ))
}

/// `copper_acute_angle` with `with: "pad"`: a track leaving a pad's
/// corner at less than its least angle to one of the corner's edges.
fn acute_corner(
    board: &str,
    rules: &Rules,
    pd: &PadInfo,
    t: &TrackInfo,
    e: &Entry,
    refs: &[String],
) -> Option<Finding> {
    if !e.corner || e.out.is_zero() {
        return None;
    }
    let layer = t.layer.short();
    let r = format!("{board}:track/{}", t.id);
    let least = rules.acute_angle_min_of(&rules.subject_track(t, &layer, &r));
    let f = pad_frame::frame(pd);
    let own = pad_frame::to_own(&f, e.crossing);
    let (sx, sy) = (own.x.signum().max(-1), own.y.signum().max(-1));
    let (sx, sy) = (if sx == 0 { 1 } else { sx }, if sy == 0 { 1 } else { sy });
    // Each of the corner's edges, along it away from the corner.
    let o = pad_frame::from_own(&f, Point::new(0, 0));
    let dir = |x: i64, y: i64| pad_frame::from_own(&f, Point::new(x, y)).minus(o);
    let edges = [dir(-sx * 1_000_000, 0), dir(0, -sy * 1_000_000)];
    let sharpest = edges
        .iter()
        .filter(|d| super::angle::below(e.out, **d, least.value))
        .map(|d| super::angle::mdeg(e.out, *d))
        .min()?;
    Some(finding(
        Code::CopperAcuteAngle,
        Severity::Warning,
        board,
        refs.to_vec(),
        format!(
            "track {} leaves pad {}'s corner at {} to its edge, under {}",
            t.id,
            pd.reference,
            super::angle::deg(sharpest),
            super::angle::deg(least.value)
        ),
        json!({
            "net": t.net,
            "layer": t.layer.short(),
            "at": [e.crossing.x, e.crossing.y],
            "angle_mdeg": sharpest,
            "rule_mdeg": least.value,
            "rule": least.source,
            "rule_kind": "acute_angle_min",
            "with": "pad",
        }),
    ))
}

/// `smd_to_plane_max`: an SMD pad of a net with a whole pour whose copper
/// path to a via reaching that pour's layer is longer than its rule (2 mm
/// on capacitors by default), or that reaches none. Whole-board: every
/// check judges every pad.
pub fn to_plane(
    s: &BoardShapes,
    stackup: &super::stackup::Stackup,
    board: &str,
    rules: &Rules,
) -> Vec<Finding> {
    use super::length::Link;
    use std::collections::BTreeMap;
    let mut planes: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for p in s.pours.iter().filter(|p| p.whole) {
        planes.entry(p.net.as_str()).or_default().insert(p.layer);
    }
    let drilled: BTreeSet<&str> = s.holes.iter().map(|h| h.owner.as_str()).collect();
    let mut out = Vec::new();
    for (net, layers) in planes {
        let pads: Vec<(usize, &PadInfo, super::rules::Resolved)> = s
            .pads
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                p.net.as_deref() == Some(net)
                    && !drilled.contains(p.reference.as_str())
                    && !p.inner
                    && !(p.top && p.bottom)
            })
            .filter_map(|(i, p)| {
                let layer = if p.top { "copper.top" } else { "copper.bottom" };
                let r = rules.smd_to_plane_of(&super::drc::pad_subject(rules, p, layer))?;
                Some((i, p, r))
            })
            .collect();
        if pads.is_empty() {
            continue;
        }
        let g = super::length::graph_of(s, stackup, net, false);
        // Each via node reaching a plane layer, with its via.
        let mut via_nodes: Vec<(usize, &crate::id::Id)> = Vec::new();
        for ((a, b), (link, _)) in &g.links {
            if let Link::Barrel { id, from, to } = link
                && layers
                    .iter()
                    .any(|l| from.min(to) <= l && l <= from.max(to))
            {
                via_nodes.push((*a, id));
                via_nodes.push((*b, id));
            }
        }
        for (pi, pd, rule) in pads {
            let Some(&(node, _)) = g.pads.iter().find(|(_, i)| *i == pi) else {
                continue;
            };
            let dist = g.g.from(node);
            // A via in the pad's own copper (its centre in the pad, on the
            // pad's layer) joins it with no track: the length is between
            // their centres (ryueda 16.D's Task 22, the buck's caps).
            let side = if pd.top {
                0
            } else {
                s.copper_layers.saturating_sub(1)
            };
            let frame = super::pad_frame::frame(pd);
            let in_pad = s.vias.iter().filter(|v| {
                let (lo, hi) = (v.from.min(v.to), v.from.max(v.to));
                v.net == net
                    && lo <= side
                    && side <= hi
                    && layers.iter().any(|l| lo <= *l && *l <= hi)
                    && super::pad_frame::holds(&frame, v.at)
            });
            let best = via_nodes
                .iter()
                .filter_map(|(n, id)| dist.get(*n).copied().flatten().map(|d| (d, *id)))
                .chain(in_pad.map(|v| ((v.at.minus(pd.at).len2() as f64).sqrt(), &v.id)))
                .min_by(|x, y| x.0.total_cmp(&y.0).then_with(|| x.1.cmp(y.1)));
            let length = best.map(|(d, _)| d.round() as i64);
            if length.is_some_and(|l| l <= rule.value) {
                continue;
            }
            let mut refs = vec![pd.reference.clone()];
            if let Some((_, id)) = best {
                refs.push(format!("{board}:via/{id}"));
            }
            out.push(finding(
                Code::SmdToPlane,
                Severity::Warning,
                board,
                refs,
                match (length, best) {
                    (Some(l), Some((_, id))) => format!(
                        "pad {} reaches {net}'s plane through via {id} after {}, over its {}",
                        pd.reference,
                        crate::textconv::mm(l),
                        crate::textconv::mm(rule.value)
                    ),
                    _ => format!("pad {} reaches no via into {net}'s plane", pd.reference),
                },
                json!({
                    "net": net,
                    "length_nm": length,
                    "reached": best.is_some(),
                    "via": best.map(|(_, id)| id.to_string()),
                    "rule_nm": rule.value,
                    "rule": rule.source,
                    "rule_kind": "smd_to_plane_max",
                }),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::testing::{MM, UM, board};

    fn rules() -> Rules {
        Rules::plain(&crate::board::preset::JLC_2L)
    }

    /// The walk before it stopped early and had [`Ends`]: the whole route,
    /// every track asked at every joint. The track outward from its crossing, and on through
    /// each joint where it ends at exactly one other track of its net and
    /// layer, unheld by a via or another pad: a route is often several tracks
    /// end to end. Whether the walk stopped at an arc.
    fn chain_whole(
        s: &BoardShapes,
        pd: &PadInfo,
        t: &TrackInfo,
        e: &Entry,
    ) -> (Vec<(Point, Point)>, bool) {
        let mut segs = outward(t, e);
        let ahead = if e.from_end {
            e.edge + 1
        } else {
            crate::board::pairs::edges(t).len() - e.edge
        };
        if segs.len() < ahead {
            return (segs, true);
        }
        let mut seen = vec![t.id.as_str()];
        while let Some(&(_, end)) = segs.last() {
            if held(s, &t.net, pd, end) {
                break;
            }
            let ends = |u: &TrackInfo| -> Option<(Point, Point)> {
                let path = crate::board::pairs::edges(u);
                match (path.first()?, path.last()?) {
                    (Edge::Segment(f), Edge::Segment(l)) => Some((f.a, l.b)),
                    _ => None,
                }
            };
            let next: Vec<(&TrackInfo, bool)> = s
                .tracks
                .iter()
                .filter(|u| u.net == t.net && u.layer == t.layer && !seen.contains(&u.id.as_str()))
                .filter_map(|u| {
                    let (f, l) = ends(u)?;
                    (f == end || l == end).then_some((u, f == end))
                })
                .collect();
            let [(u, forward)] = next[..] else {
                break;
            };
            seen.push(u.id.as_str());
            let path = crate::board::pairs::edges(u);
            let order: Vec<&Edge> = if forward {
                path.iter().collect()
            } else {
                path.iter().rev().collect()
            };
            for g in order {
                let Edge::Segment(g) = g else {
                    return (segs, true);
                };
                segs.push(if forward { (g.a, g.b) } else { (g.b, g.a) });
            }
        }
        (segs, false)
    }

    /// `smd_to_corner`'s length and place as [`chain_whole`]'s route has them.
    fn whole(
        s: &BoardShapes,
        pd: &PadInfo,
        t: &TrackInfo,
        e: &Entry,
        rule: i64,
    ) -> Option<(i64, Point)> {
        let (segs, arc) = chain_whole(s, pd, t, e);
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
            if run >= rule {
                return None;
            }
        }
        // A track that ends straight has no corner to judge.
        let at = match bend {
            Some(at) => at,
            // The walk stopped at an arc: it turns where it starts.
            None if arc => segs.last()?.1,
            None => return None,
        };
        if run >= rule || held(s, &t.net, pd, at) {
            return None;
        }
        Some((run, at))
    }

    /// The walk finds what the whole route did: on random routes of short
    /// tracks end to end from pads, among them ends a nanometre apart,
    /// tracks met twice, loops, arcs, forks, other nets and layers, vias and
    /// pads on joints; with the index and without.
    #[test]
    fn a_walk_judges_as_the_whole_route_did() {
        let (mut found, mut clear, mut joined) = (0, 0, 0);
        for seed in std::env::var("RV_FROM").map_or(0, |v| v.parse().unwrap())..std::env::var("RV_TO").map_or(400u64, |v| v.parse().unwrap()) {
            let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut pick = |n: i64| -> i64 {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x % n as u64) as i64
            };
            let mut s = board(40 * MM, 40 * MM);
            s.id = "b".into();
            let mut id = 0;
            for p in 0..6 {
                let at = ((5 + 10 * (p % 3)) * MM, (8 + 20 * (p / 3)) * MM);
                let net = ["a", "b"][pick(2) as usize];
                s.smd(&format!("u{p}"), "1", at, (MM, 600 * UM), Some(net));
                let mut here = at;
                let steps = [(1, 0), (1, 1), (0, 1), (-1, 1), (1, -1), (0, -1)];
                let mut way = steps[pick(2) as usize];
                let mut joints = vec![at];
                for k in 0..2 + pick(7) {
                    if k > 0 && pick(3) == 0 {
                        way = steps[pick(6) as usize];
                    }
                    let d = if k == 0 { 500 * UM } else { 0 } + (1 + pick(5)) * 50 * UM;
                    let mut to = (here.0 + way.0 * d, here.1 + way.1 * d);
                    // Back to a joint it has been at.
                    if k > 1 && pick(8) == 0 {
                        to = joints[pick(joints.len() as i64) as usize];
                    }
                    let mut from = here;
                    if k > 0 && pick(10) == 0 {
                        from.0 += [1, -1][pick(2) as usize];
                    }
                    if to == from {
                        continue;
                    }
                    let layer = match pick(15) {
                        0 => CopperLayer::Bottom,
                        _ => CopperLayer::Top,
                    };
                    let net = if pick(15) == 0 { "c" } else { net };
                    let mut path = vec![from, to];
                    if pick(4) == 0 {
                        path.insert(1, ((from.0 + to.0) / 2, (from.1 + to.1) / 2 + pick(2) * UM));
                    }
                    if pick(2) == 0 {
                        path.reverse();
                    }
                    id += 1;
                    if k > 0 && pick(12) == 0 {
                        let r = (to.0 - from.0).abs().max(100 * UM);
                        s.arc_track(
                            &format!("t{id}"),
                            net,
                            layer,
                            200 * UM,
                            [from, (from.0 + r, from.1 + r), (from.0, from.1 + 2 * r)],
                        );
                    } else {
                        s.track(&format!("t{id}"), net, layer, 200 * UM, &path);
                        // Straight, an arc, straight.
                        if pick(2) == 0 {
                            let mut t = s.tracks.pop().unwrap();
                            if let ryu_board::shape::Piece::Stroke(k) =
                                &mut std::sync::Arc::make_mut(&mut t.shape).parts[0].piece
                            {
                                if let Some(Edge::Segment(g)) = k.path.last().cloned() {
                                    let (a, c) = (g.a, g.b);
                                    let m = Point::new((a.x + c.x) / 2, (a.y + c.y) / 2);
                                    if k.path.len() == 1 {
                                        let q = Point::new((a.x + m.x) / 2, (a.y + m.y) / 2);
                                        let (mut u, mut w) = (g.clone(), g.clone());
                                        u.b = q;
                                        w.a = m;
                                        k.path = vec![Edge::Segment(u), Edge::Arc(ryu_board::geom::Arc { start: q, end: m, centre: Point::new((q.x + m.x) / 2, (q.y + m.y) / 2), dir: ryu_board::geom::Dir::Ccw }), Edge::Segment(w)];
                                    } else {
                                        let mut w = g.clone();
                                        w.a = m;
                                        k.path.pop();
                                        k.path.push(Edge::Arc(ryu_board::geom::Arc { start: a, end: m, centre: Point::new((a.x + m.x) / 2, (a.y + m.y) / 2), dir: ryu_board::geom::Dir::Ccw }));
                                        k.path.push(Edge::Segment(w));
                                    }
                                }
                            }
                            s.tracks.push(TrackInfo::new(t.id, t.net, t.layer, t.width_nm, t.shape, t.locked));
                        }
                    }
                    if pick(12) == 0 {
                        // A fork, or a track drawn twice.
                        id += 1;
                        let to = (to.0 + pick(2) * 100 * UM, to.1);
                        if to != from {
                            s.track(&format!("t{id}"), net, layer, 200 * UM, &[from, to]);
                        }
                    }
                    if pick(12) == 0 {
                        s.via(&format!("v{id}"), net, to, 300 * UM, 600 * UM);
                    }
                    if pick(20) == 0 {
                        s.smd(&format!("w{id}"), "1", to, (200 * UM, 200 * UM), Some(net));
                    }
                    joints.push(to);
                    here = to;
                }
            }
            let ends = Ends::of(&s);
            for nm in [100_000, 200_000, 450_000, 3_000_000] {
                let rules = rules_of(&json!({"defaults": {"smd_to_corner_nm": nm}}).to_string());
                entries(&s, "b", &Scope::All, |pd, t, e, refs| {
                    let layer = format!("copper.{}", t.layer.short());
                    let subject = crate::board::drc::pad_subject(&rules, pd, &layer);
                    let want = whole(&s, pd, t, e, nm);
                    joined += i32::from(chain_whole(&s, pd, t, e).0.len() > outward(t, e).len());
                    for ends in [None, Some(&ends)] {
                        let f = to_corner(&s, ends, "b", &rules, pd, t, e, &subject, refs);
                        let got = f.map(|f| {
                            let at = &f.details["at"];
                            let of = |k: usize| at[k].as_i64().unwrap();
                            let run = f.details["length_nm"].as_i64().unwrap();
                            (run, Point::new(of(0), of(1)))
                        });
                        assert_eq!(got, want, "seed {seed}, {}, {}", pd.reference, t.id);
                    }
                    match want {
                        Some(_) => found += 1,
                        None => clear += 1,
                    }
                });
            }
        }
        assert!(
            found > 1_000 && clear > 1_000 && joined > 1_000,
            "{found} found, {clear} clear, {joined} over a joint"
        );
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

    #[test]
    fn a_bend_at_a_joint_between_tracks_is_smd_to_corner() {
        // t1's bend 0.1 mm off the pad, at its joint with t2 (drawn
        // backwards); a second track at the joint, or a via on it, leaves
        // no one way on.
        let judged = |extra: bool, via: bool| {
            let mut s = board(20 * MM, 10 * MM);
            s.smd("u1", "1", (5 * MM, 5 * MM), (MM, 600 * UM), Some("a"))
                .track(
                    "t1",
                    "a",
                    CopperLayer::Top,
                    200 * UM,
                    &[(5 * MM, 5 * MM), (5_600_000, 5 * MM)],
                )
                .track(
                    "t2",
                    "a",
                    CopperLayer::Top,
                    200 * UM,
                    &[(6_600_000, 6 * MM), (5_600_000, 5 * MM)],
                );
            if extra {
                s.track(
                    "t3",
                    "a",
                    CopperLayer::Top,
                    200 * UM,
                    &[(5_600_000, 5 * MM), (5_600_000, 3 * MM)],
                );
            }
            if via {
                s.via("v1", "a", (5_600_000, 5 * MM), 300 * UM, 600 * UM);
            }
            s.id = "b".into();
            judge(&s, "b", &rules(), &Scope::All)
                .into_iter()
                .filter(|f| f.code == Code::SmdToCorner)
                .collect::<Vec<_>>()
        };
        let c = judged(false, false);
        assert_eq!(c.len(), 1, "{c:?}");
        assert_eq!(c[0].details["length_nm"], 100_000);
        assert_eq!(c[0].details["at"], json!([5_600_000, 5 * MM]));
        assert_eq!(c[0].refs, ["b:track/t1", "b:u1/1"]);
        assert!(judged(true, false).is_empty());
        assert!(judged(false, true).is_empty());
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

    #[test]
    fn entries_by_side_corner_and_angle() {
        let judged = |track: &[(i64, i64)], r: &Rules| {
            let mut s = board(20 * MM, 10 * MM);
            // A 1.0 × 0.6 mm pad: ends at x = 4.5 and 5.5 mm, sides at y =
            // 4.7 and 5.3 mm.
            s.smd("u1", "1", (5 * MM, 5 * MM), (MM, 600 * UM), Some("a"))
                .track("t1", "a", CopperLayer::Top, 200 * UM, track);
            s.id = "b".into();
            judge(&s, "b", r, &Scope::All)
        };
        let codes = |f: &[Finding], c: Code| f.iter().filter(|x| x.code == c).count();
        let end = [(5 * MM, 5 * MM), (8 * MM, 5 * MM)];
        let side = [(5 * MM, 5 * MM), (5 * MM, 8 * MM)];
        // From inside, out through the top-right corner at 45°.
        let corner = [(5_400_000, 5_200_000), (6_400_000, 6_200_000)];
        let d = rules();
        assert_eq!(codes(&judged(&end, &d), Code::SmdEntry), 0);
        assert_eq!(codes(&judged(&side, &d), Code::SmdEntry), 0);
        let f = judged(&corner, &d);
        let c: Vec<_> = f.iter().filter(|x| x.code == Code::SmdEntry).collect();
        assert_eq!(c.len(), 1, "{f:?}");
        assert_eq!(c[0].details["corner"], true);
        assert_eq!(c[0].details["angle_mdeg"], 45_000);
        assert_eq!(c[0].details["broken"], json!(["corner", "angle"]));
        assert_eq!(c[0].refs, ["b:track/t1", "b:u1/1"]);
        // 45° off a corner's edge isn't acute.
        assert_eq!(codes(&f, Code::CopperAcuteAngle), 0, "{f:?}");
        let ends = rules_of(
            r#"{"defaults":{"smd_entry":{"sides":"ends","corners":"forbid","angle":"axis"}}}"#,
        );
        let f = judged(&side, &ends);
        let c: Vec<_> = f.iter().filter(|x| x.code == Code::SmdEntry).collect();
        assert_eq!(c.len(), 1, "{f:?}");
        assert_eq!(c[0].details["side"], "side");
        assert_eq!(c[0].details["broken"], json!(["sides"]));
        let free = rules_of(
            r#"{"defaults":{"smd_entry":{"sides":"any","corners":"allow","angle":"any"}}}"#,
        );
        assert_eq!(codes(&judged(&corner, &free), Code::SmdEntry), 0);
        // Out of the corner nearly back along the top edge: acute to it.
        let back = [(5_480_000, 5_295_000), (3_480_000, 5_495_000)];
        let f = judged(&back, &free);
        let a: Vec<_> = f
            .iter()
            .filter(|x| x.code == Code::CopperAcuteAngle)
            .collect();
        assert_eq!(a.len(), 1, "{f:?}");
        assert_eq!(a[0].details["with"], "pad");
        assert_eq!(a[0].refs, ["b:track/t1", "b:u1/1"]);
    }

    #[test]
    fn a_decoupling_cap_far_from_its_via_is_smd_to_plane() {
        use crate::board::pour::{Pour, PourInfo};
        use crate::board::rules::PartFacts;
        // A via in the pad itself, no track: it reaches the plane from
        // the pad's own copper (`in_pad`, the via's centre in the pad).
        let judged_with = |via_x: Option<i64>, part: &str, json: &str, in_pad: Option<i64>| {
            let mut s = board(20 * MM, 10 * MM);
            s.layers(4).smd(
                part,
                "2",
                (2 * MM, 5 * MM),
                (600 * UM, 600 * UM),
                Some("gnd"),
            );
            if let Some(x) = via_x {
                s.track(
                    "t1",
                    "gnd",
                    CopperLayer::Top,
                    250 * UM,
                    &[(2 * MM, 5 * MM), (x, 5 * MM)],
                )
                .via("v1", "gnd", (x, 5 * MM), 300 * UM, 600 * UM);
            }
            if let Some(x) = in_pad {
                s.via("v2", "gnd", (x, 5 * MM), 150 * UM, 300 * UM);
            }
            let mut r = rules_of(json);
            s.pours.push(PourInfo {
                drawn: Default::default(),
                id: crate::id::Id::parse("p1", "pour").unwrap(),
                net: "gnd".into(),
                whole: true,
                layer: 1,
                rules: r.pour(&Pour::whole("gnd", CopperLayer::Inner(1))),
                polygons: Default::default(),
                regions: vec![],
                places: vec![],
                islands_removed: 0,
                uncertain: vec![],
                thermals: vec![],
                tiled: Default::default(),
                grown: Default::default(),
                summed: Default::default(),
                source: [0; 32],
                area: None,
                after: Vec::new(),
            });
            s.id = "b".into();
            r.parts.insert(
                part.into(),
                PartFacts {
                    refdes: Some(part.to_uppercase()),
                    footprint: None,
                    category: Some(
                        if part.starts_with('c') {
                            "capacitor"
                        } else {
                            "resistor"
                        }
                        .into(),
                    ),
                    classes: vec![],
                    pitch_nm: None,
                },
            );
            let st = crate::board::stackup::even(&crate::board::preset::JLC_4L, 4).unwrap();
            to_plane(&s, &st, "b", &r)
        };
        let judged =
            |via_x: Option<i64>, part: &str, json: &str| judged_with(via_x, part, json, None);
        let f = judged(Some(5 * MM), "c1", "{}");
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::SmdToPlane);
        assert_eq!(f[0].details["length_nm"], 3_000_000);
        assert_eq!(f[0].details["reached"], true);
        assert_eq!(f[0].details["via"], "v1");
        assert_eq!(f[0].refs, ["b:c1/2", "b:via/v1"]);
        assert!(judged(Some(3 * MM), "c1", "{}").is_empty());
        assert!(judged(Some(5 * MM), "r1", "{}").is_empty());
        let none = judged(None, "c1", "{}");
        assert_eq!(none.len(), 1, "{none:?}");
        assert_eq!(none[0].details["length_nm"], serde_json::Value::Null);
        assert_eq!(none[0].details["reached"], false);
        // ryueda 16.D's Task 22 (the buck's decoupling, repaired by vias
        // in its caps' pads): a via in the pad reaches the plane by the
        // distance between their centres; one beside the pad, joined by
        // nothing, doesn't.
        assert!(judged_with(None, "c1", "{}", Some(2 * MM)).is_empty());
        assert!(judged_with(None, "c1", "{}", Some(2_100_000)).is_empty());
        assert_eq!(judged_with(None, "c1", "{}", Some(3 * MM)).len(), 1);
        assert!(
            judged(
                Some(5 * MM),
                "c1",
                r#"{"defaults":{"smd_to_plane_max_nm":0}}"#
            )
            .is_empty()
        );
    }

    #[test]
    fn a_round_pad_is_entered_along_its_radius() {
        let judged = |track: &[(i64, i64)]| {
            let mut s = board(20 * MM, 10 * MM);
            s.round_smd("u1", "1", (5 * MM, 5 * MM), 600 * UM, Some("a"))
                .track("t1", "a", CopperLayer::Top, 200 * UM, track);
            s.id = "b".into();
            judge(&s, "b", &rules(), &Scope::All)
                .into_iter()
                .filter(|x| x.code == Code::SmdEntry)
                .collect::<Vec<_>>()
        };
        assert!(judged(&[(5 * MM, 5 * MM), (8 * MM, 5 * MM)]).is_empty());
        // From 0.2 mm off centre, out at 30° to the radius there.
        let f = judged(&[(5 * MM, 5_200_000), (6_732_051, 6_200_000)]);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].details["side"], "round");
    }

    /// ryueda 25.B (#2053): a grid jog in or near a pad's middle leaves it
    /// on the normal, to 1 µm; anything a reviewer would see does not.
    #[test]
    fn a_grid_jog_enters_on_the_normal() {
        let r = rules_of(
            r#"{"defaults":{"smd_entry":{"sides":"any","corners":"allow","angle":"axis"}}}"#,
        );
        let (cx, cy) = (10 * MM, 10 * MM);
        // Tracks in the pad's own frame, from its centre.
        let judged = |round: bool, turned: i64, track: &[(i64, i64)]| {
            let mut s = board(20 * MM, 20 * MM);
            let (sin, cos) = ryu_math::sin_cos(turned as f64 / 180_000.0 * core::f64::consts::PI);
            let track: Vec<(i64, i64)> = track
                .iter()
                .map(|&(x, y)| {
                    let (x, y) = (x as f64, y as f64);
                    let on = |v: f64| v.round() as i64;
                    (cx + on(x * cos - y * sin), cy + on(x * sin + y * cos))
                })
                .collect();
            if round {
                s.round_smd("u1", "1", (cx, cy), 600 * UM, Some("a"));
            } else {
                s.smd("u1", "1", (cx, cy), (MM, 600 * UM), Some("a"));
                // The entry reads the pad's frame, not its drawn copper.
                s.pads[0].rotation_mdeg = turned;
            }
            s.track("t1", "a", CopperLayer::Top, 100 * UM, &track);
            s.id = "b".into();
            judge(&s, "b", &r, &Scope::All)
                .into_iter()
                .filter(|x| x.code == Code::SmdEntry)
                .count()
        };
        // testcase10's ball: in at 45°, ending 254 nm short, then a jog.
        assert_eq!(
            judged(true, 0, &[(0, 0), (254, 0), (2 * MM + 254, 2 * MM)]),
            0
        );
        // A line `d` beside a ball's centre.
        let beside = |d: i64| judged(true, 0, &[(0, d), (3 * MM, d)]);
        assert_eq!([beside(254), beside(1_000), beside(-1_000)], [0, 0, 0]);
        assert_eq!([beside(2 * UM), beside(-2 * UM)], [1, 1]);
        // Out of a rectangle's end, straying `d` by the time it is as far
        // out as the pad's half length (0.5 mm): six times that over 3 mm.
        let strays = |turned: i64, d: i64| judged(false, turned, &[(0, 0), (3 * MM, 6 * d)]);
        assert_eq!(
            [strays(0, 254), strays(0, 1_000), strays(0, -1_000)],
            [0, 0, 0]
        );
        assert_eq!([strays(0, 2 * UM), strays(0, -2 * UM)], [1, 1]);
        assert_eq!([strays(30_000, 254), strays(30_000, 2 * UM)], [0, 1]);
        // A true 5° entry is still said on both.
        let at5 = [(0, 0), (3 * MM, 262_466)];
        assert_eq!(judged(false, 0, &at5), 1);
        assert_eq!(judged(true, 0, &[(100 * UM, 0), (3 * MM, 262_466)]), 1);
    }
}
