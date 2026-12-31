//! The 3D view drawn on whatever GPU the machine has: software adapters
//! (lavapipe, WARP) count. See `common::gpu`.

mod common;

use common::{Project, gpu, ryucad};
use eframe::wgpu;
use ryucad::render::{cut_colour, cut_tint};
use ryucad::view::{self, StandardView};
use ryucad_app::core::nav::Projector;
use ryucad_app::core::pick::{Filter, Picker};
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

/// `c` as light, as [`Boxes::draw`] gives pixels.
fn linear3(c: [f32; 3]) -> [f32; 3] {
    let l = linear(c);
    [l[0], l[1], l[2]]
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
    // A section plane cuts it as it cuts the model.
    let off = ryucad::section::Plane {
        origin_m: [-1.0, 0.0, 0.0],
        normal: [1.0, 0.0, 0.0],
    };
    scene.cut(scene::Cut::of(&[off], &camera));
    let cut = at(&draw(&mut scene));
    assert!(close(&cut, srgb(theme::BACKGROUND), 2), "{cut:?}");
    scene.cut(scene::Cut::default());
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

/// A 1 cm cube cut in half from above: the cap where it was cut is its
/// part's cut colour with a dark line round it, nothing cut away is drawn, an edge on the far face never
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
    // Half the cube cut away above z = 5 mm: from above, a cap.
    let half = Plane::new([0.0, 0.0, 0.005], [0.0, 0.0, 1.0]).unwrap();
    let cut = draw(&[half]);
    let cap = middle(&cut);
    let colour = srgb(cut_colour(None, None, cut_tint("cube")));
    // Nor does the diagonal edge on the bottom face show through it.
    assert!(cap.iter().all(|p| close(p, colour, 1)), "{:?}", cap[0]);
    // From its middle out along a row: the cap, a dark line, what is under.
    let row = |x: u32| &cut[((100 * size + x) * 4) as usize..][..3];
    let end = (100..size).find(|x| !close(row(*x), colour, 1)).unwrap();
    assert!(
        (end..end + 3).any(|x| row(x).iter().all(|c| *c < 110)),
        "a dark line round it: {:?}",
        (end..end + 3).map(row).collect::<Vec<_>>()
    );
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
/// a cap; paint shows on that back as on a front.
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
    // Cut away above z = 5 mm: the solid shows its cap, the sheet
    // the inside of its bottom, one colour, leaning towards SHEET_BACK.
    let half = Plane::new([0.0, 0.0, 0.005], [0.0, 0.0, 1.0]).unwrap();
    let cap = draw(&solid, &[half], &[]);
    assert!(
        cap.iter()
            .all(|p| close(p, srgb(cut_colour(None, None, cut_tint("cube"))), 1)),
        "the solid's cap"
    );
    let inside = draw(&sheet, &[half], &[]);
    assert!(inside.iter().all(|p| *p == inside[0]));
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

/// Cubes seen from straight above in an orthographic view, 40 mm across:
/// what design 1838's glass is tried on.
struct Boxes {
    model: ryucad_app::core::model::Model,
    scene: Scene,
    size: u32,
    background: [f32; 3],
    edges: bool,
    glass: ryucad_app::core::glass::Glass,
    whole: scene::PaintedBodies,
    faces: Vec<scene::PaintedFace>,
    overlay: Vec<ryucad_app::core::sketch::Corner>,
    squares: Vec<ryucad_app::core::datums::GlassCorner>,
    planes: Vec<ryucad::section::Plane>,
}

impl Boxes {
    /// A cube (`c0/s`, `c1/s`…) for each middle and side in millimetres,
    /// with its twelve edges, drawn with `scene`.
    fn new(scene: Scene, cubes: &[([f64; 3], f64)]) -> Boxes {
        use serde_json::json;
        let occurrences: Vec<serde_json::Value> = (cubes.iter().enumerate())
            .map(|(i, (mid, side))| {
                let low = mid.map(|x| (x - side / 2.0) * 1e-3);
                json!({"path": format!("c{i}"), "part": format!("p{i}"),
                       "solids": [{"solid": "s", "hash": format!("h{i}")}],
                       "pose": {"origin_m": low, "z": [0, 0, 1], "x": [1, 0, 0]}})
            })
            .collect();
        let mut model = ryucad_app::core::model::Model::default();
        let want = model.apply_part(&json!({"part": "row", "revision": "r", "kind": "assembly",
            "features": [], "solids": [], "occurrences": occurrences}));
        model.ask(want);
        for (i, (_, side)) in cubes.iter().enumerate() {
            let mut mesh = cube((side * 1e-3) as f32);
            for a in 0..8usize {
                for b in (0..3).map(|k| a | 1 << k).filter(|b| *b != a) {
                    let ends = vec![a as u32, b as u32];
                    let name = [16 + mesh.edges.len() as u8; 16];
                    mesh.edges.push((name, ends));
                }
            }
            assert_eq!(mesh.edges.len(), 12);
            let body = ryucad::mesh::WireBody {
                feature: format!("c{i}/s"),
                hash: format!("h{i}"),
                mesh: Ok(mesh),
            };
            assert!(model.take_mesh("row", body));
        }
        Boxes {
            model,
            scene,
            size: 200,
            background: theme::BACKGROUND,
            edges: true,
            glass: Default::default(),
            whole: Default::default(),
            faces: Vec::new(),
            overlay: Vec::new(),
            squares: Vec::new(),
            planes: Vec::new(),
        }
    }

    /// Turns X-ray on with cubes `solid` solid.
    fn xray(&mut self, solid: &[usize]) {
        self.glass.all = true;
        self.glass.solid = solid.iter().map(|i| key(*i)).collect();
    }

    /// The frame, as linear colours.
    fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Vec<[f32; 3]> {
        let camera = view::Camera {
            eye: [0.0, 0.0, 0.1],
            target: [0.0; 3],
            up: [0.0, 1.0, 0.0],
            projection: view::Projection::Orthographic { height: 0.04 },
        };
        let pr = Projector::new(&camera, 1.0, [0.0; 3], 0.05);
        self.scene.set_glass(&Arc::new(self.glass.clone()));
        self.scene.paint_bodies(&Arc::new(self.whole.clone()));
        self.scene.sync(device, &self.model, [0.0; 3]);
        self.scene.cut(scene::Cut::of(&self.planes, &camera));
        let list = DrawList {
            reference: [0.0; 3],
            matrix: pr.matrix([0.0; 3]),
            perspective: pr.line_pull(),
            light: scene::light(&camera),
            edges: self.edges,
            faces: &self.faces,
            background: self.background,
            overlay: &self.overlay,
            glass: &self.squares,
        };
        (self.scene).render(device, queue, [self.size; 2], &list);
        let px = self.scene.read_pixels(device, queue).unwrap().2;
        px.chunks(4)
            .map(|c| {
                let l = linear([c[0], c[1], c[2]].map(|x| f32::from(x) / 255.0));
                [l[0], l[1], l[2]]
            })
            .collect()
    }

    /// The colour in `px` over `x`, `y` millimetres from the middle.
    fn at(&self, px: &[[f32; 3]], x: f64, y: f64) -> [f32; 3] {
        let n = f64::from(self.size);
        let (i, j) = ((x / 40.0 + 0.5) * n, (0.5 - y / 40.0) * n);
        px[(j as u32 * self.size + i as u32) as usize]
    }

    /// How strong the line through `x`, `y` is: the most that drawing the
    /// edges changes green within a pixel or two along x.
    fn line(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, x: f64, y: f64) -> f32 {
        self.edges = false;
        let without = self.draw(device, queue);
        self.edges = true;
        let with = self.draw(device, queue);
        (-2..=2)
            .map(|k| x + f64::from(k) * 0.2)
            .map(|x| (self.at(&with, x, y)[1] - self.at(&without, x, y)[1]).abs())
            .fold(0.0, f32::max)
    }
}

/// The dark theme's background.
fn night() -> [f32; 3] {
    ryucad_app::ui::style::Look::default()
        .viewport_background(true, ryucad_app::ui::style::Contrast::Normal)
}

/// Design 1838: with nothing see-through, every pixel is as ever, before
/// X-ray and after it, whatever the bodies' looks.
#[test]
fn nothing_see_through_draws_as_before() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let model = four_cubes(false);
    let (lo, hi) = Picker::new(&model).bounds().unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let camera = view::frame(lo, hi, StandardView::Iso, view::DEFAULT_PROJECTION);
    let pr = Projector::new(&camera, 1.0, centre, 0.05);
    let mut scene = Scene::new(&device, &adapter);
    scene.cut(scene::Cut::of(&[], &camera));
    let size = 160u32;
    let mut draw = |glass: Option<ryucad_app::core::glass::Glass>| {
        if let Some(g) = glass {
            scene.set_glass(&Arc::new(g));
        }
        scene.sync(&device, &model, centre);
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
    use ryucad_app::core::glass::Glass;
    let xray = |solid: &[usize]| Glass {
        all: true,
        solid: solid.iter().map(|i| key(*i)).collect(),
        ..Default::default()
    };
    let before = draw(None);
    assert!(draw(Some(Glass::default())) == before);
    assert!(draw(Some(xray(&[]))) != before);
    assert!(draw(Some(xray(&[0, 1, 2, 3]))) == before, "all solid");
    assert!(draw(Some(Glass::default())) == before, "X-ray off again");
    // One see-through: the pixels away from it are as before, those of the
    // bodies Appearance makes translucent too.
    let one = draw(Some(Glass {
        through: [key(0)].into(),
        ..Default::default()
    }));
    let changed: Vec<u32> = (0..size * size)
        .filter(|i| one[(i * 4) as usize..][..4] != before[(i * 4) as usize..][..4])
        .map(|i| i % size)
        .collect();
    let edge = {
        let end = pr.ndc([0.0105, 0.0, 0.0]).unwrap()[0];
        let other = pr.ndc([0.0105, 0.01, 0.0]).unwrap()[0];
        ((end.max(other) + 1.0) / 2.0 * f64::from(size)) as u32 + 2
    };
    assert!(changed.len() > 100, "{} pixels changed", changed.len());
    assert!(
        changed.iter().all(|x| *x <= edge),
        "past {edge}: {changed:?}"
    );
}

/// A line behind glass is about a quarter as strong as one in front of
/// it: dark on a light background, light on a dark one.
#[test]
fn inside_lines_are_fainter_than_front_ones() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    for background in [theme::BACKGROUND, night()] {
        // A 30 mm box round one of 10 mm.
        let boxes = [([0.0; 3], 30.0), ([0.0; 3], 10.0)];
        let mut b = Boxes::new(Scene::new(&device, &adapter), &boxes);
        b.background = background;
        b.xray(&[]);
        let front = b.line(&device, &queue, 15.0, 1.0);
        let inside = b.line(&device, &queue, 5.0, 1.0);
        assert!(front > 0.2, "front {front} on {background:?}");
        assert!(
            inside > 0.1 * front && inside < 0.5 * front,
            "{inside} inside, {front} in front, on {background:?}"
        );
        // Which way: a dark line darkens, a light one lightens.
        b.edges = false;
        let without = b.draw(&device, &queue);
        b.edges = true;
        let with = b.draw(&device, &queue);
        let lighter = |x: f64| {
            let row = (-2..=2).map(|k| x + f64::from(k) * 0.2);
            row.map(|x| b.at(&with, x, 1.0)[1] - b.at(&without, x, 1.0)[1])
                .sum::<f32>()
                > 0.0
        };
        let dark = background == night();
        assert_eq!([lighter(15.0), lighter(5.0)], [dark; 2]);
    }
}

/// A small see-through body's lines are fainter than a large one's, and
/// lines that crowd together fade; the others are as strong as ever, and
/// never does one go out of sight (#2528).
#[test]
fn small_and_crowded_glass_lines_are_fainter() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    for background in [theme::BACKGROUND, night()] {
        for samples in [4, 1] {
            let scene = || match samples {
                1 => Scene::with_samples(&device, 1),
                _ => Scene::new(&device, &adapter),
            };
            // The line down the left side of the first box at x.
            let line = |boxes: &[([f64; 3], f64)], x: f64| {
                let mut b = Boxes::new(scene(), boxes);
                b.background = background;
                b.xray(&[]);
                b.line(&device, &queue, x, 0.3)
            };
            let large = line(&[([0.0; 3], 10.0)], -5.0);
            // 2 mm across of 40, and beside a large one.
            let small = line(&[([0.0; 3], 2.0)], -1.0);
            let beside = [([-9.0, 0.0, 0.0], 10.0), ([5.0, 0.0, 0.0], 2.0)];
            assert_eq!(line(&beside, -14.0), large, "the large one as alone");
            let ratio = [small, line(&beside, 4.0)].map(|s| s / large);
            // Linear light: half of a dark line darkens less than half.
            assert!(ratio.iter().all(|r| *r > 0.3 && *r < 0.8), "{ratio:?}");
            // Boxes one in the other, each a little nearer than the one
            // round it, so all their lines are in front: two pixels apart.
            let crowd: Vec<_> = (0..12)
                .map(|k| {
                    let side = 10.0 + 0.8 * f64::from(k);
                    ([0.0, 0.0, -side / 2.0 - 0.1 * f64::from(k)], side)
                })
                .collect();
            let crowded = line(&crowd, -7.0) / large;
            assert!(crowded > 0.15 && crowded < 0.75, "{crowded}");
        }
    }
}

/// However many lines cross behind glass, they are as strong as one: what
/// keeps a dense assembly readable.
#[test]
fn crossing_inside_lines_are_no_darker_than_one() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    // Inside a 38 mm box, one or ten flat rows of the same edges behind
    // one another.
    let inside = |n: usize| {
        let mut boxes = vec![([0.0; 3], 38.0)];
        boxes.extend((0..n).map(|i| ([0.0, 0.0, i as f64 - 5.0], 10.0)));
        let mut b = Boxes::new(Scene::new(&device, &adapter), &boxes);
        b.xray(&[]);
        b.line(&device, &queue, 5.0, 1.0)
    };
    let (one, ten) = (inside(1), inside(10));
    assert!(one > 0.03, "{one}");
    assert!(ten <= one * 1.1, "ten lines {ten}, one {one}");
}

/// Glass together covers at most `XRAY_COVER`: a solid part keeps its
/// colour through ten walls of it, and so does the background.
#[test]
fn glass_never_covers_more_than_its_limit() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    // A 6 mm box, red, in ten larger ones.
    let mut boxes = vec![([0.0; 3], 6.0)];
    boxes.extend((0..10).map(|i| ([0.0; 3], 12.0 + 2.0 * f64::from(i))));
    let mut b = Boxes::new(Scene::new(&device, &adapter), &boxes);
    b.edges = false;
    b.background = [1.0; 3];
    b.model.looks = Arc::new([(key(0), Arc::new(look(1, [1.0, 0.0, 0.0], &[])))].into());
    let hidden = |m: &mut ryucad_app::core::model::Model, on: bool| {
        m.hidden = match on {
            true => (1..=10).map(|i| format!("row/c{i}")).collect(),
            false => Default::default(),
        };
    };
    b.xray(&[0]);
    hidden(&mut b.model, true);
    let px = b.draw(&device, &queue);
    let (alone, paper) = (b.at(&px, 0.0, 0.0), b.at(&px, 10.0, 0.0));
    assert!(alone[0] > 5.0 * alone[1], "red: {alone:?}");
    hidden(&mut b.model, false);
    let px = b.draw(&device, &queue);
    let (through, over) = (b.at(&px, 0.0, 0.0), b.at(&px, 4.5, 0.0));
    let left = 1.0 - ryucad::render::XRAY_COVER;
    assert!(
        through[0] >= left * alone[0] - 0.02,
        "{through:?} of {alone:?}"
    );
    assert!(through[0] > 1.4 * through[1], "still red: {through:?}");
    assert!(over[1] >= left * paper[1] - 0.02, "{over:?} of {paper:?}");
    assert!(over[1] < 0.95 * paper[1], "there is glass: {over:?}");
    // One wall alone covers less than ten.
    b.model.hidden = (2..=10).map(|i| format!("row/c{i}")).collect();
    let px = b.draw(&device, &queue);
    assert!(b.at(&px, 4.5, 0.0)[1] > over[1] + 0.05);
}

/// A solid hides what is behind it as ever: no line of a see-through part
/// shows through it.
#[test]
fn a_solid_hides_the_glass_behind_it() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    // A solid 20 mm box over a see-through one of 8 mm.
    let boxes = [([0.0; 3], 20.0), ([0.0, 0.0, -20.0], 8.0)];
    let mut b = Boxes::new(Scene::new(&device, &adapter), &boxes);
    b.xray(&[0]);
    let with = b.draw(&device, &queue);
    b.model.hidden = ["row/c1".to_owned()].into();
    let without = b.draw(&device, &queue);
    assert!(with == without, "glass shows through a solid");
    b.model.hidden.clear();
    b.xray(&[]);
    assert!(b.draw(&device, &queue) != with);
}

/// Turning X-ray on and off, and choosing another part to stay solid,
/// draws from the buffers that are there.
#[test]
fn turning_xray_on_uploads_nothing() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let boxes = [([0.0; 3], 30.0), ([0.0; 3], 10.0)];
    let mut b = Boxes::new(Scene::new(&device, &adapter), &boxes);
    let plain = b.draw(&device, &queue);
    let was = b.scene.uploads();
    assert_eq!(was, 2);
    let mut seen = vec![plain];
    for solid in [&[][..], &[1]] {
        b.xray(solid);
        let px = b.draw(&device, &queue);
        assert!(!seen.contains(&px), "{solid:?} draws nothing new");
        seen.push(px);
    }
    // The box round the other solid hides it, as with X-ray off.
    b.xray(&[0]);
    assert!(b.draw(&device, &queue) == seen[0]);
    b.glass = Default::default();
    assert!(b.draw(&device, &queue) == seen[0]);
    assert_eq!(b.scene.uploads(), was);
}

/// A see-through body painted whole is glass in the paint's colour.
#[test]
fn a_painted_see_through_body_is_tinted_glass() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let boxes = [([0.0; 3], 30.0), ([0.0; 3], 10.0)];
    let mut b = Boxes::new(Scene::new(&device, &adapter), &boxes);
    b.glass.through = [key(0)].into();
    let clear = b.draw(&device, &queue);
    b.whole = [(key(0), linear([0.0, 0.0, 1.0]))].into();
    let tinted = b.draw(&device, &queue);
    let blue = |c: [f32; 3]| c[2] - c[0];
    let (was, now) = (b.at(&clear, 10.0, 1.0), b.at(&tinted, 10.0, 1.0));
    assert!(blue(now) > blue(was) + 0.01, "{was:?} then {now:?}");
    // The solid box inside still shows: it differs from beside it.
    let inner = b.at(&tinted, 0.0, 1.0);
    assert!((inner[1] - now[1]).abs() > 0.05, "{inner:?} beside {now:?}");
    // Solid again, it is painted opaque.
    b.glass = Default::default();
    let px = b.draw(&device, &queue);
    let opaque = b.at(&px, 0.0, 1.0);
    assert!(opaque[2] > 5.0 * opaque[0], "{opaque:?}");
}

/// The top face of cube `i`, painted `colour`: opaque, or that dense.
fn top(i: usize, colour: [f32; 3], alpha: f32) -> scene::PaintedFace {
    let [r, g, b] = colour;
    (key(i), 5, [r, g, b, alpha])
}

/// The most two frames differ over `x`, `y`, in any channel.
fn apart(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|k| (a[k] - b[k]).abs()).fold(0.0, f32::max)
}

/// Design 1838: a section caps the solid part, and cuts the see-through one
/// round it with no cap. Each part's cap is its part's own colour (#2529).
#[test]
fn a_section_caps_solids_and_not_glass() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let boxes = [([0.0; 3], 30.0), ([0.0; 3], 10.0)];
    let mut b = Boxes::new(Scene::new(&device, &adapter), &boxes);
    b.edges = false;
    // Cut away above the middle: from above, two caps when both are solid.
    b.planes = vec![ryucad::section::Plane::new([0.0; 3], [0.0, 0.0, 1.0]).unwrap()];
    // How many of a square's 400 pixels are cube `i`'s cut colour.
    let cap = |b: &Boxes, px: &[[f32; 3]], x: f64, i: usize| {
        let c = cut_colour(None, None, cut_tint(&format!("p{i}")));
        (0..20)
            .flat_map(|i| (0..20).map(move |j| (i, j)))
            .map(|(i, j)| b.at(px, x + f64::from(i) * 0.2, f64::from(j) * 0.2))
            .filter(|p| apart(*p, linear3(c)) < 0.02)
            .count()
    };
    let solid = b.draw(&device, &queue);
    assert_eq!([cap(&b, &solid, 8.0, 0), cap(&b, &solid, 0.0, 1)], [400; 2]);
    b.glass.through = [key(0)].into();
    let cut = b.draw(&device, &queue);
    assert_eq!(cap(&b, &cut, 8.0, 0), 0, "glass has no cap");
    assert_eq!(cap(&b, &cut, 0.0, 1), 400, "the solid's");
    // Selected, its cut face is the selection's, whatever one of its faces
    // is painted over that.
    let blue = linear(ryucad_app::ui::style::SELECTED);
    b.whole = [(key(1), blue)].into();
    b.faces = vec![(key(1), 0, linear(theme::NOTE))];
    let selected = b.draw(&device, &queue);
    assert!(apart(b.at(&selected, 0.0, 0.0), [blue[0], blue[1], blue[2]]) < 0.02);
    b.whole = Default::default();
    b.faces.clear();
    // In X-ray neither has one, and the background shows where both were.
    b.xray(&[]);
    let all = b.draw(&device, &queue);
    assert_eq!([cap(&b, &all, 8.0, 0), cap(&b, &all, 0.0, 1)], [0; 2]);
}

/// A face a compare or an interference paints is opaque on a see-through
/// body too, and shows through the glass in front of it.
#[test]
fn a_painted_face_is_opaque_on_glass() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let red = linear([1.0, 0.0, 0.0]);
    let red = [red[0], red[1], red[2]];
    // The inner box's top, seen past the outer's.
    let boxes = [([0.0; 3], 30.0), ([0.0; 3], 10.0)];
    let mut b = Boxes::new(Scene::new(&device, &adapter), &boxes);
    b.edges = false;
    b.xray(&[]);
    let clear = b.draw(&device, &queue);
    b.faces = vec![top(1, red, 1.0)];
    let px = b.draw(&device, &queue);
    let (inside, beside) = (b.at(&px, 0.0, 0.0), b.at(&px, 10.0, 0.0));
    assert!(inside[0] > 1.4 * inside[1], "red through glass: {inside:?}");
    assert!(apart(beside, b.at(&clear, 10.0, 0.0)) < 0.01, "{beside:?}");
    // The outer's own top: nothing behind it shows.
    b.faces = vec![top(0, red, 1.0)];
    let px = b.draw(&device, &queue);
    let (over, beside) = (b.at(&px, 0.0, 0.0), b.at(&px, 10.0, 0.0));
    assert!(over[0] > 5.0 * over[1], "opaque: {over:?}");
    assert!(apart(over, beside) < 0.01, "{over:?} beside {beside:?}");
}

/// The face under the pointer on a see-through body is denser glass in
/// the hover's colour: what is behind it still shows. A solid's is opaque.
#[test]
fn a_hovered_glass_face_stays_glass() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let boxes = [([0.0; 3], 30.0), ([0.0; 3], 10.0)];
    let mut b = Boxes::new(Scene::new(&device, &adapter), &boxes);
    b.edges = false;
    b.glass.through = [key(0)].into();
    b.model.looks = Arc::new([(key(1), Arc::new(look(1, [0.9, 0.1, 0.1], &[])))].into());
    let clear = b.draw(&device, &queue);
    let blue = [0.0, 0.1, 0.9];
    b.faces = vec![top(0, blue, ryucad::render::XRAY_HOVER)];
    let hovered = b.draw(&device, &queue);
    let (inside, beside) = (b.at(&hovered, 0.0, 0.0), b.at(&hovered, 10.0, 0.0));
    let lean = |c: [f32; 3]| c[2] - c[0];
    let was = b.at(&clear, 10.0, 0.0);
    assert!(lean(beside) > lean(was) + 0.1, "{was:?} then {beside:?}");
    assert!(apart(inside, beside) > 0.1, "{inside:?} beside {beside:?}");
    // Painted opaque as well, the hover still shows on it.
    b.faces = vec![top(0, [0.8, 0.0, 0.0], 1.0)];
    let red = b.draw(&device, &queue);
    b.faces.push(top(0, blue, ryucad::render::XRAY_HOVER));
    let both = b.draw(&device, &queue);
    assert!(apart(b.at(&red, 0.0, 0.0), b.at(&both, 0.0, 0.0)) > 0.1);
    // On a solid, the same face hides what is behind it.
    b.glass = Default::default();
    b.faces = vec![top(0, blue, 1.0)];
    let px = b.draw(&device, &queue);
    assert!(apart(b.at(&px, 0.0, 0.0), b.at(&px, 10.0, 0.0)) < 0.01);
}

/// With edges off, glass has no lines of its own.
#[test]
fn glass_has_no_lines_with_edges_off() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let boxes = [([0.0; 3], 30.0), ([0.0; 3], 10.0)];
    let mut b = Boxes::new(Scene::new(&device, &adapter), &boxes);
    b.xray(&[]);
    b.edges = false;
    let without = b.draw(&device, &queue);
    b.edges = true;
    assert!(b.draw(&device, &queue) != without);
    b.edges = false;
    assert!(b.draw(&device, &queue) == without);
    // Across the inner box's side only the glass changes, a step up.
    let row: Vec<f32> = (0..20)
        .map(|k| b.at(&without, 3.0 + f64::from(k) * 0.2, 1.0)[1])
        .collect();
    let (lo, hi) = (row[0].min(row[19]), row[0].max(row[19]));
    assert!(
        row.iter().all(|g| (lo - 0.01..=hi + 0.01).contains(g)),
        "a line in {row:?}"
    );
}

/// A sketch's line and a datum plane inside a see-through box show through
/// its wall, covered by no more than glass may; a solid box hides them.
#[test]
fn glass_hides_no_sketch_or_plane() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    // A 30 mm box round them, and beside it nothing.
    let mut b = Boxes::new(Scene::new(&device, &adapter), &[([0.0; 3], 30.0)]);
    b.edges = false;
    b.background = [1.0; 3];
    let quad = |x: [f64; 2], y: [f64; 2]| {
        [(0, 0), (1, 0), (1, 1), (0, 0), (1, 1), (0, 1)]
            .map(|(i, j)| [x[i] * 1e-3, y[j] * 1e-3, 0.0])
    };
    // A sketch's line at x = 0, drawn as a strip 1 mm wide, and a plane's
    // square right of it.
    let line = quad([-0.5, 0.5], [-10.0, 10.0]).map(|p| (p, [0.0, 0.0, 0.0]));
    let plane = quad([4.0, 12.0], [-10.0, 10.0]).map(|p| (p, [0.0, 0.0, 1.0, 0.5]));
    let shown = |b: &mut Boxes| {
        (b.overlay, b.squares) = (Vec::new(), Vec::new());
        let without = b.draw(&device, &queue);
        (b.overlay, b.squares) = (line.to_vec(), plane.to_vec());
        let with = b.draw(&device, &queue);
        [0.0, 8.0].map(|x| apart(b.at(&with, x, 0.0), b.at(&without, x, 0.0)))
    };
    assert_eq!(shown(&mut b), [0.0; 2], "a solid box hides both");
    b.model.hidden = ["row/c0".to_owned()].into();
    let alone = shown(&mut b);
    assert!(alone.iter().all(|d| *d > 0.3), "{alone:?}");
    b.model.hidden.clear();
    b.xray(&[]);
    let through = shown(&mut b);
    let left = 1.0 - ryucad::render::XRAY_COVER;
    for k in 0..2 {
        assert!(
            through[k] >= left * alone[k] - 0.02,
            "{through:?} of {alone:?}"
        );
    }
    // A solid part over them hides them in X-ray as ever.
    let boxes = [([0.0; 3], 30.0), ([0.0, 0.0, 20.0], 28.0)];
    let mut b = Boxes::new(Scene::new(&device, &adapter), &boxes);
    b.edges = false;
    b.xray(&[1]);
    assert_eq!(shown(&mut b), [0.0; 2]);
}

/// Where the card can't smooth, glass is drawn all the same: the same
/// colours away from edges, inside lines fainter than front ones.
#[test]
fn glass_draws_without_smoothing() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let boxes = [([0.0; 3], 30.0), ([0.0; 3], 10.0), ([10.0, 0.0, 0.0], 4.0)];
    let mut b = Boxes::new(Scene::with_samples(&device, 1), &boxes);
    b.xray(&[2]);
    let front = b.line(&device, &queue, -15.0, 1.0);
    let inside = b.line(&device, &queue, -5.0, 1.0);
    assert!(front > 0.2, "{front}");
    assert!(
        inside > 0.1 * front && inside < 0.5 * front,
        "{inside}, {front}"
    );
    let rough = b.draw(&device, &queue);
    b.scene = Scene::new(&device, &adapter);
    let smooth = b.draw(&device, &queue);
    // Outside, glass, two boxes deep, and the solid one through it.
    let mut seen = Vec::new();
    for x in [-18.0, -10.0, 2.0, 10.0] {
        let (r, s) = (b.at(&rough, x, 1.0), b.at(&smooth, x, 1.0));
        assert!((r[1] - s[1]).abs() < 0.01, "at {x}: {r:?}, smoothed {s:?}");
        seen.push(r[1]);
    }
    assert!(
        seen.windows(2).all(|w| (w[0] - w[1]).abs() > 0.01),
        "{seen:?}"
    );
}

/// Issue #2538: a shaft in a bore of its own size and a lid on the
/// housing, cut along the shaft and at the lid's seat. The parts' faces
/// lie on each other there, so neither is nearer: every pixel of a part's
/// cut shows that part, whichever is drawn first; and a click there takes
/// nothing, but the housing's own face where the lid was (#2551).
#[test]
fn parts_that_touch_are_cut_clean() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    // The last too big for its bore: where they overlap, the shaft shows,
    // being the smaller.
    for (first, shaft) in [("housing", 6), ("shaft", 6), ("housing", 7), ("shaft", 7)] {
        let p = Project::new();
        for (part, r, h, z, color) in [
            ("housing", 16, 40, -20, "#3050d0"),
            ("shaft", shaft, 60, -30, "#d03030"),
            ("lid", 16, 4, 20, "#30b030"),
        ] {
            p.ok(&["part", "create", part]);
            let round = |id: &str, r: i32, more: &[&str]| {
                let (r, h, at) = (
                    format!("radius={r}"),
                    format!("height={h}"),
                    format!("0,0,{z}"),
                );
                let mut args = vec!["feature", "add", part, "cylinder", "--id", id];
                args.extend(["--param", &r, "--param", &h, "--origin", &at]);
                args.extend(more);
                p.ok(&args);
            };
            round("body", r, &[]);
            if part != "shaft" {
                // The lid's is wider: it meets the housing alone.
                let bore = if part == "lid" { 8 } else { 6 };
                round("bore", bore, &["--operation", "cut", "--target", "body"]);
            }
            p.ok(&["colour", part, "--colour", color]);
        }
        p.ok(&["part", "create", "unit", "--assembly"]);
        let second = if first == "shaft" { "housing" } else { "shaft" };
        for of in [first, second, "lid"] {
            p.ok(&["feature", "add", "unit", "instance", "--id", of, "--of", of]);
        }
        let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
        assert!(ws.wait_until(Duration::from_secs(30), |ws| ws.idle()
            && ws.model.drawn().count() == 3
            && ws.model.looks.len() == 3));
        let picker = Picker::new(&ws.model);
        let (lo, hi) = picker.bounds().unwrap();
        let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
        let mut scene = Scene::new(&device, &adapter);
        scene.sync(&device, &ws.model, centre);
        let size = 400u32;
        // Regions of the cut (x, y, z, in millimetres), and what is there:
        // clear of the dark line round each part's.
        type Region = ([f64; 3], [f64; 3], usize);
        let (inside, outside) = (f64::from(shaft) - 1.0, f64::from(shaft) + 1.0);
        let along: &[Region] = &[
            ([-inside, 0.0, -29.0], [inside, 0.0, 29.0], 0),
            ([outside, 0.0, -19.0], [15.0, 0.0, 19.0], 2),
            ([-15.0, 0.0, -19.0], [-outside, 0.0, 19.0], 2),
        ];
        let seat: &[Region] = &[
            ([-3.5, -3.5, 20.0], [3.5, 3.5, 20.0], 0),
            ([outside + 0.5, -7.0, 20.0], [13.0, 7.0, 20.0], 2),
        ];
        for (origin_m, normal, regions) in [
            ([0.0; 3], [0.0, -1.0, 0.0], along),
            ([0.0, 0.0, 0.02], [0.0, 0.0, 1.0], seat),
        ] {
            let plane = ryucad::section::Plane { origin_m, normal };
            for (view, projection) in [
                (StandardView::Front, view::DEFAULT_PROJECTION),
                (StandardView::Top, view::DEFAULT_PROJECTION),
                (StandardView::Iso, view::DEFAULT_PROJECTION),
                (
                    StandardView::Iso,
                    view::Projection::Orthographic { height: 0.09 },
                ),
            ] {
                let camera = view::frame(lo, hi, view, projection);
                // Only where the cut is seen from the side cut away.
                let (_, _, forward) = camera.basis();
                if (0..3).map(|k| forward[k] * normal[k]).sum::<f64>() > -0.1 {
                    continue;
                }
                let pr = Projector::new(&camera, 1.0, centre, 0.04);
                scene.cut(scene::Cut::of(std::slice::from_ref(&plane), &camera));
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
                let px = scene.read_pixels(&device, &queue).unwrap().2;
                let mut wrong = 0;
                let cut = Picker::new(&ws.model).with_sections(std::slice::from_ref(&plane));
                let mut taken = std::collections::BTreeMap::new();
                for (a, b, main) in regions {
                    for (i, j) in (0..=150).flat_map(|i| (0..=150).map(move |j| (i, j))) {
                        // The second runs along the region's last side.
                        let t = [f64::from(i) / 150.0, f64::from(j) / 150.0];
                        let t = [t[0], t[1], if a[2] == b[2] { 0.0 } else { t[1] }];
                        let m = [0, 1, 2].map(|k| (a[k] + (b[k] - a[k]) * t[k]) / 1000.0);
                        let n = pr.ndc(m).unwrap();
                        let s = f64::from(size);
                        let x = ((n[0] + 1.0) / 2.0 * s) as usize;
                        let y = ((1.0 - n[1]) / 2.0 * s) as usize;
                        let c = &px[(y * size as usize + x) * 4..][..3];
                        // A light shade of the part's own colour; the
                        // housing's seat is its own face, blue and lit.
                        let own = [[0xd0, 0x30, 0x30], [0x30, 0xb0, 0x30], [0x30, 0x50, 0xd0]];
                        let own = own[*main].map(|x: u8| f32::from(x) / 255.0);
                        let blue = u32::from(c[2]) >= 2 * u32::from(c[0].max(c[1]));
                        wrong += usize::from(match *main == 2 && normal[2] == 1.0 {
                            true => !blue,
                            false => !close(c, srgb(cut_colour(None, Some(own), 0)), 2),
                        });
                        let at = [(n[0] + 1.0) / 2.0 * s, (1.0 - n[1]) / 2.0 * s];
                        let faces = Filter::faces();
                        let hit = cut.pick_with(&pr, [s; 2], at, faces).map(|h| h.feature);
                        *taken.entry((*main, hit)).or_insert(0) += 1;
                    }
                }
                for ((main, hit), n) in taken {
                    let seat = main == 2 && normal[2] == 1.0;
                    assert_eq!(
                        hit.is_some_and(|f| f.starts_with("housing/")),
                        seat,
                        "{n} clicks: {first} first, {shaft} mm, {view:?} {projection:?}"
                    );
                }
                // The lid is cut away at its seat: nothing green is left.
                if normal[2] == 1.0 {
                    wrong += (px.chunks(4))
                        .filter(|c| u32::from(c[1]) * 4 > u32::from(c[0].max(c[2])) * 5)
                        .count();
                }
                assert_eq!(
                    wrong, 0,
                    "{first} first, {shaft} mm, {view:?} {projection:?}, {normal:?}"
                );
            }
        }
    }
}

/// The gearbox cut through a shaft that fills its gears (#2551): over the
/// whole picture a click takes what is drawn there. Nothing on a cut face
/// or past the model, and a face, a part's that is cut too, on any other.
#[test]
fn a_click_on_the_cut_gearbox_takes_what_is_drawn_there() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let p = common::corpus("gearbox");
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(Duration::from_secs(300), |ws| ws.idle()
        && ws.part("gearbox").is_some_and(
            |r| !r.solids.is_empty() && ws.model.drawn().count() == r.solids.len()
        )));
    let plane = ryucad::section::Plane {
        origin_m: [0.0; 3],
        normal: [1.0, 0.0, 0.0],
    };
    let picker = Picker::new(&ws.model).with_sections(&[plane]);
    let (lo, hi) = picker.bounds().unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let mut scene = Scene::new(&device, &adapter);
    scene.sync(&device, &ws.model, centre);
    let size = 600u32;
    let camera = view::frame(lo, hi, StandardView::Iso, view::DEFAULT_PROJECTION);
    let pr = Projector::new(&camera, 1.0, centre, 0.3);
    scene.cut(scene::Cut::of(&[plane], &camera));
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
    scene.render(&device, &queue, [size; 2], &list);
    let px = scene.read_pixels(&device, &queue).unwrap().2;
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    enum Shows {
        Nothing,
        Cut,
        Face,
    }
    let shows = |x: u32, y: u32| {
        let c = &px[((y * size + x) * 4) as usize..][..3];
        let tint = |t: &[f32; 3]| close(c, srgb(*t), 1);
        if close(c, srgb(theme::BACKGROUND), 1) {
            Shows::Nothing
        } else if ryucad::render::CUT_TINTS.iter().any(tint) {
            Shows::Cut
        } else {
            Shows::Face
        }
    };
    let mut seen = std::collections::BTreeMap::<Shows, usize>::new();
    let mut cut_parts = std::collections::BTreeSet::new();
    for (x, y) in (2..size - 2).flat_map(|y| (2..size - 2).map(move |x| (x, y))) {
        // Clear of every edge and line: all round it is much the same.
        let here = shows(x, y);
        let colour = |x: u32, y: u32| &px[((y * size + x) * 4) as usize..][..3];
        let c = [0, 1, 2].map(|k| colour(x, y)[k]);
        let mut round = (0..25).map(|i| (x + i % 5 - 2, y + i / 5 - 2));
        if (x + y) % 3 != 0 || !round.all(|(x, y)| close(colour(x, y), c, 12)) {
            continue;
        }
        let at = [f64::from(x) + 0.5, f64::from(y) + 0.5];
        let hit = picker.pick_with(&pr, [f64::from(size); 2], at, Filter::faces());
        assert_eq!(
            hit.is_some(),
            here == Shows::Face,
            "{x} {y} {here:?} {hit:?}"
        );
        *seen.entry(here).or_default() += 1;
        cut_parts.extend(hit.map(|h| h.feature));
    }
    assert!(
        seen.len() == 3 && seen.values().all(|n| *n > 1000),
        "{seen:?}"
    );
    // The shaft's own faces are still there to take, where they show.
    assert!(
        cut_parts.iter().any(|f| f.starts_with("middle/")),
        "{cut_parts:?}"
    );
}

/// Issue #2538: parts all on the cut side leave nothing, not even a face
/// lying in the plane or its edges.
#[test]
fn parts_cut_away_to_their_last_face_leave_nothing() {
    let _one = one_at_a_time();
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    // A box standing on xy, and a boss on it.
    let p = Project::new().with_part();
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(Duration::from_secs(30), |ws| ws.idle()
        && ws.model.meshes.len() == 2));
    let picker = Picker::new(&ws.model);
    let (lo, hi) = picker.bounds().unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let camera = view::frame(lo, hi, StandardView::Iso, view::DEFAULT_PROJECTION);
    let pr = Projector::new(&camera, 1.0, centre, 0.02);
    let mut scene = Scene::new(&device, &adapter);
    scene.sync(&device, &ws.model, centre);
    let mut drawn = |planes: &[ryucad::section::Plane]| {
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
        scene.render(&device, &queue, [160, 160], &list);
        let px = scene.read_pixels(&device, &queue).unwrap().2;
        (px.chunks(4))
            .filter(|c| !close(&c[..3], srgb(theme::BACKGROUND), 2))
            .count()
    };
    let foot = |up: f64| ryucad::section::Plane {
        origin_m: [0.0; 3],
        normal: [0.0, 0.0, up],
    };
    assert_eq!(drawn(&[foot(1.0)]), 0);
    // The other way round nothing is cut, but for a pixel here and there
    // of the edges in the plane.
    let whole = drawn(&[]);
    assert!(whole > 1000);
    assert!(drawn(&[foot(-1.0)]) > whole * 99 / 100);
}

/// A housing (a tube, or a solid bar) in an assembly, the middle at the
/// origin and the axis upright: what each section `planes` of draws, seen
/// `views`' ways, given to `check` with the camera's projector.
fn sections_of_a_housing(
    bored: bool,
    views: &[(StandardView, view::Projection)],
    mut check: impl FnMut(
        &dyn Fn([f64; 3]) -> usize,
        [f64; 3],
        &mut dyn FnMut(&[ryucad::section::Plane]) -> Vec<u8>,
    ),
) {
    let Some((adapter, device, queue)) = gpu() else {
        return;
    };
    let p = Project::new();
    p.ok(&["part", "create", "housing"]);
    for (id, r, more) in [
        ("body", "radius=16", &[][..]),
        (
            "bore",
            "radius=6",
            &["--operation", "cut", "--target", "body"],
        ),
    ] {
        if id == "bore" && !bored {
            continue;
        }
        let mut args = vec!["feature", "add", "housing", "cylinder", "--id", id];
        args.extend(["--param", r, "--param", "height=40", "--origin", "0,0,-20"]);
        args.extend(more);
        p.ok(&args);
    }
    p.ok(&["part", "create", "unit", "--assembly"]);
    p.ok(&[
        "feature", "add", "unit", "instance", "--id", "h", "--of", "housing",
    ]);
    let mut ws = common::open_editing(&p.root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    assert!(ws.wait_until(Duration::from_secs(30), |ws| ws.idle()
        && ws.model.drawn().count() == 1));
    let picker = Picker::new(&ws.model);
    let (lo, hi) = picker.bounds().unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let mut scene = Scene::new(&device, &adapter);
    scene.sync(&device, &ws.model, centre);
    let size = 400u32;
    for (view, projection) in views {
        let camera = view::frame(lo, hi, *view, *projection);
        let (_, _, forward) = camera.basis();
        let pr = Projector::new(&camera, 1.0, centre, 0.04);
        let at = |m: [f64; 3]| {
            let n = pr.ndc(m).unwrap();
            let s = f64::from(size);
            let (x, y) = ((n[0] + 1.0) / 2.0 * s, (1.0 - n[1]) / 2.0 * s);
            (y as usize * size as usize + x as usize) * 4
        };
        check(&at, forward, &mut |planes| {
            scene.cut(scene::Cut::of(planes, &camera));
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
        });
    }
}

const BOTH: [view::Projection; 2] = [
    view::DEFAULT_PROJECTION,
    view::Projection::Orthographic { height: 0.06 },
];

/// Issue #2538: a tube cut behind its near wall, seen from the side that is
/// kept. The cut faces away, so what the view meets first is as it was
/// with no plane, and nothing of the cut is painted over it.
#[test]
fn from_the_kept_side_a_cut_tube_looks_whole() {
    let _one = one_at_a_time();
    let views = BOTH.map(|p| (StandardView::Front, p));
    sections_of_a_housing(true, &views, |_, forward, draw| {
        let whole = draw(&[]);
        for off in [0.0, 0.003, 0.010, 0.014] {
            let cut = draw(&[ryucad::section::Plane {
                origin_m: forward.map(|x| x * off),
                normal: forward,
            }]);
            let differ = (whole.chunks(4).zip(cut.chunks(4)))
                .filter(|(a, b)| !close(&a[..3], [b[0], b[1], b[2]], 2))
                .count();
            // The outline alone may blend anew.
            assert!(differ < 400, "{off}: {differ} pixels differ");
        }
    });
}

/// Issue #2565: a solid that fills all that two planes keep between them
/// has no face there, and shows the cut face it would with the nearer
/// plane alone; planes that keep nothing leave nothing.
#[test]
fn a_solid_that_fills_the_slice_between_planes_is_capped() {
    let _one = one_at_a_time();
    let views = [StandardView::Front, StandardView::Back]
        .into_iter()
        .flat_map(|v| BOTH.map(|p| (v, p)))
        .collect::<Vec<_>>();
    sections_of_a_housing(false, &views, |at, forward, draw| {
        let plane = |off: f64, way: f64| ryucad::section::Plane {
            origin_m: forward.map(|x| x * off),
            normal: forward.map(|x| x * way),
        };
        let (near, far) = (plane(-0.002, -1.0), plane(0.002, 1.0));
        let above = ryucad::section::Plane {
            origin_m: [0.0; 3],
            normal: [0.0, 0.0, 1.0],
        };
        let one = draw(std::slice::from_ref(&near));
        let bg = srgb(theme::BACKGROUND);
        let on = |px: &[u8], z: f64| px[at([0.0, 0.0, z])..][..3].to_vec();
        for planes in [[near, far], [far, near]] {
            let slice = draw(&planes);
            let differ = (one.chunks(4).zip(slice.chunks(4)))
                .filter(|(a, b)| !close(&a[..3], [b[0], b[1], b[2]], 2))
                .count();
            assert!(differ < 400, "{differ} pixels differ");
            assert!(!close(&on(&slice, 0.01), bg, 20));
            let [a, b] = planes;
            let half = draw(&[a, above, b]);
            assert_eq!(on(&half, -0.01), on(&one, -0.01));
            assert!(close(&on(&half, 0.01), bg, 2));
        }
        let none = draw(&[near, plane(-0.004, 1.0)]);
        assert!(close(&on(&none, 0.01), bg, 2));
    });
}
