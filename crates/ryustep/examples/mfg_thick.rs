//! Method A over bodies (ryumfg 0.B, Tasks 2 and 3). Throwaway.
//! mfg_thick <threads> <opposed degrees> <limits mm, commas> <file.step>...
#[path = "mfg/load.rs"]
mod load;
#[path = "mfg/thick.rs"]
mod thick;
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n: usize = a[0].parse().unwrap();
    let opp = a[1].parse::<f64>().unwrap().to_radians();
    let limits: Vec<f64> = a[2].split(',').map(|x| x.parse().unwrap()).collect();
    let quiet = std::env::var("BYTES").is_ok(); // no times: for comparing threads
    rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap().install(|| {
        for p in &a[3..] { for (i, b) in load::load(p).iter().enumerate() { for &t in &limits {
            let (load0, s, c) = (load::load1(), Instant::now(), load::cpu());
            let r = thick::run(b, t * 1e-3, opp);
            let (secs, cpu) = (s.elapsed().as_secs_f64(), load::cpu() - c);
            let mm = |v: ryukei::geom::Vector3| format!("[{:.3},{:.3},{:.3}]", v.x * 1e3, v.y * 1e3, v.z * 1e3);
            let places: Vec<String> = r.places.iter().take(std::env::var("PLACES").map_or(40, |v| v.parse().unwrap())).map(|p| format!("{{\"mm\":{:.5},\"lo\":{:.5},\"area\":{:.3},\"faces\":{:?},\"at\":[{},{}],\"mid\":\"{}\"}}",
                p.hi * 1e3, p.lo * 1e3, p.area * 1e6, p.faces.iter().collect::<Vec<_>>(), mm(p.at.0), mm(p.at.1), p.inside)).collect();
            let time = if quiet { String::new() } else { format!("\"threads\":{n},\"load\":{load0},\"s\":{secs:.3},\"cpu\":{cpu:.2},\"confirm_s\":{:.3},\"mesh_s\":{:.3},", r.confirm_s, r.mesh_s) };
            println!("{{\"body\":\"{}\",\"i\":{i},\"limit\":{t},\"opposed\":{},{time}\"area\":{:.4},\"thin_area\":{:.4},\"open_area\":{:.4},\"open_pct\":{:.3},\"tris\":{},\"rounds\":{},\"faults\":{},\"evals\":{},\"capped\":{},\"n\":{},\"places\":[{}],\"open_faces\":{:?}}}",
                load::stem(p), a[1], r.area * 1e6, r.thin * 1e6, r.open * 1e6, 100.0 * r.open / r.area, r.tris, r.rounds, r.faults, r.evals, r.capped, r.places.len(), places.join(","),
                r.open_faces);
        } } }
    });
}
