
/// Reviewer's probe: what a click takes against what is drawn, over views,
/// projections and one to three planes, and what a pick costs.
#[test]
fn rv_clicks_against_pictures() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else { panic!("no adapter") };
    for (name, root) in [("gearbox", "gearbox"), ("radial-engine", "engine")] {
        let p = common::corpus(name);
        let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
        if !ws.wait_until(Duration::from_secs(200), |ws| ws.idle() && ws.part(root).is_some_and(|r| !r.solids.is_empty() && ws.model.drawn().count() == r.solids.len())) {
            println!("RV {name}: not drawn"); continue;
        }
        let whole = Picker::new(&ws.model);
        let (lo, hi) = whole.bounds().unwrap();
        let c = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
        let mut scene = Scene::new(&device, &adapter);
        scene.sync(&device, &ws.model, c);
        let pl = |o: [f64; 3], n: [f64; 3]| { let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt(); ryucad::section::Plane { origin_m: o, normal: n.map(|x| x / l) } };
        let sets = vec![
            ("none", vec![]),
            ("x0", vec![pl([0.0; 3], [1.0, 0.0, 0.0])]),
            ("-x0", vec![pl([0.0; 3], [-1.0, 0.0, 0.0])]),
            ("y0", vec![pl([0.0; 3], [0.0, -1.0, 0.0])]),
            ("oblique", vec![pl(c, [0.6, -0.5, 0.33])]),
            ("x,z", vec![pl([0.0; 3], [1.0, 0.0, 0.0]), pl(c, [0.0, 0.0, 1.0])]),
            ("slab", vec![pl(c.map(|x| x + 0.004), [1.0, 0.0, 0.0]), pl(c.map(|x| x - 0.004), [-1.0, 0.0, 0.0])]),
            ("corner", vec![pl(c, [1.0, 0.0, 0.0]), pl(c, [0.0, -1.0, 0.0]), pl(c, [0.0, 0.0, 1.0])]),
        ];
        let size = 400u32;
        for (set, planes) in &sets {
            let picker = Picker::new(&ws.model).with_sections(planes);
            let (mut n, mut bad, mut ex, mut us) = ([0usize; 3], [0usize; 3], Vec::new(), Vec::new());
            for view in [StandardView::Iso, StandardView::Front, StandardView::Right, StandardView::Bottom] {
                for ortho in [false, true] {
                    let mut camera = view::frame(lo, hi, view, view::DEFAULT_PROJECTION);
                    if ortho { let h = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f64::max); camera = view::frame(lo, hi, view, view::Projection::Orthographic { height: h }); }
                    let pr = Projector::new(&camera, 1.0, c, 0.3);
                    scene.cut(scene::Cut::of(planes, &camera));
                    let list = DrawList { reference: c, matrix: pr.matrix(c), perspective: pr.line_pull(), light: scene::light(&camera), edges: false, faces: &[], background: theme::BACKGROUND, overlay: &[], glass: &[] };
                    scene.render(&device, &queue, [size; 2], &list);
                    let px = scene.read_pixels(&device, &queue).unwrap().2;
                    let col = |x: u32, y: u32| &px[((y * size + x) * 4) as usize..][..3];
                    for (x, y) in (2..size - 2).flat_map(|y| (2..size - 2).map(move |x| (x, y))) {
                        if (x + 3 * y) % 11 != 0 { continue; }
                        let k = [0, 1, 2].map(|k| col(x, y)[k]);
                        if !(0..25).all(|i| close(col(x + i % 5 - 2, y + i / 5 - 2), k, 12)) { continue; }
                        let what = if close(&k, srgb(theme::BACKGROUND), 1) { 0 } else if ryucad::render::CUT_TINTS.iter().any(|t| close(&k, srgb(*t), 1)) { 1 } else { 2 };
                        let at = [f64::from(x) + 0.5, f64::from(y) + 0.5];
                        let t = std::time::Instant::now();
                        let hit = picker.pick_with(&pr, [f64::from(size); 2], at, Filter::faces());
                        us.push(t.elapsed().as_secs_f64() * 1e6);
                        n[what] += 1;
                        if hit.is_some() != (what == 2) { bad[what] += 1; if ex.len() < 4 { ex.push(format!("{view:?} ortho {ortho} {x},{y} {k:?} {:?}", hit.map(|h| h.feature))); } }
                    }
                }
            }
            us.sort_by(f64::total_cmp);
            println!("RV {name} {set}: background {} (wrong {}), cut {} (wrong {}), face {} (wrong {}); pick median {:.1} us, p99 {:.1}, worst {:.1}", n[0], bad[0], n[1], bad[1], n[2], bad[2], us[us.len() / 2], us[us.len() * 99 / 100], us[us.len() - 1]);
            for e in ex { println!("RV    {e}"); }
        }
    }
}
