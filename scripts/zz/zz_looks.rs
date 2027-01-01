//! Scratch (#2612): `appearance.get` as main answers it and as the change
//! does, over one session, entry for entry. `ZZ_FILES`: paths, one a line,
//! each imported as solids, or as references after `ref:`.
use ryucad::doc::canonical;
use ryucad::doc::id::Id;
use ryucad::proto::Request;
use ryucad::session::Session;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

fn call(s: &mut Session, m: &str, p: Value) -> Result<Value, String> {
    ryucad::server::handle(s, Request::from_rpc(m, Some(p)).unwrap()).map_err(|e| e.message)
}
/// The new answer, whose text must be the bytes its `Value` gives.
fn text_of(s: &mut Session, part: Option<&str>) -> ryucad::error::Result<Value> {
    let text = ryucad::appearance::get(s, part)?;
    let v: Value = serde_json::from_str(&text).unwrap();
    assert!(v.to_string() == text, "{part:?}: other bytes");
    Ok(v)
}
fn load(p: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
}
fn store(p: &Path, v: &Value) {
    std::fs::write(p, canonical::to_string(v)).unwrap();
}

/// Both answers for the whole model and every part.
fn same(s: &mut Session, name: &str, state: &str) {
    let parts: Vec<Id> = s.project().parts.keys().cloned().collect();
    let old = ryucad::old_appearance::get(s, None);
    let new = text_of(s, None);
    let (Ok(old), Ok(new)) = (&old, &new) else {
        println!(
            "RESULT {name} {state} BOTH FAIL {}",
            old.is_err() && new.is_err()
        );
        assert_eq!(old.err().map(|e| e.message), new.err().map(|e| e.message));
        return;
    };
    assert!(old == new, "{name} {state}: answers differ");
    let mut errors = 0;
    for p in &parts {
        let a = ryucad::old_appearance::get(s, Some(p.as_str())).map_err(|e| e.message);
        let b = text_of(s, Some(p.as_str())).map_err(|e| e.message);
        errors += usize::from(a.is_err());
        assert!(a == b, "{name} {state} {p}: answers differ");
    }
    let n = |v: &Value| v.as_array().map_or(0, Vec::len);
    let solids = old["solids"].as_array().unwrap();
    let coloured = solids.iter().filter(|x| x.get("colour").is_some()).count();
    let filed = solids.iter().filter(|x| x.get("source").is_some()).count();
    let faces: usize = solids
        .iter()
        .filter_map(|x| x["faces"].as_object())
        .map(|f| f.len())
        .sum();
    let lost = old["warnings"].as_array().unwrap();
    let from_file = lost.iter().filter(|w| w["source"] == "file").count();
    let time = |f: &mut dyn FnMut()| {
        f();
        let (t, mut k) = (Instant::now(), 0);
        while k < 5 || (k < 200 && t.elapsed().as_secs_f64() < 2.0) {
            f();
            k += 1;
        }
        t.elapsed().as_secs_f64() * 1e3 / f64::from(k)
    };
    let was = time(&mut || drop(ryucad::old_appearance::get(s, None).unwrap()));
    let is = time(&mut || drop(ryucad::appearance::get(s, None).unwrap()));
    println!(
        "RESULT {name} {state}: SAME, {} parts, {} solids ({coloured} coloured, {filed} by a file, {faces} faces apart), {} lost ({from_file} of a file), {errors} parts fail alike; {was:.1} ms -> {is:.1} ms",
        parts.len(),
        solids.len(),
        n(&old["warnings"]),
    );
}

fn one(file: &str) {
    let (solid, path) = match file.strip_prefix("ref:") {
        Some(p) => (false, p),
        None => (true, file),
    };
    let name = format!(
        "{}{}",
        if solid { "" } else { "ref:" },
        Path::new(path)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .replace(' ', "_")
    );
    let dir = tempfile::tempdir().unwrap();
    let root = ryucad::doc::project::plain(dir.path().canonicalize().unwrap()).join("p");
    std::fs::create_dir(&root).unwrap();
    ryucad::server::init(&root, None).unwrap();
    let mut s = Session::open(&root).unwrap();
    let t = Instant::now();
    let mut p = json!({"path": path});
    if solid {
        p["solid"] = json!(true);
    }
    if let Err(e) = call(&mut s, "import", p) {
        println!(
            "RESULT {name} not imported: {}",
            e.chars().take(120).collect::<String>()
        );
        return;
    }
    println!(
        "RESULT {name} imported in {:.1} s",
        t.elapsed().as_secs_f64()
    );
    same(&mut s, &name, "imported");

    // Two instances of one usage: twins before and after their originals.
    let assemblies: Vec<String> = s
        .project()
        .parts
        .iter()
        .filter(|(_, p)| {
            p.file
                .as_ref()
                .is_ok_and(|f| f.kind == ryucad::doc::files::PartKind::Assembly)
        })
        .map(|(id, _)| id.to_string())
        .collect();
    let mut twins = 0;
    for a in &assemblies {
        let d = root.join("parts").join(a);
        let mut part = load(&d.join("part.json"));
        let ids: Vec<Value> = part["features"].as_array().unwrap().clone();
        let mut list = ids.clone();
        for (k, id) in ids.iter().enumerate().step_by(5) {
            let id = id.as_str().unwrap();
            let f = d.join(format!("features/{id}.json"));
            if load(&f)["type"] != "instance" {
                continue;
            }
            std::fs::copy(&f, d.join(format!("features/zz-{k}.json"))).unwrap();
            let at = if k % 2 == 0 { 0 } else { list.len() };
            list.insert(at, json!(format!("zz-{k}")));
            twins += 1;
        }
        part["features"] = json!(list);
        store(&d.join("part.json"), &part);
    }
    s.reload().unwrap();
    println!(
        "RESULT {name} {} assemblies, {twins} twins",
        assemblies.len()
    );
    same(&mut s, &name, "twins");

    // People's entries of every kind over the model as it is.
    let all = text_of(&mut s, None).unwrap();
    let mut files: BTreeMap<String, Value> = BTreeMap::new();
    let entry =
        |files: &mut BTreeMap<String, Value>, part: &str, map: &str, key: &str, look: Value| {
            let f = files
                .entry(part.to_owned())
                .or_insert_with(|| json!({"format": 2, "kind": "ryucad.appearance"}));
            f[map][key] = look;
        };
    for (k, x) in all["solids"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .step_by(3)
    {
        let (part, solid) = (x["part"].as_str().unwrap(), x["solid"].as_str().unwrap());
        if assemblies.iter().any(|a| a == part) {
            entry(
                &mut files,
                part,
                "occurrences",
                solid,
                json!({"colour": "#123456"}),
            );
            let path = solid.rsplit_once('/').unwrap().0;
            if k % 2 == 0 {
                entry(
                    &mut files,
                    part,
                    "occurrences",
                    path,
                    json!({"opacity": 0.5}),
                );
            }
            entry(
                &mut files,
                part,
                "occurrences",
                &format!("{path}/gone"),
                json!({"colour": "#abcdef"}),
            );
        }
    }
    let parts: Vec<Id> = s.project().parts.keys().cloned().collect();
    for (k, p) in parts.iter().enumerate() {
        if assemblies.iter().any(|a| a == p.as_str()) {
            continue;
        }
        let Ok(own) = text_of(&mut s, Some(p.as_str())) else {
            continue;
        };
        if k % 7 == 0 {
            files
                .entry(p.to_string())
                .or_insert_with(|| json!({"format": 2, "kind": "ryucad.appearance"}))["part"] =
                json!({"file_styles": false});
            continue;
        }
        for x in own["solids"].as_array().unwrap() {
            let solid = x["solid"].as_str().unwrap();
            if k % 3 == 0 {
                entry(
                    &mut files,
                    p.as_str(),
                    "solids",
                    solid,
                    json!({"opacity": 0.25}),
                );
                entry(
                    &mut files,
                    p.as_str(),
                    "solids",
                    "gone",
                    json!({"opacity": 0.25}),
                );
            }
            for f in x["faces"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|f| f.0)
                .step_by(4)
            {
                entry(
                    &mut files,
                    p.as_str(),
                    "faces",
                    &format!("{solid}/{f}"),
                    json!({"colour": "#fedcba"}),
                );
            }
            if k % 5 == 0 {
                entry(
                    &mut files,
                    p.as_str(),
                    "faces",
                    &format!("{solid}/{:032x}", 77),
                    json!({"colour": "#fedcba"}),
                );
            }
        }
    }
    for (p, f) in &files {
        store(&root.join(format!("parts/{p}/appearance.json")), f);
    }
    s.reload().unwrap();
    println!("RESULT {name} {} appearance files", files.len());
    same(&mut s, &name, "entries");

    // What they name taken away: a tenth of the instances gone, and a
    // cut through the solids whose files colour faces.
    for a in &assemblies {
        let f = root.join("parts").join(a).join("part.json");
        let mut part = load(&f);
        let list: Vec<Value> = part["features"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .filter(|(k, _)| k % 10 != 3)
            .map(|(_, v)| v.clone())
            .collect();
        part["features"] = json!(list);
        store(&f, &part);
    }
    s.reload().unwrap();
    let mut cuts = 0;
    for p in parts
        .iter()
        .filter(|p| !assemblies.iter().any(|a| a == p.as_str()))
    {
        if cuts == 12 || !solid {
            break;
        }
        let Ok(own) = text_of(&mut s, Some(p.as_str())) else {
            continue;
        };
        let Some(x) = own["solids"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["faces"].is_object())
        else {
            continue;
        };
        let id = Id::parse(p.as_str(), "part").unwrap();
        let Ok(m) = s.model(&id, &ryucad::doc::assembly::Rev::Working) else {
            continue;
        };
        let Some(b) = m
            .occurrences
            .iter()
            .flat_map(|o| &o.solids)
            .find(|y| x["solid"] == y.founder.as_str())
        else {
            continue;
        };
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for v in b.built.body.vertices() {
            let q = b.built.body.vertex(v).unwrap().point;
            for (k, c) in [q.x, q.y, q.z].into_iter().enumerate() {
                lo[k] = lo[k].min(c * 1e3);
                hi[k] = hi[k].max(c * 1e3);
            }
        }
        if lo[0] > hi[0] {
            continue;
        }
        let size = |k: usize| ((hi[k] - lo[k]) * 0.6).max(1.0);
        // Half the box and past its corner, in millimetres.
        let origin = [0, 1, 2].map(|k| format!("{} mm", lo[k] - 0.05 * size(k)));
        let r = call(
            &mut s,
            "feature.add",
            json!({"part": p.as_str(), "type": "box", "id": "zz-cut",
            "operation": "cut", "targets": [x["solid"]],
            "params": {"x": format!("{} mm", size(0)), "y": format!("{} mm", size(1)), "z": format!("{} mm", size(2))},
            "placement": {"origin": origin}}),
        );
        match r {
            Ok(_) => cuts += 1,
            Err(e) if cuts == 0 => println!(
                "RESULT {name} cut refused: {}",
                e.chars().take(200).collect::<String>()
            ),
            Err(_) => {}
        }
    }
    println!("RESULT {name} {cuts} cuts");
    same(&mut s, &name, "lost");
}

#[test]
#[ignore]
fn zz_looks() {
    for f in std::env::var("ZZ_FILES")
        .unwrap()
        .lines()
        .filter(|l| !l.is_empty())
    {
        one(f);
    }
}
