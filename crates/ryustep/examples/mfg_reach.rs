//! Tool access over bodies (ryumfg 0.B, Tasks 6 and 7). Throwaway.
//! mfg_reach <threads> <max cells a side> <file.step>...   REACH_ASK=<reach.truth.json rows as "x y z dir tool" lines>
#[path = "mfg/load.rs"]
mod load;
#[path = "mfg/thick.rs"]
#[allow(dead_code)]
mod thick;
#[path = "mfg/reach.rs"]
mod reach;
pub use thick::face_tol;
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n: usize = a[0].parse().unwrap();
    let most: f64 = a[1].parse().unwrap();
    let quiet = std::env::var("BYTES").is_ok();
    let tools = [(3.0, 15.0), (6.0, 30.0)];
    let asks: Vec<reach::Ask> = std::env::var("REACH_ASK").map(|f| std::fs::read_to_string(f).unwrap().lines().map(|l| {
        let w: Vec<&str> = l.split_whitespace().collect();
        let x = |i: usize| w[i].parse::<f64>().unwrap();
        reach::Ask { at: ryukei::geom::Vector3::new(x(0), x(1), x(2)), dir: reach::AXES.iter().position(|a| *a == w[3]).unwrap(), tool: (w[4] == "6") as usize }
    }).collect()).unwrap_or_default();
    rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap().install(|| {
        for p in &a[2..] { for (i, b) in load::load(p).iter().enumerate() {
            let (load0, s, c) = (load::load1(), Instant::now(), load::cpu());
            if std::env::var("WHY").is_ok() { eprintln!("loaded, cpu {:.1}", load::cpu()); }
            // Twice as coarse a mesh once the grid itself is over 0.15 mm (parts over 150 mm).
            let big = { let c = (b.vertices().map(|v| b.vertex(v).unwrap().point.get())).fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| (a.0.min(p.x).min(p.y).min(p.z), a.1.max(p.x).max(p.y).max(p.z))); (c.1 - c.0) * 1e3 / most > 0.15 };
            let m = reach::mesh(b, if big { 0.02 } else { 0.01 });
            if std::env::var("WHY").is_ok() { eprintln!("meshed {} cpu {:.1}", m.t.len(), load::cpu()); }
            let mesh_s = s.elapsed().as_secs_f64();
            let d = m.hi - m.lo;
            let side = d.x.max(d.y).max(d.z);
            let coarse = (side / most).max(0.1);
            let fine = std::env::var("CELL").map_or(0.0, |c: String| c.parse().unwrap());
            let r = reach::run(&m, &tools, coarse, fine, &asks);
            let (secs, cpu) = (s.elapsed().as_secs_f64(), load::cpu() - c);
            if !quiet { eprintln!("raster, map, settle us {:?} cells {:?}", reach::CLK, reach::CELLS); }
            let area: f64 = m.t.iter().map(|t| (t.p[1] - t.p[0]).cross(t.p[2] - t.p[0]).length() * 0.5).sum();
            let open: f64 = r.area.iter().flatten().map(|a| a.open).sum::<f64>() / 12.0;
            let peak = std::fs::read_to_string("/proc/self/status").unwrap().lines().find(|l| l.starts_with("VmHWM")).unwrap().split_whitespace().nth(1).unwrap().parse::<f64>().unwrap() / 1024.0;
            let dirs: Vec<String> = (0..6).flat_map(|k| { let r = &r; (0..2).map(move |t| { let a = r.area[k][t]; format!("\"{} {}\":[{:.3},{:.3},{:.3}]", reach::AXES[k], [3, 6][t], a.reached, a.blocked, a.open) }) }).collect();
            let time = if quiet { String::new() } else { format!("\"threads\":{n},\"load\":{load0},\"s\":{secs:.3},\"cpu\":{cpu:.2},\"mesh_s\":{mesh_s:.3},\"grid_s\":{:.3},\"tool_s\":{:.3},\"verdict_s\":{:.3},\"fine_s\":{:.3},\"peak_mb\":{peak:.0},", r.times.grid, r.times.tool, r.times.verdict, r.times.fine) };
            println!("{{\"body\":\"{}\",\"i\":{i},{time}\"side\":{side:.2},\"cell\":[{:.4},{}],\"tiles\":{},\"sent_pct\":{:.2},\"tris\":{},\"faults\":{},\"area\":{area:.3},\"open_pct\":{:.3},\"open_wall_curved_floor\":{:?},\"dirs\":{{{}}},\"open_faces\":{:?},\"asked\":{:?}}}",
                load::stem(p), r.cells.0, r.cells.1, r.tiles, 100.0 * r.sent / 12.0 / area, m.t.len(), m.faults, 100.0 * open / area, r.why.map(|x| (x / 12.0 / area * 1e5).round() / 1e3), dirs.join(","),
                r.open_faces.iter().take(6).map(|f| format!("{:.1} face {} from {} tool {}", f.0, f.1, reach::AXES[f.2], [3, 6][f.3])).collect::<Vec<_>>(), r.asked);
        } }
    });
}
