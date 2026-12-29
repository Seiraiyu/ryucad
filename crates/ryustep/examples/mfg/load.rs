// Loads a STEP file's solids. Throwaway (ryumfg 0.B).
use ryukei::name::OpKey;
use ryukei::topo::{Body, BodyKind};
pub fn load(path: &str) -> Vec<Body> {
    let opts = ryustep::ReadOptions { key: OpKey(7), heal: Default::default() };
    let m = match ryustep::read(&std::fs::read(path).unwrap(), &opts) {
        Ok(m) => m,
        Err(e) => { eprintln!("REFUSED {path}: {e:?}"); return vec![]; }
    };
    let mut out = vec![];
    for b in m.bodies {
        match b.result {
            Ok((body, _, _)) if body.kind() == BodyKind::Solid => out.push(body),
            Ok((body, _, _)) => eprintln!("NOT A SOLID {path}: {:?}", body.kind()),
            Err(e) => eprintln!("REFUSED {path}: {e:?}"),
        }
    }
    out
}
pub fn stem(p: &str) -> String {
    std::path::Path::new(p).file_stem().unwrap().to_string_lossy().into()
}
#[allow(dead_code)]
pub fn load1() -> String {
    std::fs::read_to_string("/proc/loadavg").unwrap().split(' ').next().unwrap().into()
}
/// This process's CPU seconds, all threads: the box is shared, so a wall
/// clock says little.
#[allow(dead_code)]
pub fn cpu() -> f64 {
    let s = std::fs::read_to_string("/proc/self/stat").unwrap();
    let f: Vec<&str> = s[s.rfind(')').unwrap() + 2..].split(' ').collect();
    (f[11].parse::<f64>().unwrap() + f[12].parse::<f64>().unwrap()) / 100.0
}
