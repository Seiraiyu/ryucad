//! Bodies and baseline times (ryumfg 0.B, Task 1). Throwaway.
//! mfg_base <threads> <file.step>...  prints a JSON line a body.
#[path = "mfg/load.rs"]
mod load;
use ryukei::measure::{MassOptions, ThinOptions, mass, thin as _t};
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n: usize = a[0].parse().unwrap();
    let pool = rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap();
    pool.install(|| {
        for p in &a[1..] {
            for (i, b) in load::load(p).iter().enumerate() {
                let load0 = load::load1();
                let m = mass(b, 1.0, &MassOptions::default()).unwrap();
                let (t, c) = (Instant::now(), load::cpu());
                let faults = ryukei::check::check_intersections(b).len();
                let (check, check_cpu) = (t.elapsed().as_secs_f64(), load::cpu() - c);
                let mut rows = String::new();
                for lim in [0.5e-3, 1e-3, 3e-3] {
                    let (t, c) = (Instant::now(), load::cpu());
                    let r = _t(b, &ThinOptions { threshold: lim }).unwrap();
                    rows += &format!(",\"thin_{}\":{{\"s\":{:.3},\"cpu\":{:.2},\"thin\":{},\"unchecked\":{},\"skipped\":{},\"capped\":{}}}",
                        lim * 1e3, t.elapsed().as_secs_f64(), load::cpu() - c, r.thin.len(), r.unchecked.len(), r.skipped.len(), r.capped);
                }
                println!("{{\"body\":\"{}\",\"i\":{i},\"threads\":{n},\"load\":{load0},\"faces\":{},\"volume_mm3\":{:.6},\"area_mm2\":{:.6},\"check_s\":{check:.3},\"check_cpu\":{check_cpu:.2},\"check_faults\":{faults}{rows}}}",
                    load::stem(p), b.faces().count(), m.volume.value() * 1e9, m.area.value() * 1e6);
            }
        }
    });
}
