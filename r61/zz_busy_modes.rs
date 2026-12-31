//! MEASURING ONLY (#2528), never to merge: what a frame costs in X-ray.
//! Offscreen: it opens no window.
mod common;
use common::{gpu, ryucad};
use ryucad::view::{self, StandardView};
use ryucad_app::core::{lod, nav::Projector, pick::Picker, workspace::Workspace};
use ryucad_app::ui::scene::{self, DrawList, Scene, theme};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MODES: usize = 3;
fn set(mode: usize) {
    scene::MODE.store(mode as u8, std::sync::atomic::Ordering::Relaxed);
}

fn model(root: &std::path::Path, part: &str) -> Workspace {
    let mut ws = common::open_editing(root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    let p = part.to_owned();
    assert!(ws.wait_until(Duration::from_secs(5000), move |ws| ws.idle()
        && ws.part(&p).is_some_and(|r| !r.solids.is_empty()
            && r.solids.iter().all(|s| ws.model.meshes.contains_key(&(p.clone(), s.id.clone()))))));
    ws
}

fn run(name: &str, ws: &mut Workspace, zoom: f64) {
    let (adapter, device, queue) = gpu().expect("an adapter");
    let info = adapter.get_info();
    let build = std::env::var("R61_NAME").unwrap_or_default();
    let picker = Picker::new(&ws.model);
    let (lo, hi) = picker.bounds().unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let radius = (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f64>().sqrt() / 2.0;
    let start = view::frame(lo, hi, StandardView::Iso, view::DEFAULT_PROJECTION);
    let start = view::zoom(&start, zoom, Some(centre));
    let mut scene = Scene::new(&device, &adapter);
    scene.set_glass(&Arc::new(ryucad_app::core::glass::Glass { all: true, ..Default::default() }));
    for [w, h] in [[1280u32, 800u32], [2880, 1800]] {
        let mut t = vec![Vec::new(); MODES];
        for f in 0..98 {
            let camera = view::orbit(&start, centre, f as f64 * 0.065, 0.0);
            let pr = Projector::new(&camera, f64::from(w) / f64::from(h), centre, radius);
            ws.pump();
            let (drawn, wanted) = lod::choose(&ws.model, &picker, &pr, f64::from(h));
            let (drawn, wanted) = lod::within(&ws.model, &pr, drawn, wanted, 2 << 30);
            // The levels the first cameras want are in before timing.
            if f < 8 {
                ws.fetch_levels(wanted);
                ws.wait_until(Duration::from_secs(120), |ws| ws.idle());
            }
            scene.sync_drawn(&device, &drawn, centre);
            let list = DrawList {
                reference: centre, matrix: pr.matrix(centre), perspective: pr.line_pull(),
                background: theme::BACKGROUND, light: scene::light(&camera), edges: true,
                faces: &[], overlay: &[], glass: &[],
            };
            for k in 0..MODES {
                // Each goes first as often as the others.
                let mode = (k + f) % MODES;
                set(mode);
                let begin = Instant::now();
                scene.render(&device, &queue, [w, h], &list);
                device.poll(eframe::wgpu::PollType::wait_indefinitely()).unwrap();
                if f >= 8 { t[mode].push(begin.elapsed().as_secs_f64() * 1e3) }
            }
        }
        for (mode, v) in t.iter_mut().enumerate() {
            v.sort_by(f64::total_cmp);
            println!(
                "BUSY {build} mode {mode} | {name} | {w}x{h} | {} {:?} {:?} | median {:.2} p95 {:.2} worst {:.2} ms",
                info.name, info.device_type, info.backend, v[v.len() / 2], v[v.len() * 95 / 100], v[v.len() - 1]
            );
        }
    }
}

#[test]
fn busy() {
    let p = common::pins();
    let mut ws = model(&p.root, "asm");
    run("1,001 parts", &mut ws, 1.0);
    drop(ws);
    if std::env::var_os("R61_SHORT").is_some() { return; }
    use ryucad::bench::scale::{Spec, race_file, write};
    let spec = Spec::full();
    let p = common::Project::named("busy-scale");
    let made = write(&p.root, &spec, &race_file(spec.imports()));
    println!("{} parts, {} occurrences", made.parts, made.occurrences);
    let t = Instant::now();
    let mut ws = model(&p.root, "root");
    println!("loaded in {:.0} s", t.elapsed().as_secs_f64());
    run("10,000 parts", &mut ws, 1.0);
    run("10,000 parts, closer", &mut ws, 0.15);
}
