//! `board fanout` (ryueda 17.C, design 1358, #1591): pads escaped to
//! vias under the board's fanout rule. Each named pad gets one via and
//! the stub from the pad to it, at the escape pattern's site for its
//! array or else the via finder's; nothing else is routed, and no
//! connection is made but the pad's own to its via (the owner's line:
//! no autorouter, question 1886).
//!
//! Each pad's via and stub are built over the board with the earlier
//! pads' already in it (an overlay; nothing is written yet). The whole
//! set is then certified by DRC at once; a pad whose copper DRC names is
//! dropped and the rest certified again, at most [`FANOUT_ROUNDS`] times.
//! What certifies is written as one change; the rest is answered under
//! `left` (question 1888).

use std::collections::{BTreeMap, BTreeSet};

use ryu_board::geom::{Mdeg, Place, Point};
use ryu_copper::measure::{Body, BodyOptions, Verdict};
use ryu_route::escape::{self, Direction, Site};
use ryu_route::route::Step;
use ryu_route::world::{Blocks, Item, Obstacles, Overlay};
use serde_json::{Value, json};

use super::cmd::board_of;
use super::file::{CopperLayer, VIA_KIND, VIAS, Via, route_path};
use super::layout::Key;
use super::route::{Before, answer, field, named_layer, nets, start};
use super::routecmd::{Ctx, ROUTING_GRID_NM, Taken, build_over};
use super::routeworld::{RouteKey, RouteWorld};
use super::rules::{FanoutDirection, FanoutPads};
use super::sitecmd::{SITE_TRIES, ViaSiteRule};
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::session::Session;
use crate::write::{Writes, new_id};

/// How many times the set is certified, dropping the pads DRC names.
pub const FANOUT_ROUNDS: usize = 3;

fn invalid(msg: impl Into<String>, param: &str) -> Error {
    Error::new(Code::InvalidParam, msg.into()).with("param", param)
}

/// A pad's name as part of an ID (`--id`, ryueda 17.D): `U3/57` as
/// `u3-57`.
pub(crate) fn pad_slug(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            'a'..='z' | '0'..='9' | '_' | '-' => c,
            'A'..='Z' => c.to_ascii_lowercase(),
            _ => '-',
        })
        .collect()
}

/// The strings of `ask[key]`, a list (or absent).
fn list(ask: &Value, key: &str) -> Vec<String> {
    field(ask, key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// One pad to fan out, resolved before anything is built.
struct Pick {
    /// Its index in the check's pads.
    pad: usize,
    /// `U3/57`, as the answer names it.
    name: String,
    net: String,
    layer: usize,
    to_layer: usize,
    /// The pattern's site, in board coordinates.
    site: Option<Point>,
    direction: FanoutDirection,
    stub_max: i64,
    /// It may take its via in its own copper (`--via-in-pad`).
    in_pad: bool,
}

/// The pads a request names, in the order they are fanned.
struct Chosen {
    picks: Vec<Pick>,
    /// Pads named before those already on a via or track were set aside.
    considered: usize,
    /// Each part's recognised array, by designator.
    arrays: BTreeMap<String, &'static str>,
    /// A grid's outer-ring pads on nets that aren't planes: they escape
    /// on their own layer, so they take no via.
    surface: Vec<Value>,
}

/// One pad fanned: its files, references and answer.
struct Done {
    name: String,
    w: Writes,
    ours: BTreeSet<String>,
    answer: Value,
}

/// `board.fanout`: `ask` is `{parts?, nets?, classes?, layer?,
/// via_in_pad?}`, lists of strings but `layer`.
pub fn fanout(
    session: &mut Session,
    board: &str,
    ask: &Value,
    expected: Option<&str>,
) -> Result<Value> {
    let (id, before) = start(session, board, expected)?;
    let prefix = field(ask, "id").and_then(Value::as_str).map(str::to_owned);
    if let Some(p) = &prefix {
        Id::parse(p, "fanout")?;
    }
    let chosen = picks(session, &id, ask)?;
    if chosen.picks.is_empty() {
        return Err(Error::new(
            Code::FanoutNone,
            format!("no pad named on board {id} needs a fanout"),
        )
        .with("considered", chosen.considered)
        .with("left", Vec::<Value>::new()));
    }
    let (done, mut left) = fan_each(session, &id, &chosen.picks, prefix.as_deref())?;
    let (done, rounds) = certify_set(session, &id, done, &mut left, &before)?;
    if done.is_empty() {
        return Err(Error::new(
            Code::FanoutNone,
            format!("no pad named on board {id} could take a via"),
        )
        .with("considered", chosen.considered)
        .with("left", left));
    }
    let mut made = json!({
        "fanned": done.iter().map(|d| d.answer.clone()).collect::<Vec<_>>(),
        "left": left,
        "rounds": rounds,
    });
    if !chosen.arrays.is_empty() {
        made["arrays"] = json!(chosen.arrays);
    }
    if !chosen.surface.is_empty() {
        made["surface"] = json!(chosen.surface);
    }
    let mut v = answer(session, &id, made, before);
    silk_fixes(&mut v, &id);
    Ok(v)
}

/// A fanned via left under a designator (ryueda 23.D, #1764): its
/// `silk_over_via`'s first fix, the `--ref-at` that moves it, beside the
/// pad's `silk`.
fn silk_fixes(v: &mut Value, id: &Id) {
    let fixes: Vec<(String, Value)> = v["drc"]["added"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| f["code"] == "silk_over_via")
        .flat_map(|f| {
            let fix = f["details"]["fixes"][0]["command"].clone();
            f["refs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(move |r| (r.to_owned(), fix.clone()))
                .collect::<Vec<_>>()
        })
        .collect();
    for pad in v["fanned"].as_array_mut().into_iter().flatten() {
        if pad["silk"]["designator"] != true {
            continue;
        }
        let via = format!("{id}:via/{}", pad["via"]["id"].as_str().unwrap_or_default());
        if let Some((_, fix)) = fixes.iter().find(|(r, _)| *r == via) {
            pad["silk"]["fix"] = fix.clone();
        }
    }
}

/// The pads `ask` names: the parts' pads on plane nets (a pour on an
/// inner layer), or on the nets and classes named; without parts, every
/// pad of those nets. A pad already on a via or track of its net, or
/// left out by its fanout rule's `pads`, is set aside. Each part's pads
/// are recognised as an array in the part's own frame, and each chosen
/// pad's pattern site found. Ordered by occurrence, then pad order.
fn picks(session: &mut Session, id: &Id, ask: &Value) -> Result<Chosen> {
    let (parts_asked, nets_asked, classes) =
        (list(ask, "parts"), list(ask, "nets"), list(ask, "classes"));
    if parts_asked.is_empty() && nets_asked.is_empty() && classes.is_empty() {
        return Err(invalid(
            "name parts (U3), or give --net or --class",
            "parts",
        ));
    }
    let check = session.board_check(id)?;
    let p = session.project();
    let b = &p.boards[id];
    let file = board_of(b)?;
    let n = check.shapes.n();
    let pads = &check.shapes.pads;
    let all_nets = nets(p, &file.design)?;
    let (_, occs) = super::occ::occurrences(p, &file.design)?;
    let mut parts: BTreeSet<String> = BTreeSet::new();
    for r in &parts_asked {
        let o = super::occ::resolve(&occs, &file.design, r)?;
        if !b.placements.contains_key(&o.reference) {
            return Err(
                Error::new(Code::NotFound, format!("board {id} doesn't place {r}"))
                    .with("part", r.as_str()),
            );
        }
        parts.insert(o.reference.clone());
    }
    let mut named: BTreeSet<String> = BTreeSet::new();
    named.extend(super::route::net_list(
        &all_nets,
        &file.design,
        &nets_asked,
    )?);
    for c in &classes {
        let cid = Id::parse(c, "class")?;
        let of: Vec<&String> = check
            .rules
            .class_of
            .iter()
            .filter(|(_, k)| **k == cid)
            .map(|(net, _)| net)
            .collect();
        if of.is_empty() {
            return Err(invalid(
                format!("no net of board {id} is in class {c}"),
                "classes",
            ));
        }
        named.extend(of.into_iter().cloned());
    }
    // Plane nets: a pour on an inner layer; by net, its layers.
    let mut planes: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for po in b.pours.values().filter_map(|l| l.item.as_ref().ok()) {
        if let Some(l) = po.layer.index(n)
            && l > 0
            && l + 1 < n
        {
            planes.entry(po.net.clone()).or_default().push(l);
        }
    }
    let to_named = match field(ask, "layer").and_then(Value::as_str) {
        Some(l) => Some(named_layer(l, n, "layer")?.index(n).expect("a named layer")),
        None => None,
    };
    let board_s = id.to_string();
    let mut in_pad: BTreeSet<String> = BTreeSet::new();
    for r in list(ask, "via_in_pad") {
        let full = format!("{board_s}:{r}");
        if !pads.iter().any(|pd| pd.reference == full) {
            return Err(
                Error::new(Code::NotFound, format!("board {id} has no pad {r}"))
                    .with("reference", r.as_str())
                    .with("param", "via_in_pad"),
            );
        }
        in_pad.insert(full);
    }
    // The pads named, then those not yet on a via or track of their net.
    let items = &check.conn.built.layout.items;
    let opts = BodyOptions::default();
    let mut considered = 0usize;
    let mut chosen: Vec<usize> = Vec::new();
    for (k, pd) in pads.iter().enumerate() {
        let Some(net) = &pd.net else { continue };
        let part_ok = parts.is_empty() || parts.contains(&pd.occurrence);
        let net_ok = if named.is_empty() {
            planes.contains_key(net)
        } else {
            named.contains(net)
        };
        if !(part_ok && net_ok) {
            continue;
        }
        considered += 1;
        let layer = if pd.top { 0 } else { n - 1 };
        let body = Body::of_shape(&pd.copper, &opts);
        let on = check
            .conn
            .copper
            .bodies()
            .near_body(layer, &body, 0)
            .into_iter()
            .any(|x| {
                x.verdict == Verdict::Yes
                    && matches!(x.key, Key::Track(_) | Key::Via(..))
                    && items.get(&x.key).and_then(|it| it.net.as_ref()) == Some(net)
            });
        if !on {
            chosen.push(k);
        }
    }
    // Each part's pattern, over all its pads, in its own frame.
    let mut out = Chosen {
        picks: Vec::new(),
        considered,
        arrays: BTreeMap::new(),
        surface: Vec::new(),
    };
    let occs_chosen: BTreeSet<&str> = chosen
        .iter()
        .map(|&k| pads[k].occurrence.as_str())
        .collect();
    for occ in occs_chosen {
        let Some(Ok(pl)) = b.placements.get(occ).map(|l| l.item.as_ref()) else {
            continue;
        };
        let at = Point::new(pl.at[0], pl.at[1]);
        let to_part = Place {
            at: Point::ORIGIN,
            rot: Mdeg::new(-pl.rotation_mdeg),
            mirror: false,
            scale: None,
        };
        let to_board = Place {
            at,
            rot: Mdeg::new(pl.rotation_mdeg),
            mirror: false,
            scale: None,
        };
        let mine: Vec<usize> = (0..pads.len())
            .filter(|&k| pads[k].occurrence == occ)
            .collect();
        let local: Vec<escape::Pad> = mine
            .iter()
            .map(|&k| {
                let pd = &pads[k];
                let d = Point::new(pd.at.x - at.x, pd.at.y - at.y);
                // A pad turned a quarter from its part swaps its extents.
                let turned = (pd.rotation_mdeg - pl.rotation_mdeg).rem_euclid(180_000) != 0;
                let [w, h] = pd.size;
                escape::Pad {
                    at: to_part.point(d),
                    half: if turned {
                        [h / 2, w / 2]
                    } else {
                        [w / 2, h / 2]
                    },
                }
            })
            .collect();
        let refdes = occs
            .iter()
            .find(|o| o.reference == occ)
            .and_then(|o| o.refdes.clone())
            .unwrap_or_else(|| occ.to_owned());
        for &k in chosen.iter().filter(|&&k| pads[k].occurrence == occ) {
            let pd = &pads[k];
            let net = pd.net.clone().expect("a chosen pad has a net");
            let layer = if pd.top { 0 } else { n - 1 };
            let rule = check.rules.fanout_on(Some(&net), layer);
            let layers = pd.top as u8 + pd.bottom as u8 + pd.inner as u8;
            if rule.pads == FanoutPads::Smd && layers > 1 {
                continue;
            }
            let (via, _) = check.rules.via_default(Some(&net));
            let sizes = escape::Sizes {
                via: via.diameter_nm,
                gap: check.rules.clearance(Some(&net)).value,
                grid: ROUTING_GRID_NM,
            };
            let dir = match rule.direction {
                FanoutDirection::Out => Some(Direction::Out),
                FanoutDirection::In => Some(Direction::In),
                FanoutDirection::Pattern => Some(Direction::Pattern),
                FanoutDirection::Any => None,
            };
            let name = pd
                .reference
                .strip_prefix(&format!("{board_s}:"))
                .unwrap_or(&pd.reference)
                .to_owned();
            let mut site = None;
            if let Some(d) = dir {
                let (array, s) = escape::sites(&local, d, &sizes);
                if d == Direction::Pattern {
                    out.arrays.insert(refdes.clone(), array.name());
                }
                let i = mine.iter().position(|&x| x == k).expect("its own pad");
                match s[i] {
                    Site::Via(q) => site = Some(to_board.point(q)),
                    Site::Surface(_) if !planes.contains_key(&net) => {
                        out.surface.push(json!({"pad": name, "net": net}));
                        continue;
                    }
                    Site::Surface(q) => site = Some(to_board.point(q)),
                    Site::Find => {}
                }
            }
            // --layer, else the net's nearest plane, else the far side.
            let to_layer = to_named.unwrap_or_else(|| {
                planes
                    .get(&net)
                    .and_then(|ls| ls.iter().copied().min_by_key(|l| (l.abs_diff(layer), *l)))
                    .unwrap_or(if layer == 0 { n - 1 } else { 0 })
            });
            out.picks.push(Pick {
                pad: k,
                name,
                net,
                layer,
                to_layer,
                site,
                direction: rule.direction,
                stub_max: rule.stub_max_nm,
                in_pad: in_pad.contains(&pd.reference),
            });
        }
    }
    out.picks.sort_by(|a, c| {
        (pads[a.pad].occurrence.as_str(), a.pad).cmp(&(pads[c.pad].occurrence.as_str(), c.pad))
    });
    Ok(out)
}

/// Each pad in turn over the board and the pads before it (nothing
/// written): its candidates in order (in its own pad when `--via-in-pad`
/// names it, the pattern's site, then the via finder's round the pad
/// within `stub_max`), the first whose via fits and whose stub the
/// router builds within `stub_max` taken. A pad none fits is left, with
/// the last refusal's code.
fn fan_each(
    session: &mut Session,
    id: &Id,
    picks: &[Pick],
    prefix: Option<&str>,
) -> Result<(Vec<Done>, Vec<Value>)> {
    let check = session.board_check(id)?;
    let n = check.shapes.n();
    let blind = check.preset.blind_vias;
    let all: Vec<usize> = (0..n).collect();
    let (first, _) = check.rules.via_default(Some(&picks[0].net));
    let mut rule = ViaSiteRule::new(&check, &all, first);
    drop(check);
    let mut added: Vec<Item<RouteKey>> = Vec::new();
    let mut taken = Taken::default();
    let (mut done, mut left) = (Vec::new(), Vec::new());
    for pk in picks {
        let named = prefix.map(|p| format!("{p}-{}", pad_slug(&pk.name)));
        let check = session.board_check(id)?;
        let pd = check.shapes.pads[pk.pad].clone();
        let (via, _) = check.rules.via_default(Some(&pk.net));
        rule.set_via(via);
        let span: Vec<usize> = if blind {
            (pk.layer.min(pk.to_layer)..=pk.layer.max(pk.to_layer)).collect()
        } else {
            all.clone()
        };
        let base = RouteWorld::new(&check);
        let rnet = base.net_or_new(&pk.net);
        // ryueda 23.D (#1710): the finder offers no site whose via would
        // void another net's controlled reference.
        let seen: Vec<Item<RouteKey>> = super::routecmd::void_guards(&check, &pk.net, &via)
            .into_iter()
            .chain(added.iter().cloned())
            .collect();
        let world = Overlay {
            base: &base,
            added: &seen,
        };
        // In its own pad (`--via-in-pad`), the pad neither blocks the via
        // nor keeps its floor from it (#1475).
        let fits = |q: Point, allowed: Option<&str>| {
            let skip = |k: &RouteKey| allowed.is_some_and(|a| base.reference(k) == a);
            rule.ok(q, allowed)
                && ryu_route::via::via_blocker_except(
                    q,
                    via.diameter_nm,
                    &span,
                    rnet,
                    &world,
                    &base,
                    &skip,
                )
                .is_none()
        };
        let mut cands: Vec<(Point, &'static str)> = Vec::new();
        if pk.in_pad && fits(pd.at, Some(&pd.reference)) {
            cands.push((pd.at, "in_pad"));
        }
        if let Some(q) = pk.site
            && fits(q, None)
        {
            let how = if pk.direction == FanoutDirection::Pattern {
                "pattern"
            } else {
                "direction"
            };
            cands.push((q, how));
        }
        let (found, by) = ryu_route::via::via_sites(
            pd.at,
            ROUTING_GRID_NM,
            pk.stub_max,
            via.diameter_nm,
            &span,
            rnet,
            &world,
            &base,
            SITE_TRIES,
            &|q| rule.ok(q, None),
        );
        let by = by.map(|k| base.reference(&k));
        drop(base);
        // ryueda 23.D (#1764): sites clear of silk before those under it,
        // the via in its own pad first still.
        let silk = super::silkguard::SilkGuard::new(&check.shapes, &check.rules, &pk.net);
        let ends = (span[0], *span.last().expect("a span"));
        drop(check);
        for q in found {
            if !cands.iter().any(|(c, _)| *c == q) {
                cands.push((q, "finder"));
            }
        }
        cands.sort_by_key(|(q, how)| {
            (
                *how != "in_pad",
                *how != "in_pad" && silk.under(*q, via.diameter_nm, ends).is_some(),
            )
        });
        cands.truncate(SITE_TRIES);
        let mut last: Option<Error> = None;
        let mut got: Option<Done> = None;
        for (at, how) in cands {
            if how == "in_pad" {
                let (d, items) = in_pad_via(
                    session,
                    id,
                    pk,
                    at,
                    via,
                    &span,
                    n,
                    blind,
                    rnet,
                    &mut taken,
                    named.as_deref(),
                )?;
                if let Some(e) = joins(session, id, pk, &pd, rnet, &added, &items)? {
                    taken
                        .vias
                        .remove(d.answer["via"]["id"].as_str().unwrap_or_default());
                    last = Some(e);
                    continue;
                }
                added.extend(items);
                rule.add_via(at);
                got = Some(d);
                break;
            }
            let check = session.board_check(id)?;
            let mut ctx = Ctx::stub(&check, id, &pk.net, pd.at, pk.layer, at, pk.to_layer);
            ctx.prefix = named.clone();
            drop(check);
            let steps = vec![Step::Via {
                at,
                near: false,
                layer: pk.to_layer,
                span: (!blind).then_some((0, n - 1)),
            }];
            let built = match build_over(session, &ctx, steps, &added, &taken) {
                Ok(b) => b,
                Err(e) => {
                    last = Some(e);
                    continue;
                }
            };
            if let Some(e) = joins(session, id, pk, &pd, rnet, &added, &built.items)? {
                last = Some(e);
                continue;
            }
            let stub: i64 = built.made["length_nm"]
                .as_object()
                .map_or(0, |m| m.values().filter_map(Value::as_i64).sum());
            if stub > pk.stub_max {
                continue;
            }
            added.extend(built.items);
            taken.tracks.extend(built.taken.tracks);
            taken.vias.extend(built.taken.vias);
            rule.add_via(at);
            let tracks: Vec<Value> = built.made["tracks"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|t| t["id"].clone())
                .collect();
            got = Some(Done {
                name: pk.name.clone(),
                answer: json!({
                    "pad": pk.name, "net": pk.net, "site": how,
                    "via": {"id": built.made["vias"][0]["id"], "at": [at.x, at.y],
                            "to_layer": CopperLayer::at(pk.to_layer, n).short()},
                    "stub": {"tracks": tracks, "length_nm": stub},
                }),
                w: built.w,
                ours: built.ours,
            });
            if let Some(d) = &mut got
                && let Some(h) = silk.under(at, via.diameter_nm, ends)
            {
                d.answer["silk"] = json!({"owner": h.owner, "designator": h.designator});
            }
            break;
        }
        match got {
            Some(d) => done.push(d),
            None => left.push(match last {
                Some(e) => {
                    let mut v = json!({
                        "pad": pk.name,
                        "code": e.code,
                        "blocked_by": e.details.get("by").cloned().or_else(|| by.clone().map(Value::from)),
                    });
                    if let Some(j) = e.details.get("joins") {
                        v["joins"] = j.clone();
                    }
                    v
                }
                None => json!({"pad": pk.name, "code": Code::SiteNone, "blocked_by": by}),
            }),
        }
    }
    Ok((done, left))
}

/// A via in its pad's own copper (`--via-in-pad`): no stub; its disc and
/// drill added to what later pads see.
#[allow(clippy::too_many_arguments)]
fn in_pad_via(
    session: &mut Session,
    id: &Id,
    pk: &Pick,
    at: Point,
    via: super::rules::ViaRule,
    span: &[usize],
    n: usize,
    blind: bool,
    rnet: u32,
    taken: &mut Taken,
    named: Option<&str>,
) -> Result<(Done, Vec<Item<RouteKey>>)> {
    let have: BTreeSet<String> = session.project().boards[id]
        .vias
        .keys()
        .map(ToString::to_string)
        .collect();
    let asked = named.map(|p| format!("{p}-v0"));
    let vid = new_id(asked.as_deref(), "via", |s| {
        have.contains(s) || taken.vias.contains(s)
    })?;
    let (lo, hi) = (span[0], *span.last().expect("a span"));
    let through = !blind || (lo, hi) == (0, n - 1);
    let v = Via {
        backdrill: None,
        net: pk.net.clone(),
        at: [at.x, at.y],
        drill_nm: via.drill_nm,
        diameter_nm: via.diameter_nm,
        from: (!through).then(|| CopperLayer::at(lo, n)),
        to: (!through).then(|| CopperLayer::at(hi, n)),
        locked: false,
        layers: Default::default(),
        unused: Default::default(),
    };
    let mut w = Writes::default();
    w.put(route_path(id, VIAS, &vid), &v, VIA_KIND);
    let mut added = Vec::new();
    for l in lo..=hi {
        for (key, d) in [
            (Key::Via(vid.to_string(), l as u8), via.diameter_nm),
            (Key::ViaDrill(vid.to_string()), via.drill_nm),
        ] {
            added.push(Item {
                key: RouteKey::Copper(key),
                net: Some(rnet),
                layer: l,
                body: Body::stroke(at, at, d),
                fixed: true,
                blocks: Blocks::All,
            });
        }
    }
    taken.vias.insert(vid.to_string());
    let done = Done {
        name: pk.name.clone(),
        w,
        ours: [format!("{id}:via/{vid}")].into(),
        answer: json!({
            "pad": pk.name, "net": pk.net, "site": "in_pad",
            "via": {"id": vid, "at": [at.x, at.y],
                    "layers": [CopperLayer::at(lo, n).short(), CopperLayer::at(hi, n).short()]},
            "stub": Value::Null,
        }),
    };
    Ok((done, added))
}

/// The guard on the owner's line (no autorouter, question 1886): a pad's
/// via and stub may touch no copper of its net but the pad itself, and
/// the target layer's pour (the plane it escapes to). A track, via or
/// pad of the net already on the board, an earlier pad's fanout, or a
/// pour of the net off the target layer that isn't on the pad's own
/// islands (by island: a pour of the net the pad sits in is already
/// joined to it, but that pour's other islands are not),
/// would make a connection the agent didn't ask for: the candidate is
/// refused (`route_blocked`, `joins` naming that copper; an uncertain
/// touch counts as one).
fn joins(
    session: &mut Session,
    id: &Id,
    pk: &Pick,
    pd: &super::shapes::PadInfo,
    rnet: u32,
    added: &[Item<RouteKey>],
    new: &[Item<RouteKey>],
) -> Result<Option<Error>> {
    let check = session.board_check(id)?;
    let n = check.shapes.n();
    let base = RouteWorld::new(&check);
    let world = Overlay { base: &base, added };
    let ours: BTreeSet<&RouteKey> = new.iter().map(|i| &i.key).collect();
    let copper = &check.conn.copper;
    let own_pour = |k: &Key| {
        matches!(k, Key::Pour { .. })
            && copper.item(k).and_then(|it| it.net.as_deref()) == Some(pk.net.as_str())
    };
    // The islands the pad's copper is on: a pour piece on one of them is
    // already joined to the pad (a fill split into tiles' pieces is one
    // island), but a piece of another island of the same pour (split by
    // a cutout, or by a gap a track can cross) is not, and a stub or via
    // touching it would join the two.
    let touched: BTreeSet<_> = (0..n)
        .filter(|&l| {
            (l == 0 && pd.top) || (l + 1 == n && pd.bottom) || (l > 0 && l + 1 < n && pd.inner)
        })
        .flat_map(|l| {
            super::drc::islands_of(
                &check.conn,
                &Key::Pad {
                    occ: pd.occurrence.clone(),
                    pad: pd.pad.clone(),
                    layer: l as u8,
                },
            )
        })
        .collect();
    for it in new {
        let hit = world
            .near(it.layer, &it.body, 0)
            .into_iter()
            .filter(|o| o.net == Some(rnet) && !ours.contains(&o.key))
            .map(|o| base.reference(&o.key))
            .find(|r| *r != pd.reference);
        let hit = hit.or_else(|| {
            (it.layer != pk.to_layer)
                .then(|| {
                    copper
                        .bodies()
                        .near_body(it.layer, &it.body, 0)
                        .into_iter()
                        .find(|x| {
                            own_pour(&x.key)
                                && super::drc::islands_of(&check.conn, &x.key).is_disjoint(&touched)
                        })
                        .map(|x| check.conn.built.reference(&x.key))
                })
                .flatten()
        });
        if let Some(r) = hit {
            return Ok(Some(
                Error::new(
                    Code::RouteBlocked,
                    format!("pad {}'s fanout would join {r} of its net", pk.name),
                )
                .with("by", r.as_str())
                .with("joins", r.as_str()),
            ));
        }
    }
    Ok(None)
}

/// The pads' copper certified together by DRC (8.A's certificate, which
/// keeps the write when it passes). A pad whose via or stub a new error
/// names is left and the rest certified again, at most [`FANOUT_ROUNDS`]
/// times; an error naming none of them (copper joined to another net's)
/// leaves every pad. The pads written, and how many rounds it took.
fn certify_set(
    session: &mut Session,
    id: &Id,
    mut done: Vec<Done>,
    left: &mut Vec<Value>,
    before: &Before,
) -> Result<(Vec<Done>, usize)> {
    let mut rounds = 0usize;
    while !done.is_empty() {
        if rounds == FANOUT_ROUNDS {
            for d in done.drain(..) {
                left.push(
                    json!({"pad": d.name, "code": Code::RouteBlocked, "blocked_by": Value::Null}),
                );
            }
            break;
        }
        rounds += 1;
        let mut w = Writes::default();
        let mut ours = BTreeSet::new();
        for d in &done {
            w.0.extend(d.w.0.iter().cloned());
            ours.extend(d.ours.iter().cloned());
        }
        // ryueda 23.D (#1710): a void the fanout's own vias make is
        // refused as the certificate refuses an error, its pads left.
        let judged = super::routecmd::certify_refusing_voids(
            session,
            id,
            &format!("board {id} fanout"),
            w,
            &ours,
            before,
        );
        match judged {
            Ok(()) => break,
            Err(e) if e.code == Code::RouteBlocked => {
                let named: BTreeSet<String> = e.details["findings"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .flat_map(|f| {
                        let mut r = f["refs"].as_array().cloned().unwrap_or_default();
                        r.extend(f["details"]["by"].as_array().cloned().unwrap_or_default());
                        r
                    })
                    .filter_map(|r| r.as_str().map(str::to_owned))
                    .collect();
                let by = e.details.get("by").cloned().unwrap_or(Value::Null);
                let (bad, good): (Vec<Done>, Vec<Done>) = std::mem::take(&mut done)
                    .into_iter()
                    .partition(|d| d.ours.iter().any(|r| named.contains(r)));
                let (out, keep) = if bad.is_empty() {
                    (good, Vec::new())
                } else {
                    (bad, good)
                };
                for d in out {
                    left.push(json!({"pad": d.name, "code": Code::RouteBlocked, "blocked_by": by}));
                }
                done = keep;
            }
            Err(e) => return Err(e),
        }
    }
    Ok((done, rounds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pads_name_as_an_id() {
        assert_eq!(pad_slug("U3/57"), "u3-57");
        assert_eq!(pad_slug("J2/A6"), "j2-a6");
        assert_eq!(pad_slug("s1/c4/2"), "s1-c4-2");
    }
}
