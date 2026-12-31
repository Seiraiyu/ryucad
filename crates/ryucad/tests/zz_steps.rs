//! Scratch (#2612): what an `appearance.get` of V0.2 spends its time on.
use ryucad::proto::Request;
use ryucad::session::Session;
use serde_json::json;
use std::time::Instant;

#[test]
#[ignore]
fn zz_steps() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    std::fs::create_dir_all(&root).unwrap();
    ryucad::server::init(&root, None).unwrap();
    let mut s = Session::open(&root).unwrap().with_budget(4 << 30).with_watch(&dir.path().join("m.watch"));
    let mut live = ryucad::live::Live::new();
    let _watching = live.hub.subscribe("someone", &[]);
    let mut call = |m: &str, p| {
        ryucad::server::handle_live(&mut s, Some(&mut live), None, Request::from_rpc(m, Some(p)).unwrap()).unwrap()
    };
    call("import", json!({"solid": true, "path": std::env::var("ZZ_FILE").unwrap()}));
    let a = call("appearance.get", json!({}));
    let solid = a["solids"][0].clone();
    println!("RESULT solids {} parts {}", a["solids"].as_array().unwrap().len(), a["revisions"].as_object().unwrap().len());
    // A colour on a shown part, then the reading, as the window sees it.
    let shown = ryucad::appearance::ZZ.lock().unwrap().len();
    println!("RESULT steps {shown}, the first solid {solid}");
    let parts: Vec<String> = a["revisions"].as_object().unwrap().keys().cloned().collect();
    let leaf = parts.iter().find(|p| {
        let r = Request::from_rpc("appearance.set", Some(json!({"entities": [p], "colour": "#123456"}))).unwrap();
        ryucad::server::handle_live(&mut s, Some(&mut live), None, r).is_ok()
    });
    let leaf = leaf.unwrap().clone();
    let mut all: std::collections::BTreeMap<&str, Vec<f64>> = Default::default();
    let mut counts: std::collections::BTreeMap<&str, u64> = Default::default();
    for i in 0..15 {
        let r = Request::from_rpc("appearance.set", Some(json!({"entities": [leaf], "colour": format!("#0000{:02x}", i)}))).unwrap();
        ryucad::server::handle_live(&mut s, Some(&mut live), None, r).unwrap();
        ryucad::appearance::ZZ.lock().unwrap().clear();
        let r = Request::from_rpc("appearance.get", Some(json!({}))).unwrap();
        let t = Instant::now();
        let a = ryucad::server::handle_live(&mut s, Some(&mut live), None, r).unwrap();
        all.entry("0 the whole request").or_default().push(t.elapsed().as_secs_f64() * 1e3);
        let t = Instant::now();
        let n = a.to_string().len();
        all.entry("1 the answer as text").or_default().push(t.elapsed().as_secs_f64() * 1e3);
        counts.insert("1 the answer as text", n as u64);
        for (k, (n, ms)) in ryucad::appearance::ZZ.lock().unwrap().iter() {
            all.entry(k).or_default().push(*ms);
            counts.insert(k, *n);
        }
    }
    println!("RESULT faces named in 15 answers and the first ones {}, distinct solids {}", ryucad::appearance::ZZF.load(std::sync::atomic::Ordering::Relaxed), ryucad::appearance::ZZD.lock().unwrap().len());
    for (k, mut v) in all {
        v.sort_by(f64::total_cmp);
        println!("RESULT {k:40} median {:7.1} least {:7.1} most {:7.1} ms, {} times", v[v.len() / 2], v[0], v[v.len() - 1], counts.get(k).unwrap_or(&1));
    }
}
