include!("walk.rs");
fn ball(p: [f64; 3]) -> f64 { (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - 1e-2 }
fn slab(p: [f64; 3]) -> f64 { (p[2] - 9.999e-3).abs() - 5e-7 }
#[test]
fn known_answers() {
    let fs: [&dyn Fn([f64; 3]) -> f64; 2] = [&ball, &slab];
    let p = [0.0, 0.0, 9.9991e-3];
    // A point test wrong at one point only.
    let w = walk(&fs, &|q| Some(if q == p { false } else { ball(q) < 0.0 }), true, p);
    assert!(w.misread && w.cell == Cell::Right, "{w:?}");
    // A body lacking the slab, 1 um thick: wrong all through it.
    let w = walk(&fs, &|q| Some(ball(q) < 0.0 && slab(q) > 0.0), true, p);
    assert!(!w.misread && w.cell == Cell::Wrong, "{w:?}");
    assert!(slab(w.at) < 0.0, "the walk left the slab: {w:?}");
    // A point test wrong one time in ten.
    let n = std::cell::Cell::new(0);
    let w = walk(&fs, &|q| { n.set(n.get() + 1); Some((ball(q) < 0.0) != (n.get() % 10 == 1)) }, true, p);
    assert!(w.misread && w.cell == Cell::Unsure, "{w:?}");
    // A walk from just outside stays outside.
    let w = walk(&fs, &|q| Some(ball(q) < 0.0), false, [0.0, 0.0, 1.00001e-2]);
    assert!(!w.misread && w.cell == Cell::Right && ball(w.at) > 0.0, "{w:?}");
}
