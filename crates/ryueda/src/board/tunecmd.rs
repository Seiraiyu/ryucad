//! `board tune` (ryueda 8.C, design 1036): one straight segment of a
//! track replaced by meanders that bring its net to a target length (or
//! its class's longest, or its pair partner's), legal in free space or
//! refused; never a shove. `--pair --skew` tunes a pair's shorter half on
//! the side away from its partner. The write goes through the shared
//! certificate.

use std::collections::BTreeSet;

use ryu_board::geom::{Edge, Point, orient};
use ryu_route::corner::Op as RouteOp;
use ryu_route::meander::{Side, Tune, Unfit, fit_by};
use serde_json::{Value, json};

use super::file::{Op, TRACK_KIND, TRACKS, Track, route_path};
use super::route::{Before, answer, field, net_of, nets, positive, start};
use super::routecmd::{certify, invalid, track_file};
use super::routeworld::RouteWorld;
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::session::Session;
use crate::write::Writes;

/// A track's steps as its file stores them, one per edge.
fn file_ops(t: &Track) -> Vec<RouteOp> {
    let p = |q: [i64; 2]| Point::new(q[0], q[1]);
    match &t.path {
        Some(c) => c
            .edges
            .iter()
            .map(|o| match o {
                Op::Line { to } => RouteOp::Line(p(*to)),
                Op::Arc { mid, to } => RouteOp::Arc {
                    mid: p(*mid),
                    to: p(*to),
                },
            })
            .collect(),
        None => {
            let mut out: Vec<RouteOp> = Vec::new();
            let mut at = p(t.points[0]);
            for q in &t.points[1..] {
                let q = p(*q);
                if q != at {
                    out.push(RouteOp::Line(q));
                    at = q;
                }
            }
            out
        }
    }
}

/// The longest straight segment of a track (lowest index on a tie).
fn longest_straight(edges: &[Edge]) -> Option<usize> {
    edges
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e, Edge::Segment(_)))
        .max_by_key(|(i, e)| {
            (
                ryu_route::length::edges(std::slice::from_ref(*e)),
                std::cmp::Reverse(*i),
            )
        })
        .map(|(i, _)| i)
}

/// What a tune asks of one segment.
struct Job {
    net: String,
    tid: Id,
    segment: Option<usize>,
    target: i64,
    now: i64,
    side: Side,
    amplitude: Option<i64>,
    spacing: Option<i64>,
}

/// `board tune`: `ask` is `{net, track?, segment?, target? | match?,
/// amplitude?, spacing?, side?, pair?, skew?}`.
pub fn tune(
    session: &mut Session,
    board: &str,
    ask: &Value,
    expected: Option<&str>,
) -> Result<Value> {
    // Its refusals name nets by name, as DRC's findings do (#1757).
    tune_by_id(session, board, ask, expected)
        .map_err(|e| super::drc::error_named_on(session, board, e))
}

fn tune_by_id(
    session: &mut Session,
    board: &str,
    ask: &Value,
    expected: Option<&str>,
) -> Result<Value> {
    let (id, before) = start(session, board, expected)?;
    let check = session.board_check(&id)?;
    let p = session.project();
    let unit = p.manifest.default_unit;
    let file = super::cmd::board_of(&p.boards[&id])?;
    let stackup = super::stackup::of(&p.presets, file);
    let net_text = field(ask, "net")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("a tune needs its net", "net"))?;
    let net = net_of(&*nets(p, &file.design)?, &file.design, net_text)?;
    let rules = &check.rules;
    let len = |n: &str| super::length::of_net(&check.shapes, &stackup, n).length_nm;
    // A pair's half: the path among the pads its tracks reach.
    let reached = |n: &str| super::length::of_net(&check.shapes, &stackup, n).reached_nm;
    let opt_len = |k: &str| {
        field(ask, k)
            .filter(|v| !v.is_null())
            .map(|v| positive(v, unit, k))
            .transpose()
    };
    let amplitude = opt_len("amplitude")?;
    let spacing = opt_len("spacing")?;
    let named_track = field(ask, "track")
        .and_then(Value::as_str)
        .map(|t| Id::parse(t, "track"))
        .transpose()?;
    let segment = field(ask, "segment")
        .and_then(Value::as_u64)
        .map(|k| k as usize);
    let job = if field(ask, "pair").and_then(Value::as_bool) == Some(true) {
        if field(ask, "skew").and_then(Value::as_bool) != Some(true) {
            return Err(invalid("--pair tunes a pair's skew: give --skew", "skew"));
        }
        let (q, _) = rules.pair_of.get(&net).cloned().ok_or_else(|| {
            Error::new(Code::PairNotFound, format!("net {net} has no pair intent"))
                .with("net", net.as_str())
                .with(
                    "fix",
                    format!("ryueda net edit <block>/{net} --pair-with <other> --polarity p"),
                )
        })?;
        let (Some(la), Some(lb)) = (reached(&net), reached(&q)) else {
            return Err(invalid("both halves must be routed pad to pad", "pair"));
        };
        if la == lb {
            return Err(invalid(format!("pair {net}/{q} has no skew"), "skew"));
        }
        let (short, other, now, target) = if la < lb {
            (net.clone(), q, la, lb)
        } else {
            (q, net.clone(), lb, la)
        };
        // The shorter half's track: the one named, else its track with the
        // longest straight segment.
        let tracks: Vec<&super::shapes::TrackInfo> = check
            .shapes
            .tracks
            .iter()
            .filter(|t| t.net == short)
            .collect();
        let tid = match &named_track {
            Some(t) => {
                if !tracks.iter().any(|x| &x.id == t) {
                    return Err(invalid(
                        format!("track {t} isn't on {short}, the shorter half"),
                        "track",
                    ));
                }
                t.clone()
            }
            None => tracks
                .iter()
                .filter_map(|t| {
                    let e = super::pairs::edges(t);
                    longest_straight(&e).map(|k| {
                        (
                            ryu_route::length::edges(std::slice::from_ref(&e[k])),
                            t.id.clone(),
                        )
                    })
                })
                .max_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)))
                .map(|(_, id)| id)
                .ok_or_else(|| {
                    invalid(format!("{short} has no straight segment to tune"), "track")
                })?,
        };
        // Away from the partner: the side its nearest copper isn't on.
        let t = tracks
            .iter()
            .find(|x| x.id == tid)
            .expect("a track of the half");
        let e = super::pairs::edges(t);
        let k = segment.or_else(|| longest_straight(&e)).unwrap_or(0);
        let side = match e.get(k) {
            Some(Edge::Segment(s)) => {
                let m = Point::new((s.a.x + s.b.x) / 2, (s.a.y + s.b.y) / 2);
                let nearest = check
                    .shapes
                    .tracks
                    .iter()
                    .filter(|x| x.net == other)
                    .flat_map(|x| {
                        super::pairs::edges(x)
                            .into_iter()
                            .flat_map(|e| [e.start(), e.end()])
                    })
                    .min_by_key(|q| {
                        let (dx, dy) = ((q.x - m.x) as i128, (q.y - m.y) as i128);
                        (dx * dx + dy * dy, q.x, q.y)
                    });
                match nearest.map(|q| orient(s.a, s.b, q)) {
                    Some(o) if o > 0 => Side::Right,
                    _ => Side::Left,
                }
            }
            _ => {
                return Err(invalid(
                    format!("segment {k} of track {tid} isn't a straight one"),
                    "segment",
                ));
            }
        };
        Job {
            net: short,
            tid,
            segment: Some(k),
            target,
            now,
            side,
            amplitude,
            spacing,
        }
    } else {
        let tid = named_track.ok_or_else(|| invalid("a tune needs --track", "track"))?;
        let now = len(&net).ok_or_else(|| {
            invalid(
                format!("net {net} isn't routed pad to pad: it has no length to tune"),
                "net",
            )
        })?;
        let target = match (
            field(ask, "target").filter(|v| !v.is_null()),
            field(ask, "match").and_then(Value::as_bool),
        ) {
            (Some(v), _) => positive(v, unit, "target")?,
            (None, Some(true)) => {
                if let Some((q, _)) = rules.pair_of.get(&net) {
                    len(q).ok_or_else(|| {
                        invalid(
                            format!("net {q}, the pair of net {net}, isn't routed pad to pad"),
                            "match",
                        )
                    })?
                } else {
                    let (class, _) = rules.length_of(&net).ok_or_else(|| {
                        invalid(
                            format!("net {net} has no class with a length rule to match"),
                            "match",
                        )
                    })?;
                    rules
                        .class_of
                        .iter()
                        .filter(|(_, c)| **c == class)
                        .filter_map(|(n, _)| len(n))
                        .max()
                        .ok_or_else(|| {
                            invalid(format!("no net of class {class} is routed"), "match")
                        })?
                }
            }
            _ => return Err(invalid("give --target or --match", "target")),
        };
        let side = match field(ask, "side").and_then(Value::as_str).unwrap_or("left") {
            "left" => Side::Left,
            "right" => Side::Right,
            "both" => Side::Both,
            o => {
                return Err(invalid(
                    format!("--side is left, right or both, not {o}"),
                    "side",
                ));
            }
        };
        Job {
            net: net.clone(),
            tid,
            segment,
            target,
            now,
            side,
            amplitude,
            spacing,
        }
    };
    drop(check);
    tune_segment(session, &id, before, job)
}

/// What a `tune_no_room` offers instead (ryueda 15.E, #1265): per side
/// (left, right, both), the largest of eight amplitudes from `asked`
/// down in eighths (none below the track's width) whose meanders are
/// legal and reach the target. At most 24 fits, each judged as the tune
/// itself is.
fn fits<B>(
    ask_of: &dyn Fn(Side, i64) -> Tune,
    asked: i64,
    width: i64,
    legal: impl Fn(&[Point]) -> std::result::Result<(), B> + Copy,
) -> Vec<Value> {
    let mut out = Vec::new();
    for (side, name) in [
        (Side::Left, "left"),
        (Side::Right, "right"),
        (Side::Both, "both"),
    ] {
        let found = (1..=8)
            .rev()
            .map(|k| asked * k / 8)
            .filter(|a| *a >= width)
            .find(|a| fit_by(&ask_of(side, *a), legal).is_ok());
        if let Some(a) = found {
            out.push(json!({"side": name, "amplitude_nm": a}));
        }
    }
    out
}

/// Meanders on one segment, to the job's target, through the certificate.
fn tune_segment(session: &mut Session, id: &Id, before: Before, job: Job) -> Result<Value> {
    let check = session.board_check(id)?;
    let p = session.project();
    let b = &p.boards[id];
    let file = super::cmd::board_of(b)?;
    let n = super::stackup::copper_count(&p.presets, file);
    let stackup = super::stackup::of(&p.presets, file);
    let rules = &check.rules;
    let tid = job.tid.clone();
    let Some(Ok(t)) = b.tracks.get(&tid).map(|l| l.item.as_ref()) else {
        return Err(
            Error::new(Code::NotFound, format!("board {id} has no track {tid}"))
                .with("track", tid.as_str()),
        );
    };
    if t.net != job.net {
        return Err(invalid(
            format!("track {tid} is on {}, not {}", t.net, job.net),
            "track",
        ));
    }
    if t.locked {
        return Err(invalid(
            format!("track {tid} is locked; `ryueda board track edit {id} {tid} --unlock` first"),
            "track",
        ));
    }
    let edges = t.edges().map_err(|(m, _)| invalid(m, "track"))?;
    let k = match job.segment {
        Some(k) => k,
        None => longest_straight(&edges).ok_or_else(|| {
            invalid(
                format!("track {tid} has no straight segment to tune"),
                "segment",
            )
        })?,
    };
    let Some(Edge::Segment(seg)) = edges.get(k) else {
        return Err(invalid(
            format!("segment {k} of track {tid} isn't a straight one"),
            "segment",
        ));
    };
    let extra = job.target - job.now;
    if extra <= ryu_route::meander::LANDING_NM {
        return Err(invalid(
            format!(
                "net {} is {} nm, already within {} nm of {} nm or past it: tuning only adds length",
                job.net,
                job.now,
                ryu_route::meander::LANDING_NM,
                job.target
            ),
            "target",
        ));
    }
    let (amp, sp) = rules.tune_of(&job.net, t.width_nm);
    let amplitude = job.amplitude.unwrap_or(amp.value);
    let spacing = job.spacing.unwrap_or(sp.value);
    let need = t.width_nm + rules.clearance(Some(&job.net)).value;
    if spacing < need {
        return Err(invalid(
            format!(
                "--spacing must be at least {need} nm: the track's width and its clearance to itself"
            ),
            "spacing",
        ));
    }
    let had_arcs = edges.iter().any(|e| matches!(e, Edge::Arc(_)));
    let corners = if had_arcs {
        ryu_route::leg::Corners::Arc
    } else {
        ryu_route::leg::Corners::Deg45
    };
    let layer = t.layer.index(n).unwrap_or(0);
    let world = RouteWorld::new(&check).shoving(false);
    let rnet = world.net_or_new(&job.net);
    // What a bump comes too close to, by its route key (#1265).
    let legal = |pts: &[Point]| {
        let e = ryu_route::corner::edges(pts[0], &ryu_route::corner::lines(pts));
        match ryu_route::route::edges_blocker(&e, layer, rnet, t.width_nm, &world, &world) {
            Some(k) => Err(k),
            None => Ok(()),
        }
    };
    let reference = format!("{id}:track/{tid}");
    let ask_of = |side: Side, amplitude: i64| Tune {
        a: seg.a,
        b: seg.b,
        width: t.width_nm,
        amplitude,
        spacing,
        side,
        extra,
        corners,
        radius: t.width_nm,
    };
    let fitted = match fit_by(&ask_of(job.side, amplitude), legal) {
        Ok(f) => f,
        Err(Unfit::NoRoom { at, available, by }) => {
            return Err(Error::new(
                Code::TuneNoRoom,
                format!(
                    "meander {at} of track {tid} isn't legal where it would go: it comes too close to {}; the ones before it add {available} nm",
                    world.reference(&by)
                ),
            )
            .with("track", reference.as_str())
            .with("segment", k)
            .with("available_nm", available)
            .with("by", world.reference(&by))
            .with("fits", fits(&ask_of, amplitude, t.width_nm, legal)));
        }
        Err(Unfit::Short { reached }) => {
            return Err(Error::new(
                Code::TuneShort,
                format!(
                    "segment {k} of track {tid} can add at most {reached} nm, short of {extra} nm"
                ),
            )
            .with("track", reference.as_str())
            .with("segment", k)
            .with("target_nm", job.target)
            .with("reached_nm", job.now + reached));
        }
    };
    // The track again: its steps before k as its file has them, the
    // meanders, its steps after.
    let ops = file_ops(t);
    let mut new_ops: Vec<RouteOp> = ops[..k].to_vec();
    new_ops.extend(fitted.ops.iter().copied());
    new_ops.extend(ops[k + 1..].iter().copied());
    let start_pt = edges[0].start();
    let new = track_file(&t.net, t.layer, t.width_nm, start_pt, &new_ops, false);
    let mut w = Writes::default();
    w.put(route_path(id, TRACKS, &tid), &new, TRACK_KIND);
    let ours: BTreeSet<String> = [reference.clone()].into();
    drop(world);
    drop(check);
    certify(
        session,
        id,
        &format!("board {id} tune {}", job.net),
        w,
        &ours,
        &before,
    )?;
    let after = session.board_check(id)?;
    let got = super::length::of_net(&after.shapes, &stackup, &job.net).length_nm;
    drop(after);
    let made = json!({
        "net": job.net,
        "track": reference,
        "segment": k,
        "meanders": fitted.bumps,
        "target_nm": job.target,
        "length_nm": got,
        "added_nm": got.map(|g| g - job.now),
    });
    Ok(answer(session, id, made, before))
}
