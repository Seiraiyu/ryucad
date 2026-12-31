use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Point3, Rigid, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::measure::{MassOptions, mass};
use ryukei::{check, name::OpKey, primitive};
#[test]
fn c57() {
    let (r, h) = (0.02f64, 0.01f64); let top = h * (1.0 - 0.8); let l = 0.4 * top; let (w, d) = (0.0028f64.min(0.2 * 0.8 * r), 0.0008f64);
    let o = Point3::new(0.8 * r - w, -0.2 * d, top - l + -5.0 * 1e-9);
    println!("C box {:?} at {o:?}", [w, d, l]);
    let cone = primitive::cone(OpKey(1), r, h, &Rigid::IDENTITY).unwrap().0;
    let block = primitive::block(OpKey(2), w, d, l, &Rigid::translation(Vector3::new(o.x, o.y, o.z))).unwrap().0;
    let out = |p: Point3| (p.z - h * (1.0 - p.x.hypot(p.y) / r)) / (1.0 + (h / r) * (h / r)).sqrt();
    let x = boolean(OpKey(100), BooleanOp::Unite, &cone, &[Tool { key: ToolKey(1), body: &block, place: Rigid::IDENTITY }]).unwrap().0;
    println!("C faces {} check {} self {}", x.faces().count(), check::check(&x).len(), check::check_intersections(&x).len());
    let v = |c: f64| mass(&x, 1.0, &MassOptions { chord: Some(c), ..Default::default() }).map(|m| m.volume.value());
    let v0 = mass(&cone, 1.0, &MassOptions { chord: Some(1e-5), ..Default::default() }).unwrap().volume.value();
    // the block's part out of the cone, by fine quadrature
    let n = 2000; let mut want = 0.0; for i in 0..n { for j in 0..n { let (px, py) = (o.x + w * (i as f64 + 0.5) / n as f64, o.y + d * (j as f64 + 0.5) / n as f64); want += (o.z + l - h * (1.0 - px.hypot(py) / r)).clamp(0.0, l); } } want *= w * d / (n * n) as f64;
    println!("C added want {want:.6e} got {:?}", [1e-4, 1e-5, 1e-6].map(|c| v(c).map(|v| v - v0)));
    let (mut n, mut wrong, mut most, mut lo, mut hi) = (0, 0, 0.0f64, [f64::MAX; 3], [f64::MIN; 3]);
    let side = |k: usize| { let mut a = vec![0.5]; for e in 0..9 { let f = 0.4 * 0.3f64.powi(e); a.push(f); a.push(1.0 - f); } a[k] };
    for i in 0..19 { for j in 0..19 { for k in 0..19 { let p = Point3::new(o.x + w * side(i), o.y + d * side(j), o.z + l * side(k)); let a = out(p); if a.abs() < 2e-8 { continue; } n += 1;
        if let Ok(Inclusion::Outside) = point_in_body(&x, p) { wrong += 1; most = most.max(a.abs()); for (q, (l, h)) in [p.x, p.y, p.z].into_iter().zip(lo.iter_mut().zip(hi.iter_mut())) { *l = l.min(q); *h = h.max(q); } println!("C out at {p:?} proud {a:.3e}"); } } } }
    println!("C asked {n} wrong {wrong} most {most:.2e} from {lo:?} to {hi:?}");
}
