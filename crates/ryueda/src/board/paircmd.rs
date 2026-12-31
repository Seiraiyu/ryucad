//! `board pair` (ryueda 8.C, design 1036): a differential pair routed as
//! one coupled path from the schematic's `pair` intent. The agent names
//! either half, the parts at each end, the layers, the vias and the
//! waypoints; `ryu_route::pair` builds the centreline and both halves;
//! the would-be write is judged by DRC through the shared certificate.

use std::collections::BTreeSet;

use ryu_board::geom::Point;
use ryu_route::leg::Corners;
use ryu_route::pair::{Exit, PairAsk};
use ryu_route::shove::Caps;
use serde_json::{Value, json};

use super::cmd::board_of;
use super::file::{CopperLayer, TRACK_KIND, TRACKS, VIA_KIND, VIAS, Via, route_path};
use super::route::{answer, field, named_layer, net_of, nets, positive, start};
use super::routecmd::{
    DETOUR_FACTOR, certify, certify_refusing_pair_errors, invalid, mode, posture_of, refusal,
    shoved_writes, steps_of, track_file,
};
use super::routeworld::RouteWorld;
use crate::error::{Code, Error, Result};
use crate::session::Session;
use crate::write::{Writes, new_id};

/// Each half's pad at one end (ryueda 8.D): `text` is one or two items,
/// comma-separated, each a part (`U1`) or a pad (`U1/7`). For each half,
/// the pads of its net among them must be exactly one: so `U1` serves a
/// part holding both halves once each, `J2/A6,J2/A7` names a pad per half
/// where a part has two of a net, and `R5/1,R6/1` takes the halves from
/// two parts (series resistors). One pad alone (`U1/7`) anchors its own
/// half, and a half it isn't of takes its pad on that part, as 8.C's form
/// did. Else `invalid_param`, naming the pads.
fn pads_on(
    check: &super::drc::BoardCheck,
    board: &str,
    text: &str,
    nets: [&str; 2],
    param: &str,
) -> Result<([super::shapes::PadInfo; 2], Vec<usize>, Vec<usize>)> {
    let items: Vec<String> = text
        .split(',')
        .map(|t| t.trim().to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    if items.is_empty() || items.len() > 2 {
        return Err(invalid(
            format!("{text}: give a part, a pad, or a pad per half (J2/A6,J2/A7)"),
            param,
        ));
    }
    let board = board.to_lowercase();
    // A pad's reference is `<board>:<refdes>/<number>`, or with `@pN` for
    // a number its footprint repeats.
    let takes = |reference: &str, item: &str| -> bool {
        let r = reference.to_lowercase();
        let Some(rest) = r.strip_prefix(&format!("{board}:")) else {
            return false;
        };
        if item.contains('/') {
            rest == item || rest.starts_with(&format!("{item}@"))
        } else {
            rest.starts_with(&format!("{item}/"))
        }
    };
    let n = check.shapes.n();
    let mut pads = Vec::new();
    let mut layers: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
    for (k, net) in nets.iter().enumerate() {
        let of = |items: &[String]| -> Vec<&super::shapes::PadInfo> {
            check
                .shapes
                .pads
                .iter()
                .filter(|p| {
                    p.net.as_deref() == Some(*net) && items.iter().any(|i| takes(&p.reference, i))
                })
                .collect()
        };
        let mut found = of(&items);
        // One pad named (`U1/7`, 8.C's form): it anchors its own half, and
        // a half it isn't of takes its pad on that part, as before.
        if found.is_empty() && items.len() == 1 && items[0].contains('/') {
            let part = items[0].split('/').next().unwrap_or_default().to_owned();
            found = of(&[part]);
        }
        match found.as_slice() {
            [one] => {
                pads.push((*one).clone());
                layers[k] = (0..n).filter(|l| one.on(*l, n)).collect();
            }
            [] => return Err(invalid(format!("{text} has no pad of net {net}"), param)),
            many => {
                return Err(invalid(
                    format!(
                        "{text} has {} pads of net {net}: name one pad per half, as --{param} <pad of {}>,<pad of {}> ({})",
                        many.len(),
                        nets[0],
                        nets[1],
                        many.iter()
                            .map(|p| p.reference.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    param,
                ));
            }
        }
    }
    let [a, b] = layers;
    let pads = <[_; 2]>::try_from(pads).expect("a pad per half");
    Ok((pads, a, b))
}

/// The straight ways out of a pad: each direction, and how far the pad's
/// centre is from where a track may first bend. `None` where nothing asks
/// for one: a pad on every layer or with a hole in it, and a pad whose
/// `smd_entry` lets a track in at any angle. Empty for a pad turned off
/// the eight directions, or whose entry's sides leave it none.
fn ways_out(
    check: &super::drc::BoardCheck,
    pd: &super::shapes::PadInfo,
) -> Option<Vec<((i64, i64), i64)>> {
    use super::pad_frame;
    use super::rules::{EntryAngle, EntrySides};
    if pd.inner
        || (pd.top && pd.bottom)
        || check.shapes.holes.iter().any(|h| h.owner == pd.reference)
    {
        return None;
    }
    let layer = if pd.top {
        CopperLayer::Top
    } else {
        CopperLayer::Bottom
    };
    let layer = format!("copper.{}", layer.short());
    let subject = super::drc::pad_subject(&check.rules, pd, &layer);
    let (entry, _) = check.rules.smd_entry_of(&subject)?;
    if entry.angle == EntryAngle::Any {
        return None;
    }
    if pd.rotation_mdeg.rem_euclid(45_000) != 0 {
        return Some(Vec::new());
    }
    let on = check
        .rules
        .smd_to_corner_of(&subject)
        .map_or(0, |r| r.value);
    let f = pad_frame::frame(pd);
    // The edge across x is the pad's height long, the edge across y its
    // width; a square's four are ends.
    let across = [pd.size[1], pd.size[0]];
    let mut out = Vec::new();
    for axis in 0..2 {
        let end = across[axis] <= across[1 - axis];
        let may = f.round
            || match entry.sides {
                EntrySides::Any => true,
                EntrySides::Ends => end,
                EntrySides::Sides => !end,
            };
        if !may {
            continue;
        }
        for sign in [1, -1] {
            let mut own = [0, 0];
            own[axis] = sign * 1_000_000;
            let to = pad_frame::from_own(&f, Point::new(own[0], own[1]));
            // A part of an eighth's direction is 0 or at least 0.7 mm.
            let part = |d: i64| if d.abs() < 1_000 { 0 } else { d.signum() };
            let dir = (part(to.x - f.at.x), part(to.y - f.at.y));
            out.push((dir, f.half[axis] + on));
        }
    }
    Some(out)
}

/// One end's two pads and the straight way out of both, towards `next`;
/// or, for each pad a rule asks one of, why the end has none.
fn way_out(
    check: &super::drc::BoardCheck,
    pads: &[super::shapes::PadInfo; 2],
    next: Point,
    corners: Corners,
    radius: i64,
) -> std::result::Result<Exit, Vec<(String, String)>> {
    let ways = [ways_out(check, &pads[0]), ways_out(check, &pads[1])];
    let none = |why: &str| -> Vec<(String, String)> {
        (0..2)
            .filter(|&h| ways[h].is_some())
            .map(|h| (pads[h].reference.clone(), why.to_owned()))
            .collect()
    };
    let (Some(a), Some(b)) = (&ways[0], &ways[1]) else {
        return Err(none(
            "the pair's other pad here takes a track from any side, so the two have no way out in common",
        ));
    };
    let (p, q) = (pads[0].at, pads[1].at);
    // An arc starts before its corner: a 45-degree turn's by its radius's
    // √2 − 1.
    let arc = if corners == Corners::Arc {
        (radius as f64 * (core::f64::consts::SQRT_2 - 1.0)) as i64 + 1
    } else {
        0
    };
    let mut best: Option<(i128, Exit)> = None;
    for &(dir, ra) in a {
        let Some(&(_, rb)) = b.iter().find(|(d, _)| *d == dir) else {
            continue;
        };
        let (dx, dy) = (dir.0 as i128, dir.1 as i128);
        // One pad behind the other: the two halves would meet.
        let aside = (q.y - p.y) as i128 * dx - (q.x - p.x) as i128 * dy;
        if aside == 0 || (corners == Corners::Deg90 && dx != 0 && dy != 0) {
            continue;
        }
        let toward = (2 * next.x - p.x - q.x) as i128 * dx + (2 * next.y - p.y - q.y) as i128 * dy;
        if toward > 0 && best.is_none_or(|(t, _)| toward > t) {
            best = Some((
                toward,
                Exit {
                    dir,
                    reach: [ra + arc, rb + arc],
                },
            ));
        }
    }
    best.map(|(_, x)| x)
        .ok_or_else(|| none("the two pads have no way out in common towards the pair"))
}

/// How many quarter-vias a pair's default via pitch is widened by at
/// most, looking for one whose vias void no reference (ryueda 17.D).
const VIA_PITCH_STEPS: i64 = 8;

/// A pair laid at one via pitch: its files, references and answer's part.
struct Laid {
    w: Writes,
    ours: BTreeSet<String>,
    made: Value,
}

/// The reference voids `laid`'s own vias would make, judged without
/// keeping anything (ryueda 17.D's round 2).
fn voids(
    session: &mut Session,
    id: &crate::id::Id,
    laid: &Laid,
    before: &super::route::Before,
) -> Result<Vec<super::drc::Finding>> {
    super::routecmd::self_voids(session, id, laid.w.clone(), &laid.ours, before)
}

/// `board pair`: both halves of a pair, legal or refused.
pub fn pair(
    session: &mut Session,
    board: &str,
    ask: &Value,
    expected: Option<&str>,
) -> Result<Value> {
    // Its refusals name nets by name, as DRC's findings do (#1757).
    pair_by_id(session, board, ask, expected)
        .map_err(|e| super::drc::error_named_on(session, board, e))
}

fn pair_by_id(
    session: &mut Session,
    board: &str,
    ask: &Value,
    expected: Option<&str>,
) -> Result<Value> {
    let (id, before) = start(session, board, expected)?;
    let check = session.board_check(&id)?;
    let p = session.project();
    let unit = p.manifest.default_unit;
    let b = &p.boards[&id];
    let file = board_of(b)?;
    let n = super::stackup::copper_count(&p.presets, file);
    let board_s = id.to_string();
    let net_text = field(ask, "net")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("a pair needs its net", "net"))?;
    let net = net_of(&*nets(p, &file.design)?, &file.design, net_text)?;
    let rules = &check.rules;
    let Some((other, pol)) = rules.pair_of.get(&net).cloned() else {
        return Err(
            Error::new(Code::PairNotFound, format!("net {net} has no pair intent"))
                .with("net", net.as_str())
                .with(
                    "fix",
                    format!(
                        "ryueda net edit <block>/{net} --pair-with <other> --polarity p (the other half takes n)"
                    ),
                ),
        );
    };
    // P first, then N.
    let halves: [String; 2] = if pol == crate::conn::Polarity::P {
        [net.clone(), other]
    } else {
        [other, net.clone()]
    };
    let names = [halves[0].as_str(), halves[1].as_str()];
    let need = |k: &str| {
        field(ask, k)
            .and_then(Value::as_str)
            .ok_or_else(|| invalid(format!("a pair needs --{k}"), k))
    };
    let (from_pads, from_a, from_b) = pads_on(&check, &board_s, need("from")?, names, "from")?;
    let (to_pads, to_a, to_b) = pads_on(&check, &board_s, need("to")?, names, "to")?;
    let from = [from_pads[0].at, from_pads[1].at];
    let to = [to_pads[0].at, to_pads[1].at];
    let layer = match field(ask, "layer").and_then(Value::as_str) {
        Some(l) => named_layer(l, n, "layer")?.index(n).expect("a named layer"),
        None => 0,
    };
    if !from_a.contains(&layer) || !from_b.contains(&layer) {
        return Err(invalid(
            format!(
                "the pair starts on {} but a pad at {} isn't on it; give --layer as one both are on",
                CopperLayer::at(layer, n).short(),
                need("from")?
            ),
            "layer",
        ));
    }
    let (steps, spans, last) = steps_of(ask, unit, &board_s, &check, n, layer)?;
    // Each half's routing layers (ryueda 16.F).
    for h in names {
        super::routecmd::off_rule(&check.rules, h, n, layer, "layer")?;
        for s in &steps {
            if let ryu_route::route::Step::Via { layer: l, .. } = s {
                super::routecmd::off_rule(&check.rules, h, n, *l, "to_layer")?;
            }
        }
    }
    if !to_a.contains(&last) || !to_b.contains(&last) {
        return Err(invalid(
            format!(
                "the pair ends on {} but a pad at {} isn't on it; add a via step",
                CopperLayer::at(last, n).short(),
                need("to")?
            ),
            "to",
        ));
    }
    let mode = mode(ask)?;
    let corners = super::routecmd::corners_for(ask, &check.rules, &net)?;
    if corners == Corners::Any {
        return Err(invalid(
            "a pair's corners are 45, 90 or arc: any-angle legs can't hold a gap",
            "corners",
        ));
    }
    let posture = posture_of(ask)?;
    let per: Vec<super::rules::PairResolved> = (0..n).map(|l| rules.pair_on(&net, l)).collect();
    let width: Vec<i64> = per.iter().map(|r| r.width.value).collect();
    let gap: Vec<i64> = per.iter().map(|r| r.gap.value).collect();
    // ryueda 16.F: the pair's neck, which the router may neck by where its
    // full gap is refused.
    let neck = per
        .first()
        .and_then(|r| r.neck.as_ref())
        .map(|(nk, _)| ryu_route::neck::PairNeck {
            gap: nk.gap_nm,
            length_max: nk.length_max_nm,
        });
    // ryueda 16.F: the style asked for, which each half must have.
    let asked = field(ask, "via_style").and_then(Value::as_str);
    let mut via = rules.via_default(Some(net.as_str())).0;
    for h in names {
        if let Some(s) = super::routecmd::via_style_of(rules, h, asked)?
            && h == net.as_str()
        {
            via = super::rules::ViaRule {
                drill_nm: s.drill_nm,
                diameter_nm: s.diameter_nm,
            };
        }
        super::routecmd::spans_in_styles(rules, h, &spans, n)?;
    }
    let pitch = width[layer] + gap[layer];
    let radius = match field(ask, "radius") {
        Some(v) => positive(v, unit, "radius")?,
        None => 3 * pitch,
    };
    let least = width[layer] + pitch / 2;
    if corners == Corners::Arc && radius < least {
        return Err(invalid(
            format!(
                "--radius must be at least {least} nm: the inside half's arc keeps a width's room"
            ),
            "radius",
        ));
    }
    // #2001: both halves leave their pads straight, as `smd_entry` and
    // `smd_to_corner` ask, where the board lets them.
    let between = |p: [Point; 2]| {
        Point::new(
            p[0].x + (p[1].x - p[0].x) / 2,
            p[0].y + (p[1].y - p[0].y) / 2,
        )
    };
    let at_of = |s: &ryu_route::route::Step| match s {
        ryu_route::route::Step::Through { at, .. } | ryu_route::route::Step::Via { at, .. } => *at,
    };
    let ends = [
        way_out(
            &check,
            &from_pads,
            steps.first().map_or(between(to), at_of),
            corners,
            radius,
        ),
        way_out(
            &check,
            &to_pads,
            steps.last().map_or(between(from), at_of),
            corners,
            radius,
        ),
    ];
    let has_vias = steps
        .iter()
        .any(|x| matches!(x, ryu_route::route::Step::Via { .. }));
    let asked_pitch = per[layer].via_pitch.clone();
    let prefix = field(ask, "id").and_then(Value::as_str).map(str::to_owned);
    drop(check);
    let lay = |session: &mut Session, via_pitch: i64, ways: [Option<Exit>; 2]| -> Result<Laid> {
        let check = session.board_check(&id)?;
        let p = session.project();
        let b = &p.boards[&id];
        let world_stage = crate::profile::stage("pair.world");
        let world = RouteWorld::new(&check)
            .shoving(mode == ryu_route::route::Mode::Shove)
            .placing_vias(&via);
        drop(world_stage);
        let rnets = [world.net_or_new(&halves[0]), world.net_or_new(&halves[1])];
        let route_stage = crate::profile::stage("pair.route");
        let routed = ryu_route::neck::route_pair_necked(
            &PairAsk {
                nets: rnets,
                from,
                to,
                leave: ways[0],
                arrive: ways[1],
                layer,
                steps: steps.clone(),
                corners,
                posture,
                radius,
                width: width.clone(),
                gap: gap.clone(),
                via_diameter: via.diameter_nm,
                via_pitch,
                detour_factor: DETOUR_FACTOR,
                mode,
                caps: Caps::DEFAULT,
            },
            neck,
            &world,
            &world,
        )
        .map_err(|r| {
            let e = refusal(&world, r);
            if e.code == Code::PairCrossed {
                e.with("nets", [&halves[0], &halves[1]])
            } else {
                e
            }
        })?;
        drop(route_stage);
        // The files: one track per half and layer run, two vias per via step.
        let taken_t: BTreeSet<String> = b.tracks.keys().map(ToString::to_string).collect();
        let taken_v: BTreeSet<String> = b.vias.keys().map(ToString::to_string).collect();
        let prefix = prefix.as_deref();
        let (mut made_t, mut made_v) = (BTreeSet::new(), BTreeSet::new());
        let mut w = Writes::default();
        let (mut tracks, mut vias, mut ours) = (Vec::new(), Vec::new(), BTreeSet::new());
        let mut lengths = serde_json::Map::new();
        for (h, runs) in routed.halves.iter().enumerate() {
            let tag = if h == 0 { "p" } else { "n" };
            let mut per_layer = serde_json::Map::new();
            // Written runs numbered without gaps (ryueda 8.D).
            for (k, run) in runs.iter().filter(|r| !r.ops.is_empty()).enumerate() {
                let asked = prefix.map(|x| format!("{x}-{tag}{k}"));
                let tid = new_id(asked.as_deref(), "track", |s| {
                    taken_t.contains(s) || made_t.contains(s)
                })?;
                made_t.insert(tid.to_string());
                let lname = CopperLayer::at(run.layer, n);
                let t = track_file(&halves[h], lname, run.width, run.start, &run.ops, false);
                let len = ryu_route::length::edges(&run.edges);
                let e = per_layer.entry(lname.short()).or_insert(json!(0));
                *e = json!(e.as_i64().unwrap_or(0) + len);
                w.put(route_path(&id, TRACKS, &tid), &t, TRACK_KIND);
                ours.insert(format!("{id}:track/{tid}"));
                tracks.push(json!({"id": tid, "reference": format!("{id}:track/{tid}"), "track": super::file::value(&t, TRACK_KIND), "length_nm": len}));
            }
            lengths.insert(halves[h].clone(), Value::Object(per_layer));
            for (k, (at, lo, hi)) in routed.vias[h].iter().enumerate() {
                let asked = prefix.map(|x| format!("{x}-{tag}v{k}"));
                let vid = new_id(asked.as_deref(), "via", |s| {
                    taken_v.contains(s) || made_v.contains(s)
                })?;
                made_v.insert(vid.to_string());
                let through = (*lo, *hi) == (0, n - 1);
                let v = Via {
                    backdrill: None,
                    layers: Default::default(),
                    unused: Default::default(),
                    net: halves[h].clone(),
                    at: [at.x, at.y],
                    drill_nm: via.drill_nm,
                    diameter_nm: via.diameter_nm,
                    from: (!through).then(|| CopperLayer::at(*lo, n)),
                    to: (!through).then(|| CopperLayer::at(*hi, n)),
                    locked: false,
                };
                w.put(route_path(&id, VIAS, &vid), &v, VIA_KIND);
                ours.insert(format!("{id}:via/{vid}"));
                vias.push(json!({"id": vid, "reference": format!("{id}:via/{vid}"), "via": super::file::value(&v, VIA_KIND)}));
            }
        }
        let shoved = shoved_writes(b, &id, &routed.shoved, &mut w, &mut ours)?;
        let mut made = json!({
            "pair": halves,
            "tracks": tracks,
            "vias": vias,
            "length_nm": lengths,
            "uncoupled_nm": {halves[0].clone(): routed.uncoupled[0], halves[1].clone(): routed.uncoupled[1]},
        });
        if !shoved.is_empty() {
            made["shoved"] = json!(shoved);
        }
        Ok(Laid { w, ours, made })
    };
    let what = format!("board {id} pair {} {}", halves[0], halves[1]);
    // Laid, its vias kept off the references, and certified.
    let whole = |session: &mut Session, ways: [Option<Exit>; 2]| -> Result<Value> {
        let mut laid = lay(session, asked_pitch.value, ways)?;
        // ryueda 17.D's round 2: vias at ryueda's default pitch can cut the
        // plane under the other half. Widened a quarter via at a time until
        // they void nothing; a pitch the rules set is kept, and refused by
        // the certificate if it voids.
        let mut voided = if has_vias {
            voids(session, &id, &laid, &before)?
        } else {
            Vec::new()
        };
        if !voided.is_empty() && asked_pitch.source == "ryueda" {
            let step = (via.diameter_nm / 4).max(1);
            for k in 1..=VIA_PITCH_STEPS {
                let pitch = asked_pitch.value + k * step;
                let Ok(wider) = lay(session, pitch, ways) else {
                    continue;
                };
                if voids(session, &id, &wider, &before)?.is_empty() {
                    laid = wider;
                    laid.made["via_pitch_nm"] =
                        json!({"value": pitch, "widened_from": asked_pitch.value});
                    voided.clear();
                    break;
                }
            }
        }
        // A pair whose vias still void a reference is refused, as the
        // certificate refuses an error it adds.
        if let Some(first) = voided.first() {
            // ryueda 23.D: `by` is the pair's own via that made the void,
            // `vias` all of them, as route's and fanout's refusals give.
            let mut vias: Vec<String> = voided
                .iter()
                .flat_map(super::routecmd::caused_by)
                .filter(|r| laid.ours.contains(r))
                .collect();
            vias.sort();
            vias.dedup();
            let by = vias.first().cloned().unwrap_or_default();
            return Err(Error::new(
                Code::RouteBlocked,
                format!("DRC refuses the pair: {}", first.message),
            )
            .with("by", by)
            .with("vias", &vias)
            .with("findings", &voided)
            .with(
                "fix",
                "move the via step, or widen pair.via_pitch (board rules set B pair.via_pitch=…)",
            ));
        }
        // A straight way out isn't worth an error of the pair's own rules:
        // pads nearer than the pair's gap hold the halves too near.
        let judge = if ways == [None, None] {
            certify
        } else {
            certify_refusing_pair_errors
        };
        judge(session, &id, &what, laid.w, &laid.ours, &before)?;
        Ok(laid.made)
    };
    // Both ends straight, else the one that can be, else each as its
    // fan-out leg goes; the last one's refusal is the pair's.
    let both = [
        ends[0].as_ref().ok().copied(),
        ends[1].as_ref().ok().copied(),
    ];
    let mut tries = vec![both, [both[0], None], [None, both[1]], [None, None]];
    tries.dedup();
    let mut refused: [Option<String>; 2] = [None, None];
    let mut made = Err(invalid("a pair needs a way to be laid", "net"));
    for ways in tries {
        made = whole(session, ways);
        match &made {
            Ok(_) => {
                for (k, w) in ways.iter().enumerate() {
                    if w.is_some() {
                        refused[k] = None;
                    }
                }
                break;
            }
            Err(e) => {
                for (k, w) in ways.iter().enumerate() {
                    if w.is_some() {
                        refused[k] = Some(e.message.clone());
                    }
                }
            }
        }
    }
    let mut made = made?;
    let mut bent = Vec::new();
    for (k, pads) in [&from_pads, &to_pads].into_iter().enumerate() {
        let whys = match (&ends[k], &refused[k]) {
            (Err(whys), _) => whys.clone(),
            (Ok(_), Some(why)) => pads
                .iter()
                .map(|p| (p.reference.clone(), why.clone()))
                .collect(),
            (Ok(_), None) => Vec::new(),
        };
        for (pad, why) in whys {
            bent.push(json!({"pad": pad, "laid": false, "why": why}));
        }
    }
    if !bent.is_empty() {
        made["straight"] = json!(bent);
    }
    Ok(answer(session, &id, made, before))
}
