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

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use ryu_board::geom::{Mdeg, Place, Point};
use ryu_copper::measure::{Body, BodyOptions, Verdict, closer, distance, touches};
use ryu_route::escape::{self, Direction, Site};
use ryu_route::route::Step;
use ryu_route::world::{Blocks, Item, Obstacles, Overlay};
use serde_json::{Value, json};

use super::cmd::board_of;
use super::drc::BoardCheck;
use super::file::{CopperLayer, VIA_KIND, VIAS, Via, route_path};
use super::layout::Key;
use super::lint::Lints;
use super::route::{Before, answer, field, named_layer, nets, start};
use super::routecmd::{Ctx, ROUTING_GRID_NM, Taken, build_over};
use super::routeworld::{RouteKey, RouteWorld};
use super::rules::{FanoutDirection, FanoutPads, On, ViaInPad};
use super::shapes::PadInfo;
use super::sitecmd::{SITE_TRIES, ViaSiteRule};
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::session::Session;
use crate::write::{Writes, new_id};
use ryusch::lint::Severity;

/// How many times the set is certified, dropping the pads DRC names.
pub const FANOUT_ROUNDS: usize = 3;

/// How many sites with room whose stubs leave the pad askew are built
/// before the nearer ones are tried.
const ASKEW_TRIES: usize = 8;

/// How many of the finder's sites with room are tried.
const ROOM_SITES: usize = 16;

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
    /// The pattern's sites, in board coordinates: at the net's
    /// clearance, then with the pad's [`Room`].
    sites: Vec<Point>,
    direction: FanoutDirection,
    stub_max: i64,
    /// It may take its via in its own copper (`--via-in-pad`).
    in_pad: bool,
}

/// What a via of a pad's net keeps from the pad where there is room
/// (ryueda 16.K, #1564), and what says so: lint's `pcb_via_near_pad`
/// `gap_min_nm`, unless the rule is off, or the same-net spacing DRC holds
/// it to, where that is more. No figure is fanout's own.
struct Room {
    nm: i64,
    source: String,
    /// DRC's: what a via falls back to.
    drc_nm: i64,
}

fn room_of(check: &BoardCheck, lints: &Lints, pd: &PadInfo) -> Room {
    let (rules, code) = (&check.rules, "pcb_via_near_pad");
    let layer = if pd.top { 0 } else { check.shapes.n() - 1 };
    let layer = check.conn.built.layer_name(layer);
    let on = super::drc::pad_subject(rules, pd, layer);
    let via = rules.subject_object(
        pd.net.as_deref(),
        crate::query::Kind::Via,
        On::One(layer.strip_prefix("copper.").unwrap_or(layer)),
        None,
        "",
    );
    let need = rules.same_net_need(&via, &on);
    let drc_nm = need.as_ref().map_or(0, |n| n.value);
    let facts = rules.subject_pad(pd);
    let gaps = lints.param(code, "gap_min_nm");
    let gap = gaps.of(&facts);
    match need {
        Some(n) if n.value >= gap.value => Room {
            nm: n.value,
            source: n.source,
            drc_nm,
        },
        _ if lints.severity(code).of(&facts).value == Severity::Off => Room {
            nm: drc_nm,
            source: need.map_or_else(String::new, |n| n.source),
            drc_nm,
        },
        _ => Room {
            nm: gap.value,
            source: format!("{code}.gap_min ({})", gap.source.word()),
            drc_nm,
        },
    }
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
    /// The pad its via is nearer than its [`Room`], said in `nearer`.
    nearer: Option<Value>,
    /// Its via is under another part.
    under: bool,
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
    let prefix = prefix.as_deref();
    let (done, mut left) = fan(session, &id, &chosen.picks, prefix)?;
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
    let nearer: Vec<&Value> = done.iter().filter_map(|d| d.nearer.as_ref()).collect();
    if !nearer.is_empty() {
        made["nearer"] = json!(nearer);
    }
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
    let lints = super::lint::prefs(p, b);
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
            let gap = check.rules.clearance(Some(&net)).value;
            let gaps = BTreeSet::from([gap, gap.max(room_of(&check, &lints, pd).nm)]);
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
            let mut sites = Vec::new();
            if let Some(d) = dir {
                let i = mine.iter().position(|&x| x == k).expect("its own pad");
                let mut surface = false;
                for gap in gaps {
                    let sizes = escape::Sizes {
                        via: via.diameter_nm,
                        gap,
                        grid: ROUTING_GRID_NM,
                    };
                    let (array, s) = escape::sites(&local, d, &sizes);
                    if d == Direction::Pattern {
                        out.arrays.insert(refdes.clone(), array.name());
                    }
                    let q = match s[i] {
                        Site::Via(q) => q,
                        Site::Surface(_) if !planes.contains_key(&net) => {
                            surface = true;
                            break;
                        }
                        Site::Surface(q) => q,
                        Site::Find => continue,
                    };
                    let q = to_board.point(q);
                    if !sites.contains(&q) {
                        sites.push(q);
                    }
                }
                if surface {
                    out.surface.push(json!({"pad": name, "net": net}));
                    continue;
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
                sites,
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

/// One pad fanned, with what later pads must see of it.
struct Placed {
    done: Done,
    items: Vec<Item<RouteKey>>,
    taken: Taken,
    at: Point,
    via: super::rules::ViaRule,
}

/// The pads fanned in order, each at its nearest site; then each whose via
/// has less than its [`Room`], or is under another part, is fanned again
/// round the rest, and moved where a site has what the first lacked. So for
/// room's sake no pad is left and no via goes under another part.
fn fan(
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
    let site_rule = ViaSiteRule::new(&check, &all, first);
    drop(check);
    let mut placed: Vec<Option<Placed>> = Vec::new();
    let mut left = Vec::new();
    placed.resize_with(picks.len(), || None);
    for turn in 0..2 * picks.len() {
        let (i, again) = (turn % picks.len(), turn >= picks.len());
        let pk = &picks[i];
        if again && !(placed[i].as_ref()).is_some_and(|p| p.done.nearer.is_some() || p.done.under) {
            continue;
        }
        let was = placed[i].take();
        // The pads fanned so far, but this one.
        let mut rule = site_rule.clone();
        let mut added: Vec<Item<RouteKey>> = Vec::new();
        let mut taken = Taken::default();
        for p in placed.iter().flatten() {
            rule.set_via(p.via);
            rule.add_via(p.at);
            added.extend(p.items.iter().cloned());
            taken.tracks.extend(p.taken.tracks.iter().cloned());
            taken.vias.extend(p.taken.vias.iter().cloned());
        }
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
        let rnet = RouteWorld::new(&check).net_or_new(&pk.net);
        // The net's surface pads a site could stand beside, each with its
        // room, but those whose rule allows vias in them.
        let lints = super::lint::prefs(session.project(), &session.project().boards[id]);
        let reach = pk.stub_max + via.diameter_nm;
        let beside: Vec<(String, Body, Room)> = (check.shapes.pads.iter())
            .filter(|x| x.net.as_deref() == Some(&pk.net) && !x.inner && x.top != x.bottom)
            .map(|x| (x, room_of(&check, &lints, x)))
            .filter(|(x, room)| {
                let far = reach + room.nm + x.size[0].max(x.size[1]);
                (x.at.x - pd.at.x).abs() <= far && (x.at.y - pd.at.y).abs() <= far
            })
            .filter(|(x, _)| {
                let l = if x.top { 0 } else { n - 1 };
                let on = super::drc::pad_subject(&check.rules, x, check.conn.built.layer_name(l));
                span.contains(&l) && check.rules.via_in_pad_of(&on).0 != ViaInPad::Allowed
            })
            .map(|(x, room)| {
                let body = Body::of_shape(&x.copper, &BodyOptions::default());
                (x.reference.clone(), body, room)
            })
            .collect();
        let under = super::under::courts_beside(&check.shapes, &pd.occurrence, &span, pd.at, reach);
        // ryueda 23.D (#1764): sites clear of silk before those under it,
        // the via in its own pad first still.
        let silk = super::silkguard::SilkGuard::new(&check.shapes, &check.rules, &pk.net);
        let ends = (span[0], *span.last().expect("a span"));
        drop(check);
        let look = Look {
            pk,
            pd: &pd,
            via,
            span: &span,
            rnet,
            beside: &beside,
            under: &under,
            silk: &silk,
            ends,
        };
        // The first search answers what blocks the pad.
        let mut by = None;
        let mut searches = VecDeque::from(match &was {
            None => vec![Search::Near],
            Some(p) if p.done.under => vec![Search::Pattern, Search::Room, Search::Free],
            Some(_) => vec![Search::Pattern, Search::Room],
        });
        let mut tried: BTreeSet<(i64, i64)> = BTreeSet::new();
        let mut last: Option<Error> = None;
        let mut got: Option<Placed> = None;
        let mut cands: VecDeque<(Point, &'static str)> = VecDeque::new();
        let mut askew = 0;
        while askew < ASKEW_TRIES {
            let Some((at, how)) = cands.pop_front() else {
                let Some(next) = searches.pop_front() else {
                    break;
                };
                let check = session.board_check(id)?;
                let (found, blocked) = look.sites(&check, &rule, &added, next);
                by = blocked;
                cands.extend(found.into_iter().filter(|(q, _)| tried.insert((q.x, q.y))));
                continue;
            };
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
                got = Some(Placed {
                    taken: Taken {
                        vias: (d.answer["via"]["id"].as_str().map(str::to_owned))
                            .into_iter()
                            .collect(),
                        ..Taken::default()
                    },
                    done: d,
                    items,
                    at,
                    via,
                });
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
            if again {
                let check = session.board_check(id)?;
                if enters_askew(&check.shapes, &check.rules, &pd, &built.made) {
                    askew += 1;
                    continue;
                }
            }
            let tracks: Vec<Value> = built.made["tracks"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|t| t["id"].clone())
                .collect();
            let mut done = Done {
                name: pk.name.clone(),
                answer: json!({
                    "pad": pk.name, "net": pk.net, "site": how,
                    "via": {"id": built.made["vias"][0]["id"], "at": [at.x, at.y],
                            "to_layer": CopperLayer::at(pk.to_layer, n).short()},
                    "stub": {"tracks": tracks, "length_nm": stub},
                }),
                w: built.w,
                ours: built.ours,
                nearer: look.nearer(at),
                under: !look.free(at),
            };
            if let Some(h) = silk.under(at, via.diameter_nm, ends) {
                done.answer["silk"] = json!({"owner": h.owner, "designator": h.designator});
            }
            got = Some(Placed {
                done,
                items: built.items,
                taken: built.taken,
                at,
                via,
            });
            break;
        }
        match got.or(was) {
            Some(p) => placed[i] = Some(p),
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
    let done = placed.into_iter().flatten().map(|p| p.done).collect();
    Ok((done, left))
}

/// Which of a pad's sites a [`Look`] gives. The last three are a second
/// look's, all clear of silk.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Search {
    /// Its own pad where asked, the pattern's at the net's clearance, and the
    /// finder's as they come, those clear of silk first.
    Near,
    /// The pattern's with room.
    Pattern,
    /// The finder's with room.
    Room,
    /// The pattern's and the finder's under no other part.
    Free,
}

/// One pad's search for its via's site.
struct Look<'a> {
    pk: &'a Pick,
    pd: &'a super::shapes::PadInfo,
    via: super::rules::ViaRule,
    span: &'a [usize],
    rnet: u32,
    /// The surface pads of its net, and the room a via keeps from each.
    beside: &'a [(String, Body, Room)],
    /// The other parts' courtyards beside it.
    under: &'a [Body],
    silk: &'a super::silkguard::SilkGuard,
    /// The span's outer layers.
    ends: (usize, usize),
}

impl Look<'_> {
    /// Whether a via there has room: each surface pad of its net's, and no
    /// other part over it.
    fn roomy(&self, q: Point) -> bool {
        let disc = Body::stroke(q, q, self.via.diameter_nm);
        (self.beside.iter()).all(|(_, b, room)| closer(&disc, b, room.nm) == Verdict::No)
            && self.free(q)
    }

    /// Whether no other part is over a via there.
    fn free(&self, q: Point) -> bool {
        let disc = Body::stroke(q, q, self.via.diameter_nm);
        (self.under.iter()).all(|c| touches(&disc, c) == Verdict::No)
    }

    /// The pad of its net a via there is nearest to of those whose room it
    /// doesn't keep, as the answer says it: how near, what was asked and by
    /// what, and DRC's figure, which it keeps.
    fn nearer(&self, q: Point) -> Option<Value> {
        let disc = Body::stroke(q, q, self.via.diameter_nm);
        let short = |(r, b, room): &(String, Body, Room)| {
            let gap = distance(&disc, b).filter(|d| d.nm < room.nm)?.nm;
            let near = r.split_once(':').map_or(r.as_str(), |(_, r)| r);
            Some((
                gap,
                json!({
                    "pad": self.pk.name, "near": near, "gap_nm": gap,
                    "room_nm": room.nm, "source": room.source, "drc_nm": room.drc_nm,
                }),
            ))
        };
        (self.beside.iter().filter_map(short))
            .min_by_key(|(gap, _)| *gap)
            .map(|(_, v)| v)
    }

    fn clear(&self, q: Point) -> bool {
        (self.silk.under(q, self.via.diameter_nm, self.ends)).is_none()
    }

    /// `search`'s sites over the board and the pads before this one, and
    /// what blocks the pad's own place.
    fn sites(
        &self,
        check: &super::drc::BoardCheck,
        rule: &ViaSiteRule,
        added: &[Item<RouteKey>],
        search: Search,
    ) -> (Vec<(Point, &'static str)>, Option<String>) {
        let (pk, via) = (self.pk, &self.via);
        let base = RouteWorld::new(check);
        // ryueda 23.D (#1710): the finder offers no site whose via would
        // void another net's controlled reference.
        let seen: Vec<Item<RouteKey>> = super::routecmd::void_guards(check, &pk.net, via)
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
                    self.span,
                    self.rnet,
                    &world,
                    &base,
                    &skip,
                )
                .is_none()
        };
        let at = self.pd.at;
        let how = match pk.direction {
            FanoutDirection::Pattern => "pattern",
            _ => "direction",
        };
        if search != Search::Near {
            let wanted = |q: &Point| match search {
                Search::Free => self.free(*q),
                _ => self.roomy(*q),
            };
            // The cheap tests first.
            let good = |q: &Point| wanted(q) && self.clear(*q) && fits(*q, None);
            let mut found: Vec<(Point, &'static str)> = Vec::new();
            if search != Search::Room {
                found.extend((pk.sites.iter().copied()).filter(good).map(|q| (q, how)));
            }
            if search != Search::Pattern {
                // The nearest first, as the finder's.
                let grid = ROUTING_GRID_NM;
                let steps = |v: i64| (v - pk.stub_max).div_euclid(grid)..=(v + pk.stub_max) / grid;
                let far = pk.stub_max as i128 * pk.stub_max as i128;
                let mut near: Vec<(i128, i64, i64)> = steps(at.x)
                    .flat_map(|x| steps(at.y).map(move |y| (x * grid, y * grid)))
                    .map(|(x, y)| {
                        let (dx, dy) = ((x - at.x) as i128, (y - at.y) as i128);
                        (dx * dx + dy * dy, x, y)
                    })
                    .filter(|(d, _, _)| *d <= far)
                    .collect();
                near.sort();
                near.truncate(ryu_route::via::MAX_CANDIDATES);
                found.extend(
                    (near.into_iter().map(|(_, x, y)| Point::new(x, y)))
                        .filter(good)
                        .take(ROOM_SITES)
                        .map(|q| (q, "finder")),
                );
            }
            return (found, None);
        }
        let mut cands: Vec<(Point, &'static str)> = Vec::new();
        if pk.in_pad && fits(at, Some(&self.pd.reference)) {
            cands.push((at, "in_pad"));
        }
        if let Some(q) = pk.sites.first().filter(|q| fits(**q, None)) {
            cands.push((*q, how));
        }
        let (found, by) = ryu_route::via::via_sites(
            at,
            ROUTING_GRID_NM,
            pk.stub_max,
            via.diameter_nm,
            self.span,
            self.rnet,
            &world,
            &base,
            SITE_TRIES,
            &|q| rule.ok(q, None),
        );
        for q in found {
            if !cands.iter().any(|(c, _)| *c == q) {
                cands.push((q, "finder"));
            }
        }
        cands.sort_by_key(|(q, how)| {
            let off = *how != "in_pad";
            (off, off && !self.clear(*q))
        });
        cands.truncate(SITE_TRIES);
        (cands, by.map(|k| base.reference(&k)))
    }
}

/// Whether a stub just built meets its pad as `smd_entry` or
/// `smd_to_corner` finds against the pad's rules.
fn enters_askew(
    shapes: &super::shapes::BoardShapes,
    rules: &super::rules::Rules,
    pd: &super::shapes::PadInfo,
    made: &Value,
) -> bool {
    (made["tracks"].as_array().into_iter().flatten()).any(|v| {
        let mut file = v["track"].clone();
        if let Some(o) = file.as_object_mut() {
            o.remove("kind");
            o.remove("format");
        }
        let (Ok(t), Ok(tid)) = (
            serde_json::from_value::<super::file::Track>(file),
            serde_json::from_value::<Id>(v["id"].clone()),
        ) else {
            return false;
        };
        let on = match pd.top {
            true => t.layer == CopperLayer::Top,
            false => t.layer == CopperLayer::Bottom,
        };
        let Some(shape) = super::shapes::track_shape(&t).filter(|_| on) else {
            return false;
        };
        let t = super::shapes::TrackInfo::new(
            tid,
            t.net.clone(),
            t.layer,
            t.width_nm,
            std::sync::Arc::new(shape),
            false,
        );
        super::smd::stub_ruled(shapes, rules, pd, &t)
    })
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
        nearer: None,
        under: false,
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
