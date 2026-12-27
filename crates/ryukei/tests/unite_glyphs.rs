//! Every glyph of the variable Inter, whose strokes overlap, united by
//! `unite_loops`, and a word set so tight its glyphs overlap, against a
//! scanline area of the same outlines (ryucad 55.A).

use ryu_draw::font::layout::{Align, Layout, Spec, VAlign, layout};
use ryu_draw::font::outline::{Bundled, Font, Run};
use ryukei::geom::{
    Circle2, Curve2, Frame, Frame2, KnotVector, Line2, NurbsCurve2, Point2, Vector2,
};
use ryukei::name::OpKey;
use ryukei::sweep::{Loop, LoopKey, Segment, SegmentKey, ValidProfile, unite_loops};
use std::sync::Arc;

const VARIABLE: &[u8] = include_bytes!("../../ryu-app/fonts/InterVariable.ttf");

fn spec(text: &str, spacing: f64) -> Spec<'_> {
    Spec {
        text,
        height: Some(0.01),
        width: None,
        align: Align::Start,
        valign: VAlign::Baseline,
        at: [0.0, 0.0],
        angle: 0.0,
        spacing,
        line_spacing: None,
    }
}

/// A run as a ryukei curve and its range (55.B's conversion, in small).
fn curve(r: &Run) -> (Curve2, f64, f64) {
    match r {
        Run::Line([a, b]) => {
            let (p, q) = (Point2::new(a[0], a[1]), Point2::new(b[0], b[1]));
            (
                Curve2::Line2(Line2::through(p, q).unwrap()),
                0.0,
                p.distance(q),
            )
        }
        Run::Spline {
            degree,
            points,
            knots,
            mults,
        } => {
            let k = KnotVector::clamped(*degree, knots, mults).unwrap();
            let pts = points.iter().map(|p| Point2::new(p[0], p[1])).collect();
            let n = NurbsCurve2::new(k, pts, None).unwrap();
            let [t0, t1] = n.domain();
            (Curve2::Nurbs2(Arc::new(n)), t0, t1)
        }
    }
}

fn loops(l: &Layout) -> Vec<Loop> {
    let mut out = Vec::new();
    let mut key = 1u128;
    for g in &l.glyphs {
        for (c, contour) in g.contours.iter().enumerate() {
            let segments = contour
                .runs
                .iter()
                .map(|r| {
                    key += 1;
                    let (curve, t0, t1) = curve(r);
                    Segment {
                        key: SegmentKey(key),
                        curve,
                        t0,
                        t1,
                    }
                })
                .collect();
            out.push(Loop {
                key: LoopKey((g.char_index as u128 + 1) << 32 | c as u128),
                segments,
            });
        }
    }
    out
}

/// The nonzero area of the layout's outlines by scanlines.
fn scanline_area(l: &Layout) -> f64 {
    let (lo, hi) = l.ink_bounds().unwrap();
    // 4,000 rows: at 400 a horizontal edge between rows (e's bar) moves
    // the midpoint rule's sum by 2e-3 of the glyph.
    let rows = 4000;
    let dy = (hi[1] - lo[1]) / rows as f64;
    let edges: Vec<([f64; 2], [f64; 2])> = l
        .glyphs
        .iter()
        .flat_map(|g| &g.contours)
        .flat_map(|c| &c.runs)
        .flat_map(|r| r.pieces())
        .flat_map(|p| {
            let pts: Vec<[f64; 2]> = (0..=32)
                .map(|k| ryu_draw::font::layout::at(&p, f64::from(k) / 32.0))
                .collect();
            pts.windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>()
        })
        .collect();
    let mut total = 0.0;
    for k in 0..rows {
        let y = lo[1] + (k as f64 + 0.5) * dy;
        let mut xs: Vec<(f64, i64)> = edges
            .iter()
            .filter(|(a, b)| (a[1] <= y) != (b[1] <= y))
            .map(|(a, b)| {
                let t = (y - a[1]) / (b[1] - a[1]);
                (a[0] + t * (b[0] - a[0]), if b[1] > a[1] { 1 } else { -1 })
            })
            .collect();
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut w = 0;
        for pair in xs.windows(2) {
            w += pair[0].1;
            if w != 0 {
                total += (pair[1].0 - pair[0].0) * dy;
            }
        }
    }
    total
}

fn region_area(p: &ValidProfile) -> f64 {
    p.lumps()
        .iter()
        .map(|l| l.outer.area + l.holes.iter().map(|h| h.area).sum::<f64>())
        .sum()
}

#[test]
fn every_variable_glyph_unites_to_its_scanline_area() {
    let f = Font::from_bytes(VARIABLE).unwrap();
    for c in "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789&@%$#?".chars() {
        let text = c.to_string();
        let l = layout(&f, &spec(&text, 0.0)).unwrap();
        let u = unite_loops(OpKey(0x55), Frame::WORLD, loops(&l))
            .unwrap_or_else(|e| panic!("{c}: {e:?}"));
        let (a, s) = (region_area(&u.profile).abs(), scanline_area(&l));
        assert!((a - s).abs() <= 2e-3 * s, "{c}: {a} against {s}");
    }
}

#[test]
fn a_word_set_tight_unites_across_its_glyphs() {
    // At a 10 mm cap height Inter's side bearings keep glyphs apart down
    // to about -1.8 mm; at -2.5 mm they overlap into two lumps.
    let f = Font::from_bytes(VARIABLE).unwrap();
    let l = layout(&f, &spec("MERRYCHRISTMAS", -0.0025)).unwrap();
    let t = std::time::Instant::now();
    let u = unite_loops(OpKey(0x55), Frame::WORLD, loops(&l)).unwrap();
    eprintln!("united in {:?}", t.elapsed());
    let (a, s) = (region_area(&u.profile).abs(), scanline_area(&l));
    assert!((a - s).abs() <= 2e-3 * s, "{a} against {s}");
    assert!(
        u.profile.lumps().len() < 14,
        "overlapping glyphs share lumps"
    );
}

#[test]
fn a_sliver_between_near_tangent_crossings_is_classified() {
    // Inter Regular's "9 t" at 3 mm, tracked -0.9 mm: the t's stroke
    // crosses the 9's bowl twice, 0.7 um apart, nearly tangent. The
    // sliver between the crossings keeps the 9's curve within CUT_GAP of
    // one side of the piece between them, so its winding is read from the
    // other side alone.
    let f = Font::from_bytes(Bundled::InterRegular.bytes()).unwrap();
    let mut s = spec("9 t", -0.0009);
    s.height = Some(0.003);
    let l = layout(&f, &s).unwrap();
    let u = unite_loops(OpKey(5), Frame::WORLD, loops(&l)).unwrap();
    let (a, s) = (region_area(&u.profile).abs(), scanline_area(&l));
    assert!((a - s).abs() <= 2e-3 * s, "{a} against {s}");
}

/// The 100-character label of design 1529's bars, 3 mm high, tracked
/// -0.9 mm so every glyph overlaps its neighbour.
fn label(f: &Font<'_>) -> Layout {
    let text = "THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 0123456789 the quick brown fox jumps over the lazy dog!!";
    assert_eq!(text.chars().count(), 100);
    let mut s = spec(text, -0.0009);
    s.height = Some(0.003);
    layout(f, &s).unwrap()
}

#[test]
#[cfg_attr(debug_assertions, ignore = "a time bar: release only")]
fn the_overlapping_label_unites_within_its_bar() {
    // Design 1529's bar: under 100 ms with every glyph overlapping (strict
    // under RYUCAD_BARS=1, on bars.yml's runner; ten times looser
    // without, for a shared box).
    let f = Font::from_bytes(Bundled::InterRegular.bytes()).unwrap();
    let l = label(&f);
    let bar = if std::env::var_os("RYUCAD_BARS").is_some() {
        0.1
    } else {
        1.0
    };
    let mut best = f64::INFINITY;
    for _ in 0..3 {
        let t = std::time::Instant::now();
        let u = unite_loops(OpKey(5), Frame::WORLD, loops(&l)).unwrap();
        best = best.min(t.elapsed().as_secs_f64());
        assert_eq!(u.profile.lumps().len(), 5);
    }
    eprintln!(
        "overlapping label united in {:.1} ms (bar {} ms)",
        best * 1e3,
        bar * 1e3
    );
    assert!(best < bar, "{best} s against {bar} s");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "a time bar: release only")]
fn a_whole_circle_round_two_loops_unites_within_its_bar() {
    // The `unite` fuzz target's slow unit (ryucad 55.B): a whole circle
    // round a small circle and a small square, its sides probed well off
    // it. 140 ms in release before 55.B, about 3 ms after; 50 ms strict
    // under RYUCAD_BARS=1, ten times looser without, for a shared box
    // (#2026: it was a debug unit test's wall clock).
    let circle = |key: u128, x: f64, y: f64, r: f64| {
        let f = Frame2::new(Point2::new(x, y), Vector2::new(1.0, 0.0), true).unwrap();
        Loop {
            key: LoopKey(key),
            segments: vec![Segment {
                key: SegmentKey(key * 100),
                curve: Curve2::Circle2(Circle2::new(f, r).unwrap()),
                t0: 0.0,
                t1: core::f64::consts::TAU,
            }],
        }
    };
    let square = |key: u128, x: f64, y: f64, s: f64| {
        let pts = [(x, y), (x + s, y), (x + s, y + s), (x, y + s)];
        Loop {
            key: LoopKey(key),
            segments: (0..4)
                .map(|i| {
                    let (a, b) = (pts[i], pts[(i + 1) % 4]);
                    let (p, q) = (Point2::new(a.0, a.1), Point2::new(b.0, b.1));
                    Segment {
                        key: SegmentKey(key * 100 + i as u128),
                        curve: Curve2::Line2(Line2::through(p, q).unwrap()),
                        t0: 0.0,
                        t1: p.distance(q),
                    }
                })
                .collect(),
        }
    };
    let loops = || {
        vec![
            circle(1, 0.0, 0.0, 0.1),
            square(2, 0.0, 0.0, 1.0 / 64.0 + 0.1),
            circle(3, 0.0, 0.9375, 4.0 * 60.0 / 64.0 + 0.1),
        ]
    };
    let bar = if std::env::var_os("RYUCAD_BARS").is_some() {
        0.05
    } else {
        0.5
    };
    let mut best = f64::INFINITY;
    for _ in 0..3 {
        let t = std::time::Instant::now();
        let u = unite_loops(OpKey(0x5545), Frame::WORLD, loops()).unwrap();
        best = best.min(t.elapsed().as_secs_f64());
        assert_eq!(u.profile.lumps().len(), 1);
    }
    eprintln!(
        "a whole circle round two loops united in {:.1} ms (bar {} ms)",
        best * 1e3,
        bar * 1e3
    );
    assert!(best < bar, "{best} s against {bar} s");
}

#[test]
fn a_union_is_the_same_on_one_thread_as_on_four() {
    let f = Font::from_bytes(Bundled::InterRegular.bytes()).unwrap();
    let mut s = spec("MERRY CHRISTMAS", -0.0025);
    s.height = Some(0.01);
    let l = layout(&f, &s).unwrap();
    // Pools of their own, so a one-CPU runner still compares one thread
    // with four, not one with one (#1972's review).
    let on = |n: usize| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
            .install(|| unite_loops(OpKey(5), Frame::WORLD, loops(&l)).unwrap())
    };
    assert_eq!(on(1), on(4));
}
