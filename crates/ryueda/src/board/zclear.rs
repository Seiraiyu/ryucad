//! `drc_layer_clearance` (ryueda 16.K, #2383): two nets' copper on two
//! layers nearer through the board than their `layer_clearance_nm`, the
//! root of the gap across the board squared plus the height between the
//! two copper faces squared. Judged whole, and only where a rule sets it.
//! Pours don't keep back from another layer's copper: the rule only
//! judges.

use std::collections::{BTreeMap, BTreeSet};

use rayon::prelude::*;
use ryu_copper::measure::{Distance, Verdict};
use serde_json::json;

use super::connect::Connectivity;
use super::drc::{Ctx, Finding, figure_mm, finding, finer, subject_of};
use super::file::CopperLayer;
use super::layout::Key;
use super::rules::{Apart, ApartSides, Rules};
use super::stackup::{StackLayer, Stackup};
use crate::error::Code;
use crate::fault::Severity;

pub(crate) fn findings(c: &Ctx) -> Vec<Finding> {
    let n = c.shapes.n();
    judge(c.conn, &c.stackup, n, c.rules, !c.imported.is_empty())
}

/// The height between two copper layers' faces, everything between them:
/// `None` unless both are in the stackup.
fn height(s: &Stackup, from: usize, to: usize) -> Option<i64> {
    let copper: Vec<usize> = (s.layers.iter().enumerate())
        .filter(|(_, l)| matches!(l, StackLayer::Copper { .. }))
        .map(|(i, _)| i)
        .collect();
    let (&a, &b) = (copper.get(from)?, copper.get(to)?);
    let between = s.layers.get(a + 1..b)?;
    Some(
        (between.iter())
            .map(|l| match l {
                StackLayer::Copper { thickness_nm, .. }
                | StackLayer::Dielectric { thickness_nm, .. } => *thickness_nm,
            })
            .sum(),
    )
}

/// Under which gap across the board copper `height` apart is nearer than
/// `least`, rounded up to the nanometre; `None` where the height alone is
/// enough.
fn across(least: i64, height: i64) -> Option<i64> {
    let sq = |x: i64| u128::from(x.unsigned_abs()).pow(2);
    if height >= least {
        return None;
    }
    let x = sq(least) - sq(height);
    let r = x.isqrt();
    i64::try_from(r + u128::from(r * r < x)).ok()
}

/// The distance through the board, whole picometres of it: with no bound,
/// never the rule or more where it is under the rule.
fn through_pm(gap_pm: i64, height: i64) -> i64 {
    let sq = |x: u128| x * x;
    let (g, h) = (gap_pm.unsigned_abs(), height.unsigned_abs());
    let root = (sq(u128::from(g)) + sq(u128::from(h) * 1000)).isqrt();
    i64::try_from(root).unwrap_or(i64::MAX)
}

/// The distance through the board of copper `flat` apart across it.
fn through(flat: &Distance, height: i64) -> Distance {
    let pm = through_pm(flat.pm, height);
    Distance {
        nm: (pm + 500) / 1000,
        pm,
        ..*flat
    }
}

/// Whether copper `flat` apart across the board keeps `least` after all: a
/// gap under [`across`]'s, which is rounded up, may still be over the root
/// by less than a nanometre. An exact gap is a whole number of them and
/// never is; the picometres' last is their rounding, so one over the root
/// by about a picometre is still a finding.
fn kept(flat: &Distance, height: i64, least: i64) -> bool {
    !flat.exact && flat.bound == 0 && through_pm(flat.pm - 1, height) >= least * 1000
}

/// One layer's copper of some net: its key, net, and what a rule asks of.
struct Piece<'a> {
    key: &'a Key,
    net: &'a str,
    subject: crate::query::Subject<'a>,
    sides: ApartSides,
}

impl Piece<'_> {
    /// Whether a rule names it: else only what it lies near can bind it.
    fn asks(&self) -> bool {
        self.sides.level || self.sides.first.contains(&true) || self.sides.second.contains(&true)
    }
}

/// Two pieces nearer than their rule.
struct Near<'a> {
    keys: [&'a Key; 2],
    flat: Distance,
    uncertain: bool,
    least: i64,
    source: String,
}

fn judge(
    c: &Connectivity,
    stackup: &Stackup,
    n: usize,
    rules: &Rules,
    imported: bool,
) -> Vec<Finding> {
    let Some(widest) = rules.widest_apart(Apart::Layers).filter(|w| *w > 0) else {
        return Vec::new();
    };
    let _stage = crate::profile::stage("drc.layer_clearance");
    let layout = &c.built.layout;
    let at = |l: usize| {
        let name = format!("copper.{}", CopperLayer::at(l, n).short());
        layout.layers.iter().position(|x| x.name == name)
    };
    // The layer pairs a rule can reach through the board at all.
    let pairs: Vec<(usize, usize, i64, i64)> = (0..n)
        .flat_map(|a| (a + 1..n).map(move |b| (a, b)))
        .filter_map(|(a, b)| {
            let h = height(stackup, a, b)?;
            Some((a, b, h, across(widest, h)?))
        })
        .collect();
    if pairs.is_empty() {
        return Vec::new();
    }
    let on: Vec<BTreeMap<&Key, Piece>> = (0..n)
        .into_par_iter()
        .map(|l| {
            let Some(li) = at(l) else {
                return BTreeMap::new();
            };
            (layout.items.iter())
                .filter(|(_, it)| it.layer == li)
                .filter_map(|(key, it)| {
                    let net = it.net.as_deref()?;
                    let subject = subject_of(c, rules, key, li);
                    let sides = rules.apart_sides(Apart::Layers, &subject);
                    Some((
                        key,
                        Piece {
                            key,
                            net,
                            subject,
                            sides,
                        },
                    ))
                })
                .collect()
        })
        .collect();
    (pairs.par_iter())
        .flat_map_iter(|&(a, b, h, reach)| {
            let near = pair(c, rules, (&on[a], &on[b]), (at(a), at(b)), h, reach);
            let mut by: BTreeMap<[&str; 2], Vec<Near>> = BTreeMap::new();
            for x in near {
                let mut nets = [on[a][x.keys[0]].net, on[b][x.keys[1]].net];
                nets.sort_unstable();
                by.entry(nets).or_default().push(x);
            }
            let layers = [a, b].map(|l| CopperLayer::at(l, n).short());
            by.into_values()
                .map(|all| say(c, &layers, h, all, imported))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Every two pieces of two nets on two layers `h` apart nearer than their
/// rule, in the keys' order.
fn pair<'a>(
    c: &Connectivity,
    rules: &Rules,
    (on_a, on_b): (&BTreeMap<&'a Key, Piece<'a>>, &BTreeMap<&'a Key, Piece<'a>>),
    (la, lb): (Option<usize>, Option<usize>),
    h: i64,
    reach: i64,
) -> Vec<Near<'a>> {
    let (Some(la), Some(lb)) = (la, lb) else {
        return Vec::new();
    };
    // Asked from every piece a rule names, on either layer.
    let from = |on: &BTreeMap<&'a Key, Piece<'a>>, other: usize| -> Vec<(&'a Key, Vec<Key>)> {
        let asks: Vec<&Piece> = on.values().filter(|p| p.asks()).collect();
        (asks.par_iter())
            .map(|p| (p.key, c.copper.beside(p.key, other, reach)))
            .collect()
    };
    let mut met: BTreeSet<(&Key, &Key)> = BTreeSet::new();
    for (k, near) in from(on_a, lb) {
        met.extend((near.iter()).filter_map(|o| Some((k, *on_b.get_key_value(o)?.0))));
    }
    for (k, near) in from(on_b, la) {
        met.extend((near.iter()).filter_map(|o| Some((*on_a.get_key_value(o)?.0, k))));
    }
    let judged: Vec<([&Key; 2], i64, String, i64)> = (met.into_iter())
        .filter_map(|(ka, kb)| {
            let (x, y) = (&on_a[ka], &on_b[kb]);
            if x.net == y.net || !x.sides.binds(&y.sides) {
                return None;
            }
            let (least, source) = rules.apart_of(Apart::Layers, &x.subject, &y.subject)?;
            Some(([ka, kb], least, source, across(least, h)?))
        })
        .collect();
    let ask: Vec<(Key, Key, i64)> = (judged.iter())
        .map(|([a, b], _, _, below)| ((*a).clone(), (*b).clone(), *below))
        .collect();
    let gaps = (c.copper).flat_gaps(&ask, |i, flat| !kept(flat, h, judged[i].1));
    (judged.into_iter())
        .zip(gaps)
        .filter_map(|((keys, least, source, _), gap)| {
            let (flat, verdict) = gap?;
            Some(Near {
                keys,
                flat,
                uncertain: verdict != Verdict::Yes,
                least,
                source,
            })
        })
        .collect()
}

/// The finding of two nets and two layers: where they are nearest, a
/// certain place before an uncertain one, and how many places there are.
fn say(c: &Connectivity, layers: &[String; 2], h: i64, all: Vec<Near>, imported: bool) -> Finding {
    let places = all.len();
    let x = (all.into_iter())
        .min_by_key(|x| (x.uncertain, x.flat.pm))
        .expect("a place");
    let board = c.built.board.as_str();
    let distance = through(&x.flat, h);
    // Each net there, its layer's in the layers' order.
    let nets = (x.keys).map(|k| {
        c.copper
            .item(k)
            .and_then(|i| i.net.as_deref())
            .unwrap_or("")
    });
    let [a, b] = nets.map(|n| c.built.net_name(n));
    let mut message = format!(
        "nets {a} on {} and {b} on {} are {} apart through the board, under their {} layer clearance",
        layers[0],
        layers[1],
        figure_mm(&distance, x.least),
        crate::textconv::mm(x.least)
    );
    if places > 1 {
        message += &format!(", in {places} places");
    }
    if x.uncertain {
        message += " (too close to say)";
    }
    if imported {
        message += "; the layers' heights come from the board's import, which may have had to assume them: check the stackup";
    }
    let mut details = json!({
        "nets": nets,
        "layers": layers,
        "distance_nm": distance.nm,
        "height_nm": h,
        "gap_nm": x.flat.nm,
        "min_nm": x.least,
        "points": [[x.flat.a.x, x.flat.a.y], [x.flat.b.x, x.flat.b.y]],
        "items": x.keys.map(|k| c.built.reference(k)),
        "places": places,
        "rule": x.source,
    });
    finer(&mut details, &distance, x.least);
    if x.uncertain {
        details["uncertain"] = json!(true);
    }
    if imported {
        details["stackup_imported"] = json!(true);
    }
    finding(
        Code::DrcLayerClearance,
        Severity::Error,
        board,
        vec![
            format!("{board}:net:{}", nets[0]),
            format!("{board}:net:{}", nets[1]),
            format!("{board}:layer/{}", layers[0]),
            format!("{board}:layer/{}", layers[1]),
        ],
        message,
        details,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::shapes::BoardShapes;
    use crate::board::{connect, preset, stackup};
    use ryu_board::geom::Point;
    use serde_json::Value;

    const MM: i64 = 1_000_000;

    fn rules(v: Value) -> Rules {
        Rules::from_parts(
            std::sync::Arc::new(preset::JLC_4L.clone()),
            Some(serde_json::from_value(v).unwrap()),
            Default::default(),
        )
    }

    /// `hv` against `lv`.
    fn hv(least: i64) -> Rules {
        rules(json!({"classes": {}, "scoped": {"z": {"priority": 1,
            "scope": {"net": "hv"}, "scope2": {"net": "lv"},
            "set": {"layer_clearance_nm": least}}}}))
    }

    fn four() -> Stackup {
        stackup::even(&preset::JLC_4L, 4).unwrap()
    }

    fn said(s: &BoardShapes, r: &Rules) -> Vec<Finding> {
        judge(&connect::connect("b", s), &four(), 4, r, false)
    }

    /// Two 0.2 mm tracks along x, on the layers named, `dy` between their
    /// middles.
    fn tracks(on: [usize; 2], dy: i64) -> BoardShapes {
        let mut s = crate::board::testing::board(20 * MM, 10 * MM);
        s.layers(4);
        for (id, net, l, y) in [("a", "hv", on[0], 3 * MM), ("b", "lv", on[1], 3 * MM + dy)] {
            s.track(
                id,
                net,
                CopperLayer::at(l, 4),
                200_000,
                &[(2 * MM, y), (9 * MM, y)],
            );
        }
        s
    }

    /// #2383: straight over, the distance is the height; off to the side
    /// it is the root of the squares, judged to the nanometre; copper of
    /// one net, a pair of layers too far apart, and no rule say nothing.
    #[test]
    fn copper_on_two_layers_keeps_its_distance() {
        let h = height(&four(), 0, 1).unwrap();
        let over = tracks([0, 1], 0);
        assert!(said(&over, &hv(h)).is_empty(), "exactly the rule is clean");
        let f = said(&over, &hv(h + 1));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(
            (f[0].code, f[0].severity),
            (Code::DrcLayerClearance, Severity::Error)
        );
        assert_eq!(
            f[0].refs,
            ["b:layer/in1", "b:layer/top", "b:net:hv", "b:net:lv"]
        );
        let d = &f[0].details;
        assert_eq!(d["distance_nm"], json!(h));
        assert_eq!((&d["gap_nm"], &d["height_nm"]), (&json!(0), &json!(h)));
        assert_eq!(
            (&d["nets"], &d["layers"]),
            (&json!(["hv", "lv"]), &json!(["top", "in1"]))
        );
        assert_eq!((&d["places"], &d["min_nm"]), (&json!(1), &json!(h + 1)));
        // To the side: 3-4-5 on the height.
        let (gap, least) = (h * 4 / 3, h * 5 / 3);
        assert_eq!(h % 3, 0, "{h}");
        assert!(said(&tracks([0, 1], 200_000 + gap), &hv(least)).is_empty());
        let f = said(&tracks([0, 1], 200_000 + gap - 1), &hv(least));
        assert_eq!(f[0].details["gap_nm"], json!(gap - 1), "{f:?}");
        // The rule names both nets, either way round, and the widest pair
        // of layers is past it.
        let turned = tracks([1, 0], 0);
        assert_eq!(said(&turned, &hv(h + 1)).len(), 1);
        assert!(said(&tracks([0, 2], 0), &hv(h + 1)).is_empty());
        let deep = height(&four(), 0, 2).unwrap();
        assert!(deep > h);
        assert_eq!(said(&tracks([0, 2], 0), &hv(deep + 1)).len(), 1);
        assert!(said(&over, &rules(json!({"classes": {}}))).is_empty());
        let mut one = tracks([0, 1], 0);
        one.track(
            "c",
            "hv",
            CopperLayer::at(2, 4),
            200_000,
            &[(2 * MM, 3 * MM), (9 * MM, 3 * MM)],
        );
        assert_eq!(said(&one, &hv(h + 1)).len(), 2, "c is over b alone");
    }

    /// #2812: a drilled track at exactly its rule is clean, and a
    /// nanometre under it is a certain finding at its own distance.
    #[test]
    fn a_drilled_track_keeps_its_distance() {
        let h = height(&four(), 0, 1).unwrap();
        let gap = h * 4 / 3;
        for x in 0..20 {
            // Past a's end, so the via's own copper is further off; off
            // the nanometres a polygon's corner would fall on.
            let end = 9 * MM + 400_000 + 12_345 * x;
            let board = |gap: i64| {
                let mut s = crate::board::testing::board(20 * MM, 10 * MM);
                s.layers(4);
                let y = 3 * MM + 200_000 + gap;
                let top = [(2 * MM, 3 * MM), (8 * MM + 403_397, 3 * MM)];
                s.track("a", "hv", CopperLayer::at(0, 4), 200_000, &top);
                let under = [(2 * MM, y), (end, y)];
                s.track("b", "lv", CopperLayer::at(1, 4), 200_000, &under);
                s.via("v", "lv", (end, y), 300_000, 600_000);
                s
            };
            let f = said(&board(gap), &hv(h * 5 / 3));
            assert!(f.is_empty(), "{x}: {f:?}");
            let f = said(&board(gap - 1), &hv(h * 5 / 3));
            assert_eq!(f.len(), 1, "{x}: {f:?}");
            assert_eq!(f[0].details["gap_nm"], json!(gap - 1), "{x}");
            assert_eq!(f[0].details.get("uncertain"), None, "{x}");
        }
    }

    /// A distance a fraction of a nanometre under its rule says so, and
    /// one a fraction over it is clean, though both round to it (#2791).
    #[test]
    fn a_fraction_of_a_nanometre_is_told() {
        let h = height(&four(), 0, 1).unwrap();
        // Two tracks' ends, seen flat: the gap is their middles' less a
        // track's width.
        let board = |dy: i64| {
            let mut s = crate::board::testing::board(20 * MM, 10 * MM);
            s.layers(4);
            let (x, y) = (9 * MM, 3 * MM);
            let top = [(2 * MM, y), (x, y)];
            s.track("a", "hv", CopperLayer::at(0, 4), 200_000, &top);
            let under = [(x + 300_000, y + dy), (x + 5 * MM, y + dy)];
            s.track("b", "lv", CopperLayer::at(1, 4), 200_000, &under);
            s
        };
        let (mut under, mut over) = (0, 0);
        for dy in 10_000..10_400 {
            let gap = ryu_math::hypot(300_000.0, dy as f64) - 200_000.0;
            let through = ryu_math::hypot(gap, h as f64);
            let part = through - through.floor();
            let rule = through.round() as i64;
            let f = said(&board(dy), &hv(rule));
            if part > 0.51 && part < 0.99 {
                under += 1;
                assert_eq!(f.len(), 1, "{dy}");
                let d = &f[0].details;
                assert_eq!(d["distance_nm"], json!(rule), "{dy}");
                let pm = d["distance_pm"].as_i64().expect("picometres");
                assert!(pm < rule * 1000 && pm > rule * 1000 - 500, "{dy}: {pm}");
                let said = format!("{}", pm as f64 / 1e9);
                assert!(f[0].message.contains(&said), "{said}: {}", f[0].message);
            } else if part > 0.01 && part < 0.49 {
                over += 1;
                assert!(f.is_empty(), "{dy}: {f:?}");
            }
        }
        assert!(under > 50 && over > 50, "{under} {over}");
    }

    /// One pad of two discs, one a fraction of a nanometre over the rule
    /// and the other as much under, both the same whole nanometre: the one
    /// over it, though first, doesn't hide the other.
    #[test]
    fn a_piece_over_the_rule_does_not_hide_one_under_it() {
        use std::sync::Arc;
        let h = height(&four(), 0, 1).unwrap();
        let (x, y) = (9 * MM, 5 * MM);
        // The gap from a 0.1 mm track's round end to a 0.2 mm disc.
        let gap = |dy: i64| ryu_math::hypot(260_000.0, dy as f64) - 150_000.0;
        let mut told = 0;
        for i in 0..3_000 {
            let (over, under) = (150_000 + i, 149_999 + i);
            let rule = ryu_math::hypot(gap(over), h as f64).floor();
            let root = ryu_math::sqrt(rule * rule - (h as f64) * (h as f64));
            let clear = |d: f64| (d - root).abs() > 0.01;
            if gap(under) >= root
                || gap(over) >= root.ceil()
                || gap(over).round() != gap(under).round()
                || !clear(gap(over))
                || !clear(gap(under))
            {
                continue;
            }
            told += 1;
            let mut s = crate::board::testing::board(20 * MM, 10 * MM);
            s.layers(4);
            s.smd("u1", "1", (x - 260_000, y), (200_000, 200_000), Some("hv"));
            let disc =
                |dy: i64| super::super::shapes::disc(Point::new(x - 260_000, y + dy), 200_000);
            let mut both = disc(over);
            both.parts.extend(disc(-under).parts);
            s.pads[0].copper = Arc::new(both);
            s.relayer();
            let end = [(x, y), (x + 5 * MM, y)];
            s.track("t", "lv", CopperLayer::at(1, 4), 100_000, &end);
            let f = said(&s, &hv(rule as i64));
            assert_eq!(f.len(), 1, "{i}");
            assert_eq!(f[0].details.get("uncertain"), None, "{i}");
            let side = (f[0].details["points"][0][1].as_i64().unwrap() - y).signum();
            assert_eq!(side, -1, "{i}: the lower disc's");
        }
        assert!(told > 50, "{told}");
    }

    /// A net under many of another's: one finding with the count, the
    /// same on one thread and eight; a level holds it against every net.
    #[test]
    fn many_places_are_one_finding() {
        let mut s = crate::board::testing::board(20 * MM, 10 * MM);
        s.layers(4);
        s.track(
            "p",
            "lv",
            CopperLayer::at(1, 4),
            6 * MM,
            &[(MM, 5 * MM), (19 * MM, 5 * MM)],
        );
        for i in 0..5 {
            let x = (3 + 2 * i) * MM;
            s.track(
                &format!("t{i}"),
                "hv",
                CopperLayer::Top,
                200_000,
                &[(x, 4 * MM), (x, 6 * MM)],
            );
        }
        s.track(
            "o",
            "other",
            CopperLayer::Top,
            200_000,
            &[(15 * MM, 4 * MM), (15 * MM, 6 * MM)],
        );
        let h = height(&four(), 0, 1).unwrap();
        let run = |r: &Rules, threads: usize| {
            (rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap())
            .install(|| said(&s, r))
        };
        let f = run(&hv(h + 1), 1);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].details["places"], json!(5));
        assert!(f[0].message.ends_with(", in 5 places"), "{}", f[0].message);
        assert_eq!(f, run(&hv(h + 1), 8));
        let all = run(
            &rules(json!({"classes": {}, "defaults": {"layer_clearance_nm": h + 1}})),
            8,
        );
        assert_eq!(all.len(), 2, "{all:?}");
    }

    /// The gap across the board is rounded up, so nothing under its rule
    /// is let through; the distance said is the nearest nanometre's.
    #[test]
    fn the_root_is_taken_exactly() {
        assert_eq!(
            (across(5, 3), across(3, 3), across(2, 3)),
            (Some(4), None, None)
        );
        assert_eq!(across(6, 3), Some(6), "root 27 is 5.196");
        let pm = |gap: i64, h| through_pm(gap * 1000, h);
        assert_eq!((pm(4, 3), pm(1, 1), pm(0, 7)), (5_000, 1_414, 7_000));
        assert_eq!(pm(2, 2), 2_828);
        let far = 1_000_000_000;
        assert_eq!(across(far, 0), Some(far));
    }
}
