//! The window over a project too large to load whole, against a real
//! daemon: design 192's benchmark project at 1,000 parts (20
//! subassemblies of 50 parts and 500 occurrences each, under 2 modules
//! and a root; no imported race bodies, which take minutes to make). The
//! window lists every part and loads only the root it shows, with a mesh
//! for every body its 10,000 occurrences place, fetched coarse first (the
//! view draws more than `lod::COARSE_FIRST`) and compact; a part's report
//! comes when its row opens. And loading and orbiting it, as finer meshes
//! come, its frames build no picking trees. Release builds only: the daemon builds every part
//! first.

mod common;

use common::{Project, ryucad};
use eframe::egui;
use egui_kittest::Harness;
use ryucad::bench::scale::{Spec, write};
use ryucad::view::{self, StandardView};
use ryucad_app::core::workspace::Workspace;
use ryucad_app::core::{clock, pick};
use ryucad_app::ui::app::App;
use std::sync::Arc;
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(900);

#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn a_large_project_loads_what_the_window_shows() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("p");
    let spec = Spec {
        races: false,
        ..Spec::parts(1000)
    };
    let made = write(&root, &spec, &[]);
    let mut ws = common::open_editing(&root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    let t = Instant::now();
    let drawn = |ws: &Workspace| {
        ws.part("root").is_some_and(|r| {
            r.occurrences.len() == made.occurrences
                && r.solids.iter().all(|s| {
                    ws.model
                        .meshes
                        .contains_key(&("root".to_owned(), s.id.clone()))
                })
        })
    };
    assert!(ws.wait_until(WAIT, |ws| ws.idle()
        && ws.model.listed.len() == made.parts + made.assemblies
        && drawn(ws)));
    println!(
        "the window over {} parts and {} occurrences: every body meshed in {:.1} s, {:.1} MB \
         fetched",
        made.parts,
        made.occurrences,
        t.elapsed().as_secs_f64(),
        ws.model.received as f64 / 1e6
    );
    // Coarse first: every mesh the window holds is coarse.
    let base = ws.model.base;
    assert!(
        ws.model
            .meshes
            .values()
            .all(|m| { ryucad_app::core::lod::level_of(m, base) == ryucad::mesh::Quality::Coarse })
    );
    // Only the root was loaded: every other part is a line in the tree.
    let loaded: Vec<&String> = ws.model.parts.keys().collect();
    assert_eq!(loaded, ["root"]);
    assert_eq!(ws.model.shown(), ["root"]);
    // A row opened loads its part, once.
    ws.load_part("sub-000");
    ws.load_part("sub-000");
    assert!(ws.wait_until(WAIT, |ws| ws.idle() && ws.part("sub-000").is_some()));
    assert_eq!(ws.part("sub-000").unwrap().occurrences.len(), 500);
    assert_eq!(ws.model.parts.len(), 2);
}

/// The window itself over 3,000 occurrences (coarse first), orbited and
/// closed in on until finer meshes come (#2466): no frame builds a picking
/// tree, while it loads or after (#2474), and every mesh has its own soon
/// after it came. `RYUCAD_SCALE_KEEP=<folder>` opens the project
/// kept there (`tests/first_frame.rs`) instead, to time a larger one.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn no_frame_builds_a_picking_tree() {
    if common::gpu().is_none() {
        return;
    }
    let p = Project::named("lazy-orbit");
    let kept = std::env::var_os("RYUCAD_SCALE_KEEP").map(std::path::PathBuf::from);
    let root = match &kept {
        Some(k) => {
            // SAFETY: before this test starts a daemon; run it alone.
            unsafe { std::env::set_var("RYUCAD_CACHE_DIR", k.join("cache")) };
            k.join("p")
        }
        None => {
            let root = p.root.join("large");
            let spec = Spec {
                races: false,
                ..Spec::parts(300)
            };
            write(&root, &spec, &[]);
            root
        }
    };
    let mut h: Harness<'static, App> = Harness::builder()
        .with_size(egui::vec2(1600.0, 1000.0))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, Some(&root), ryucad()));
    // Loading: every frame until every body is meshed and nothing is asked.
    let t = Instant::now();
    let ms = |d: Duration| d.as_secs_f64() * 1e3;
    let mut loading = Vec::new();
    loop {
        assert!(t.elapsed() < WAIT, "not loaded");
        let before = pick::trees_built();
        pick::ZZ.with_borrow_mut(Vec::clear);
        let zz = Instant::now();
        h.step();
        let zz = ms(zz.elapsed());
        pick::ZZ.with_borrow(|z| {
            let f = clock::last();
            if z.len() > 1 || f.total.as_millis() > 100 {
                let phases: Vec<String> = (clock::PHASES.iter())
                    .map(|(n, _)| (*n, ms(f.own(n))))
                    .filter(|(_, t)| *t > 5.0)
                    .map(|(n, t)| format!("{n} {t:.0}"))
                    .collect();
                let m = &h.state().opened().ws.model;
                println!("FRAME {:.0} of {zz:.0} ms at {} bodies, generation {}: {phases:?}; {z:.1?}",
                    ms(f.total), m.meshes.len(), m.generation);
            }
        });
        loading.push((
            ms(clock::last().own("picker")),
            pick::trees_built() - before,
        ));
        let m = &h.state().opened().ws.model;
        let all = m.parts.get("root").is_some_and(|r| {
            !r.solids.is_empty()
                && (r.solids.iter())
                    .all(|s| m.meshes.contains_key(&("root".to_owned(), s.id.clone())))
        });
        if all && h.state().opened().ws.idle() {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    // The last meshes' picker, and whatever levels the first view asked.
    for _ in 0..3 {
        h.step();
    }
    let o = h.state().opened();
    let (coarse, generation) = (o.ws.model.meshes.len(), o.ws.model.generation);
    let built: u64 = loading.iter().map(|f| f.1).sum();
    let ready = |h: &mut Harness<'static, App>| {
        let t = Instant::now();
        loop {
            let o = h.state_mut().opened_mut();
            let trees = o.view.picker(&o.ws).trees();
            if trees.waiting() == 0 {
                return (trees.len(), ms(t.elapsed()));
            }
            assert!(t.elapsed() < WAIT, "{} left", trees.waiting());
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let (trees, waited) = ready(&mut h);
    loading.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!(
        "loaded {coarse} bodies in {:.1} s and {} frames: {trees} meshes' trees ready {waited:.0} \
         ms later, {built} built in frames, the longest picker steps (ms, trees) {:.1?}",
        t.elapsed().as_secs_f64(),
        loading.len(),
        &loading[..loading.len().min(5)]
    );
    assert!(trees > 0, "the window's meshes have their trees");
    assert_eq!(built, 0, "built in frames as it loaded");
    // An orbit about the whole model, closing in; then in from a distance
    // on bodies across it, where a small one asks for a finer mesh too.
    let (mut taken, mut worst) = (0, (0.0f64, 0));
    let start = h.state().opened().view.nav.camera.clone();
    let mut keys: Vec<_> = h.state().opened().ws.model.meshes.keys().cloned().collect();
    keys.sort();
    let step = (keys.len() / 12).max(1);
    let keys: Vec<_> = keys.into_iter().step_by(step).take(12).collect();
    for f in 0..240 {
        let o = h.state_mut().opened_mut();
        o.view.nav.camera = if f < 120 {
            let t = f as f64 / 120.0;
            let turned = view::orbit(&start, start.target, t * core::f64::consts::TAU, 0.0);
            view::zoom(&turned, 1.0 - 0.9 * t, Some(start.target))
        } else {
            let (body, near) = ((f - 120) / 10, (f - 120) % 10);
            let points = o.view.picker(&o.ws).points(Some(&keys[body]));
            let lo = [0, 1, 2].map(|k| points.iter().fold(f64::INFINITY, |m, p| m.min(p[k])));
            let hi = [0, 1, 2].map(|k| points.iter().fold(f64::NEG_INFINITY, |m, p| m.max(p[k])));
            let at = view::frame(lo, hi, StandardView::Iso, view::DEFAULT_PROJECTION);
            view::zoom(&at, 16.0 / (1.0 + near as f64), Some(at.target))
        };
        let (came, before) = (o.ws.model.reindexed.len(), pick::trees_built());
        h.step();
        let m = &h.state().opened().ws.model;
        assert_eq!(m.generation, generation, "frame {f}: another model");
        let (came, built) = (m.reindexed.len() - came, pick::trees_built() - before);
        assert_eq!(built, 0, "frame {f} built trees, {came} meshes having come");
        taken += came;
        let picker = ms(clock::last().own("picker"));
        if picker > worst.0 {
            worst = (picker, built);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    println!(
        "an orbit took {taken} finer meshes; its longest picker step {:.1} ms, {} trees built",
        worst.0, worst.1
    );
    assert!(taken > 0, "no finer mesh came while orbiting");
    ready(&mut h);
}
