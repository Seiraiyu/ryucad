//! The largest edge or vertex tolerance on each body's flat and curved faces, micrometres. Throwaway (ryumfg 0.B).
#[path = "mfg/load.rs"]
mod load;
#[allow(dead_code)]
#[path = "mfg/thick.rs"]
mod thick;
fn main() { for p in std::env::args().skip(1) { for b in load::load(&p) {
    let (mut flat, mut bent, mut loose) = (0.0f64, 0.0f64, 0);
    for f in b.faces() { let t = thick::face_tol(&b, f) * 1e6;
        if matches!(b.surface(b.face(f).unwrap().surface).unwrap(), ryukei::geom::Surface::Plane(_)) { flat = flat.max(t); loose += (t > 0.0101) as u32; } else { bent = bent.max(t); } }
    println!("{} flat {flat:.4} bent {bent:.4} um, flat faces over the default {loose}", load::stem(&p));
} } }
