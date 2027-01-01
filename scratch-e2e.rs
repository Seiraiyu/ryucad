
/// Scratch for #2729: one screw's mate moved a millimetre, the top plate
/// free, timed, and what it leaves on disk and answers.
#[test]
fn scratch_2729() {
    use std::hash::{Hash, Hasher};
    fn files(dir: &Path, h: &mut impl Hasher) {
        let mut all: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
        all.sort();
        for p in all {
            if p.is_dir() { files(&p, h) } else { std::fs::read(&p).unwrap().hash(h) }
        }
    }
    for grid in [(10, 10), (20, 10), (20, 20)] {
        let (dir, mut s) = through_plates(grid);
        write_table(dir.path());
        warm(&mut s);
        let place = json!({"part": "frame", "all": true, "screw": "ACME", "nut": "HN",
                           "washer": "FW", "no_pattern": true});
        let (placed, v) = once(|| must(&mut s, "fasteners.place", place));
        let n = v["placed"].as_array().unwrap().len();
        let f = dir.path().join("parts/frame/features");
        let mut mates: Vec<_> = std::fs::read_dir(&f).unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_str().unwrap().ends_with("-mate.json")).collect();
        mates.sort();
        let on_top = mates.iter().find_map(|p| {
            let m: Value = serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap();
            let a = m["a"].to_string();
            (a.contains("\"t\"") || a.contains("/t")).then(|| (p.file_stem().unwrap().to_str().unwrap().to_owned(), m))
        }).expect("a mate on the top plate");
        let (id, m) = on_top;
        let mut off = m["a"]["offset"].clone();
        if !off.is_object() { off = json!({}); }
        if !off["origin"].is_array() { off["origin"] = json!(["0 mm", "0 mm", "0 mm"]); }
        let z: f64 = off["origin"][2].as_str().unwrap().trim_end_matches(" mm").parse().unwrap();
        off["origin"][2] = json!(format!("{} mm", z + 1.0));
        let (edited, e) = once(|| must(&mut s, "feature.edit", json!({"part": "frame", "id": id, "a_offset": off})));
        let mut h = std::hash::DefaultHasher::new();
        files(&dir.path().join("parts"), &mut h);
        let disk = h.finish();
        let (again, solved) = once(|| must(&mut s, "assembly.solve", json!({"part": "frame"})));
        let out = std::path::PathBuf::from(std::env::var("OUT").unwrap()).join(n.to_string());
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("edit.json"), serde_json::to_string_pretty(&e).unwrap()).unwrap();
        std::fs::write(out.join("solve.json"), serde_json::to_string_pretty(&solved).unwrap()).unwrap();
        for e in std::fs::read_dir(&f).unwrap() {
            let p = e.unwrap().path();
            std::fs::copy(&p, out.join(format!("f-{}", p.file_name().unwrap().to_str().unwrap()))).unwrap();
        }
        println!("E2E solved again in {again:.2} s");
        let mut h = std::hash::DefaultHasher::new();
        files(&dir.path().join("parts"), &mut h);
        solved.to_string().hash(&mut h);
        println!("E2E {n} stacks ({id}): placed {placed:.2} s, edited {edited:.2} s, files {disk:016x}, solved {:016x}, answer {} bytes, {}",
            h.finish(), e.to_string().len(), machine());
    }
}
