//! Board lint's plane rules (ryueda 16.H), over the fills the check
//! holds. Whole-board rules, each cheap: no copper is grown or cut. Necks
//! open a whole fill, which is not, so [`necks`] is asked only where the
//! board's lint is, never by a write.

use super::super::drc::{BoardCheck, Ctx, Finding};
use super::super::pi;
use super::super::pour::PourInfo;
use super::super::shapes::BoardShapes;
use super::routing::far;
use super::{Lints, scoped};
use crate::error::Code;
use crate::query::Kind;
use rayon::prelude::*;
use ryu_board::geom::Point;
use ryu_copper::poly::Polygons;
use serde_json::json;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::PI;

pub(crate) fn run(c: &Ctx) -> Vec<Finding> {
    let ((mut out, b), (d, e)) = rayon::join(
        || {
            let fills: Vec<i128> = super::timed("pcb.fill_areas", || {
                c.shapes.pours.par_iter().map(|p| p.sums().area2).collect()
            });
            rayon::join(
                || super::timed("pcb.swiss_cheese", || cheese(c, &fills)),
                || super::timed("pcb.imbalance", || imbalance(c, &fills)),
            )
        },
        || {
            rayon::join(
                || super::timed("pcb.fragmented", || fragmented(c)),
                || super::timed("pcb.stitching", || stitching(c)),
            )
        },
    );
    out.extend(b);
    out.extend(d);
    out.extend(e);
    out
}

fn layer(l: usize, n: usize) -> String {
    super::super::file::CopperLayer::at(l, n).short()
}

/// `pcb_plane_fragmented`: a pour whose fill is in more than one piece,
/// each past the first a unit. Its necks are added by [`necks`].
fn fragmented(c: &Ctx) -> Vec<Finding> {
    let n = c.shapes.n();
    c.shapes
        .pours
        .iter()
        .filter_map(|p| {
            let more = p.sums().pieces.saturating_sub(1) as i64;
            (more > 0).then(|| {
                super::found(
                    c,
                    Code::PcbPlaneFragmented,
                    vec![format!("{}:pour/{}", c.board, p.id)],
                    format!(
                        "pour {} of {} on {} fills in {} pieces",
                        p.id,
                        p.net,
                        layer(p.layer, n),
                        more + 1
                    ),
                    more,
                    more,
                    0,
                    "count",
                    json!({
                        "pour": p.id,
                        "layer": layer(p.layer, n),
                        "fragments": more,
                        "necks": [],
                    }),
                )
            })
        })
        .collect()
}

/// Each pour's necks under `neck_min_nm`, for the pours whose
/// `plane_neck_min` rule doesn't have DRC find them: by the pour's
/// reference, with its layer, net and the necks' places.
pub(crate) type Necks = BTreeMap<String, (String, String, Vec<Point>)>;

/// The board's [`Necks`]: a morphological opening of every fill, so slow
/// (seconds on a dense plane), and kept by the check that holds the fills.
pub(crate) fn necks(c: &BoardCheck, lints: &Lints) -> Necks {
    let code = super::name(Code::PcbPlaneFragmented);
    let least = lints.param(&code, "neck_min_nm");
    if least.most() <= 0 {
        return Necks::new();
    }
    let s = &c.shapes;
    let n = s.n();
    let subjects = scoped::Subjects::new(&c.rules, s, &s.id);
    s.pours
        .par_iter()
        .filter(|p| {
            let name = layer(p.layer, n);
            let mut subject = c.rules.subject_net(Some(p.net.as_str()));
            subject.kind = Some(if p.whole { Kind::Plane } else { Kind::Pour });
            subject.layer = Some(&name);
            c.rules.plane_neck_min_of(&subject).is_none()
        })
        .filter_map(|p| {
            let me = format!("{}:pour/{}", s.id, p.id);
            let least = least.value(|| subjects.object(&me).unwrap_or_default());
            if least <= 0 {
                return None;
            }
            let at: Vec<Point> = ryu_copper::fill::necks(&spokeless(s, p, least), least)
                .into_iter()
                .map(|k| k.at)
                .collect();
            (!at.is_empty()).then(|| (me, (layer(p.layer, n), p.net.clone(), at)))
        })
        .collect()
}

/// A pour's fill without the spokes of its thermal pads narrower than
/// `least` (#2677): a spoke is narrow on purpose, and no neck of the plane.
/// What lies within a thermal pad's gap is nothing but spokes, so that is
/// what goes; a neck between two pads' gaps stays.
fn spokeless<'a>(s: &BoardShapes, p: &'a PourInfo, least: i64) -> Cow<'a, Polygons> {
    use ryu_copper::poly;
    let o = ryu_copper::fill::opts();
    let gaps: BTreeMap<&str, i64> = (p.thermals.iter())
        .filter(|t| t.kept > 0 && t.spoke_nm < least)
        .map(|t| (t.pad.as_str(), t.gap_nm))
        .collect();
    if gaps.is_empty() {
        return Cow::Borrowed(&p.polygons);
    }
    let n = s.n();
    let pads = (s.pads.iter())
        .filter_map(|x| Some((*gaps.get(x.reference.as_str())?, x.copper_on(p.layer, n)?)));
    let vias = s.vias.iter().filter_map(|v| {
        let gap = gaps.get(format!("{}:via/{}", s.id, v.id).as_str())?;
        Some((*gap, v.copper_on(p.layer, n)?))
    });
    let mut cut = poly::Rings::default();
    for (gap, copper) in pads.chain(vias) {
        let flat = poly::merge_layer(&poly::flatten_shape(copper, &o), &[]);
        let r = poly::grow(&flat, gap, &o).rings();
        cut.bound = cut.bound.max(r.bound);
        cut.rings.extend(r.rings);
    }
    let cut = poly::simplify(&cut, poly::FillRule::NonZero);
    Cow::Owned(poly::difference(&p.polygons, &cut))
}

/// `pcb_swiss_cheese`: a pour whose voids take more than `share_max` of
/// what was drawn.
fn cheese(c: &Ctx, fills: &[i128]) -> Vec<Finding> {
    let shares = c
        .lint
        .param(&super::name(Code::PcbSwissCheese), "share_max");
    let n = c.shapes.n();
    c.shapes
        .pours
        .par_iter()
        .zip(fills)
        .filter_map(|(p, &fill)| {
            let drawn = p.drawn.area2();
            let void = drawn - fill;
            let me = format!("{}:pour/{}", c.board, p.id);
            let most = shares.value(|| c.subjects.object(&me).unwrap_or_default());
            if drawn <= 0 || void * 1000 <= drawn * i128::from(most) {
                return None;
            }
            let per = i64::try_from(void * 1000 / drawn).unwrap_or(1000);
            Some(super::found(
                c,
                Code::PcbSwissCheese,
                vec![me],
                format!(
                    "voids take {:.0} % of pour {} of {} on {}, past lint's {:.0} %",
                    per as f64 / 10.0,
                    p.id,
                    p.net,
                    layer(p.layer, n),
                    most as f64 / 10.0
                ),
                1,
                per,
                most,
                "per_mille",
                json!({"pour": p.id, "layer": layer(p.layer, n), "void_per_mille": per}),
            ))
        })
        .collect()
}

/// Twice a shape's area, its cleared parts taken away, overlaps counted
/// twice (a text's strokes meet at their ends).
fn drawn2(shape: &ryu_board::shape::Shape) -> i128 {
    let parts = ryu_copper::poly::flatten_shape(shape, &ryu_copper::fill::opts());
    let sum: i128 = parts
        .iter()
        .map(|(polarity, r)| {
            let a: i128 = r.rings.iter().map(|q| ryu_copper::poly::area2(q)).sum();
            match polarity {
                ryu_board::model::Polarity::Positive => a.abs(),
                ryu_board::model::Polarity::Negative => -a.abs(),
            }
        })
        .sum();
    sum.max(0)
}

/// Each layer's copper, square nanometres, estimated: its pours' fills,
/// the tracks, pads and vias of the nets not poured on it (a poured net's
/// lie in its pour, mostly, and overlaps are counted twice), and the copper
/// drawn on no net.
fn areas(c: &Ctx, fills: &[i128]) -> Vec<f64> {
    let s = c.shapes;
    let n = s.n();
    let mut area = vec![0.0f64; n];
    let mut poured: Vec<BTreeSet<&str>> = vec![BTreeSet::new(); n];
    for (p, fill) in s.pours.iter().zip(fills) {
        if p.layer < n {
            area[p.layer] += *fill as f64 / 2.0;
            poured[p.layer].insert(&p.net);
        }
    }
    for t in &s.tracks {
        let Some(l) = t.layer.index(n) else { continue };
        if !poured[l].contains(t.net.as_str()) {
            area[l] += t.length() * t.width_nm as f64;
        }
    }
    for p in &s.pads {
        let a = p.size[0] as f64 * p.size[1] as f64;
        let net = p.net.as_deref().unwrap_or_default();
        for l in (0..n).filter(|l| p.on(*l, n)) {
            if !poured[l].contains(net) {
                area[l] += a;
            }
        }
    }
    for v in &s.vias {
        for l in v.from..=v.to.min(n - 1) {
            if !poured[l].contains(v.net.as_str()) {
                let d = v.diameter_on(l) as f64;
                area[l] += PI / 4.0 * d * d;
            }
        }
    }
    // Copper of no net (ryueda 25.B): board drawings and parts' graphics.
    // Pours keep clear of it, so it is always beside them.
    let drawn: Vec<(usize, i128)> = s
        .copper_graphics
        .par_iter()
        .filter(|g| g.layer < n)
        .map(|g| (g.layer, drawn2(&g.shape)))
        .collect();
    for (l, a) in drawn {
        area[l] += a as f64 / 2.0;
    }
    area
}

/// `pcb_copper_imbalance`: two layers as far from the stack's middle, the
/// one with more than `ratio_max` times the other's copper.
fn imbalance(c: &Ctx, fills: &[i128]) -> Vec<Finding> {
    let n = c.shapes.n();
    if n < 2 {
        return Vec::new();
    }
    let most = c
        .lint
        .param(&super::name(Code::PcbCopperImbalance), "ratio_max")
        .whole()
        .value;
    let area = areas(c, fills);
    (0..n / 2)
        .filter_map(|l| {
            let m = n - 1 - l;
            let (a, b) = (area[l], area[m]);
            let (big, small) = (a.max(b), a.min(b));
            if big * 1000.0 <= small * most as f64 {
                return None;
            }
            // Capped where the sparser layer has next to nothing.
            let per = (big * 1000.0 / small.max(1.0)).min(1e6).round() as i64;
            let mm2 = |x: f64| x / 1e12;
            Some(super::found(
                c,
                Code::PcbCopperImbalance,
                vec![
                    format!("{}:layer/{}", c.board, layer(l, n)),
                    format!("{}:layer/{}", c.board, layer(m, n)),
                ],
                format!(
                    "{} holds about {:.0} mm² of copper and {} {:.0} mm², past lint's {:.1} times",
                    layer(l, n),
                    mm2(a),
                    layer(m, n),
                    mm2(b),
                    most as f64 / 1e3
                ),
                1,
                per,
                most,
                "per_mille",
                json!({
                    "layers": [layer(l, n), layer(m, n)],
                    "area_nm2": [a.round() as i64, b.round() as i64],
                    "ratio_per_mille": per,
                    "estimate": "pours plus copper outside them",
                }),
            ))
        })
        .collect()
}

/// The unstitched runs of a closed outline: each stretch longer than
/// `pitch` between the places the vias within `pitch` of it stand nearest,
/// in order from its first point; the whole outline when none does.
fn unstitched(ring: &[Point], vias: &[Point], pitch: i64) -> Vec<f64> {
    let k = ring.len();
    let mut starts = Vec::with_capacity(k);
    let mut total = 0.0;
    for i in 0..k {
        starts.push(total);
        total += far(ring[i], ring[(i + 1) % k]);
    }
    let mut at: Vec<f64> = vias
        .iter()
        .filter_map(|v| {
            (0..k)
                .map(|i| {
                    let m = ryu_route::leg::nearest_on(ring[i], ring[(i + 1) % k], *v);
                    (far(m, *v), starts[i] + far(ring[i], m))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)))
                .filter(|(d, _)| *d <= pitch as f64)
                .map(|x| x.1)
        })
        .collect();
    at.sort_by(f64::total_cmp);
    let Some((&first, &last)) = at.first().zip(at.last()) else {
        return Some(total)
            .filter(|t| *t > pitch as f64)
            .into_iter()
            .collect();
    };
    at.windows(2)
        .map(|w| w[1] - w[0])
        .chain([first + total - last])
        .filter(|g| *g > pitch as f64)
        .collect()
}

/// `pcb_stitching_sparse`: a fast net's via (a controlled net's or a
/// channel's) with no ground via within `reach_nm`, and each run longer
/// than `pitch_nm` along a ground pour's outline with none, where another
/// layer pours that ground too. Pours of one outline are judged once.
fn stitching(c: &Ctx) -> Vec<Finding> {
    let s = c.shapes;
    if s.vias.is_empty() && s.pours.is_empty() {
        return Vec::new();
    }
    let code = super::name(Code::PcbStitchingSparse);
    let reaches = c.lint.param(&code, "reach_nm");
    let pitches = c.lint.param(&code, "pitch_nm");
    // Every barrel of a ground net: a via's, and a through pad's.
    let mut barrels: BTreeMap<&str, Vec<Point>> = BTreeMap::new();
    for v in s.vias.iter().filter(|v| c.grounds.contains(&v.net)) {
        barrels.entry(&v.net).or_default().push(v.at);
    }
    for p in s.pads.iter().filter(|p| p.inner) {
        if let Some(n) = p.net.as_deref().filter(|n| c.grounds.contains(*n)) {
            barrels.entry(n).or_default().push(p.at);
        }
    }
    let mut out = Vec::new();
    // A channel names a net by its ID or its name, a pair by either half's.
    let channels: BTreeSet<&str> = c
        .files
        .channels
        .values()
        .filter_map(|x| x.item.as_ref().ok())
        .map(|x| x.net_name())
        .collect();
    let named = |n: &str| {
        channels.contains(n)
            || s.net_names
                .get(n)
                .is_some_and(|x| channels.contains(x.as_str()))
    };
    let fast = |n: &str| {
        c.rules.target_of.contains_key(n)
            || named(n)
            || c.rules.pair_of.get(n).is_some_and(|(q, _)| named(q))
    };
    if !c.grounds.is_empty() {
        for v in s.vias.iter().filter(|v| fast(&v.net)) {
            let near = barrels
                .values()
                .flatten()
                .map(|g| far(*g, v.at))
                .min_by(f64::total_cmp)
                .map(|d| (d + 0.5) as i64);
            let me = format!("{}:via/{}", c.board, v.id);
            let reach = reaches.value(|| c.subjects.object(&me).unwrap_or_default());
            if near.is_some_and(|d| d <= reach) {
                continue;
            }
            let mut d = json!({"via": v.id});
            let what = match near {
                Some(x) => {
                    d["gap_nm"] = json!(x);
                    format!(
                        "stands {:.2} mm from the nearest ground via",
                        x as f64 / 1e6
                    )
                }
                None => "has no ground via on the board to change layers with".into(),
            };
            out.push(super::found(
                c,
                Code::PcbStitchingSparse,
                vec![me],
                format!(
                    "net {}'s via {} {what}, past lint's {:.2} mm",
                    v.net,
                    v.id,
                    reach as f64 / 1e6
                ),
                1,
                near.unwrap_or(reach),
                reach,
                "nm",
                d,
            ));
        }
    }
    let n = s.n();
    let mut layers: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for p in s.pours.iter().filter(|p| c.grounds.contains(&p.net)) {
        layers.entry(&p.net).or_default().insert(p.layer);
    }
    let mut judged: BTreeSet<(&str, &[Point], i64)> = BTreeSet::new();
    for p in &s.pours {
        if layers.get(p.net.as_str()).is_none_or(|l| l.len() < 2) {
            continue;
        }
        let me = format!("{}:pour/{}", c.board, p.id);
        let pitch = pitches.value(|| c.subjects.object(&me).unwrap_or_default());
        let none = Vec::new();
        let vias = barrels.get(p.net.as_str()).unwrap_or(&none);
        let gaps: Vec<f64> = p
            .drawn
            .polygons
            .iter()
            .filter(|q| judged.insert((p.net.as_str(), &q.outer, pitch)))
            .flat_map(|q| unstitched(&q.outer, vias, pitch))
            .collect();
        let Some(worst) = gaps.iter().copied().max_by(f64::total_cmp) else {
            continue;
        };
        let worst = (worst + 0.5) as i64;
        out.push(super::found(
            c,
            Code::PcbStitchingSparse,
            vec![format!("{}:pour/{}", c.board, p.id)],
            format!(
                "ground pour {} on {} runs up to {:.1} mm along its edge with no ground via, in {} place{} past lint's {:.1} mm",
                p.id,
                layer(p.layer, n),
                worst as f64 / 1e6,
                gaps.len(),
                if gaps.len() == 1 { "" } else { "s" },
                pitch as f64 / 1e6
            ),
            gaps.len() as i64,
            worst,
            pitch,
            "nm",
            json!({"pour": p.id, "gap_nm": worst}),
        ));
    }
    out
}

/// The design's ground nets on the board: its rails at 0 V or named so.
pub(crate) fn grounds(
    p: &crate::project::Project,
    design: &crate::id::Id,
    nl: &crate::netlist::Netlist,
) -> BTreeSet<String> {
    nl.nets
        .iter()
        .filter_map(|n| {
            let r = p.conn.rails.get(n.rail.as_ref()?)?.item.as_ref().ok()?;
            let volts = pi::rail_volts(r.voltage.as_deref());
            (pi::is_ground(&r.name, volts) || pi::is_ground(&n.name, volts))
                .then(|| super::super::occ::local(design, &n.id))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::pour::PourInfo;
    use crate::board::rules::Rules;
    use crate::board::shapes::BoardShapes;
    use crate::board::shapes::tests::placed_on;
    use crate::board::testing::rect;
    use ryu_copper::poly::Polygons;

    const MM: i64 = 1_000_000;

    /// Rectangles `(x0, y0, x1, y1)` in millimetres, as copper.
    fn copper(of: &[(i64, i64, i64, i64)]) -> Polygons {
        let parts: Vec<_> = of
            .iter()
            .flat_map(|&(x0, y0, x1, y1)| {
                let at = Point::new((x0 + x1) * MM / 2, (y0 + y1) * MM / 2);
                ryu_copper::poly::flatten_shape(
                    &rect(at, (x1 - x0) * MM, (y1 - y0) * MM),
                    &ryu_copper::fill::opts(),
                )
            })
            .collect();
        ryu_copper::poly::merge_layer(&parts, &[])
    }

    pub(crate) fn pour(
        id: &str,
        net: &str,
        layer: usize,
        drawn: Polygons,
        fill: Polygons,
    ) -> PourInfo {
        let r = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_4L.clone()),
            None,
            Default::default(),
        );
        PourInfo {
            id: serde_json::from_value(json!(id)).unwrap(),
            net: net.into(),
            whole: true,
            layer,
            rules: r.pour(&crate::board::pour::Pour::whole(
                net,
                crate::board::file::CopperLayer::Inner(1),
            )),
            polygons: fill,
            drawn,
            regions: vec![],
            places: vec![],
            islands_removed: 0,
            uncertain: vec![],
            thermals: vec![],
            tiled: Default::default(),
            grown: Default::default(),
            summed: Default::default(),
            source: [0; 32],
            area: None,
            after: Vec::new(),
        }
    }

    /// The placed board on `layers` with its copper made anew by `lay`,
    /// given a ground net and a signal: `code`'s findings.
    fn found(
        layers: usize,
        code: Code,
        lay: impl Fn(&mut BoardShapes, &str, &str),
    ) -> Vec<Finding> {
        let (_d, mut p, id) = placed_on(layers, &[]);
        // A channel makes `fast` a fast net.
        let mut b = p.boards[&id].clone();
        let c = json!({"net": "fast", "from": {"pads": ["U1/1"]}, "to": {"pads": ["U2/1"]}});
        b.channels.insert(
            serde_json::from_value(json!("c1")).unwrap(),
            crate::library::Loaded {
                item: Ok(serde_json::from_value(c).unwrap()),
                faults: vec![],
            },
        );
        p.boards.insert(id.clone(), b);
        let b = &p.boards[&id];
        let base = crate::board::drc::check(&p, b).unwrap();
        let mut s = (*base.shapes).clone();
        s.pads.clear();
        s.vias.clear();
        s.tracks.clear();
        s.holes.clear();
        s.pours.clear();
        let file = b.board.item.as_ref().unwrap();
        let (nl, _) = crate::board::occ::occurrences(&p, &file.design).unwrap();
        let ground = grounds(&p, &file.design, &nl)
            .into_iter()
            .next()
            .expect("a ground");
        lay(&mut s, &ground, "sig");
        let conn = std::sync::Arc::new(crate::board::connect::connect("b", &s));
        crate::board::drc::check_with(&p, b, s.into(), conn, None, None, None)
            .unwrap()
            .lint
            .iter()
            .filter(|f| f.code == code)
            .map(|f| (**f).clone())
            .collect()
    }

    fn units(f: &[Finding]) -> Vec<(i64, i64)> {
        f.iter()
            .map(|f| {
                let n = |k: &str| f.details[k].as_i64().unwrap();
                (n("units"), n("measured"))
            })
            .collect()
    }

    #[test]
    fn a_pour_in_pieces() {
        let judge = |of: &[(i64, i64, i64, i64)]| {
            units(&found(4, Code::PcbPlaneFragmented, |s, g, _| {
                s.pours
                    .push(pour("p", g, 1, copper(&[(0, 0, 40, 40)]), copper(of)));
            }))
        };
        assert!(judge(&[(0, 0, 40, 40)]).is_empty());
        assert_eq!(judge(&[(0, 0, 18, 40), (20, 0, 40, 40)]), [(1, 1)]);
        assert_eq!(
            judge(&[(0, 0, 10, 40), (12, 0, 20, 40), (22, 0, 40, 40)]),
            [(2, 2)]
        );
    }

    /// Necks are found when the board's lint is asked, and join the
    /// pour's finding.
    #[test]
    fn a_pour_that_narrows() {
        let (_d, p, id) = placed_on(4, &[]);
        let base = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let judge = |link: i64, apart: bool, prefs: &super::super::Prefs| {
            // Two halves joined by a bridge `link` tenths of a millimetre
            // wide, and a third apart from them.
            let mut parts = vec![
                rect(Point::new(5 * MM, 5 * MM), 10 * MM, 10 * MM),
                rect(Point::new(17 * MM, 5 * MM), 10 * MM, 10 * MM),
                rect(Point::new(11 * MM, 5 * MM), 4 * MM, link * MM / 10),
            ];
            if apart {
                parts.push(rect(Point::new(35 * MM, 5 * MM), 10 * MM, 10 * MM));
            }
            let flat: Vec<_> = parts
                .iter()
                .flat_map(|r| ryu_copper::poly::flatten_shape(r, &ryu_copper::fill::opts()))
                .collect();
            let fill = ryu_copper::poly::merge_layer(&flat, &[]);
            let mut s = (*base.shapes).clone();
            s.pours = vec![pour("p", "sig", 1, fill.clone(), fill)];
            let conn = std::sync::Arc::new(crate::board::connect::connect("b", &s));
            let b = &p.boards[&id];
            let c = crate::board::drc::check_with(&p, b, s.into(), conn, None, None, None).unwrap();
            super::super::lint(&c, &prefs.clone().into(), &Default::default())
                .findings
                .iter()
                .filter(|f| f.code == Code::PcbPlaneFragmented)
                .map(|f| {
                    (
                        f.details["fragments"].as_i64().unwrap(),
                        f.details["necks"].as_array().unwrap().len(),
                        f.details["points"].as_i64().unwrap(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let d = super::super::Prefs::default();
        assert_eq!(judge(4, false, &d), [(0, 1, 2)]);
        assert!(judge(6, false, &d).is_empty());
        assert_eq!(judge(4, true, &d), [(1, 1, 4)]);
        let mut off = super::super::Prefs::default();
        off.params
            .entry("pcb_plane_fragmented".into())
            .or_default()
            .insert("neck_min_nm".into(), 0);
        assert!(judge(4, false, &off).is_empty());
    }

    /// #2677: a thermal pad's spokes aren't necks; a bridge as narrow
    /// beside it is.
    #[test]
    fn a_thermal_pads_spokes_are_no_necks() {
        let (_d, p, id) = placed_on(4, &[]);
        let base = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let judge = |thermal: bool, bridge: bool| {
            // Two halves, a pad in the 2 mm between them, and its spokes to
            // both; perhaps a bridge past it.
            let mut s = (*base.shapes).clone();
            let mut pad = (s.pads.iter())
                .find(|x| x.copper_on(0, 4).is_some())
                .unwrap()
                .clone();
            let at = Point::new(11 * MM, 5 * MM);
            let shape = std::sync::Arc::new(rect(at, MM, MM));
            pad.at = at;
            pad.size = [MM, MM];
            pad.net = Some("sig".into());
            pad.copper = shape.clone();
            pad.layers = vec![Some(shape), None, None, None];
            let mut parts = vec![
                rect(Point::new(5 * MM, 5 * MM), 10 * MM, 10 * MM),
                rect(Point::new(17 * MM, 5 * MM), 10 * MM, 10 * MM),
                rect(at, 3 * MM, MM / 4),
            ];
            if bridge {
                parts.push(rect(Point::new(11 * MM, 8 * MM), 4 * MM, MM / 4));
            }
            let flat: Vec<_> = (parts.iter())
                .flat_map(|r| ryu_copper::poly::flatten_shape(r, &ryu_copper::fill::opts()))
                .collect();
            let fill = ryu_copper::poly::merge_layer(&flat, &[]);
            let mut pour = pour("p", "sig", 0, fill.clone(), fill);
            if thermal {
                pour.thermals.push(crate::board::pour::Thermal {
                    pad: pad.reference.clone(),
                    kept: 2,
                    wanted: 2,
                    source: "ryueda".into(),
                    gap_nm: MM / 2,
                    spoke_nm: MM / 4,
                    gap_raised: None,
                    spoke_raised: None,
                });
            }
            s.pads = vec![pad];
            s.pours = vec![pour];
            let conn = std::sync::Arc::new(crate::board::connect::connect("b", &s));
            let b = &p.boards[&id];
            let c = crate::board::drc::check_with(&p, b, s.into(), conn, None, None, None).unwrap();
            necks(&c, &Lints::default())
                .get(&format!("{id}:pour/p"))
                .map_or(0, |x| x.2.len())
        };
        assert_eq!(judge(false, false), 1);
        assert_eq!(judge(true, false), 0);
        assert_eq!(judge(true, true), 1);
    }

    #[test]
    fn a_fast_nets_via_wants_a_ground_via_by_it() {
        let judge = |away: Option<i64>, net: &str| {
            found(4, Code::PcbStitchingSparse, |s, g, _| {
                let mut lay = |id: &str, net: &str, x: i64| {
                    let at = Point::new(x, 20 * MM);
                    let disc = std::sync::Arc::new(crate::board::shapes::disc(at, 600_000));
                    s.vias.push(crate::board::shapes::ViaInfo {
                        id: serde_json::from_value(json!(id)).unwrap(),
                        from: 0,
                        to: 3,
                        net: net.into(),
                        at,
                        drill_nm: 300_000,
                        diameter_nm: 600_000,
                        shape: disc.clone(),
                        locked: false,
                        layers: vec![Some(disc); 4],
                        diameters: vec![600_000; 4],
                        unused: Default::default(),
                        mask: crate::board::rules::ViaMask::Tented,
                    });
                };
                lay("v1", net, 20 * MM);
                if let Some(d) = away {
                    lay("g1", g, 20 * MM + d);
                }
            })
            .iter()
            .map(|f| (f.details["via"].clone(), f.details["gap_nm"].as_i64()))
            .collect::<Vec<_>>()
        };
        assert_eq!(
            judge(Some(1_500_000), "fast"),
            [(json!("v1"), Some(1_500_000))]
        );
        assert!(judge(Some(MM), "fast").is_empty(), "at the limit");
        assert!(judge(Some(800_000), "fast").is_empty());
        assert_eq!(judge(None, "fast"), [(json!("v1"), None)]);
        assert!(judge(Some(1_500_000), "slow").is_empty());
    }

    #[test]
    fn a_pour_mostly_voids() {
        let judge = |to: i64| {
            units(&found(4, Code::PcbSwissCheese, |s, g, _| {
                s.pours.push(pour(
                    "p",
                    g,
                    1,
                    copper(&[(0, 0, 40, 40)]),
                    copper(&[(0, 0, to, 40)]),
                ));
            }))
        };
        assert_eq!(judge(24), [(1, 400)]);
        assert!(judge(28).is_empty(), "30 % is the limit");
        assert!(judge(32).is_empty());
    }

    #[test]
    fn layers_alike_from_the_middle_out() {
        let judge = |top: i64, bottom: i64| {
            units(&found(4, Code::PcbCopperImbalance, |s, g, _| {
                for (i, l, w) in [("a", 0, top), ("b", 3, bottom)] {
                    if w > 0 {
                        let r = copper(&[(0, 0, w, 40)]);
                        s.pours.push(pour(i, g, l, r.clone(), r));
                    }
                }
            }))
        };
        assert_eq!(judge(40, 0), [(1, 1_000_000)], "nothing under it: capped");
        assert_eq!(judge(40, 10), [(1, 4000)]);
        assert!(judge(30, 10).is_empty(), "three times is the limit");
        assert!(judge(0, 0).is_empty());
    }

    #[test]
    fn unstitched_runs_of_an_outline() {
        let ring = [(0, 0), (20, 0), (20, 10), (0, 10)].map(|(x, y)| Point::new(x * MM, y * MM));
        let judge = |v: &[(i64, i64)]| -> Vec<i64> {
            let v: Vec<Point> = v.iter().map(|(x, y)| Point::new(x * MM, y * MM)).collect();
            unstitched(&ring, &v, 5 * MM)
                .into_iter()
                .map(|g| (g / 1e6).round() as i64)
                .collect()
        };
        assert_eq!(judge(&[]), [60], "all of it");
        assert_eq!(judge(&[(10, 1)]), [60]);
        assert_eq!(judge(&[(10, 1), (10, 9)]), [30, 30]);
        // One every 5 mm round it, inside by 1 mm but at the corners.
        let mut all: Vec<(i64, i64)> = (0..=4).flat_map(|i| [(i * 5, 0), (i * 5, 10)]).collect();
        all.extend([(0, 5), (20, 5)]);
        assert!(judge(&all).is_empty());
        all.retain(|p| *p != (10, 0));
        assert_eq!(judge(&all), [10]);
    }

    #[test]
    fn ground_pours_are_stitched_together() {
        let judge = |on: &[usize]| {
            units(&found(4, Code::PcbStitchingSparse, |s, g, _| {
                for l in on {
                    let r = copper(&[(0, 0, 40, 40)]);
                    s.pours.push(pour(&format!("p{l}"), g, *l, r.clone(), r));
                }
            }))
        };
        assert!(judge(&[1]).is_empty(), "nothing to stitch to");
        assert_eq!(judge(&[1, 3]), [(1, 160 * MM)], "one outline, once");
    }

    /// ryueda 25.B's copper drawings are copper of their layer: one alone
    /// unbalances the board, and its like opposite balances it again.
    #[test]
    fn a_copper_drawing_counts_in_its_layers_copper() {
        let judge = |on: &[usize]| {
            found(2, Code::PcbCopperImbalance, |s, _, _| {
                for &l in on {
                    s.copper_drawing(&format!("d{l}"), l, (10 * MM, 10 * MM), (4 * MM, 5 * MM));
                }
            })
        };
        assert!(judge(&[]).is_empty());
        let f = judge(&[0]);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].details["area_nm2"], json!([20 * MM * MM, 0]));
        assert!(judge(&[0, 1]).is_empty());
    }
}
