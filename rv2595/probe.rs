
/// Reviewer's probe: what a hover costs, and what it takes, on the scale board.
#[test]
fn rv_hover_cost() {
    let _one = common::one_at_a_time();
    if !gpu() { panic!("no adapter"); }
    let root = scale_board("rv-hover");
    let mut h = window(&root, egui::vec2(1280.0, 800.0));
    let rect = scale_opened(&mut h);
    let b = h.state().opened().unwrap().board.as_ref().unwrap();
    let (scene, cam) = (b.scene.as_ref().unwrap(), b.camera.unwrap());
    let visible: Vec<String> = b.layers.visible(scene, b.side).iter().map(|l| l.name.clone()).collect();
    let current = b.layers.current(scene, b.side);
    let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
    for o in scene.owners.values() { *kinds.entry(o.kind.clone()).or_default() += 1; }
    println!("RV owners {kinds:?} boxless {} rect {rect:?} zoom {}", scene.owners.values().filter(|o| o.bbox == [0; 4]).count(), cam.zoom);
    let (mut lo, mut hi) = ([i64::MAX; 2], [i64::MIN; 2]);
    for o in scene.owners.values().filter(|o| o.kind == "part") {
        for k in 0..2 { lo[k] = lo[k].min(o.bbox[k]); hi[k] = hi[k].max(o.bbox[k + 2]); }
    }
    for (name, z) in [("fit", 1.0), ("x4", 4.0), ("x20", 20.0)] {
        let reach = (ryueda_app::ui::canvas::REACH / (cam.zoom * z) * 1e6).round() as i64;
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = |n: i64| { s ^= s << 13; s ^= s >> 7; s ^= s << 17; (s % n as u64) as i64 };
        let mut times = Vec::new();
        for i in 0..1500 {
            let p = [lo[0] + next(hi[0] - lo[0]), lo[1] + next(hi[1] - lo[1])];
            let t = Instant::now();
            let got = ryueda_app::core::board::pick_kept(scene, &visible, current, p, reach, &|_| true);
            times.push(t.elapsed().as_secs_f64() * 1e3);
            println!("RVP {name} {i} {} {}", got.as_ref().map_or("-", |g| scene.owners.get(g).map_or("?", |o| o.kind.as_str())), got.as_deref().unwrap_or("-"));
        }
        times.sort_by(f64::total_cmp);
        println!("RV {name}: reach {reach} nm, median {:.3} ms, p95 {:.3}, worst {:.3}, sum {:.1}", times[750], times[1425], times[1499], times.iter().sum::<f64>());
    }
}
