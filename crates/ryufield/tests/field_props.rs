//! Seeded trees of the whole vocabulary through the kernel (release only:
//! `cargo test -p ryufield --release --test field_props`; ignored in debug
//! builds, where they take minutes).

use ryufield::testing::seeded;
use ryufield::{Field, Node};
use ryukei::geom::{Rigid, Vector3};
use ryukei::work::Work;

const SEEDS: u64 = 120;

/// Every seeded tree that builds meshes closed, oriented and manifold;
/// its raw mesh's volume lies within the octree's certified bound; and
/// simplified, it stays closed.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn every_seeded_tree_meshes_closed_within_its_bound() {
    let w = Work::unlimited();
    let mut built = 0;
    for seed in 0..SEEDS {
        let node = seeded(seed, 3);
        let Ok(f) = Field::new(&node, 4e-4) else {
            continue;
        };
        let c = f.classify(&w).unwrap();
        let m = f.mesh(&c, &w).unwrap();
        m.check().unwrap_or_else(|e| panic!("seed {seed}: {e:?}"));
        let v = f.volume(&c);
        let mv = m.volume();
        assert!(
            (mv - v.value).abs() <= v.bound * (1.0 + 1e-9) + 1e-18,
            "seed {seed}: mesh {mv} against {v:?}"
        );
        let s = m.simplify(&f, &c, 1e-5, &w).unwrap();
        s.check()
            .unwrap_or_else(|e| panic!("seed {seed} simplified: {e:?}"));
        built += 1;
    }
    assert!(built * 10 >= SEEDS * 9, "only {built} of {SEEDS} built");
}

/// The first and second moments of `m` about the origin: `∫ x` and
/// `∫ |x|²`.
fn moments(m: &ryufield::FieldMesh) -> ([f64; 3], f64) {
    let (mut first, mut second) = ([0.0; 3], 0.0);
    for t in &m.triangles {
        let [a, b, c] = t.map(|k| m.positions[k as usize]);
        let d = (a[0] * (b[1] * c[2] - b[2] * c[1])
            + a[1] * (b[2] * c[0] - b[0] * c[2])
            + a[2] * (b[0] * c[1] - b[1] * c[0]))
            / 6.0;
        for k in 0..3 {
            let sum = a[k] + b[k] + c[k];
            first[k] += d * sum / 4.0;
            second += d * (a[k] * a[k] + b[k] * b[k] + c[k] * c[k] + sum * sum) / 20.0;
        }
    }
    (first, second)
}

fn apart(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// #2456: a box's and a ball's moments, known exactly, lie within the
/// mixed leaves' doubt of their meshes', and no corner of either is
/// further than its reach.
#[test]
fn a_known_solids_moments_lie_within_the_doubt() {
    let w = Work::unlimited();
    let at = [0.004, -0.003, 0.002];
    let place = Rigid::translation(Vector3::new(at[0], at[1], at[2]));
    let size = [0.012, 0.009, 0.006];
    let boxed = Node::Box { place, size };
    let r = 0.005;
    let ball = Node::Ball { place, radius: r };
    let far = at.iter().map(|x| x * x).sum::<f64>();
    let cases = [
        (
            boxed,
            size.iter().product::<f64>(),
            size.iter().map(|s| s * s).sum::<f64>() / 12.0,
            0.01,
        ),
        (
            ball,
            4.0 / 3.0 * std::f64::consts::PI * r * r * r,
            0.6 * r * r,
            far.sqrt() + r,
        ),
    ];
    for (node, volume, spread, reach) in cases {
        let f = Field::new(&node, 3.1e-4).unwrap();
        let c = f.classify(&w).unwrap();
        let (first, second) = moments(&f.mesh(&c, &w).unwrap());
        let d = f.doubt(&c, [0.0; 3]);
        let off = apart(first, at.map(|x| volume * x));
        assert!(off <= d.first, "{node:?}: {off} against {d:?}");
        let off = (second - volume * (far + spread)).abs();
        assert!(off <= d.second, "{node:?}: {off} against {d:?}");
        assert!(d.reach >= reach && d.reach < 0.02, "{node:?}: {d:?}");
        // The leaves are a skin, so the doubt is a part of the moments.
        assert!(d.second < second, "{node:?}: {second} against {d:?}");
    }
}

/// #2456: a seeded tree's moments at one resolution and at half of it are
/// both within their doubts of the solid's, so of each other.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn seeded_moments_lie_within_the_doubts() {
    let w = Work::unlimited();
    let mut built = 0;
    for seed in 0..SEEDS / 4 {
        let node = seeded(seed, 3);
        let at = |resolution: f64| {
            let f = Field::new(&node, resolution).ok()?;
            let c = f.classify(&w).unwrap();
            let (first, second) = moments(&f.mesh(&c, &w).unwrap());
            Some((first, second, f.doubt(&c, [0.0; 3])))
        };
        let (Some((a1, a2, a)), Some((b1, b2, b))) = (at(6e-4), at(3e-4)) else {
            continue;
        };
        let off = apart(a1, b1);
        assert!(off <= a.first + b.first, "seed {seed}: {off}, {a:?}, {b:?}");
        let off = (a2 - b2).abs();
        assert!(
            off <= a.second + b.second,
            "seed {seed}: {off}, {a:?}, {b:?}"
        );
        built += 1;
    }
    assert!(built * 10 >= SEEDS / 4 * 9, "only {built} built");
}

/// `vol(A) + vol(B) = vol(A ∪ B) + vol(A ∩ B)`, each within its bound.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn volumes_add_up_within_their_bounds() {
    let w = Work::unlimited();
    let vol = |n: &Node| {
        let f = Field::new(n, 4e-4).unwrap();
        f.volume(&f.classify(&w).unwrap())
    };
    for seed in 0..SEEDS / 4 {
        let (a, b) = (seeded(seed, 2), seeded(seed + 1000, 2));
        if Field::new(&a, 4e-4).is_err() || Field::new(&b, 4e-4).is_err() {
            continue;
        }
        let u = Node::Union(vec![a.clone(), b.clone()]);
        let i = Node::Intersect(vec![a.clone(), b.clone()]);
        let [va, vb, vu, vi] = [&a, &b, &u, &i].map(vol);
        let lhs = va.value + vb.value - vu.value - vi.value;
        let slack = va.bound + vb.bound + vu.bound + vi.bound;
        assert!(
            lhs.abs() <= slack * (1.0 + 1e-9),
            "seed {seed}: {lhs} beyond {slack}"
        );
    }
}

/// A distance to a seeded ryukei block: its sign is the B-rep's own
/// inclusion wherever a point is farther than the chord from the
/// surface, and its value the least of every triangle's distance.
#[test]
#[cfg_attr(debug_assertions, ignore = "seconds in debug builds")]
fn a_blocks_distance_agrees_with_the_body() {
    use ryufield::distance::Side;
    use ryufield::testing::block_source;
    use ryukei::geom::Point3;
    use ryukei::intersect::{Inclusion, point_in_body};
    for seed in 0..12u64 {
        let (body, source, chord) = block_source(seed);
        let tris = source_triangles(&body, chord);
        let mut s = seed ^ 0x9e37_79b9;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64
        };
        for _ in 0..400 {
            let p = [0, 1, 2].map(|_| next() * 0.04 - 0.02);
            let brute = tris
                .iter()
                .map(|t| ryufield::simplify::point_triangle(p, t[0], t[1], t[2]))
                .fold(f64::INFINITY, f64::min);
            let v = source.point(Side::Unsigned, p);
            assert!(
                (v - brute).abs() <= 1e-15,
                "{seed} {p:?}: {v} against {brute}"
            );
            if brute > 2.0 * chord {
                let inside = source.point(Side::Signed, p) < 0.0;
                let exact = point_in_body(&body, Point3::new(p[0], p[1], p[2])).unwrap();
                assert_eq!(inside, exact == Inclusion::Inside, "{seed} {p:?}");
            }
        }
    }
}

fn source_triangles(body: &ryukei::topo::Body, chord: f64) -> Vec<[[f64; 3]; 3]> {
    let m = ryukei::mesh::tessellate(
        body,
        &ryukei::mesh::MeshParams::new(chord, 15f64.to_radians()),
    )
    .unwrap();
    m.welded_triangles()
        .map(|t| {
            t.map(|i| {
                let p = m.positions[i as usize];
                [p.x, p.y, p.z]
            })
        })
        .collect()
}
