
mod common;
use ryucad::session::Session;
use serde_json::{json, Value};
use std::collections::BTreeMap;
fn copy(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        if e.path().is_dir() { copy(&e.path(), &to.join(e.file_name())) } else { std::fs::copy(e.path(), to.join(e.file_name())).unwrap(); }
    }
}
fn hexes(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => { let h = s.rsplit(['/', ':', '#']).next().unwrap(); if h.len() == 32 && h.chars().all(|c| c.is_ascii_hexdigit()) { out.push(h.into()) } }
        Value::Array(a) => a.iter().for_each(|v| hexes(v, out)),
        Value::Object(o) => o.values().for_each(|v| hexes(v, out)),
        _ => {}
    }
}
fn files(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(d).unwrap() { let p = e.unwrap().path(); if p.is_dir() { files(&p, out) } else if p.extension().is_some_and(|x| x == "json") { out.push(p) } }
}
#[test]
fn zz() {
    let root = std::env::var("ZZROOT").map(std::path::PathBuf::from).unwrap_or(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus"));
    let mut projects: Vec<_> = std::fs::read_dir(&root).unwrap().map(|e| e.unwrap().path()).filter(|p| p.join("ryucad.json").exists()).collect();
    projects.sort();
    let look = |h: &str| ryukei::name::zz_get(ryukei::name::Name::from_u128(u128::from_str_radix(h, 16).unwrap()));
    for p in projects {
        let dir = tempfile::tempdir().unwrap();
        copy(&p, dir.path());
        let mut s = Session::open(dir.path()).unwrap();
        let _ = common::call(&mut s, "rebuild", json!({}));
        let parts = common::call(&mut s, "part.list", json!({})).unwrap();
        let mut c: BTreeMap<String, usize> = BTreeMap::new();
        for part in parts["parts"].as_array().unwrap() {
            let id = part["id"].as_str().or(part["name"].as_str()).or(part["part"].as_str()).or(part.as_str()).unwrap_or_else(|| panic!("{part}")).to_string();
            let Ok(v) = common::call(&mut s, "inspect", json!({"part": id})) else { *c.entry("inspect refused".into()).or_default() += 1; continue };
            for b in v["bodies"].as_array().into_iter().flatten() {
                for kind in ["faces", "edges", "vertices"] {
                    for x in b[kind].as_array().into_iter().flatten() {
                        let n = x["name"].as_str().unwrap();
                        *c.entry(format!("{kind} all")).or_default() += 1;
                        if let Some(r) = ryukei::name::ZZRING.lock().unwrap().get(&ryukei::name::Name::from_u128(u128::from_str_radix(n, 16).unwrap())) { *c.entry(format!("RING {r}")).or_default() += 1; }
                        if let Some((k, own, got, size)) = look(n) {
                            if size >= 1000 || own + got > 0 { *c.entry(format!("{kind} CHANGED")).or_default() += 1; }
                            if own > 2 { eprintln!("AT {} {id} {k}{own} {}", p.file_name().unwrap().display(), serde_json::to_string(x).unwrap()); }
                            if size > 1000 { *c.entry(format!("{kind} with a side")).or_default() += 1; }
                            let size = size % 1000;
                            if own + got > 0 { *c.entry(format!("{kind} {} {k} own{own} inherits{got}", if own > 0 { "own" } else { "from" })).or_default() += 1; }
                            if own > 0 { *c.entry(format!("  groups {k} of {size} level{own}")).or_default() += 1; }
                            if own > 3 { eprintln!("TIED {} {id} {k} {n} of {size}", p.file_name().unwrap().display()); }
                        }
                    }
                }
            }
        }
        let mut f = Vec::new();
        files(dir.path(), &mut f);
        for f in f {
            let Ok(v) = serde_json::from_str::<Value>(&std::fs::read_to_string(&f).unwrap()) else { continue };
            let mut h = Vec::new();
            hexes(&v, &mut h);
            for h in h {
                *c.entry("REF all".into()).or_default() += 1;
                if ryukei::name::ZZRING.lock().unwrap().contains_key(&ryukei::name::Name::from_u128(u128::from_str_radix(&h, 16).unwrap())) { *c.entry("RING REF".into()).or_default() += 1; }
                if let Some((k, own, got, z)) = look(&h) && own + got + usize::from(z >= 1000) as u8 > 0 {
                    *c.entry(format!("REF {k} own{own} inherits{got} side{}", z >= 1000)).or_default() += 1;
                    eprintln!("REF {} {h} {k} {own} {got}", f.strip_prefix(dir.path()).unwrap().display());
                }
            }
        }
        println!("== {}", p.file_name().unwrap().display());
        for (k, n) in c { println!("  {k}: {n}"); }
    }
}
