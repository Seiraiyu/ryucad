mod common;
use common::{call, must, project};
use ryucad::session::Session;
use serde_json::{Value, json};

fn add(s: &mut Session, f: Value) -> Value {
    let mut f = f;
    f["part"] = json!("p");
    must(s, "feature.add", f)
}

fn squircle(half: f64, big: f64, small: f64) -> Value {
    let a = half - big;
    let d = big - small;
    let c = (2.0 * a + (4.0 * a * a - 8.0 * (a * a - d * d)).sqrt()) / 4.0;
    let (tx, ty) = (big * c / d, a + big * (c - a) / d);
    let pts = [
        ("t0", tx, ty), ("t1", ty, tx), ("t2", ty, -tx), ("t3", tx, -ty),
        ("t4", -tx, -ty), ("t5", -ty, -tx), ("t6", -ty, tx), ("t7", -tx, ty),
        ("c0", c, c), ("c1", c, -c), ("c2", -c, -c), ("c3", -c, c),
        ("spy", 0.0, a), ("spx", a, 0.0), ("sny", 0.0, -a), ("snx", -a, 0.0),
    ];
    let mut ops: Vec<Value> = pts.iter().map(|&(id, x, y)| json!({"op": "add", "id": id, "type": "point", "at": [x, y]})).collect();
    let arcs = [("c0", "t1", "t0"), ("spy", "t0", "t7"), ("c3", "t7", "t6"), ("snx", "t6", "t5"),
                ("c2", "t5", "t4"), ("sny", "t4", "t3"), ("c1", "t3", "t2"), ("spx", "t2", "t1")];
    for (j, (c, s, e)) in arcs.iter().enumerate() {
        ops.push(json!({"op": "add", "id": format!("a{j}"), "type": "arc", "center": c, "start": s, "end": e}));
    }
    Value::Array(ops)
}

fn sketch(s: &mut Session, id: &str, z: f64, ops: Value) {
    add(s, json!({"type": "sketch", "id": id, "placement": {"origin": [0, 0, z]}}));
    must(s, "sketch.edit", json!({"part": "p", "sketch": id, "ops": ops}));
}

/// #1786's pedestal: returns the session and the last feature's id.
fn pedestal(s: &mut Session, w: f64) {
    sketch(s, "o", 0.0, squircle(45.5, 200.0, 19.25));
    add(s, json!({"type": "extrude", "id": "sleeve", "sketch": "o", "extent": {"length": 38}}));
    // The pocket: a 5° draft loft from the ledge at z = 35 (the bore's offset by 3 mm) out past the top.
    let t = (5.0f64).to_radians().tan() * 4.0;
    sketch(s, "k0", 35.0, squircle(41.5, 196.0, 14.26));
    sketch(s, "k1", 39.0, squircle(41.5 + t, 196.0 + t, 14.26 + t));
    add(s, json!({"type": "loft", "id": "pocket", "sections": ["k0", "k1"], "operation": "cut", "targets": ["sleeve"]}));
    sketch(s, "b", -1.0, squircle(38.5, 193.0, 11.26));
    add(s, json!({"type": "extrude", "id": "bore", "sketch": "b", "extent": {"length": 36}, "operation": "cut", "targets": ["sleeve"]}));
    add(s, json!({"type": "box", "id": "opening", "operation": "cut", "targets": ["sleeve"],
                  "params": {"x": w, "y": 30, "z": 23}, "placement": {"origin": [-w / 2.0, 30, -1]}}));
}


fn edges(s: &mut Session, f: &str) -> Vec<(String, [f64; 3], [f64; 3])> {
    let b = must(s, "inspect", json!({"part": "p", "feature": f}))["bodies"][0].clone();
    let pt: std::collections::BTreeMap<String, [f64; 3]> = b["vertices"].as_array().unwrap().iter()
        .map(|v| (v["name"].as_str().unwrap().to_owned(), [0, 1, 2].map(|k| v["point"][k].as_f64().unwrap() * 1e3))).collect();
    b["edges"].as_array().unwrap().iter().map(|e| {
        let [p, q] = [&e["start"], &e["end"]].map(|v| pt[v.as_str().unwrap()]);
        (format!("p/sleeve/{}", e["name"].as_str().unwrap()), p, q)
    }).collect()
}

#[test]
fn zz_1835_full() {
    let at = |a: f64, b: f64| (a - b).abs() < 1e-6;
    for (w, feet) in [(46.0, 3.0), (46.0, 2.0), (46.0, 1.5)] {
        let (_d, mut s) = project();
        pedestal(&mut s, w);
        let side = |p: [f64; 3]| at(p[0].abs(), w / 2.0);
        // R8 on the opening's two top corners (concave, along y at z = 22).
        let r8: Vec<String> = edges(&mut s, "opening").into_iter()
            .filter(|(_, p, q)| side(*p) && side(*q) && at(p[2], 22.0) && at(q[2], 22.0) && at(p[0], q[0])).map(|e| e.0).collect();
        eprintln!("r8 {}", r8.len());
        add(&mut s, json!({"type": "fillet", "id": "r8", "radius": 8, "edges": r8}));
        must(&mut s, "rebuild", json!({"part": "p"}));
        let all = edges(&mut s, "r8");
        let (mut big, mut one) = (vec![], vec![]);
        for (r, p, q) in all {
            let zs = [p[2], q[2]];
            let both = |z: f64| zs.iter().all(|&x| at(x, z));
            let reach = |p: [f64; 3]| p[0].abs().max(p[1].abs());
            if both(0.0) && side(p) && side(q) { big.push(r); continue; }
            let convex = both(0.0) || both(38.0)
                || (both(35.0) && reach(p) < 39.0 && reach(q) < 39.0)
                // every edge round the opening on both walls: not the
                // lines along y (the R8s' tangent seams), z up to 22
                || (p[1] > 29.0 && q[1] > 29.0 && zs.iter().all(|&z| z < 22.0 + 1e-6)
                    && !(at(p[0], q[0]) && at(p[2], q[2])) && !both(0.0));
            if convex { one.push(r) }
        }
        eprintln!("w={w} feet={feet}: {} feet, {} at 1 mm", big.len(), one.len());
        add(&mut s, json!({"type": "fillet", "id": "f", "groups": [{"radius": 1, "edges": one}, {"radius": feet, "edges": big}]}));
        match call(&mut s, "rebuild", json!({"part": "p"})) {
            Ok(_) => {
                let part = ryucad::doc::id::Id::parse("p", "part").unwrap();
                let r = s.rebuilt(&part).unwrap();
                let get = |f: &str| r.features.iter().find(|(i, _)| i.as_str() == f).unwrap().1.as_ref().unwrap().solid(&ryucad::doc::id::Id::parse("sleeve", "feature").unwrap()).unwrap().body.clone();
                let b = get("f");
                let t = std::time::Instant::now();
                let ci = ryukei::check::check_intersections(&b).len();
                let m = ryukei::mesh::tessellate(&b, &ryukei::mesh::MeshParams::new(2e-7, 0.05)).unwrap();
                eprintln!("w={w} feet={feet}: OK check={} ci={ci} ({:?}) mesh faults={}", ryukei::check::check(&b).len(), t.elapsed(), m.faults.len());
                if feet == 2.0 { std::fs::write("/tmp/pedestal_1835.body", ryukei::codec::encode_body(&get("r8"))).unwrap(); }
            }
            Err(e) => eprintln!("w={w} feet={feet}: ERR {}", e.details["parts"][0]["features"].as_array().map(|f| f.iter().filter(|x| !x["error"].is_null()).map(|x| x["error"]["message"].to_string()).collect::<Vec<_>>().join(" | ")).unwrap_or_default()),
        }
    }
}

#[test]
fn zz_1835() {
    for (w, feet) in [(46.0, 2.0), (46.0, 1.5), (46.0, 3.0)] {
        let (_d, mut s) = project();
        pedestal(&mut s, w);
        let b = must(&mut s, "inspect", json!({"part": "p", "feature": "opening"}))["bodies"][0].clone();
        let pt: std::collections::BTreeMap<String, [f64; 3]> = b["vertices"].as_array().unwrap().iter()
            .map(|v| (v["name"].as_str().unwrap().to_owned(), [0, 1, 2].map(|k| v["point"][k].as_f64().unwrap()))).collect();
        let (mut feet_e, mut rest) = (vec![], vec![]);
        for e in b["edges"].as_array().unwrap() {
            let [p, q] = [&e["start"], &e["end"]].map(|v| pt[v.as_str().unwrap()]);
            if p[2].abs() > 1e-9 || q[2].abs() > 1e-9 { continue; }
            let r = format!("p/sleeve/{}", e["name"].as_str().unwrap());
            let foot = |p: [f64; 3]| (p[0].abs() - w / 2.0 * 1e-3).abs() < 1e-9;
            if foot(p) && foot(q) { feet_e.push(r) } else { rest.push(r) }
        }
        eprintln!("w={w} feet={feet}: {} feet, {} rims", feet_e.len(), rest.len());
        add(&mut s, json!({"type": "fillet", "id": "f", "groups": [{"radius": 1, "edges": rest}, {"radius": feet, "edges": feet_e}]}));
        match call(&mut s, "rebuild", json!({"part": "p"})) {
            Ok(_) => eprintln!("w={w} feet={feet}: OK"),
            Err(e) => eprintln!("w={w} feet={feet}: ERR {}", e.details["parts"][0]["features"].as_array().map(|f| f.iter().filter(|x| !x["error"].is_null()).map(|x| x["error"].to_string()).collect::<Vec<_>>().join(" | ")).unwrap_or_default()),
        }
    }
}

#[test]
fn zz_slanted_hint() {
    for r in [2.0, 4.0, 4.5, 5.0, 6.0] {
        let (_d, mut s) = project();
        add(&mut s, json!({"type": "cylinder", "id": "c", "params": {"radius": 10, "height": 20}}));
        let t = 0.3f64;
        // A box over z = 15 mm tilted 0.3 rad about x: the rim an ellipse.
        add(&mut s, json!({"type": "box", "id": "cut", "operation": "cut", "targets": ["c"],
            "params": {"x": 60, "y": 60, "z": 30},
            "placement": {"origin": [-30, -30.0 * t.cos() - 0.0, 15.0 - 30.0 * t.sin()], "z": [0, -t.sin(), t.cos()], "x": [1, 0, 0]}}));
        let rim: Vec<String> = edges(&mut s, "cut").into_iter().filter(|(_, p, q)| p[2] > 10.0 && q[2] > 10.0).map(|e| e.0.replace("p/sleeve/", "p/c/")).collect();
        eprintln!("H rim {}", rim.len());
        add(&mut s, json!({"type": "fillet", "id": "f", "radius": r, "edges": rim}));
        match call(&mut s, "rebuild", json!({"part": "p"})) {
            Ok(_) => eprintln!("H r={r}: OK"),
            Err(e) => eprintln!("H r={r}: ERR {}", e.details["parts"][0]["features"].as_array().map(|f| f.iter().filter(|x| !x["error"].is_null()).map(|x| x["error"].to_string()).collect::<Vec<_>>().join(" | ")).unwrap_or_default()),
        }
    }
}
