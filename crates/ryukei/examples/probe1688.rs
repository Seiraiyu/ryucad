//! Probe for #1688 (ryukei 30.A, design 1454): a 1 × 0.6 × 0.5 prism with
//! its corners rounded to 0.05, the arcs as circles or as their exact
//! NURBS forms, grown by 0.02 and 0.08. Prints each result, its unit
//! count, and the grown volume against Steiner's formula.
//!
//! `cargo run --release -p ryukei --example probe1688`

use core::f64::consts::{FRAC_PI_2, PI};
use ryukei::geom::{Circle2, Curve2, Frame, Frame2, Line2, Point2, Vector2, Vector3};
use ryukei::name::OpKey;
use ryukei::offset::{OffsetSpec, offset_body_with};
use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile};
use ryukei::topo::Body;
use ryukei::work::Work;
use std::sync::Arc;

fn arc(c: (f64, f64), r: f64, a0: f64, a1: f64, spline: bool) -> (Curve2, f64, f64) {
    let f = Frame2::new(Point2::new(c.0, c.1), Vector2::new(1.0, 0.0), true).unwrap();
    let circle = Curve2::Circle2(Circle2::new(f, r).unwrap());
    if !spline {
        return (circle, a0, a1);
    }
    let (n, m) = circle.to_nurbs([a0, a1]).unwrap();
    (Curve2::Nurbs2(Arc::new(n)), m.to_nurbs(a0), m.to_nurbs(a1))
}

fn line(p: (f64, f64), s: (f64, f64)) -> (Curve2, f64, f64) {
    let (p, s) = (Point2::new(p.0, p.1), Point2::new(s.0, s.1));
    (
        Curve2::Line2(Line2::through(p, s).unwrap()),
        0.0,
        p.distance(s),
    )
}

fn prism(a: f64, b: f64, h: f64, q: f64, spline: bool) -> Body {
    let parts = vec![
        line((q, 0.0), (a - q, 0.0)),
        arc((a - q, q), q, -FRAC_PI_2, 0.0, spline),
        line((a, q), (a, b - q)),
        arc((a - q, b - q), q, 0.0, FRAC_PI_2, spline),
        line((a - q, b), (q, b)),
        arc((q, b - q), q, FRAC_PI_2, PI, spline),
        line((0.0, b - q), (0.0, q)),
        arc((q, q), q, PI, PI + FRAC_PI_2, spline),
    ];
    let segments = parts
        .into_iter()
        .enumerate()
        .map(|(i, (curve, t0, t1))| Segment {
            key: SegmentKey(i as u128 + 1),
            curve,
            t0,
            t1,
        })
        .collect();
    let profile = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments,
        }],
    })
    .unwrap();
    ryukei::sweep::extrude(OpKey(1), &profile, Vector3::new(0.0, 0.0, 1.0), 0.0, h)
        .unwrap()
        .0
}

/// Steiner's formula for the rounded rectangle's prism grown by `d`.
fn steiner(a: f64, b: f64, h: f64, q: f64, d: f64) -> f64 {
    let area = a * b - (4.0 - PI) * q * q;
    let per = 2.0 * (a + b) - 8.0 * q + 2.0 * PI * q;
    h * (area + per * d + PI * d * d)
        + 2.0 * (area * d + per * PI * d * d / 4.0 + PI * 2.0 * d * d * d / 3.0)
}

fn main() {
    let (a, b, h, q) = (1.0, 0.6, 0.5, 0.05);
    for spline in [false, true] {
        let body = prism(a, b, h, q, spline);
        for d in [0.02, 0.08] {
            let w = Work::unlimited();
            let t = std::time::Instant::now();
            let spec = OffsetSpec {
                distance: d,
                faces: Vec::new(),
            };
            let got = offset_body_with(OpKey(2), &body, &spec, &w);
            let secs = t.elapsed().as_secs_f64();
            let what = match &got {
                Ok((g, _)) => {
                    let v = ryukei::measure::mass(g, 1.0, &Default::default())
                        .map(|p| p.volume.value())
                        .unwrap_or(f64::NAN);
                    format!(
                        "built, {} faces, volume {v:.9} against {:.9}",
                        g.counts().faces,
                        steiner(a, b, h, q, d)
                    )
                }
                Err(e) => format!("{e:?}"),
            };
            println!(
                "{} grown {d}: {what} ({} units, {secs:.2} s)",
                if spline { "spline" } else { "circle" },
                w.spent()
            );
        }
    }
}
