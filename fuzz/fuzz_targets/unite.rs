//! Overlapping loops from bytes united (ryucad 55.A): squares, circles
//! and NURBS blobs in either orientation. Every answer is a typed refusal
//! or a profile whose area is at most the loops' total area, whose
//! segments all name a source. Any panic is a bug. Each case unites once:
//! a second union to check the bits doubled ASan's churn (its RSS passed
//! 2 GB with a 35 MB live heap), and determinism is the `text` golden's
//! and `sweep::unite`'s unit tests' to check. Each union runs on one
//! thread, in a pool kept for the session (ryucad 55.B): 55.B's union
//! spreads its pairs and groups over rayon's workers, and under ASan the
//! session's RSS then climbed about 1.6 MB a run with a 40 MB live heap,
//! past 6,144 MB in eight minutes (run 51206320107, #1943). That a union
//! is the same on one thread as on many is
//! `unite_glyphs::a_union_is_the_same_on_one_thread_as_on_many`'s.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryukei::geom::{Circle2, Curve2, Frame, Frame2, Line2, Point2, Vector2};
use ryukei::name::OpKey;
use ryukei::sweep::{Loop, LoopKey, Segment, SegmentKey, unite_loops_with};
use ryukei::work::Work;
use ryukei_testkit::Lcg;
use std::sync::{Arc, OnceLock};

/// The one-thread pool every case unites in.
fn pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .unwrap()
    })
}

fn shape(k: u128, b: &[u8], g: &mut Lcg) -> Option<(Loop, f64)> {
    let at = |i: usize| b.get(i).map(|&v| f64::from(v) / 64.0);
    let (x, y, s) = (at(1)?, at(2)?, at(3)? + 0.1);
    let ccw = b[0] & 4 == 0;
    match b[0] % 3 {
        0 => {
            let mut pts = vec![(x, y), (x + s, y), (x + s, y + s), (x, y + s)];
            if !ccw {
                pts.reverse();
            }
            let segments = (0..4)
                .map(|i| {
                    let (a, c) = (pts[i], pts[(i + 1) % 4]);
                    let (p, q) = (Point2::new(a.0, a.1), Point2::new(c.0, c.1));
                    Some(Segment {
                        key: SegmentKey(k * 10 + i as u128),
                        curve: Curve2::Line2(Line2::through(p, q).ok()?),
                        t0: 0.0,
                        t1: p.distance(q),
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            Some((
                Loop {
                    key: LoopKey(k),
                    segments,
                },
                s * s,
            ))
        }
        1 => {
            let f = Frame2::new(Point2::new(x, y), Vector2::new(1.0, 0.0), true).ok()?;
            let (t0, t1) = if ccw {
                (0.0, core::f64::consts::TAU)
            } else {
                (core::f64::consts::TAU, 0.0)
            };
            Some((
                Loop {
                    key: LoopKey(k),
                    segments: vec![Segment {
                        key: SegmentKey(k * 10),
                        curve: Curve2::Circle2(Circle2::new(f, s).ok()?),
                        t0,
                        t1,
                    }],
                },
                core::f64::consts::PI * s * s,
            ))
        }
        _ => {
            let blob = ryukei_testkit::nurbs::blob2(g, Point2::new(x, y), s);
            let [t0, t1] = blob.domain();
            let (t0, t1) = if ccw { (t0, t1) } else { (t1, t0) };
            Some((
                Loop {
                    key: LoopKey(k),
                    segments: vec![Segment {
                        key: SegmentKey(k * 10),
                        curve: Curve2::Nurbs2(Arc::new(blob)),
                        t0,
                        t1,
                    }],
                },
                // `blob2` lies inside its circle: at most pi s^2.
                core::f64::consts::PI * s * s,
            ))
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let mut g = Lcg::new(data.len() as u64);
    let mut loops = Vec::new();
    let mut bound = 0.0;
    for (i, b) in data.chunks(4).take(5).enumerate() {
        if let Some((l, a)) = shape(i as u128 + 1, b, &mut g) {
            loops.push(l);
            bound += a;
        }
    }
    if loops.is_empty() {
        return;
    }
    let work = Work::unlimited().with_budget(ryukei_testkit::FUZZ_BUDGET);
    let united = pool().install(|| unite_loops_with(OpKey(0x55), Frame::WORLD, loops, &work));
    let Ok(u) = united else {
        return;
    };
    let area: f64 = u
        .profile
        .lumps()
        .iter()
        .map(|l| l.outer.area + l.holes.iter().map(|h| h.area).sum::<f64>())
        .sum();
    assert!(
        area > 0.0 && area <= bound * (1.0 + 1e-9),
        "{area} > {bound}"
    );
    for lump in u.profile.lumps() {
        for l in std::iter::once(&lump.outer).chain(&lump.holes) {
            for s in &l.segments {
                assert!(u.sources.contains_key(&s.key));
            }
        }
    }
});
