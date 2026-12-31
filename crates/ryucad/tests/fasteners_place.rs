//! Fastener stacks placed through the protocol (ryucad 50.B, design 1500
//! phases 3-4): by intent, series, MPN and part; washers, nuts and the
//! refusals; a pattern placed once; undo, dry runs, the same bytes twice
//! and plates moved under a stack. Catalogue lengths come from a fake
//! cache in a temp folder, so nothing reaches the network.

mod common;

use common::{call, must, project};
use ryucad::components::cache::{Model, Series, write_series};
use ryucad::session::Session;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

/// Part `id`: a `x × y × z` mm box `b`, a datum point `c` at `(at, z)` and
/// hole `h` there with `hole`'s fields (`{"spec": …}` or the hole's own).
fn plate(s: &mut Session, id: &str, xyz: [f64; 3], at: [f64; 2], hole: Value) {
    must(s, "part.create", json!({"part": id}));
    must(
        s,
        "feature.add",
        json!({"part": id, "type": "box", "id": "b",
               "params": {"x": xyz[0], "y": xyz[1], "z": xyz[2]}}),
    );
    must(
        s,
        "feature.add",
        json!({"part": id, "type": "point", "id": "c", "by": "coordinates",
               "coordinates": [at[0], at[1], xyz[2]]}),
    );
    let mut h = json!({"part": id, "type": "hole", "id": "h", "targets": ["b"],
                       "places": {"a": {"at": format!("{id}/c")}}});
    for (k, v) in hole.as_object().unwrap() {
        h[k] = v.clone();
    }
    must(s, "feature.add", h);
}

fn spec(s: &str) -> Value {
    json!({"spec": s})
}

/// Instance `id` of `of` in `frame` at `origin` (mm).
fn place(s: &mut Session, id: &str, of: &str, origin: [f64; 3], fixed: bool) {
    must(
        s,
        "feature.add",
        json!({"part": "frame", "type": "instance", "id": id, "of": of, "fixed": fixed,
               "placement": {"origin": origin}}),
    );
}

fn frame(s: &mut Session) {
    must(
        s,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    );
}

/// Component `id`: an ISO 4762 M3 × `length` mm socket head screw.
fn screw(s: &mut Session, id: &str, length: f64) {
    must(s, "part.create", json!({"part": id}));
    must(
        s,
        "feature.add",
        json!({"part": id, "type": "component", "id": "component",
               "family": "socket_head_screw", "thread": "iso_metric:M3",
               "dimensions": {"length": format!("{length} mm"), "head_diameter": "5.5 mm",
                              "head_height": "3 mm", "socket_across_flats": "2.5 mm",
                              "socket_depth": "1.3 mm"}}),
    );
}

/// `top` (20 × 20 × 5, counterbored for an ISO 4762 M3 through) on
/// `base` (20 × 20 × 10, M3 tapped 6 deep, drilled 8), both at (10, 10).
fn stacked(s: &mut Session) {
    plate(
        s,
        "top",
        [20.0, 20.0, 5.0],
        [10.0, 10.0],
        spec("CBORE ISO4762 M3 THRU"),
    );
    plate(
        s,
        "base",
        [20.0, 20.0, 10.0],
        [10.0, 10.0],
        spec("M3x0.5-6H 6 DEEP, DRILL 8 DEEP 118DEG"),
    );
    frame(s);
    place(s, "b", "base", [0.0, 0.0, 0.0], true);
    place(s, "t", "top", [0.0, 0.0, 10.0], false);
}

/// Two 5 mm plates at (10, 10): `a` through ⌀3.4 (`x`, fixed at z 0)
/// under `c`, drilled through for an ISO 4762 M3 (`y`), whose intent
/// sizes the joint.
fn through(s: &mut Session) {
    plate(
        s,
        "a",
        [20.0, 20.0, 5.0],
        [10.0, 10.0],
        spec("DIA 3.4 THRU"),
    );
    plate(
        s,
        "c",
        [20.0, 20.0, 5.0],
        [10.0, 10.0],
        json!({"form": "simple", "depth": "through_all",
               "fastener": {"standard": "iso4762", "size": "M3"}}),
    );
    frame(s);
    place(s, "x", "a", [0.0, 0.0, 0.0], true);
    place(s, "y", "c", [0.0, 0.0, 5.0], false);
}

/// `top`'s counterbore depth, mm.
fn counterbore(s: &mut Session) -> f64 {
    let v = must(s, "holes.list", json!({"part": "top"}));
    v["holes"][0]["sizes"]["counterbore"]["depth"]["m"]
        .as_f64()
        .unwrap_or_else(|| panic!("a counterbore's depth in {v}"))
        * 1e3
}

/// components.json: ACME socket heads at `lengths`, an HN hex nut and an
/// FW flat washer, all M3, at `format`.
fn table_of(format: u32, lengths: Option<&[&str]>) -> Value {
    let mut m3 = json!({"thread": "iso_metric:M3", "head_diameter": "5.5 mm",
        "head_height": "3 mm", "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"});
    if let Some(l) = lengths {
        m3["lengths"] = json!(l);
    }
    json!({"format": format, "kind": "ryucad.components", "series": {
        "ACME": {"family": "socket_head_screw", "sizes": {"M3": m3}},
        "HN": {"family": "hex_nut", "sizes": {"M3": {"thread": "iso_metric:M3",
            "across_flats": "5.5 mm", "height": "2.4 mm"}}},
        "FW": {"family": "washer", "sizes": {"M3": {"thread": "iso_metric:M3",
            "inner_diameter": "3.2 mm", "outer_diameter": "7 mm", "thickness": "0.5 mm"}}}}})
}

fn write_table(dir: &Path, v: &Value) {
    std::fs::write(
        dir.join("components.json"),
        serde_json::to_string_pretty(v).unwrap(),
    )
    .unwrap();
}

/// components.json with EDLA's M3 head (ryucad ships no supplier's
/// dimension tables; the cache gives its lengths on sale).
fn edla(dir: &Path) {
    let mut t = table_of(2, None);
    t["series"]["EDLA"] = json!({"family": "socket_head_screw", "sizes": {"M3": {
        "thread": "iso_metric:M3", "head_diameter": "5.5 mm", "head_height": "3 mm",
        "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"}}});
    write_table(dir, &t);
}

fn table(dir: &Path) {
    write_table(dir, &table_of(2, Some(&["6 mm", "8 mm", "10 mm", "16 mm"])));
}

/// A catalogue cache holding JLCMC's EDLA at M3 × 6, 8 and 12, set as
/// the session's.
fn fake_cache(s: &mut Session) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let m = |mpn: &str| Model {
        mpn: mpn.into(),
        code: "EDLA-S1".into(),
        params: Default::default(),
        prices: Vec::new(),
    };
    write_series(
        dir.path(),
        &Series {
            source: "jlcmc".into(),
            series: "EDLA".into(),
            title: "Socket head".into(),
            category: "E02".into(),
            url: "https://jlcmc.com/product/s/E02/EDLA/x".into(),
            datasheet: String::new(),
            currency: "USD".into(),
            fetched_at: 0,
            attributes: Default::default(),
            models: vec![m("EDLA-S1-M3-L6"), m("EDLA-S1-M3-L8"), m("EDLA-S1-M3-L12")],
        },
    )
    .unwrap();
    s.set_components_root(dir.path().to_path_buf());
    dir
}

/// A cache holding EDLA in two product codes, each model `(mpn, code)`,
/// set as the session's.
fn coded_cache(s: &mut Session, models: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write_series(
        dir.path(),
        &Series {
            source: "jlcmc".into(),
            series: "EDLA".into(),
            title: "Socket head".into(),
            category: "E02".into(),
            url: "https://jlcmc.com/product/s/E02/EDLA/x".into(),
            datasheet: String::new(),
            currency: "USD".into(),
            fetched_at: 0,
            attributes: Default::default(),
            models: models
                .iter()
                .map(|(mpn, code)| Model {
                    mpn: (*mpn).into(),
                    code: (*code).into(),
                    params: Default::default(),
                    prices: Vec::new(),
                })
                .collect(),
        },
    )
    .unwrap();
    s.set_components_root(dir.path().to_path_buf());
    dir
}

fn findings(s: &mut Session) -> Value {
    must(s, "fasteners.check", json!({"part": "frame"}))["findings"].clone()
}

fn place_all(s: &mut Session, extra: Value) -> ryucad::error::Result<Value> {
    let mut p = json!({"part": "frame", "all": true});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    call(s, "fasteners.place", p)
}

fn close(got: &Value, want: f64) {
    let g = got
        .as_f64()
        .unwrap_or_else(|| panic!("a number, not {got}"));
    assert!((g - want).abs() < 1e-9, "{got} is not {want}");
}

/// Every file under `dir` but Git's, by path.
fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, at: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(at).unwrap() {
            let p = e.unwrap().path();
            if p.file_name().is_some_and(|n| n == ".git") {
                continue;
            }
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                let k = p
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(k, std::fs::read(&p).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// The assembly's feature `id` as `feature.show` gives it.
fn feature(s: &mut Session, id: &str) -> Value {
    must(s, "feature.show", json!({"part": "frame", "id": id}))
}

// Task 19: by intent, series, MPN and part.

#[test]
fn a_joint_by_intent_takes_the_one_series_of_its_family() {
    // The grip is 5 − c (c the counterbore's depth), 3 mm to engage and
    // 6 mm of thread: 8 − c to 11 − c. With c 3.4, 4.6 to 7.6 mm, and
    // ACME's 6 mm is the one in range.
    let (dir, mut s) = project();
    stacked(&mut s);
    table(dir.path());
    let c = counterbore(&mut s);
    let l = &must(&mut s, "fasteners.list", json!({"part": "frame"}))["joints"][0]["lengths"];
    close(&l["min_mm"], 8.0 - c);
    close(&l["max_mm"], 11.0 - c);
    let v = place_all(&mut s, json!({})).unwrap();
    assert_eq!(v["placed"][0]["pieces"][0]["part"], "acme-m3-l6", "{v}");
    assert_eq!(v["placed"][0]["source"], "components.json");
    assert_eq!(findings(&mut s), json!([]));
}

#[test]
fn a_joint_by_series_from_a_fake_cache_takes_the_shortest_that_fits() {
    // 4.6 to 7.6 mm: of EDLA's 6, 8 and 12, the 6.
    let (dir, mut s) = project();
    stacked(&mut s);
    edla(dir.path());
    let _cache = fake_cache(&mut s);
    let v = place_all(&mut s, json!({"screw": "EDLA"})).unwrap();
    let p = &v["placed"][0];
    assert_eq!(p["source"], "catalogue", "{v}");
    assert_eq!(p["pieces"][0]["mpn"], "EDLA-S1-M3-L6", "{v}");
    close(&p["length_mm"], 6.0);
    assert_eq!(findings(&mut s), json!([]));
}

#[test]
fn a_joint_by_mpn_or_part_takes_that_one_length() {
    let (dir, mut s) = project();
    stacked(&mut s);
    table(dir.path());
    // 8 mm is on sale but past 7.6: refused, saying what is.
    let e = place_all(&mut s, json!({"screw": "ACME", "length": "8 mm"})).unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::FastenerNoLength, "{e:?}");
    // An MPN is that one length.
    let mut t = table_of(2, Some(&["6 mm", "8 mm", "10 mm", "16 mm"]));
    t["series"]["EDLA"] = json!({"family": "socket_head_screw", "sizes": {"M3": {
        "thread": "iso_metric:M3", "head_diameter": "5.5 mm", "head_height": "3 mm",
        "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"}}});
    write_table(dir.path(), &t);
    let v = place_all(&mut s, json!({"screw": "EDLA-S1-M3-L6", "dry_run": true})).unwrap();
    assert_eq!(v["placed"][0]["pieces"][0]["mpn"], "EDLA-S1-M3-L6", "{v}");
    let e = place_all(&mut s, json!({"screw": "EDLA-S1-M3-L12"})).unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::FastenerNoLength, "{e:?}");
    // A part is used as it is, never made.
    screw(&mut s, "mine", 6.0);
    let v = place_all(&mut s, json!({"screw": "mine"})).unwrap();
    assert_eq!(v["placed"][0]["pieces"][0]["part"], "mine", "{v}");
    assert_eq!(v["placed"][0]["pieces"][0]["made"], false);
    assert_eq!(findings(&mut s), json!([]));
}

// Task 20: washers, nuts and the refusals.

#[test]
fn a_screw_relengths_in_the_product_code_it_was_placed_as() {
    // EDLA sells M3 × 5 and 6 in both codes; J2 also sells 4 and S1 8.
    // The joint takes 4.6 to 7.6 mm (review of 50.B: a re-length re-picked
    // by series, so it refused with choose_product_code, or swapped the
    // material where only the other code sold the length).
    let (dir, mut s) = project();
    stacked(&mut s);
    edla(dir.path());
    let _cache = coded_cache(
        &mut s,
        &[
            ("EDLA-J2-M3-L4", "EDLA-J2"),
            ("EDLA-J2-M3-L5", "EDLA-J2"),
            ("EDLA-J2-M3-L6", "EDLA-J2"),
            ("EDLA-S1-M3-L5", "EDLA-S1"),
            ("EDLA-S1-M3-L6", "EDLA-S1"),
            ("EDLA-S1-M3-L8", "EDLA-S1"),
        ],
    );
    let v = place_all(&mut s, json!({"screw": "EDLA-J2"})).unwrap();
    let joint = v["placed"][0]["joint"].as_str().unwrap().to_owned();
    assert_eq!(v["placed"][0]["pieces"][0]["mpn"], "EDLA-J2-M3-L5", "{v}");
    // --length alone keeps the code the screw was placed as.
    let v = call(
        &mut s,
        "fasteners.place",
        json!({"part": "frame", "joints": [joint], "length": "6 mm"}),
    )
    .unwrap_or_else(|e| panic!("re-length: {e:?}"));
    assert_eq!(v["placed"][0]["part"], "edla-j2-m3-l6", "{v}");
    assert_eq!(findings(&mut s), json!([]));
    // A J2 screw too short: the check's fix re-lengths it in J2, and the
    // fix it offers runs.
    must(&mut s, "part.create", json!({"part": "j4"}));
    must(
        &mut s,
        "feature.add",
        json!({"part": "j4", "type": "component", "id": "component",
               "family": "socket_head_screw", "thread": "iso_metric:M3",
               "supplier": {"name": "JLCMC", "mpn": "EDLA-J2-M3-L4"},
               "catalogue": {"source": "jlcmc", "series": "EDLA"},
               "dimensions": {"length": "4 mm", "head_diameter": "5.5 mm",
                              "head_height": "3 mm", "socket_across_flats": "2.5 mm",
                              "socket_depth": "1.3 mm"}}),
    );
    let screw = v["placed"][0]["relength"].as_str().unwrap().to_owned();
    must(
        &mut s,
        "feature.edit",
        json!({"part": "frame", "id": screw, "of": "j4"}),
    );
    let f = findings(&mut s);
    let short = f
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "fastener_short")
        .unwrap_or_else(|| panic!("short in {f}"))
        .clone();
    let fix = &short["fixes"][0];
    assert_eq!(fix["params"]["length"], "5 mm", "{short}");
    let v = call(
        &mut s,
        fix["method"].as_str().unwrap(),
        fix["params"].clone(),
    )
    .unwrap_or_else(|e| panic!("the fix: {e:?}"));
    assert_eq!(v["placed"][0]["part"], "edla-j2-m3-l5", "{v}");
    assert_eq!(findings(&mut s), json!([]));
}

#[test]
fn no_fix_is_offered_where_the_placed_code_sells_no_length_that_fits() {
    // Only S1 sells a length in range (6 mm): J2's screw gets no fix,
    // rather than one that swaps it to S1.
    let (dir, mut s) = project();
    stacked(&mut s);
    edla(dir.path());
    let _cache = coded_cache(
        &mut s,
        &[("EDLA-J2-M3-L4", "EDLA-J2"), ("EDLA-S1-M3-L6", "EDLA-S1")],
    );
    must(&mut s, "part.create", json!({"part": "j4"}));
    must(
        &mut s,
        "feature.add",
        json!({"part": "j4", "type": "component", "id": "component",
               "family": "socket_head_screw", "thread": "iso_metric:M3",
               "supplier": {"name": "JLCMC", "mpn": "EDLA-J2-M3-L4"},
               "catalogue": {"source": "jlcmc", "series": "EDLA"},
               "dimensions": {"length": "4 mm", "head_diameter": "5.5 mm",
                              "head_height": "3 mm", "socket_across_flats": "2.5 mm",
                              "socket_depth": "1.3 mm"}}),
    );
    let c = counterbore(&mut s);
    place(&mut s, "s", "j4", [10.0, 10.0, 15.0 - c], false);
    let f = findings(&mut s);
    let short = f
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "fastener_short")
        .unwrap_or_else(|| panic!("short in {f}"));
    assert_eq!(short["fixes"], json!([]), "{short}");
}

#[test]
fn a_nut_side_with_no_nut_is_refused_and_writes_nothing() {
    let (dir, mut s) = project();
    through(&mut s);
    table(dir.path());
    let before = snapshot(dir.path());
    let e = place_all(&mut s, json!({"screw": "ACME"})).unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::FastenerNeedsNut, "{e:?}");
    assert_eq!(e.details["series"], json!(["HN"]));
    assert_eq!(snapshot(dir.path()), before);
}

#[test]
fn a_screw_pick_of_a_nut_or_a_head_washer_alone_is_refused() {
    let (dir, mut s) = project();
    stacked(&mut s);
    table(dir.path());
    let before = snapshot(dir.path());
    // HN is a hex nut series, not a screw's.
    let e = place_all(&mut s, json!({"screw": "HN"})).unwrap_err();
    assert_eq!(e.details["reason"], "not_a_screw", "{e:?}");
    // head_washer puts the washer given under the head: none given.
    let e = place_all(&mut s, json!({"screw": "ACME", "head_washer": true})).unwrap_err();
    assert_eq!(e.details["reason"], "head_washer_without_washer", "{e:?}");
    assert_eq!(snapshot(dir.path()), before);
}

#[test]
fn washers_and_a_nut_stack_in_order_and_the_screw_passes_the_nut() {
    // Grip 10, the washers 0.5 each and the nut 2.4, and the screw passes
    // the nut by two pitches (1 mm): 14.4 mm at least, so ACME's 16.
    let (dir, mut s) = project();
    through(&mut s);
    table(dir.path());
    let v = place_all(
        &mut s,
        json!({"screw": "ACME", "nut": "HN", "washer": "FW", "head_washer": true}),
    )
    .unwrap();
    let roles: Vec<&str> = v["placed"][0]["pieces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["screw", "head_washer", "washer", "nut"], "{v}");
    close(&v["placed"][0]["length_mm"], 16.0);
    assert_eq!(findings(&mut s), json!([]));
    let j = must(&mut s, "fasteners.list", json!({"part": "frame"}));
    assert_eq!(
        j["joints"][0]["washers"].as_array().unwrap().len(),
        2,
        "{j}"
    );
}

#[test]
fn from_other_puts_the_head_under_the_bottom_plate() {
    // Reversed, the head seats on `x`'s bottom face, z 0, and the screw's
    // body runs up the world's +z: its own −z.
    let (dir, mut s) = project();
    through(&mut s);
    table(dir.path());
    screw(&mut s, "mine", 16.0);
    let v = place_all(
        &mut s,
        json!({"screw": "mine", "nut": "HN", "from": "other"}),
    )
    .unwrap();
    let id = v["placed"][0]["pieces"][0]["instance"]
        .as_str()
        .unwrap()
        .to_owned();
    let f = feature(&mut s, &id);
    let p = &f["pose"];
    close(&p["origin_m"][2], 0.0);
    for (i, want) in [0.0, 0.0, -1.0].into_iter().enumerate() {
        close(&p["z"][i], want);
    }
    assert_eq!(findings(&mut s), json!([]));
}

#[test]
fn from_other_into_a_thread_is_one_way() {
    let (dir, mut s) = project();
    stacked(&mut s);
    table(dir.path());
    let e = place_all(&mut s, json!({"from": "other"})).unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::InvalidParam);
    assert_eq!(e.details["reason"], "one_way", "{e:?}");
}

#[test]
fn none_on_sale_in_range_says_the_range_and_what_is_on_sale() {
    let (dir, mut s) = project();
    stacked(&mut s);
    write_table(dir.path(), &table_of(2, Some(&["4 mm", "40 mm"])));
    let c = counterbore(&mut s);
    let e = place_all(&mut s, json!({})).unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::FastenerNoLength, "{e:?}");
    close(&e.details["min_mm"], 8.0 - c);
    close(&e.details["max_mm"], 11.0 - c);
    assert_eq!(e.details["on_sale_mm"], json!([4.0, 40.0]));
}

#[test]
fn a_series_without_the_joints_size_is_a_size_mismatch() {
    let (dir, mut s) = project();
    stacked(&mut s);
    let mut t = table_of(2, Some(&["6 mm"]));
    let m3 = t["series"]["ACME"]["sizes"]["M3"].take();
    t["series"]["ACME"]["sizes"] = json!({"M4": m3});
    t["series"]["ACME"]["sizes"]["M4"]["thread"] = json!("iso_metric:M4");
    write_table(dir.path(), &t);
    let e = place_all(&mut s, json!({"screw": "ACME"})).unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::FastenerSizeMismatch, "{e:?}");
    assert_eq!(e.details["reason"], "series");
    assert_eq!(e.details["sizes"], json!(["M4"]));
}

#[test]
fn lengths_need_format_2_and_a_format_1_file_is_left_as_it_was() {
    let (dir, mut s) = project();
    stacked(&mut s);
    write_table(dir.path(), &table_of(1, Some(&["6 mm"])));
    let e = place_all(&mut s, json!({"screw": "ACME"})).unwrap_err();
    assert_eq!(e.details["reason"], "lengths_need_format_2", "{e:?}");
    // At format 1 with no lengths, --length is a one-off, and the file's
    // bytes are what they were.
    write_table(dir.path(), &table_of(1, None));
    let before = std::fs::read(dir.path().join("components.json")).unwrap();
    let v = place_all(&mut s, json!({"screw": "ACME", "length": "6 mm"})).unwrap();
    close(&v["placed"][0]["length_mm"], 6.0);
    assert_eq!(
        std::fs::read(dir.path().join("components.json")).unwrap(),
        before
    );
    assert_eq!(findings(&mut s), json!([]));
}

#[test]
fn a_part_of_the_chosen_name_that_isnt_the_component_is_refused() {
    let (dir, mut s) = project();
    stacked(&mut s);
    table(dir.path());
    must(&mut s, "part.create", json!({"part": "acme-m3-l6"}));
    let e = place_all(&mut s, json!({"screw": "ACME"})).unwrap_err();
    assert_eq!(e.details["reason"], "part_taken", "{e:?}");
    assert_eq!(e.details["part"], "acme-m3-l6");
}

// Task 21: a pattern placed once and counted by the BOM.

/// `top` and `base` as in `stacked`, each with an `n × n` grid of their
/// hole 5 mm apart from (5, 5), on 5 n mm square plates.
fn grid(s: &mut Session, n: u32) {
    let side = 5.0 * f64::from(n) + 5.0;
    for (id, z, hole) in [
        ("top", 5.0, "CBORE ISO4762 M3 THRU"),
        ("base", 10.0, "M3x0.5-6H 6 DEEP, DRILL 8 DEEP 118DEG"),
    ] {
        plate(s, id, [side, side, z], [5.0, 5.0], spec(hole));
        must(
            s,
            "feature.add",
            json!({"part": id, "type": "pattern", "id": "grid", "features": ["h"],
                   "direction": "x", "spacing": 5, "count": n,
                   "direction2": "y", "spacing2": 5, "count2": n}),
        );
    }
    frame(s);
    place(s, "b", "base", [0.0, 0.0, 0.0], true);
    place(s, "t", "top", [0.0, 0.0, 10.0], false);
}

fn bom_count(s: &mut Session, part: &str) -> u64 {
    let v = must(s, "bom.get", json!({"part": "frame"}));
    v["tree"]["children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["part"] == part)
        .map(|r| r["quantity"]["count"].as_u64().unwrap())
        .unwrap_or_else(|| panic!("no {part} in {v}"))
}

#[test]
fn a_hundred_hole_pattern_places_one_seed_and_the_bom_counts_a_hundred() {
    let (dir, mut s) = project();
    grid(&mut s, 10);
    table(dir.path());
    let mut live = ryucad::live::Live::new();
    let v = call_live(
        &mut s,
        &mut live,
        "fasteners.place",
        json!({"part": "frame", "all": true, "screw": "ACME"}),
    );
    assert_eq!(v["placed"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(v["placed"][0]["count"], 100);
    assert_eq!(v["placed"][0]["follows"], "frame/t/grid");
    let list = must(&mut s, "feature.list", json!({"part": "frame"}));
    let types: Vec<&str> = list["features"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["type"].as_str())
        .collect();
    assert_eq!(
        types.iter().filter(|t| **t == "instance_pattern").count(),
        1,
        "{list}"
    );
    assert_eq!(types.iter().filter(|t| **t == "instance").count(), 3);
    assert_eq!(bom_count(&mut s, "acme-m3-l6"), 100);
    assert_eq!(findings(&mut s), json!([]));
    // --no-pattern: a hundred stacks, each its own instance.
    call_live(&mut s, &mut live, "undo", json!({}));
    let v = call_live(
        &mut s,
        &mut live,
        "fasteners.place",
        json!({"part": "frame", "all": true, "screw": "ACME", "no_pattern": true}),
    );
    assert_eq!(v["placed"].as_array().unwrap().len(), 100);
    assert_eq!(bom_count(&mut s, "acme-m3-l6"), 100);
}

/// `top` (40 × 20 × 5, counterbored for an ISO 4762 M3 at (10, 10) and,
/// by a pattern, at (30, 10)) over two 20 mm square bases, each tapped as
/// `taps` says.
fn two_bases(s: &mut Session, taps: [&str; 2]) {
    let cbore = spec("CBORE ISO4762 M3 THRU");
    plate(s, "top", [40.0, 20.0, 5.0], [10.0, 10.0], cbore);
    must(
        s,
        "feature.add",
        json!({"part": "top", "type": "pattern", "id": "row", "features": ["h"],
               "direction": "x", "spacing": 20, "count": 2}),
    );
    frame(s);
    for (id, tap, x) in [("left", taps[0], 0.0), ("right", taps[1], 20.0)] {
        plate(s, id, [20.0, 20.0, 10.0], [10.0, 10.0], spec(tap));
        place(s, &id[..1], id, [x, 0.0, 0.0], true);
    }
    place(s, "t", "top", [0.0, 0.0, 10.0], false);
}

/// `two_bases` placed with ACME screws at `lengths`: each stack its own,
/// with no pattern following a seed, and each screw's length in mm.
fn placed_apart(taps: [&str; 2], lengths: &[&str]) -> Vec<f64> {
    let (dir, mut s) = project();
    two_bases(&mut s, taps);
    write_table(dir.path(), &table_of(2, Some(lengths)));
    let v = place_all(&mut s, json!({"screw": "ACME"})).unwrap();
    let placed = v["placed"].as_array().unwrap();
    assert_eq!(placed.len(), 2, "{v}");
    for p in placed {
        assert_eq!((&p["count"], &p["follows"]), (&json!(1), &Value::Null));
    }
    let list = must(&mut s, "feature.list", json!({"part": "frame"}));
    let of = |kind: &str| {
        let all = list["features"].as_array().unwrap();
        all.iter().filter(|f| f["type"] == kind).count()
    };
    assert_eq!(of("instance_pattern"), 0, "{list}");
    assert_eq!(of("instance"), 5, "three plates and two screws: {list}");
    assert_eq!(findings(&mut s), json!([]));
    let mut mm: Vec<f64> = placed
        .iter()
        .map(|p| p["length_mm"].as_f64().unwrap())
        .collect();
    mm.sort_by(f64::total_cmp);
    mm
}

/// #1935: a pattern's copies over holes that differ aren't one stack
/// followed, though one length suits both.
#[test]
fn a_patterns_joints_through_unlike_holes_are_placed_apart() {
    let mm = placed_apart(
        [
            "M3x0.5-6H 6 DEEP, DRILL 8 DEEP 118DEG",
            "M3x0.5-6H 6 DEEP, DRILL 9 DEEP 118DEG",
        ],
        &["6 mm", "8 mm"],
    );
    assert_eq!(mm.len(), 2);
    assert!(mm.iter().all(|l| (l - 6.0).abs() < 1e-9), "{mm:?}");
}

/// #1935: nor are copies whose holes span the same but whose screws
/// differ. Over 1.6 mm of grip, the 6 mm thread takes a screw of 4.6 mm or
/// more; the 2.6 mm one, shorter than a diameter, takes 4.2 mm alone.
#[test]
fn a_patterns_joints_of_unlike_lengths_are_placed_apart() {
    let mm = placed_apart(
        [
            "M3x0.5-6H 6 DEEP, DRILL 8 DEEP 118DEG",
            "M3x0.5-6H 2.6 DEEP, DRILL 8 DEEP 118DEG",
        ],
        &["4.2 mm", "6 mm"],
    );
    assert!((mm[0] - 4.2).abs() < 1e-9, "{mm:?}");
    assert!((mm[1] - 6.0).abs() < 1e-9, "{mm:?}");
}

/// #1935: a stack in the plates' side faces, along their y: its mate's
/// offset is turned about z and then y, and is the frame its instance is
/// placed at.
#[test]
fn a_stack_in_a_side_face_is_turned_to_it() {
    let (dir, mut s) = project();
    frame(&mut s);
    for (id, thick, hole, at) in [
        (
            "base",
            10.0,
            "M3x0.5-6H 6 DEEP, DRILL 8 DEEP 118DEG",
            [0.0, 0.0, 0.0],
        ),
        ("top", 5.0, "CBORE ISO4762 M3 THRU", [0.0, 10.0, 0.0]),
    ] {
        must(&mut s, "part.create", json!({"part": id}));
        for f in [
            json!({"type": "box", "id": "b", "params": {"x": 20.0, "y": thick, "z": 20.0}}),
            json!({"type": "point", "id": "c", "by": "coordinates",
                   "coordinates": [8.0, thick, 12.0]}),
            json!({"type": "hole", "id": "h", "targets": ["b"], "spec": hole,
                   "places": {"a": {"at": format!("{id}/c")}}}),
        ] {
            let mut f = f;
            f["part"] = json!(id);
            must(&mut s, "feature.add", f);
        }
        place(&mut s, &id[..1], id, at, id == "base");
    }
    table(dir.path());
    let v = place_all(&mut s, json!({})).unwrap();
    let screw = v["placed"][0]["pieces"][0]["instance"]
        .as_str()
        .unwrap_or_else(|| panic!("a screw in {v}"))
        .to_owned();
    let numbers = |v: &Value| -> Vec<f64> {
        let one = |x: &Value| match x.as_str() {
            Some(t) => t.split(' ').next().unwrap().parse().unwrap(),
            None => x.as_f64().unwrap(),
        };
        v.as_array().unwrap().iter().map(one).collect()
    };
    // As the files hold them.
    let file = |id: &str| -> Value {
        let at = snapshot(dir.path());
        let end = format!("/{id}.json");
        let (_, text) = at.iter().find(|(k, _)| k.ends_with(&end)).unwrap();
        serde_json::from_slice(text).unwrap()
    };
    let (instance, mate) = (file(&screw), file(&format!("{screw}-mate")));
    let (at, offset) = (&instance["pose"], &mate["a"]["offset"]);
    assert_eq!(mate["a"]["instance"], json!(["t"]), "{mate}");
    // `t` is `top` moved 10 mm along y; the offset is in mm, a pose in m.
    let (o, p) = (numbers(&offset["origin"]), numbers(&at["origin_m"]));
    for (k, by) in [0.0, 10.0, 0.0].iter().enumerate() {
        assert!((o[k] + by - p[k] * 1e3).abs() < 1e-6, "{instance} {mate}");
    }
    let turns = offset["rotate"].as_array().unwrap();
    assert_eq!(
        turns.iter().map(|t| &t["about"]).collect::<Vec<_>>(),
        ["z", "y"]
    );
    let angle = |k: usize| {
        let t = turns[k]["angle"].as_str().unwrap();
        let t = t.strip_suffix(" deg").unwrap();
        t.parse::<f64>().unwrap().to_radians()
    };
    let [(sf, cf), (st, ct)] = [angle(0), angle(1)].map(ryukei::math::sin_cos);
    let near = |got: Vec<f64>, want: [f64; 3]| {
        let off = got.iter().zip(want).map(|(a, b)| (a - b).abs());
        assert!(off.fold(0.0, f64::max) < 1e-9, "{got:?} is not {want:?}");
    };
    // The head looks out of `top`'s far side; both axes are the offset's.
    near(numbers(&at["z"]), [0.0, 1.0, 0.0]);
    near(numbers(&at["z"]), [cf * st, sf * st, ct]);
    near(numbers(&at["x"]), [cf * ct, sf * ct, -st]);
    assert_eq!(findings(&mut s), json!([]));
}

// Task 22: undo, dry run, the same bytes twice and plates moved.

fn call_live(s: &mut Session, live: &mut ryucad::live::Live, m: &str, p: Value) -> Value {
    ryucad::server::handle_live(
        s,
        Some(live),
        None,
        ryucad::proto::Request::from_rpc(m, Some(p)).unwrap(),
    )
    .unwrap_or_else(|e| panic!("{m}: {e}"))
}

fn entries(s: &mut Session, live: &mut ryucad::live::Live) -> usize {
    call_live(s, live, "activity.log", json!({}))["entries"]
        .as_array()
        .map_or(0, Vec::len)
}

#[test]
fn one_undo_puts_back_every_file_a_place_wrote() {
    let (dir, mut s) = project();
    through(&mut s);
    table(dir.path());
    let mut live = ryucad::live::Live::new();
    let before = snapshot(dir.path());
    let n = entries(&mut s, &mut live);
    call_live(
        &mut s,
        &mut live,
        "fasteners.place",
        json!({"part": "frame", "all": true, "screw": "ACME", "nut": "HN",
               "washer": "FW", "head_washer": true}),
    );
    assert_ne!(snapshot(dir.path()), before);
    assert_eq!(entries(&mut s, &mut live), n + 1);
    call_live(&mut s, &mut live, "undo", json!({}));
    assert_eq!(snapshot(dir.path()), before);
}

#[test]
fn a_dry_run_writes_nothing_and_says_what_the_call_would_place() {
    let (dir, mut s) = project();
    stacked(&mut s);
    table(dir.path());
    let before = snapshot(dir.path());
    let dry = place_all(&mut s, json!({"dry_run": true})).unwrap();
    assert_eq!(dry["dry_run"], true);
    assert_eq!(snapshot(dir.path()), before);
    let real = place_all(&mut s, json!({})).unwrap();
    assert_eq!(dry["placed"], real["placed"]);
    assert_eq!(real["dry_run"], false);
}

#[test]
fn the_same_steps_write_the_same_bytes() {
    let one = || {
        let (dir, mut s) = project();
        through(&mut s);
        table(dir.path());
        place_all(
            &mut s,
            json!({"screw": "ACME", "nut": "HN", "washer": "FW", "head_washer": true}),
        )
        .unwrap();
        let mut files = snapshot(dir.path());
        // The manifest holds the project's own ID.
        files.retain(|k, _| k.starts_with("parts/") || k == "components.json");
        (dir, files)
    };
    let (_a, a) = one();
    let (_b, b) = one();
    assert!(
        a.keys().any(|k| k.contains("acme-m3-l16")),
        "{:?}",
        a.keys()
    );
    assert_eq!(a, b);
}

/// The world origin of the joint's first screw, from `fasteners.list`.
fn joint_origin(s: &mut Session) -> Value {
    let v = must(s, "fasteners.list", json!({"part": "frame"}));
    assert_eq!(
        v["joints"][0]["fasteners"].as_array().map_or(0, Vec::len),
        1,
        "{v}"
    );
    v["joints"][0]["origin_m"].clone()
}

#[test]
fn a_stack_moves_with_its_plates() {
    let (dir, mut s) = project();
    stacked(&mut s);
    table(dir.path());
    place_all(&mut s, json!({})).unwrap();
    let was = joint_origin(&mut s);
    // Both plates fixed where they go: a free plate's placement is only
    // the solve's start, which the stack's mates would pull back.
    for (id, z) in [("b", 0.0), ("t", 10.0)] {
        must(
            &mut s,
            "feature.edit",
            json!({"part": "frame", "id": id, "fixed": true,
                   "placement": {"origin": [20.0, 0.0, z]}}),
        );
    }
    let now = joint_origin(&mut s);
    close(&now[0], was[0].as_f64().unwrap() + 0.020);
    close(&now[1], was[1].as_f64().unwrap());
    assert_eq!(findings(&mut s), json!([]));
}

#[test]
fn a_thicker_plate_leaves_the_stack_unseated() {
    // The stack is mated to `t`'s frame, so a counterbore floor 1 mm
    // higher leaves the head 1 mm below it.
    let (dir, mut s) = project();
    stacked(&mut s);
    table(dir.path());
    place_all(&mut s, json!({})).unwrap();
    must(
        &mut s,
        "feature.edit",
        json!({"part": "top", "id": "b", "params": {"z": 6.0}}),
    );
    must(
        &mut s,
        "feature.edit",
        json!({"part": "top", "id": "c", "coordinates": [10.0, 10.0, 6.0]}),
    );
    let f = findings(&mut s);
    assert!(
        f.as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "fastener_misaligned" && f["details"]["reason"] == "not_seated"),
        "{f}"
    );
}

#[test]
fn one_refusal_writes_nothing_for_any_joint() {
    // Two joints: the first fits ACME's 6 mm; the second's base is
    // tapped 2 deep (2 − c + 5 + 3 at least, past its 2 mm thread's
    // reach), so no ACME length fits it, and neither is written.
    let (dir, mut s) = project();
    stacked(&mut s);
    plate(
        &mut s,
        "base2",
        [20.0, 20.0, 10.0],
        [10.0, 10.0],
        spec("M3x0.5-6H 2 DEEP, DRILL 4 DEEP 118DEG"),
    );
    plate(
        &mut s,
        "top2",
        [20.0, 20.0, 5.0],
        [10.0, 10.0],
        spec("CBORE ISO4762 M3 THRU"),
    );
    place(&mut s, "b2", "base2", [40.0, 0.0, 0.0], true);
    place(&mut s, "t2", "top2", [40.0, 0.0, 10.0], false);
    table(dir.path());
    let before = snapshot(dir.path());
    let e = place_all(&mut s, json!({})).unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::FastenerNoLength, "{e:?}");
    assert_eq!(snapshot(dir.path()), before);
}
