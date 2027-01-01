//! `board lanes` (design 1731, ryueda 24.B): the nets an agent names laid
//! as parallel lanes at one pitch along its waypoints, one change. The
//! band is `ryu_route::lanes`' and never bends round anything. Each
//! lane's entry (its start to the band) and exit (the band to its end)
//! are `board route`'s own routes, searched where refused, over the band
//! as staged. The whole is judged by DRC and kept, or nothing is: this
//! chooses no net, moves no other route's topology and retries no order.

use std::collections::BTreeSet;

use ryu_board::geom::Point;
use ryu_copper::measure::{self, Body, Verdict};
use ryu_route::lanes::{self, LANES_MAX};
use ryu_route::leg::Corners;
use ryu_route::route::Mode;
use ryu_route::shove::Caps;
use ryu_route::world::Obstacles;
use serde_json::{Value, json};

use super::cmd::board_of;
use super::file::{CopperLayer, TRACK_KIND, TRACKS, route_path};
use super::route::{Before, answer, field, named_layer, net_list, net_of, nets, positive, start};
use super::routecmd::{
    Anchor, Ctx, ROUTING_GRID_NM, SEARCHED, added_errors, anchor, attempt, certify_refusing_voids,
    connection_ends, corners_for, corners_of, invalid, mode, off_rule, posture_of, pt, refusal,
    rule_layers, search_layers_of, searched, shoved_writes, track_file, via_style_of, void_refusal,
    voids_of,
};
use super::routeworld::{RouteKey, RouteWorld, track_need};
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::session::Session;
use crate::write::{Writes, new_id};

/// One lane, resolved: its net, its ends (none with `--ends free`), its
/// track's width on the band's layer.
struct Lane {
    net: String,
    ends: Option<(Anchor, Anchor)>,
    width: i64,
    /// What set the width: a rule's source, or `--width`.
    rule: String,
}

/// `board lanes`: a band of lanes with their entries and exits, all legal
/// or refused.
pub fn lanes(
    session: &mut Session,
    board: &str,
    ask: &Value,
    expected: Option<&str>,
) -> Result<Value> {
    // Its refusals name nets by name, as DRC's findings do (#1757).
    lanes_by_id(session, board, ask, expected)
        .map_err(|e| super::drc::error_named_on(session, board, e))
}

fn mm(v: i64) -> String {
    crate::textconv::mm(v)
}

/// A net asked for, and its `from` and `to` as given.
type Asked = (String, Option<Value>, Option<Value>);

/// The nets asked for, each with its ends as given. One entry with no
/// ends may name several, comma-separated (#1706).
fn asked_nets(ask: &Value, known: &super::route::Nets, design: &Id) -> Result<Vec<Asked>> {
    let mut out: Vec<Asked> = Vec::new();
    for l in field(ask, "nets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let text = field(l, "net")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("each lane needs its net", "net"))?;
        let (from, to) = (field(l, "from").cloned(), field(l, "to").cloned());
        if from.is_none() && to.is_none() {
            for n in net_list(known, design, &[text.to_owned()])? {
                out.push((n, None, None));
            }
        } else {
            out.push((net_of(known, design, text)?, from, to));
        }
    }
    if out.len() < 2 || out.len() > LANES_MAX {
        return Err(invalid(
            format!(
                "lanes are 2 to {LANES_MAX} nets, not {}: repeat --net (one net alone is `board route`)",
                out.len()
            ),
            "net",
        )
        .with("value", out.len()));
    }
    let mut seen = BTreeSet::new();
    for (n, _, _) in &out {
        if !seen.insert(n) {
            return Err(
                invalid(format!("net {n} is named twice: one lane a net"), "net")
                    .with("net", n.as_str()),
            );
        }
    }
    Ok(out)
}

/// The two ends of `net`'s one open connection, the one nearer `first`
/// (the band's first waypoint) first; refused when it has none or several.
fn open_ends(
    check: &super::drc::BoardCheck,
    board: &str,
    net: &str,
    n: usize,
    first: Point,
) -> Result<(Anchor, Anchor)> {
    let all: Vec<_> = check
        .conn
        .report
        .opens
        .iter()
        .filter(|o| o.net == net)
        .flat_map(|o| super::connect::connections(&check.conn, o))
        .collect();
    if let [one] = all.as_slice() {
        let (a, b) = connection_ends(check, net, one, n);
        let d = |p: Point| {
            let v = p.minus(first);
            v.0 * v.0 + v.1 * v.1
        };
        return Ok(if d(b.at) < d(a.at) { (b, a) } else { (a, b) });
    }
    let local = |t: &str| t.strip_prefix(&format!("{board}:")).unwrap_or(t).to_owned();
    let list: Vec<Value> = all
        .iter()
        .map(|x| {
            let (a, b) = connection_ends(check, net, x, n);
            json!({"from": local(&a.text), "to": local(&b.text)})
        })
        .collect();
    let what = if list.is_empty() {
        "no open connection".to_owned()
    } else {
        format!("{} open connections", list.len())
    };
    Err(invalid(
        format!(
            "net {net} has {what}: say which ends its lane joins (--from and --to, one a --net in order), or lay the band alone (--ends free)"
        ),
        "from",
    )
    .with("net", net)
    .with("wanted", list))
}

fn lanes_by_id(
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
    let rules = &check.rules;
    let asked = asked_nets(ask, &*nets(p, &file.design)?, &file.design)?;
    let free = field(ask, "ends").and_then(Value::as_str) == Some("free");
    if free && asked.iter().any(|(_, f, t)| f.is_some() || t.is_some()) {
        return Err(invalid(
            "--ends free lays the band alone: leave out --from and --to, or --ends free",
            "ends",
        ));
    }
    let by_ends = match field(ask, "order").and_then(Value::as_str) {
        None => !free,
        Some("ends") if free => {
            return Err(invalid(
                "--order ends reads the nets' ends, and --ends free gives none: --order given",
                "order",
            ));
        }
        Some(o) => o == "ends",
    };
    let mut points: Vec<Point> = Vec::new();
    for v in field(ask, "through")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        points.push(pt(crate::coord::point(v, unit)?));
    }
    if points.len() < 2 {
        return Err(invalid(
            "a band needs two waypoints or more (--through X,Y): where it starts and where it ends",
            "through",
        ));
    }
    if let Some(w) = points.windows(2).find(|w| w[0] == w[1]) {
        return Err(invalid(
            format!("two waypoints in a row are {}, {}", mm(w[0].x), mm(w[0].y)),
            "through",
        ));
    }
    // The band's own corners: 45, or 90 when asked or every net's rule is.
    let corners = if field(ask, "corners").is_some() {
        corners_of(ask)?
    } else {
        let mut all90 = true;
        for (net, _, _) in &asked {
            all90 &= corners_for(ask, rules, net)? == Corners::Deg90;
        }
        if all90 {
            Corners::Deg90
        } else {
            Corners::Deg45
        }
    };
    if matches!(corners, Corners::Arc | Corners::Any) {
        return Err(invalid("a band's corners are 45 or 90", "corners").with("known", ["45", "90"]));
    }
    let posture = posture_of(ask)?;
    let mode = mode(ask)?;
    let layer = match field(ask, "layer").and_then(Value::as_str) {
        Some(l) => named_layer(l, n, "layer")?.index(n).expect("a named layer"),
        None => 0,
    };
    let given = field(ask, "width")
        .map(|v| positive(v, unit, "width"))
        .transpose()?;
    let mut all: Vec<Lane> = Vec::new();
    for (net, from, to) in asked {
        off_rule(rules, &net, n, layer, "layer")?;
        let ends = match (from, to) {
            _ if free => None,
            (Some(f), Some(t)) => {
                let e = (
                    anchor(&f, unit, &board_s, &check, n)?,
                    anchor(&t, unit, &board_s, &check, n)?,
                );
                for a in [&e.0, &e.1] {
                    if let Some(an) = &a.net
                        && *an != net
                    {
                        return Err(Error::new(
                            Code::RouteNetMismatch,
                            format!("{} is on {an}, not {net}", a.text),
                        )
                        .with("anchor", a.text.as_str())
                        .with("net", net.as_str())
                        .with("anchor_net", an.as_str()));
                    }
                }
                Some(e)
            }
            (None, None) => Some(open_ends(&check, &board_s, &net, n, points[0])?),
            (f, _) => {
                let missing = if f.is_none() { "from" } else { "to" };
                return Err(invalid(
                    format!("net {net} has one end given: give its --{missing} too, or neither"),
                    missing,
                )
                .with("net", net.as_str()));
            }
        };
        let (width, rule) = match given {
            Some(w) => (w, "--width".to_owned()),
            None => {
                let r = rules.track_width_on(Some(net.as_str()), layer);
                (r.value, r.source)
            }
        };
        all.push(Lane {
            net,
            ends,
            width,
            rule,
        });
    }
    let centre = lanes::centreline(&points, posture, corners);
    if by_ends {
        let at = |end: usize| -> Vec<Point> {
            all.iter()
                .filter_map(|l| l.ends.as_ref())
                .map(|(f, t)| if end == 0 { f.at } else { t.at })
                .collect()
        };
        let order = lanes::order(&centre, &at(0), &at(1)).map_err(|pairs| {
            let named: Vec<[&str; 2]> = pairs
                .iter()
                .map(|&(i, j)| [all[i].net.as_str(), all[j].net.as_str()])
                .collect();
            Error::new(
                Code::RouteCrosses,
                format!(
                    "the lanes would cross: {} start on one side of each other and end on the other",
                    named
                        .iter()
                        .map(|[a, b]| format!("{a} and {b}"))
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
            )
            .with("pairs", json!(named))
            .with(
                "fix",
                "give the order yourself, left to right (--order given), and let the entries and exits change layer; or leave one of each pair out and route it alone",
            )
        })?;
        let mut slots: Vec<Option<Lane>> = all.into_iter().map(Some).collect();
        all = order
            .into_iter()
            .map(|i| slots[i].take().expect("an order names each lane once"))
            .collect();
    }
    let all = all;
    // The pitch: what the neediest pair of neighbours needs.
    let needs: Vec<i64> = all
        .windows(2)
        .map(|w| track_need(&check, &w[0].net, &w[1].net, layer))
        .collect();
    let (least, tightest) = all
        .windows(2)
        .zip(&needs)
        .enumerate()
        .map(|(i, (w, need))| ((w[0].width + w[1].width + 1) / 2 + need, i))
        .max_by_key(|&(v, i)| (v, std::cmp::Reverse(i)))
        .expect("two lanes");
    let pair = [all[tightest].net.as_str(), all[tightest + 1].net.as_str()];
    let (pitch, pitch_nm) = match field(ask, "pitch") {
        Some(v) => {
            let v = positive(v, unit, "pitch")?;
            if v < least {
                return Err(invalid(
                    format!(
                        "--pitch {} is under the {} that {} and {} need side by side",
                        mm(v),
                        mm(least),
                        pair[0],
                        pair[1]
                    ),
                    "pitch",
                )
                .with("value", v)
                .with("wanted", least)
                .with("nets", pair));
            }
            (v, json!({"value": v, "source": "given"}))
        }
        None => {
            let v = (least + ROUTING_GRID_NM - 1) / ROUTING_GRID_NM * ROUTING_GRID_NM;
            (v, json!({"value": v, "source": "rules", "pair": pair}))
        }
    };
    let widths: Vec<i64> = all.iter().map(|l| l.width).collect();
    let paths = lanes::band(&centre, &widths, pitch, &|i, _| needs[i]).map_err(|t| {
        invalid(
            format!(
                "the turn at {}, {} is too tight for {}, {} off the centreline: move the waypoints there apart",
                mm(t.at.x),
                mm(t.at.y),
                all[t.lane].net,
                mm(t.offset)
            ),
            "through",
        )
        .with("at", [t.at.x, t.at.y])
        .with("net", all[t.lane].net.as_str())
    })?;
    // Each tail's route, resolved while the check is held.
    let mut tails: Vec<Option<[Ctx; 2]>> = Vec::new();
    for (l, path) in all.iter().zip(&paths) {
        let Some((from, to)) = &l.ends else {
            tails.push(None);
            continue;
        };
        let net = &l.net;
        let own = |l: usize| given.unwrap_or_else(|| rules.track_width_on(Some(net), l).value);
        let each: Vec<i64> = (0..n).map(own).collect();
        let via = via_style_of(rules, net, None)?.map_or_else(
            || rules.via_default(Some(net)).0,
            |s| super::rules::ViaRule {
                drill_nm: s.drill_nm,
                diameter_nm: s.diameter_nm,
            },
        );
        // It starts on the band's layer where the pad is on it.
        let from_layer = match from.layers.as_slice() {
            ls if ls.is_empty() || ls.contains(&layer) => layer,
            ls => ls[0],
        };
        off_rule(rules, net, n, from_layer, "from")?;
        let base = Ctx {
            id: id.clone(),
            net: net.clone(),
            from: from.at,
            to: path[0],
            ends: vec![layer],
            layer: from_layer,
            n,
            radius: 3 * each[from_layer],
            widths: each,
            via,
            corners: corners_for(ask, rules, net)?,
            posture,
            // Only the band pushes: a tail that did could move a lane, or
            // what another tail moved.
            mode: if mode == Mode::Strict {
                Mode::Strict
            } else {
                Mode::Walkaround
            },
            prefix: None,
            blind: check.preset.blind_vias,
            sides: Vec::new(),
            rule_layers: rule_layers(rules, net, n).map(|(m, _, s)| (m, s)),
            search_layers: search_layers_of(ask, rules, net, n, mode != Mode::Strict)?,
            by_net: false,
        };
        let exit = Ctx {
            from: *path.last().expect("a lane's points"),
            to: to.at,
            ends: if to.layers.is_empty() {
                vec![layer]
            } else {
                to.layers.clone()
            },
            layer,
            radius: 3 * base.widths[layer],
            ..base.clone()
        };
        tails.push(Some([base, exit]));
    }
    if free && field(ask, "search_layers").is_some() {
        return Err(invalid(
            "--search-layers names where entries and exits may go, and --ends free lays none",
            "search_layers",
        ));
    }
    drop(check);
    let prefix = field(ask, "id").and_then(Value::as_str).map(str::to_owned);
    if let Some(x) = &prefix {
        Id::parse(x, "track")?;
    }
    let band = Band {
        id: &id,
        layer,
        n,
        mode,
        prefix: prefix.as_deref(),
        lanes: &all,
        paths: &paths,
        widths: &widths,
        pitch: &pitch_nm,
    };
    // Staged: a dry run of its own (inside the request's, when it is one)
    // that the band and then each tail are certified into, so each is
    // judged and routed over what came before. Refused, nothing is left.
    let alone = !session.is_dry();
    let outer = if !alone {
        Some(session.nest_dry())
    } else {
        session.begin_dry();
        None
    };
    let made = band.lay(session, &tails, &before);
    match outer {
        Some(o) => session.unnest_dry(o, made.is_ok()),
        None if made.is_err() => session.end_dry(),
        None => {}
    }
    let mut made = made?;
    if alone {
        crate::write::keep(session)?;
    }
    made["pitch_nm"] = pitch_nm;
    made["order"] = json!(if by_ends { "ends" } else { "given" });
    made["ends"] = json!(if free { "free" } else { "anchors" });
    Ok(answer(session, &id, made, before))
}

/// A band resolved, ready to stage.
struct Band<'a> {
    id: &'a Id,
    layer: usize,
    n: usize,
    mode: Mode,
    prefix: Option<&'a str>,
    /// Left to right, as `paths` and `widths`.
    lanes: &'a [Lane],
    paths: &'a [Vec<Point>],
    widths: &'a [i64],
    /// The pitch as it is answered: its value, its source and, from the
    /// rules, the two lanes that set it.
    pitch: &'a Value,
}

/// What a lane's two ends are on before the band is laid, by board
/// reference: the object the end names, or for a bare point all of the
/// net's copper that a track ending there would touch (none, off copper).
type EndsOn = [BTreeSet<String>; 2];

/// A band staged: each lane's answer, every reference written, what was
/// pushed, and what each lane's ends are on.
type Staged = (Vec<Value>, BTreeSet<String>, Vec<Value>, Vec<EndsOn>);

/// The first of `chain` that touches nothing of the one before it, each
/// a set of board references: copper to copper on one layer, exactly.
fn loose(check: &super::drc::BoardCheck, chain: &[BTreeSet<String>]) -> Option<usize> {
    let bodies = check.conn.copper.bodies();
    let of = |refs: &BTreeSet<String>| -> Vec<(usize, &Body)> {
        refs.iter()
            .flat_map(|r| check.conn.built.keys_named(r))
            .filter_map(|k| Some((bodies.layer(k)?, bodies.body(k)?)))
            .collect()
    };
    let all: Vec<_> = chain.iter().map(of).collect();
    (1..all.len()).find(|&i| {
        !all[i - 1].iter().any(|(la, a)| {
            all[i]
                .iter()
                .any(|(lb, b)| la == lb && measure::touches(a, b) != Verdict::No)
        })
    })
}

/// What of a lane was refused, beside its net.
fn part(e: Error, net: &str, part: &str) -> Error {
    e.with("net", net).with("part", part)
}

/// Every reference a try's answer made (its tracks and vias).
fn references(made: &Value) -> impl Iterator<Item = String> + '_ {
    ["tracks", "vias"]
        .into_iter()
        .flat_map(|k| made[k].as_array().into_iter().flatten())
        .filter_map(|t| t["reference"].as_str().map(str::to_owned))
}

impl Band<'_> {
    /// The band, then each lane's entry and exit left to right, staged in
    /// the session's dry run, and the whole judged against `before`.
    fn lay(
        &self,
        session: &mut Session,
        tails: &[Option<[Ctx; 2]>],
        before: &Before,
    ) -> Result<Value> {
        let (mut answers, mut ours, shoved, ends) = self.stage(session, before)?;
        for ((l, t), a) in self.lanes.iter().zip(tails).zip(&mut answers) {
            let Some(t) = t else { continue };
            for (ctx, name) in t.iter().zip(["entry", "exit"]) {
                let mut ctx = ctx.clone();
                ctx.prefix = self.prefix.map(|p| {
                    let end = if name == "entry" { "in" } else { "out" };
                    format!("{p}-{}-{end}", super::fanoutcmd::pad_slug(&l.net))
                });
                let made = self
                    .tail(session, &ctx, before)
                    .map_err(|e| self.tail_refused(e, &l.net, name))?;
                ours.extend(references(&made));
                a[name] = made;
            }
        }
        // Each step was judged by what it added itself; the whole is
        // judged once more, as one write.
        let check = session.board_check(self.id)?;
        let old = before.as_deref().unwrap_or(&[]);
        if let Some(e) = void_refusal(&voids_of(&check.findings, &ours, before), &ours) {
            return Err(e);
        }
        if let Some(first) = added_errors(old, &check.findings, &ours).first() {
            let by = first.refs.iter().find(|r| !ours.contains(*r)).cloned();
            return Err(Error::new(
                Code::RouteBlocked,
                format!("DRC refuses the lanes: {}", first.message),
            )
            .with("by", by.unwrap_or_default())
            .with("findings", [first]));
        }
        let joined_stage = crate::profile::stage("lanes.joined");
        for ((l, a), on) in self.lanes.iter().zip(&answers).zip(&ends) {
            self.joined(&check, l, a, on)?;
        }
        drop(joined_stage);
        drop(check);
        let mut made = json!({"lanes": answers});
        if !shoved.is_empty() {
            made["shoved"] = json!(shoved);
        }
        Ok(made)
    }

    /// Refuses a lane that isn't joined end to end: the last line behind
    /// the holds, since an entry or exit that ends on nothing is only a
    /// warning to DRC (#2169's reviews). What its start was on, its entry,
    /// its track in the band, its exit and what its end was on must each
    /// touch the next.
    fn joined(
        &self,
        check: &super::drc::BoardCheck,
        l: &Lane,
        a: &Value,
        [from, to]: &EndsOn,
    ) -> Result<()> {
        let own = |v: &Value| references(v).collect::<BTreeSet<String>>();
        let (chain, names): (Vec<_>, Vec<_>) = [
            (from.clone(), "entry"),
            (own(&a["entry"]), "entry"),
            (own(a), "band"),
            (own(&a["exit"]), "exit"),
            (to.clone(), "exit"),
        ]
        .into_iter()
        .filter(|(refs, _)| !refs.is_empty())
        .unzip();
        let Some(i) = loose(check, &chain) else {
            return Ok(());
        };
        let first = |refs: &BTreeSet<String>| refs.first().cloned().unwrap_or_default();
        let (x, y) = (first(&chain[i - 1]), first(&chain[i]));
        // The end's own object, where one is the loose side.
        let by = if i + 1 == chain.len() { &y } else { &x };
        Err(part(
            Error::new(
                Code::RouteBlocked,
                format!("the lane of {} isn't joined: {x} and {y} don't touch", l.net),
            )
            .with("by", by.as_str())
            .with(
                "fix",
                "name the ends as objects (--from and --to: a pad, via/<id> or track/<id>:end), or lay the band alone (--ends free) and route its ends yourself",
            ),
            &l.net,
            names[i],
        ))
    }

    /// The band's tracks, and what they pushed, certified as one write.
    fn stage(&self, session: &mut Session, before: &Before) -> Result<Staged> {
        let id = self.id;
        let check = session.board_check(id)?;
        let world = RouteWorld::new(&check).shoving(self.mode == Mode::Shove);
        let rnets: Vec<u32> = self
            .lanes
            .iter()
            .map(|l| world.net_or_new(&l.net))
            .collect();
        // What the entries and exits will be laid to stays where it is:
        // the object each end names, by its reference and never by its
        // point, which may be rounded off it.
        let mut ends: Vec<EndsOn> = Vec::new();
        let mut holds: Vec<RouteKey> = Vec::new();
        for (l, &net) in self.lanes.iter().zip(&rnets) {
            let on = |a: &Anchor, holds: &mut Vec<RouteKey>| -> BTreeSet<String> {
                if let Some(r) = &a.object {
                    let keys = check.conn.built.keys_named(r);
                    holds.extend(keys.cloned().map(RouteKey::Copper));
                    return BTreeSet::from([r.clone()]);
                }
                let mut met = world.near(self.layer, &Body::stroke(a.at, a.at, l.width), 0);
                met.retain(|it| it.net == Some(net));
                // Beside copper that never moves the end stays joined.
                if met.iter().all(|it| !it.fixed) {
                    holds.extend(met.iter().map(|it| it.key.clone()));
                }
                met.iter().map(|it| world.reference(&it.key)).collect()
            };
            ends.push(match &l.ends {
                Some((f, t)) => [on(f, &mut holds), on(t, &mut holds)],
                None => EndsOn::default(),
            });
        }
        let route_stage = crate::profile::stage("lanes.band");
        let laid = lanes::lay(
            self.paths,
            &rnets,
            self.widths,
            self.layer,
            self.mode,
            Caps::DEFAULT,
            &holds,
            &world,
            &world,
        )
        .map_err(|(k, r)| self.band_refused(refusal(&world, r), k))?;
        drop(route_stage);
        let b = &session.project().boards[id];
        let taken: BTreeSet<String> = b.tracks.keys().map(ToString::to_string).collect();
        let mut made_ids = BTreeSet::new();
        let (mut w, mut ours, mut answers) = (Writes::default(), BTreeSet::new(), Vec::new());
        let lname = CopperLayer::at(self.layer, self.n);
        for (k, (l, run)) in self.lanes.iter().zip(&laid.runs).enumerate() {
            let asked = self
                .prefix
                .map(|p| format!("{p}-{}-0", super::fanoutcmd::pad_slug(&l.net)));
            let tid = new_id(asked.as_deref(), "track", |s| {
                taken.contains(s) || made_ids.contains(s)
            })?;
            made_ids.insert(tid.to_string());
            let t = track_file(&l.net, lname, run.width, run.start, &run.ops, false);
            let len = ryu_route::length::edges(&run.edges);
            w.put(route_path(id, TRACKS, &tid), &t, TRACK_KIND);
            let reference = format!("{id}:track/{tid}");
            ours.insert(reference.clone());
            answers.push(json!({
                "net": l.net,
                "lane": k,
                "tracks": [{"id": tid, "reference": reference, "track": super::file::value(&t, TRACK_KIND), "length_nm": len}],
                "length_nm": len,
            }));
        }
        let shoved = shoved_writes(b, id, &laid.shoved, &mut w, &mut ours)?;
        drop(world);
        drop(check);
        certify_refusing_voids(session, id, &format!("board {id} lanes"), w, &ours, before)
            .map_err(|e| {
                // The lane DRC's first finding names, else the first.
                let named = e.details.get("findings").map(Value::to_string);
                let k = (0..self.lanes.len())
                    .find(|&k| {
                        let r = answers[k]["tracks"][0]["reference"].as_str();
                        r.is_some_and(|r| {
                            named
                                .as_ref()
                                .is_some_and(|n| n.contains(&format!("\"{r}\"")))
                        })
                    })
                    .unwrap_or(0);
                self.band_refused(e, k)
            })?;
        Ok((answers, ours, shoved, ends))
    }

    /// One tail: as asked, else searched (never in strict mode); nothing
    /// when the lane's end is on its anchor already.
    fn tail(&self, session: &mut Session, ctx: &Ctx, before: &Before) -> Result<Value> {
        let on_layer = ctx.ends.contains(&ctx.layer);
        if ctx.from == ctx.to && on_layer {
            return Ok(json!({"tracks": [], "vias": [], "length_nm": {}}));
        }
        let search = ctx.mode != Mode::Strict;
        let e = if on_layer {
            match attempt(session, ctx, Vec::new(), before) {
                Ok(made) => return Ok(made),
                Err(e) => e,
            }
        } else {
            Error::new(
                Code::RouteBlocked,
                format!(
                    "it starts on {} and ends on another layer, and strict mode places no via",
                    CopperLayer::at(ctx.layer, self.n).short()
                ),
            )
        };
        if search && SEARCHED.contains(&e.code) {
            searched(session, ctx, e, before)
        } else {
            Err(e)
        }
    }

    /// How much room the band asks, and what rule each lane's width is by:
    /// a band that fitted at narrower lanes may not at a pair's (#2385).
    fn room(&self) -> (Value, String) {
        let pitch = self.pitch["value"].as_i64().unwrap_or_default();
        let (first, last) = (self.widths[0], self.widths[self.widths.len() - 1]);
        let whole = pitch * (self.widths.len() as i64 - 1) + (first + last + 1) / 2;
        let lanes: Vec<Value> = (self.lanes.iter())
            .map(|l| json!({"net": l.net, "width_nm": l.width, "rule": l.rule}))
            .collect();
        let by = match self.pitch["pair"].as_array() {
            Some(two) => {
                let each: Vec<String> = (self.lanes.iter())
                    .filter(|l| two.iter().any(|n| *n == json!(l.net)))
                    .map(|l| format!("{} at {} ({})", l.net, mm(l.width), l.rule))
                    .collect();
                format!("set by {}", each.join(" beside "))
            }
            None => "as given".to_owned(),
        };
        (
            json!({"width_nm": whole, "pitch_nm": self.pitch, "lanes": lanes}),
            format!(
                "the band is {} wide, {} lanes {} apart centre to centre, {by}",
                mm(whole),
                self.lanes.len(),
                mm(pitch)
            ),
        )
    }

    fn band_refused(&self, mut e: Error, k: usize) -> Error {
        let (room, said) = self.room();
        e.message = format!("{}; {said}", e.message);
        part(e, &self.lanes[k].net, "band").with("band", room).with(
            "fix",
            "a band never goes round anything, and never pushes what its own lanes end on: move its waypoints, lay it on another --layer, or let it push the rest (--mode shove)",
        )
    }

    fn tail_refused(&self, e: Error, net: &str, name: &str) -> Error {
        let more = "lay the band alone (--ends free) and route this end yourself, or give the nets another order (--order given)";
        let fix = match e.details.get("fix").and_then(Value::as_str) {
            Some(f) => format!("{f}; or {more}"),
            None => more.to_owned(),
        };
        let mut e = part(e, net, name).with("fix", fix);
        e.message = format!("the {name} of {net}: {}", e.message);
        e
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::shapes::tests::{a_net, placed, placed_with};

    /// The holds keep every end where it is, so the command never gets
    /// here; the check itself, on tracks that meet and one 1 nm short.
    #[test]
    fn a_lane_that_ends_on_nothing_is_found_and_named() {
        let net = a_net(&placed().1);
        // 0.25 mm wide: `b` overlaps `a`'s end, `c` is 1 nm off `b`'s.
        let track = |id: &str, layer: &str, x: [i64; 2]| {
            (
                format!("boards/b/tracks/{id}.json"),
                format!(
                    r#"{{"format":2,"kind":"ryueda.track","layer":"{layer}","net":"{net}","points":[[{},9000000],[{},9000000]],"width_nm":250000}}"#,
                    x[0], x[1]
                ),
            )
        };
        let (_d, p, id) = placed_with(&[
            track("a", "top", [1_000_000, 2_000_000]),
            track("b", "top", [2_249_999, 3_000_000]),
            track("c", "top", [3_250_001, 4_000_000]),
            track("d", "bottom", [2_249_999, 3_000_000]),
        ]);
        let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let of = |t: &str| BTreeSet::from([format!("{id}:track/{t}")]);
        assert_eq!(loose(&check, &[of("a"), of("b")]), None);
        assert_eq!(loose(&check, &[of("a"), of("b"), of("c")]), Some(2));
        // Another layer's copper isn't touched, nor a thing that is gone.
        assert_eq!(loose(&check, &[of("a"), of("d")]), Some(1));
        assert_eq!(loose(&check, &[of("gone"), of("a")]), Some(1));

        let lane = Lane {
            net: net.clone(),
            ends: None,
            width: 250_000,
            rule: "test".into(),
        };
        let lanes = [lane];
        let pitch = json!({"value": 300_000, "source": "given"});
        let band = Band {
            id: &id,
            layer: 0,
            n: 2,
            mode: Mode::Shove,
            prefix: None,
            lanes: &lanes,
            paths: &[],
            widths: &[],
            pitch: &pitch,
        };
        let made = |t: &str| json!({"tracks": [{"reference": format!("{id}:track/{t}")}]});
        let on = |from: &str, to: &str| [of(from), of(to)];
        band.joined(&check, &lanes[0], &made("b"), &on("a", "a"))
            .unwrap();
        let e = band
            .joined(&check, &lanes[0], &made("b"), &on("a", "c"))
            .unwrap_err();
        assert_eq!(e.code, Code::RouteBlocked);
        assert_eq!(e.details["part"], "exit");
        assert_eq!(e.details["by"], format!("{id}:track/c"));
        let mut entered = made("b");
        entered["entry"] = made("a");
        let e = band
            .joined(&check, &lanes[0], &entered, &on("c", "b"))
            .unwrap_err();
        assert_eq!(e.details["part"], "entry");
        assert_eq!(e.details["by"], format!("{id}:track/c"));
        // Ends on no copper, or none asked for: the lane alone.
        band.joined(&check, &lanes[0], &made("b"), &EndsOn::default())
            .unwrap();
    }
}
