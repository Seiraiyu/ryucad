#[path = "support/board_gen.rs"]
#[allow(dead_code)]
mod board_gen;
use board_gen::next;
use ryueda::board::pour::{PourInfo, UNCAPPED, fill_all, fill_in_order};
use ryueda::board::{drc, pour::Pour, rules::Rules};
use ryueda::id::Id;
use std::sync::atomic::Ordering::SeqCst;
const MM: i64 = 1_000_000;

fn same(what: &str, g: &[PourInfo], w: &[PourInfo]) -> usize {
    assert_eq!(g.len(), w.len());
    for (g, w) in g.iter().zip(w) {
        assert_eq!((&g.id, &g.polygons.polygons, &g.regions, &g.places, &g.thermals, g.islands_removed, &g.uncertain, &g.drawn),
                   (&w.id, &w.polygons.polygons, &w.regions, &w.places, &w.thermals, w.islands_removed, &w.uncertain, &w.drawn), "{what}");
    }
    g.iter().filter(|x| !x.polygons.polygons.is_empty()).count()
}

fn go(what: &str, pours: &[(Id, Pour)], c: &drc::BoardCheck, seed: u64, rounds: usize) -> (usize, usize) {
    let mut r = seed ^ 0x2716;
    let nets: Vec<String> = { let mut v: Vec<String> = c.shapes.tracks.iter().map(|t| t.net.clone()).chain(c.shapes.pads.iter().filter_map(|p| p.net.clone())).collect(); v.sort(); v.dedup(); v };
    let (mut full, mut n) = (0, 0);
    for k in 0..rounds {
        // straddling the threshold, the board's size and far past it
        let sizes = [99, 100, 101, 105, 120, 150, 200, 400, 1000, 3000];
        let nm = sizes[(next(&mut r) % 10) as usize] * MM + (next(&mut r) % 3) as i64 - 1;
        let field = ["clearance_nm", "hole_clearance_nm", "edge_clearance_nm", "plane_clearance_nm", "thermal_gap_nm"][(next(&mut r) % 5) as usize];
        let net = &nets[(next(&mut r) % nets.len() as u64) as usize];
        let scope = match next(&mut r) % 5 { 0 => serde_json::json!({"net": net}), 1 => serde_json::json!({"kind": "via"}), 2 => serde_json::json!({"kind":"smd_pad"}), 3 => serde_json::json!({"all":[{"net":net},{"kind":"track"}]}), _ => serde_json::json!({"layer":["top"]}) };
        let mut rules: Rules = c.rules.clone();
        let mut file = serde_json::to_value(&rules.file).unwrap();
        if field == "thermal_gap_nm" {
            // through the pours below
        } else if next(&mut r) % 3 == 0 {
            file["defaults"][field] = nm.into();
        } else {
            file["scoped"]["zz"] = serde_json::json!({"priority": 999, "scope": scope, "set": {field: nm}});
        }
        let Ok(f) = serde_json::from_value(file.clone()) else { panic!("{file}") };
        let made = Rules::from_parts(rules.preset.clone(), Some(f), rules.class_of.clone());
        rules.file = made.file; rules.order = made.order;
        let mut pours = pours.to_vec();
        if field == "thermal_gap_nm" { for (_, p) in &mut pours { p.thermal = Some(ryueda::board::pour::ThermalRule{gap_nm: nm.min(400*MM), spoke_nm: MM/2}); } }
        else if next(&mut r) % 4 == 0 { let j = (next(&mut r) % pours.len() as u64) as usize; pours[j].1.clearance_nm = Some(nm); }
        let what = format!("{what} round {k} {field} {nm} {scope}");
        UNCAPPED.store(true, SeqCst);
        let main = fill_in_order(&pours, &c.shapes, &rules, &c.preset, &[]);
        UNCAPPED.store(false, SeqCst);
        full += same(&what, &fill_in_order(&pours, &c.shapes, &rules, &c.preset, &[]), &main);
        let cold = fill_all(&pours, &c.shapes, &rules, &c.preset, &[]);
        same(&what, &cold, &main);
        // and as an edit back from the board's own rules' fills, both ways
        let own = fill_all(&pours, &c.shapes, &c.rules, &c.preset, &cold);
        same(&what, &own, &fill_in_order(&pours, &c.shapes, &c.rules, &c.preset, &[]));
        same(&what, &fill_all(&pours, &c.shapes, &rules, &c.preset, &own), &main);
        n += main.len();
    }
    (full, n)
}
fn pours_of(p: &ryueda::project::Project, id: &Id) -> Vec<(Id, Pour)> {
    p.boards[id].pours.iter().filter(|(_, l)| l.faults.is_empty()).filter_map(|(k, l)| Some((k.clone(), l.item.as_ref().ok()?.clone()))).collect()
}
#[test]
fn capped_is_uncapped() {
    let n: u64 = std::env::var("N").ok().and_then(|x| x.parse().ok()).unwrap_or(20);
    let id = Id::parse("main", "board").unwrap();
    let (mut a, mut b) = (0, 0);
    let shard: u64 = std::env::var("SHARD").ok().and_then(|x| x.parse().ok()).unwrap_or(0);
    for seed in shard * 1000 + 20..shard * 1000 + 20 + n {
        let spec = board_gen::seeded_multilayer(seed);
        let d = tempfile::tempdir().unwrap();
        board_gen::write(d.path(), &spec);
        let p = ryueda::project::Project::load(d.path()).unwrap();
        let c = drc::check(&p, &p.boards[&id]).unwrap();
        let nets: Vec<String> = c.shapes.tracks.iter().map(|t| t.net.clone()).collect();
        let mut r = seed;
        let bb = c.shapes.outline.bounds().unwrap();
        let mut pours = vec![];
        for k in 0..5u64 {
            let net = &nets[(next(&mut r) % nets.len() as u64) as usize];
            let l = if k % 2 == 0 { "top" } else { "bottom" };
            let mut at = |lo: i64, hi: i64| lo - 5*MM + (next(&mut r) % ((hi - lo + 5*MM) as u64)) as i64;
            let (x, y) = (at(bb.min.x, bb.max.x), at(bb.min.y, bb.max.y));
            let (w, h) = (4*MM + (next(&mut r) % 30_000_000) as i64, 4*MM + (next(&mut r) % 20_000_000) as i64);
            let v = if k == 4 { serde_json::json!({"net":net,"layer":"bottom","whole":true}) } else {
              serde_json::json!({"net":net,"layer":l,"priority":(next(&mut r)%3) as i64,"islands": if next(&mut r)%2==0 {"keep"} else {"remove"}, "contour":{"start":[x,y],"edges":[{"type":"line","to":[x+w,y]},{"type":"line","to":[x+w,y+h]},{"type":"line","to":[x,y+h]},{"type":"line","to":[x,y]}]}}) };
            pours.push((Id::parse(&format!("p{k}"), "pour").unwrap(), serde_json::from_value(v).unwrap()));
        }
        let (x, y) = go(&format!("seed {seed}"), &pours, &c, seed, 6);
        a += x; b += y;
        println!("seed {seed} {:?}: {x} of {y} filled", bb);
    }
    println!("random: {a} non-empty of {b}");
    assert!(a > 0);
}
#[test]
fn committed() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/cli-fixtures");
    for name in ["buck-board", "rp2040-placed", "rp2040-tc-placed", "rp2040-searched-open", "rp2040-round"].into_iter().enumerate().filter(|(i, _)| std::env::var("SHARD").map_or(true, |s| s == i.to_string())).map(|x| x.1) {
        let p = ryueda::project::Project::load(&root.join(name).join("board")).unwrap();
        for (id, b) in &p.boards {
            let c = drc::check(&p, b).unwrap();
            let pours = pours_of(&p, id);
            let (x, y) = go(name, &pours, &c, 7, if cfg!(debug_assertions) { 12 } else { 25 });
            println!("{name} {:?}: {x} non-empty of {y}", c.shapes.outline.bounds());
        }
    }
}
