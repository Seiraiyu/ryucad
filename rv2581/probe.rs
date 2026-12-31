
/// Reviewer's probes: a fill read at a commit, a label nobody released,
/// another project's label read at a commit, and one level down.
#[test]
fn rv_fill_at_a_commit() {
    let f = fix();
    f.project("work/cad", CAD);
    f.assembly(&["--of", "a"]);
    f.write("work/cad/parts/top/features/ring.json",
        json!({"format": 24, "kind": "ryucad.feature", "type": "instance_pattern",
               "form": "feature", "instances": ["i2"], "on": {"instance": ["i1"], "feature": "fl"}}));
    f.write("work/cad/parts/top/part.json",
        json!({"features": ["i1", "i2", "ring"], "format": 2, "kind": "ryucad.part", "part_kind": "assembly"}));
    f.catalogue();
    f.commit("work", "ring");
    // Working files mended, the commit isn't.
    f.cad("work/cad", &["feature", "delete", "top", "ring"]);
    let bom = f.plm(&["bom", "show", "TOP", "--rev", "HEAD"]);
    let m = bom["findings"].to_string();
    println!("RV fill {m}");
    for c in commands(&m).into_iter().filter(|c| c.starts_with("ryucad ")) {
        let (ok, v) = f.follow(c);
        println!("RV fill `{c}` ok={ok} {}", v.to_string().chars().take(6000).collect::<String>());
    }
}

#[test]
fn rv_label_nobody_released() {
    let f = fix();
    f.project("work/cad", CAD);
    f.release("work/cad");
    f.assembly(&["--of", "a", "--rev", "label:A"]);
    f.along_lin();
    let p = f.top.join("work/cad/parts/top/features/i1.json");
    let s = std::fs::read_to_string(&p).unwrap();
    println!("RV i1 {s}");
    std::fs::write(&p, { assert!(s.contains("\"A\"")); s.replace("\"A\"", "\"Z\"") }).unwrap();
    f.catalogue();
    let m = f.said();
    println!("RV none {m:?}");
    for c in commands(&m.unwrap_or_default()) {
        let (ok, v) = f.follow(c);
        println!("RV none `{c}` ok={ok} {}", v.to_string().chars().take(6000).collect::<String>());
    }
}

#[test]
fn rv_elsewhere_at_a_commit_and_nested() {
    let f = fix();
    f.project("lib", LIB);
    f.git("lib", &["init", "-q", "-b", "main"]);
    f.release("lib");
    f.project("work/cad", CAD);
    let lib = f.top.join("lib");
    f.cad("work/cad", &["deps", "add", lib.to_str().unwrap(), "--name", "lib"]);
    // The labelled part sits in a sub-assembly.
    f.cad("work/cad", &["part", "create", "sub", "--assembly"]);
    f.cad("work/cad", &["feature", "add", "sub", "instance", "--id", "deep", "--fixed", "--of", "lib:a", "--rev", "label:A"]);
    f.assembly(&["--of", "sub"]);
    f.cad("work/cad", &["feature", "add", "top", "instance_pattern", "--id", "ring", "--instance", "i2", "--form", "feature", "--on", "top/i1/deep/lin"]);
    f.catalogue();
    f.commit("work", "nested");
    let m = f.said().unwrap();
    println!("RV nested {m}");
    // The working files drop the dependency's user; the commit keeps it.
    f.cad("work/cad", &["feature", "delete", "top", "ring"]);
    std::fs::remove_dir_all(f.top.join("deps")).unwrap();
    let bom = f.plm(&["bom", "show", "TOP", "--rev", "HEAD"]);
    let m = bom["findings"].to_string();
    println!("RV nested@ {m}");
    let mut c: Vec<_> = commands(&m).into_iter().filter(|c| c.starts_with("ryucad ")).collect();
    c.reverse();
    for c in c {
        let (ok, v) = f.follow(c);
        println!("RV nested@ `{c}` ok={ok} {}", v.to_string().chars().take(6000).collect::<String>());
    }
}
