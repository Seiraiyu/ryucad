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
    let (mut seen, mut zz_said) = ((0, 0, 0, 0), Instant::now());
    let mut all_frames: Vec<[f64; 4]> = Vec::new();
    loop {
        assert!(t.elapsed() < WAIT, "not loaded");
        let before = pick::trees_built();
        let zz = Instant::now();
        h.step();
        let zz = ms(zz.elapsed());
        {
            let f = clock::last();
            let m = &h.state().opened().ws.model;
            // When finer meshes are asked for, and come, as the first ones do.
            let now = (m.meshes.len(), m.level_requests, m.reindexed.len(), m.mesh_requests);
            if now != seen {
                if zz_said.elapsed() > Duration::from_secs(3) || seen.1 == 0 && now.1 > 0 {
                    println!("SEEN {:.1} s: {} bodies, {} first requests, {} finer requests, {} finer came", t.elapsed().as_secs_f64(), now.0, now.3, now.1, now.2);
                    zz_said = Instant::now();
                }
                seen = now;
            }
            all_frames.push([
                zz,
                ms(f.own("picker")),
                ms(f.own("tree")),
                m.meshes.len() as f64,
            ]);
            if zz > 100.0 {
                let mut phases: Vec<(&str, f64)> = clock::PHASES
                    .iter()
                    .map(|(n, _)| (*n, ms(f.own(n))))
                    .filter(|(_, t)| *t > 5.0)
                    .collect();
                phases.sort_by(|a, b| b.1.total_cmp(&a.1));
                println!(
                    "FRAME {zz:.0} ms at {} bodies: {phases:.0?}",
                    m.meshes.len()
                );
            }
        }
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
    for from in [0.0, 50_000.0] {
        let v: Vec<_> = all_frames.iter().filter(|f| f[3] > from).collect();
        let big: Vec<_> = v.iter().filter(|f| f[0] > 50.0).collect();
        let sum = |k: usize| v.iter().map(|f| f[k]).sum::<f64>();
        let most = |k: usize| v.iter().map(|f| f[k]).fold(0.0, f64::max);
        println!(
            "LOAD past {from} bodies: {:.1} s, {} frames taking {:.0} ms, {} over 50 ms; longest {:.0}; picker {:.0}, longest {:.0}; tree {:.0}, longest {:.0}",
            t.elapsed().as_secs_f64(),
            v.len(),
            sum(0),
            big.len(),
            most(0),
            sum(1),
            most(1),
            sum(2),
            most(2)
        );
    }
    {
        // The window's own picker against one made now.
        use ryucad_app::core::nav::Projector;
        let o = h.state_mut().opened_mut();
        let fresh = pick::Picker::of(&o.ws.model, false);
        let p = o.view.picker(&o.ws);
        let (lo, hi) = fresh.bounds().unwrap();
        assert_eq!(p.bounds(), fresh.bounds());
        let size = [1200.0, 900.0];
        let (mut hits, mut n) = (0, 0);
        for v in [
            view::StandardView::Iso,
            view::StandardView::Front,
            view::StandardView::Right,
        ] {
            for near in [1.0, 0.2, 0.05] {
                let camera = view::zoom(
                    &view::frame(lo, hi, v, view::DEFAULT_PROJECTION),
                    near,
                    None,
                );
                let mid = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
                let pr = Projector::new(
                    &camera,
                    size[0] / size[1],
                    mid,
                    (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f64>().sqrt() / 2.0,
                );
                for i in 0..60 {
                    let px = [
                        (i as f64 * 0.618).fract() * size[0],
                        (i as f64 * 0.377).fract() * size[1],
                    ];
                    let (a, b) = (p.pick(&pr, size, px), fresh.pick(&pr, size, px));
                    assert_eq!(a, b);
                    n += 1;
                    hits += usize::from(a.is_some());
                }
            }
        }
        println!("SAME {n} picks, {hits} hitting");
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
    let mut moved = false;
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
        if m.generation != generation && !moved {
            moved = true;
            println!("the model moved at frame {f}");
        }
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
