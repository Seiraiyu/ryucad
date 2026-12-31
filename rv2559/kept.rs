
/// A tube cut through its far wall, seen from the kept side: the cut can't
/// be seen, so the near wall draws as with no plane.
#[test]
fn rv_kept_side() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else { println!("RV no gpu"); return; };
    let p = Project::new();
    p.ok(&["part", "create", "housing"]);
    p.ok(&["feature", "add", "housing", "cylinder", "--id", "body", "--param", "radius=16", "--param", "height=40", "--origin", "0,0,-20"]);
    p.ok(&["feature", "add", "housing", "cylinder", "--id", "bore", "--param", "radius=6", "--param", "height=40", "--origin", "0,0,-20", "--operation", "cut", "--target", "body"]);
    p.ok(&["part", "create", "unit", "--assembly"]);
    p.ok(&["feature", "add", "unit", "instance", "--id", "h", "--of", "housing"]);
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(Duration::from_secs(30), |ws| ws.idle() && ws.model.drawn().count() == 1));
    let picker = Picker::new(&ws.model);
    let (lo, hi) = picker.bounds().unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let mut scene = Scene::new(&device, &adapter);
    scene.sync(&device, &ws.model, centre);
    let size = 400u32;
    for view in [StandardView::Front, StandardView::Iso] {
        let camera = view::frame(lo, hi, view, view::DEFAULT_PROJECTION);
        let (_, _, f) = camera.basis();
        let pr = Projector::new(&camera, 1.0, centre, 0.04);
        let mut draw = |planes: &[ryucad::section::Plane]| {
            scene.cut(scene::Cut::of(planes, &camera));
            let list = DrawList { reference: centre, matrix: pr.matrix(centre), perspective: pr.line_pull(), light: scene::light(&camera), edges: false, faces: &[], background: theme::BACKGROUND, overlay: &[], glass: &[] };
            scene.render(&device, &queue, [size, size], &list);
            scene.read_pixels(&device, &queue).unwrap().2
        };
        let whole = draw(&[]);
        for off in [0.0, 0.003, 0.010, 0.014] {
            // The cut side is the far one.
            let l = (f[0] * f[0] + f[1] * f[1]).sqrt();
            let n = [f[0] / l, f[1] / l, 0.0];
            let cut = draw(&[ryucad::section::Plane { origin_m: n.map(|x| x * off), normal: n }]);
            let (mut same, mut differ) = (0, 0);
            for y in 0..size as usize { for x in 0..size as usize {
                let i = (y * size as usize + x) * 4;
                if close(&whole[i..i + 3], srgb(theme::BACKGROUND), 2) { continue; }
                if (0..3).all(|k| whole[i + k].abs_diff(cut[i + k]) <= 2) { same += 1 } else { differ += 1 }
            }}
            println!("RV {view:?} plane {off} m behind the axis: {same} pixels as uncut, {differ} differ");
            if differ > 1000 { let f = std::fs::File::create(format!("/tmp/rv2545/kept-{view:?}-{off}.png")).unwrap(); let mut e = png::Encoder::new(f, size, size); e.set_color(png::ColorType::Rgba); e.write_header().unwrap().write_image_data(&cut).unwrap(); }
        }
    }
}
