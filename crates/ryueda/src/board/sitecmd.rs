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
    Ctx, ROUTING_GRID_NM, VIA_SEARCH_NM, added_errors, as_if, build, judged, steps_json,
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
pub const DESIGNATOR_STEP_NM: i64 = 250_000;
pub const DESIGNATOR_REACH_NM: i64 = 3_000_000;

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
    let net = net_of(&nets(p, &file.design)?, &file.design, net_text)?;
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
    drop(check);
    let mut out: Vec<(i64, Value)> = Vec::new();
    for at in cands {
        if out.len() >= count {
            break;
        }
        let (lo, hi) = (span[0], *span.last().expect("a span"));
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
                out.push((
                    stub,
                    json!({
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
                    }),
                ));
            }
            None => {
                let p = session.project();
                let taken: BTreeSet<String> =
                    p.boards[id].vias.keys().map(ToString::to_string).collect();
                let vid = new_id(None, "via", |s| taken.contains(s))?;
                let v = Via {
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
                out.push((
                    dist,
                    json!({
                        "at": [at.x, at.y],
                        "distance_nm": dist,
                        "layers": layers,
                        "command": "board via add",
                        "ops": [{"net": net, "at": [at.x, at.y]}],
                    }),
                ));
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
    // By the stub's length (or distance), then the grid's order.
    out.sort_by_key(|(k, _)| *k);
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

/// Designator sites: round the part's courtyard in its own frame (n, s,
/// e, w, then the corners), at 0° then 90°, stepping out by
/// `DESIGNATOR_STEP_NM`; each clear of other parts' designators and
/// silk, every pad's mask opening on its side, and the outline; ranked
/// by step, then position, then reading order.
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
    let f = o
        .footprint
        .ok_or_else(|| invalid(format!("{} has no footprint", o.label()), "designator"))?;
    let pl = b
        .placements
        .get(&o.reference)
        .and_then(|x| x.item.as_ref().ok())
        .cloned()
        .ok_or_else(|| invalid(format!("{} isn't placed", o.label()), "designator"))?;
    let n = check.shapes.n();
    let preset = check.preset.clone();
    let opts = BodyOptions::default();
    let owner = format!("{board_s}:{}", o.label());
    let place = Place {
        at: Point::new(pl.at[0], pl.at[1]),
        rot: Mdeg::new(pl.rotation_mdeg),
        mirror: pl.side == PlacementSide::Bottom,
        scale: None,
    };
    let frame = Place {
        at: Point::new(0, 0),
        rot: Mdeg::new(0),
        mirror: false,
        scale: None,
    };
    // The courtyard (else the pads) in the part's own frame.
    let (pads0, court0) =
        super::shapes::part(&board_s, o, f, frame, &preset, n, &Default::default());
    let own = court0
        .map(|c| c.shape)
        .unwrap_or_else(|| super::place::union(pads0.iter().map(|x| &x.copper)));
    let Some(bx) = own.bounds() else {
        return Err(invalid(
            format!("{} draws nothing", o.label()),
            "designator",
        ));
    };
    // What a designator must clear.
    let side = if pl.side == PlacementSide::Bottom {
        "bottom"
    } else {
        "top"
    };
    let si = usize::from(pl.side == PlacementSide::Bottom);
    let mut avoid: Vec<Body> = Vec::new();
    for d in check.shapes.designators.iter().filter(|d| d.owner != owner) {
        avoid.push(Body::of_shape(&d.shape, &opts));
    }
    for (who, shape) in check
        .shapes
        .layers
        .get(&format!("silk.{side}"))
        .into_iter()
        .flatten()
    {
        if *who != owner {
            avoid.push(Body::of_shape(shape, &opts));
        }
    }
    for pd in &check.shapes.pads {
        if let Some(m) = &pd.mask[si] {
            avoid.push(Body::of_shape(m, &opts));
        }
    }
    let outline = Body::of_shape(&check.shapes.outline, &opts);
    let edges = Body::of_shape(&check.shapes.edges, &opts);
    let mut geometric: Vec<(Point, i64, i64, Placement)> = Vec::new();
    let mut tried = 0usize;
    let base = pl.fields.reference.clone().unwrap_or_default();
    let steps = DESIGNATOR_REACH_NM / DESIGNATOR_STEP_NM;
    'all: for k in 0..=steps {
        let gap = 100_000 + k * DESIGNATOR_STEP_NM;
        for rot in [0i64, 90_000] {
            // The text's half extents at this rotation, from a trial draw.
            let probe = super::file::PartFields {
                reference: Some(super::file::FieldPlace {
                    at: Some([0, 0]),
                    rotation_mdeg: Some(rot),
                    ..base.clone()
                }),
                value: pl.fields.value.clone(),
            };
            let Some(d0) = super::shapes::designator(&board_s, o, f, frame, &preset, n, &probe)
            else {
                return Err(invalid(
                    format!("{} shows no designator", o.label()),
                    "designator",
                ));
            };
            let Some(tb) = d0.shape.bounds() else {
                continue;
            };
            let (hw, hh) = ((tb.max.x - tb.min.x) / 2, (tb.max.y - tb.min.y) / 2);
            let cx = (bx.min.x + bx.max.x) / 2;
            let cy = (bx.min.y + bx.max.y) / 2;
            let positions = [
                Point::new(cx, bx.max.y + gap + hh),
                Point::new(cx, bx.min.y - gap - hh),
                Point::new(bx.max.x + gap + hw, cy),
                Point::new(bx.min.x - gap - hw, cy),
                Point::new(bx.max.x + gap + hw, bx.max.y + gap + hh),
                Point::new(bx.min.x - gap - hw, bx.max.y + gap + hh),
                Point::new(bx.max.x + gap + hw, bx.min.y - gap - hh),
                Point::new(bx.min.x - gap - hw, bx.min.y - gap - hh),
            ];
            for at in positions {
                tried += 1;
                let fields = super::file::PartFields {
                    reference: Some(super::file::FieldPlace {
                        at: Some([at.x, at.y]),
                        rotation_mdeg: Some(rot),
                        ..base.clone()
                    }),
                    value: pl.fields.value.clone(),
                };
                let Some(d) = super::shapes::designator(&board_s, o, f, place, &preset, n, &fields)
                else {
                    continue;
                };
                let db = Body::of_shape(&d.shape, &opts);
                let inside = db
                    .solids
                    .iter()
                    .all(|x| measure::contains(&outline, x.probe()).is_yes())
                    && measure::touches(&db, &edges) == Verdict::No;
                if !inside
                    || avoid
                        .iter()
                        .any(|a| measure::touches(&db, a) != Verdict::No)
                {
                    continue;
                }
                let mut np = pl.clone();
                np.fields = fields;
                geometric.push((at, rot, gap, np));
                if geometric.len() >= SITE_TRIES {
                    break 'all;
                }
            }
        }
    }
    let (label, reference) = (o.label().to_owned(), o.reference.clone());
    drop(check);
    // Judged by DRC as it would be, in order: no silk finding names it.
    let old: BTreeSet<String> = before.iter().flatten().map(|x| x.id.clone()).collect();
    let mut found: Vec<Value> = Vec::new();
    for (at, rot, gap, np) in geometric {
        let mut w = Writes::default();
        w.put(placement_path(id, &reference), &np, PLACEMENT_KIND);
        let silk = as_if(session, id, w, |after| {
            after.findings.iter().any(|x| {
                !old.contains(&x.id)
                    && matches!(
                        x.code,
                        Code::SilkOverlap
                            | Code::SilkOffBoard
                            | Code::SilkOverPad
                            | Code::SilkOverVia
                            | Code::DesignatorUnreadable
                            | Code::DesignatorUnderPart
                            | Code::SilkTextSmall
                    )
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
            "ops": [{"ref": label, "ref_at": [at.x, at.y], "ref_rotation": rot}],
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

/// The errors a part's site would have (ryueda 17.D): judged as if the
/// part stood there and nowhere else. The findings the board has now that
/// name the part (its present place may be bad) excuse nothing, and an
/// error naming one of its pads or holes (`J11/@p2#hole`) is its own.
fn part_errors(
    session: &mut Session,
    id: &Id,
    w: Writes,
    label: &str,
    before: &Before,
) -> Result<Vec<super::drc::Finding>> {
    let me = format!("{id}:{label}");
    let mine = |r: &str| {
        r == me
            || r.strip_prefix(me.as_str())
                .is_some_and(|t| t.starts_with('/') || t.starts_with('#'))
    };
    let base: Vec<super::drc::Finding> = before
        .clone()
        .unwrap_or_default()
        .into_iter()
        .filter(|f| !f.refs.iter().any(|r| mine(r)))
        .collect();
    as_if(session, id, w, |after| {
        let ours: BTreeSet<String> = after
            .findings
            .iter()
            .flat_map(|f| f.refs.iter())
            .filter(|r| mine(r))
            .cloned()
            .collect();
        added_errors(&base, &after.findings, &ours)
    })
}

/// Part sites: the legaliser's places at each quarter turn on the part's
/// side, near `--near`, ranked by the sum of each pad's distance to the
/// nearest pad of its net elsewhere (shortest routing first), then the
/// turn, then the legaliser's order; each judged by DRC.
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
    let mut cands: Vec<(i64, i64, usize, Point)> = Vec::new();
    let mut last_err = None;
    for rot in [0i64, 90_000, 180_000, 270_000] {
        let a = super::place::Ask {
            occ: o,
            rotation_mdeg: rot,
            side,
            constraints: &constraints,
            now: None,
        };
        match super::place::legal_sites(
            &board_s,
            &check.shapes,
            &check.rules,
            &check.preset,
            &a,
            count * 4,
        ) {
            Ok((sites, _)) => {
                for (at, tried) in sites {
                    let place = Place {
                        at,
                        rot: Mdeg::new(rot),
                        mirror: side == PlacementSide::Bottom,
                        scale: None,
                    };
                    let (pads, _) = super::shapes::part(
                        &board_s,
                        o,
                        f,
                        place,
                        &check.preset,
                        n,
                        &Default::default(),
                    );
                    let score: i64 = pads
                        .iter()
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
                        .sum();
                    cands.push((score, rot, tried, at));
                }
            }
            Err(e) => last_err = Some(e),
        }
    }
    let (label, reference) = (o.label().to_owned(), o.reference.clone());
    drop(check);
    cands.sort();
    let mut out = Vec::new();
    for (score, rot, _, at) in &cands {
        if out.len() >= count {
            break;
        }
        let mut pl: Placement = now.clone().unwrap_or_default();
        pl.at = [at.x, at.y];
        pl.rotation_mdeg = *rot;
        pl.side = side;
        let mut w = Writes::default();
        w.put(placement_path(id, &reference), &pl, PLACEMENT_KIND);
        if !part_errors(session, id, w, &label, before)?.is_empty() {
            continue;
        }
        out.push(json!({
            "at": [at.x, at.y],
            "rotation_mdeg": rot,
            "side": if side == PlacementSide::Bottom { "bottom" } else { "top" },
            "ratsnest_nm": score,
            "command": "board place",
            "ops": [{"ref": label, "at": [at.x, at.y], "rotation": rot}],
        }));
    }
    if out.is_empty() {
        return Err(match last_err {
            Some(e) if cands.is_empty() => e,
            _ => none(&label, within, cands.len(), Vec::new()),
        });
    }
    Ok(out)
}
