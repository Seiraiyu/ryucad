//! `board route` (ryueda 8.A, design 1036): a connection routed by intent.
//! The agent names the ends, the layers, the vias and the waypoints; the
//! router (`ryu-route`) builds the geometry, walks round fixed obstacles,
//! and the would-be write is then judged by DRC itself before anything is
//! written. Legal or refused, never guessed.

use std::collections::BTreeSet;

use ryu_board::geom::{Edge, Point};
use ryu_route::leg::{Corners, Posture};
use ryu_route::route::{Ask, Mode, Step};
use ryu_route::shove::Caps;
use ryu_route::walk::Refusal;
use ryu_route::world::{Movable, Obstacles};
use serde_json::{Value, json};

use super::cmd::board_of;
use super::file::{
    Contour, CopperLayer, Op, TRACK_KIND, TRACKS, Track, VIA_KIND, VIAS, Via, route_path,
};
use super::layout::Key;
use super::route::{Before, answer, field, named_layer, net_of, nets, start};
use super::routeworld::{RouteKey, RouteWorld};
use crate::coord;
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::session::Session;
use crate::write::{Writes, commit, new_id};

/// The routing grid a via is placed on (ryueda's default).
pub const ROUTING_GRID_NM: i64 = 50_000;
/// How far from its target a via is looked for.
pub const VIA_SEARCH_NM: i64 = 2_000_000;
/// A run may be at most this many times its straight length.
pub const DETOUR_FACTOR: i64 = 3;

pub(crate) fn invalid(msg: impl Into<String>, param: &str) -> Error {
    Error::new(Code::InvalidParam, msg.into()).with("param", param)
}

/// An end of the route: where, which copper layers it is on (empty: any),
/// and the net its copper carries, if it is copper.
pub(crate) struct Anchor {
    /// The board reference of the object it names, none for a bare point.
    /// What asks for that object asks by this, never by `at`: a nearest
    /// point is rounded, and may lie just off its object.
    pub(crate) object: Option<String>,
    pub(crate) at: Point,
    pub(crate) layers: Vec<usize>,
    pub(crate) net: Option<String>,
    pub(crate) text: String,
}

pub(crate) fn pt(p: [i64; 2]) -> Point {
    Point::new(p[0], p[1])
}

/// An anchor: a pad (`R1/1`), a via (`via/<id>`), a track's end
/// (`track/<id>:start|end`) or nearest point (`track/<id>@X,Y`), or a
/// point (`X,Y` or `[x, y]`).
pub(crate) fn anchor(
    v: &Value,
    unit: crate::units::Unit,
    board: &str,
    check: &super::drc::BoardCheck,
    n: usize,
) -> Result<Anchor> {
    let Some(text) = v.as_str() else {
        let p = coord::point(v, unit)?;
        return Ok(Anchor {
            object: None,
            at: pt(p),
            layers: vec![],
            net: None,
            text: format!("{},{}", p[0], p[1]),
        });
    };
    let full = if text.contains(':') && !text.starts_with("track/") {
        text.to_owned()
    } else {
        format!("{board}:{text}")
    };
    let s = &check.shapes;
    if let Some(pd) = s.pads.iter().find(|p| p.reference == full) {
        let mut layers = Vec::new();
        if pd.top {
            layers.push(0);
        }
        if pd.inner {
            layers.extend(1..n.saturating_sub(1));
        }
        if pd.bottom {
            layers.push(n - 1);
        }
        return Ok(Anchor {
            object: Some(full),
            at: pd.at,
            layers,
            net: pd.net.clone(),
            text: text.to_owned(),
        });
    }
    if let Some(id) = text.strip_prefix("via/")
        && let Some(v) = s.vias.iter().find(|x| x.id.as_str() == id)
    {
        return Ok(Anchor {
            object: Some(full),
            at: v.at,
            layers: (v.from..=v.to).collect(),
            net: Some(v.net.clone()),
            text: text.to_owned(),
        });
    }
    if let Some(rest) = text.strip_prefix("track/") {
        let (id, how) = match rest.split_once(['@', ':']) {
            Some((i, _)) => (i, Some(&rest[i.len()..])),
            None => (rest, None),
        };
        let t = s
            .tracks
            .iter()
            .find(|x| x.id.as_str() == id)
            .ok_or_else(|| {
                Error::new(Code::NotFound, format!("board {board} has no track {id}"))
                    .with("anchor", text)
            })?;
        let edges: Vec<Edge> = match &t.shape.parts[0].piece {
            ryu_board::shape::Piece::Stroke(st) => st.path.clone(),
            _ => Vec::new(),
        };
        let layer = t.layer.index(n).unwrap_or(0);
        let at = match how {
            Some(":start") => edges.first().map(Edge::start),
            Some(":end") | None => edges.last().map(Edge::end),
            Some(h) if h.starts_with('@') => {
                // `@X,Y`, its coordinates as lengths (ryueda 8.D).
                let xy: Vec<&str> = h[1..].split(',').map(str::trim).collect();
                let q = coord::point(&json!(xy), unit)?;
                let q = pt(q);
                // The nearest point of the track's segments (arcs by their
                // ends), rounded.
                edges
                    .iter()
                    .flat_map(|e| match e {
                        Edge::Segment(sg) => vec![ryu_route::leg::nearest_on(sg.a, sg.b, q)],
                        Edge::Arc(a) => vec![a.start, a.end],
                    })
                    .min_by_key(|p| {
                        let (dx, dy) = ((p.x - q.x) as i128, (p.y - q.y) as i128);
                        (dx * dx + dy * dy, p.x, p.y)
                    })
            }
            Some(_) => None,
        }
        .ok_or_else(|| invalid(format!("{text} isn't a track's end or point"), "anchor"))?;
        return Ok(Anchor {
            object: Some(format!("{board}:track/{id}")),
            at,
            layers: vec![layer],
            net: Some(t.net.clone()),
            text: text.to_owned(),
        });
    }
    // A bare `X,Y`: as a pair, or as one string (in `--ops`, ryueda
    // 17.D's round: `"to":"7.42,17.45"` was refused as no pad).
    let xy: Vec<&str> = text.split(',').map(str::trim).collect();
    let bare = coord::point(&json!(text), unit).or_else(|e| {
        if xy.len() == 2 {
            coord::point(&json!(xy), unit)
        } else {
            Err(e)
        }
    });
    if let Ok(p) = bare {
        return Ok(Anchor {
            object: None,
            at: pt(p),
            layers: vec![],
            net: None,
            text: text.to_owned(),
        });
    }
    Err(Error::new(
        Code::NotFound,
        format!("board {board} has no pad, via or track {text}; `ryueda board show {board} --pads` lists its pads"),
    )
    .with("anchor", text))
}

/// A gap as `route_blocked`'s `shortfall` (ryueda 23.D, #1704).
pub(crate) fn shortfall_json(w: &RouteWorld, g: &ryu_route::walk::Gap<RouteKey>) -> Value {
    json!({
        "between": [w.side(&g.a), w.side(&g.b)],
        "had_nm": g.had_nm,
        "needed_nm": g.needed_nm(),
        "width_nm": g.width_nm,
        "clearances_nm": g.need_nm,
        "short_nm": g.short_nm(),
    })
}

/// `route_blocked` beside one obstacle (ryueda 27.D, #1999): what its
/// clearance asks, by which rule, and what the route had, as a gap's
/// `shortfall` says it.
fn beside_one(w: &RouteWorld, by: &RouteKey, b: &ryu_route::walk::Beside) -> Error {
    let mm = crate::textconv::mm;
    let layer = CopperLayer::at(b.layer, w.check.shapes.n()).short();
    let it = w.side(by);
    let what = match by {
        RouteKey::Copper(Key::PadDrill { .. } | Key::ViaDrill(_) | Key::Hole(_)) => "hole",
        RouteKey::Copper(_) => "copper",
        RouteKey::Edge => "edge",
        RouteKey::Keepout(_) => "keepout",
        RouteKey::Courtyard(_) => "courtyard",
    };
    let clearance = super::drc::clearance_json(&w.need_by(b.net, by, b.layer, b.need_nm));
    let from = match clearance["id"].as_str() {
        Some(id) => format!("{} {id}", clearance["source"].as_str().unwrap_or("")),
        None => clearance["source"].as_str().unwrap_or("").to_owned(),
    };
    Error::new(
        Code::RouteBlocked,
        format!(
            "nothing legal goes round {it}: needs {} from its {what} on {layer} ({from}), has {}",
            mm(b.need_nm),
            mm(b.had_nm)
        ),
    )
    .with(
        "shortfall",
        json!({
            "between": ["the route", it],
            "had_nm": b.had_nm,
            "needed_nm": b.need_nm,
            "width_nm": b.width_nm,
            "short_nm": b.short_nm(),
            "layer": layer,
            "what": what,
            "clearance": clearance,
        }),
    )
}

/// The closer of two shortfalls (ryueda 23.D): the smaller short, then
/// the smaller room had.
pub(crate) fn narrower(best: Option<Value>, e: &Error) -> Option<Value> {
    let Some(s) = e.details.get("shortfall").filter(|s| s.is_object()) else {
        return best;
    };
    let key = |v: &Value| {
        (
            v["short_nm"].as_i64().unwrap_or(i64::MAX),
            v["had_nm"].as_i64().unwrap_or(i64::MAX),
        )
    };
    match best {
        Some(b) if key(&b) <= key(s) => Some(b),
        _ => Some(s.clone()),
    }
}

pub(crate) fn refusal(w: &RouteWorld, r: Refusal<RouteKey>) -> Error {
    match r {
        Refusal::Blocked {
            by,
            narrowest,
            beside,
        } => {
            let r = w.reference(&by);
            let (board, item) = r.split_once(':').unwrap_or(("<board>", r.as_str()));
            // A via on another net's controlled reference (ryueda 23.D).
            if let Some((track, layer)) = r.split_once(REFERENCE) {
                let short = track.split_once(':').map_or(track, |x| x.1);
                return Error::new(
                    Code::RouteBlocked,
                    format!("a via there would void {track}'s reference on {layer}: another net's via cuts its plane"),
                )
                .with("by", r.as_str())
                .with(
                    "fix",
                    format!("put the via (--via) farther from {track}, or change layer where no controlled track runs over another net's plane; `ryueda board near {board} {short} --within 1mm` shows what lies round it"),
                );
            }
            let near = format!("`ryueda board near {board} {item} --within 1mm` shows what crowds it");
            if let (None, Some(b)) = (&narrowest, &beside) {
                return beside_one(w, &by, b).with("by", r.as_str()).with(
                    "fix",
                    format!(
                        "give a waypoint farther from it, or move the route's end or {} {} farther off{}; {near}",
                        w.side(&by),
                        crate::textconv::mm(b.short_nm()),
                        match b.width_nm - 2 * b.short_nm() {
                            n if n > 0 => format!(
                                ", or route narrower (--width {} or less)",
                                crate::textconv::mm(n)
                            ),
                            _ => String::new(),
                        }
                    ),
                );
            }
            let Some(g) = narrowest else {
                return Error::new(Code::RouteBlocked, format!("nothing legal goes round {r}"))
                    .with("by", r.as_str())
                    .with(
                        "fix",
                        format!("give a waypoint (--through) round it, or another layer by a via; {near}"),
                    );
            };
            let mm = crate::textconv::mm;
            let (a, b) = (w.side(&g.a), w.side(&g.b));
            Error::new(
                Code::RouteBlocked,
                format!(
                    "nothing legal goes round {r}: needs {} between {a} and {b}, has {}",
                    mm(g.needed_nm()),
                    mm(g.had_nm)
                ),
            )
            .with("by", r.as_str())
            .with("shortfall", shortfall_json(w, &g))
            .with(
                "fix",
                format!(
                    "no waypoint gets between them: route narrower (--width {} or less, or a net class whose track_width is no more), or move {a} or {b} {} apart; a waypoint helps only round the whole of them; {near}",
                    mm(g.width_nm - g.short_nm()),
                    mm(g.short_nm())
                ),
            )
        }
        Refusal::Ambiguous { by, sides } => Error::new(
            Code::RouteAmbiguous,
            format!(
                "both sides of {} are as short; give a waypoint (--through) on the side you want",
                w.reference(&by)
            ),
        )
        .with("by", w.reference(&by))
        .with(
            "sides",
            sides
                .iter()
                .map(|s| s.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>())
                .collect::<Vec<_>>(),
        )
        .with("fix", "give a waypoint on the side you want"),
        Refusal::NoRoom {
            nearest_blocked_by,
            searched_nm,
        } => Error::new(
            Code::RouteNoRoom,
            format!("no via place within {searched_nm} nm of the target"),
        )
        .with("blocked_by", nearest_blocked_by.map(|k| w.reference(&k)))
        .with("searched_nm", searched_nm),
        Refusal::Pushed { by, chain } => Error::new(
            Code::RouteBlocked,
            format!("a shove reaches {}, which can't move", w.reference(&by)),
        )
        .with("by", w.reference(&by))
        .with(
            "chain",
            chain.iter().map(|k| w.reference(k)).collect::<Vec<_>>(),
        )
        .with(
            "fix",
            "give a waypoint (--through) round it, change layer by a via, or unlock what is locked (board track edit --unlock, board via edit --unlock)",
        ),
        Refusal::Crosses { by } => Error::new(
            Code::RouteCrosses,
            format!(
                "the route crosses {}: only another layer or a via resolves it",
                w.reference(&by)
            ),
        )
        .with("by", w.reference(&by))
        .with(
            "fix",
            "change layer before it with a via step (--via X,Y --to-layer L)",
        ),
        Refusal::Crossed { at } => Error::new(
            Code::PairCrossed,
            "the pair's pads are crossed at the far end: one half must change layer to swap sides",
        )
        .with("at", [at.x, at.y])
        .with(
            "fix",
            "route the swap by hand: board route one half with a via near at onto another layer and back, then board pair the rest",
        ),
        Refusal::Unsettled { at } => Error::new(
            Code::RouteAmbiguous,
            "the pair's sides aren't settled: its pads lie in line with its first or last leg, or a via was asked near a reference",
        )
        .with("by", "")
        .with("at", [at.x, at.y])
        .with(
            "fix",
            "give a waypoint (--through) that turns the pair off the line of its pads; give pair vias as X,Y",
        ),
        Refusal::NoExit { at } => Error::new(
            Code::RouteBlocked,
            "the pair's way leaves no room to run straight out of its pads first",
        )
        .with("by", "")
        .with("at", [at.x, at.y])
        .with("fix", "move the nearest waypoint farther from the pads"),
        Refusal::NoTurn { at } => Error::new(
            Code::RouteBlocked,
            "the pair's inside half has no room to turn here",
        )
        .with("by", "")
        .with("at", [at.x, at.y])
        .with(
            "fix",
            "move the waypoint so each leg is longer than the pair is wide",
        ),
    }
}

/// Steps, each via's span, and the layer the last leg is on.
pub(crate) type Steps = (Vec<Step>, Vec<(usize, usize)>, usize);

/// The steps of a route's or pair's `ask` from `layer`: waypoints and
/// vias (a through via wherever the preset drills only through vias,
/// #1264), each via's span,
/// and the layer the last leg is on.
pub(crate) fn steps_of(
    ask: &Value,
    unit: crate::units::Unit,
    board_s: &str,
    check: &super::drc::BoardCheck,
    n: usize,
    layer: usize,
) -> Result<Steps> {
    let mut steps = Vec::new();
    let mut spans = Vec::new();
    let mut cur = layer;
    for (i, s) in field(ask, "steps")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        let posture = match field(s, "posture").and_then(Value::as_str) {
            None => None,
            Some("straight") => Some(Posture::Straight),
            Some("diagonal") => Some(Posture::Diagonal),
            Some(o) => {
                return Err(invalid(
                    format!("step {i}'s posture is straight or diagonal, not {o}"),
                    "steps",
                ));
            }
        };
        if let Some(t) = field(s, "through") {
            steps.push(Step::Through {
                at: pt(coord::point(t, unit)?),
                posture,
            });
        } else if let Some(v) = field(s, "via") {
            let to_layer = field(s, "to_layer")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid(format!("step {i}'s via needs to_layer"), "steps"))?;
            let to_layer = named_layer(to_layer, n, "to_layer")?
                .index(n)
                .expect("a named layer");
            if to_layer == cur {
                return Err(invalid(
                    format!("step {i}'s via goes nowhere: the route is on that layer"),
                    "steps",
                ));
            }
            let (lo, hi) = (cur.min(to_layer), cur.max(to_layer));
            // A preset that drills only through vias carries any change of
            // layer on one: the via spans the board and the route goes on
            // on to_layer (#1264). Every change of layer is drillable one
            // way or the other, so none is refused here.
            let span = if check.preset.blind_vias {
                (lo, hi)
            } else {
                (0, n - 1)
            };
            let (at, near) = match v.as_str().and_then(|t| t.strip_prefix("near:")) {
                Some(r) => (anchor(&json!(r), unit, board_s, check, n)?.at, true),
                None => (pt(coord::point(v, unit)?), false),
            };
            spans.push(span);
            steps.push(Step::Via {
                at,
                near,
                layer: to_layer,
                span: (span != (lo, hi)).then_some(span),
            });
            cur = to_layer;
        } else {
            return Err(invalid(
                format!("step {i} is {{through}} or {{via, to_layer}}"),
                "steps",
            ));
        }
    }
    Ok((steps, spans, cur))
}

/// `--corners`: 45 (the default), 90, arc or any.
pub(crate) fn corners_of(ask: &Value) -> Result<Corners> {
    match field(ask, "corners")
        .and_then(|v| {
            v.as_str()
                .map(str::to_owned)
                .or_else(|| v.as_i64().map(|i| i.to_string()))
        })
        .as_deref()
    {
        None | Some("45") => Ok(Corners::Deg45),
        Some("90") => Ok(Corners::Deg90),
        Some("arc") => Ok(Corners::Arc),
        Some("any") => Ok(Corners::Any),
        Some(o) => Err(invalid(
            format!("--corners is 45, 90, arc or any, not {o}"),
            "corners",
        )),
    }
}

/// `--corners`, else the net's `corners` rule's style (ryueda 16.F;
/// `any` is the router's 45), else 45.
pub(crate) fn corners_for(ask: &Value, rules: &super::rules::Rules, net: &str) -> Result<Corners> {
    use super::rules::CornerStyle;
    if field(ask, "corners").is_some() {
        return corners_of(ask);
    }
    let mut s = rules.subject_net(Some(net));
    s.kind = Some(crate::query::Kind::Track);
    Ok(match rules.corners_of(&s).map(|(c, _)| c.style) {
        Some(CornerStyle::Deg90) => Corners::Deg90,
        Some(CornerStyle::Arc) => Corners::Arc,
        _ => Corners::Deg45,
    })
}

/// `--posture`: straight (the default) or diagonal.
pub(crate) fn posture_of(ask: &Value) -> Result<Posture> {
    match field(ask, "posture").and_then(Value::as_str) {
        None | Some("straight") => Ok(Posture::Straight),
        Some("diagonal") => Ok(Posture::Diagonal),
        Some(o) => Err(invalid(
            format!("--posture is straight or diagonal, not {o}"),
            "posture",
        )),
    }
}

/// The two ends of an open connection of `net`: each a pad's own point
/// and layers, or where a track or via is nearest.
pub(crate) fn connection_ends(
    check: &super::drc::BoardCheck,
    net: &str,
    x: &super::connect::Connection,
    n: usize,
) -> (Anchor, Anchor) {
    let end = |key: &super::layout::Key, at: Point| -> Anchor {
        let reference = check.conn.built.reference(key);
        if let Some(pd) = check.shapes.pads.iter().find(|p| p.reference == reference) {
            let mut layers = Vec::new();
            if pd.top {
                layers.push(0);
            }
            if pd.inner {
                layers.extend(1..n.saturating_sub(1));
            }
            if pd.bottom {
                layers.push(n - 1);
            }
            return Anchor {
                object: Some(reference.clone()),
                at: pd.at,
                layers,
                net: pd.net.clone(),
                text: reference,
            };
        }
        Anchor {
            object: Some(reference.clone()),
            at,
            layers: vec![check.conn.layer_of(key)],
            net: Some(net.to_owned()),
            text: reference,
        }
    };
    (end(&x.a.0, x.distance.a), end(&x.b.0, x.distance.b))
}

/// `board route`: one connection, legal or refused.
pub fn route(
    session: &mut Session,
    board: &str,
    ask: &Value,
    expected: Option<&str>,
) -> Result<Value> {
    // Its refusals name nets by name, as DRC's findings do (#1757).
    route_by_id(session, board, ask, expected)
        .map_err(|e| super::drc::error_named_on(session, board, e))
}

fn route_by_id(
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
    let given = match field(ask, "net").and_then(Value::as_str) {
        Some(t) => Some(net_of(&*nets(p, &file.design)?, &file.design, t)?),
        None => None,
    };
    let mode = mode(ask)?;
    // The ends.
    let (from, to) = match field(ask, "connection").and_then(Value::as_str) {
        Some(c) => {
            let bad = || invalid(format!("{c} isn't ratsnest:<net>:<n>"), "connection");
            let rest = c.strip_prefix("ratsnest:").ok_or_else(bad)?;
            let (cnet, k) = rest.rsplit_once(':').ok_or_else(bad)?;
            let k: usize = k.parse().map_err(|_| bad())?;
            let cnet = net_of(&*nets(p, &file.design)?, &file.design, cnet)?;
            let open = check
                .conn
                .report
                .opens
                .iter()
                .find(|o| o.net == cnet)
                .ok_or_else(|| {
                    Error::new(
                        Code::NotFound,
                        format!("net {cnet} has no unrouted connection"),
                    )
                    .with("connection", c)
                })?;
            let x = super::connect::connections(&check.conn, open)
                .into_iter()
                .nth(k)
                .ok_or_else(|| {
                    Error::new(Code::NotFound, format!("net {cnet} has no connection {k}"))
                        .with("connection", c)
                })?;
            connection_ends(&check, &cnet, &x, n)
        }
        None => {
            let need = |k: &str| {
                field(ask, k)
                    .ok_or_else(|| invalid(format!("a route needs --{k}, or --connection"), k))
            };
            (
                anchor(need("from")?, unit, &board_s, &check, n)?,
                anchor(need("to")?, unit, &board_s, &check, n)?,
            )
        }
    };
    // Without --net, the net its ends are on (ryueda 11.F, round
    // gate-kicad-1: a route between two pads of one net asked for it).
    let net = match given {
        Some(n) => n,
        None => {
            let on: BTreeSet<&String> = [&from, &to]
                .into_iter()
                .filter_map(|a| a.net.as_ref())
                .collect();
            match on.into_iter().collect::<Vec<_>>().as_slice() {
                [one] => (*one).clone(),
                [] => {
                    return Err(invalid(
                        "a route needs --net: neither end is on a net",
                        "net",
                    ));
                }
                [a, b, ..] => {
                    return Err(Error::new(
                        Code::RouteNetMismatch,
                        format!(
                            "{} is on {a} and {} on {b}: a route joins one net",
                            from.text, to.text
                        ),
                    )
                    .with("anchor", to.text.as_str())
                    .with("net", a.as_str())
                    .with("anchor_net", b.as_str()));
                }
            }
        }
    };
    for a in [&from, &to] {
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
    let layer = match field(ask, "layer").and_then(Value::as_str) {
        Some(l) => named_layer(l, n, "layer")?.index(n).expect("a named layer"),
        // The start's one layer; or, when it is on several, the first
        // its end is on too.
        None => match from.layers.as_slice() {
            [one] => *one,
            many => match many
                .iter()
                .find(|l| to.layers.is_empty() || to.layers.contains(l))
            {
                Some(l) if !many.is_empty() => *l,
                _ => {
                    return Err(invalid(
                        "give --layer: the route's start is on no copper layer, or on none its end is on",
                        "layer",
                    ));
                }
            },
        },
    };
    // A start on copper the route's layer doesn't reach connects
    // nothing: refused, as an end off the last layer is.
    if !from.layers.is_empty() && !from.layers.contains(&layer) {
        return Err(invalid(
            format!(
                "the route starts on {} but {} isn't on it; give --layer as one it is on",
                CopperLayer::at(layer, n).short(),
                from.text
            ),
            "layer",
        ));
    }
    // The net's routing layers (ryueda 16.F): a route, or a via step,
    // on a layer its rule leaves out is refused, naming the layers it
    // allows.
    let limit = rule_layers(&check.rules, &net, n);
    off_rule(&check.rules, &net, n, layer, "layer")?;
    // The steps.
    let (steps, spans, cur) = steps_of(ask, unit, &board_s, &check, n, layer)?;
    for s in &steps {
        if let Step::Via { layer: l, .. } = s {
            off_rule(&check.rules, &net, n, *l, "to_layer")?;
        }
    }
    let search = search_of(ask, mode)?;
    let given_steps = !steps.is_empty();
    let wide = search_layers_of(ask, &check.rules, &net, n, search && !given_steps)?;
    // An end on another layer: searched to by vias when search may run
    // (design 1358; ryueda 17.D's round), else refused as before. The
    // route as asked, on one layer, can't reach it, so isn't tried.
    let off_layer = (!to.layers.is_empty() && !to.layers.contains(&cur)).then(|| {
        invalid(
            format!(
                "the route ends on {} but {} isn't on it; add a via step{}",
                CopperLayer::at(cur, n).short(),
                to.text,
                if search && !given_steps {
                    ""
                } else {
                    ", or drop the waypoints, --search off and --mode strict to let it search for one"
                }
            ),
            "to",
        )
    });
    if let Some(e) = &off_layer
        && !(search && !given_steps)
    {
        return Err(e.clone());
    }
    let rules = &check.rules;
    // Each layer's width: the one given, else the net's resolved width on
    // that layer (a class's per-layer width, or one solved from its
    // impedance target; ryueda 8.C).
    let given = field(ask, "width")
        .map(|v| super::route::positive(v, unit, "width"))
        .transpose()?;
    let widths: Vec<i64> = (0..n)
        .map(|l| given.unwrap_or_else(|| rules.track_width_on(Some(net.as_str()), l).value))
        .collect();
    let width = widths[layer];
    // ryueda 16.F: the style asked for, else the net's default.
    let style = via_style_of(rules, &net, field(ask, "via_style").and_then(Value::as_str))?;
    let via = style.map_or_else(
        || rules.via_default(Some(net.as_str())).0,
        |s| super::rules::ViaRule {
            drill_nm: s.drill_nm,
            diameter_nm: s.diameter_nm,
        },
    );
    spans_in_styles(rules, &net, &spans, n)?;
    let corners = corners_for(ask, rules, &net)?;
    let posture = posture_of(ask)?;
    let radius = match field(ask, "radius") {
        Some(v) => super::route::positive(v, unit, "radius")?,
        None => 3 * width,
    };
    let ctx = Ctx {
        id: id.clone(),
        net: net.clone(),
        from: from.at,
        to: to.at,
        ends: if to.layers.is_empty() {
            vec![cur]
        } else {
            to.layers.clone()
        },
        layer,
        n,
        widths,
        via,
        corners,
        posture,
        radius,
        mode,
        prefix: field(ask, "id").and_then(Value::as_str).map(str::to_owned),
        blind: check.preset.blind_vias,
        sides: Vec::new(),
        rule_layers: limit.as_ref().map(|(m, _, s)| (m.clone(), s.clone())),
        search_layers: wide,
        by_net: false,
    };
    // A width no layer allows the net (ryueda 16.K): DRC would refuse every
    // route of it, so say which rule and what passes, and don't search.
    if let Some(w) = given
        && let Some(least) = rules.too_narrow_for(&net, w, layer)
    {
        return Err(too_narrow(&net, w, &least));
    }
    // An end only on layers the rule leaves out: no route can reach it.
    if let Some((mask, names, source)) = &limit
        && !ctx.ends.iter().any(|&l| mask[l])
    {
        return Err(Error::new(
            Code::RouteNoRoom,
            format!(
                "{} is on no layer {source} routes {net} on ({})",
                to.text,
                names.join(", ")
            ),
        )
        .with("rule", source.as_str())
        .with("allowed", names.clone()));
    }
    drop(check);
    if let Some(k) = candidates_of(ask)? {
        return candidates(
            session,
            &ctx,
            ask,
            match &off_layer {
                None => Ok(steps),
                Some(e) => Err(e.clone()),
            },
            k,
            search && !given_steps,
            &before,
        );
    }
    // The route as asked, unless its end is on another layer.
    let err = match off_layer {
        Some(e) => e,
        None => match attempt_best(session, &ctx, steps, &before, prefer_of(ask)?) {
            Ok(made) => return Ok(answer(session, &id, made, before)),
            Err(e) if search && !given_steps && SEARCHED.contains(&e.code) => e,
            Err(e) => return Err(e),
        },
    };
    let made = searched(session, &ctx, err, &before)?;
    Ok(answer(session, &id, made, before))
}

/// The refusal of a `--width` under the least the rules ask of `net`.
fn too_narrow(net: &str, width: i64, least: &super::rules::Resolved) -> Error {
    let mm = crate::textconv::mm;
    let (w, l) = (mm(width), mm(least.value));
    Error::new(
        Code::RouteBlocked,
        format!(
            "--width {w} is under the least a track of {net} may be, {l}, which {} sets",
            least.source
        ),
    )
    .with("fix", width_fix(least.value))
    .with(
        "width",
        json!({"given_nm": width, "least_nm": least.value, "rule": least.source}),
    )
}

/// What passes a track-width rule asking `least` nm.
fn width_fix(least: i64) -> String {
    format!(
        "give --width {} or more, or leave --width out for the width the rules set; to draw it narrower, change that rule first",
        crate::textconv::mm(least).replace(' ', "")
    )
}

/// The fix for a refusal whose first finding is a track under its width
/// rule: the width that passes, not another way round.
fn width_fix_of(findings: &Value) -> Option<String> {
    let f = findings.get(0)?;
    (f["code"] == json!(Code::DrcTrackWidth))
        .then(|| f["details"]["rule_nm"].as_i64().map(width_fix))?
}

/// What a search makes of `ctx` after `err` refused the route as asked
/// (or its end is on another layer): the first of its guides' routes
/// that passes, with `searched`; or the refusal saying where the search
/// stopped. `board route`'s, and each end of `board lanes`' (24.B).
pub(crate) fn searched(
    session: &mut Session,
    ctx: &Ctx,
    err: Error,
    before: &Before,
) -> Result<Value> {
    let n = ctx.n;
    // Refused: the guide's routes, cheapest first, each built and certified
    // as the route as asked is (design 1358). Waypoints the agent gave are
    // its topology, never searched round.
    // Each pitch in turn, coarsest first, until a guide's route passes.
    // The narrowest gap any try met is kept (ryueda 23.D).
    let mut best = narrower(None, &err);
    let (mut tried, mut expanded, mut windows, mut last) = (0usize, 0usize, 0usize, 0i64);
    let mut repairs = 0usize;
    // The refused guide that got nearest (ryueda 24.A): the one with the
    // narrowest shortfall, else the first; and, at the finest pitch that
    // found no guide, where the search got nearest the end.
    let mut dropped: Option<(Vec<Step>, Error)> = None;
    let mut enclosed: Option<(ryu_route::search::Enclosed, Ctx)> = None;
    let layers = searched_layers(session, ctx)?;
    // What each pitch's shove search learnt, for its walkaround repair.
    let mut prior = None;
    let mut needless = Needless::default();
    for (pitch, pass) in search_passes(session, ctx)? {
        if needless.has(pitch, &pass) {
            continue;
        }
        let walked = pass.mode != ctx.mode;
        let (guides, searched, learnt) = guides_of(
            session,
            &pass,
            1 + SEARCH_ALTERNATIVES,
            pitch,
            (prior.as_ref().filter(|(b, _)| *b == pass.by_net)).map(|(_, p)| p),
        )?;
        prior = Some((pass.by_net, learnt));
        needless.learn(pitch, &pass, &guides, &searched);
        expanded += searched.expanded;
        windows += searched.windows;
        last = pitch;
        if let Some(e) = searched.enclosed {
            enclosed = Some((e, pass.clone()));
        }
        for (k, g) in guides.iter().enumerate() {
            tried += 1;
            repairs += usize::from(walked);
            match attempt(session, &pass, g.steps.clone(), before) {
                Ok(mut made) => {
                    made["searched"] = json!({
                        "tried": tried,
                        "expanded": expanded,
                        "windows": windows,
                        "repairs": repairs,
                        "layers": layers,
                        "pitch_nm": pitch,
                        "chose": k,
                        "alternatives": guides.len() - 1,
                        "steps": steps_json(&g.steps, n),
                    });
                    return Ok(made);
                }
                Err(e) if SEARCHED.contains(&e.code) => {
                    let nearer = dropped
                        .as_ref()
                        .is_none_or(|(_, d)| narrower(narrower(None, d), &e) != narrower(None, d));
                    if nearer {
                        dropped = Some((g.steps.clone(), e.clone()));
                    }
                    best = narrower(best, &e);
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
    }
    Err(searched_refusal(
        session,
        ctx,
        err,
        best,
        dropped,
        enclosed,
        json!({"tried": tried, "expanded": expanded, "windows": windows, "repairs": repairs, "layers": layers, "pitch_nm": last}),
    )?)
}

/// The refusal after a search that found nothing (ryueda 24.A):
/// `route_blocked` whatever the route as asked was refused for (an end
/// on another layer too), saying how far the search got. With guides
/// tried, the best of them (`searched.best`: its steps, what blocked it,
/// its shortfall); with none, where it got nearest the end
/// (`searched.enclosed`: the point, its layer, its distance, what lies
/// round it). `fix` names `--search-layers` when the search left out a
/// plane layer the net may use.
fn searched_refusal(
    session: &mut Session,
    ctx: &Ctx,
    asked: Error,
    narrowest: Option<Value>,
    dropped: Option<(Vec<Step>, Error)>,
    enclosed: Option<(ryu_route::search::Enclosed, Ctx)>,
    mut searched: Value,
) -> Result<Error> {
    let mm = crate::textconv::mm;
    let n = ctx.n;
    let over = searched["layers"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let tried = searched["tried"].as_u64().unwrap_or(0);
    // A plane layer the search left out that the net's rule allows.
    let planes: Vec<String> = {
        let check = session.board_check(&ctx.id)?;
        let allowed = search_layers(&check.shapes.pours, ctx);
        let rule = |l: usize| ctx.rule_layers.as_ref().is_none_or(|(m, _)| m[l]);
        (0..n)
            .filter(|&l| !allowed[l] && rule(l))
            .map(|l| CopperLayer::at(l, n).short())
            .collect()
    };
    let wider = (!planes.is_empty()).then(|| {
        let all: Vec<String> = (0..n)
            .filter(|&l| ctx.rule_layers.as_ref().is_none_or(|(m, _)| m[l]))
            .map(|l| CopperLayer::at(l, n).short())
            .collect();
        format!(
            "it didn't search {} (a plane): --search-layers {} lets it",
            planes.join(", "),
            all.join(",")
        )
    });
    let gap = |s: &Value| {
        let between = s["between"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" and ")
            })
            .unwrap_or_default();
        (between, s["short_nm"].as_i64().unwrap_or(0))
    };
    let mut err;
    let mut width = None;
    if let Some((steps, e)) = dropped.filter(|_| tried > 0) {
        width = e.details.get("findings").and_then(width_fix_of);
        let by = stopped_by(&e);
        let shortfall = e.details.get("shortfall").cloned();
        let mut b =
            json!({"steps": steps_json(&steps, n), "blocked_by": by.iter().collect::<Vec<_>>()});
        if let Some(s) = &shortfall {
            b["shortfall"] = s.clone();
        }
        searched["best"] = b;
        let why = match &shortfall {
            Some(s) => {
                let (between, short) = gap(s);
                format!(": the gap between {between} is {} short", mm(short))
            }
            None => String::new(),
        };
        let stopped = best_stopped(by.as_deref(), &e, &why);
        err = Error::new(
            Code::RouteBlocked,
            format!("searched {tried} guides over {over}; {stopped}"),
        );
        if let Some(by) = &by {
            err = err.with("by", by.as_str());
        }
    } else if let Some((e, pass)) = enclosed {
        let around = blocked_near(session, &pass, e.at, e.layer)?;
        let layer = CopperLayer::at(e.layer, n).short();
        searched["enclosed"] = json!({
            "at": [e.at.x, e.at.y],
            "layer": layer,
            "distance_nm": e.distance_nm,
            "blocked_by": around,
        });
        err = Error::new(
            Code::RouteBlocked,
            format!(
                "searched over {over} and found no way past {}; the nearest it got was {}, {} on {layer}, {} from the end",
                if around.is_empty() { "what lies round it".to_owned() } else { around.join(", ") },
                mm(e.at.x),
                mm(e.at.y),
                mm(e.distance_nm)
            ),
        )
        .with("at", vec![e.at.x, e.at.y]);
    } else {
        err = Error::new(
            Code::RouteBlocked,
            format!("searched over {over} and found no way"),
        );
    }
    // The narrowest gap any try met (ryueda 23.D), and the fix.
    let narrow = narrowest.or_else(|| asked.details.get("shortfall").cloned());
    if let Some(s) = &narrow {
        err = err.with("shortfall", s.clone());
    }
    let fix = match (&wider, &narrow) {
        _ if width.is_some() => width.unwrap_or_default(),
        (Some(w), _) => format!("{w}; or give a waypoint (--through) round what stopped it"),
        (None, Some(s)) => {
            let (between, short) = gap(s);
            format!(
                "no route it searched got through: its narrowest gap, between {between}, is {} short; route narrower (--width), or move one of them",
                mm(short)
            )
        }
        (None, None) => "give a waypoint (--through) round the whole of what stopped it, or a via to another layer (--via X,Y --to-layer L); `ryueda board near` there shows what is close".to_owned(),
    };
    Ok(err.with("fix", fix).with("searched", searched))
}

/// What stopped a searched guide the router refused: `by`, or
/// `blocked_by` for route_no_room (which may name nothing); an empty name
/// is none.
fn stopped_by(e: &Error) -> Option<String> {
    ["by", "blocked_by"]
        .iter()
        .find_map(|k| e.details.get(*k).and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Where the best guide stopped, for the refusal's message: what stopped
/// it, or the router's own words when nothing is named.
fn best_stopped(by: Option<&str>, e: &Error, why: &str) -> String {
    match by {
        Some(by) => format!("the best stopped at {by}{why}"),
        None => format!("the best was refused: {}{why}", e.message),
    }
}

/// What lies within reach of a track of `ctx`'s width at `at` on `layer`,
/// by board reference, nearest first, at most eight: what shut a search in.
fn blocked_near(session: &mut Session, ctx: &Ctx, at: Point, layer: usize) -> Result<Vec<String>> {
    use ryu_route::world::{Clearances, Obstacles};
    let check = session.board_check(&ctx.id)?;
    let world = RouteWorld::new(&check)
        .shoving(ctx.mode == Mode::Shove)
        .courtyards_for(true, &ctx.net);
    let w = ctx.widths.get(layer).copied().unwrap_or(ctx.widths[0]);
    let disc = ryu_copper::measure::Body::stroke(at, at, w);
    let net = world.net_or_new(&ctx.net);
    let mut near: Vec<(i64, String)> = world
        .near(layer, &disc, world.reach())
        .into_iter()
        .filter(|i| i.net != Some(net))
        .map(|i| {
            let d = i.body.bounds().map_or(i64::MAX, |b| {
                let dx = (b.min.x - at.x).max(at.x - b.max.x).max(0);
                let dy = (b.min.y - at.y).max(at.y - b.max.y).max(0);
                dx.max(dy)
            });
            (d, world.reference(&i.key))
        })
        .collect();
    near.sort();
    let mut out: Vec<String> = Vec::new();
    for (_, r) in near {
        if !out.contains(&r) && out.len() < 8 {
            out.push(r);
        }
    }
    Ok(out)
}

/// What `route` resolved of its ask: everything a try with given steps
/// needs, owned, so the session is free between tries.
#[derive(Clone)]
pub(crate) struct Ctx {
    pub(crate) id: Id,
    pub(crate) net: String,
    pub(crate) from: Point,
    pub(crate) to: Point,
    /// The layers the route may end on.
    pub(crate) ends: Vec<usize>,
    pub(crate) layer: usize,
    pub(crate) n: usize,
    pub(crate) widths: Vec<i64>,
    pub(crate) via: super::rules::ViaRule,
    pub(crate) corners: Corners,
    pub(crate) posture: Posture,
    pub(crate) radius: i64,
    pub(crate) mode: Mode,
    pub(crate) prefix: Option<String>,
    /// The preset drills blind and buried vias.
    pub(crate) blind: bool,
    /// The layers the net's `layers_allowed` rule leaves it (ryueda
    /// 16.F), by index, and the rule's source; `None` when none limits it.
    pub(crate) rule_layers: Option<(Vec<bool>, String)>,
    /// The layers the agent let a search use (`--search-layers`, ryueda
    /// 24.A), by index; `None` for 17.D's rule (no plane layers).
    pub(crate) search_layers: Option<Vec<usize>>,
    /// The sides taken where both are as short ([`Ask::sides`]).
    pub(crate) sides: Vec<bool>,
    /// A search that looks for its guides by holes' rules as the net alone
    /// has them (`Clearances::lesser`), which [`search_passes`] tries first.
    pub(crate) by_net: bool,
}

/// `--search-layers` (ryueda 24.A): each name a copper layer of the
/// board's, each one the net's `layers_allowed` rule routes on, and only
/// where a search runs.
pub(crate) fn search_layers_of(
    ask: &Value,
    rules: &super::rules::Rules,
    net: &str,
    n: usize,
    searches: bool,
) -> Result<Option<Vec<usize>>> {
    let Some(v) = field(ask, "search_layers") else {
        return Ok(None);
    };
    let known: Vec<String> = (0..n).map(|i| CopperLayer::at(i, n).short()).collect();
    let names = v.as_array().ok_or_else(|| {
        invalid(
            "--search-layers is a list of copper layers",
            "search_layers",
        )
    })?;
    if !searches {
        return Err(invalid(
            "--search-layers names where a search may go, and no search runs (--search off, --mode strict, or waypoints or vias given)",
            "search_layers",
        ));
    }
    let mut out = Vec::new();
    for name in names {
        let text = name.as_str().unwrap_or_default();
        let Some(l) = CopperLayer::parse(text).and_then(|c| c.index(n)) else {
            return Err(invalid(
                format!(
                    "--search-layers: the board has no copper layer {text}; they are {}",
                    known.join(", ")
                ),
                "search_layers",
            )
            .with("known", known));
        };
        off_rule(rules, net, n, l, "search_layers")?;
        if !out.contains(&l) {
            out.push(l);
        }
    }
    out.sort_unstable();
    Ok(Some(out))
}

/// A route of `net` on layer `l` its `layers_allowed` rule leaves out
/// (ryueda 16.F): refused on `param`, naming the layers it allows.
pub(crate) fn off_rule(
    rules: &super::rules::Rules,
    net: &str,
    n: usize,
    l: usize,
    param: &str,
) -> Result<()> {
    match rule_layers(rules, net, n) {
        Some((mask, names, source)) if !mask[l] => Err(invalid(
            format!(
                "{source} routes {net} on {} only, not {}",
                names.join(", "),
                CopperLayer::at(l, n).short()
            ),
            param,
        )
        .with("allowed", names)
        .with("rule", source)),
        _ => Ok(()),
    }
}

/// The via style `net`'s vias take (ryueda 16.F): the one `asked` for,
/// which its resolved `via_styles` must hold (refused `invalid_param`
/// naming the ones it has), else its first; `None` with no styles.
pub(crate) fn via_style_of(
    rules: &super::rules::Rules,
    net: &str,
    asked: Option<&str>,
) -> Result<Option<super::rules::ViaStyle>> {
    let mut s = rules.subject_net(Some(net));
    s.kind = Some(crate::query::Kind::Via);
    let styles = rules.via_styles_of(&s).map(|(v, _)| v).unwrap_or_default();
    match asked {
        None => Ok(styles.into_iter().next()),
        Some(id) => match styles.iter().find(|v| v.id == id) {
            Some(v) => Ok(Some(v.clone())),
            None => Err(invalid(
                format!(
                    "{net} has no via style {id}{}",
                    if styles.is_empty() {
                        String::new()
                    } else {
                        format!(
                            ": its styles are {}",
                            styles
                                .iter()
                                .map(|v| v.id.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    }
                ),
                "via_style",
            )
            .with(
                "known",
                styles.iter().map(|v| v.id.clone()).collect::<Vec<_>>(),
            )),
        },
    }
}

/// Via steps whose span (by index, of `n`) no style of `net`'s holds
/// (ryueda 16.F): refused before any search, naming the styles' spans.
pub(crate) fn spans_in_styles(
    rules: &super::rules::Rules,
    net: &str,
    spans: &[(usize, usize)],
    n: usize,
) -> Result<()> {
    let mut s = rules.subject_net(Some(net));
    s.kind = Some(crate::query::Kind::Via);
    let Some((styles, source)) = rules.via_styles_of(&s) else {
        return Ok(());
    };
    let span_of = |v: &super::rules::ViaStyle| {
        let at = |l: &Option<String>, d: usize| {
            l.as_ref()
                .and_then(|t| CopperLayer::parse_short(t, n))
                .and_then(|c| c.index(n))
                .unwrap_or(d)
        };
        (at(&v.from, 0), at(&v.to, n - 1))
    };
    for (i, sp) in spans.iter().enumerate() {
        if !styles.iter().any(|v| span_of(v) == *sp) {
            let (a, b) = (
                CopperLayer::at(sp.0, n).short(),
                CopperLayer::at(sp.1, n).short(),
            );
            return Err(invalid(
                format!(
                    "via step {i} spans {a} to {b}, which no via style of {net}'s ({source}) does"
                ),
                "steps",
            )
            .with(
                "known",
                styles.iter().map(|v| v.id.clone()).collect::<Vec<_>>(),
            ));
        }
    }
    Ok(())
}

/// The layers `net`'s tracks may be on by its `layers_allowed` rule
/// (ryueda 16.F): the mask, the names and the level that set them.
pub(crate) fn rule_layers(
    rules: &super::rules::Rules,
    net: &str,
    n: usize,
) -> Option<(Vec<bool>, Vec<String>, String)> {
    let mut s = rules.subject_net(Some(net));
    s.kind = Some(crate::query::Kind::Track);
    rules.layer_mask_of(&s, n)
}

/// `candidates`: how many routes to answer without writing, 1 to
/// `ryu_route::search::MAX_CANDIDATES`.
fn candidates_of(ask: &Value) -> Result<Option<usize>> {
    match field(ask, "candidates") {
        None => Ok(None),
        Some(v) => match v.as_u64() {
            Some(k) if (1..=ryu_route::search::MAX_CANDIDATES as u64).contains(&k) => {
                Ok(Some(k as usize))
            }
            _ => Err(invalid(
                format!("--candidates is 1 to {}", ryu_route::search::MAX_CANDIDATES),
                "candidates",
            )),
        },
    }
}

/// `f` of the board's check as `w` would leave it, nothing kept (ryueda
/// 17.B): in the session's dry mode, the check updated in place as a
/// write's is, then put back; when the session is already dry (the
/// global `--dry-run`), on the project as it would be, checked whole.
pub(crate) fn as_if<T>(
    session: &mut Session,
    id: &Id,
    w: Writes,
    f: impl FnOnce(&super::drc::BoardCheck) -> T,
) -> Result<T> {
    as_if_in(session, id, w, |_, after| f(after))
}

/// [`as_if`], given the project as `w` would leave it too.
pub(crate) fn as_if_in<T>(
    session: &mut Session,
    id: &Id,
    w: Writes,
    f: impl FnOnce(&crate::project::Project, &super::drc::BoardCheck) -> T,
) -> Result<T> {
    if session.is_dry() {
        let q = crate::write::proposed(session, &w)?;
        let after = super::drc::check(&q, &q.boards[id])?;
        return Ok(f(&q, &after));
    }
    session.begin_dry();
    let got = commit(session, "judged", w).and_then(|()| session.board_check(id));
    let out = got.map(|after| f(session.project(), &after));
    session.end_dry();
    out
}

/// [`as_if_in`] inside a write's own staging (ryueda 16.I), which carries
/// on as it was: the check is updated in place there too.
pub(crate) fn as_if_nested<T>(
    session: &mut Session,
    id: &Id,
    w: Writes,
    f: impl FnOnce(&crate::project::Project, &super::drc::BoardCheck) -> T,
) -> Result<T> {
    let outer = session.nest_dry();
    let got = commit(session, "judged", w).and_then(|()| session.board_check(id));
    let out = got.map(|after| f(session.project(), &after));
    session.unnest_dry(outer, false);
    out
}

/// The errors `w` would add: the certificate's rule, nothing kept.
pub(crate) fn judged(
    session: &mut Session,
    id: &Id,
    w: Writes,
    ours: &BTreeSet<String>,
    before: &Before,
) -> Result<Vec<super::drc::Finding>> {
    let old = before.clone().unwrap_or_default();
    as_if(session, id, w, |after| {
        added_errors(&old, &after.findings, ours)
    })
}

/// `board route --candidates K` (ryueda 17.B): up to K routes DRC passes,
/// the route as asked first when it passes, then the guide's, each with
/// the exact `ops` that write it (`search` off). Nothing is written.
/// The guide runs only when `search` holds: never in strict mode, with
/// `--search off`, or over waypoints or vias the agent gave; then the
/// answer is at most the route as asked.
fn candidates(
    session: &mut Session,
    ctx: &Ctx,
    ask: &Value,
    steps: std::result::Result<Vec<Step>, Error>,
    k: usize,
    search: bool,
    before: &Before,
) -> Result<Value> {
    let mut out: Vec<(usize, i64, i64, Value)> = Vec::new();
    let points = {
        let p = session.project();
        super::lint::Points::of(p, &p.boards[&ctx.id])
    };
    let old = before.clone().unwrap_or_default();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let (mut expanded, mut windows, mut last) = (0usize, 0usize, 0i64);
    // Why the route as asked failed, for an empty answer (ryueda 17.D's
    // round, finding 2): its refusal, or the first error DRC found. An
    // end on another layer is its refusal, the route as asked not tried.
    let mut why: Option<Value> = steps
        .as_ref()
        .err()
        .map(|e| json!({"code": e.code, "message": e.message, "by": Value::Null}));
    // The route as asked, then each pitch's guides, coarsest first, until
    // K pass.
    // Each try carries the pass it's laid in: a shove's guides, then (24.A)
    // the same pitch's walkaround repair.
    let mut tries: Vec<(Vec<Step>, Ctx, bool)> =
        steps.into_iter().map(|t| (t, ctx.clone(), false)).collect();
    // As route's refusal says (ryueda 24.A): the refused guide that got
    // nearest, and where a search that found none got nearest the end.
    let mut tried = 0usize;
    let mut dropped: Option<(Vec<Step>, Error)> = None;
    let mut enclosed: Option<(ryu_route::search::Enclosed, Ctx)> = None;
    let passes = if search {
        search_passes(session, ctx)?
    } else {
        Vec::new()
    };
    let mut repairs = 0usize;
    let mut prior = None;
    let mut needless = Needless::default();
    let layers = if search {
        searched_layers(session, ctx)?
    } else {
        Vec::new()
    };
    let mut next = passes.into_iter();
    loop {
        if out.len() >= k {
            break;
        }
        let Some((t, pass, guided)) = tries.pop() else {
            let Some((pitch, pass)) = next.next() else {
                break;
            };
            if needless.has(pitch, &pass) {
                continue;
            }
            let known = prior.as_ref().filter(|(b, _)| *b == pass.by_net);
            let (guides, searched, learnt) =
                guides_of(session, &pass, k, pitch, known.map(|(_, p)| p))?;
            prior = Some((pass.by_net, learnt));
            needless.learn(pitch, &pass, &guides, &searched);
            expanded += searched.expanded;
            windows += searched.windows;
            repairs += usize::from(pass.mode != ctx.mode);
            last = pitch;
            if let Some(e) = searched.enclosed {
                enclosed = Some((e, pass.clone()));
            }
            tries = guides
                .into_iter()
                .rev()
                .map(|g| (g.steps, pass.clone(), true))
                .collect();
            continue;
        };
        let key = format!("{t:?}");
        if !seen.insert(key) {
            continue;
        }
        let first = why.is_none();
        tried += usize::from(guided);
        let (w, ours, made, _) = match build(session, &pass, t.clone()) {
            Ok(b) => b,
            Err(e) => {
                if guided
                    && SEARCHED.contains(&e.code)
                    && dropped
                        .as_ref()
                        .is_none_or(|(_, d)| narrower(narrower(None, d), &e) != narrower(None, d))
                {
                    dropped = Some((t.clone(), e.clone()));
                }
                if first {
                    why = Some(json!({
                        "code": e.code,
                        "message": e.message,
                        "by": e.details.get("by").cloned().unwrap_or(Value::Null),
                    }));
                }
                continue;
            }
        };
        let ours = pass.judged(ours);
        let (errors, lint_points) = as_if_in(session, &ctx.id, w, |p, after| {
            let errors = added_errors(&old, &after.findings, &ours);
            points.on(p, &p.boards[&ctx.id], after).map(|n| (errors, n))
        })??;
        if let Some(f) = errors.first() {
            if first {
                let by = f.refs.iter().find(|r| !ours.contains(*r)).cloned();
                why = Some(json!({
                    "code": Code::RouteBlocked,
                    "message": format!("DRC refuses the route: {}", f.message),
                    "by": by,
                    "finding": f.code,
                }));
            }
            continue;
        }
        let vias = made["vias"].as_array().map_or(0, Vec::len);
        let length: i64 = made["length_nm"]
            .as_object()
            .map_or(0, |m| m.values().filter_map(Value::as_i64).sum());
        let layers: Vec<Value> = made["length_nm"]
            .as_object()
            .map_or(Vec::new(), |m| m.keys().map(|l| json!(l)).collect());
        let mut ops = ask.clone();
        if let Some(o) = ops.as_object_mut() {
            o.remove("candidates");
            o.insert("steps".into(), json!(steps_json(&t, ctx.n)));
            o.insert("search".into(), json!("off"));
            if pass.mode != ctx.mode {
                o.insert("mode".into(), json!("walkaround"));
            }
        }
        out.push((
            vias,
            length,
            lint_points,
            json!({
                "length_nm": length,
                "vias": vias,
                "lint_points": lint_points,
                "layers": layers,
                "shoved": made.get("shoved").and_then(Value::as_array).map_or(0, Vec::len),
                "ops": ops,
            }),
        ));
    }
    out.sort_by_key(|x| (x.0, x.1, x.2));
    let list: Vec<Value> = out
        .into_iter()
        .enumerate()
        .map(|(rank, (_, _, _, mut v))| {
            v["rank"] = json!(rank);
            v
        })
        .collect();
    let mut answer = json!({
        "board": format!("board/{}", ctx.id),
        "revision": session.project().boards[&ctx.id].revision,
        "dry_run": true,
        "candidates": list,
        "searched": {"expanded": expanded, "windows": windows, "repairs": repairs, "layers": layers, "pitch_nm": last},
    });
    if list_empty(&answer) && search && (dropped.is_some() || enclosed.is_some()) {
        let e = searched_refusal(
            session,
            ctx,
            Error::new(Code::RouteBlocked, ""),
            None,
            dropped,
            enclosed,
            json!({"tried": tried, "expanded": expanded, "windows": windows, "repairs": repairs, "layers": layers, "pitch_nm": last}),
        )?;
        let mut w = json!({"code": e.code, "message": e.message, "by": e.details.get("by").cloned().unwrap_or(Value::Null)});
        for key in ["fix", "searched", "shortfall"] {
            if let Some(v) = e.details.get(key) {
                w[key] = v.clone();
            }
        }
        answer["why"] = w;
    } else if list_empty(&answer)
        && let Some(mut w) = why
    {
        w["fix"] = json!(if search {
            "no legal route at any lane pitch: give a waypoint (--through) round what blocks it, or a via to another layer (--via X,Y --to-layer L); `board near` at the blocker shows what is close"
        } else {
            "it didn't search (--mode strict, --search off, or waypoints or vias given): give a waypoint (--through) round what blocks it, or drop them and the strict mode to let it search"
        });
        answer["why"] = w;
    }
    Ok(answer)
}

fn list_empty(answer: &Value) -> bool {
    answer["candidates"].as_array().is_none_or(Vec::is_empty)
}

impl Ctx {
    /// What a route of this pass is judged to have written. By the net's
    /// rules alone, its vias' holes too: such a pass may put one too near
    /// copper, which the certificate doesn't say by the via (#2885), and the
    /// next pass puts it right.
    fn judged(&self, mut ours: BTreeSet<String>) -> BTreeSet<String> {
        if self.by_net {
            let holes: Vec<String> = (ours.iter().filter(|r| r.contains(":via/")))
                .map(|r| format!("{r}#hole"))
                .collect();
            ours.extend(holes);
        }
        ours
    }

    /// A stub's (ryueda 17.B's via finder): from `from` on `layer` to a
    /// via at `at` reaching `to_layer`, the net's widths and via, 45°
    /// corners, walkaround.
    pub(crate) fn stub(
        check: &super::drc::BoardCheck,
        id: &Id,
        net: &str,
        from: Point,
        layer: usize,
        at: Point,
        to_layer: usize,
    ) -> Ctx {
        let n = check.shapes.n();
        let widths: Vec<i64> = (0..n)
            .map(|l| check.rules.track_width_on(Some(net), l).value)
            .collect();
        let (via, _) = check.rules.via_default(Some(net));
        Ctx {
            id: id.clone(),
            net: net.to_owned(),
            from,
            to: at,
            ends: vec![to_layer],
            layer,
            n,
            radius: 3 * widths[layer],
            widths,
            via,
            corners: Corners::Deg45,
            posture: Posture::Straight,
            mode: Mode::Walkaround,
            prefix: None,
            blind: check.preset.blind_vias,
            sides: Vec::new(),
            rule_layers: rule_layers(&check.rules, net, n).map(|(m, _, s)| (m, s)),
            search_layers: None,
            by_net: false,
        }
    }
}

/// The refusals the guide answers (ryueda 17.B): the router's and the
/// certificate's.
pub(crate) const SEARCHED: [Code; 4] = [
    Code::RouteBlocked,
    Code::RouteAmbiguous,
    Code::RouteNoRoom,
    Code::RouteCrosses,
];

/// How many guides past the first a search asks for.
pub(crate) const SEARCH_ALTERNATIVES: usize = 2;

/// `search`: `auto` (the default) or `off`; strict mode never searches.
fn search_of(ask: &Value, mode: Mode) -> Result<bool> {
    match field(ask, "search")
        .and_then(Value::as_str)
        .unwrap_or("auto")
    {
        "auto" => Ok(mode != Mode::Strict),
        "off" => Ok(false),
        s => Err(invalid(
            format!("--search is auto or off, not {s}"),
            "search",
        )),
    }
}

/// Steps as `--ops` takes them: `{through: [x, y]}` and `{via: [x, y],
/// to_layer}`.
pub(crate) fn steps_json(steps: &[Step], n: usize) -> Vec<Value> {
    steps
        .iter()
        .map(|s| match s {
            Step::Through { at, .. } => json!({"through": [at.x, at.y]}),
            Step::Via { at, layer, .. } => {
                json!({"via": [at.x, at.y], "to_layer": CopperLayer::at(*layer, n).short()})
            }
        })
        .collect()
}

/// The lane pitches a search tries (design 1358), coarsest first: the
/// net's width plus the world's reach ([`RouteWorld::lane_reach`]), rounded up
/// to the routing grid, then halved (rounded up to the grid) down to the grid
/// itself. A fine pitch finds the way out of a fine-pitch part's pads,
/// which the first lanes all fall between (found on the RP2040's QFN,
/// ryueda 17.B).
pub(crate) fn pitches_of(session: &mut Session, ctx: &Ctx) -> Result<Vec<i64>> {
    let check = session.board_check(&ctx.id)?;
    let reach = RouteWorld::new(&check).lane_reach();
    let up = |v: i64| (v + ROUTING_GRID_NM - 1) / ROUTING_GRID_NM * ROUTING_GRID_NM;
    let mut p = up(ctx.widths[ctx.layer] + reach).max(ROUTING_GRID_NM);
    let mut out = vec![p];
    while p > ROUTING_GRID_NM {
        p = up(p / 2).max(ROUTING_GRID_NM);
        out.push(p);
    }
    Ok(out)
}

/// The searches a refused route makes, in order (ryueda 24.A): at each
/// lane pitch, coarsest first, the route's own mode; then, in shove mode,
/// a search that keeps clear of other nets' copper too, its guides laid
/// in walkaround mode. A shove whose chain reaches a pad refuses a guide
/// through another net's clearance (round 3's gpio16, by C18); the clear
/// guide needs no push. Each try of that second search is a repair.
///
/// Where the board has hole rules, all of them run twice (ryueda 29): first
/// by what the net alone keeps from a hole, whose guides go as they would
/// without the rules that name a track or the hole, then by every rule. A
/// guide's route is held to every rule either way, and the second asks only
/// where nothing of the first passed. A cell blocked in the first is blocked
/// in the second, so a first that looked everywhere and found no
/// guide needs no second ([`Needless`]).
pub(crate) fn search_passes(session: &mut Session, ctx: &Ctx) -> Result<Vec<(i64, Ctx)>> {
    let mut out = Vec::new();
    let rules = session.board_check(&ctx.id)?.rules.has_hole_rules();
    let pitches = pitches_of(session, ctx)?;
    for by_net in [true, false] {
        if by_net && !rules {
            continue;
        }
        for &pitch in &pitches {
            let pass = Ctx {
                by_net,
                ..ctx.clone()
            };
            let walked = (ctx.mode == Mode::Shove).then(|| Ctx {
                mode: Mode::Walkaround,
                ..pass.clone()
            });
            out.push((pitch, pass));
            out.extend(walked.map(|w| (pitch, w)));
        }
    }
    Ok(out)
}

/// The passes of [`search_passes`] that found no guide by the net's rules
/// alone, and so find none by all of them.
#[derive(Default)]
struct Needless(Vec<(i64, bool)>);

impl Needless {
    /// Whether `pass` at `pitch` is known to find nothing.
    fn has(&self, pitch: i64, pass: &Ctx) -> bool {
        !pass.by_net && self.0.contains(&(pitch, pass.mode == Mode::Shove))
    }

    /// What `pass` at `pitch` found. One that ran out of cells before it had
    /// looked everywhere says nothing of the next, which has fewer to look at.
    fn learn(
        &mut self,
        pitch: i64,
        pass: &Ctx,
        guides: &[ryu_route::search::Guide],
        searched: &ryu_route::search::Searched,
    ) {
        let whole = searched.expanded <= ryu_route::search::SEARCH_EXPANSIONS;
        if pass.by_net && guides.is_empty() && whole {
            self.0.push((pitch, pass.mode == Mode::Shove));
        }
    }
}

/// The layers a search may lay `ctx` on (ryueda 17.D's round): every
/// copper layer but an inner one another net's pour holds, a plane, since
/// a track there cuts the plane and nobody routing would put it there.
/// The layer the route starts on stays allowed (the agent named it), and
/// the layers it may end on when it can end on no other (a through-hole
/// pad ends on every layer, so it doesn't count).
pub(crate) fn search_layers(pours: &[super::pour::PourInfo], ctx: &Ctx) -> Vec<bool> {
    let mut allowed = vec![true; ctx.n];
    match &ctx.search_layers {
        // The agent's word (ryueda 24.A): the layers named and the start's.
        Some(named) => {
            for (l, a) in allowed.iter_mut().enumerate() {
                *a = named.contains(&l) || l == ctx.layer;
            }
        }
        None => {
            for po in pours {
                let l = po.layer;
                if l > 0 && l + 1 < ctx.n && po.net != ctx.net && l != ctx.layer {
                    allowed[l] = false;
                }
            }
        }
    }
    let rule = |l: usize| ctx.rule_layers.as_ref().is_none_or(|(m, _)| m[l]);
    if !ctx.ends.iter().any(|&l| allowed[l]) {
        for &l in &ctx.ends {
            allowed[l] = true;
        }
    }
    // The net's own rule (ryueda 16.F) holds over everything: a layer it
    // leaves out is never searched, its end layers included.
    for (l, a) in allowed.iter_mut().enumerate() {
        *a = *a && rule(l);
    }
    allowed
}

/// The guide's routes for `ctx` at one lane pitch (design 1358): its
/// search over the board's kept check.
/// The layers a search of `ctx` may use, by short name (ryueda 24.A):
/// the answer's `searched.layers`.
fn searched_layers(session: &mut Session, ctx: &Ctx) -> Result<Vec<String>> {
    let check = session.board_check(&ctx.id)?;
    Ok(search_layers(&check.shapes.pours, ctx)
        .iter()
        .enumerate()
        .filter(|(_, a)| **a)
        .map(|(l, _)| CopperLayer::at(l, ctx.n).short())
        .collect())
}

pub(crate) fn guides_of(
    session: &mut Session,
    ctx: &Ctx,
    candidates: usize,
    pitch: i64,
    prior: Option<&ryu_route::search::Prior>,
) -> Result<(
    Vec<ryu_route::search::Guide>,
    ryu_route::search::Searched,
    ryu_route::search::Prior,
)> {
    let check = session.board_check(&ctx.id)?;
    // The router's own first-pass world (`build_over`'s `world_of(true)`),
    // courtyards included (ryueda 16.E): a guide threading a part the
    // router goes round is refused by its walk (ryueda 24.A).
    let world = RouteWorld::new(&check)
        .shoving(ctx.mode == Mode::Shove)
        .placing_vias(&ctx.via)
        .courtyards_for(true, &ctx.net);
    let guards = void_guards(&check, &ctx.net, &ctx.via);
    let seen = ryu_route::world::Overlay {
        base: &world,
        added: &guards,
    };
    let _stage = crate::profile::stage("route.search");
    let bounds = check
        .shapes
        .outline
        .bounds()
        .unwrap_or(ryu_board::geom::Rect::new(ctx.from, ctx.to));
    let s = ryu_route::search::Search {
        net: world.net_or_new(&ctx.net),
        from: ctx.from,
        to: ctx.to,
        layer: ctx.layer,
        ends: ctx.ends.clone(),
        allowed: search_layers(&check.shapes.pours, ctx),
        width: ctx.widths.clone(),
        via_diameter: ctx.via.diameter_nm,
        via_span: (!ctx.blind).then_some((0, ctx.n - 1)),
        pitch,
        shove: ctx.mode == Mode::Shove,
        bounds,
        candidates,
        corners: ctx.corners,
        posture: ctx.posture,
    };
    Ok(if ctx.by_net {
        let least = ryu_route::world::Lesser(&world);
        ryu_route::search::guides_after(&s, &seen, &least, prior)
    } else {
        ryu_route::search::guides_after(&s, &seen, &world, prior)
    })
}

/// How a reference guard names itself after its track's reference:
/// `<board>:track/<id>#reference/<layer>`.
pub(crate) const REFERENCE: &str = "#reference/";

/// Other nets' controlled references as obstacles to `net`'s vias
/// (ryueda 23.D, #1710): `controlled::void_guards`' boxes, blocking vias
/// only, so the search and the via legaliser offer no site that voids.
pub(crate) fn void_guards(
    check: &super::drc::BoardCheck,
    net: &str,
    via: &super::rules::ViaRule,
) -> Vec<ryu_route::world::Item<RouteKey>> {
    let board = &check.conn.built.board;
    super::controlled::void_guards(
        &check.shapes,
        &check.rules,
        net,
        via.diameter_nm,
        via.drill_nm,
    )
    .into_iter()
    .map(|(layer, r, track)| ryu_route::world::Item {
        key: RouteKey::Keepout(format!(
            "{board}:track/{track}{REFERENCE}{}",
            super::file::CopperLayer::at(layer, check.shapes.n()).short()
        )),
        net: None,
        layer,
        body: ryu_route::walk::box_body(r),
        fixed: true,
        blocks: ryu_route::world::Blocks::Vias,
    })
    .collect()
}

/// One try of `ctx` with `steps`: routed over the board's kept check,
/// its files made, and certified by DRC (kept when it passes); the
/// router's refusal or the certificate's otherwise.
pub(crate) fn attempt(
    session: &mut Session,
    ctx: &Ctx,
    steps: Vec<Step>,
    before: &Before,
) -> Result<Value> {
    let (w, ours, made, what) = build(session, ctx, steps)?;
    let ours = ctx.judged(ours);
    certify_refusing_voids(session, &ctx.id, &what, w, &ours, before)?;
    Ok(made)
}

/// `--prefer` as a route's ask gives it.
fn prefer_of(ask: &Value) -> Result<super::cmd::Prefer> {
    match field(ask, "prefer").and_then(Value::as_str) {
        None => Ok(super::cmd::Prefer::default()),
        Some(t) => super::cmd::Prefer::parse(t).map_err(|e| invalid(e, "prefer")),
    }
}

/// The most obstacles one after another whose sides are tried both ways.
const SIDES_MOST: usize = 3;

/// [`attempt`], choosing by lint between ways as short (ryueda 16.I): both
/// sides of an obstacle whose sides are as short, and a `near` via's
/// places as near. Those DRC refuses are dropped; what is left with the
/// fewest lint points is taken, the first via place when they are the
/// same, and two sides with the same are still ambiguous. A side that is
/// shorter, and a via place that is nearer, are taken without asking.
fn attempt_best(
    session: &mut Session,
    ctx: &Ctx,
    steps: Vec<Step>,
    before: &Before,
    prefer: super::cmd::Prefer,
) -> Result<Value> {
    struct Tried {
        built: Built,
        sides: Vec<bool>,
        /// The place its via was moved to.
        moved: bool,
    }
    if prefer == super::cmd::Prefer::Nearest {
        return attempt(session, ctx, steps, before);
    }
    let mut ambiguous: Option<Error> = None;
    let mut failed: Option<Error> = None;
    let mut tries = vec![(ctx.clone(), steps, false)];
    let mut done: Vec<Tried> = Vec::new();
    while let Some((c, steps, moved)) = tries.pop() {
        match build_over(session, &c, steps.clone(), &[], &Taken::default()) {
            Ok(built) => {
                if let (Some((k, places)), false) = (&built.ties, moved) {
                    for at in places.iter().rev() {
                        let mut steps = steps.clone();
                        if let Step::Via { at: a, near, .. } = &mut steps[*k] {
                            (*a, *near) = (*at, false);
                        }
                        tries.push((c.clone(), steps, true));
                    }
                }
                done.push(Tried {
                    built,
                    sides: c.sides,
                    moved,
                });
            }
            Err(e) if e.code == Code::RouteAmbiguous && !e.details["sides"].is_null() => {
                if c.sides.len() < SIDES_MOST {
                    for side in [false, true] {
                        let mut c = c.clone();
                        c.sides.push(side);
                        tries.push((c, steps.clone(), moved));
                    }
                }
                ambiguous.get_or_insert(e);
            }
            Err(e) => _ = failed.get_or_insert(e),
        }
    }
    if done.is_empty() {
        return Err(ambiguous.or(failed).expect("each try is built or refused"));
    }
    if done.len() == 1 && ambiguous.is_none() {
        let b = done.remove(0).built;
        certify_refusing_voids(session, &ctx.id, &b.what, b.w, &b.ours, before)?;
        return Ok(b.made);
    }
    // Each as DRC and lint judge it, in order.
    let old = before.clone().unwrap_or_default();
    let points = {
        let p = session.project();
        super::lint::Points::of(p, &p.boards[&ctx.id])
    };
    let mut judged: Vec<(i64, usize)> = Vec::new();
    for (i, t) in done.iter().enumerate() {
        let (ok, n) = as_if_nested(session, &ctx.id, t.built.w.clone(), |p, after| {
            let ok = added_errors(&old, &after.findings, &t.built.ours).is_empty();
            points.on(p, &p.boards[&ctx.id], after).map(|n| (ok, n))
        })??;
        if ok {
            judged.push((n, i));
        }
    }
    let Some(&(least, best)) = judged.iter().min() else {
        // None passes: refused as the first is.
        if let Some(e) = ambiguous {
            return Err(e);
        }
        let b = done.remove(0).built;
        certify_refusing_voids(session, &ctx.id, &b.what, b.w, &b.ours, before)?;
        return Ok(b.made);
    };
    let other = judged
        .iter()
        .filter(|(_, i)| done[*i].sides != done[best].sides)
        .min()
        .copied();
    if let (Some(e), Some((n, _))) = (ambiguous.as_ref(), other)
        && n == least
    {
        return Err(e.clone());
    }
    // Why it isn't what the first try would have been.
    let why = if ambiguous.is_some() {
        Some(match other {
            Some((n, i)) => json!({"by": "lint", "points": least,
                "instead_of": {"points": n, "tracks": done[i].built.made["tracks"]}}),
            None => json!({"by": "drc", "points": least}),
        })
    } else if done[best].moved {
        Some(match judged.iter().find(|(_, i)| !done[*i].moved) {
            Some((n, _)) => json!({"by": "lint", "points": least, "instead_of": {
                "points": n, "at": done[0].built.made["vias"].as_array()
                    .map(|v| v.iter().map(|v| v["via"]["at"].clone()).collect::<Vec<_>>())}}),
            None => json!({"by": "drc", "points": least}),
        })
    } else {
        None
    };
    let mut b = done.swap_remove(best).built;
    certify_refusing_voids(session, &ctx.id, &b.what, b.w, &b.ours, before)?;
    if let Some(why) = why {
        b.made["preferred"] = why;
    }
    Ok(b.made)
}

/// A write's own reference voids refused (ryueda 23.D, #1710): route and
/// fanout refuse them in the certificate ([`certify_refusing_voids`]),
/// judged on the check it builds anyway, as `board pair` does. `voided`
/// is [`self_voids`]' answer; none, no refusal.
pub(crate) fn void_refusal(
    voided: &[super::drc::Finding],
    ours: &BTreeSet<String>,
) -> Option<Error> {
    let first = voided.first()?;
    let mut vias: Vec<String> = voided
        .iter()
        .flat_map(caused_by)
        .filter(|r| ours.contains(r))
        .collect();
    vias.sort();
    vias.dedup();
    let by = vias.first().cloned().unwrap_or_default();
    Some(
        Error::new(
            Code::RouteBlocked,
            format!("the write's via {by} voids another net's reference: {}", first.message),
        )
        .with("by", by.as_str())
        .with("vias", &vias)
        .with("findings", voided)
        .with(
            "fix",
            "move the via off the reference under that track (--via elsewhere, or a waypoint that keeps the route on its side), or change layer where no controlled track runs above",
        ),
    )
}

/// A try's files, its references and its answer's part, without writing.
pub(crate) fn build(
    session: &mut Session,
    ctx: &Ctx,
    steps: Vec<Step>,
) -> Result<(Writes, BTreeSet<String>, Value, String)> {
    let b = build_over(session, ctx, steps, &[], &Taken::default())?;
    Ok((b.w, b.ours, b.made, b.what))
}

/// IDs a try may not take besides the board's own: those earlier tries
/// of one request will write (ryueda 17.C's fanout).
#[derive(Clone, Debug, Default)]
pub(crate) struct Taken {
    pub(crate) tracks: BTreeSet<String>,
    pub(crate) vias: BTreeSet<String>,
}

/// A try built (ryueda 17.C): its files, references and answer's part,
/// and its copper as the router sees copper, so a later try of the same
/// request routes round it.
pub(crate) struct Built {
    pub(crate) w: Writes,
    pub(crate) ours: BTreeSet<String>,
    pub(crate) made: Value,
    pub(crate) what: String,
    /// Each track on its layer, each via's disc and drill on its span.
    pub(crate) items: Vec<ryu_route::world::Item<RouteKey>>,
    pub(crate) taken: Taken,
    /// Its first via with places as near as the one it took: the step,
    /// and those places (ryueda 16.I).
    pub(crate) ties: Option<(usize, Vec<Point>)>,
}

/// [`build`] over the board's kept check with `added` (earlier tries'
/// copper) seen as fixed obstacles, never taking an ID in `taken`.
pub(crate) fn build_over(
    session: &mut Session,
    ctx: &Ctx,
    steps: Vec<Step>,
    added: &[ryu_route::world::Item<RouteKey>],
    taken: &Taken,
) -> Result<Built> {
    let id = &ctx.id;
    let n = ctx.n;
    let net = &ctx.net;
    let check = session.board_check(id)?;
    let p = session.project();
    let b = &p.boards[id];
    let via = ctx.via;
    let world_stage = crate::profile::stage("route.world");
    // The first pass goes round the courtyards of parts under `warn`
    // too (ryueda 16.E); only when one of them blocks it does a second
    // pass, without them, cross a part, and the answer says so.
    let world_of = |soft: bool| {
        RouteWorld::new(&check)
            .shoving(ctx.mode == Mode::Shove)
            .placing_vias(&via)
            .courtyards_for(soft, net)
    };
    // ryueda 23.D: other nets' references block this net's vias.
    let mut seen = void_guards(&check, net, &via);
    seen.extend_from_slice(added);
    let base = world_of(true);
    drop(world_stage);
    let route_stage = crate::profile::stage("route.route");
    let rnet = base.net_or_new(net);
    // ryueda 23.D (#1764): a via the legaliser places goes clear of silk
    // when one of its nearest sites is; only asked when a step needs it.
    let via_prefer = steps
        .iter()
        .any(|s| matches!(s, Step::Via { near: true, .. }))
        .then(|| {
            let guard = std::sync::Arc::new(super::silkguard::SilkGuard::new(
                &check.shapes,
                &check.rules,
                net,
            ));
            let d = via.diameter_nm;
            ryu_route::route::Prefer(std::sync::Arc::new(move |q, lo, hi| {
                guard.under(q, d, (lo, hi)).is_none()
            }))
        });
    let ask = Ask {
        net: rnet,
        from: ctx.from,
        to: ctx.to,
        layer: ctx.layer,
        steps,
        corners: ctx.corners,
        posture: ctx.posture,
        radius: ctx.radius,
        width: ctx.widths.clone(),
        via_diameter: via.diameter_nm,
        grid: ROUTING_GRID_NM,
        via_search: VIA_SEARCH_NM,
        detour_factor: DETOUR_FACTOR,
        mode: ctx.mode,
        caps: Caps::DEFAULT,
        via_prefer,
        sides: ctx.sides.clone(),
    };
    // ryueda 16.F: the net's neck rule, which the router may neck by
    // where its full width is refused.
    let neck = {
        let mut s = check.rules.subject_net(Some(net));
        s.kind = Some(crate::query::Kind::Track);
        check.rules.neck_of(&s).map(|(r, _)| ryu_route::neck::Neck {
            width: r.width_min_nm,
            length_max: r.length_max_nm,
        })
    };
    let go = |w: &RouteWorld| {
        let world = ryu_route::world::Overlay {
            base: w,
            added: &seen,
        };
        ryu_route::neck::route_necked(&ask, neck, &world, w).map_err(Box::new)
    };
    let (base, routed, crossed) = two_pass(base, || world_of(false), go, rnet)?;
    drop(route_stage);
    let ties = via_ties(&ask, &routed, &base, &seen);
    // The files.
    let taken_t: BTreeSet<String> = b.tracks.keys().map(ToString::to_string).collect();
    let taken_v: BTreeSet<String> = b.vias.keys().map(ToString::to_string).collect();
    let prefix = ctx.prefix.as_deref();
    let mut w = Writes::default();
    let (mut tracks, mut vias, mut ours) = (Vec::new(), Vec::new(), BTreeSet::new());
    let mut items = Vec::new();
    let mut lengths = serde_json::Map::new();
    let mut made_t: BTreeSet<String> = BTreeSet::new();
    // Written runs numbered without gaps (ryueda 8.D): `<id>-0`, `-1` … in
    // the answer's order, so a fixture can pin a route's answer.
    for (k, run) in routed.runs.iter().filter(|r| !r.ops.is_empty()).enumerate() {
        let asked = prefix.map(|p| format!("{p}-{k}"));
        let tid = new_id(asked.as_deref(), "track", |s| {
            taken_t.contains(s) || made_t.contains(s) || taken.tracks.contains(s)
        })?;
        made_t.insert(tid.to_string());
        let lname = CopperLayer::at(run.layer, n);
        let t = track_file(net, lname, run.width, run.start, &run.ops, false);
        let len = ryu_route::length::edges(&run.edges);
        let e = lengths.entry(lname.short()).or_insert(json!(0));
        *e = json!(e.as_i64().unwrap_or(0) + len);
        w.put(route_path(id, TRACKS, &tid), &t, TRACK_KIND);
        ours.insert(format!("{id}:track/{tid}"));
        items.push(fixed(
            Key::Track(tid.to_string()),
            rnet,
            run.layer,
            ryu_route::world::stroke_body(&run.edges, run.width),
        ));
        tracks.push(json!({"id": tid, "reference": format!("{id}:track/{tid}"), "track": super::file::value(&t, TRACK_KIND), "length_nm": len}));
    }
    let mut made_v: BTreeSet<String> = BTreeSet::new();
    for (k, (at, lo, hi)) in routed.vias.iter().enumerate() {
        let asked = prefix.map(|p| format!("{p}-v{k}"));
        let vid = new_id(asked.as_deref(), "via", |s| {
            taken_v.contains(s) || made_v.contains(s) || taken.vias.contains(s)
        })?;
        made_v.insert(vid.to_string());
        let through = (*lo, *hi) == (0, n - 1);
        let v = Via {
            backdrill: None,
            layers: Default::default(),
            unused: Default::default(),
            net: net.clone(),
            at: [at.x, at.y],
            drill_nm: via.drill_nm,
            diameter_nm: via.diameter_nm,
            from: (!through).then(|| CopperLayer::at(*lo, n)),
            to: (!through).then(|| CopperLayer::at(*hi, n)),
            locked: false,
        };
        w.put(route_path(id, VIAS, &vid), &v, VIA_KIND);
        ours.insert(format!("{id}:via/{vid}"));
        for l in *lo..=*hi {
            let disc = ryu_copper::measure::Body::stroke(*at, *at, via.diameter_nm);
            let drill = ryu_copper::measure::Body::stroke(*at, *at, via.drill_nm);
            items.push(fixed(Key::Via(vid.to_string(), l as u8), rnet, l, disc));
            items.push(fixed(Key::ViaDrill(vid.to_string()), rnet, l, drill));
        }
        vias.push(json!({"id": vid, "reference": format!("{id}:via/{vid}"), "via": super::file::value(&v, VIA_KIND)}));
    }
    let shoved = shoved_writes(b, id, &routed.shoved, &mut w, &mut ours)?;
    drop(base);
    // Nothing may hold the board's check when a write updates it: the
    // kept copper is edited in place only when it is the sole holder,
    // and a held one costs a rebuild (every pour refilled).
    drop(check);
    let mut made = json!({"tracks": tracks, "vias": vias, "length_nm": lengths});
    if !shoved.is_empty() {
        made["shoved"] = json!(shoved);
    }
    if crossed {
        made["crossed_parts"] = json!(true);
    }
    Ok(Built {
        w,
        ours,
        made,
        what: format!("board {id} route {net}"),
        items,
        taken: Taken {
            tracks: made_t,
            vias: made_v,
        },
        ties,
    })
}

/// The first `near` via's other legal places as near as the one it took,
/// and as clear of silk where that one is: its step and them.
fn via_ties(
    ask: &Ask,
    routed: &ryu_route::route::Routed<RouteKey>,
    base: &RouteWorld,
    seen: &[ryu_route::world::Item<RouteKey>],
) -> Option<(usize, Vec<Point>)> {
    let mut vias = routed.vias.iter();
    for (k, step) in ask.steps.iter().enumerate() {
        let Step::Via { at, near, .. } = step else {
            continue;
        };
        let &(taken, lo, hi) = vias.next()?;
        if !near || taken == *at {
            continue;
        }
        let d2 = |p: Point| {
            let (dx, dy) = (i128::from(p.x - at.x), i128::from(p.y - at.y));
            dx * dx + dy * dy
        };
        let span: Vec<usize> = (lo..=hi).collect();
        let world = ryu_route::world::Overlay { base, added: seen };
        let (sites, _) = ryu_route::via::via_sites(
            *at,
            ask.grid,
            ask.via_search,
            ask.via_diameter,
            &span,
            ask.net,
            &world,
            base,
            ryu_route::via::VIA_PREFER_SITES,
            &|_| true,
        );
        let clear = |p: Point| ask.via_prefer.as_ref().is_none_or(|f| (f.0)(p, lo, hi));
        let as_clear = clear(taken);
        let ties: Vec<Point> = (sites.into_iter())
            .filter(|p| *p != taken && d2(*p) == d2(taken) && clear(*p) == as_clear)
            .take(super::cmd::Prefer::MOST - 1)
            .collect();
        if !ties.is_empty() {
            return Some((k, ties));
        }
    }
    None
}

/// A route in `first`, the world with every courtyard it keeps out;
/// when that refuses it and the board has a part under `warn`, again in
/// `second`, without those parts' courtyards (ryueda 16.E). Answers the
/// world it was made in and whether it crosses a part under `warn`, or
/// the first refusal.
pub(crate) fn two_pass<'a>(
    first: RouteWorld<'a>,
    second: impl FnOnce() -> RouteWorld<'a>,
    go: impl Fn(
        &RouteWorld<'a>,
    ) -> std::result::Result<ryu_route::route::Routed<RouteKey>, Box<Refusal<RouteKey>>>,
    net: u32,
) -> Result<(RouteWorld<'a>, ryu_route::route::Routed<RouteKey>, bool)> {
    match go(&first) {
        Ok(r) => Ok((first, r, false)),
        Err(r) if first.has_soft_courtyards() => {
            let hard = second();
            match go(&hard) {
                Ok(routed) => {
                    let crossed = hard.crosses_soft(&routed, net);
                    Ok((hard, routed, crossed))
                }
                Err(_) => Err(refusal(&first, *r)),
            }
        }
        Err(r) => Err(refusal(&first, *r)),
    }
}

/// A fixed obstacle of the router's: copper another try wrote.
fn fixed(
    key: Key,
    net: u32,
    layer: usize,
    body: ryu_copper::measure::Body,
) -> ryu_route::world::Item<RouteKey> {
    ryu_route::world::Item {
        key: RouteKey::Copper(key),
        net: Some(net),
        layer,
        body,
        fixed: true,
        blocks: ryu_route::world::Blocks::All,
    }
}

/// Findings a route, pair, tune, drag or via move doesn't settle by
/// itself (design 1036: "pairs and length rules aren't legality"): they
/// show in the answer's delta, and the agent tunes.
pub(crate) const NOT_LEGALITY: [Code; 10] = [
    Code::NetOpen,
    Code::CopperDangling,
    Code::DrcLength,
    // ryueda 16.F: a delay is a length by another measure.
    Code::DrcDelay,
    Code::DrcPairSkew,
    Code::DrcPairUncoupled,
    Code::DrcPairGap,
    Code::DrcImpedance,
    Code::DrcReferenceVoid,
    Code::DrcReferenceSplit,
    // Not `drc_under_part` (ryueda 16.E, #1976 review): under `warn` it
    // is a warning, never legality, and the router crosses such a part
    // only when nothing goes round, and says so; under `forbid` it is an
    // error a write is refused for.
];

/// What a pair's own rules find, never legality: a straight way out of
/// its pads that adds one isn't taken.
const PAIR_ERRORS: [Code; 3] = [Code::DrcPairGap, Code::DrcPairUncoupled, Code::DrcPairSkew];

/// Connectivity errors a write causes by joining copper: refused when
/// new, whatever they name (ryueda 8.D).
pub(crate) const JOINS: [Code; 2] = [Code::NetShort, Code::NetClaimMismatch];

/// The errors a write adds: errors not there before, naming what it
/// wrote; or copper joined to another net's, whose finding names the
/// other net's items, never the via that joined them (ryueda 8.D). A
/// joining error is new only if it joins nets (and netless pads) no
/// earlier finding of its code joined: its ID hashes its references,
/// which grow with any copper the shorted island gains (ryueda 11.F,
/// round gate-altium-1: an existing net_short refused a route).
pub(crate) fn added_errors<B: std::borrow::Borrow<super::drc::Finding>>(
    before: &[B],
    after: &[super::drc::Finding],
    ours: &BTreeSet<String>,
) -> Vec<super::drc::Finding> {
    new_errors(before, after)
        .into_iter()
        .filter(|f| {
            f.refs.iter().chain(&caused_by(f)).any(|r| ours.contains(r)) || JOINS.contains(&f.code)
        })
        .cloned()
        .collect()
}

/// The legality errors in `after` that `before` didn't have, whatever
/// they name: errors outside [`NOT_LEGALITY`] with new IDs, a joining
/// error only when it joins nets no earlier one of its code joined
/// (the request guard's, ryueda 15.A, and the certificate's before it
/// narrows them to what was written).
pub(crate) fn new_errors<'a, B: std::borrow::Borrow<super::drc::Finding>>(
    before: &[B],
    after: &'a [super::drc::Finding],
) -> Vec<&'a super::drc::Finding> {
    let old: BTreeSet<&str> = before.iter().map(|f| f.borrow().id.as_str()).collect();
    let joined_before: BTreeSet<(String, BTreeSet<String>)> =
        before.iter().filter_map(|f| joined(f.borrow())).collect();
    after
        .iter()
        .filter(|f| f.is_error() && !NOT_LEGALITY.contains(&f.code) && !old.contains(f.id.as_str()))
        .filter(|f| joined(f).is_none_or(|k| !joined_before.contains(&k)))
        .collect()
}

/// The reference voids `w`'s own vias would make (ryueda 17.D's round 2),
/// nothing kept: new `drc_reference_void`s whose `details.by` names one
/// of `ours`. `board pair`, `route` and `fanout` refuse them (ryueda
/// 23.D); the certificate itself still excuses every reference void
/// (ryueda 8.C), so `via add` and `place` only answer them.
pub(crate) fn self_voids(
    session: &mut Session,
    id: &Id,
    w: Writes,
    ours: &BTreeSet<String>,
    before: &Before,
) -> Result<Vec<super::drc::Finding>> {
    as_if(session, id, w, |after| {
        voids_of(&after.findings, ours, before)
    })
}

/// The new `drc_reference_void`s among `after` whose `details.by` names
/// one of `ours`: [`self_voids`]' rule on a check already built.
pub(crate) fn voids_of(
    after: &[super::drc::Finding],
    ours: &BTreeSet<String>,
    before: &Before,
) -> Vec<super::drc::Finding> {
    let old: BTreeSet<&str> = before
        .iter()
        .flat_map(|b| b.iter())
        .map(|f| f.id.as_str())
        .collect();
    after
        .iter()
        .filter(|f| {
            f.code == Code::DrcReferenceVoid
                && !old.contains(f.id.as_str())
                && caused_by(f).iter().any(|r| ours.contains(r))
        })
        .cloned()
        .collect()
}

/// What a finding says made it besides its references (ryueda 17.D's
/// round): a reference void's `details.by`, the vias whose holes cut the
/// plane under the track.
pub(crate) fn caused_by(f: &super::drc::Finding) -> Vec<String> {
    f.details["by"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r.as_str().map(str::to_owned))
        .collect()
}

/// A joining error's code and what it joins: its nets' names and its
/// netless pads.
fn joined(f: &super::drc::Finding) -> Option<(String, BTreeSet<String>)> {
    if !JOINS.contains(&f.code) {
        return None;
    }
    let mut what = BTreeSet::new();
    for key in ["nets", "netless"] {
        for v in f.details[key].as_array().into_iter().flatten() {
            if let Some(n) = v.as_str().or_else(|| v["net"].as_str()) {
                what.insert(n.to_owned());
            }
        }
    }
    Some((json!(f.code).as_str().unwrap_or_default().to_owned(), what))
}

/// The certificate (ryueda 8.A, shared in 8.B): the would-be write
/// judged by DRC in a dry run; refused with `route_blocked` and DRC's
/// findings when it adds an error naming anything written, else kept as
/// the write. The caller has dropped every hold on the board's check.
pub(crate) fn certify(
    session: &mut Session,
    id: &Id,
    what: &str,
    w: Writes,
    ours: &BTreeSet<String>,
    before: &Before,
) -> Result<()> {
    certified(session, id, what, w, ours, before, false, &[])
}

/// [`certify`], refusing too a pair's own errors ([`PAIR_ERRORS`]) that
/// the write adds: a pair laid straight out of its pads, which has a way
/// without (ryueda 27.D, #2001).
pub(crate) fn certify_refusing_pair_errors(
    session: &mut Session,
    id: &Id,
    what: &str,
    w: Writes,
    ours: &BTreeSet<String>,
    before: &Before,
) -> Result<()> {
    certified(session, id, what, w, ours, before, false, &PAIR_ERRORS)
}

/// [`certify`], refusing first the reference voids the write's own vias
/// make (ryueda 23.D, #1710: `route` and `fanout`), judged on the same
/// check: one board check a try, not two.
pub(crate) fn certify_refusing_voids(
    session: &mut Session,
    id: &Id,
    what: &str,
    w: Writes,
    ours: &BTreeSet<String>,
    before: &Before,
) -> Result<()> {
    let voids = ours.iter().any(|r| r.contains(":via/"));
    certified(session, id, what, w, ours, before, voids, &[])
}

#[expect(clippy::too_many_arguments)]
fn certified(
    session: &mut Session,
    id: &Id,
    what: &str,
    w: Writes,
    ours: &BTreeSet<String>,
    before: &Before,
    voids: bool,
    also: &[Code],
) -> Result<()> {
    // The certificate: the would-be write judged by DRC itself.
    // Within a request staged dry (every write is, ryueda 15.A), the
    // certificate is a dry run of its own inside it, so a refused write
    // leaves nothing staged for a later candidate to keep.
    let was_dry = session.is_dry();
    let outer = if was_dry {
        Some(session.nest_dry())
    } else {
        session.begin_dry();
        None
    };
    let certify = crate::profile::stage("route.certify");
    let judged = commit(session, what, w);
    // The errors of `also` among `found` that weren't there before, in
    // `also`'s order: named before any other fault, so an attempt says the
    // same whether or not the whole check was run on it.
    let old = before.as_deref().unwrap_or(&[]);
    let also_in = |found: &[super::drc::Finding]| -> Vec<super::drc::Finding> {
        let mut v: Vec<_> = (found.iter())
            .filter(|f| f.is_error() && also.contains(&f.code))
            .filter(|f| !old.iter().any(|o| o.id == f.id))
            .cloned()
            .collect();
        v.sort_by_key(|f| (also.iter().position(|c| *c == f.code), f.refs.clone()));
        v
    };
    // The pair rule alone first: where it refuses, the whole check would,
    // and this one is a small part of its time (ryueda 27.D).
    let early = match (&judged, also.is_empty()) {
        (Ok(()), false) => session
            .board_pair_findings(id)
            .ok()
            .flatten()
            .map(|f| also_in(&f))
            .filter(|v| !v.is_empty()),
        _ => None,
    };
    if early.is_some() {
        drop(crate::profile::stage("route.refused_early"));
    }
    let judged = match (&early, judged) {
        // A debug build holds it to the whole check.
        (Some(_), Ok(())) if !cfg!(debug_assertions) => Ok(None),
        (_, j) => {
            let _whole = crate::profile::stage("route.whole_check");
            j.and_then(|()| session.board_check(id)).map(Some)
        }
    };
    drop(certify);
    let (voided, violations): (Option<Error>, Vec<super::drc::Finding>) = match (&judged, &early) {
        (Ok(None), Some(v)) => (None, v.clone()),
        (Ok(Some(after)), _) => (
            voids
                .then(|| void_refusal(&voids_of(&after.findings, ours, before), ours))
                .flatten(),
            {
                let mut errors = also_in(&after.findings);
                debug_assert!(
                    (early.iter()).all(
                        |v| v.first().map(|f| &f.message) == errors.first().map(|f| &f.message)
                    ),
                    "the pair rule alone says {early:?}, the whole check {errors:?}"
                );
                errors.extend(added_errors(old, &after.findings, ours));
                errors
            },
        ),
        _ => (None, Vec::new()),
    };
    // Refused: the session as it was. Certified: the dry run is the write
    // (below), its checked state kept rather than built again.
    let refused = judged.is_err() || voided.is_some() || !violations.is_empty();
    match outer {
        Some(o) => session.unnest_dry(o, !refused),
        None if refused => session.end_dry(),
        None => {}
    }
    judged?;
    if let Some(e) = voided {
        return Err(e);
    }
    if let Some(first) = violations.first() {
        let by = first
            .refs
            .iter()
            .find(|r| !ours.contains(*r))
            .cloned()
            .unwrap_or_default();
        return Err(Error::new(
            Code::RouteBlocked,
            format!("DRC refuses the route: {}", first.message),
        )
        .with("by", by)
        .with("findings", &violations)
        .with(
            "fix",
            width_fix_of(&json!(violations)).unwrap_or_else(|| {
                "give a waypoint (--through) round it, or another layer by a via".to_owned()
            }),
        ));
    }
    if !was_dry {
        let _s = crate::profile::stage("route.commit");
        crate::write::keep(session)?;
    }
    Ok(())
}

/// The mode `--mode` asks for: shove by default (ryueda 8.B).
pub(crate) fn mode(ask: &Value) -> Result<Mode> {
    match field(ask, "mode")
        .and_then(Value::as_str)
        .unwrap_or("shove")
    {
        "shove" => Ok(Mode::Shove),
        "walkaround" => Ok(Mode::Walkaround),
        "strict" => Ok(Mode::Strict),
        m => Err(invalid(
            format!("--mode is shove, walkaround or strict, not {m}"),
            "mode",
        )),
    }
}

/// A track's file from a run's start and steps: `points` when every
/// step is a line, else a `path`.
pub(crate) fn track_file(
    net: &str,
    layer: CopperLayer,
    width: i64,
    start: Point,
    ops: &[ryu_route::corner::Op],
    locked: bool,
) -> Track {
    let mut t = Track::straight(net.to_owned(), layer, width, Vec::new());
    t.locked = locked;
    if ops
        .iter()
        .all(|o| matches!(o, ryu_route::corner::Op::Line(_)))
    {
        t.points = std::iter::once([start.x, start.y])
            .chain(ops.iter().map(|o| match o {
                ryu_route::corner::Op::Line(p) | ryu_route::corner::Op::Arc { to: p, .. } => {
                    [p.x, p.y]
                }
            }))
            .collect();
    } else {
        t.path = Some(Contour {
            start: [start.x, start.y],
            edges: ops
                .iter()
                .map(|o| match *o {
                    ryu_route::corner::Op::Line(p) => Op::Line { to: [p.x, p.y] },
                    ryu_route::corner::Op::Arc { mid, to } => Op::Arc {
                        mid: [mid.x, mid.y],
                        to: [to.x, to.y],
                    },
                })
                .collect(),
        });
    }
    t
}

/// The files of objects a shove moved, their references (into `ours`),
/// and the answer's `shoved` entries (`reference`, `was`, `now`).
pub(crate) fn shoved_writes(
    b: &super::load::BoardFiles,
    id: &Id,
    moved: &[(Movable<RouteKey>, Movable<RouteKey>)],
    w: &mut Writes,
    ours: &mut BTreeSet<String>,
) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    for (_, now) in moved {
        match now {
            Movable::Track {
                key: RouteKey::Copper(Key::Track(tid)),
                pts,
                radius,
                ..
            } => {
                let tid = Id::parse(tid, "track")?;
                let Some(Ok(was)) = b.tracks.get(&tid).map(|l| l.item.as_ref()) else {
                    continue;
                };
                let ops = if *radius > 0 {
                    ryu_route::corner::rounded_ops(pts, *radius)
                } else {
                    ryu_route::corner::lines(pts)
                };
                let t = track_file(&was.net, was.layer, was.width_nm, pts[0], &ops, false);
                w.put(route_path(id, TRACKS, &tid), &t, TRACK_KIND);
                let r = format!("{id}:track/{tid}");
                ours.insert(r.clone());
                out.push(json!({"reference": r, "was": super::file::value(was, TRACK_KIND), "now": super::file::value(&t, TRACK_KIND)}));
            }
            Movable::Via {
                key: RouteKey::Copper(Key::ViaDrill(vid)),
                at,
                ..
            } => {
                let vid = Id::parse(vid, "via")?;
                let Some(Ok(was)) = b.vias.get(&vid).map(|l| l.item.as_ref()) else {
                    continue;
                };
                let mut v = was.clone();
                v.at = [at.x, at.y];
                w.put(route_path(id, VIAS, &vid), &v, VIA_KIND);
                let r = format!("{id}:via/{vid}");
                ours.insert(r.clone());
                out.push(json!({"reference": r, "was": super::file::value(was, VIA_KIND), "now": super::file::value(&v, VIA_KIND)}));
            }
            _ => {}
        }
    }
    Ok(out)
}

/// `board track drag`: segment `--segment K` of a track moved across
/// itself by `--by DX,DY` (or to pass through `--to X,Y`), its neighbours
/// rejoined, and other nets' copper shoved (ryueda 8.B). Legal or refused.
pub fn drag(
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
    let tid = field(ask, "track")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("give the track", "track"))?;
    let tid = Id::parse(tid, "track")?;
    let Some(Ok(file)) = b.tracks.get(&tid).map(|l| l.item.as_ref()) else {
        return Err(
            Error::new(Code::NotFound, format!("board {id} has no track {tid}"))
                .with("track", tid.as_str()),
        );
    };
    if file.locked {
        return Err(invalid(
            format!("track {tid} is locked; `ryueda board track edit {id} {tid} --unlock` first"),
            "track",
        ));
    }
    let k = field(ask, "segment").and_then(Value::as_u64).unwrap_or(0) as usize;
    let mode = mode(ask)?;
    let world = RouteWorld::new(&check).shoving(true);
    let key = RouteKey::Copper(Key::Track(tid.to_string()));
    let was = world.movable(&key).ok_or_else(|| {
        invalid(
            format!("track {tid}'s arcs aren't tangent corners: it can't be dragged"),
            "track",
        )
    })?;
    let Movable::Track { pts, .. } = &was else {
        unreachable!("a track's movable is a track")
    };
    let from = pts[k.min(pts.len() - 1)];
    let d = match (field(ask, "by"), field(ask, "to")) {
        (Some(by), None) => {
            let v = coord::point(by, unit)?;
            (v[0], v[1])
        }
        (None, Some(to)) => {
            let v = coord::point(to, unit)?;
            (v[0] - from.x, v[1] - from.y)
        }
        _ => return Err(invalid("give --by DX,DY or --to X,Y", "by")),
    };
    let moved = ryu_route::drag::drag(pts, k, d).ok_or_else(|| {
        invalid(
            format!(
                "track {tid} has {} segments, numbered from 0",
                pts.len() - 1
            ),
            "segment",
        )
    })?;
    if moved == *pts {
        return Err(invalid(
            format!("the drag moves track {tid}'s segment {k} nowhere: give a distance across it"),
            "by",
        ));
    }
    let mut now = was.clone();
    if let Movable::Track { pts, .. } = &mut now {
        *pts = moved;
    }
    let mut trial = ryu_route::trial::Trial::new(&world);
    trial.moveto(&was, now.clone());
    let placed = ryu_route::shove::pushers_of(&now);
    let walked = if mode == Mode::Shove {
        ryu_route::shove::shove(placed, &mut trial, &world, Caps::DEFAULT)
    } else {
        ryu_route::shove::clear(&placed, &trial, &world)
    };
    walked.map_err(|r| refusal(&world, r))?;
    let mut w = Writes::default();
    let mut ours = BTreeSet::new();
    let mut shoved = shoved_writes(b, &id, &trial.moved(), &mut w, &mut ours)?;
    // The dragged track is answered as `track`, the rest as `shoved`.
    let mine = format!("{id}:track/{tid}");
    let track = match shoved.iter().position(|s| s["reference"] == json!(mine)) {
        Some(i) => shoved.remove(i),
        None => return Err(invalid("the drag moves nothing", "by")),
    };
    drop(trial);
    drop(world);
    drop(check);
    certify(
        session,
        &id,
        &format!("board {id} track drag {tid}"),
        w,
        &ours,
        &before,
    )?;
    let mut made = json!({"track": track});
    if !shoved.is_empty() {
        made["shoved"] = json!(shoved);
    }
    Ok(answer(session, &id, made, before))
}

/// `board via move`: a via moved to `--to X,Y`, its tracks' last legs
/// following, and other nets' copper shoved (ryueda 8.B).
pub fn via_move(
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
    let vid = field(ask, "via")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("give the via", "via"))?;
    let vid = Id::parse(vid, "via")?;
    let Some(Ok(file)) = b.vias.get(&vid).map(|l| l.item.as_ref()) else {
        return Err(
            Error::new(Code::NotFound, format!("board {id} has no via {vid}"))
                .with("via", vid.as_str()),
        );
    };
    if file.locked {
        return Err(invalid(
            format!("via {vid} is locked; `ryueda board via edit {id} {vid} --unlock` first"),
            "via",
        ));
    }
    let to = pt(coord::point(
        field(ask, "to").ok_or_else(|| invalid("give --to X,Y", "to"))?,
        unit,
    )?);
    let mode = mode(ask)?;
    let world = RouteWorld::new(&check).shoving(true);
    let key = RouteKey::Copper(Key::ViaDrill(vid.to_string()));
    let was = world.movable(&key).ok_or_else(|| {
        invalid(
            format!("via {vid} has a locked track ending on it; unlock the track first"),
            "via",
        )
    })?;
    if was.ends() == [to] {
        return Err(invalid(
            format!("via {vid} is at {},{} already", to.x, to.y),
            "to",
        ));
    }
    let mut now = was.clone();
    if let Movable::Via { at, .. } = &mut now {
        *at = to;
    }
    let mut trial = ryu_route::trial::Trial::new(&world);
    let group = ryu_route::shove::move_with(&mut trial, &was, now);
    let placed: Vec<_> = group
        .iter()
        .flat_map(ryu_route::shove::pushers_of)
        .collect();
    let walked = if mode == Mode::Shove {
        ryu_route::shove::shove(placed, &mut trial, &world, Caps::DEFAULT)
    } else {
        ryu_route::shove::clear(&placed, &trial, &world)
    };
    walked.map_err(|r| refusal(&world, r))?;
    let mut w = Writes::default();
    let mut ours = BTreeSet::new();
    let mut shoved = shoved_writes(b, &id, &trial.moved(), &mut w, &mut ours)?;
    let mine = format!("{id}:via/{vid}");
    let via = match shoved.iter().position(|s| s["reference"] == json!(mine)) {
        Some(i) => shoved.remove(i),
        None => return Err(invalid("the via is already there", "to")),
    };
    drop(trial);
    drop(world);
    drop(check);
    certify(
        session,
        &id,
        &format!("board {id} via move {vid}"),
        w,
        &ours,
        &before,
    )?;
    let mut made = json!({"via": via});
    if !shoved.is_empty() {
        made["shoved"] = json!(shoved);
    }
    Ok(answer(session, &id, made, before))
}

#[cfg(test)]
mod added_tests {
    use super::*;
    use crate::board::drc::finding;
    use crate::fault::Severity;

    fn short(refs: &[&str], nets: &[&str]) -> crate::board::drc::Finding {
        finding(
            Code::NetShort,
            Severity::Error,
            "b",
            refs.iter().map(|r| (*r).to_owned()).collect(),
            "nets are joined".into(),
            json!({"nets": nets.iter().map(|n| json!({"net": n, "pads": []})).collect::<Vec<_>>()}),
        )
    }

    #[test]
    fn a_short_already_there_is_not_added_when_its_island_grows() {
        // gate-altium-1: GND's short with U2's thermal pads gained the new
        // track's island neighbours; its ID changed and the route was
        // refused for it.
        let ours: BTreeSet<String> = ["b:track/new".to_owned()].into();
        let before = [short(&["b:U2/1", "b:track/a"], &["gnd", "sys"])];
        let grown = short(&["b:U2/1", "b:track/a", "b:track/b"], &["gnd", "sys"]);
        assert_ne!(grown.id, before[0].id);
        assert!(added_errors(&before, &[grown], &ours).is_empty());
        // A short of other nets is new.
        let other = short(&["b:R1/1", "b:track/new"], &["gnd", "vbat"]);
        assert_eq!(added_errors(&before, &[other], &ours).len(), 1);
    }

    /// #1976 review: copper under a part under `forbid` is an error a
    /// write adding it is refused for; under `warn` it is only said.
    #[test]
    fn a_forbidden_under_part_is_refused_and_a_warned_one_is_not() {
        let ours: BTreeSet<String> = ["b:track/new".to_owned()].into();
        let under = |sev| {
            finding(
                Code::DrcUnderPart,
                sev,
                "b",
                vec!["b:track/new".into(), "b:U1".into()],
                "under U1".into(),
                json!({"part": "b:U1", "net": "clk", "length_nm": 1000, "rule": "board"}),
            )
        };
        assert_eq!(
            added_errors::<super::super::drc::Finding>(&[], &[under(Severity::Error)], &ours).len(),
            1
        );
        assert!(
            added_errors::<super::super::drc::Finding>(&[], &[under(Severity::Warning)], &ours)
                .is_empty()
        );
        assert_eq!(
            new_errors::<crate::board::drc::Finding>(&[], &[under(Severity::Error)]).len(),
            1
        );
    }

    /// #2099 review: a best guide refused route_no_room names what its
    /// `blocked_by` holds, and nothing (no empty name, no message ending
    /// "stopped at ") when that is null.
    #[test]
    fn a_best_refused_for_no_room_names_its_blocker_or_says_why() {
        let no_room = |by: Option<&str>| {
            Error::new(
                Code::RouteNoRoom,
                "no via place within 2000000 nm of the target",
            )
            .with("blocked_by", by)
            .with("searched_nm", 2_000_000)
        };
        let e = no_room(Some("b:U1/3"));
        assert_eq!(stopped_by(&e).as_deref(), Some("b:U1/3"));
        assert_eq!(
            best_stopped(stopped_by(&e).as_deref(), &e, ""),
            "the best stopped at b:U1/3"
        );
        let e = no_room(None);
        assert_eq!(stopped_by(&e), None);
        let said = best_stopped(None, &e, "");
        assert_eq!(
            said,
            "the best was refused: no via place within 2000000 nm of the target"
        );
        // An empty `by` (a pair's route_ambiguous) names nothing either.
        let e = Error::new(Code::RouteAmbiguous, "sides").with("by", "");
        assert_eq!(stopped_by(&e), None);
        let e = Error::new(Code::RouteBlocked, "x").with("by", "b:R1");
        assert_eq!(stopped_by(&e).as_deref(), Some("b:R1"));
    }
}

#[cfg(test)]
mod shortfall_tests {
    use super::*;
    use crate::board::layout::Key;
    use crate::board::routeworld::{RouteKey, RouteWorld};
    use crate::board::shapes::tests::placed;
    use ryu_route::walk::{Gap, Refusal};

    #[test]
    fn a_blocked_route_says_its_shortfall_and_that_no_waypoint_helps() {
        let (_d, p, id) = placed();
        let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let w = RouteWorld::new(&check);
        let pads: Vec<Key> = check
            .conn
            .built
            .layout
            .items
            .keys()
            .filter(|k| matches!(k, Key::Pad { .. }))
            .take(2)
            .cloned()
            .collect();
        let (a, b) = (
            RouteKey::Copper(pads[0].clone()),
            RouteKey::Copper(pads[1].clone()),
        );
        let e = refusal(
            &w,
            Refusal::Blocked {
                by: a.clone(),
                beside: None,
                narrowest: Some(Gap {
                    a: a.clone(),
                    b: b.clone(),
                    had_nm: 280_000,
                    width_nm: 150_000,
                    need_nm: [70_000, 70_000],
                }),
            },
        );
        assert_eq!(e.code, Code::RouteBlocked);
        let s = &e.details["shortfall"];
        assert_eq!(s["had_nm"], 280_000, "{e:?}");
        assert_eq!(s["needed_nm"], 290_000, "{e:?}");
        assert_eq!(s["short_nm"], 10_000, "{e:?}");
        assert_eq!(s["between"], json!([w.side(&a), w.side(&b)]), "{e:?}");
        assert!(e.message.contains("needs 0.29 mm between"), "{}", e.message);
        assert!(e.message.contains("has 0.28 mm"), "{}", e.message);
        let fix = e.details["fix"].as_str().unwrap();
        assert!(fix.contains("--width 0.14 mm"), "{fix}");
        assert!(!fix.starts_with("give a waypoint"), "{fix}");
        // Without a gap, the fix is as before.
        let e = refusal(&w, Refusal::blocked(a));
        assert!(
            e.details["fix"]
                .as_str()
                .unwrap()
                .starts_with("give a waypoint")
        );
        assert!(e.details.get("shortfall").is_none());
    }

    #[test]
    fn the_search_answers_the_gap_closest_to_passing() {
        let e = |short: i64, had: i64| {
            Error::new(Code::RouteBlocked, "x").with(
                "shortfall",
                json!({"between": ["b:A", "b:B"], "had_nm": had, "needed_nm": had + short, "short_nm": short}),
            )
        };
        let none = Error::new(Code::RouteBlocked, "y");
        assert_eq!(narrower(None, &none), None);
        let s = narrower(None, &e(30, 200)).unwrap();
        let s = narrower(Some(s), &e(10, 280)).unwrap();
        let s = narrower(Some(s), &e(10, 300)).unwrap();
        let s = narrower(Some(s), &none).unwrap();
        assert_eq!(
            (s["short_nm"].clone(), s["had_nm"].clone()),
            (json!(10), json!(280))
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pass by the net's rules alone that found no guide spares the same
    /// one by every rule, but not where it ran out of cells: with fewer open,
    /// that one may still get there (review of #2865).
    #[test]
    fn a_search_that_ran_out_spares_no_later_one() {
        use ryu_route::search::{SEARCH_EXPANSIONS, Searched};
        let pass = |by_net, mode| Ctx {
            id: Id::parse("b", "board").unwrap(),
            net: "a".into(),
            from: Point::new(0, 0),
            to: Point::new(1_000_000, 0),
            ends: vec![0],
            layer: 0,
            n: 2,
            widths: vec![150_000; 2],
            via: super::super::rules::ViaRule {
                diameter_nm: 600_000,
                drill_nm: 300_000,
            },
            corners: Corners::Deg45,
            posture: Posture::Straight,
            radius: 450_000,
            mode,
            prefix: None,
            blind: false,
            rule_layers: None,
            search_layers: None,
            sides: Vec::new(),
            by_net,
        };
        let (net, every) = (pass(true, Mode::Shove), pass(false, Mode::Shove));
        let of = |expanded| Searched {
            expanded,
            ..Searched::default()
        };
        let mut n = Needless::default();
        n.learn(50_000, &net, &[], &of(SEARCH_EXPANSIONS + 1));
        assert!(!n.has(50_000, &every));
        n.learn(50_000, &net, &[], &of(SEARCH_EXPANSIONS));
        assert!(n.has(50_000, &every));
        // That pitch and mode alone, and never a first pass.
        assert!(!n.has(100_000, &every) && !n.has(50_000, &net));
        assert!(!n.has(50_000, &pass(false, Mode::Walkaround)));
    }
}
