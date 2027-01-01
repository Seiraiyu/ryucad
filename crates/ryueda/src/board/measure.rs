//! `board measure` (design 924): the exact distance between two items of a
//! board (pads, tracks, vias, holes, parts by their courtyards, nets) on
//! each copper layer they share, with the clearance the rules ask of them.

use super::connect::Connectivity;
use super::layout::Key;
use super::rules::Rules;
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
    Hole(Body, super::preset::HoleKind, Option<String>, Key),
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
    Target::Hole(h.shape.body(), kind, net, super::layout::hole_key(h))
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

/// The closest pair of bodies of two lists: its distance and whether the
/// two touch, and whether they lie on one island; and the least the
/// distance can be. `wall` is the hole `b` is.
fn closest(
    c: &Connectivity,
    layer: Option<usize>,
    a: &[Piece],
    b: &[Piece],
    wall: Option<&Key>,
) -> Option<(Value, i64, ryu_copper::measure::Distance)> {
    let mut best: Option<(ryu_copper::measure::Distance, i64, Verdict, bool)> = None;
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
            if best.as_ref().is_some_and(|(e, ..)| e.nm <= d.nm) {
                continue;
            }
            let island = |k: &Option<(Key, u32)>| {
                k.as_ref()
                    .and_then(|(k, i)| c.copper.island_of(&Node::Piece(k.clone(), *i)))
            };
            let same = matches!((island(xk), island(yk)), (Some(p), Some(q)) if p == q);
            // An exact figure says it, where cut copper's polygons can't.
            let touch = match (d.exact, d.nm) {
                (true, 0) => Verdict::Yes,
                (true, _) => Verdict::No,
                _ => measure::touches(x, y),
            };
            best = Some((d, least, touch, same));
        }
    }
    let (d, least, t, same) = best?;
    let v = json!({
        "distance_nm": d.nm,
        "exact": d.exact,
        "bound_nm": d.bound,
        "a_at": [d.a.x, d.a.y],
        "b_at": [d.b.x, d.b.y],
        "touching": t == Verdict::Yes || same,
        "touch_uncertain": t == Verdict::Uncertain && !same,
        "same_island": same,
    });
    Some((v, least, d))
}

/// The nets a target's copper claims.
fn nets(t: &Target) -> Vec<&str> {
    match t {
        Target::Copper(_, n) => n.iter().map(String::as_str).collect(),
        Target::Hole(_, _, Some(n), _) => vec![n.as_str()],
        Target::Plane(_) | Target::Part(..) | Target::Hole(..) | Target::Keepout(_) => Vec::new(),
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
    // The clearance a pair needs on a layer (ryueda 23.D): a keepout's 0,
    // a hole's own (its kind's floor, inner or outer, raised by a hole
    // rule of either side's nets), else the copper pair's.
    let n = c.built.layout.layers.len();
    let need_at = |l: Option<usize>| -> super::rules::Resolved {
        let inner = l.is_some_and(|l| l != 0 && l + 1 != n);
        match (&ta, &tb) {
            (Target::Keepout(_), _) | (_, Target::Keepout(_)) => super::rules::Resolved {
                value: 0,
                source: "ryueda".into(),
            },
            (Target::Hole(_, k, ..), _) | (_, Target::Hole(_, k, ..)) => {
                let mut ns = nets(&ta);
                ns.extend(nets(&tb));
                let of: Vec<_> = ns.iter().map(|n| rules.subject_net(Some(n))).collect();
                super::drc::hole_need(rules, *k, inner, &of)
            }
            _ => rules.pair_clearance(&nets(&ta), &nets(&tb)),
        }
    };
    let mut layers = Vec::new();
    let with = |v: Option<(Value, i64, ryu_copper::measure::Distance)>,
                l: Option<usize>|
     -> Option<Value> {
        let (mut v, least, d) = v?;
        let need = need_at(l);
        v["layer"] = json!(l.map(|l| c.built.layer_name(l)));
        v["clearance"] = json!(need);
        let under = least < need.value && v["same_island"] != true;
        v["under"] = json!(under);
        // #2791: as DRC's finding says it.
        if under {
            super::drc::finer(&mut v, &d, need.value);
        }
        Some(v)
    };
    match (&ta, &tb) {
        (Target::Copper(x, _), Target::Copper(y, _)) => {
            for (l, xs) in x {
                if only.is_some_and(|o| o != *l) {
                    continue;
                }
                if let Some(ys) = y.get(l)
                    && let Some(v) = with(closest(c, Some(*l), xs, ys, None), Some(*l))
                {
                    layers.push(v);
                }
            }
        }
        (Target::Copper(x, _), o) | (o, Target::Copper(x, _)) => {
            let p = o.plane().expect("not copper");
            let plane = vec![(p.clone(), None)];
            let wall = match o {
                Target::Hole(.., k) => Some(k),
                _ => None,
            };
            for (l, xs) in x {
                if only.is_some_and(|o| o != *l) {
                    continue;
                }
                if let Some(v) = with(closest(c, Some(*l), xs, &plane, wall), Some(*l)) {
                    layers.push(v);
                }
            }
        }
        (o, t) => {
            let (p, q) = (o.plane().expect("a plane"), t.plane().expect("a plane"));
            if let Some(v) = with(
                closest(c, None, &[(p.clone(), None)], &[(q.clone(), None)], None),
                None,
            ) {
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
}
