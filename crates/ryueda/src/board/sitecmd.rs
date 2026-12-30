//! `board find-site` (ryueda 17.B, design 1358, #1590): legal places for
//! a via (with its stub from a pad), a designator and a part, each judged
//! by DRC on the project as it would be, ranked by a stated rule, and
//! answered with the exact `--ops` that writes it. Nothing is written,
//! and nothing routes a connection: a via's stub is the one leg from the
//! pad named.

use std::collections::BTreeSet;

use ryu_board::geom::{Mdeg, Place, Point};
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use ryu_route::route::Step;
use serde_json::{Value, json};

use super::cmd::board_of;
use super::file::{
    Constraint, CopperLayer, PLACEMENT_KIND, Placement, PlacementSide, VIA_KIND, VIAS, Via,
    placement_path, route_path,
};
use super::route::{Before, field, named_layer, net_of, nets, start};
use super::routecmd::{
    Ctx, ROUTING_GRID_NM, VIA_SEARCH_NM, added_errors, as_if, as_if_in, build, judged, steps_json,
};
use super::routeworld::RouteWorld;
use crate::coord;
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::session::Session;
use crate::write::{Writes, new_id};

/// The most sites one request answers.
pub const MAX_SITES: usize = 8;
/// The most candidates one request judges by DRC.
pub const SITE_TRIES: usize = 64;
/// How far a part's site may lie from its `--near` target, by default.
pub const PART_NEAR_NM: i64 = 5_000_000;
/// A designator's step outward from its part, and how far it goes.
pub use super::refsite::{REACH_NM as DESIGNATOR_REACH_NM, STEP_NM as DESIGNATOR_STEP_NM};

fn invalid(msg: impl Into<String>, param: &str) -> Error {
    Error::new(Code::InvalidParam, msg.into()).with("param", param)
}

fn none(what: &str, searched_nm: i64, tried: usize, blocked_by: Vec<String>) -> Error {
    Error::new(
        Code::SiteNone,
        format!("no legal place for {what} within {searched_nm} nm"),
    )
    .with("searched_nm", searched_nm)
    .with("tried", tried)
    .with("blocked_by", blocked_by)
}

/// `board.find_site`: `ask` is `{kind: via|designator|part, count?, …}`.
pub fn find_site(session: &mut Session, board: &str, ask: &Value) -> Result<Value> {
    let count = match field(ask, "count") {
        None => 3,
        Some(v) => match v.as_u64() {
            Some(k) if (1..=MAX_SITES as u64).contains(&k) => k as usize,
            _ => return Err(invalid(format!("--count is 1 to {MAX_SITES}"), "count")),
        },
    };
    let (id, before) = start(session, board, None)?;
    let sites = match field(ask, "kind").and_then(Value::as_str) {
        Some("via") => vias(session, &id, ask, count, &before)?,
        Some("designator") => designators(session, &id, ask, count, &before)?,
        Some("part") => parts(session, &id, ask, count, &before)?,
        _ => return Err(invalid("give --via, --designator or --part", "kind")),
    };
    Ok(json!({
        "board": format!("board/{id}"),
        "revision": session.project().boards[&id].revision,
        "sites": sites,
    }))
}

/// The via finder's own rule (ryueda 17.B; shared with 17.C's fanout):
/// a via's disc off every pad's copper on its span (until stage 16's
/// `via_in_pad`), but the one pad a caller allows; its drill
/// `drc::hole_spacing` from every drill whatever their net, and from
/// vias a request will write before it.
pub(crate) struct ViaSiteRule {
    /// Each pad's reference and copper, on a layer of the span.
    pads: Vec<(String, Body)>,
    /// Each drill and the spacing a via's drill keeps from it.
    holes: Vec<(Body, i64)>,
    diameter: i64,
    drill: i64,
    via_spacing: i64,
}

impl ViaSiteRule {
    pub(crate) fn new(
        check: &super::drc::BoardCheck,
        span: &[usize],
        via: super::rules::ViaRule,
    ) -> ViaSiteRule {
        let n = check.shapes.n();
        let opts = BodyOptions::default();
        let pads = check
            .shapes
            .pads
            .iter()
            .filter(|pd| span.iter().any(|&l| pd.on(l, n)))
            .map(|pd| (pd.reference.clone(), Body::of_shape(&pd.copper, &opts)))
            .collect();
        // Drills keep their spacing whatever their net (`drc::hole_spacing`'s
        // rule): the router's world leaves the via's own net out.
        let holes = check
            .shapes
            .holes
            .iter()
            .map(|h| {
                let via_hole = matches!(h.of, super::shapes::HoleOf::Via(_));
                let rule = if via_hole {
                    check.preset.via_hole_spacing_nm
                } else {
                    check.preset.hole_spacing_nm
                };
                (h.shape.body(), rule)
            })
            .collect();
        ViaSiteRule {
            pads,
            holes,
            diameter: via.diameter_nm,
            drill: via.drill_nm,
            via_spacing: check.preset.via_hole_spacing_nm,
        }
    }

    /// Whether a via at `at` keeps the rule; `allowed` names the pad
    /// (`<board>:<ref>/<pad>`) it may sit in.
    pub(crate) fn ok(&self, at: Point, allowed: Option<&str>) -> bool {
        let disc = Body::stroke(at, at, self.diameter);
        let hole = Body::stroke(at, at, self.drill);
        self.pads
            .iter()
            .filter(|(r, _)| Some(r.as_str()) != allowed)
            .all(|(_, pb)| measure::touches(&disc, pb) == Verdict::No)
            && self
                .holes
                .iter()
                .all(|(hb, rule)| measure::closer(&hole, hb, *rule) == Verdict::No)
    }

    /// The via size later sites are judged for (a fanout's next net's).
    pub(crate) fn set_via(&mut self, via: super::rules::ViaRule) {
        self.diameter = via.diameter_nm;
        self.drill = via.drill_nm;
    }

    /// A via a request will write at `at`: later sites keep their
    /// spacing from its drill.
    pub(crate) fn add_via(&mut self, at: Point) {
        self.holes
            .push((Body::stroke(at, at, self.drill), self.via_spacing));
    }
}

/// Via sites: the routing grid round the target, nearest first, each
/// clear of other nets on every layer of its span and off every pad's
/// copper (a via in a pad waits for stage 16's `via_in_pad`); with
/// `for`, each with its stub from the pad, ranked by the stub's length.
fn vias(
    session: &mut Session,
    id: &Id,
    ask: &Value,
    count: usize,
    before: &Before,
) -> Result<Vec<Value>> {
    let check = session.board_check(id)?;
    let p = session.project();
    let unit = p.manifest.default_unit;
    let b = &p.boards[id];
    let file = board_of(b)?;
    let n = check.shapes.n();
    let net_text = field(ask, "net")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("a via site needs --net", "net"))?;
    let net = net_of(&*nets(p, &file.design)?, &file.design, net_text)?;
    // The pad it serves, or a point.
    let pad = match field(ask, "for").and_then(Value::as_str) {
        Some(r) => {
            let full = format!("{id}:{r}");
            let pd = check
                .shapes
                .pads
                .iter()
                .find(|pd| pd.reference == full)
                .ok_or_else(|| {
                    Error::new(Code::NotFound, format!("board {id} has no pad {r}")).with("for", r)
                })?;
            if pd.net.as_deref() != Some(net.as_str()) {
                return Err(invalid(format!("{r} isn't on {net}"), "for"));
            }
            Some((r.to_owned(), pd.at, if pd.top { 0 } else { n - 1 }))
        }
        None => None,
    };
    let target = match (&pad, field(ask, "near")) {
        (Some((_, at, _)), _) => *at,
        (None, Some(v)) => {
            let [x, y] = coord::point(v, unit)?;
            Point::new(x, y)
        }
        (None, None) => return Err(invalid("give --for PAD or --near X,Y", "for")),
    };
    let within = match field(ask, "within") {
        Some(v) => coord::nm(v, unit)?,
        None => VIA_SEARCH_NM,
    };
    let from_layer = pad.as_ref().map_or(0, |p| p.2);
    let to_layer = match field(ask, "to_layer").and_then(Value::as_str) {
        Some(l) => named_layer(l, n, "to_layer")?
            .index(n)
            .expect("a named layer"),
        None => {
            if from_layer == 0 {
                n - 1
            } else {
                0
            }
        }
    };
    let blind = check.preset.blind_vias;
    let span: Vec<usize> = if blind {
        (from_layer.min(to_layer)..=from_layer.max(to_layer)).collect()
    } else {
        (0..n).collect()
    };
    let (via, _) = check.rules.via_default(Some(net.as_str()));
    let d = via.diameter_nm;
    let rule = ViaSiteRule::new(&check, &span, via);
    let off_pads = |at: Point| rule.ok(at, None);
    let world = RouteWorld::new(&check);
    let rnet = world.net_or_new(&net);
    let (cands, by) = ryu_route::via::via_sites(
        target,
        ROUTING_GRID_NM,
        within,
        d,
        &span,
        rnet,
        &world,
        &world,
        SITE_TRIES,
        &off_pads,
    );
    let by = by.map(|k| world.reference(&k));
    drop(world);
    let tried = cands.len();
    // ryueda 23.D (#1764): sites clear of silk first, those under silk
    // after, each group in the grid's order.
    let (lo, hi) = (span[0], *span.last().expect("a span"));
    let guard = super::silkguard::SilkGuard::new(&check.shapes, &check.rules, &net);
    let mut cands: Vec<(Option<super::silkguard::Hit>, Point)> = cands
        .into_iter()
        .map(|q| (guard.under(q, d, (lo, hi)), q))
        .collect();
    cands.sort_by_key(|(h, _)| h.is_some());
    drop(guard);
    drop(check);
    let silk_json = |h: &Option<super::silkguard::Hit>| {
        h.as_ref()
            .map(|h| json!({"owner": h.owner, "designator": h.designator}))
    };
    let mut out: Vec<(i64, Value)> = Vec::new();
    for (hit, at) in cands {
        if out.len() >= count {
            break;
        }
        let layers = json!([
            CopperLayer::at(lo, n).short(),
            CopperLayer::at(hi, n).short()
        ]);
        match &pad {
            Some((r, pad_at, layer)) => {
                let check = session.board_check(id)?;
                let ctx = Ctx::stub(&check, id, &net, *pad_at, *layer, at, to_layer);
                drop(check);
                let steps = vec![Step::Via {
                    at,
                    near: false,
                    layer: to_layer,
                    span: (!blind).then_some((0, n - 1)),
                }];
                let Ok((w, ours, made, _)) = build(session, &ctx, steps.clone()) else {
                    continue;
                };
                if !judged(session, id, w, &ours, before)?.is_empty() {
                    continue;
                }
                let stub: i64 = made["length_nm"]
                    .as_object()
                    .map_or(0, |m| m.values().filter_map(Value::as_i64).sum());
                let mut site = json!({
                    "at": [at.x, at.y],
                    "stub_length_nm": stub,
                    "layers": layers,
                    "command": "board route",
                    "ops": {
                        "net": net, "from": r, "to": [at.x, at.y],
                        "layer": CopperLayer::at(*layer, n).short(),
                        "steps": steps_json(&steps, n),
                        "mode": "walkaround", "search": "off",
                    },
                });
                if let Some(h) = silk_json(&hit) {
                    site["silk"] = h;
                }
                out.push((stub, site));
            }
            None => {
                let p = session.project();
                let taken: BTreeSet<String> =
                    p.boards[id].vias.keys().map(ToString::to_string).collect();
                let vid = new_id(None, "via", |s| taken.contains(s))?;
                let v = Via {
                    backdrill: None,
                    layers: Default::default(),
                    unused: Default::default(),
                    net: net.clone(),
                    at: [at.x, at.y],
                    drill_nm: via.drill_nm,
                    diameter_nm: via.diameter_nm,
                    from: (blind && (lo, hi) != (0, n - 1)).then(|| CopperLayer::at(lo, n)),
                    to: (blind && (lo, hi) != (0, n - 1)).then(|| CopperLayer::at(hi, n)),
                    locked: false,
                };
                let mut w = Writes::default();
                w.put(route_path(id, VIAS, &vid), &v, VIA_KIND);
                let ours: BTreeSet<String> = [format!("{id}:via/{vid}")].into();
                if !judged(session, id, w, &ours, before)?.is_empty() {
                    continue;
                }
                let dx = (at.x - target.x) as f64;
                let dy = (at.y - target.y) as f64;
                let dist = ryu_math::sqrt(dx * dx + dy * dy).round() as i64;
                let mut site = json!({
                    "at": [at.x, at.y],
                    "distance_nm": dist,
                    "layers": layers,
                    "command": "board via add",
                    "ops": [{"net": net, "at": [at.x, at.y]}],
                });
                if let Some(h) = silk_json(&hit) {
                    site["silk"] = h;
                }
                out.push((dist, site));
            }
        }
    }
    if out.is_empty() {
        return Err(none(
            &format!("a via of {net}"),
            within,
            tried,
            by.into_iter().collect(),
        ));
    }
    // Clear of silk first (ryueda 23.D), then by the stub's length (or
    // distance), then the grid's order.
    out.sort_by_key(|(k, v)| (v.get("silk").is_some(), *k));
    Ok(out.into_iter().map(|(_, v)| v).collect())
}

/// The occurrence and placement a designator's or part's site is for.
fn occurrence<'a>(
    occs: &'a [super::occ::Occ<'a>],
    design: &Id,
    text: Option<&str>,
    param: &str,
) -> Result<&'a super::occ::Occ<'a>> {
    let r = text.ok_or_else(|| invalid(format!("give --{param} REF"), param))?;
    super::occ::resolve(occs, design, r)
}

/// Designator sites: [`super::refsite::sites`]' candidates (round the
/// part's box in its own frame, clear of every silk rule and the
/// outline), each confirmed by DRC: no new designator finding names it.
fn designators(
    session: &mut Session,
    id: &Id,
    ask: &Value,
    count: usize,
    before: &Before,
) -> Result<Vec<Value>> {
    let check = session.board_check(id)?;
    let p = session.project();
    let b = &p.boards[id];
    let file = board_of(b)?;
    let board_s = id.to_string();
    let (_, occs) = super::occ::occurrences(p, &file.design)?;
    let o = occurrence(
        &occs,
        &file.design,
        field(ask, "designator").and_then(Value::as_str),
        "designator",
    )?;
    if o.footprint.is_none() {
        return Err(invalid(
            format!("{} has no footprint", o.label()),
            "designator",
        ));
    }
    let pl = b
        .placements
        .get(&o.reference)
        .and_then(|x| x.item.as_ref().ok())
        .cloned()
        .ok_or_else(|| invalid(format!("{} isn't placed", o.label()), "designator"))?;
    let owner = format!("{board_s}:{}", o.label());
    let Some(d) = check
        .shapes
        .designators
        .iter()
        .find(|d| d.owner == owner)
        .cloned()
    else {
        return Err(invalid(
            format!("{} shows no designator", o.label()),
            "designator",
        ));
    };
    let candidates = super::refsite::sites(&check.shapes, &board_s, &check.rules, &d, SITE_TRIES);
    let tried = candidates.len();
    let geometric: Vec<(Point, i64, i64, Placement)> = candidates
        .into_iter()
        .map(|c| {
            let mut np = pl.clone();
            let r = np.fields.reference.get_or_insert_with(Default::default);
            r.at = Some(c.ref_at);
            r.rotation_mdeg = Some(c.rotation_mdeg);
            (
                Point::new(c.ref_at[0], c.ref_at[1]),
                c.rotation_mdeg,
                c.step_nm,
                np,
            )
        })
        .collect();
    let (label, reference) = (o.label().to_owned(), o.reference.clone());
    drop(check);
    // Judged by DRC as it would be, in order: no silk finding names it.
    let old: BTreeSet<String> = before
        .iter()
        .flat_map(|b| b.iter())
        .map(|x| x.id.clone())
        .collect();
    let mut found: Vec<Value> = Vec::new();
    for (at, rot, gap, np) in geometric {
        let mut w = Writes::default();
        w.put(placement_path(id, &reference), &np, PLACEMENT_KIND);
        let silk = as_if(session, id, w, |after| {
            after.findings.iter().any(|x| {
                !old.contains(&x.id)
                    && super::drc::DESIGNATOR_CODES.contains(&x.code)
                    && x.refs.iter().any(|r| r == &owner)
            })
        })?;
        if silk {
            continue;
        }
        found.push(json!({
            "at": [at.x, at.y],
            "rotation_mdeg": rot,
            "step_nm": gap,
            "command": "board place",
            "ops": [{"ref": label, "ref_at": [at.x, at.y], "ref_rotation": format!("{} deg", crate::coord::degrees(rot))}],
        }));
        if found.len() >= count {
            break;
        }
    }
    if found.is_empty() {
        return Err(none(
            &format!("{label}'s designator"),
            DESIGNATOR_REACH_NM,
            tried,
            Vec::new(),
        ));
    }
    Ok(found)
}

/// A part's site judged (ryueda 17.D, 23.D): the errors it would have,
/// as findings and as an answer shows them (`[{code, message, refs}]`),
/// and its ratsnest as `board ratsnest --ref` would read it there.
struct Judged {
    errors: Vec<super::drc::Finding>,
    shown: Value,
    ratsnest_nm: i64,
    /// The board's lint points with the part there (ryueda 16.I).
    lint_points: i64,
}

/// The errors a part's site would have (ryueda 17.D): judged as if the
/// part stood there and nowhere else. The findings the board has now that
/// name the part (its present place may be bad) excuse nothing, and an
/// error naming one of its pads or holes (`J11/@p2#hole`) is its own.
/// Designators' findings are left out: a designator moves apart. Its
/// ratsnest (ryueda 23.D, #1684) is the sum of the open connections with
/// an end on the part, after the dry run's pours are refilled: a net a
/// pour already joins adds nothing.
fn part_judged(
    session: &mut Session,
    id: &Id,
    w: Writes,
    label: &str,
    before: &Before,
    points: &super::lint::Points,
) -> Result<Judged> {
    let me = format!("{id}:{label}");
    let mine = |r: &str| {
        r == me
            || r.strip_prefix(me.as_str())
                .is_some_and(|t| t.starts_with('/') || t.starts_with('#'))
    };
    let base: Vec<std::sync::Arc<super::drc::Finding>> = before
        .iter()
        .flat_map(|b| b.iter())
        .filter(|f| !f.refs.iter().any(|r| mine(r)))
        .cloned()
        .collect();
    let pads = format!("{me}/");
    as_if_in(session, id, w, |p, after| {
        let ours: BTreeSet<String> = after
            .findings
            .iter()
            .flat_map(|f| f.refs.iter())
            .filter(|r| mine(r))
            .cloned()
            .collect();
        // A designator is placed apart (`--ref-at`, its own find-site):
        // where it lands decides no part's site (ryueda 16.B).
        let mut errors = added_errors(&base, &after.findings, &ours);
        errors.retain(|f| !super::drc::about_a_designator(f));
        let shown = errors
            .iter()
            .map(|f| json!({"code": f.code, "message": f.message, "refs": f.refs}))
            .collect();
        let ratsnest_nm = part_ratsnest(after, &pads);
        Ok(Judged {
            errors,
            shown: Value::Array(shown),
            ratsnest_nm,
            lint_points: points.on(p, &p.boards[id], after)?,
        })
    })?
}

/// The open connections with an end on a pad under `pads` (`{id}:{label}/`),
/// summed: what `board ratsnest --ref` lists, but only the nets those pads
/// are on are measured (ryueda 23.D; every net was 3 s a part site on the
/// buck).
fn part_ratsnest(after: &super::drc::BoardCheck, pads: &str) -> i64 {
    let nets: BTreeSet<&str> = after
        .shapes
        .pads
        .iter()
        .filter(|p| p.reference.starts_with(pads))
        .filter_map(|p| p.net.as_deref())
        .collect();
    let c = &after.conn;
    c.report
        .opens
        .iter()
        .filter(|o| nets.contains(o.net.as_str()))
        .flat_map(|o| super::connect::connections(c, o))
        .filter(|x| {
            c.built.reference(&x.a.0).starts_with(pads)
                || c.built.reference(&x.b.0).starts_with(pads)
        })
        .map(|x| x.distance.nm)
        .sum()
}

/// Part sites: the legaliser's places at each quarter turn on the part's
/// side, near `--near`, tried in order of the sum of each pad's distance
/// to the nearest pad of its net elsewhere, then the turn, then the
/// legaliser's order; each judged by DRC. The part's current place is
/// answered too, marked `current` and judged the same, legal or not
/// (ryueda 23.D, #1684). Answered legal first, then by the ratsnest each
/// would leave, the pours counted (23.D), then the lint points the board
/// would have (16.I).
fn parts(
    session: &mut Session,
    id: &Id,
    ask: &Value,
    count: usize,
    before: &Before,
) -> Result<Vec<Value>> {
    let check = session.board_check(id)?;
    let p = session.project();
    let unit = p.manifest.default_unit;
    let b = &p.boards[id];
    let file = board_of(b)?;
    let board_s = id.to_string();
    let (_, occs) = super::occ::occurrences(p, &file.design)?;
    let o = occurrence(
        &occs,
        &file.design,
        field(ask, "part").and_then(Value::as_str),
        "part",
    )?;
    let f = o
        .footprint
        .ok_or_else(|| invalid(format!("{} has no footprint", o.label()), "part"))?;
    // A point isn't a REF (ryueda 17.D's round): said so, with what is.
    let point = |what: &str| {
        invalid(
            format!(
                "--near for a part's site is a part or pad (U3, U3/24), not a point ({what}): name the part beside the place you want"
            ),
            "near",
        )
    };
    if let Some(v @ Value::Array(_)) = field(ask, "near") {
        return Err(point(&v.to_string()));
    }
    let near = field(ask, "near")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("a part's site needs --near REF", "near"))?;
    if near.split(',').count() == 2
        && near
            .split(',')
            .all(|x| coord::nm(&json!(x.trim()), unit).is_ok())
    {
        return Err(point(near));
    }
    let within = match field(ask, "within") {
        Some(v) => coord::nm(v, unit)?,
        None => PART_NEAR_NM,
    };
    let now = b
        .placements
        .get(&o.reference)
        .and_then(|x| x.item.as_ref().ok())
        .cloned();
    let side = now.as_ref().map_or(PlacementSide::Top, |x| x.side);
    let n = check.shapes.n();
    let constraints = [Constraint::Near {
        near: near.to_owned(),
        within_nm: within,
    }];
    // Each pad's partners: the other parts' pads of its net.
    let others: Vec<(String, Point)> = check
        .shapes
        .pads
        .iter()
        .filter(|pd| pd.occurrence != o.reference)
        .filter_map(|pd| Some((pd.net.clone()?, pd.at)))
        .collect();
    let score_at = |at: Point, rot: i64| -> i64 {
        let place = Place {
            at,
            rot: Mdeg::new(rot),
            mirror: side == PlacementSide::Bottom,
            scale: None,
        };
        let (pads, _) =
            super::shapes::part(&board_s, o, f, place, &check.preset, n, &Default::default());
        pads.iter()
            .filter_map(|pd| {
                let net = pd.net.as_ref()?;
                others
                    .iter()
                    .filter(|(m, _)| m == net)
                    .map(|(_, q)| {
                        let (dx, dy) = ((q.x - pd.at.x) as f64, (q.y - pd.at.y) as f64);
                        ryu_math::sqrt(dx * dx + dy * dy).round() as i64
                    })
                    .min()
            })
            .sum()
    };
    let mut cands: Vec<(i64, i64, usize, Point, Option<super::refsite::Site>)> = Vec::new();
    let mut last_err = None;
    // The part's own field overrides: its designator is judged where they
    // put it (#1813).
    let fields = now.as_ref().map(|n| n.fields.clone()).unwrap_or_default();
    for rot in [0i64, 90_000, 180_000, 270_000] {
        let a = super::place::Ask {
            occ: o,
            rotation_mdeg: rot,
            side,
            constraints: &constraints,
            now: None,
            fields: &fields,
            strict: true,
        };
        match super::place::legal_sites(
            &board_s,
            &check.shapes,
            &check.rules,
            &check.preset,
            &a,
            super::place::Take::First(count * 4),
        ) {
            Ok((sites, _)) => {
                for (at, tried, moved) in sites {
                    cands.push((score_at(at, rot), rot, tried, at, moved));
                }
            }
            Err(e) => last_err = Some(e),
        }
    }
    let (label, reference) = (o.label().to_owned(), o.reference.clone());
    let points = super::lint::Points::of(p, b);
    drop(check);
    cands.sort_by_key(|c| (c.0, c.1, c.2, c.3));
    let mut out = Vec::new();
    for (_, rot, _, at, moved) in &cands {
        if out.len() >= count {
            break;
        }
        let mut pl: Placement = now.clone().unwrap_or_default();
        pl.at = [at.x, at.y];
        pl.rotation_mdeg = *rot;
        pl.side = side;
        if let Some(site) = moved {
            let r = pl
                .fields
                .reference
                .get_or_insert_with(super::file::FieldPlace::default);
            r.at = Some(site.ref_at);
            r.rotation_mdeg = Some(site.rotation_mdeg);
        }
        let mut w = Writes::default();
        w.put(placement_path(id, &reference), &pl, PLACEMENT_KIND);
        let j = part_judged(session, id, w, &label, before, &points)?;
        if !j.errors.is_empty() {
            continue;
        }
        let mut op = json!({"ref": label, "at": [at.x, at.y], "rotation": format!("{} deg", crate::coord::degrees(*rot))});
        if let Some(site) = moved {
            op["ref_at"] = json!(site.ref_at);
            op["ref_rotation"] =
                json!(format!("{} deg", crate::coord::degrees(site.rotation_mdeg)));
        }
        let designator = moved.as_ref().map(super::place::designator_json);
        out.push(json!({
            "at": [at.x, at.y],
            "rotation_mdeg": rot,
            "side": if side == PlacementSide::Bottom { "bottom" } else { "top" },
            "ratsnest_nm": j.ratsnest_nm,
            "lint_points": j.lint_points,
            "legal": true,
            "command": "board place",
            "ops": [op],
        }));
        if let Some(d) = designator {
            out.last_mut().unwrap()["designator"] = d;
        }
    }
    // ryueda 23.D (#1684): where the part is now, judged as the others.
    if let Some(pl0) = now.as_ref() {
        let mut found = false;
        for s in &mut out {
            if s["at"] == json!(pl0.at) && s["rotation_mdeg"] == json!(pl0.rotation_mdeg) {
                s["current"] = json!(true);
                found = true;
            }
        }
        if !found {
            let mut w = Writes::default();
            w.put(placement_path(id, &reference), pl0, PLACEMENT_KIND);
            let j = part_judged(session, id, w, &label, before, &points)?;
            out.push(json!({
                "at": pl0.at,
                "rotation_mdeg": pl0.rotation_mdeg,
                "side": if pl0.side == PlacementSide::Bottom { "bottom" } else { "top" },
                "ratsnest_nm": j.ratsnest_nm,
            "lint_points": j.lint_points,
                "current": true,
                "legal": j.errors.is_empty(),
                "findings": j.shown,
                "command": "board place",
                "ops": [{"ref": label, "at": pl0.at, "rotation": format!("{} deg", crate::coord::degrees(pl0.rotation_mdeg))}],
            }));
        }
    }
    out.sort_by_key(|v| {
        (
            v["legal"] == false,
            v["ratsnest_nm"].as_i64(),
            v["lint_points"].as_i64(),
        )
    });
    if out.is_empty() {
        return Err(match last_err {
            Some(e) if cands.is_empty() => e,
            _ => none(&label, within, cands.len(), Vec::new()),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod ratsnest_tests {
    use super::*;

    /// [`part_ratsnest`] measures only the part's nets: on every part of
    /// the buck and the RP2040, it is what the whole board's ratsnest
    /// (`board ratsnest --ref`) sums for that part.
    #[test]
    fn a_parts_ratsnest_is_the_whole_ratsnests_for_its_pads() {
        let mut some = 0;
        for name in ["buck-board", "rp2040-placed"] {
            let (_dir, p, _) = crate::netlist::tests::fixture(name);
            for (id, b) in &p.boards {
                let check = super::super::drc::check(&p, b).unwrap();
                let all = super::super::cmd::connections(&check);
                let parts: BTreeSet<String> = check
                    .shapes
                    .pads
                    .iter()
                    .filter_map(|pd| Some(format!("{}/", pd.reference.split_once('/')?.0)))
                    .collect();
                assert!(parts.len() > 3, "{name}: {parts:?}");
                for pads in &parts {
                    let end = |v: &Value, k: &str| {
                        v[k].as_str().is_some_and(|r| r.starts_with(pads.as_str()))
                    };
                    let want: i64 = all
                        .iter()
                        .filter(|v| end(v, "a") || end(v, "b"))
                        .filter_map(|v| v["distance_nm"].as_i64())
                        .sum();
                    assert_eq!(part_ratsnest(&check, pads), want, "{name} {id} {pads}");
                    some += usize::from(want > 0);
                }
            }
        }
        assert!(some > 0, "no part has an open connection");
    }
}
