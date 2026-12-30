//! The 3D view drawn on whatever GPU the machine has: software adapters
//! (lavapipe, WARP) count. See `common::gpu`.

mod common;

use common::{Project, gpu, ryucad};
use ryucad::view::{self, StandardView};
use ryucad_app::core::nav::Projector;
use ryucad_app::core::pick::Picker;
use ryucad_app::core::workspace::Workspace;
use ryucad_app::ui::scene::{self, DrawList, Scene, linear, theme};
use std::sync::Arc;
use std::time::Duration;

/// Held by each test for its whole run: lavapipe crashes (SIGSEGV) when
/// several tests draw at once, as `window.rs` found (#230).
fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

fn srgb(c: [f32; 3]) -> [u8; 3] {
    c.map(|x| (x * 255.0).round() as u8)
}

fn close(a: &[u8], b: [u8; 3], by: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= by)
}

#[test]
fn the_model_is_drawn_with_its_edges_and_painted_faces() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let p = Project::new().with_part();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(Duration::from_secs(30), |ws| ws.idle()
        && ws.model.meshes.len() == 2));
    let picker = Picker::new(&ws.model);
    let (lo, hi) = picker.bounds().unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let camera = view::frame(lo, hi, StandardView::Top, view::DEFAULT_PROJECTION);
    let pr = Projector::new(&camera, 1.0, centre, 0.02);
    let mut scene = Scene::new(&device, &adapter);
    scene.sync(&device, &ws.model, centre);
    let size = 160u32;
    let mut background = theme::BACKGROUND;
    let mut draw = |edges: bool, faces: &[scene::PaintedFace], background: [f32; 3]| {
        let list = DrawList {
            reference: centre,
            matrix: pr.matrix(centre),
            perspective: pr.line_pull(),
            light: scene::light(&camera),
            edges,
            faces,
            background,
            overlay: &[],
            glass: &[],
        };
        scene.render(&device, &queue, [size, size], &list);
        scene.read_pixels(&device, &queue).unwrap().2
    };
    let at = |px: &[u8], x: u32, y: u32| px[((y * size + x) * 4) as usize..][..3].to_vec();
    let plain = draw(true, &[], background);
    // The corner is background; the middle, the top of the box, is lit
    // surface.
    assert!(close(&at(&plain, 0, 0), srgb(theme::BACKGROUND), 2));
    let mid = at(&plain, size / 2, size / 2);
    assert!(!close(&mid, srgb(theme::BACKGROUND), 8), "{mid:?}");
    assert!(mid[0].abs_diff(mid[2]) < 20, "grey: {mid:?}");
    // Edges darken pixels; without them there are fewer dark ones.
    let dark = |px: &[u8]| px.chunks(4).filter(|c| c[0] < 80).count();
    assert!(dark(&plain) > dark(&draw(false, &[], background)));
    // Painting the face in the middle colours it.
    let hit = picker
        .pick(
            &pr,
            [f64::from(size), f64::from(size)],
            [f64::from(size) / 2.0; 2],
        )
        .unwrap();
    let key = (hit.part.clone(), hit.feature.clone());
    let mesh = ws.model.meshes[&key].mesh.as_ref().unwrap();
    let face = mesh
        .faces
        .iter()
        .position(|f| hit.entity.ends_with(&ryucad::mesh::name_hex(&f.name)))
        .unwrap();
    let painted = draw(true, &[(key, face, linear(theme::NOTE))], background);
    let blue = at(&painted, size / 2, size / 2);
    assert!(blue[2] > blue[0] + 40, "{blue:?}");
    // The same frame twice is the same pixels.
    assert_eq!(draw(true, &[], background), plain);
    // The dark theme's background.
    background = ryucad_app::ui::style::Look::default()
        .viewport_background(true, ryucad_app::ui::style::Contrast::Normal);
    let dark_frame = draw(true, &[], background);
    assert!(close(&at(&dark_frame, 0, 0), srgb(background), 2));
    assert!(at(&dark_frame, 0, 0)[0] < 90, "{:?}", at(&dark_frame, 0, 0));
}

/// A part coloured draws in its colour; made translucent, what is behind
/// it shows through, and one frame twice is the same pixels.
#[test]
fn colours_and_translucent_faces_draw() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let p = Project::new().with_part();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(Duration::from_secs(30), |ws| ws.idle()
        && ws.model.meshes.len() == 2));
    let picker = Picker::new(&ws.model);
    let (lo, hi) = picker.bounds().unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let camera = view::frame(lo, hi, StandardView::Top, view::DEFAULT_PROJECTION);
    let pr = Projector::new(&camera, 1.0, centre, 0.02);
    let mut scene = Scene::new(&device, &adapter);
    let size = 160u32;
    let mut draw = |ws: &Workspace| {
        scene.sync(&device, &ws.model, centre);
        let list = DrawList {
            reference: centre,
            matrix: pr.matrix(centre),
            perspective: pr.line_pull(),
            light: scene::light(&camera),
            edges: true,
            faces: &[],
            background: theme::BACKGROUND,
            overlay: &[],
            glass: &[],
        };
        scene.render(&device, &queue, [size, size], &list);
        scene.read_pixels(&device, &queue).unwrap().2
    };
    let at = |px: &[u8], x: u32, y: u32| -> Vec<i32> {
        px[((y * size + x) * 4) as usize..][..3]
            .iter()
            .map(|c| i32::from(*c))
            .collect()
    };
    // Beside the boss, on the box's top.
    let (x, y) = (size / 2 - 35, size / 2);
    let plain = draw(&ws);
    p.ok(&["colour", "p", "--colour", "#ff0000"]);
    assert!(ws.wait_until(Duration::from_secs(30), |ws| ws.idle()
        && ws.model.looks.len() == 2));
    let red = draw(&ws);
    let px = at(&red, x, y);
    assert!(px[0] > px[1] + 60 && px[0] > px[2] + 60, "{px:?}");
    assert_eq!(draw(&ws), red, "the same frame twice");
    p.ok(&["colour", "p/base", "--opacity", "0.3"]);
    assert!(ws.wait_until(Duration::from_secs(30), |ws| ws.idle()
        && ws.model.looks.values().any(|l| l.translucent())));
    let glass = draw(&ws);
    let g = at(&glass, x, y);
    // The background shows through: paler than the red, still reddish.
    assert!(g[1] > px[1] + 40, "{g:?} over {px:?}");
    assert!(g[0] > g[2], "{g:?}");
    assert_eq!(draw(&ws), glass, "the same frame twice");
    // Cleared, it draws as it did.
    p.ok(&["colour", "p", "p/base", "--clear"]);
    assert!(ws.wait_until(Duration::from_secs(30), |ws| ws.idle()
        && ws.model.looks.is_empty()));
    assert_eq!(draw(&ws), plain);
}

/// Edges hidden behind a face stay hidden, even zoomed in close: the eye
/// inside the model's bounding sphere, where the near plane is closest.
#[test]
fn hidden_edges_stay_hidden_close_up() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let p = Project::new();
    p.ok(&["part", "create", "p"]);
    // A wide slab over a small box, 8 mm apart.
    p.ok(&[
        "feature",
        "add",
        "p",
        "box",
        "--id",
        "under",
        "--param",
        "x=10",
        "--param",
        "y=10",
        "--param",
        "z=2",
        "--origin=-5,-5,0",
    ]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "box",
        "--id",
        "over",
        "--param",
        "x=40",
        "--param",
        "y=40",
        "--param",
        "z=2",
        "--origin=-20,-20,10",
    ]);
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(Duration::from_secs(30), |ws| ws.idle()
        && ws.model.meshes.len() == 2));
    let picker = Picker::new(&ws.model);
    let (lo, hi) = picker.bounds().unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let radius = ((0..3)
        .map(|k| (hi[k] - lo[k]) * (hi[k] - lo[k]))
        .sum::<f64>())
    .sqrt()
        / 2.0;
    // 6 mm above the slab, looking straight down: the small box's edges
    // are in view, behind the slab.
    let camera = view::Camera {
        eye: [0.0, 0.0, 0.018],
        target: [0.0, 0.0, 0.0],
        up: [0.0, 1.0, 0.0],
        projection: view::Projection::Perspective { fov_deg: 90.0 },
    };
    let pr = Projector::new(&camera, 1.0, centre, radius);
    let mut scene = Scene::new(&device, &adapter);
    scene.sync(&device, &ws.model, centre);
    let size = 160u32;
    let list = DrawList {
        reference: centre,
        matrix: pr.matrix(centre),
        perspective: pr.line_pull(),
        light: scene::light(&camera),
        edges: true,
        faces: &[],
        overlay: &[],
        glass: &[],
        background: theme::BACKGROUND,
    };
    scene.render(&device, &queue, [size, size], &list);
    let px = scene.read_pixels(&device, &queue).unwrap().2;
    // All slab: lit surface everywhere, no edge lines.
    let edge = srgb(theme::EDGE);
    let lines = px.chunks(4).filter(|c| close(&c[..3], edge, 24)).count();
    assert_eq!(lines, 0, "hidden edges drawn over the slab");
}

/// Sketches draw in their solve state's colour on the face they lie on,
/// and hide behind solids as edges do.
#[test]
fn sketches_show_on_faces_and_hide_behind_them() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let p = Project::new().with_part().with_top_sketch();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    let key = ("p".to_owned(), "top".to_owned());
    let drawn = |ws: &Workspace, z: f64| {
        ws.model
            .sketches
            .get(&key)
            .is_some_and(|d| (d.dots[0].at[2] - z).abs() < 1e-9)
    };
    assert!(ws.wait_until(Duration::from_secs(30), |ws| ws.idle()
        && ws.model.meshes.len() == 2
        && drawn(ws, 0.005)));
    let size = 160u32;
    let mut scene = Scene::new(&device, &adapter);
    let mut blue = |ws: &Workspace| {
        let picker = Picker::new(&ws.model);
        let (lo, hi) = picker.bounds().unwrap();
        let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
        let camera = view::frame(lo, hi, StandardView::Top, view::DEFAULT_PROJECTION);
        let pr = Projector::new(&camera, 1.0, centre, 0.02);
        scene.sync(&device, &ws.model, centre);
        let s = f64::from(size);
        let overlay = ryucad_app::core::sketch::overlay(
            ws.model.sketches.values().map(|d| &**d),
            &pr,
            [s, s],
            1.0,
        );
        let list = DrawList {
            reference: centre,
            matrix: pr.matrix(centre),
            perspective: pr.line_pull(),
            light: scene::light(&camera),
            edges: true,
            faces: &[],
            background: theme::BACKGROUND,
            overlay: &overlay,
            glass: &[],
        };
        scene.render(&device, &queue, [size, size], &list);
        let px = scene.read_pixels(&device, &queue).unwrap().2;
        let under = srgb(ryucad::render::SKETCH_UNDER);
        px.chunks(4).filter(|c| close(&c[..3], under, 24)).count()
    };
    assert!(blue(&ws) > 60, "the sketch on the top face shows");
    // Under the box, seen from above, it is hidden.
    p.ok(&["feature", "edit", "p", "top", "--origin", "0,0,-1"]);
    assert!(ws.wait_until(Duration::from_secs(30), |ws| ws.idle() && drawn(ws, -0.001)));
    assert_eq!(blue(&ws), 0, "the sketch under the box is hidden");
}

/// A compare ghosts what the working files no longer have: a body that
/// is gone shows, translucent, in the removed colour.
#[test]
fn a_compare_ghosts_what_is_gone() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let p = Project::new().with_part().committed();
    p.ok(&["feature", "delete", "p", "boss"]);
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(Duration::from_secs(30), |ws| ws.idle()
        && ws.model.meshes.len() == 1));
    p.ok(&["compare", "HEAD"]);
    assert!(ws.wait_until(Duration::from_secs(30), |ws| {
        ws.idle()
            && ws
                .comparing
                .compare
                .as_ref()
                .is_some_and(|c| c.ghosts.len() == 1)
    }));
    // From the top, over the box and the cylinder that stood on it.
    let (lo, hi) = ([-0.004, -0.004, 0.0], [0.021, 0.011, 0.013]);
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let camera = view::frame(lo, hi, StandardView::Top, view::DEFAULT_PROJECTION);
    let pr = Projector::new(&camera, 1.0, centre, 0.02);
    let mut scene = Scene::new(&device, &adapter);
    scene.sync(&device, &ws.model, centre);
    let size = 160u32;
    let draw = |scene: &mut Scene| {
        let list = DrawList {
            reference: centre,
            matrix: pr.matrix(centre),
            perspective: pr.line_pull(),
            light: scene::light(&camera),
            edges: false,
            faces: &[],
            background: theme::BACKGROUND,
            overlay: &[],
            glass: &[],
        };
        scene.render(&device, &queue, [size, size], &list);
        scene.read_pixels(&device, &queue).unwrap().2
    };
    // The cylinder's axis, where it rose through the box's top.
    let n = pr.ndc([0.0005, 0.0005, 0.013]).unwrap();
    let (x, y) = (
        ((n[0] + 1.0) / 2.0 * f64::from(size)) as u32,
        ((1.0 - n[1]) / 2.0 * f64::from(size)) as u32,
    );
    let at = |px: &[u8]| px[((y * size + x) * 4) as usize..][..3].to_vec();
    let plain = at(&draw(&mut scene));
    scene.sync_ghosts(&device, ws.comparing.compare.as_ref(), &ws.model.shown());
    let ghosted = at(&draw(&mut scene));
    let red = |c: &[u8]| i32::from(c[0]) - i32::from(c[1]);
    // The removed colour through the ghost's translucency: redder by
    // about 29 since 11.E moved the compare colours apart for
    // colour-blind eyes.
    assert!(red(&ghosted) > red(&plain) + 20, "{plain:?} {ghosted:?}");
    // Out of the compare, the ghost goes.
    scene.sync_ghosts(&device, None, &[]);
    assert_eq!(at(&draw(&mut scene)), plain);
}

#[test]
fn an_adapter_that_draws_passes_the_probe() {
    let _one = one_at_a_time();
    // #85: the window passes over adapters whose devices can't draw.
    let Some((adapter, _, _)) = gpu() else {
        return;
    };
    assert!(ryucad_app::ui::platform::draws(&adapter, None));
}

/// A cube of side `s` with its corner at the origin, as a display mesh:
/// six faces of two triangles, each corner with its face's normal.
fn cube(s: f32) -> ryucad::mesh::WireMesh {
    use ryucad::mesh::{WireFace, WireMesh};
    let p = |i: u32| {
        let b = |k: u32| if i >> k & 1 == 1 { s } else { 0.0 };
        [b(0), b(1), b(2)]
    };
    // Each face: its normal and its corners counterclockwise from outside.
    let faces: [([f32; 3], [u32; 4]); 6] = [
        ([-1.0, 0.0, 0.0], [0, 4, 6, 2]),
        ([1.0, 0.0, 0.0], [1, 3, 7, 5]),
        ([0.0, -1.0, 0.0], [0, 1, 5, 4]),
        ([0.0, 1.0, 0.0], [2, 6, 7, 3]),
        ([0.0, 0.0, -1.0], [0, 2, 3, 1]),
        ([0.0, 0.0, 1.0], [4, 5, 7, 6]),
    ];
    let mut m = WireMesh {
        origin: [0.0; 3],
        chord: 0.0,
        angle: 0.0,
        positions: (0..8).map(p).collect(),
        corners: Vec::new(),
        triangles: Vec::new(),
        faces: Vec::new(),
        edges: Vec::new(),
        vertices: Vec::new(),
        faults: Vec::new(),
    };
    for (i, (n, c)) in faces.iter().enumerate() {
        let base = m.corners.len() as u32;
        let t = m.triangles.len() as u32;
        m.corners.extend(c.iter().map(|&k| (k, *n)));
        m.triangles.push([base, base + 1, base + 2]);
        m.triangles.push([base, base + 2, base + 3]);
        m.faces.push(WireFace {
            name: [i as u8; 16],
            corners: (base, base + 4),
            triangles: (t, t + 2),
        });
    }
    m
}

#[test]
fn a_thousand_occurrences_are_one_mesh() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    use ryucad_app::core::model::Model;
    use serde_json::json;
    // A 40 × 25 grid of 1 cm cubes, 2 cm apart.
    let occurrences: Vec<serde_json::Value> = (0..1000)
        .map(|i| {
            let (x, y) = (f64::from(i % 40) * 0.02, f64::from(i / 40) * 0.02);
            json!({"path": format!("c{i}"), "part": "cube",
                   "solids": [{"solid": "s", "hash": "h"}],
                   "pose": {"origin_m": [x, y, 0], "z": [0, 0, 1], "x": [1, 0, 0]}})
        })
        .collect();
    let mut model = Model::default();
    let want = model.apply_part(&json!({"part": "grid", "revision": "r", "kind": "assembly",
        "features": [], "solids": [], "occurrences": occurrences}));
    assert_eq!(want.len(), 1000);
    assert_eq!(model.ask(want).len(), 1, "one body, asked for once");
    let body = ryucad::mesh::WireBody {
        feature: "c0/s".into(),
        hash: "h".into(),
        mesh: Ok(cube(0.01)),
    };
    assert!(model.take_mesh("grid", body));
    assert_eq!(model.drawn().count(), 1000);
    let picker = Picker::new(&model);
    let (lo, hi) = picker.bounds().unwrap();
    assert_eq!(hi.map(|x| (x * 1e6).round() / 1e6), [0.79, 0.49, 0.01]);
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let camera = view::frame(lo, hi, StandardView::Top, view::DEFAULT_PROJECTION);
    let pr = Projector::new(&camera, 1.0, centre, 1.0);
    let mut scene = Scene::new(&device, &adapter);
    scene.sync(&device, &model, centre);
    assert_eq!(
        scene.counts(),
        (1, 1000),
        "one mesh on the GPU, drawn 1000 times"
    );
    let size = 400u32;
    let list = DrawList {
        reference: centre,
        matrix: pr.matrix(centre),
        perspective: pr.line_pull(),
        light: scene::light(&camera),
        edges: true,
        faces: &[],
        background: theme::BACKGROUND,
        overlay: &[],
        glass: &[],
    };
    scene.render(&device, &queue, [size, size], &list);
    let px = scene.read_pixels(&device, &queue).unwrap().2;
    // Seen from above, the cubes cover about a quarter of the grid's box.
    let lit = px
        .chunks(4)
        .filter(|c| !close(&c[..3], srgb(theme::BACKGROUND), 8))
        .count();
    let grid = (size * size) as f64 * (0.49 / 0.79);
    let share = lit as f64 / grid;
    assert!((0.15..0.4).contains(&share), "{share}");
    // Picking finds the cube under a pixel, by its occurrence: the top
    // of the 42nd (second row, second column).
    let n = pr.ndc([0.025, 0.025, 0.01]).unwrap();
    let at = [(n[0] + 1.0) / 2.0, (1.0 - n[1]) / 2.0].map(|x| x * f64::from(size));
    let hit = picker.pick(&pr, [f64::from(size); 2], at).unwrap();
    assert_eq!((hit.part.as_str(), hit.feature.as_str()), ("grid", "c41/s"));
    assert!((hit.point[2] - 0.01).abs() < 1e-9, "{:?}", hit.point);
}

/// A 1 cm cube cut in half from above: the cap where it was cut is
/// hatched, nothing cut away is drawn, an edge on the far face never
/// shows through the cap, and the same frame twice is the same pixels.
#[test]
fn a_section_cuts_and_caps() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    use ryucad::section::Plane;
    use ryucad_app::core::model::Model;
    use serde_json::json;
    let mut model = Model::default();
    let want = model.apply_part(&json!({"part": "one", "revision": "r", "kind": "assembly",
        "features": [], "solids": [], "occurrences": [
            {"path": "c", "part": "cube", "solids": [{"solid": "s", "hash": "h"}],
             "pose": {"origin_m": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}}]}));
    model.ask(want);
    // An edge across the cube's bottom, inside it from above.
    let mut mesh = cube(0.01);
    mesh.edges.push(([9; 16], vec![0, 3]));
    let body = ryucad::mesh::WireBody {
        feature: "c/s".into(),
        hash: "h".into(),
        mesh: Ok(mesh),
    };
    assert!(model.take_mesh("one", body));
    let centre = [0.005; 3];
    let camera = view::frame(
        [0.0; 3],
        [0.01; 3],
        StandardView::Top,
        view::DEFAULT_PROJECTION,
    );
    let pr = Projector::new(&camera, 1.0, centre, 0.01);
    let mut scene = Scene::new(&device, &adapter);
    scene.sync(&device, &model, centre);
    let size = 200u32;
    let mut draw = |planes: &[Plane]| {
        scene.cut(scene::Cut::of(planes, &camera));
        let list = DrawList {
            reference: centre,
            matrix: pr.matrix(centre),
            perspective: pr.line_pull(),
            light: scene::light(&camera),
            edges: true,
            faces: &[],
            background: theme::BACKGROUND,
            overlay: &[],
            glass: &[],
        };
        scene.render(&device, &queue, [size, size], &list);
        scene.read_pixels(&device, &queue).unwrap().2
    };
    let middle = |px: &[u8]| -> Vec<[u8; 3]> {
        (90..110u32)
            .flat_map(|y| (90..110u32).map(move |x| (x, y)))
            .map(|(x, y)| {
                let i = ((y * size + x) * 4) as usize;
                [px[i], px[i + 1], px[i + 2]]
            })
            .collect()
    };
    let whole = draw(&[]);
    let top = middle(&whole);
    assert!(top.iter().all(|p| *p == top[0]), "the top is one colour");
    // Half the cube cut away above z = 5 mm: from above, a cap, hatched.
    let half = Plane::new([0.0, 0.0, 0.005], [0.0, 0.0, 1.0]).unwrap();
    let cut = draw(&[half]);
    let cap = middle(&cut);
    let darker = cap.iter().filter(|p| p[0] < top[0][0] - 10).count();
    assert!((20..=120).contains(&darker), "hatched: {darker} of 400");
    assert!(
        cap.iter().all(|p| *p == top[0] || p[0] < top[0][0]),
        "lit as the plane, or hatched"
    );
    // The diagonal edge on the bottom face doesn't show through it.
    let edge_dark = |px: &[u8]| px.chunks(4).filter(|c| c[0] < 60).count();
    assert_eq!(edge_dark(&cut), edge_dark(&whole), "no edge over the cap");
    // Cut away everything: the background only.
    let gone = draw(&[Plane::new([0.0, 0.0, -1.0], [0.0, 0.0, 1.0]).unwrap()]);
    assert!(
        gone.chunks(4)
            .all(|c| close(&c[..3], srgb(theme::BACKGROUND), 2))
    );
    // The same frame twice, and no planes again as before.
    assert_eq!(draw(&[half]), cut);
    assert_eq!(draw(&[]), whole);
}

/// A sheet (ryucad 18) has no inside: looking down into one cut open, the
/// inside of its bottom shows, lit and tinted towards `SHEET_BACK`, never
/// a hatched cap; paint shows on that back as on a front.
#[test]
fn a_sheet_shows_its_back_tinted_and_is_never_capped() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    use ryucad::section::Plane;
    use ryucad_app::core::model::Model;
    use serde_json::json;
    let model = |kind: &str| {
        let mut model = Model::default();
        let want = model.apply_part(&json!({"part": "one", "revision": "r", "kind": "assembly",
            "features": [], "solids": [], "occurrences": [
                {"path": "c", "part": "cube", "solids": [{"solid": "s", "hash": "h", "kind": kind}],
                 "pose": {"origin_m": [0, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}}]}));
        model.ask(want);
        let body = ryucad::mesh::WireBody {
            feature: "c/s".into(),
            hash: "h".into(),
            mesh: Ok(cube(0.01)),
        };
        assert!(model.take_mesh("one", body));
        model
    };
    let centre = [0.005; 3];
    let camera = view::frame(
        [0.0; 3],
        [0.01; 3],
        StandardView::Top,
        view::DEFAULT_PROJECTION,
    );
    let pr = Projector::new(&camera, 1.0, centre, 0.01);
    let size = 200u32;
    let key = ("one".to_owned(), "c/s".to_owned());
    let paint = linear(theme::CHANGED);
    let draw = |m: &Model, planes: &[Plane], faces: &[scene::PaintedFace]| {
        let mut scene = Scene::new(&device, &adapter);
        scene.sync(&device, m, centre);
        scene.cut(scene::Cut::of(planes, &camera));
        let list = DrawList {
            reference: centre,
            matrix: pr.matrix(centre),
            perspective: pr.line_pull(),
            light: scene::light(&camera),
            edges: false,
            faces,
            background: theme::BACKGROUND,
            overlay: &[],
            glass: &[],
        };
        scene.render(&device, &queue, [size, size], &list);
        let px = scene.read_pixels(&device, &queue).unwrap().2;
        (90..110u32)
            .flat_map(|y| (90..110u32).map(move |x| (x, y)))
            .map(|(x, y)| {
                let i = ((y * size + x) * 4) as usize;
                [px[i], px[i + 1], px[i + 2]]
            })
            .collect::<Vec<_>>()
    };
    let (solid, sheet) = (model("solid"), model("sheet"));
    // Uncut, from above, a sheet's front draws as a solid's.
    let top = draw(&sheet, &[], &[]);
    assert_eq!(top, draw(&solid, &[], &[]));
    // Cut away above z = 5 mm: the solid shows its hatched cap, the sheet
    // the inside of its bottom, one colour, leaning towards SHEET_BACK.
    let half = Plane::new([0.0, 0.0, 0.005], [0.0, 0.0, 1.0]).unwrap();
    let cap = draw(&solid, &[half], &[]);
    assert!(
        cap.iter().any(|p| *p != cap[0]),
        "the solid's cap is hatched"
    );
    let inside = draw(&sheet, &[half], &[]);
    assert!(inside.iter().all(|p| *p == inside[0]), "no hatching");
    let warmth = |p: [u8; 3]| i32::from(p[0]) - i32::from(p[2]);
    assert!(
        warmth(inside[0]) > warmth(top[0]) + 20,
        "{:?} {:?}",
        inside[0],
        top[0]
    );
    // Paint on that back shows as paint on the top from above: both lit
    // by the normal facing the eye.
    let on_top = draw(&sheet, &[], &[(key.clone(), 5, paint)]);
    let on_back = draw(&sheet, &[half], &[(key, 4, paint)]);
    assert_eq!(on_back, on_top);
}

/// A datum plane's square is glass: what is behind it shows through,
/// tinted, and a square behind a face is hidden by it.
#[test]
fn datum_planes_are_translucent_and_hide_behind_faces() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let p = Project::new().with_part();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(Duration::from_secs(30), |ws| ws.idle()
        && ws.model.meshes.len() == 2));
    let picker = Picker::new(&ws.model);
    let (lo, hi) = picker.bounds().unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let camera = view::frame(lo, hi, StandardView::Top, view::DEFAULT_PROJECTION);
    let pr = Projector::new(&camera, 1.0, centre, 0.02);
    let mut scene = Scene::new(&device, &adapter);
    scene.sync(&device, &ws.model, centre);
    let size = 160u32;
    // A square over all the view at height `z`, in the datums' colour.
    let square = |z: f64| -> Vec<ryucad_app::core::datums::GlassCorner> {
        let c = [[-0.1, -0.1], [0.1, -0.1], [0.1, 0.1], [-0.1, 0.1]].map(|[x, y]| [x, y, z]);
        let d = ryucad::render::DATUM;
        let rgba = [d[0], d[1], d[2], ryucad::render::DATUM_ALPHA];
        [0, 1, 2, 0, 2, 3].map(|i| (c[i], rgba)).to_vec()
    };
    let mut draw = |glass: &[ryucad_app::core::datums::GlassCorner]| {
        let list = DrawList {
            reference: centre,
            matrix: pr.matrix(centre),
            perspective: pr.line_pull(),
            light: scene::light(&camera),
            edges: true,
            faces: &[],
            background: theme::BACKGROUND,
            overlay: &[],
            glass,
        };
        scene.render(&device, &queue, [size, size], &list);
        scene.read_pixels(&device, &queue).unwrap().2
    };
    let at = |px: &[u8], x: u32, y: u32| px[((y * size + x) * 4) as usize..][..3].to_vec();
    let plain = draw(&[]);
    // Above everything (the boss's top is at 13 mm): the background and the box both tinted towards
    // the datums' purple, and still themselves underneath.
    let over = draw(&square(0.015));
    for (x, y) in [(0, 0), (size / 2, size / 2)] {
        let (was, now) = (at(&plain, x, y), at(&over, x, y));
        assert_ne!(was, now, "{x},{y}");
        // Purple: green falls further than blue.
        let fall = |k: usize| i32::from(was[k]) - i32::from(now[k]);
        assert!(fall(1) > fall(2), "{x},{y}: {was:?} -> {now:?}");
        assert!(
            was.iter().zip(&now).all(|(a, b)| a.abs_diff(*b) < 60),
            "{was:?} -> {now:?}"
        );
    }
    // Inside the box, under its top: hidden there, seen beside it.
    let under = draw(&square(0.002));
    assert_eq!(
        at(&under, size / 2, size / 2),
        at(&plain, size / 2, size / 2)
    );
    assert_ne!(at(&under, 0, 0), at(&plain, 0, 0));
    // The same frame twice is the same pixels.
    assert_eq!(draw(&square(0.015)), over);
}

/// A viewport whose pixels would pass the adapter's largest texture (a
/// window started at a `ui.scale` other than 1 on a 4K display at 150 %
/// asked for 9746 px against an 8192 limit, #489) is drawn shrunk to fit,
/// its proportions kept, rather than failing the window.
#[test]
fn a_scene_past_the_largest_texture_is_drawn_shrunk_to_fit() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let limit = device.limits().max_texture_dimension_2d;
    let p = Project::new().with_part();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(Duration::from_secs(30), |ws| ws.idle()
        && ws.model.meshes.len() == 2));
    let picker = Picker::new(&ws.model);
    let (lo, hi) = picker.bounds().unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let camera = view::frame(lo, hi, StandardView::Top, view::DEFAULT_PROJECTION);
    let pr = Projector::new(&camera, 1.0, centre, 0.02);
    let mut scene = Scene::new(&device, &adapter);
    scene.sync(&device, &ws.model, centre);
    let list = DrawList {
        reference: centre,
        matrix: pr.matrix(centre),
        perspective: pr.line_pull(),
        light: scene::light(&camera),
        edges: true,
        faces: &[],
        background: theme::BACKGROUND,
        overlay: &[],
        glass: &[],
    };
    // Twice the limit across, a quarter of it down.
    let asked = [limit * 2, limit / 4];
    scene.render(&device, &queue, asked, &list);
    let (w, h, _) = scene.read_pixels(&device, &queue).unwrap();
    assert_eq!(w, limit, "{w}×{h} of {limit}");
    assert_eq!(h, limit / 8, "{w}×{h} of {limit}");
    // Within the limit already: drawn as asked.
    scene.render(&device, &queue, [300, 200], &list);
    let (w, h, _) = scene.read_pixels(&device, &queue).unwrap();
    assert_eq!((w, h), (300, 200));
}

/// A painted edge (the hover, a selection) is drawn in the scene with
/// depth, so it shows only where the edge would: a line inside the box,
/// under its top, is hidden there and seen beside it (#504: the hover was
/// painted over the viewport, across faces in front of it).
#[test]
fn a_painted_edge_hides_behind_faces_in_front_of_it() {
    use ryucad_app::core::pick::Place;
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let p = Project::new().with_part();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(Duration::from_secs(30), |ws| ws.idle()
        && ws.model.meshes.len() == 2));
    let picker = Picker::new(&ws.model);
    let (lo, hi) = picker.bounds().unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let camera = view::frame(lo, hi, StandardView::Top, view::DEFAULT_PROJECTION);
    let pr = Projector::new(&camera, 1.0, centre, 0.02);
    let mut scene = Scene::new(&device, &adapter);
    scene.sync(&device, &ws.model, centre);
    let size = 160u32;
    let hover = ryucad_app::ui::style::HOVER;
    let mut draw = |z: Option<f64>| {
        let line = z.map(|z| Place::Edge(vec![[-0.1, centre[1], z], [0.1, centre[1], z]]));
        let overlay = ryucad_app::core::sketch::painted(
            line.iter().map(|p| (p, hover, 4.0)),
            &pr,
            [f64::from(size); 2],
            1.0,
        );
        let list = DrawList {
            reference: centre,
            matrix: pr.matrix(centre),
            perspective: pr.line_pull(),
            light: scene::light(&camera),
            edges: true,
            faces: &[],
            background: theme::BACKGROUND,
            overlay: &overlay,
            glass: &[],
        };
        scene.render(&device, &queue, [size, size], &list);
        scene.read_pixels(&device, &queue).unwrap().2
    };
    let at = |px: &[u8], x: u32, y: u32| px[((y * size + x) * 4) as usize..][..3].to_vec();
    let plain = draw(None);
    let (mid, side) = ((size / 2, size / 2), (1, size / 2));
    // Above everything: painted the whole way.
    let over = draw(Some(0.015));
    for (x, y) in [mid, side] {
        assert!(close(&at(&over, x, y), srgb(hover), 3), "{x},{y}");
    }
    // Inside the box: hidden under its top, seen beside it.
    let under = draw(Some(0.002));
    assert_eq!(at(&under, mid.0, mid.1), at(&plain, mid.0, mid.1));
    assert!(close(&at(&under, side.0, side.1), srgb(hover), 3));
}

/// A model of `n` occurrences (`c0/s`, `c1/s`, …) of one body, `mesh`, 2 cm
/// apart along x, each drawn as `looks` says by its index (`None`: plain).
fn placed_bodies(
    mesh: ryucad::mesh::WireMesh,
    looks: &[Option<ryucad_app::core::appearance::Look>],
) -> ryucad_app::core::model::Model {
    use ryucad_app::core::model::Model;
    use serde_json::json;
    let occurrences: Vec<serde_json::Value> = (0..looks.len())
        .map(|i| {
            json!({"path": format!("c{i}"), "part": "body",
                   "solids": [{"solid": "s", "hash": "h"}],
                   "pose": {"origin_m": [i as f64 * 0.02, 0, 0], "z": [0, 0, 1], "x": [1, 0, 0]}})
        })
        .collect();
    let mut model = Model::default();
    let want = model.apply_part(&json!({"part": "row", "revision": "r", "kind": "assembly",
        "features": [], "solids": [], "occurrences": occurrences}));
    assert_eq!(want.len(), looks.len());
    let body = ryucad::mesh::WireBody {
        feature: "c0/s".into(),
        hash: "h".into(),
        mesh: Ok(mesh),
    };
    assert!(model.take_mesh("row", body));
    let mut by_key = std::collections::BTreeMap::new();
    for (i, l) in looks.iter().enumerate() {
        if let Some(l) = l {
            by_key.insert(("row".to_owned(), format!("c{i}/s")), Arc::new(l.clone()));
        }
    }
    model.looks = Arc::new(by_key);
    model
}

/// A look of one colour, with the faces named in `glass` half opaque.
fn look(id: u64, rgb: [f32; 3], glass: &[[u8; 16]]) -> ryucad_app::core::appearance::Look {
    use ryucad_app::core::appearance::{Face, Look};
    let base = Face {
        colour: Some(rgb),
        opacity: 1.0,
        file: false,
    };
    let faces = glass
        .iter()
        .map(|n| {
            (
                ryucad::mesh::name_hex(n),
                Face {
                    opacity: 0.5,
                    ..base
                },
            )
        })
        .collect();
    Look { id, base, faces }
}

/// #1694: a coloured body of more triangles than the device's largest
/// buffer holds at 120 bytes each (2.24 million at wgpu's 256 MiB)
/// uploads without a validation error, which crashed the window.
/// The triangles are one triangle repeated, so the mesh itself is small.
#[test]
fn a_coloured_body_past_the_largest_buffer_uploads() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    use ryucad::mesh::{WireFace, WireMesh};
    let limit = device.limits().max_buffer_size;
    let n = u32::try_from(limit / 120 + 1000).unwrap();
    let mesh = WireMesh {
        origin: [0.0; 3],
        chord: 0.0,
        angle: 0.0,
        positions: vec![[0.0, 0.0, 0.0], [0.01, 0.0, 0.0], [0.0, 0.01, 0.0]],
        corners: vec![
            (0, [0.0, 0.0, 1.0]),
            (1, [0.0, 0.0, 1.0]),
            (2, [0.0, 0.0, 1.0]),
        ],
        triangles: vec![[0, 1, 2]; n as usize],
        faces: vec![WireFace {
            name: [1; 16],
            corners: (0, 3),
            triangles: (0, n),
        }],
        edges: Vec::new(),
        vertices: Vec::new(),
        faults: Vec::new(),
    };
    let model = placed_bodies(mesh, &[Some(look(1, [1.0, 0.0, 0.0], &[]))]);
    let mut scene = Scene::new(&device, &adapter);
    let scope = device.push_error_scope(eframe::wgpu::ErrorFilter::Validation);
    scene.sync(&device, &model, [0.0; 3]);
    let error = pollster::block_on(scope.pop());
    assert!(error.is_none(), "{error:?}");
    queue.submit([]);
}

/// The same scene drawn with every buffer cut small (a few triangles
/// each) is the same pixels as drawn whole: plain, coloured and
/// translucent faces, edges and a painted face (#1694).
#[test]
fn bodies_cut_into_small_buffers_draw_as_whole_ones() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let model = placed_bodies(
        cube(0.01),
        &[
            None,
            Some(look(1, [1.0, 0.0, 0.0], &[])),
            Some(look(2, [0.0, 0.0, 1.0], &[[5; 16]])),
        ],
    );
    let picker = Picker::new(&model);
    let (lo, hi) = picker.bounds().unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let camera = view::frame(lo, hi, StandardView::Iso, view::DEFAULT_PROJECTION);
    let pr = Projector::new(&camera, 1.0, centre, 0.02);
    let painted = [(
        ("row".to_owned(), "c1/s".to_owned()),
        2usize,
        linear(theme::NOTE),
    )];
    let size = 200u32;
    let draw = |max: Option<u64>| {
        let mut scene = Scene::new(&device, &adapter);
        if let Some(m) = max {
            scene.set_max_buffer(&device, m);
        }
        scene.sync(&device, &model, centre);
        let list = DrawList {
            reference: centre,
            matrix: pr.matrix(centre),
            perspective: pr.line_pull(),
            light: scene::light(&camera),
            edges: true,
            faces: &painted,
            background: theme::BACKGROUND,
            overlay: &[],
            glass: &[],
        };
        scene.render(&device, &queue, [size, size], &list);
        (
            scene.buffers(),
            scene.read_pixels(&device, &queue).unwrap().2,
        )
    };
    let (whole_buffers, whole) = draw(None);
    // 160 bytes: four vertices, so one triangle (three) a buffer; the
    // plain cube's 24 corners don't fit one, so it is drawn unindexed.
    let (cut_buffers, cut) = draw(Some(160));
    assert!(
        cut_buffers >= whole_buffers + 25,
        "{cut_buffers} buffers cut, {whole_buffers} whole"
    );
    let lit = whole
        .chunks(4)
        .filter(|c| !close(&c[..3], srgb(theme::BACKGROUND), 8))
        .count();
    assert!(lit > 2000, "drew {lit} pixels");
    assert!(whole == cut, "the cut scene's pixels differ");
}

/// Four cubes in a row: plain, coloured, half translucent, and one with
/// every face translucent; `sheet` makes the first a sheet.
fn four_cubes(sheet: bool) -> ryucad_app::core::model::Model {
    let every: Vec<[u8; 16]> = cube(0.01).faces.iter().map(|f| f.name).collect();
    let mut m = placed_bodies(
        cube(0.01),
        &[
            None,
            Some(look(1, [1.0, 0.0, 0.0], &[])),
            Some(look(2, [0.0, 0.0, 1.0], &[[5; 16]])),
            Some(look(3, [0.0, 0.5, 1.0], &every)),
        ],
    );
    if sheet {
        let row = m.parts.get_mut("row").expect("the assembly");
        row.solids[0].sheet = true;
    }
    m
}

fn key(i: usize) -> ryucad_app::core::model::BodyKey {
    ("row".to_owned(), format!("c{i}/s"))
}

/// #2428: a body painted whole is pixel for pixel all its faces painted
/// one by one, whatever its look, alone or with others, cut or not, with
/// edges or without, in one buffer or many.
#[test]
fn a_body_painted_whole_is_its_faces_painted() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let colours = [theme::NOTE, theme::CHANGED, [0.1, 0.7, 0.2], theme::PENDING].map(linear);
    let size = 160u32;
    let mut seen = std::collections::BTreeSet::new();
    for sheet in [false, true] {
        let model = four_cubes(sheet);
        assert_eq!(model.is_sheet(&key(0)), sheet);
        let picker = Picker::new(&model);
        let (lo, hi) = picker.bounds().unwrap();
        let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
        let camera = view::frame(lo, hi, StandardView::Iso, view::DEFAULT_PROJECTION);
        let pr = Projector::new(&camera, 1.0, centre, 0.05);
        let plane = ryucad::section::Plane {
            normal: [0.0, 0.0, 1.0],
            origin_m: centre,
        };
        for max in [None, Some(200)] {
            let mut scene = Scene::new(&device, &adapter);
            if let Some(m) = max {
                scene.set_max_buffer(&device, m);
            }
            scene.sync(&device, &model, centre);
            for (bodies, cut, edges) in [
                (vec![], false, true),
                (vec![0], false, true),
                (vec![1], false, false),
                (vec![2], false, true),
                (vec![3], false, true),
                (vec![0, 1, 2, 3], false, true),
                (vec![0, 1, 2, 3], true, true),
                (vec![0, 1, 2, 3], true, false),
            ] {
                let planes = if cut { vec![plane] } else { Vec::new() };
                scene.cut(scene::Cut::of(&planes, &camera));
                let faces: Vec<scene::PaintedFace> = (bodies.iter())
                    .flat_map(|i| {
                        (0..picker.faces(&key(*i))).map(move |f| (key(*i), f, colours[*i]))
                    })
                    .collect();
                let whole: scene::PaintedBodies =
                    bodies.iter().map(|i| (key(*i), colours[*i])).collect();
                let mut draw = |faces: &[scene::PaintedFace], whole: scene::PaintedBodies| {
                    scene.paint_bodies(&Arc::new(whole));
                    let list = DrawList {
                        reference: centre,
                        matrix: pr.matrix(centre),
                        perspective: pr.line_pull(),
                        light: scene::light(&camera),
                        edges,
                        faces,
                        background: theme::BACKGROUND,
                        overlay: &[],
                        glass: &[],
                    };
                    scene.render(&device, &queue, [size, size], &list);
                    scene.read_pixels(&device, &queue).unwrap().2
                };
                let one_by_one = draw(&faces, Default::default());
                let at_once = draw(&[], whole);
                let differ = (one_by_one.chunks(4).zip(at_once.chunks(4)))
                    .filter(|(a, b)| a != b)
                    .count();
                assert_eq!(
                    differ, 0,
                    "sheet {sheet}, buffers {max:?}, {bodies:?}, cut {cut}, edges {edges}"
                );
                seen.insert(at_once);
            }
        }
    }
    // The cases really look different from one another.
    assert!(seen.len() >= 8, "{}", seen.len());
}

/// A face painted shows over its whole body's paint.
#[test]
fn a_face_paints_over_its_whole_body() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let model = four_cubes(false);
    let picker = Picker::new(&model);
    let (lo, hi) = picker.bounds().unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let camera = view::frame(lo, hi, StandardView::Iso, view::DEFAULT_PROJECTION);
    let pr = Projector::new(&camera, 1.0, centre, 0.05);
    let mut scene = Scene::new(&device, &adapter);
    scene.sync(&device, &model, centre);
    let (red, green) = (linear([0.9, 0.1, 0.1]), linear([0.1, 0.8, 0.1]));
    let mut draw = |faces: &[scene::PaintedFace], whole: scene::PaintedBodies| {
        scene.paint_bodies(&Arc::new(whole));
        let list = DrawList {
            reference: centre,
            matrix: pr.matrix(centre),
            perspective: pr.line_pull(),
            light: scene::light(&camera),
            edges: false,
            faces,
            background: theme::BACKGROUND,
            overlay: &[],
            glass: &[],
        };
        scene.render(&device, &queue, [160, 160], &list);
        scene.read_pixels(&device, &queue).unwrap().2
    };
    let all = |c| -> Vec<scene::PaintedFace> {
        (0..picker.faces(&key(1))).map(|f| (key(1), f, c)).collect()
    };
    let greens = |px: &[u8]| {
        px.chunks(4)
            .filter(|p| p[1] > p[0].saturating_add(40) && p[1] > p[2].saturating_add(40))
            .count()
    };
    // Each face alone over the whole body, as over all its faces.
    let mut shown = 0;
    for f in 0..picker.faces(&key(1)) {
        let mut one_by_one = all(red);
        one_by_one.push((key(1), f, green));
        let want = draw(&one_by_one, Default::default());
        let got = draw(&[(key(1), f, green)], [(key(1), red)].into());
        assert!(want == got, "face {f}");
        shown += usize::from(greens(&got) > 0);
    }
    assert_eq!(shown, 3, "three faces of a cube face the eye");
}

/// Painted bodies are gathered once, and again only when they, or where
/// anything is, change.
#[test]
fn painted_bodies_are_uploaded_once() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let mut model = four_cubes(false);
    let (lo, hi) = Picker::new(&model).bounds().unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let camera = view::frame(lo, hi, StandardView::Iso, view::DEFAULT_PROJECTION);
    let pr = Projector::new(&camera, 1.0, centre, 0.05);
    let mut scene = Scene::new(&device, &adapter);
    let mut frame = |model: &ryucad_app::core::model::Model, whole: &Arc<scene::PaintedBodies>| {
        scene.sync(&device, model, centre);
        scene.paint_bodies(whole);
        let list = DrawList {
            reference: centre,
            matrix: pr.matrix(centre),
            perspective: pr.line_pull(),
            light: scene::light(&camera),
            edges: true,
            faces: &[],
            background: theme::BACKGROUND,
            overlay: &[],
            glass: &[],
        };
        scene.render(&device, &queue, [80, 80], &list);
        (
            scene.paint_uploads(),
            scene.read_pixels(&device, &queue).unwrap().2,
        )
    };
    let none = Arc::default();
    let (n, plain) = frame(&model, &none);
    assert_eq!(n, 0, "nothing painted, nothing uploaded");
    let one = Arc::new([(key(0), linear(theme::NOTE))].into());
    let (_, painted) = frame(&model, &one);
    assert!(painted != plain);
    for _ in 0..10 {
        let (n, px) = frame(&model, &one);
        assert_eq!(n, 1);
        assert!(px == painted, "the same frame");
    }
    // Another set, then the same one with an occurrence moved.
    let two = Arc::new([(key(0), linear(theme::NOTE)), (key(1), linear(theme::NOTE))].into());
    assert_eq!(frame(&model, &two).0, 2);
    let step = ryucad::explode::Step::from_json(&serde_json::json!({
        "occurrences": ["c0"], "translate_m": [0.0, 0.0, 0.005], "centre_m": [0.0, 0.0, 0.0]}))
    .unwrap();
    model.explode(Some(("row".into(), ryucad::explode::offsets(&[step], 1.0))));
    let (n, moved) = frame(&model, &two);
    assert_eq!(n, 3);
    assert_eq!(frame(&model, &two).0, 3);
    // Another look moves a body to another run.
    let mut looks = (*model.looks).clone();
    looks.insert(key(0), Arc::new(look(9, [0.2, 0.2, 0.2], &[])));
    model.looks = Arc::new(looks);
    let (n, looked) = frame(&model, &two);
    assert_eq!(n, 4);
    assert!(looked == moved, "paint hides the look");
    assert!(frame(&model, &none).1 != looked);
}
