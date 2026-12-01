//! Controlled tracks judged (design 1036, ryueda 8.C): every segment of
//! a net with an impedance target against it (`drc_impedance`; a pair's
//! half only where it runs coupled with the other, never its fan-outs),
//! and its reference copper under it (`drc_reference_void`), with the
//! warnings that say why a track can't be judged (`impedance_no_data`,
//! `impedance_unreachable`, `impedance_out_of_range`). A board without
//! targets judges nothing and costs nothing (the buck's rule-change bar).

use ryu_board::geom::{Edge, Pen, Rect, Stroke};
use ryu_board::impedance as z;
use ryu_board::shape::{Part, Piece, Shape};
use ryu_copper::layout::Layout;
use ryu_copper::measure::Verdict;
use ryu_copper::poly::{self, Polygons, flatten_shape, merge_layer};
use serde_json::json;

use super::drc::{Finding, finding};
use super::layout::Key;
use super::pairs::edges;
use super::rules::{Rules, Solved};
use super::shapes::{BoardShapes, TrackInfo};
use crate::error::Code;
use crate::fault::Severity;

/// The layers a track on `l` of `n` is referenced to, with the
/// dielectric's thickness to each.
fn references(g: &z::Geometry, l: usize, n: usize) -> Vec<(usize, f64)> {
    match *g {
        z::Geometry::Microstrip { h, .. } => vec![(if l == 0 { 1 } else { n - 2 }, h)],
        z::Geometry::Stripline { h1, h2, .. } => vec![(l - 1, h1), (l + 1, h2)],
    }
}

fn stroke(path: Vec<Edge>, w: i64) -> Shape {
    Shape {
        parts: vec![Part {
            polarity: ryu_board::model::Polarity::Positive,
            piece: Piece::Stroke(Stroke {
                path,
                pen: Pen::Round(w),
            }),
        }],
        ..Shape::default()
    }
}

/// A track's stroke grown by `h` each side, as polygons.
fn grown(t: &TrackInfo, h: f64) -> Polygons {
    let shape = stroke(edges(t), t.width_nm + 2 * (h as i64));
    merge_layer(&flatten_shape(&shape, &ryu_copper::fill::opts()), &[])
}

fn meets(a: &Rect, b: &Rect) -> bool {
    a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y
}

/// The copper on layer `l` whose box meets `region`'s, as polygons: any
/// net's pads, tracks, vias and fills.
fn copper_near(layout: &Layout<Key>, l: usize, region: &Polygons) -> Polygons {
    let Some(b) = region.bounds() else {
        return Polygons::default();
    };
    let parts: Vec<_> = layout
        .items
        .values()
        .filter(|i| i.layer == l && i.shape.bounds().is_some_and(|x| meets(&x, &b)))
        .flat_map(|i| flatten_shape(&i.shape, &ryu_copper::fill::opts()))
        .collect();
    merge_layer(&parts, &[])
}

/// A segment judged: its model, its impedance in milliohms, and whether
/// its geometry is in the model's range.
pub type Judged = (z::Model, i64, bool);

/// Each segment of a controlled track: its index, and its model and
/// impedance in milliohms with whether its geometry is in the model's
/// range, or `None` where it isn't judged (a pair half's fan-out).
pub fn segments(
    rules: &Rules,
    g: &z::Geometry,
    net: &str,
    t: &TrackInfo,
    partner: &[&TrackInfo],
    n: usize,
) -> Vec<(usize, Option<Judged>)> {
    let w = t.width_nm as f64;
    let l = t.layer.index(n).unwrap_or(0);
    edges(t)
        .iter()
        .enumerate()
        .map(|(k, e)| {
            if !rules.pair_of.contains_key(net) {
                let (m, z0) = g.single(w);
                return (k, Some((m, z::mohm(z0), g.in_range(w, None))));
            }
            let this = TrackInfo {
                shape: stroke(vec![*e], t.width_nm),
                ..t.clone()
            };
            let gap = rules.pair_on(net, l).gap.value;
            let run = super::pairs::coupled(&[&this], partner, gap, n)
                .into_iter()
                .next();
            (
                k,
                run.map(|r| {
                    let s = r.gap_nm as f64;
                    let (m, zd) = g.diff(w, s);
                    (m, z::mohm(zd), g.in_range(w, Some(s)))
                }),
            )
        })
        .collect()
}

/// The impedance findings of a board.
pub fn judge(s: &BoardShapes, layout: &Layout<Key>, board: &str, rules: &Rules) -> Vec<Finding> {
    if rules.target_of.is_empty() || rules.lines.is_empty() {
        return Vec::new();
    }
    let _stage = crate::profile::stage("drc.impedance");
    let n = s.n();
    let mut out = Vec::new();
    for (net, &target) in &rules.target_of {
        let tol = rules.impedance_tolerance(Some(net));
        let partner: Vec<&TrackInfo> = match rules.pair_of.get(net) {
            Some((q, _)) => s.tracks.iter().filter(|t| &t.net == q).collect(),
            None => Vec::new(),
        };
        let mut warned: std::collections::BTreeSet<(&str, usize)> = Default::default();
        for t in s.tracks.iter().filter(|t| &t.net == net) {
            let Some(l) = t.layer.index(n).filter(|l| *l < rules.lines.len()) else {
                continue;
            };
            let lname = super::file::CopperLayer::at(l, n).short();
            let me = format!("{board}:track/{}", t.id);
            let g = match &rules.lines[l] {
                Ok(g) => *g,
                Err(e) => {
                    if warned.insert(("no_data", l)) {
                        out.push(finding(
                            Code::ImpedanceNoData,
                            Severity::Warning,
                            board,
                            vec![me.clone()],
                            format!(
                                "net {net}'s track on {lname} lies over a dielectric with no εr (stackup entry {}): its impedance can't be computed",
                                e.entry
                            ),
                            json!({"net": net, "layer": lname, "entry": e.entry,
                                   "pointer": format!("/stackup/layers/{}", e.entry)}),
                        ));
                    }
                    continue;
                }
            };
            if let Some(Solved::Unreachable {
                closest_mohm,
                at_nm,
                solved,
                held,
                ..
            }) = rules.solved.get(&(net.clone(), l))
                && warned.insert(("unreachable", l))
            {
                let mut details = json!({"net": net, "layer": lname, "target_mohm": target,
                                         "closest_mohm": closest_mohm, "at_nm": at_nm,
                                         "solved": solved});
                if let Some(h) = held {
                    details["held"] = json!(super::rules::other_of(solved));
                    details["held_nm"] = json!(h.value);
                    details["held_source"] = json!(h.source);
                }
                out.push(finding(
                    Code::ImpedanceUnreachable,
                    Severity::Warning,
                    board,
                    vec![me.clone()],
                    unreachable_message(
                        &lname,
                        net,
                        target,
                        *closest_mohm,
                        *at_nm,
                        solved,
                        held.as_ref(),
                    ),
                    details,
                ));
            }
            // The worst judged segment of this track.
            let mut worst: Option<(usize, i64, &'static str)> = None;
            let mut out_of_range = None;
            for (k, judged) in segments(rules, &g, net, t, &partner, n) {
                let Some((model, got, ok)) = judged else {
                    continue;
                };
                if !ok {
                    out_of_range = Some(model);
                    continue;
                }
                let off = (got - target).abs();
                if (off as i128) * 1_000_000 > (target as i128) * (tol.value as i128)
                    && worst.is_none_or(|(_, g0, _)| off > (g0 - target).abs())
                {
                    worst = Some((k, got, model.name()));
                }
            }
            if let Some(model) = out_of_range
                && warned.insert(("out_of_range", l))
            {
                out.push(finding(
                    Code::ImpedanceOutOfRange,
                    Severity::Warning,
                    board,
                    vec![me.clone()],
                    format!(
                        "net {net}'s track on {lname} is outside the {} model's range ({}): not judged",
                        model.name(),
                        model.range()
                    ),
                    json!({"net": net, "layer": lname, "model": model.name(), "range": model.range()}),
                ));
            }
            if let Some((k, got, model)) = worst {
                out.push(finding(
                    Code::DrcImpedance,
                    Severity::Error,
                    board,
                    vec![me.clone()],
                    format!(
                        "track {} of net {net} is {:.3} Ω on {lname}, off its {:.3} Ω by more than {} ppm",
                        t.id,
                        got as f64 / 1000.0,
                        target as f64 / 1000.0,
                        tol.value
                    ),
                    json!({"net": net, "layer": lname, "segment": k, "impedance_mohm": got,
                           "target_mohm": target, "tolerance_ppm": tol.value,
                           "high": got > target, "model": model}),
                ));
            }
            // Its reference copper.
            for (r, h) in references(&g, l, n) {
                let region = grown(t, h);
                let v = poly::covers(&copper_near(layout, r, &region), &region);
                if v != Verdict::Yes {
                    let rname = super::file::CopperLayer::at(r, n).short();
                    out.push(finding(
                        Code::DrcReferenceVoid,
                        Severity::Error,
                        board,
                        vec![me.clone(), format!("{board}:layer/{rname}")],
                        format!(
                            "track {} of net {net} on {lname} isn't covered by copper on {rname} within {} nm of it",
                            t.id, h as i64
                        ),
                        json!({"net": net, "layer": lname, "reference": rname,
                               "uncertain": v == Verdict::Uncertain}),
                    ));
                }
            }
        }
    }
    out
}

/// `impedance_unreachable`'s message (#1284): what the solve searched,
/// what it held and at what, the closest it came, and for a pair the way
/// out.
fn unreachable_message(
    lname: &str,
    net: &str,
    target: i64,
    closest_mohm: i64,
    at_nm: i64,
    solved: &str,
    held: Option<&super::rules::Resolved>,
) -> String {
    let ohm = |m: i64| format!("{:.3} Ω", m as f64 / 1000.0);
    let mm = |nm: i64| format!("{} mm", nm as f64 / 1_000_000.0);
    match held {
        None => format!(
            "no {solved} on {lname} meets net {net}'s {}: the closest the rules allow is {} at a {solved} of {}",
            ohm(target),
            ohm(closest_mohm),
            mm(at_nm)
        ),
        Some(h) => format!(
            "no {solved} on {lname} meets net {net}'s {} with the {} held at {} ({}): the closest is {} at a {solved} of {}; set pair.width or pair.gap for its class to hold the other",
            ohm(target),
            super::rules::other_of(solved),
            mm(h.value),
            h.source,
            ohm(closest_mohm),
            mm(at_nm)
        ),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::board::pairs::tests::track;
    use ryu_board::model::Side;
    use ryu_copper::layout::{Item, Layer};
    use std::collections::BTreeMap;

    fn controlled_on(s: &crate::board::stackup::Stackup) -> Rules {
        let mut r = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_4L.clone()),
            None,
            BTreeMap::new(),
        );
        r.target_of.insert("sig".into(), 50_000);
        r.with_stackup(s)
    }

    #[test]
    fn an_unreachable_message_names_what_was_held_and_what_was_searched() {
        // #1284: the buck's BOOT/PH pair at 90 Ω.
        let held = super::super::rules::Resolved {
            value: 200_000,
            source: "preset:jlc-4l".into(),
        };
        assert_eq!(
            unreachable_message("top", "boot", 90_000, 97_792, 90_000, "gap", Some(&held)),
            "no gap on top meets net boot's 90.000 Ω with the width held at 0.2 mm \
             (preset:jlc-4l): the closest is 97.792 Ω at a gap of 0.09 mm; set \
             pair.width or pair.gap for its class to hold the other"
        );
        assert_eq!(
            unreachable_message("top", "sig", 5_000, 20_000, 3_000_000, "width", None),
            "no width on top meets net sig's 5.000 Ω: the closest the rules allow \
             is 20.000 Ω at a width of 3 mm"
        );
    }

    fn controlled() -> Rules {
        controlled_on(&crate::board::preset::jlc_4l_stackup())
    }

    fn layout(items: Vec<(usize, Shape)>) -> Layout<Key> {
        let mut l = Layout {
            layers: (0..4)
                .map(|i| Layer {
                    name: crate::board::stackup::names(4)[i].clone(),
                    side: Side::Top,
                    copper: true,
                })
                .collect(),
            ..Layout::default()
        };
        for (k, (layer, shape)) in items.into_iter().enumerate() {
            l.items.insert(
                Key::Track(format!("plane{k}")),
                Item {
                    layer,
                    shape,
                    net: Some("rail:gnd".into()),
                },
            );
        }
        l
    }

    fn judge_tracks(
        rules: Rules,
        tracks: Vec<TrackInfo>,
        items: Vec<(usize, Shape)>,
    ) -> Vec<Finding> {
        let s = BoardShapes {
            tracks,
            copper_layers: 4,
            ..Default::default()
        };
        judge(&s, &layout(items), "b", &rules)
    }

    pub(crate) fn rect(x0: i64, y0: i64, x1: i64, y1: i64) -> Shape {
        let r = ryu_board::geom::Point::new;
        Shape {
            parts: vec![Part {
                polarity: ryu_board::model::Polarity::Positive,
                piece: Piece::Region(ryu_board::geom::Region {
                    outer: ryu_board::geom::Contour::new(vec![
                        Edge::line(r(x0, y0), r(x1, y0)),
                        Edge::line(r(x1, y0), r(x1, y1)),
                        Edge::line(r(x1, y1), r(x0, y1)),
                        Edge::line(r(x0, y1), r(x0, y0)),
                    ])
                    .unwrap(),
                    holes: Vec::new(),
                }),
            }],
            ..Shape::default()
        }
    }

    fn plane() -> (usize, Shape) {
        (1, rect(-1_000_000, -1_000_000, 7_000_000, 1_000_000))
    }

    #[test]
    fn a_track_at_its_solved_width_is_on_target() {
        let f = judge_tracks(
            controlled(),
            vec![track("t", "sig", 0, &[[0, 0], [5_000_000, 0]], 372_000)],
            vec![plane()],
        );
        assert!(f.is_empty(), "{f:?}");
    }

    #[test]
    fn a_narrow_track_is_off_target() {
        // 200 µm on top: 67.9 Ω against 50 ± 10 %.
        let f = judge_tracks(
            controlled(),
            vec![track("t", "sig", 0, &[[0, 0], [5_000_000, 0]], 200_000)],
            vec![plane()],
        );
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::DrcImpedance);
        assert_eq!(f[0].details["impedance_mohm"], 67_941);
        assert_eq!(f[0].details["high"], true);
        assert_eq!(f[0].details["model"], "microstrip");
    }

    #[test]
    fn a_track_with_no_plane_under_it_has_a_void() {
        let f = judge_tracks(
            controlled(),
            vec![track("t", "sig", 0, &[[0, 0], [5_000_000, 0]], 372_000)],
            vec![],
        );
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::DrcReferenceVoid);
        assert_eq!(f[0].details["reference"], "in1");
        // A plane short of the track's far end by a millimetre: a void.
        let short = (1, rect(-1_000_000, -1_000_000, 4_000_000, 1_000_000));
        let f = judge_tracks(
            controlled(),
            vec![track("t", "sig", 0, &[[0, 0], [5_000_000, 0]], 372_000)],
            vec![short],
        );
        assert!(f.iter().any(|x| x.code == Code::DrcReferenceVoid), "{f:?}");
    }

    #[test]
    fn a_dielectric_without_er_is_no_data() {
        let r = controlled_on(&crate::board::preset::JLC_2L.stackup());
        let f = judge_tracks(
            r,
            vec![track("t", "sig", 0, &[[0, 0], [5_000_000, 0]], 372_000)],
            vec![],
        );
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::ImpedanceNoData);
        assert_eq!(f[0].details["entry"], 1);
    }

    #[test]
    fn a_board_without_targets_judges_nothing() {
        let r = Rules::plain(&crate::board::preset::JLC_4L)
            .with_stackup(&crate::board::preset::jlc_4l_stackup());
        assert!(
            judge_tracks(
                r,
                vec![track("t", "sig", 0, &[[0, 0], [5_000_000, 0]], 200_000)],
                vec![]
            )
            .is_empty()
        );
    }
}
