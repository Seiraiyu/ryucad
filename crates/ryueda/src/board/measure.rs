//! `board measure` (design 924): the exact distance between two items of a
//! board (pads, tracks, vias, holes, parts by their courtyards, nets) on
//! each copper layer they share, with the clearance the rules ask of them.

use super::connect::Connectivity;
use super::drc::{Needs, NoNeed};
use super::layout::Key;
use super::rules::{Resolved, Rules};
use super::shapes::BoardShapes;
use crate::error::{Code, Error, Result};
use ryu_copper::connect::Node;
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// A body and, for copper, its piece (to find its island).
pub(crate) type Piece = (Body, Option<(Key, u32)>);

/// Copper pieces by layer.
pub(crate) type ByLayer = BTreeMap<usize, Vec<Piece>>;

/// A hole as DRC judges it: its key in the copper, its kind, its net, and
/// the hole as the shapes hold it.
pub(crate) struct HoleAt {
    key: Key,
    kind: super::preset::HoleKind,
    net: Option<String>,
    info: super::shapes::HoleInfo,
}

/// What a reference stands for: copper pieces by layer (with each piece's
/// island and net), or a shape on no layer: a courtyard, a hole (with its
/// kind and net, judged by its own clearance: ryueda 23.D), or a keepout
/// (judged as touching).
pub(crate) enum Target {
    Copper(ByLayer, Vec<String>),
    Plane(Body),
    /// A part, and which of its shapes stands for it (ryueda 27.D,
    /// #1915): its `courtyard`, or the box of its `pads`, or of its
    /// `body` as drawn.
    Part(Body, &'static str),
    Hole(Body, Box<HoleAt>),
    Keepout(Body),
}

impl Target {
    /// The shape of a target on no layer.
    pub(crate) fn plane(&self) -> Option<&Body> {
        match self {
            Target::Plane(b) | Target::Part(b, _) | Target::Hole(b, ..) | Target::Keepout(b) => {
                Some(b)
            }
            Target::Copper(..) => None,
        }
    }

    /// Which of a part's shapes stands for it; `None` for anything else.
    pub(crate) fn by(&self) -> Option<&'static str> {
        match self {
            Target::Part(_, by) => Some(by),
            _ => None,
        }
    }
}

/// A hole as a target: its body, kind and net.
fn hole(s: &BoardShapes, h: &super::shapes::HoleInfo) -> Target {
    let (kind, net) = super::near::hole_kind_net(s, h);
    let key = super::layout::hole_key(h);
    let info = h.clone();
    let at = HoleAt {
        key,
        kind,
        net,
        info,
    };
    Target::Hole(h.shape.body(), Box::new(at))
}

pub(crate) fn full(board: &str, r: &str) -> String {
    if r.contains(':') {
        r.to_owned()
    } else {
        format!("{board}:{r}")
    }
}

pub(crate) fn target(c: &Connectivity, s: &BoardShapes, r: &str) -> Result<Target> {
    let board = c.built.board.as_str();
    let not_found = || {
        Error::new(
            Code::NotFound,
            format!("board {board} has no pad, track, via, hole, part, drawing or net {r}"),
        )
        .with("ref", r)
    };
    let opts = BodyOptions::default();
    // A net by itself (`net:sda`) or on its board (`<board>:net:sda`,
    // as a pick on the board names it).
    let net = r
        .strip_prefix("net:")
        .or_else(|| r.strip_prefix(board).and_then(|x| x.strip_prefix(":net:")));
    if let Some(net) = net {
        let keys: Vec<Key> = c
            .built
            .layout
            .items
            .iter()
            .filter(|(_, it)| it.net.as_deref() == Some(net))
            .map(|(k, _)| k.clone())
            .collect();
        if keys.is_empty() {
            return Err(not_found());
        }
        return Ok(copper(c, &keys, vec![net.to_owned()]));
    }
    let f = full(board, r);
    if let Some(owner) = f.strip_suffix("#hole") {
        let h = s
            .holes
            .iter()
            .find(|h| h.owner == owner)
            .ok_or_else(not_found)?;
        return Ok(hole(s, h));
    }
    if let Some(h) = s
        .holes
        .iter()
        .find(|h| h.owner == f && matches!(h.of, super::shapes::HoleOf::Hole(_)))
    {
        return Ok(hole(s, h));
    }
    let keys: Vec<Key> = c
        .built
        .layout
        .items
        .keys()
        .filter(|k| c.built.reference(k) == f)
        .cloned()
        .collect();
    if !keys.is_empty() {
        let nets = keys
            .iter()
            .filter_map(|k| c.built.layout.items[k].net.clone())
            .collect();
        return Ok(copper(c, &keys, nets));
    }
    if let Some(k) = s.keepouts.iter().find(|k| k.reference == f) {
        return Ok(Target::Keepout(Body::of_shape(&k.shape, &opts)));
    }
    if let Some(ct) = s.courtyards.iter().find(|ct| ct.owner == f) {
        return Ok(Target::Part(Body::of_shape(&ct.shape, &opts), "courtyard"));
    }
    // An unplated pad by the name the router gives it (`J11/@p5`, a
    // TC2030's leg: ryueda 17.D's round), which has no copper.
    if let Some(h) = s.holes.iter().find(|h| h.owner == f) {
        return Ok(hole(s, h));
    }
    // A drawing on no copper, by the ID DRC gives it (ryueda 27.D, #1915).
    let drawn = |only: &dyn Fn(&str) -> bool| -> Vec<&ryu_board::shape::Shape> {
        (s.layers.iter().filter(|(l, _)| only(l)))
            .flat_map(|(_, v)| v)
            .filter(|(owner, _)| *owner == f)
            .map(|(_, sh)| &**sh)
            .collect()
    };
    let any = drawn(&|_| true);
    if f.split_once(':')
        .is_some_and(|(_, x)| x.starts_with("drawing/"))
    {
        if any.is_empty() {
            return Err(not_found());
        }
        return Ok(Target::Plane(Body::of_shape(
            &super::place::union(any),
            &opts,
        )));
    }
    // A part with no courtyard: its pads' box, else its body's as its
    // fabrication layers draw it, else whatever it draws.
    let boxed = |v: Vec<&ryu_board::shape::Shape>| {
        (v.into_iter().filter_map(|x| x.bounds()))
            .reduce(ryu_board::geom::Rect::union)
            .map(ryu_route::walk::box_body)
    };
    let prefix = format!("{f}/");
    let pads = (s.pads.iter())
        .filter(|p| p.reference.starts_with(&prefix))
        .map(|p| &*p.copper)
        .collect();
    if let Some(b) = boxed(pads) {
        return Ok(Target::Part(b, "pads"));
    }
    boxed(drawn(&|l| l.starts_with("fab.")))
        .or_else(|| boxed(any))
        .map(|b| Target::Part(b, "body"))
        .ok_or_else(not_found)
}

fn copper(c: &Connectivity, keys: &[Key], mut nets: Vec<String>) -> Target {
    let mut by: ByLayer = BTreeMap::new();
    for k in keys {
        let layer = c.built.layout.items[k].layer;
        for (i, b) in c.copper.piece_bodies(k) {
            by.entry(layer).or_default().push((b, Some((k.clone(), i))));
        }
    }
    nets.sort();
    nets.dedup();
    Target::Copper(by, nets)
}

/// Two bodies measured, and what DRC asks of them.
struct Gap {
    d: ryu_copper::measure::Distance,
    touches: Verdict,
    /// Whether the two lie on one island.
    same: bool,
    /// Its clearance, or why it has none.
    need: std::result::Result<Resolved, NoNeed>,
    /// Whether DRC finds them too close.
    under: bool,
    /// The two items, where both are copper.
    of: Option<(Key, Key)>,
}

/// What DRC asks of a pair and whether the pair is short of it, or why it
/// asks nothing.
type Asked = std::result::Result<(Resolved, Verdict), NoNeed>;

/// What DRC asks of two pieces `d` apart on a layer, by the functions it
/// judges with (#2750), and whether they are too close: their clearance,
/// or their net's spacing between kinds. `short` says whether the two are
/// under a figure.
fn copper_need(
    c: &Connectivity,
    needs: &Needs,
    (x, y): (&(Key, u32), &(Key, u32)),
    layer: usize,
    short: &dyn Fn(i64) -> Verdict,
) -> Asked {
    let island = |(k, i): &(Key, u32)| c.copper.island_of(&Node::Piece(k.clone(), *i));
    let judged = |n: Resolved| {
        let v = short(n.value);
        (n, v)
    };
    let apart = match (island(x), island(y)) {
        (Some(p), Some(q)) => needs.copper((&x.0, &p), (&y.0, &q), layer),
        _ => Err(NoNeed::OneNet),
    };
    let apart = apart.map(|(n, _)| judged(n));
    let spaced = needs.same_net(&x.0, &y.0, layer).map(judged);
    match (apart, spaced) {
        (Ok(a), Some(b)) => Ok(std::cmp::max_by_key(a, b, |(n, v)| {
            (*v != Verdict::No, n.value)
        })),
        (Ok(a), None) => Ok(a),
        (Err(_), Some(b)) => Ok(b),
        (Err(why), None) => Err(why),
    }
}

/// What a pair of bodies is asked, given their items and whether the two
/// are under a figure; and whether they are under what is asked.
type Need<'a> =
    dyn Fn((&Option<(Key, u32)>, &Option<(Key, u32)>), &dyn Fn(i64) -> Verdict) -> Asked + 'a;

/// Every pair of bodies of two lists measured, `need` giving what each is
/// asked: the closest, and the closest DRC finds too close when that is
/// another pair. `wall` is the hole `b` is.
fn closest(
    c: &Connectivity,
    layer: Option<usize>,
    (a, b): (&[Piece], &[Piece]),
    wall: Option<&Key>,
    reach: i64,
    need: &Need,
) -> Option<Value> {
    let (mut best, mut short): (Option<Gap>, Option<Gap>) = (None, None);
    let island = |k: &Option<(Key, u32)>| {
        k.as_ref()
            .and_then(|(k, i)| c.copper.island_of(&Node::Piece(k.clone(), *i)))
    };
    for (x, xk) in a {
        for (y, yk) in b {
            // Copper from copper or a hole as DRC measures it (#2708).
            let found = match (layer, xk, yk, wall) {
                (Some(l), Some(p), None, Some(h)) => c.copper.wall_distance(l, (&p.0, x), (h, y)),
                (Some(l), Some(p), Some(q), _) => c.copper.piece_distance(l, (&p.0, x), (&q.0, y)),
                _ => measure::distance(x, y).map(|d| (d, measure::floor(x, y, &d))),
            };
            let Some((d, least)) = found else {
                continue;
            };
            let nearest = best.as_ref().is_none_or(|e| d.nm < e.d.nm);
            // No rule reaches as far as this pair is apart.
            if !nearest && d.nm - d.bound > reach {
                continue;
            }
            // An exact figure says it, where cut copper's polygons can't.
            let touches = match (d.exact, d.nm) {
                (true, 0) => Verdict::Yes,
                (true, _) => Verdict::No,
                _ => measure::touches(x, y),
            };
            let (need, under) = match need((xk, yk), &|n| super::drc::short(&d, least, n)) {
                Ok((need, v)) => (Ok(need), v != Verdict::No),
                Err(why) => (Err(why), false),
            };
            let gap = |d| Gap {
                d,
                touches,
                same: matches!((island(xk), island(yk)), (Some(p), Some(q)) if p == q),
                need: need.clone(),
                under,
                of: xk
                    .as_ref()
                    .zip(yk.as_ref())
                    .map(|(x, y)| (x.0.clone(), y.0.clone())),
            };
            if under && short.as_ref().is_none_or(|e| d.nm < e.d.nm) {
                short = Some(gap(d));
            }
            if nearest {
                best = Some(gap(d));
            }
        }
    }
    let g = best?;
    let mut v = json!({
        "distance_nm": g.d.nm,
        "exact": g.d.exact,
        "bound_nm": g.d.bound,
        "a_at": [g.d.a.x, g.d.a.y],
        "b_at": [g.d.b.x, g.d.b.y],
        "touching": g.touches == Verdict::Yes || g.same,
        "touch_uncertain": g.touches == Verdict::Uncertain && !g.same,
        "same_island": g.same,
        "clearance": g.need.as_ref().ok(),
        "under": g.under || short.is_some(),
    });
    if let Err(why) = g.need {
        v["no_clearance"] = json!(why.as_str());
    }
    if !g.under
        && let Some(s) = short
    {
        v["under_pair"] = json!({
            "distance_nm": s.d.nm,
            "a_at": [s.d.a.x, s.d.a.y],
            "b_at": [s.d.b.x, s.d.b.y],
            "clearance": s.need.ok(),
        });
        if let Some((a, b)) = s.of {
            v["under_pair"]["a"] = json!(c.built.reference(&a));
            v["under_pair"]["b"] = json!(c.built.reference(&b));
        }
    }
    Some(v)
}

/// The nets a target's copper claims.
fn nets(t: &Target) -> Vec<&str> {
    match t {
        Target::Copper(_, n) => n.iter().map(String::as_str).collect(),
        Target::Hole(_, h) => h.net.as_deref().into_iter().collect(),
        Target::Plane(_) | Target::Part(..) | Target::Keepout(_) => Vec::new(),
    }
}

/// `board.measure`'s core: per copper layer both items are on (or the
/// one asked), the closest distance, and the clearance the pair needs.
pub fn measure(
    c: &Connectivity,
    s: &BoardShapes,
    rules: &Rules,
    a: &str,
    b: &str,
    layer: Option<&str>,
) -> Result<Value> {
    let only = match layer {
        None => None,
        Some(l) => Some(
            c.built
                .layout
                .layers
                .iter()
                .position(|x| x.name == l || x.name == format!("copper.{l}"))
                .ok_or_else(|| {
                    Error::new(
                        Code::BoardLayerNotFound,
                        format!("the board has no copper layer {l}"),
                    )
                    .with("layer", l)
                })?,
        ),
    };
    let (ta, tb) = (target(c, s, a)?, target(c, s, b)?);
    let needs = Needs::new(c, rules);
    let n = c.built.layout.layers.len();
    let inner = |l: Option<usize>| l.is_some_and(|l| l != 0 && l + 1 != n);
    // What a pair with a shape on no copper layer is asked (ryueda 23.D):
    // a keepout's 0, a hole's own clearance, else its nets'.
    let by_nets = |l: Option<usize>, short: &dyn Fn(i64) -> Verdict| -> Asked {
        let need = match (&ta, &tb) {
            (Target::Keepout(_), _) | (_, Target::Keepout(_)) => Resolved {
                value: 0,
                source: "ryueda".into(),
            },
            (Target::Hole(_, h), _) | (_, Target::Hole(_, h)) => {
                let mut ns = nets(&ta);
                ns.extend(nets(&tb));
                let of: Vec<_> = ns.iter().map(|n| rules.subject_net(Some(n))).collect();
                super::drc::hole_need(rules, h.kind, inner(l), &of)
            }
            _ => rules.pair_clearance(&nets(&ta), &nets(&tb)),
        };
        let under = short(need.value);
        Ok((need, under))
    };
    let mut layers = Vec::new();
    let with = |v: Option<Value>, l: Option<usize>| -> Option<Value> {
        let mut v = v?;
        v["layer"] = json!(l.map(|l| c.built.layer_name(l)));
        Some(v)
    };
    match (&ta, &tb) {
        (Target::Copper(x, _), Target::Copper(y, _)) => {
            let reach = rules.widest_clearance().max(rules.widest_same_net());
            for (l, xs) in x {
                if only.is_some_and(|o| o != *l) {
                    continue;
                }
                let need: &Need = &|(x, y), short| {
                    (x.as_ref().zip(y.as_ref())).map_or(Err(NoNeed::OneNet), |p| {
                        copper_need(c, &needs, p, *l, short)
                    })
                };
                if let Some(ys) = y.get(l)
                    && let Some(v) =
                        with(closest(c, Some(*l), (xs, ys), None, reach, need), Some(*l))
                {
                    layers.push(v);
                }
            }
        }
        (Target::Copper(x, _), o) | (o, Target::Copper(x, _)) => {
            let p = o.plane().expect("not copper");
            let plane = vec![(p.clone(), None)];
            let wall = match o {
                Target::Hole(_, h) => Some(&h.key),
                _ => None,
            };
            for (l, xs) in x {
                if only.is_some_and(|o| o != *l) {
                    continue;
                }
                let joined = match o {
                    Target::Hole(_, h) => c.copper.hole_island(&h.key, *l),
                    _ => None,
                };
                let need: &Need = &|(x, _), short| match (o, x) {
                    (Target::Hole(_, h), Some((k, i))) => {
                        if !(h.info.span.0..=h.info.span.1).contains(l) {
                            return Err(NoNeed::NoSharedLayer);
                        }
                        let n = c
                            .copper
                            .island_of(&Node::Piece(k.clone(), *i))
                            .and_then(|i| {
                                needs.hole((&h.key, h.kind, joined.as_ref()), (k, &i), *l)
                            })
                            .ok_or(NoNeed::OneNet)?;
                        let v = short(n.value);
                        Ok((n, v))
                    }
                    _ => by_nets(Some(*l), short),
                };
                if let Some(v) = with(
                    closest(c, Some(*l), (xs, &plane), wall, i64::MAX, need),
                    Some(*l),
                ) {
                    layers.push(v);
                }
            }
        }
        (o, t) => {
            let (p, q) = (o.plane().expect("a plane"), t.plane().expect("a plane"));
            let need: &Need = &|_, short| {
                let (Target::Hole(_, a), Target::Hole(_, b)) = (o, t) else {
                    return by_nets(None, short);
                };
                let Some(value) = super::drc::hole_spacing_need(&rules.preset, &a.info, &b.info)
                else {
                    return Err(NoNeed::NoSharedLayer);
                };
                let source = format!("preset:{}", rules.preset.name);
                Ok((Resolved { value, source }, short(value)))
            };
            let (p, q) = ([(p.clone(), None)], [(q.clone(), None)]);
            if let Some(v) = with(closest(c, None, (&p, &q), None, i64::MAX, need), None) {
                layers.push(v);
            }
        }
    }
    if layers.is_empty() {
        return Err(Error::new(
            Code::InvalidParam,
            format!(
                "{a} and {b} share no copper layer{}",
                layer.map(|l| format!(" ({l})")).unwrap_or_default()
            ),
        ));
    }
    let closest = layers
        .iter()
        .min_by_key(|v| v["distance_nm"].as_i64().unwrap_or(i64::MAX))
        .cloned();
    let mut v = json!({
        "board": format!("board/{}", c.built.board),
        "a": full(&c.built.board, a),
        "b": full(&c.built.board, b),
        "layers": layers,
        "closest": closest,
    });
    for (k, t) in [("a_by", &ta), ("b_by", &tb)] {
        if let Some(by) = t.by() {
            v[k] = json!(by);
        }
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::testing::{MM, UM, board};

    fn rules() -> super::super::rules::Rules {
        super::super::rules::Rules::from_parts(
            std::sync::Arc::new(super::super::preset::JLC_2L),
            None,
            Default::default(),
        )
    }

    #[test]
    fn two_tracks_are_measured_exactly_on_their_layer() {
        let mut s = board(20 * MM, 10 * MM);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 2 * MM), (18 * MM, 2 * MM)],
        )
        .track(
            "t2",
            "b",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 3 * MM), (18 * MM, 3 * MM)],
        );
        let c = crate::board::connect::connect("b", &s);
        let v = measure(&c, &s, &rules(), "track/t1", "track/t2", None).unwrap();
        let on = &v["layers"][0];
        assert_eq!(on["layer"], "copper.top");
        assert_eq!(on["distance_nm"], 1_000_000 - 250_000);
        assert_eq!(on["exact"], true);
        assert_eq!(on["touching"], false);
        assert_eq!(on["clearance"]["value"], 100_000);
        assert_eq!(on["clearance"]["source"], "preset:jlc-2l");
        assert_eq!(on["under"], false);
        assert_eq!(v["closest"]["distance_nm"], 750_000);
    }

    /// #2708: a hole drilled through a track: the copper left reaches its
    /// wall, exactly, as DRC says.
    #[test]
    fn copper_a_hole_cuts_is_exactly_at_its_wall() {
        let mut s = board(20 * MM, 10 * MM);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            2 * MM,
            &[(2 * MM, 5 * MM), (18 * MM, 5 * MM)],
        )
        .hole("h1", (10 * MM, 5 * MM), MM);
        let c = crate::board::connect::connect("b", &s);
        for (a, b) in [("track/t1", "hole/h1"), ("hole/h1", "track/t1")] {
            let v = measure(&c, &s, &rules(), a, b, None).unwrap();
            let on = &v["closest"];
            assert_eq!(on["distance_nm"], 0, "{v}");
            assert_eq!((&on["exact"], &on["bound_nm"]), (&json!(true), &json!(0)));
            let touch = (&on["touching"], &on["touch_uncertain"]);
            assert_eq!(touch, (&json!(true), &json!(false)));
        }
        let g = c.copper.hole_clearance(0, 200_000);
        assert!(!g.is_empty());
        assert!(g.iter().all(|g| g.distance.nm == 0 && g.distance.exact));
    }

    #[test]
    fn a_pad_and_its_own_track_touch_and_a_hole_measures_in_the_plane() {
        let mut s = board(20 * MM, 10 * MM);
        s.through(
            "j1",
            "1",
            (10 * MM, 5 * MM),
            1700 * UM,
            1000 * UM,
            Some("a"),
        )
        .track(
            "t1",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
        )
        .hole("h1", (15 * MM, 5 * MM), 1000 * UM);
        let c = crate::board::connect::connect("b", &s);
        let v = measure(&c, &s, &rules(), "j1/1", "track/t1", Some("copper.top")).unwrap();
        assert_eq!(v["layers"][0]["touching"], true);
        assert_eq!(v["layers"][0]["same_island"], true);
        let h = measure(&c, &s, &rules(), "hole/h1", "j1/1#hole", None).unwrap();
        assert_eq!(h["layers"][0]["layer"], serde_json::Value::Null);
        assert_eq!(h["closest"]["distance_nm"], 5 * MM - 1000 * UM);
        let e = measure(&c, &s, &rules(), "track/zz", "j1/1", None).unwrap_err();
        assert_eq!(e.code, crate::error::Code::NotFound);
        let e = measure(&c, &s, &rules(), "track/t1", "hole/h1", Some("copper.in7")).unwrap_err();
        assert_eq!(e.code, crate::error::Code::BoardLayerNotFound);
    }

    #[test]
    fn a_target_is_shared_with_near() {
        let mut s = board(20 * MM, 10 * MM);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 2 * MM), (18 * MM, 2 * MM)],
        );
        let c = crate::board::connect::connect("b", &s);
        match super::target(&c, &s, "track/t1").unwrap() {
            super::Target::Copper(by, nets) => {
                assert_eq!(by.keys().copied().collect::<Vec<_>>(), vec![0]);
                assert_eq!(nets, vec!["a".to_owned()]);
            }
            _ => panic!("a track is copper"),
        }
    }

    #[test]
    fn a_net_is_every_piece_claiming_it() {
        let mut s = board(20 * MM, 10 * MM);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(2 * MM, 2 * MM), (4 * MM, 2 * MM)],
        )
        .track(
            "t2",
            "a",
            CopperLayer::Top,
            250 * UM,
            &[(14 * MM, 2 * MM), (16 * MM, 2 * MM)],
        )
        .track(
            "t3",
            "b",
            CopperLayer::Top,
            250 * UM,
            &[(15 * MM, 4 * MM), (16 * MM, 4 * MM)],
        );
        let c = crate::board::connect::connect("b", &s);
        let v = measure(&c, &s, &rules(), "net:a", "track/t3", None).unwrap();
        assert_eq!(v["closest"]["distance_nm"], 2 * MM - 250 * UM);
        // As a pick on the board names it.
        let on = measure(&c, &s, &rules(), "b:net:a", "track/t3", None).unwrap();
        assert_eq!(on["closest"], v["closest"]);
    }
    /// ryueda 27.D (#1915): a part with no courtyard stands as its pads'
    /// box, one with no pads as its body's, and a drawing as itself on
    /// any layer; the answer says which of a part's shapes it was.
    #[test]
    fn a_part_without_a_courtyard_and_a_drawing_are_measured() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("C8", "1", (2 * MM, 2 * MM), (MM, MM), Some("a"))
            .smd("C8", "2", (4 * MM, 2 * MM), (MM, MM), Some("b"))
            .silk("b:C8", (3 * MM, 2 * MM), (4 * MM, 3 * MM), "silk.top")
            .smd("U1", "1", (2 * MM, 6 * MM), (MM, MM), Some("a"))
            .courtyard("U1", (2 * MM, 6 * MM), (3 * MM, 3 * MM), false)
            .silk("b:H1", (12 * MM, 3 * MM), (2 * MM, 2 * MM), "silk.top")
            .silk("b:H1", (12 * MM, 3 * MM), (MM, MM), "fab.top")
            .silk("b:drawing/s1", (17 * MM, 2 * MM), (MM, MM), "silk.top")
            .copper_drawing("c1", 0, (17 * MM, 6 * MM), (MM, MM))
            .relayer();
        let c = crate::board::connect::connect("b", &s);
        let v = |a: &str, b: &str| {
            let v = measure(&c, &s, &rules(), a, b, None).unwrap();
            let d = v["closest"]["distance_nm"].as_i64().unwrap();
            (d, v["a_by"].clone(), v["b_by"].clone())
        };
        // C8's pads end at x 4.5; H1's body starts at 11.5, its silk at 11.
        assert_eq!(v("C8", "H1"), (7 * MM, json!("pads"), json!("body")));
        // To U1's courtyard, from 4.5 up to 2.5.
        assert_eq!(v("U1", "C8"), (2 * MM, json!("courtyard"), json!("pads")));
        // Drawings from 16.5: one on silk, one on copper.
        let (s1, c1) = ("drawing/s1", "b:drawing/c1");
        assert_eq!(v("C8", s1), (12 * MM, json!("pads"), Value::Null));
        assert_eq!(v(s1, "C8/2"), (12 * MM, Value::Null, Value::Null));
        assert_eq!(v(s1, c1), (3 * MM, Value::Null, Value::Null));
        for r in ["C9", "drawing/x", "H2"] {
            let e = super::target(&c, &s, r).err().expect(r);
            assert_eq!(e.code, Code::NotFound, "{r}");
        }
    }

    /// #2750: `measure` and DRC give one answer. Over seeded boards of
    /// pads, tracks, vias, holes and copper drawings, some of one net, some
    /// of none and some shorted, under rules by kind, by net, by layer and
    /// by pair, plane and same-net spacings among them: every pair DRC
    /// finds too close is `under` here, at its distance, by its figure and
    /// its rule, and no other pair is.
    #[test]
    fn measure_judges_each_pair_as_drc_does() {
        use crate::board::drc::{self, Finding, Scope};
        use std::collections::{BTreeMap, BTreeSet};
        let rules = |file: Value| {
            super::super::rules::Rules::from_parts(
                std::sync::Arc::new(super::super::preset::JLC_4L.clone()),
                Some(serde_json::from_value(file).unwrap()),
                Default::default(),
            )
        };
        let files = [
            json!({}),
            json!({"scoped": {
                "vias": {"priority": 1, "scope": {"kind": "via"}, "scope2": {"kind": "track"},
                    "set": {"clearance_nm": 400 * UM}},
                "in1": {"priority": 2, "scope": {"layer": ["in1"]}, "set": {"clearance_nm": 300 * UM}},
                "bare": {"priority": 3, "scope": {"kind": "graphic"}, "set": {"clearance_nm": 350 * UM}},
                "hv": {"priority": 4, "scope": {"net": "a"}, "set": {"hole_clearance_nm": 500 * UM}},
            }}),
            json!({"defaults": {"clearance_nm": 150 * UM, "hole_clearance_nm": 300 * UM,
                    "clearance_by": {"track/track": 250 * UM},
                    "same_net": {"via/via": 300 * UM, "track/via": 200 * UM}},
                "scoped": {"d": {"priority": 1, "scope": {"net": "b"}, "set": {"clearance_nm": 450 * UM}}}}),
        ];
        let mut found: BTreeMap<String, usize> = BTreeMap::new();
        let mut clear = 0;
        for seed in 0..12u64 {
            let mut g = ryu_board::testing::Lcg::new(seed + 1);
            let mut s = board(8 * MM, 8 * MM);
            s.layers(4);
            let mut at = |k: i64| {
                let mut p = || MM + (g.next_u64() % 60) as i64 * 100 * UM;
                ((p(), p()), k)
            };
            for i in 0..5 {
                let net = ["a", "b", "c"][i % 3];
                let ((x, y), _) = at(0);
                s.via(&format!("v{i}"), net, (x, y), 300 * UM, 600 * UM);
                let ((x, y), _) = at(0);
                s.smd(
                    &format!("R{i}"),
                    "1",
                    (x, y),
                    (500 * UM, 400 * UM),
                    (i != 4).then_some(net),
                );
                let ((x, y), _) = at(0);
                let on = [CopperLayer::Top, CopperLayer::Inner(1), CopperLayer::Bottom][i % 3];
                s.track(&format!("t{i}"), net, on, 200 * UM, &[(x, y), (x + MM, y)]);
            }
            let ((x, y), _) = at(0);
            s.through("J1", "1", (x, y), 1500 * UM, 900 * UM, Some("a"));
            let ((x, y), _) = at(0);
            s.hole("h1", (x, y), 1000 * UM);
            for i in 0..2 {
                let ((x, y), _) = at(0);
                s.copper_drawing(&format!("d{i}"), 0, (x, y), (400 * UM, 400 * UM));
            }
            s.relayer();
            let c = crate::board::connect::connect("b", &s);
            let mut refs: BTreeSet<String> = c
                .built
                .layout
                .items
                .keys()
                .map(|k| c.built.reference(k))
                .collect();
            let hole = |o: &str| {
                if o.contains("hole/") {
                    o.to_owned()
                } else {
                    format!("{o}#hole")
                }
            };
            refs.extend(s.holes.iter().map(|h| hole(&h.owner)));
            let refs: Vec<String> = refs.into_iter().collect();
            for file in &files {
                let r = rules(file.clone());
                // Each pair's findings; a cluster of overlapping holes is one
                // finding, whose own pairs DRC names no figure for.
                let mut drc_of: BTreeMap<(String, String), Vec<Finding>> = BTreeMap::new();
                let mut clustered = BTreeSet::new();
                let key = |a: &str, b: &str| {
                    let (a, b) = (
                        a.replace("hole/h1#hole", "hole/h1"),
                        b.replace("hole/h1#hole", "hole/h1"),
                    );
                    if a <= b { (a, b) } else { (b, a) }
                };
                let copper = [
                    drc::clearance(&c, &r, Scope::All),
                    drc::same_net(&c, &r, Scope::All),
                    drc::hole_clearance(&c, &s, &r, Scope::All),
                ];
                for f in copper.into_iter().flatten() {
                    drc_of
                        .entry(key(&f.refs[0], &f.refs[1]))
                        .or_default()
                        .push(f);
                }
                for f in drc::hole_spacing(&s, "b", &r.preset, Scope::All) {
                    if f.refs.len() > 2 {
                        for a in &f.refs {
                            clustered.extend(f.refs.iter().map(|b| key(&hole(a), &hole(b))));
                        }
                        continue;
                    }
                    let k = key(&hole(&f.refs[0]), &hole(&f.refs[1]));
                    drc_of.entry(k).or_default().push(f);
                }
                for (i, a) in refs.iter().enumerate() {
                    for b in &refs[i + 1..] {
                        let k = key(a, b);
                        if clustered.contains(&k) {
                            continue;
                        }
                        let Ok(v) = measure(&c, &s, &r, a, b, None) else {
                            assert!(!drc_of.contains_key(&k), "{seed} {k:?}");
                            continue;
                        };
                        let under = |l: &&Value| l["under"] == true;
                        let layers = v["layers"].as_array().unwrap();
                        let Some(fs) = drc_of.remove(&k) else {
                            assert_eq!(layers.iter().find(under), None, "{seed} {k:?} {file}");
                            clear += 1;
                            continue;
                        };
                        for f in &fs {
                            let l = &f.details["layer"];
                            let at = layers.iter().find(|x| x["layer"] == *l).unwrap();
                            let said = format!("{seed} {k:?} {f:?} {at}");
                            assert_eq!(at["under"], true, "{said}");
                            assert!(at.get("under_pair").is_none(), "{said}");
                            assert_eq!(at["distance_nm"], f.details["distance_nm"], "{said}");
                            // A pair two rules find (a shorted island's, by clearance and
                            // by same-net spacing) names the stricter.
                            let most = (fs.iter().filter(|f| f.details["layer"] == *l))
                                .max_by_key(|f| f.details["rule_nm"].as_i64())
                                .unwrap();
                            assert_eq!(at["clearance"]["value"], most.details["rule_nm"], "{said}");
                            if let Some(rule) = most.details.get("rule") {
                                assert_eq!(at["clearance"]["source"], *rule, "{said}");
                            }
                            *found
                                .entry(json!(f.code).as_str().unwrap().to_owned())
                                .or_default() += 1;
                        }
                    }
                }
                assert_eq!(drc_of.keys().next(), None, "{seed}");
            }
        }
        // Each rule found something, and most pairs are far enough apart.
        for code in [
            "drc_clearance",
            "drc_same_net_spacing",
            "drc_hole_clearance",
            "drc_hole_spacing",
        ] {
            assert!(found.get(code).is_some_and(|n| *n > 5), "{code}: {found:?}");
        }
        assert!(clear > 1000, "{clear}");
    }

    /// Two nets' copper measured whole: the closest pair is far enough by
    /// its own rule, and another, further apart, isn't by its. The answer
    /// says so, and names that pair.
    #[test]
    fn a_pair_too_close_that_isnt_the_closest_is_named() {
        let mut s = board(20 * MM, 10 * MM);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(2 * MM, 2 * MM), (6 * MM, 2 * MM)],
        )
        .track(
            "t2",
            "b",
            CopperLayer::Top,
            200 * UM,
            &[(2 * MM, 2_400 * UM), (6 * MM, 2_400 * UM)],
        )
        .track(
            "t3",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(12 * MM, 8 * MM), (16 * MM, 8 * MM)],
        )
        .via("v1", "b", (14 * MM, 7_300 * UM), 300 * UM, 600 * UM);
        let c = crate::board::connect::connect("b", &s);
        let r = super::super::rules::Rules::from_parts(
            std::sync::Arc::new(super::super::preset::JLC_2L),
            Some(
                serde_json::from_value(json!({"scoped": {"far": {"priority": 1,
                    "scope": {"kind": "via"}, "set": {"clearance_nm": 500 * UM}}}}))
                .unwrap(),
            ),
            Default::default(),
        );
        let v = measure(&c, &s, &r, "net:a", "net:b", None).unwrap();
        let on = &v["closest"];
        assert_eq!(on["distance_nm"], 200 * UM);
        assert_eq!(on["clearance"]["source"], "preset:jlc-2l");
        assert_eq!(on["under"], true);
        let p = &on["under_pair"];
        assert_eq!(
            (&p["a"], &p["b"]),
            (&json!("b:track/t3"), &json!("b:via/v1"))
        );
        assert_eq!(p["distance_nm"], 300 * UM);
        assert_eq!(
            p["clearance"],
            json!({"value": 500 * UM, "source": "rule:far"})
        );
    }

    /// What odrive-v3 showed (#2750): a gap a fraction of a nanometre
    /// under the board's widest clearance is too close to both, though it
    /// reads as the clearance; and a same-net spacing goes from the pad's
    /// copper as another via's drill has cut it, not from its outline.
    #[test]
    fn a_hair_under_and_a_drilled_pad_read_the_same_as_in_drc() {
        use crate::board::drc::{Scope, clearance, same_net};
        let r = |file: Value| {
            super::super::rules::Rules::from_parts(
                std::sync::Arc::new(super::super::preset::JLC_2L),
                Some(serde_json::from_value(file).unwrap()),
                Default::default(),
            )
        };
        // Centres 402,999.95 nm apart, copper 202,999.95.
        let mut s = board(20 * MM, 10 * MM);
        let (x, y) = (2 * MM + 284_964, 2 * MM + 284_964);
        s.track(
            "t1",
            "a",
            CopperLayer::Top,
            200 * UM,
            &[(MM, 2 * MM), (2 * MM, 2 * MM)],
        )
        .track(
            "t2",
            "b",
            CopperLayer::Top,
            200 * UM,
            &[(x, y), (x + MM, y)],
        );
        let c = crate::board::connect::connect("b", &s);
        let rules = r(json!({"defaults": {"clearance_nm": 203 * UM}}));
        assert_eq!(clearance(&c, &rules, Scope::All).len(), 1);
        let v = measure(&c, &s, &rules, "track/t1", "track/t2", None).unwrap();
        assert_eq!(v["closest"]["distance_nm"], 203 * UM);
        assert_eq!(v["closest"]["clearance"]["value"], 203 * UM);
        assert_eq!(v["closest"]["under"], true);

        // v2's drill takes a bite out of R1/1's edge just where v1 is
        // nearest it.
        let mut s = board(20 * MM, 10 * MM);
        s.smd("R1", "1", (6 * MM, 5 * MM), (2 * MM, 2 * MM), Some("a"))
            .via("v1", "a", (4_600 * UM, 5 * MM), 300 * UM, 700 * UM)
            .via("v2", "a", (5_100 * UM, 5 * MM), 300 * UM, 700 * UM);
        let c = crate::board::connect::connect("b", &s);
        let rules = r(json!({}));
        let f = same_net(&c, &rules, Scope::All);
        let f = f
            .iter()
            .find(|f| f.refs.contains(&"b:via/v1".into()))
            .unwrap();
        let d = f.details["distance_nm"].as_i64().unwrap();
        assert!(d > 50 * UM, "not the outline's 50 µm: {d}");
        let v = measure(&c, &s, &rules, "R1/1", "via/v1", None).unwrap();
        assert_eq!(v["closest"]["distance_nm"], d);
        assert_eq!(v["closest"]["clearance"]["value"], f.details["rule_nm"]);
        assert_eq!(v["closest"]["under"], true);
    }

    /// A pair DRC asks nothing of has no clearance, and says why: never a
    /// 0, which would read as a rule of 0 (#2750).
    #[test]
    fn a_pair_with_no_rule_says_why() {
        let mut s = board(20 * MM, 10 * MM);
        s.layers(4);
        let track = |s: &mut BoardShapes, id: &str, y: i64| {
            s.track(
                id,
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(2 * MM, y), (6 * MM, y)],
            );
        };
        track(&mut s, "t1", 2 * MM);
        track(&mut s, "t2", 2_250 * UM);
        s.copper_drawing("d1", 0, (12 * MM, 2 * MM), (MM, MM))
            .copper_drawing("d2", 0, (13_050 * UM, 2 * MM), (MM, MM))
            .hole("h1", (16 * MM, 2 * MM), 1000 * UM);
        s.relayer();
        let c = crate::board::connect::connect("b", &s);
        for (a, b, why) in [
            ("track/t1", "track/t2", "one_net"),
            ("drawing/d1", "drawing/d2", "drawings"),
        ] {
            let v = measure(&c, &s, &rules(), a, b, None).unwrap();
            let on = &v["closest"];
            assert_eq!(on["clearance"], Value::Null, "{v}");
            assert_eq!(on["no_clearance"], why, "{v}");
            assert_eq!(on["under"], false, "{v}");
        }
        let v = measure(&c, &s, &rules(), "track/t1", "hole/h1", None).unwrap();
        assert!(v["closest"]["clearance"]["value"].as_i64().unwrap() > 0);
        assert!(v["closest"].get("no_clearance").is_none());
    }
}
