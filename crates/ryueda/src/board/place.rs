//! Placement by constraint (design 924): a placement's constraints judged
//! on every check, exactly, and the legaliser that finds a place where
//! they hold (Task 5).

use super::drc::{Finding, finding};
use super::file::{Constraint, EdgeSide, Placement, PlacementSide};
use super::load::BoardFiles;
use super::occ::Occ;
use super::preset::Preset;
use super::rules::Rules;
use super::shapes::BoardShapes;
use super::shapes::PadInfo;
use crate::error::Code;
use crate::error::{Error, Result};
use crate::fault::Severity;
use ryu_board::geom::Rect;
use ryu_board::geom::{Mdeg, Place, Point};
use ryu_board::model::Polarity;
use ryu_board::shape::Shape;
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use serde_json::{Value, json};

/// Every listed shape as one.
pub(crate) fn union<'a>(shapes: impl IntoIterator<Item = &'a Shape>) -> Shape {
    let mut out = Shape::default();
    for s in shapes {
        out.parts.extend(s.parts.iter().cloned());
    }
    out
}

/// A part's pads' copper, every layer as one shape.
pub(crate) fn part_copper(s: &BoardShapes, occurrence: &str) -> Shape {
    union(
        s.pads
            .iter()
            .filter(|p| p.occurrence == occurrence)
            .map(|p| &*p.copper),
    )
}

/// A part's courtyard, else its pads' copper.
pub(crate) fn part_body_shape(s: &BoardShapes, owner: &str, occurrence: &str) -> Shape {
    s.courtyards
        .iter()
        .find(|c| c.owner == owner)
        .map(|c| c.shape.clone())
        .unwrap_or_else(|| part_copper(s, occurrence))
}

/// What `near`'s target names: a pad (`U1/7`) or a part (`U1`), with its
/// full reference; `None` when the board has neither.
pub(crate) fn target(s: &BoardShapes, board: &str, r: &str) -> Option<(String, Shape)> {
    let full = if r.contains(':') {
        r.to_owned()
    } else {
        format!("{board}:{r}")
    };
    if let Some(p) = s.pads.iter().find(|p| p.reference == full) {
        return Some((full, (*p.copper).clone()));
    }
    let prefix = format!("{full}/");
    let pads: Vec<&Shape> = s
        .pads
        .iter()
        .filter(|p| p.reference.starts_with(&prefix))
        .map(|p| &*p.copper)
        .collect();
    (!pads.is_empty()).then(|| (full, union(pads)))
}

/// How far a box lies inside the outline's box from `side`, measured
/// perpendicular to it.
pub(crate) fn from_side(outline: Rect, b: Rect, side: EdgeSide) -> i64 {
    match side {
        EdgeSide::Left => b.min.x - outline.min.x,
        EdgeSide::Right => outline.max.x - b.max.x,
        EdgeSide::Bottom => b.min.y - outline.min.y,
        EdgeSide::Top => outline.max.y - b.max.y,
        EdgeSide::Any => unreachable!("any is measured against the edges"),
    }
}

fn unmet(
    board: &str,
    owner: &str,
    other: String,
    c: &Constraint,
    message: String,
    details: Value,
) -> Finding {
    let mut d = details;
    d["constraint"] = json!(c);
    finding(
        Code::PlacementConstraintUnmet,
        Severity::Error,
        board,
        vec![owner.to_owned(), other],
        message,
        d,
    )
}

/// One constraint of one part, judged: a finding when it isn't met.
pub(crate) fn judge_one(
    board: &str,
    label: &str,
    occurrence: &str,
    s: &BoardShapes,
    pl: &Placement,
    c: &Constraint,
) -> Option<Finding> {
    let owner = format!("{board}:{label}");
    let opts = BodyOptions::default();
    match c {
        Constraint::Side { side } => (pl.side != *side).then(|| {
            unmet(
                board,
                &owner,
                format!("{board}:side/{}", side.name()),
                c,
                format!("{owner} must be on the {}", side.name()),
                json!({}),
            )
        }),
        Constraint::Near { near, within_nm } => {
            let Some((full, shape)) = target(s, board, near) else {
                return Some(unmet(
                    board,
                    &owner,
                    format!("{board}:{near}"),
                    c,
                    format!("{owner} must be near {near}, which isn't on the board"),
                    json!({"missing": true}),
                ));
            };
            let a = Body::of_shape(&part_copper(s, occurrence), &opts);
            let b = Body::of_shape(&shape, &opts);
            let v = measure::within(&a, &b, *within_nm);
            (v != Verdict::Yes).then(|| {
                let d = measure::distance(&a, &b).map(|d| d.nm);
                unmet(board, &owner, full.clone(), c,
                    format!("{owner} must be within {within_nm} nm of {full}"),
                    json!({"distance_nm": d, "within_nm": within_nm, "uncertain": v == Verdict::Uncertain}))
            })
        }
        Constraint::Edge { edge, within_nm } => {
            let body = part_body_shape(s, &owner, occurrence);
            let other = format!("{board}:edge/{}", edge.name());
            let message = format!(
                "{owner} must be within {within_nm} nm of the board's {} edge",
                edge.name()
            );
            if *edge == EdgeSide::Any {
                let a = Body::of_shape(&body, &opts);
                let e = Body::of_shape(&s.edges, &opts);
                let v = measure::within(&a, &e, *within_nm);
                return (v != Verdict::Yes).then(|| {
                    let d = measure::distance(&a, &e).map(|d| d.nm);
                    unmet(board, &owner, other, c, message,
                        json!({"distance_nm": d, "within_nm": within_nm, "uncertain": v == Verdict::Uncertain}))
                });
            }
            let (Some(o), Some(b)) = (s.outline.bounds(), body.bounds()) else {
                return Some(unmet(
                    board,
                    &owner,
                    other,
                    c,
                    message,
                    json!({"missing": true}),
                ));
            };
            let d = from_side(o, b, *edge);
            (d > *within_nm).then(|| {
                unmet(
                    board,
                    &owner,
                    other,
                    c,
                    message,
                    json!({"distance_nm": d, "within_nm": within_nm, "uncertain": false}),
                )
            })
        }
    }
}

/// Every placed part's constraints, judged (a DRC rule), and its
/// rotation against its rules' (ryueda 16.E).
pub fn constraints(
    board: &str,
    b: &BoardFiles,
    occs: &[Occ],
    s: &BoardShapes,
    rules: &Rules,
) -> Vec<Finding> {
    let mut out = Vec::new();
    let mut placed = Vec::new();
    for o in occs {
        let Some(Ok(pl)) = b.placements.get(&o.reference).map(|l| l.item.as_ref()) else {
            continue;
        };
        for c in &pl.constraints {
            out.extend(judge_one(board, o.label(), &o.reference, s, pl, c));
        }
        placed.push((format!("{board}:{}", o.label()), pl));
    }
    out.extend(by_rules(board, rules, &placed));
    out
}

/// Parts on a side their rules forbid (an error), turned to a rotation
/// their rules don't list, or polarised parts off their group's rotation
/// (warnings) (ryueda 16.E). `placed` is each part's owner
/// (`<board>:<label>`) and placement.
pub fn by_rules(board: &str, rules: &Rules, placed: &[(String, &Placement)]) -> Vec<Finding> {
    let labels = rules.labels();
    let mut out = Vec::new();
    let mut groups: std::collections::BTreeMap<String, Vec<(&str, i64)>> = Default::default();
    for (owner, pl) in placed {
        let subj = rules.subject_placed(owner, &labels, pl.side == PlacementSide::Bottom);
        let rot = pl.rotation_mdeg.rem_euclid(360_000);
        if let Some((allowed, src)) = rules.sides_of(&subj)
            && !allowed.contains(&pl.side)
        {
            out.push(finding(
                Code::PlacementSide,
                Severity::Error,
                board,
                vec![owner.clone()],
                format!(
                    "{owner} is on the {}, which its rules ({src}) forbid",
                    pl.side.name()
                ),
                json!({"side": pl.side, "allowed": allowed, "rule": src}),
            ));
        }
        if let Some((allowed, src)) = rules.orientations_of(&subj)
            && !allowed.contains(&rot)
        {
            out.push(finding(
                Code::PlacementOrientation,
                Severity::Warning,
                board,
                vec![owner.clone()],
                format!(
                    "{owner} is turned {} mdeg, which its rules ({src}) don't list",
                    pl.rotation_mdeg
                ),
                json!({"rotation_mdeg": pl.rotation_mdeg, "allowed": allowed, "rule": src}),
            ));
        }
        if let Some(src) = rules.polarised_same_of(&subj) {
            groups.entry(src).or_default().push((owner, rot));
        }
    }
    for (src, parts) in groups {
        let mut count: std::collections::BTreeMap<i64, usize> = Default::default();
        for (_, r) in &parts {
            *count.entry(*r).or_default() += 1;
        }
        // The most common rotation, ties to the lower angle.
        let Some(win) = count
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
            .map(|(r, _)| *r)
        else {
            continue;
        };
        for (owner, r) in parts.into_iter().filter(|(_, r)| *r != win) {
            out.push(finding(
                Code::PlacementOrientation,
                Severity::Warning,
                board,
                vec![owner.to_owned()],
                format!("{owner} is turned {r} mdeg; its polarised group ({src}) is at {win}"),
                json!({"rotation_mdeg": r, "allowed": [win], "rule": src, "polarised_same": true}),
            ));
        }
    }
    out
}

/// The most candidates the legaliser tries.
pub const MAX_CANDIDATES: usize = 250_000;

/// What the legaliser is asked to place.
pub struct Ask<'a> {
    pub occ: &'a Occ<'a>,
    pub rotation_mdeg: i64,
    pub side: PlacementSide,
    pub constraints: &'a [Constraint],
    /// Where the part is now, if it is placed.
    pub now: Option<[i64; 2]>,
    /// The placement's field overrides: its designator is judged where
    /// they put it, and one they place is never moved (#1813).
    pub fields: &'a super::file::PartFields,
    /// Whether the guard judges the place (not `--allow-errors`): then a
    /// candidate whose openings meet another part's silk is skipped and
    /// its own designator moved clear (#1813). Otherwise the legaliser
    /// places as it always has, the caller having taken the errors.
    pub strict: bool,
}

fn apart(a: Rect, b: Rect, d: i64) -> bool {
    a.max.x.saturating_add(d) < b.min.x
        || b.max.x.saturating_add(d) < a.min.x
        || a.max.y.saturating_add(d) < b.min.y
        || b.max.y.saturating_add(d) < a.min.y
}

/// Another item a candidate must clear.
struct Other {
    reference: String,
    net: Option<String>,
    /// Copper layers it is on, by index.
    on: Vec<bool>,
    body: Body,
    bounds: Rect,
}

fn others(board: &str, s: &BoardShapes, occurrence: &str, opts: &BodyOptions) -> Vec<Other> {
    let n = s.n();
    let mut out = Vec::new();
    let mut push = |reference: String, net: Option<String>, on: Vec<bool>, shape: &Shape| {
        if let Some(bounds) = shape.bounds() {
            out.push(Other {
                reference,
                net,
                on,
                body: Body::of_shape(shape, opts),
                bounds,
            });
        }
    };
    for p in s.pads.iter().filter(|p| p.occurrence != occurrence) {
        push(
            p.reference.clone(),
            p.net.clone(),
            (0..n).map(|l| p.on(l, n)).collect(),
            &p.copper,
        );
    }
    for t in &s.tracks {
        let l = t.layer.index(n).unwrap_or(0);
        push(
            format!("{board}:track/{}", t.id),
            Some(t.net.clone()),
            (0..n).map(|i| i == l).collect(),
            &t.shape,
        );
    }
    for v in &s.vias {
        push(
            format!("{board}:via/{}", v.id),
            Some(v.net.clone()),
            (0..n).map(|i| (v.from..=v.to).contains(&i)).collect(),
            &v.shape,
        );
    }
    out
}

/// What stopped a candidate, in `placement_no_room`'s words.
fn said(code: Code, by: &str) -> String {
    match code {
        Code::DrcEdgeClearance => "the board's edge".into(),
        Code::RoomOutside => format!("room {by} holds it"),
        Code::RoomIntruder => format!("strict room {by}"),
        _ => by.to_owned(),
    }
}

/// What stops a candidate, if anything: the board's edge, another
/// courtyard, or another net's copper; with the code DRC has for it.
#[allow(clippy::too_many_arguments)]
fn blocked(
    s: &BoardShapes,
    rules: &Rules,
    owner: &str,
    side: PlacementSide,
    pads: &[PadInfo],
    body: &Shape,
    others: &[Other],
    rooms: &[PartRoom],
    opts: &BodyOptions,
) -> Option<(Code, String)> {
    let n = s.n();
    let b = Body::of_shape(body, opts);
    let outline = Body::of_shape(&s.outline, opts);
    let edges = Body::of_shape(&s.edges, opts);
    let inside = b
        .solids
        .iter()
        .all(|x| measure::contains(&outline, x.probe()).is_yes());
    let ec = rules.edge_clearance(None).value;
    let near_edge = if ec > 0 {
        measure::closer(&b, &edges, ec)
    } else {
        measure::touches(&b, &edges)
    };
    if !inside || near_edge != Verdict::No {
        return Some((
            Code::DrcEdgeClearance,
            format!("{}:edge", owner.split_once(':').map_or(owner, |x| x.0)),
        ));
    }
    let gap = rules.courtyard_clearance().value;
    let bottom = side == PlacementSide::Bottom;
    for c in s
        .courtyards
        .iter()
        .filter(|c| c.owner != owner && c.bottom == bottom)
    {
        let theirs = Body::of_shape(&c.shape, opts);
        let v = if gap == 0 {
            measure::touches(&b, &theirs)
        } else {
            measure::closer(&b, &theirs, gap)
        };
        if v != Verdict::No {
            return Some((Code::DrcCourtyardOverlap, c.owner.clone()));
        }
    }
    let outer = if bottom { n - 1 } else { 0 };
    for k in s.keepouts.iter().filter(|k| {
        k.keeps.contains(&crate::footprint::Keep::Placements) && k.layers.contains(&outer)
    }) {
        if measure::touches(&b, &Body::of_shape(&k.shape, opts)) != Verdict::No {
            return Some((Code::DrcKeepout, k.reference.clone()));
        }
    }
    // ryueda 16.E: a room's part stays wholly inside it, and a stranger
    // out of a strict one.
    for r in rooms {
        if r.belongs && !r.area.holds(&b) {
            return Some((Code::RoomOutside, r.reference.clone()));
        }
        if !r.belongs && r.strict && r.area.touches(&b) {
            return Some((Code::RoomIntruder, r.reference.clone()));
        }
    }
    for p in pads {
        let Some(pb) = p.copper.bounds() else {
            continue;
        };
        let mine = Body::of_shape(&p.copper, opts);
        let a: Vec<&str> = p.net.iter().map(String::as_str).collect();
        for o in others {
            if o.net.is_some() && o.net == p.net {
                continue;
            }
            if !(0..n).any(|l| p.on(l, n) && o.on[l]) {
                continue;
            }
            let theirs: Vec<&str> = o.net.iter().map(String::as_str).collect();
            let need = rules.pair_clearance(&a, &theirs).value;
            if apart(pb, o.bounds, need) {
                continue;
            }
            if measure::closer(&mine, &o.body, need) != Verdict::No {
                return Some((Code::DrcClearance, o.reference.clone()));
            }
        }
    }
    None
}

/// A room as one part's search sees it (ryueda 16.E): its area, and
/// whether the part belongs in it (its query names the part, and it holds
/// the part's side), judged once a search.
struct PartRoom {
    reference: String,
    area: super::room::Area,
    bounds: Option<Rect>,
    belongs: bool,
    strict: bool,
}

/// The rooms that bear on a part placed on `side`: the ones it belongs
/// in, and the strict ones it doesn't.
fn part_rooms(
    s: &BoardShapes,
    rules: &Rules,
    owner: &str,
    side: PlacementSide,
    opts: &BodyOptions,
) -> Vec<PartRoom> {
    let labels = rules.labels();
    s.rooms
        .iter()
        .filter_map(|r| {
            let named = r.parts.matches(&rules.subject_owner(owner, &labels));
            let belongs = named && (r.sides.is_empty() || r.sides.contains(&side));
            (belongs || r.strict).then(|| PartRoom {
                reference: r.reference.clone(),
                area: super::room::Area::of(&r.shape, opts),
                bounds: r.shape.bounds(),
                belongs,
                strict: r.strict,
            })
        })
        .collect()
}

/// Whether one constraint holds for a candidate's copper and body.
fn holds(
    c: &Constraint,
    copper: &Body,
    body: &Shape,
    side: PlacementSide,
    s: &BoardShapes,
    target: Option<&Body>,
    opts: &BodyOptions,
) -> bool {
    match c {
        Constraint::Side { side: want } => *want == side,
        Constraint::Near { within_nm, .. } => {
            target.is_some_and(|t| measure::within(copper, t, *within_nm) == Verdict::Yes)
        }
        Constraint::Edge {
            edge: EdgeSide::Any,
            within_nm,
        } => {
            measure::within(
                &Body::of_shape(body, opts),
                &Body::of_shape(&s.edges, opts),
                *within_nm,
            ) == Verdict::Yes
        }
        Constraint::Edge { edge, within_nm } => match (s.outline.bounds(), body.bounds()) {
            (Some(o), Some(b)) => from_side(o, b, *edge) <= *within_nm,
            _ => false,
        },
    }
}

fn centre(r: Rect) -> Point {
    Point::new(
        r.min.x + (r.max.x - r.min.x) / 2,
        r.min.y + (r.max.y - r.min.y) / 2,
    )
}

/// The point of `side` of the box `o` nearest `p`.
fn on_side(o: Rect, p: Point, side: EdgeSide) -> Point {
    let cx = p.x.clamp(o.min.x, o.max.x);
    let cy = p.y.clamp(o.min.y, o.max.y);
    match side {
        EdgeSide::Left => Point::new(o.min.x, cy),
        EdgeSide::Right => Point::new(o.max.x, cy),
        EdgeSide::Bottom => Point::new(cx, o.min.y),
        EdgeSide::Top => Point::new(cx, o.max.y),
        EdgeSide::Any => [
            EdgeSide::Left,
            EdgeSide::Right,
            EdgeSide::Bottom,
            EdgeSide::Top,
        ]
        .into_iter()
        .map(|e| on_side(o, p, e))
        .min_by_key(|q| {
            let (dx, dy) = (i128::from(q.x - p.x), i128::from(q.y - p.y));
            (dx * dx + dy * dy, q.x, q.y)
        })
        .expect("four sides"),
    }
}

/// `board place`'s legaliser: the first point of the placement grid,
/// nearest the constraints' target first, where every constraint holds
/// and the part is clear. Answers `{at, searched_nm, tried}`.
pub fn legalise(
    board: &str,
    s: &BoardShapes,
    rules: &Rules,
    preset: &Preset,
    ask: &Ask,
) -> Result<Value> {
    let (sites, searched) = legal_sites(board, s, rules, preset, ask, Take::First(1))?;
    let (p, tried, moved) = &sites[0];
    let mut v = json!({"at": [p.x, p.y], "searched_nm": searched, "tried": tried});
    if let Some(site) = moved {
        v["designator"] = designator_json(site);
    }
    Ok(v)
}

/// A designator the legaliser moved, as answers say it (#1813).
pub fn designator_json(site: &super::refsite::Site) -> Value {
    json!({"ref_at": site.ref_at, "rotation_mdeg": site.rotation_mdeg, "moved": true})
}

/// A place the legaliser takes: where, how many candidates it tried to
/// reach it, and the site its designator moved to, if it moved.
pub type LegalSite = (Point, usize, Option<super::refsite::Site>);

/// How many of the legaliser's places are asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Take {
    /// The first so many.
    First(usize),
    /// At most so many, none farther from the target than the first by
    /// more than this (ryueda 16.I): 0 takes those as near as it.
    Near(usize, i64),
}

impl Take {
    fn count(self) -> usize {
        match self {
            Take::First(n) | Take::Near(n, _) => n,
        }
    }

    /// Whether a place at `d2` (squared) from the target is still asked
    /// for, the first being at `first`.
    fn wants(self, first: i128, d2: i128) -> bool {
        let Take::Near(_, by) = self else {
            return true;
        };
        // d <= first + by, squared twice: exact.
        let by = i128::from(by);
        let over = d2 - first - by * by;
        over <= 0 || over * over <= 4 * first * by * by
    }
}

/// The places `take` asks for (ryueda 17.B's site finder),
/// in its order, each with how many candidates were tried to reach it
/// and the site its designator moved to, if it moved; and how far it
/// searched; `placement_no_room` when there is none. A place is taken
/// only when the part's own designator can stand there too (#1813): as
/// drawn, or at refsite's first clear site unless the caller placed it.
pub fn legal_sites(
    board: &str,
    s: &BoardShapes,
    rules: &Rules,
    preset: &Preset,
    ask: &Ask,
    take: Take,
) -> Result<(Vec<LegalSite>, i64)> {
    legal_sites_near(board, s, rules, preset, ask, take, None, None)
}

/// [`legal_sites`] near a point too (ryueda 27.D, #1998): `point` is
/// where, and how far the part's copper may lie from it, a constraint
/// like the ask's and the search's target. `stopped` counts each place
/// that kept the constraints and was turned down, by what stopped it
/// (#1914).
#[allow(clippy::too_many_arguments)]
pub fn legal_sites_near(
    board: &str,
    s: &BoardShapes,
    rules: &Rules,
    preset: &Preset,
    ask: &Ask,
    take: Take,
    point: Option<(Point, i64)>,
    mut stopped: Option<&mut super::tally::Tally>,
) -> Result<(Vec<LegalSite>, i64)> {
    let count = take.count();
    let o = ask.occ;
    let f = o.footprint.ok_or_else(|| {
        Error::new(
            Code::InvalidParam,
            format!("{} has no footprint to place", o.reference),
        )
    })?;
    if let Some(Constraint::Side { side }) = ask
        .constraints
        .iter()
        .find(|c| matches!(c, Constraint::Side { side } if *side != ask.side))
    {
        return Err(Error::new(
            Code::InvalidParam,
            format!(
                "the part must stay on the {}, but --side is {}",
                side.name(),
                ask.side.name()
            ),
        )
        .with("param", "side"));
    }
    let owner = format!("{board}:{}", o.label());
    let labels = rules.labels();
    if let Some((sides, src)) =
        rules.sides_of(&rules.subject_placed(&owner, &labels, ask.side == PlacementSide::Bottom))
        && !sides.contains(&ask.side)
    {
        let names: Vec<&str> = sides.iter().map(|x| x.name()).collect();
        return Err(Error::new(
            Code::InvalidParam,
            format!(
                "the part's rules ({src}) permit only the {}, but --side is {}",
                names.join(" and "),
                ask.side.name()
            ),
        )
        .with("param", "side")
        .with("rule", src));
    }
    let opts = BodyOptions::default();
    let n = s.n();
    let fields = ask.fields;
    // The designator was placed by the caller: it is judged, never moved.
    let given = fields.reference.as_ref().is_some_and(|r| r.at.is_some());
    let place_at = |p: Point| Place {
        at: p,
        rot: Mdeg::new(ask.rotation_mdeg),
        mirror: ask.side == PlacementSide::Bottom,
        scale: None,
    };
    // The part's copper radius about its origin.
    // The part drawn once at the origin; each candidate is it moved,
    // exactly (`a_part_drawn_moved_is_the_part_drawn_there`).
    let super::shapes::PartDrawn {
        pads: pads0,
        courtyard: court0,
        designator: designator0,
        silk: silk0,
    } = super::shapes::part_drawn(board, o, f, place_at(Point::new(0, 0)), preset, n, fields);
    let r_part = union(pads0.iter().map(|p| &*p.copper))
        .bounds()
        .map_or(0, |b| {
            [b.min.x, b.max.x, b.min.y, b.max.y]
                .into_iter()
                .map(i64::abs)
                .max()
                .unwrap_or(0)
        });
    // Each near constraint's target body, and the search's target and reach.
    let mut targets: Vec<Option<Body>> = Vec::new();
    let mut aim: Option<(Point, i64)> = point.map(|(at, within)| (at, within + r_part));
    let point = point.map(|(at, within)| (Body::stroke(at, at, 0), within));
    for c in ask.constraints {
        match c {
            Constraint::Near { near, within_nm } => {
                let (_, t) = target(s, board, near).ok_or_else(|| {
                    Error::new(
                        Code::NotFound,
                        format!("board {board} has no pad or part {near}"),
                    )
                    .with("ref", near)
                })?;
                let tb = t.bounds().expect("a target has copper");
                if aim.is_none() {
                    let half = ((tb.max.x - tb.min.x) + (tb.max.y - tb.min.y)) / 2;
                    aim = Some((centre(tb), within_nm + r_part + half));
                }
                targets.push(Some(Body::of_shape(&t, &opts)));
            }
            Constraint::Edge { edge, within_nm } => {
                targets.push(None);
                if aim.is_none() {
                    let ob = s.outline.bounds().ok_or_else(|| {
                        Error::new(Code::InvalidParam, "the board has no outline")
                    })?;
                    let from = ask.now.map_or(centre(ob), |a| Point::new(a[0], a[1]));
                    aim = Some((on_side(ob, from, *edge), within_nm + 2 * r_part));
                }
            }
            Constraint::Side { .. } => targets.push(None),
        }
    }
    let Some((t, reach)) = aim else {
        return Err(Error::new(
            Code::InvalidParam,
            "the legaliser needs --near or --edge",
        ));
    };
    let rooms = part_rooms(s, rules, &owner, ask.side, &opts);
    // A room's part is sought from the nearest point of its room's box,
    // not over the whole board (ryueda 16.E).
    let t = match rooms.iter().find(|r| r.belongs).and_then(|r| r.bounds) {
        Some(b) => Point::new(t.x.clamp(b.min.x, b.max.x), t.y.clamp(b.min.y, b.max.y)),
        None => t,
    };
    let g = rules.placement_grid().value.max(1);
    let snap = |v: i64| v.div_euclid(g) * g + if v.rem_euclid(g) * 2 >= g { g } else { 0 };
    let (tx, ty) = (snap(t.x), snap(t.y));
    let most = ((MAX_CANDIDATES as f64).sqrt() as i64 - 1) / 2;
    let k = (reach / g + 1).min(most);
    let mut cands: Vec<Point> = Vec::with_capacity(((2 * k + 1) * (2 * k + 1)) as usize);
    for i in -k..=k {
        for j in -k..=k {
            cands.push(Point::new(tx + i * g, ty + j * g));
        }
    }
    let from = |p: &Point| {
        let (dx, dy) = (i128::from(p.x - t.x), i128::from(p.y - t.y));
        dx * dx + dy * dy
    };
    cands.sort_by_key(|p| (from(p), p.x, p.y));
    let others = others(board, s, &o.reference, &opts);
    let mut first_block: Option<String> = None;
    let mut found: Vec<LegalSite> = Vec::new();
    // What a designator must clear, built once, when one is first judged.
    let mut world: Option<super::refsite::World> = None;
    // The part's mask openings at the origin, by side, in pads_in_silk's
    // order: a candidate's are these moved, exactly (a Place adds its
    // offset after turning; `masks_move_with_the_part_exactly`).
    let masks0: Vec<(usize, Shape)> = (0..2)
        .flat_map(|side| {
            pads0
                .iter()
                .filter_map(move |p| p.mask[side].as_deref().map(|m| (side, m.clone())))
        })
        .collect();
    let mut silk_block: Option<String> = None;
    // The part's copper and its body (its courtyard, else its copper) at
    // a place, and whether they keep every constraint there.
    let drawn = |pads: &[PadInfo], court: Option<&super::shapes::CourtyardInfo>| {
        let copper = union(pads.iter().map(|x| &*x.copper));
        let body = court.map_or_else(|| copper.clone(), |c| c.shape.clone());
        (copper, body)
    };
    let held = |copper: &Shape, body: &Shape| {
        let cb = Body::of_shape(copper, &opts);
        point
            .as_ref()
            .is_none_or(|(at, within)| measure::within(&cb, at, *within) == Verdict::Yes)
            && (ask.constraints.iter().zip(&targets))
                .all(|(c, tb)| holds(c, &cb, body, ask.side, s, tb.as_ref(), &opts))
    };
    let keeps = |p: Point| {
        let pads: Vec<PadInfo> = pads0.iter().map(|x| x.moved(p)).collect();
        let (copper, body) = drawn(&pads, court0.as_ref().map(|c| c.moved(p)).as_ref());
        held(&copper, &body)
    };
    for (tried, p) in cands.iter().enumerate() {
        if (found.first()).is_some_and(|(f, ..)| !take.wants(from(f), from(p))) {
            break;
        }
        // Strict, its openings clear of other parts' silk first (#1813):
        // the part drawn once at the origin, its openings moved here, so
        // the spots under another's designator aren't drawn at all.
        if ask.strict {
            let w = world.get_or_insert_with(|| super::refsite::World::new(s, board, rules));
            let here = Place::at(*p);
            let moved: Vec<(usize, Shape)> = masks0
                .iter()
                .map(|(side, m)| (*side, m.placed(&here, Polarity::Positive)))
                .collect();
            if let Some(them) =
                super::refsite::masks_in_silk(w, &owner, moved.iter().map(|(sd, m)| (*sd, m)))
            {
                silk_block.get_or_insert_with(|| format!("{them}'s silk"));
                if let Some(t) = stopped.as_deref_mut()
                    && keeps(*p)
                {
                    t.add(Code::SilkOverPad, [them]);
                }
                continue;
            }
        }
        let pads: Vec<PadInfo> = pads0.iter().map(|x| x.moved(*p)).collect();
        let court = court0.as_ref().map(|c| c.moved(*p));
        let designator = designator0.as_ref().map(|d| d.moved(*p));
        let (copper, body) = drawn(&pads, court.as_ref());
        if !held(&copper, &body) {
            continue;
        }
        match blocked(
            s, rules, &owner, ask.side, &pads, &body, &others, &rooms, &opts,
        ) {
            None if !ask.strict => {
                found.push((*p, tried + 1, None));
                if found.len() >= count {
                    break;
                }
            }
            None => {
                let w = world.get_or_insert_with(|| super::refsite::World::new(s, board, rules));
                let silk: Vec<Shape> = (silk0.iter())
                    .map(|x| super::shapes::moved_shape(x, *p))
                    .collect();
                let moved = match &designator {
                    None => Ok(None),
                    Some(d) => match super::refsite::Own::drawn(d, &pads, court.as_ref(), &silk) {
                        None => Ok(None),
                        Some(own) if super::refsite::clear_at(w, rules, d, &own) => Ok(None),
                        Some(_) if given => Err(()),
                        Some(own) => super::refsite::sites_with(w, rules, d, &own, 1)
                            .into_iter()
                            .next()
                            .map(Some)
                            .ok_or(()),
                    },
                };
                match moved {
                    Ok(site) => {
                        found.push((*p, tried + 1, site));
                        if found.len() >= count {
                            break;
                        }
                    }
                    Err(()) => {
                        first_block.get_or_insert_with(|| "its own designator".into());
                        if let Some(t) = stopped.as_deref_mut() {
                            t.add(Code::PlacementNoRoom, [format!("{owner}'s designator")]);
                        }
                    }
                }
            }
            Some((code, b)) => {
                if let Some(t) = stopped.as_deref_mut() {
                    t.add(code, [b.as_str()]);
                }
                first_block.get_or_insert_with(|| said(code, &b));
            }
        }
    }
    if !found.is_empty() {
        return Ok((found, k * g));
    }
    let by = first_block
        .or(silk_block)
        .unwrap_or_else(|| "constraint".into());
    Err(Error::new(
        Code::PlacementNoRoom,
        format!("no point of the {g} nm grid within {} nm of the target holds {}'s constraints and is clear; the nearest that held was blocked by {by}", k * g, o.label()),
    )
    .with("blocked_by", by)
    .with("searched_nm", k * g))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::file::PartFields;
    use crate::board::preset::JLC_2L;
    use crate::board::rules::Rules;
    use crate::board::testing::{MM, UM, board};

    fn r(fp: &crate::footprint::Footprint) -> Occ<'_> {
        Occ::new(
            crate::board::occ::OccData {
                reference: "r9".into(),
                refdes: Some("R9".into()),
                value: None,
                footprint_ref: Some("lib/x/footprint/r".into()),
                libraries: Vec::new(),
                footprint_error: None,
                nets: [
                    ("1".to_owned(), "a".to_owned()),
                    ("2".to_owned(), "b".to_owned()),
                ]
                .into_iter()
                .collect(),
                dnp: false,
                jumper: None,
                jumper_kind: None,
                assembly: Default::default(),
                unconnected: Default::default(),
            },
            Some(fp),
        )
    }

    static NO_FIELDS: PartFields = PartFields {
        reference: None,
        value: None,
    };

    fn rules() -> Rules {
        Rules::from_parts(std::sync::Arc::new(JLC_2L), None, Default::default())
    }

    #[test]
    fn the_legaliser_takes_the_nearest_grid_point_that_holds_and_is_clear() {
        let fp = crate::footprint::tests::r0402();
        let o = r(&fp);
        let mut s = board(20 * MM, 10 * MM);
        s.smd("u1", "7", (10 * MM, 5 * MM), (MM, MM), Some("a"))
            .courtyard("u1", (10 * MM, 5 * MM), (2 * MM, 2 * MM), false);
        let c = [Constraint::Near {
            near: "u1/7".into(),
            within_nm: MM,
        }];
        let ask = Ask {
            occ: &o,
            rotation_mdeg: 0,
            side: PlacementSide::Top,
            constraints: &c,
            now: None,
            fields: &NO_FIELDS,
            strict: true,
        };
        let v = legalise("b", &s, &rules(), &JLC_2L, &ask).unwrap();
        let at = v["at"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_i64().unwrap())
            .collect::<Vec<_>>();
        // On the 0.1 mm grid, clear of u1's courtyard (to x ≥ 11 mm, its
        // own reaching 0.93 mm), within 1 mm of the pad: nothing nearer.
        assert_eq!(at[0] % (100 * UM), 0);
        assert_eq!(at[1] % (100 * UM), 0);
        let placed = |x: i64, y: i64| {
            let place = ryu_board::geom::Place {
                at: ryu_board::geom::Point::new(x, y),
                ..Default::default()
            };
            super::super::shapes::part("b", &o, &fp, place, &JLC_2L, 2, &Default::default())
        };
        let (pads, court) = placed(at[0], at[1]);
        let opts = BodyOptions::default();
        let copper = Body::of_shape(&union(pads.iter().map(|p| &*p.copper)), &opts);
        let pad = Body::of_shape(&s.pads[0].copper, &opts);
        assert_eq!(measure::within(&copper, &pad, MM), Verdict::Yes);
        let theirs = Body::of_shape(&s.courtyards[0].shape, &opts);
        assert_eq!(
            measure::touches(&Body::of_shape(&court.unwrap().shape, &opts), &theirs),
            Verdict::No
        );
        // Asked again, the same answer: the order is total.
        assert_eq!(legalise("b", &s, &rules(), &JLC_2L, &ask).unwrap(), v);
    }

    /// ryueda 16.I: `Near(n, by)` stops at the first place past the first
    /// one's distance and `by`, to the nanometre.
    #[test]
    fn places_as_near_are_those_within_the_reach() {
        let take = Take::Near(8, 0);
        let (three, four) = (3 * MM as i128, 4 * MM as i128);
        let five = 25 * MM as i128 * MM as i128;
        assert!(take.wants(three * three + four * four, five));
        assert!(!take.wants(five, five + 1));
        let take = Take::Near(8, MM);
        let six = 6 * MM as i128;
        assert!(take.wants(five, six * six) && !take.wants(five, six * six + 1));
        assert!(Take::First(8).wants(0, i128::MAX));
        // Places round a pad that is on the grid: two or more are as near.
        let fp = crate::footprint::tests::r0402();
        let o = r(&fp);
        let mut s = board(20 * MM, 10 * MM);
        s.smd("u1", "7", (10 * MM, 5 * MM), (MM, MM), Some("a"))
            .courtyard("u1", (10 * MM, 5 * MM), (2 * MM, 2 * MM), false);
        let (c, fields) = (near_u1(), PartFields::default());
        let ask = top_ask(&o, &c, &fields);
        let get = |take| {
            legal_sites("b", &s, &rules(), &JLC_2L, &ask, take)
                .unwrap()
                .0
        };
        let d2 = |p: &Point| (p.x - 10 * MM).pow(2) + (p.y - 5 * MM).pow(2);
        let (tied, all) = (get(Take::Near(8, 0)), get(Take::First(40)));
        assert!(tied.len() >= 2, "{tied:?}");
        assert!(tied.iter().all(|x| d2(&x.0) == d2(&tied[0].0)));
        assert_eq!(tied, all[..tied.len()]);
        assert!(d2(&all[tied.len()].0) > d2(&tied[0].0) || tied.len() == 8);
        let near = get(Take::Near(8, MM));
        assert!(near.len() > tied.len(), "{near:?}");
    }

    #[test]
    fn legal_sites_are_the_legalisers_places_in_its_order() {
        let fp = crate::footprint::tests::r0402();
        let o = r(&fp);
        let mut s = board(20 * MM, 10 * MM);
        s.smd("u1", "7", (10 * MM, 5 * MM), (MM, MM), Some("a"))
            .courtyard("u1", (10 * MM, 5 * MM), (2 * MM, 2 * MM), false);
        let c = [Constraint::Near {
            near: "u1/7".into(),
            within_nm: MM,
        }];
        let ask = Ask {
            occ: &o,
            rotation_mdeg: 0,
            side: PlacementSide::Top,
            constraints: &c,
            now: None,
            fields: &NO_FIELDS,
            strict: true,
        };
        let (sites, _) = legal_sites("b", &s, &rules(), &JLC_2L, &ask, Take::First(3)).unwrap();
        assert_eq!(sites.len(), 3);
        let first = legalise("b", &s, &rules(), &JLC_2L, &ask).unwrap();
        assert_eq!(first["at"], json!([sites[0].0.x, sites[0].0.y]));
        assert!(
            sites.windows(2).all(|w| w[0].1 < w[1].1),
            "in the legaliser's order: {sites:?}"
        );
    }

    /// #1813: at the nearest clear spot, the part's own designator (R9,
    /// 1.17 mm above its origin, r0402's default) would cover u2's pad.
    /// The legaliser takes the spot and moves the designator to refsite's
    /// first clear site; given a designator by the caller, it moves on.
    fn with_u2_over_the_designator() -> (crate::footprint::Footprint, BoardShapes, Point) {
        let fp = crate::footprint::tests::r0402();
        let mut s = board(20 * MM, 10 * MM);
        s.smd("u1", "7", (10 * MM, 5 * MM), (MM, MM), Some("a"))
            .courtyard("u1", (10 * MM, 5 * MM), (2 * MM, 2 * MM), false);
        let p = {
            let o = r(&fp);
            let c = near_u1();
            let fields = PartFields::default();
            let ask = top_ask(&o, &c, &fields);
            let v = legalise("b", &s, &rules(), &JLC_2L, &ask).unwrap();
            Point::new(v["at"][0].as_i64().unwrap(), v["at"][1].as_i64().unwrap())
        };
        s.smd(
            "u2",
            "1",
            (p.x, p.y + 1_170 * UM),
            (600 * UM, 600 * UM),
            Some("c"),
        );
        (fp, s, p)
    }

    fn near_u1() -> [Constraint; 1] {
        [Constraint::Near {
            near: "u1/7".into(),
            within_nm: MM,
        }]
    }

    fn top_ask<'a>(o: &'a Occ<'a>, c: &'a [Constraint], fields: &'a PartFields) -> Ask<'a> {
        Ask {
            occ: o,
            rotation_mdeg: 0,
            side: PlacementSide::Top,
            constraints: c,
            now: None,
            fields,
            strict: true,
        }
    }

    #[test]
    fn a_candidates_own_designator_moves_to_a_clear_site() {
        let (fp, s, p) = with_u2_over_the_designator();
        let o = r(&fp);
        let c = near_u1();
        let fields = PartFields::default();
        let v = legalise("b", &s, &rules(), &JLC_2L, &top_ask(&o, &c, &fields)).unwrap();
        assert_eq!(v["at"], json!([p.x, p.y]), "the same spot: {v}");
        let d = &v["designator"];
        assert_eq!(d["moved"], true, "{v}");
        assert_ne!(d["ref_at"], json!([0, 1_170 * UM]), "{v}");
        // Drawn where the answer puts it, the designator is clear.
        let moved = PartFields {
            reference: Some(super::super::file::FieldPlace {
                at: Some([
                    d["ref_at"][0].as_i64().unwrap(),
                    d["ref_at"][1].as_i64().unwrap(),
                ]),
                rotation_mdeg: Some(d["rotation_mdeg"].as_i64().unwrap()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let again = legalise("b", &s, &rules(), &JLC_2L, &top_ask(&o, &c, &moved)).unwrap();
        assert_eq!(again["at"], v["at"], "{again}");
        assert!(again["designator"].is_null(), "{again}");
    }

    #[test]
    fn a_given_designator_is_never_moved() {
        let (fp, s, p) = with_u2_over_the_designator();
        let o = r(&fp);
        let c = near_u1();
        let given = PartFields {
            reference: Some(super::super::file::FieldPlace {
                at: Some([0, 1_170 * UM]),
                ..Default::default()
            }),
            ..Default::default()
        };
        let v = legalise("b", &s, &rules(), &JLC_2L, &top_ask(&o, &c, &given)).unwrap();
        assert_ne!(v["at"], json!([p.x, p.y]), "the next spot: {v}");
        assert!(v["designator"].is_null(), "{v}");
    }

    /// #1813: a spot whose pads would sit under another part's
    /// designator is skipped (the guard's `silk_over_pad`); without the
    /// guard (`--allow-errors`, not strict) it is taken as before.
    #[test]
    fn a_spot_under_anothers_designator_is_skipped_unless_errors_are_allowed() {
        let fp = crate::footprint::tests::r0402();
        let mut s = board(20 * MM, 10 * MM);
        s.smd("u1", "7", (10 * MM, 5 * MM), (MM, MM), Some("a"))
            .courtyard("u1", (10 * MM, 5 * MM), (2 * MM, 2 * MM), false);
        let o = r(&fp);
        let c = near_u1();
        let at = |v: &Value| Point::new(v["at"][0].as_i64().unwrap(), v["at"][1].as_i64().unwrap());
        let p = at(&legalise("b", &s, &rules(), &JLC_2L, &top_ask(&o, &c, &NO_FIELDS)).unwrap());
        s.designator("U9", (p.x, p.y), "silk.top");
        let strict = legalise("b", &s, &rules(), &JLC_2L, &top_ask(&o, &c, &NO_FIELDS)).unwrap();
        assert_ne!(at(&strict), p, "{strict}");
        let loose = Ask {
            strict: false,
            ..top_ask(&o, &c, &NO_FIELDS)
        };
        let v = legalise("b", &s, &rules(), &JLC_2L, &loose).unwrap();
        assert_eq!(at(&v), p, "{v}");
        // Nor is its own designator moved without the guard.
        let (fp, s, p) = with_u2_over_the_designator();
        let o = r(&fp);
        let loose = Ask {
            strict: false,
            ..top_ask(&o, &c, &NO_FIELDS)
        };
        let v = legalise("b", &s, &rules(), &JLC_2L, &loose).unwrap();
        assert_eq!(at(&v), p, "{v}");
        assert!(v["designator"].is_null(), "{v}");
    }

    /// ryueda 26.B: the legaliser judges a candidate's openings against
    /// other parts' silk before drawing it, by moving the openings of the
    /// part drawn at the origin. That is exact: a placement turns, then
    /// adds its offset, so the moved openings are the drawn ones, bit for
    /// bit, at quarter and odd turns, on either side.
    #[test]
    fn masks_move_with_the_part_exactly() {
        let fp = crate::footprint::tests::r0402();
        let o = r(&fp);
        let f = o.footprint.unwrap();
        let p = Point::new(3_141_593, -2_718_281);
        for (rot, mirror) in [(0, false), (90_000, false), (45_000, false), (30_000, true)] {
            let place = |at: Point| Place {
                at,
                rot: Mdeg::new(rot),
                mirror,
                scale: None,
            };
            let masks = |at: Point| -> Vec<Shape> {
                let (pads, _) =
                    super::super::shapes::part("b", &o, f, place(at), &JLC_2L, 2, &NO_FIELDS);
                (0..2)
                    .flat_map(|side| {
                        pads.iter()
                            .filter_map(move |x| x.mask[side].as_deref().cloned())
                            .collect::<Vec<_>>()
                    })
                    .collect()
            };
            let moved: Vec<Shape> = masks(Point::ORIGIN)
                .iter()
                .map(|m| m.placed(&Place::at(p), Polarity::Positive))
                .collect();
            assert!(!moved.is_empty());
            assert_eq!(moved, masks(p), "rot {rot} mirror {mirror}");
        }
    }

    /// ryueda 16.E: R9 belongs in room power, asked near a pad just
    /// outside it, and lands wholly inside; a stranger to a strict room,
    /// asked near a pad inside it, lands outside.
    #[test]
    fn the_legaliser_keeps_a_rooms_part_inside_and_strangers_out() {
        let fp = crate::footprint::tests::r0402();
        let o = r(&fp);
        let mut s = board(30 * MM, 20 * MM);
        s.room("power", (0, 0, 6 * MM, 6 * MM), json!({"part": "R*"}), true)
            .smd("u1", "7", (8 * MM, 3 * MM), (MM, MM), Some("a"))
            .courtyard("u1", (8 * MM, 3 * MM), (2 * MM, 2 * MM), false);
        let c = [Constraint::Near {
            near: "u1/7".into(),
            within_nm: 3 * MM,
        }];
        let ask = Ask {
            occ: &o,
            rotation_mdeg: 0,
            side: PlacementSide::Top,
            constraints: &c,
            now: None,
            fields: &NO_FIELDS,
            strict: true,
        };
        let free = {
            let mut t = s.clone();
            t.rooms.clear();
            legalise("b", &t, &rules(), &JLC_2L, &ask).unwrap()
        };
        assert!(
            free["at"][0].as_i64().unwrap() > 6 * MM,
            "without the room: {free}"
        );
        let v = legalise("b", &s, &rules(), &JLC_2L, &ask).unwrap();
        let x = v["at"][0].as_i64().unwrap();
        assert!(x < 6 * MM - 500 * UM, "inside the room: {v}");
        // A stranger: the strict room holds U parts only.
        s.rooms[0].parts = serde_json::from_value(json!({"part": "U*"})).unwrap();
        let mut s2 = board(30 * MM, 20 * MM);
        s2.rooms = s.rooms.clone();
        s2.smd("u1", "7", (5 * MM, 3 * MM), (MM, MM), Some("a"))
            .courtyard("u1", (5 * MM, 3 * MM), (2 * MM, 2 * MM), false);
        let c = [Constraint::Near {
            near: "u1/7".into(),
            within_nm: 2 * MM,
        }];
        let ask = Ask {
            constraints: &c,
            ..ask
        };
        let v = legalise("b", &s2, &rules(), &JLC_2L, &ask).unwrap();
        let (x, y) = (v["at"][0].as_i64().unwrap(), v["at"][1].as_i64().unwrap());
        assert!(x > 6 * MM || y > 6 * MM, "outside the strict room: {v}");
    }

    #[test]
    fn the_legaliser_keeps_off_a_parts_edge_cut() {
        // On the whole board the nearest clear point to u1/7 is below it;
        // with a part's edge cut taking the bottom 4.2 mm away (ryueda
        // 9.A) the part goes elsewhere, inside what is left.
        let fp = crate::footprint::tests::r0402();
        let o = r(&fp);
        let c = [Constraint::Near {
            near: "u1/7".into(),
            within_nm: MM,
        }];
        let ask = Ask {
            occ: &o,
            rotation_mdeg: 0,
            side: PlacementSide::Top,
            constraints: &c,
            now: None,
            fields: &NO_FIELDS,
            strict: true,
        };
        let at = |mut s: BoardShapes| {
            s.smd("u1", "7", (9 * MM, 5 * MM), (MM, MM), Some("a"))
                .courtyard("u1", (9 * MM, 5 * MM), (2 * MM, 2 * MM), false);
            let v = legalise("b", &s, &rules(), &JLC_2L, &ask).unwrap();
            (v["at"][0].as_i64().unwrap(), v["at"][1].as_i64().unwrap())
        };
        let whole = at(board(20 * MM, 10 * MM));
        assert!(whole.1 < 4_200 * UM, "{whole:?}: below the pad");
        let cut = at(crate::board::testing::cut_board(
            20 * MM,
            10 * MM,
            &[(-MM, -MM, 21 * MM, 4_200 * UM)],
        ));
        assert_ne!(cut, whole);
        // The 0402's body reaches 0.5 mm below its centre.
        assert!(cut.1 > 4_700 * UM, "{cut:?}: clear of the cut");
    }

    #[test]
    fn the_legaliser_keeps_out_of_placement_keepouts() {
        let fp = crate::footprint::tests::r0402();
        let o = r(&fp);
        let mut s = board(20 * MM, 10 * MM);
        s.smd("u1", "7", (10 * MM, 5 * MM), (MM, MM), Some("a"))
            .courtyard("u1", (10 * MM, 5 * MM), (2 * MM, 2 * MM), false);
        let c = [Constraint::Near {
            near: "u1/7".into(),
            within_nm: MM,
        }];
        let ask = Ask {
            occ: &o,
            rotation_mdeg: 0,
            side: PlacementSide::Top,
            constraints: &c,
            now: None,
            fields: &NO_FIELDS,
            strict: true,
        };
        let first = legalise("b", &s, &rules(), &JLC_2L, &ask).unwrap();
        let x = first["at"][0].as_i64().unwrap();
        let y = first["at"][1].as_i64().unwrap();
        let keep = crate::board::testing::rect(ryu_board::geom::Point::new(x, y), MM / 2, MM / 2);
        s.keepouts.push(crate::board::shapes::KeepoutInfo {
            max_height_nm: None,
            side: None,
            reference: "b:keepout/k1".into(),
            part: None,
            layers: vec![0],
            keeps: vec![crate::footprint::Keep::Placements],
            shape: keep.clone(),
        });
        let second = legalise("b", &s, &rules(), &JLC_2L, &ask).unwrap();
        assert_ne!(second["at"], first["at"]);
        let place = ryu_board::geom::Place {
            at: ryu_board::geom::Point::new(
                second["at"][0].as_i64().unwrap(),
                second["at"][1].as_i64().unwrap(),
            ),
            ..Default::default()
        };
        let (_, court) =
            super::super::shapes::part("b", &o, &fp, place, &JLC_2L, 2, &Default::default());
        let opts = BodyOptions::default();
        assert_eq!(
            measure::touches(
                &Body::of_shape(&court.unwrap().shape, &opts),
                &Body::of_shape(&keep, &opts)
            ),
            Verdict::No
        );
        // A keepout on the bottom doesn't hold a top part off.
        s.keepouts[0].layers = vec![1];
        assert_eq!(legalise("b", &s, &rules(), &JLC_2L, &ask).unwrap(), first);
    }

    #[test]
    fn no_room_names_what_blocked_the_nearest() {
        let fp = crate::footprint::tests::r0402();
        let o = r(&fp);
        let mut s = board(20 * MM, 10 * MM);
        // The target's courtyard is wide: nothing fits within 0.1 mm of its pad.
        s.smd("u1", "7", (10 * MM, 5 * MM), (MM, MM), Some("a"))
            .courtyard("u1", (10 * MM, 5 * MM), (6 * MM, 6 * MM), false);
        let c = [Constraint::Near {
            near: "u1/7".into(),
            within_nm: 100 * UM,
        }];
        let ask = Ask {
            occ: &o,
            rotation_mdeg: 0,
            side: PlacementSide::Top,
            constraints: &c,
            now: None,
            fields: &NO_FIELDS,
            strict: true,
        };
        let e = legalise("b", &s, &rules(), &JLC_2L, &ask).unwrap_err();
        assert_eq!(e.code, Code::PlacementNoRoom);
        assert_eq!(e.details["blocked_by"], "b:u1");
        // A side constraint against --side is refused at once.
        let c = [Constraint::Side {
            side: PlacementSide::Bottom,
        }];
        let ask = Ask {
            occ: &o,
            rotation_mdeg: 0,
            side: PlacementSide::Top,
            constraints: &c,
            now: None,
            fields: &NO_FIELDS,
            strict: true,
        };
        assert_eq!(
            legalise("b", &s, &rules(), &JLC_2L, &ask).unwrap_err().code,
            Code::InvalidParam
        );
    }

    #[test]
    fn an_edge_constraint_lands_against_its_side_inside_the_edge_clearance() {
        let fp = crate::footprint::tests::r0402();
        let o = r(&fp);
        let s = board(20 * MM, 10 * MM);
        let c = [Constraint::Edge {
            edge: EdgeSide::Left,
            within_nm: MM,
        }];
        let ask = Ask {
            occ: &o,
            rotation_mdeg: 0,
            side: PlacementSide::Top,
            constraints: &c,
            now: Some([10 * MM, 5 * MM]),
            fields: &NO_FIELDS,
            strict: true,
        };
        let v = legalise("b", &s, &rules(), &JLC_2L, &ask).unwrap();
        let x = v["at"][0].as_i64().unwrap();
        // The courtyard's left side (x - 0.93 mm) at least the 0.2 mm edge
        // clearance in and at most 1 mm: the nearest grid point is 1.2 mm.
        assert_eq!(x, 1_200_000, "{v}");
        assert_eq!(v["at"][1], 5 * MM, "level with where it was");
    }

    fn near(t: &str, w: i64) -> Constraint {
        Constraint::Near {
            near: t.into(),
            within_nm: w,
        }
    }

    /// Two parts' pads 3 mm apart, edge to edge (each pad 1 mm square).
    fn two() -> BoardShapes {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("c1", "1", (4 * MM, 5 * MM), (MM, MM), Some("a"))
            .smd("u1", "7", (8 * MM, 5 * MM), (MM, MM), Some("a"))
            .courtyard("c1", (4 * MM, 5 * MM), (2 * MM, 2 * MM), false);
        s
    }

    #[test]
    fn near_holds_at_its_distance_and_not_a_nanometre_under() {
        let s = two();
        let at = |w| judge_one("b", "c1", "c1", &s, &Placement::default(), &near("u1/7", w));
        assert!(at(3 * MM).is_none(), "exactly 3 mm holds");
        let f = at(3 * MM - 1).unwrap();
        assert_eq!(f.code, Code::PlacementConstraintUnmet);
        assert_eq!(f.details["distance_nm"], 3 * MM);
        assert_eq!(f.refs, ["b:c1", "b:u1/7"]);
        let gone = judge_one(
            "b",
            "c1",
            "c1",
            &s,
            &Placement::default(),
            &near("u9/1", MM),
        )
        .unwrap();
        assert_eq!(gone.details["missing"], true);
    }

    #[test]
    fn edges_are_measured_from_the_outlines_box() {
        let s = two(); // c1's courtyard spans x 3..5 mm, y 4..6 mm on a 20 x 10 mm board
        let e = |side, w| Constraint::Edge {
            edge: side,
            within_nm: w,
        };
        let j = |c: &Constraint| judge_one("b", "c1", "c1", &s, &Placement::default(), c);
        assert!(j(&e(EdgeSide::Left, 3 * MM)).is_none());
        assert_eq!(
            j(&e(EdgeSide::Left, 3 * MM - 1)).unwrap().details["distance_nm"],
            3 * MM
        );
        assert!(j(&e(EdgeSide::Bottom, 4 * MM)).is_none());
        assert!(j(&e(EdgeSide::Top, 4 * MM - 1)).is_some());
        assert!(j(&e(EdgeSide::Right, 15 * MM)).is_none());
        assert!(
            j(&e(EdgeSide::Any, 3 * MM)).is_none(),
            "the left edge is 3 mm off"
        );
        assert!(j(&e(EdgeSide::Any, 3 * MM - 1)).is_some());
    }

    /// Rules over parts `R1`, `R2`, `D1`.. (each label's category from
    /// its letter), from `file`.
    fn part_rules(file: serde_json::Value, labels: &[&str]) -> Rules {
        let mut r = Rules::from_parts(
            std::sync::Arc::new(JLC_2L),
            Some(serde_json::from_value(file).unwrap()),
            Default::default(),
        );
        for l in labels {
            r.parts.insert(
                l.to_lowercase(),
                crate::board::rules::PartFacts {
                    refdes: Some((*l).into()),
                    category: Some(
                        if l.starts_with('D') {
                            "diode"
                        } else {
                            "resistor"
                        }
                        .into(),
                    ),
                    ..Default::default()
                },
            );
        }
        r.classify_parts();
        r
    }

    fn turned(mdeg: i64) -> Placement {
        Placement {
            rotation_mdeg: mdeg,
            ..Placement::default()
        }
    }

    #[test]
    fn a_part_turned_to_an_unlisted_angle_is_a_warning() {
        let rules = part_rules(
            json!({"defaults": {"orientations": [0, 90000]},
                "scoped": {"r3": {"priority": 1, "scope": {"part": "R3"}, "set": {"orientations": "any"}}}}),
            &["R1", "R2", "R3"],
        );
        let (a, b, c) = (turned(180_000), turned(-270_000), turned(45_000));
        let placed = [
            ("b:R1".to_owned(), &a),
            ("b:R2".to_owned(), &b),
            ("b:R3".to_owned(), &c),
        ];
        let f = by_rules("b", &rules, &placed);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].code, Code::PlacementOrientation);
        assert_eq!(f[0].severity, Severity::Warning);
        assert_eq!(f[0].refs, ["b:R1"]);
        assert_eq!(f[0].details["allowed"], json!([0, 90000]));
        assert_eq!(f[0].details["rule"], "board");
        assert!(by_rules("b", &part_rules(json!({}), &["R1"]), &placed[..1]).is_empty());
    }

    #[test]
    fn polarised_parts_of_a_class_share_one_rotation() {
        let rules = part_rules(
            json!({"part_classes": {"diodes": {"category": "diode"}},
                "scoped": {"d": {"priority": 1, "scope": {"part_class": "diodes"}, "set": {"polarised_same": true}}}}),
            &["D1", "D2", "D3", "R1"],
        );
        let (z, h) = (turned(0), turned(180_000));
        let placed = [
            ("b:D1".to_owned(), &z),
            ("b:D2".to_owned(), &z),
            ("b:D3".to_owned(), &h),
            ("b:R1".to_owned(), &h),
        ];
        let f = by_rules("b", &rules, &placed);
        // The minority rotation is the one found: D3.
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].refs, ["b:D3"]);
        assert_eq!(f[0].details["polarised_same"], true);
        assert_eq!(f[0].details["allowed"], json!([0]));
        // A tie goes to the lower angle.
        let f = by_rules("b", &rules, &placed[1..3]);
        assert_eq!(f[0].refs, ["b:D3"]);
    }

    #[test]
    fn a_part_on_a_side_its_rules_forbid_is_an_error() {
        let rules = part_rules(
            json!({"scoped": {"top-only": {"priority": 1, "scope": {"part": "U*"},
                "set": {"sides": ["top"]}}}}),
            &["U1", "U2", "R1"],
        );
        let bottom = Placement {
            side: PlacementSide::Bottom,
            ..Placement::default()
        };
        let top = Placement::default();
        let placed = [
            ("b:U1".to_owned(), &bottom),
            ("b:U2".to_owned(), &top),
            ("b:R1".to_owned(), &bottom),
        ];
        let f = by_rules("b", &rules, &placed);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].code, Code::PlacementSide);
        assert_eq!(f[0].severity, Severity::Error);
        assert_eq!(f[0].refs, ["b:U1"]);
        assert_eq!(f[0].details["side"], "bottom");
        assert_eq!(f[0].details["allowed"], json!(["top"]));
        assert_eq!(f[0].details["rule"], "rule:top-only");
        for bad in [json!([]), json!(["top", "top"])] {
            let r: crate::board::rules::RulesFile =
                serde_json::from_value(json!({"defaults": {"sides": bad}})).unwrap();
            let f = crate::board::rules::judge(&r, &JLC_2L, &Default::default(), 2);
            assert_eq!(f[0].error.details["pointer"], "/defaults/sides", "{bad}");
        }
    }

    #[test]
    fn the_legaliser_refuses_a_side_its_rules_forbid() {
        let fp = crate::footprint::tests::r0402();
        let o = r(&fp);
        let mut s = board(20 * MM, 10 * MM);
        s.smd("u1", "7", (10 * MM, 5 * MM), (MM, MM), Some("a"));
        let c = [Constraint::Near {
            near: "u1/7".into(),
            within_nm: 3 * MM,
        }];
        let rules = part_rules(
            json!({"scoped": {"top-only": {"priority": 1, "scope": {"part": "R9"},
                "set": {"sides": ["top"]}}}}),
            &["R9"],
        );
        let ask = |side| Ask {
            occ: &o,
            rotation_mdeg: 0,
            side,
            constraints: &c,
            now: None,
            fields: &NO_FIELDS,
            strict: true,
        };
        let e = legal_sites(
            "b",
            &s,
            &rules,
            &JLC_2L,
            &ask(PlacementSide::Bottom),
            Take::First(1),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        assert_eq!(e.details["param"], "side");
        assert_eq!(e.details["rule"], "rule:top-only");
        assert!(
            legal_sites(
                "b",
                &s,
                &rules,
                &JLC_2L,
                &ask(PlacementSide::Top),
                Take::First(1)
            )
            .is_ok()
        );
    }

    #[test]
    fn an_orientation_outside_a_turn_is_refused() {
        let r: crate::board::rules::RulesFile =
            serde_json::from_value(json!({"defaults": {"orientations": [0, 360000]}})).unwrap();
        let f = crate::board::rules::judge(&r, &JLC_2L, &Default::default(), 2);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].error.details["pointer"], "/defaults/orientations/1");
        assert!(
            serde_json::from_value::<crate::board::rules::RulesFile>(
                json!({"defaults": {"orientations": "all"}})
            )
            .is_err()
        );
    }

    #[test]
    fn a_side_constraint_is_the_placements_side() {
        let s = two();
        let bottom = Placement {
            side: PlacementSide::Bottom,
            ..Placement::default()
        };
        let c = Constraint::Side {
            side: PlacementSide::Top,
        };
        assert!(judge_one("b", "c1", "c1", &s, &Placement::default(), &c).is_none());
        assert!(judge_one("b", "c1", "c1", &s, &bottom, &c).is_some());
        let _ = UM;
    }
}
