//! `board pair` (ryueda 8.C, design 1036): a differential pair routed as
//! one coupled path from the schematic's `pair` intent. The agent names
//! either half, the parts at each end, the layers, the vias and the
//! waypoints; `ryu_route::pair` builds the centreline and both halves;
//! the would-be write is judged by DRC through the shared certificate.

use std::collections::BTreeSet;

use ryu_board::geom::Point;
use ryu_route::pair::PairAsk;
use ryu_route::shove::Caps;
use serde_json::{Value, json};

use super::cmd::board_of;
use super::file::{CopperLayer, TRACK_KIND, TRACKS, VIA_KIND, VIAS, Via, route_path};
use super::route::{answer, field, named_layer, net_of, nets, positive, start};
use super::routecmd::{
    DETOUR_FACTOR, certify, invalid, mode, posture_of, refusal, shoved_writes, steps_of, track_file,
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
) -> Result<([Point; 2], Vec<usize>, Vec<usize>)> {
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
    let mut at = [Point::new(0, 0); 2];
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
                at[k] = one.at;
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
    Ok((at, a, b))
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
    let (from, from_a, from_b) = pads_on(&check, &board_s, need("from")?, names, "from")?;
    let (to, to_a, to_b) = pads_on(&check, &board_s, need("to")?, names, "to")?;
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
    if corners == ryu_route::leg::Corners::Any {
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
    if corners == ryu_route::leg::Corners::Arc && radius < least {
        return Err(invalid(
            format!(
                "--radius must be at least {least} nm: the inside half's arc keeps a width's room"
            ),
            "radius",
        ));
    }
    let has_vias = steps
        .iter()
        .any(|x| matches!(x, ryu_route::route::Step::Via { .. }));
    let asked_pitch = per[layer].via_pitch.clone();
    let prefix = field(ask, "id").and_then(Value::as_str).map(str::to_owned);
    drop(check);
    let lay = |session: &mut Session, via_pitch: i64| -> Result<Laid> {
        let check = session.board_check(&id)?;
        let p = session.project();
        let b = &p.boards[&id];
        let world_stage = crate::profile::stage("pair.world");
        let world = RouteWorld::new(&check).shoving(mode == ryu_route::route::Mode::Shove);
        drop(world_stage);
        let rnets = [world.net_or_new(&halves[0]), world.net_or_new(&halves[1])];
        let route_stage = crate::profile::stage("pair.route");
        let routed = ryu_route::neck::route_pair_necked(
            &PairAsk {
                nets: rnets,
                from,
                to,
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
    let mut laid = lay(session, asked_pitch.value)?;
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
            let Ok(wider) = lay(session, pitch) else {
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
    let what = format!("board {id} pair {} {}", halves[0], halves[1]);
    certify(session, &id, &what, laid.w, &laid.ours, &before)?;
    let made = laid.made;
    Ok(answer(session, &id, made, before))
}
