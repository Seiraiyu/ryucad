//! Picking (design 519, Pointing and highlighting): which stable
//! reference is under a sheet point, frontmost first, within `reach`
//! millimetres. On the CPU, over the scene the window already holds: the
//! daemon is asked nothing until a selection is shared.

use crate::core::scene::{Anchor, P, Scene, Shape};
use ryu_app::canvas::{bezier_at, inside, polyline_distance, segment_distance};

/// An owner kind's place in the picking order: lower is in front.
pub fn rank(kind: &str) -> u8 {
    match kind {
        "pin" => 0,
        "label" | "port" | "rail" => 1,
        "component" => 2,
        "net" | "bus" | "harness" => 3,
        "instance" => 4,
        "region" => 5,
        _ => 6,
    }
}

#[cfg(test)]
mod harness_rank {
    #[test]
    fn a_harness_ranks_with_nets_and_buses() {
        assert_eq!(super::rank("harness"), super::rank("bus"));
    }
}

/// The box a text covers: its width along, from a quarter of its size
/// below the baseline to three quarters above; turned a quarter
/// counterclockwise when vertical.
pub fn text_box(at: P, size: f64, width: f64, anchor: Anchor, vertical: bool) -> [P; 2] {
    let x0 = match anchor {
        Anchor::Start => 0.0,
        Anchor::Middle => -width / 2.0,
        Anchor::End => -width,
    };
    let (lo, hi) = ([x0, -0.25 * size], [x0 + width, 0.75 * size]);
    if vertical {
        [
            [at[0] - hi[1], at[1] + lo[0]],
            [at[0] - lo[1], at[1] + hi[0]],
        ]
    } else {
        [
            [at[0] + lo[0], at[1] + lo[1]],
            [at[0] + hi[0], at[1] + hi[1]],
        ]
    }
}

/// How far `p` is from box `b`: 0 inside.
pub fn box_distance(p: P, b: [P; 2]) -> f64 {
    let dx = (b[0][0] - p[0]).max(p[0] - b[1][0]).max(0.0);
    let dy = (b[0][1] - p[1]).max(p[1] - b[1][1]).max(0.0);
    ryu_math::hypot(dx, dy)
}

fn bounds(pts: &[P]) -> Option<[P; 2]> {
    let first = *pts.first()?;
    Some(pts.iter().fold([first, first], |[lo, hi], p| {
        [
            [lo[0].min(p[0]), lo[1].min(p[1])],
            [hi[0].max(p[0]), hi[1].max(p[1])],
        ]
    }))
}

fn rect_edges(r: [P; 2]) -> [P; 5] {
    [r[0], [r[1][0], r[0][1]], r[1], [r[0][0], r[1][1]], r[0]]
}

/// How far `p` is from what `shape` draws (its pen's half width taken
/// off); 0 inside a filled shape or a text's box.
pub fn distance(shape: &Shape, p: P) -> f64 {
    let pen = |d: f64, w: f64| (d - w / 2.0).max(0.0);
    match shape {
        Shape::Polyline {
            points,
            fill,
            width,
            ..
        } => {
            if fill.is_some() && bounds(points).is_some_and(|b| inside(p, b, 0.0)) {
                return 0.0;
            }
            pen(polyline_distance(p, points), *width)
        }
        Shape::Bus { points, width, .. } => pen(polyline_distance(p, points), *width),
        Shape::Circle {
            center,
            radius,
            fill,
            width,
            ..
        } => {
            let d = ryu_math::hypot(p[0] - center[0], p[1] - center[1]);
            if fill.is_some() && d <= *radius {
                0.0
            } else {
                pen((d - radius).abs(), *width)
            }
        }
        Shape::Arc {
            start,
            mid,
            end,
            width,
            ..
        } => pen(polyline_distance(p, &[*start, *mid, *end]), *width),
        Shape::Bezier { points, width, .. } => {
            let w = vec![1.0; points.len()];
            let line: Vec<P> = (0..=16)
                .map(|i| bezier_at(points, &w, f64::from(i) / 16.0))
                .collect();
            pen(polyline_distance(p, &line), *width)
        }
        Shape::Frame {
            rect,
            title_tab,
            width,
            ..
        } => {
            if title_tab.is_some_and(|t| inside(p, t, 0.0)) {
                return 0.0;
            }
            pen(polyline_distance(p, &rect_edges(*rect)), *width)
        }
        Shape::Text {
            at,
            size,
            anchor,
            vertical,
            width,
            ..
        } => box_distance(p, text_box(*at, *size, *width, *anchor, *vertical)),
        Shape::Image { rect, .. } => box_distance(p, *rect),
    }
}

/// The ghost (what only the compared revision draws) under `p` within
/// `reach`, nearest first.
pub fn pick_ghost(scene: &Scene, p: P, reach: f64) -> Option<String> {
    let mut best: Option<(f64, usize)> = None;
    for it in &scene.items {
        let Some(g) = it.ghost else { continue };
        if let Some(b) = scene.ghosts[g].boxed
            && !inside(p, b, reach)
        {
            continue;
        }
        let d = distance(&it.shape, p);
        if d <= reach && best.is_none_or(|(x, _)| d < x) {
            best = Some((d, g));
        }
    }
    best.map(|(_, g)| scene.ghosts[g].reference.clone())
}

/// The reference under `p`, frontmost first and nearest within a rank,
/// within `reach`; with `alt`, a pin's net instead of the pin.
pub fn pick(scene: &Scene, p: P, reach: f64, alt: bool) -> Option<String> {
    pick_kept(scene, p, reach, alt, &|_| true)
}

/// [`pick`], owners of kinds `keep` refuses passed over: the selection
/// filter (ryueda 19.C). `keep` takes a kind as the scene writes it
/// (`component`, `net`, `label`, …; `pin` for pins).
pub fn pick_kept(
    scene: &Scene,
    p: P,
    reach: f64,
    alt: bool,
    keep: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let mut best: Option<((u8, f64), String)> = None;
    let mut offer = |key: (u8, f64), r: &str| {
        if key.1 <= reach
            && best
                .as_ref()
                .is_none_or(|(b, _)| key.0 < b.0 || (key.0 == b.0 && key.1 < b.1))
        {
            best = Some((key, r.to_owned()));
        }
    };
    let pins: &[crate::core::scene::Pin] = if keep("pin") { &scene.pins } else { &[] };
    for pin in pins {
        let d = segment_distance(p, pin.base, pin.at);
        let r = match (&pin.net, alt) {
            (Some(net), true) => net.as_str(),
            _ => pin.reference.as_str(),
        };
        // A pin is in front only on its line (a third of the reach, 2
        // screen points); farther off it is a part's, nearest winning, so
        // a small part's body can be clicked between its pins.
        let rank = if d <= reach / 3.0 {
            rank("pin")
        } else {
            rank("component")
        };
        offer((rank, d), r);
    }
    for it in &scene.items {
        let Some(o) = it.owner.and_then(|i| scene.owners.get(i)) else {
            continue;
        };
        if !keep(&o.kind) {
            continue;
        }
        if let Some(b) = o.boxed
            && !inside(p, b, reach)
        {
            continue;
        }
        offer((rank(&o.kind), distance(&it.shape, p)), &o.reference);
    }
    best.map(|(_, r)| r)
}

/// What a box `b` (sheet millimetres) holds (ryueda 19.C, Altium's
/// rule): owners by their boxes, pins by their two points; with
/// `touching`, what meets the box, else what is wholly inside it. Kinds
/// `keep` refuses are left out. Pins first, then owners, each by
/// reference.
pub fn in_box(
    scene: &Scene,
    keep: &dyn Fn(&str) -> bool,
    b: [P; 2],
    touching: bool,
) -> Vec<String> {
    let lo = [b[0][0].min(b[1][0]), b[0][1].min(b[1][1])];
    let hi = [b[0][0].max(b[1][0]), b[0][1].max(b[1][1])];
    let pt_in = |p: P| p[0] >= lo[0] && p[0] <= hi[0] && p[1] >= lo[1] && p[1] <= hi[1];
    let mut out: Vec<String> = Vec::new();
    if keep("pin") {
        let mut pins: Vec<&str> = scene
            .pins
            .iter()
            .filter(|p| {
                if touching {
                    pt_in(p.at) || pt_in(p.base)
                } else {
                    pt_in(p.at) && pt_in(p.base)
                }
            })
            .map(|p| p.reference.as_str())
            .collect();
        pins.sort_unstable();
        out.extend(pins.into_iter().map(str::to_owned));
    }
    let mut owners: Vec<&str> = scene
        .owners
        .iter()
        .filter(|o| keep(&o.kind))
        .filter(|o| {
            o.boxed.is_some_and(|x| {
                if touching {
                    x[0][0] <= hi[0] && x[1][0] >= lo[0] && x[0][1] <= hi[1] && x[1][1] >= lo[1]
                } else {
                    pt_in(x[0]) && pt_in(x[1])
                }
            })
        })
        .map(|o| o.reference.as_str())
        .collect();
    owners.sort_unstable();
    out.extend(owners.into_iter().map(str::to_owned));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::scene::{Scene, tests::small};

    #[test]
    fn frontmost_first_then_nearest() {
        let s = Scene::from_json(&small()).unwrap();
        let reach = 0.5;
        // On pin 1's end, which the wire and its junction also touch.
        assert_eq!(
            pick(&s, [0.0, 0.0], reach, false).as_deref(),
            Some("top/r1/1")
        );
        // Alt: the pin's net instead.
        assert_eq!(
            pick(&s, [0.0, 0.0], reach, true).as_deref(),
            Some("top/sda")
        );
        // Inside the resistor's filled body.
        assert_eq!(
            pick(&s, [5.0, 0.0], reach, false).as_deref(),
            Some("top/r1")
        );
        // On the body near pin 2's root: within reach of the pin, but on
        // the part, which wins (a two-pin part's body can be clicked).
        assert_eq!(
            pick(&s, [7.3, 0.0], reach, false).as_deref(),
            Some("top/r1")
        );
        // On pin 2's line: the pin.
        assert_eq!(
            pick(&s, [8.9, 0.0], reach, false).as_deref(),
            Some("top/r1/2")
        );
        // On the wire, away from the pin.
        assert_eq!(
            pick(&s, [-3.0, 0.1], reach, false).as_deref(),
            Some("top/sda")
        );
        // On the label's text.
        assert_eq!(
            pick(&s, [-6.0, 0.9], reach, false).as_deref(),
            Some("top/label:sda@1")
        );
        // On the region's frame edge, and on its title tab.
        assert_eq!(
            pick(&s, [20.0, 5.0], reach, false).as_deref(),
            Some("top/region:power")
        );
        assert_eq!(
            pick(&s, [-10.0, 11.5], reach, false).as_deref(),
            Some("top/region:power")
        );
        // Empty paper inside the region: nothing.
        assert_eq!(pick(&s, [15.0, -7.0], reach, false), None);
        // The paper's border is owned by no one.
        assert_eq!(pick(&s, [100.0, -20.0], reach, false), None);
    }

    #[test]
    fn hit_shapes() {
        assert_eq!(rank("pin"), 0);
        assert!(rank("label") < rank("component") && rank("component") < rank("net"));
        assert!(rank("instance") < rank("region") && rank("region") < rank("note"));
        let b = text_box([0.0, 0.0], 1.0, 4.0, Anchor::End, false);
        assert_eq!(b, [[-4.0, -0.25], [0.0, 0.75]]);
        let v = text_box([0.0, 0.0], 1.0, 4.0, Anchor::Start, true);
        assert_eq!(v, [[-0.75, 0.0], [0.25, 4.0]]);
        assert_eq!(box_distance([5.0, 0.0], [[0.0, 0.0], [2.0, 2.0]]), 3.0);
        assert_eq!(box_distance([1.0, 1.0], [[0.0, 0.0], [2.0, 2.0]]), 0.0);
    }

    #[test]
    fn a_ghost_is_picked_only_where_nothing_working_is_nearer() {
        use crate::core::scene::tests::compared;
        let s = Scene::from_json(&compared()).unwrap();
        // On the ghost's line, far from anything working.
        assert_eq!(
            pick(&s, [31.0, 1.0], 0.5, false),
            None,
            "nothing working there"
        );
        assert_eq!(
            pick_ghost(&s, [31.27, 1.27], 0.5).as_deref(),
            Some("top/c3")
        );
        assert_eq!(pick_ghost(&s, [100.0, 100.0], 0.5), None);
    }

    #[test]
    fn the_filter_passes_over_kinds_it_leaves_out_on_a_sheet() {
        let s = Scene::from_json(&small()).unwrap();
        let reach = 0.5;
        assert_eq!(
            pick_kept(&s, [0.0, 0.0], reach, false, &|_| true).as_deref(),
            Some("top/r1/1")
        );
        // Pins off: the wire under the pin's end.
        assert_eq!(
            pick_kept(&s, [0.0, 0.0], reach, false, &|k| k != "pin").as_deref(),
            Some("top/sda")
        );
        // Parts off: nothing inside the body.
        assert_eq!(
            pick_kept(&s, [5.0, 0.0], reach, false, &|k| k != "component"),
            None
        );
    }

    #[test]
    fn a_sheet_box_holds_owners_by_their_boxes_and_pins_by_their_points() {
        let s = Scene::from_json(&small()).unwrap();
        let all = |_: &str| true;
        let r1 = s.owners[s.owner("top/r1").unwrap()].boxed.unwrap();
        let around = [
            [r1[0][0] - 0.1, r1[0][1] - 0.1],
            [r1[1][0] + 0.1, r1[1][1] + 0.1],
        ];
        let inside = in_box(&s, &all, around, false);
        assert!(inside.contains(&"top/r1".to_owned()), "{inside:?}");
        // Half the part: touching takes it, inside doesn't.
        let half = [
            [r1[0][0] - 0.1, r1[0][1] - 0.1],
            [(r1[0][0] + r1[1][0]) / 2.0, r1[1][1] + 0.1],
        ];
        assert!(!in_box(&s, &all, half, false).contains(&"top/r1".to_owned()));
        assert!(in_box(&s, &all, half, true).contains(&"top/r1".to_owned()));
        assert!(!in_box(&s, &|k| k != "component", around, true).contains(&"top/r1".to_owned()));
    }
}
