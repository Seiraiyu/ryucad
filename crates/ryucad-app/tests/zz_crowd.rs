//! PROTOTYPE measurement for #2528, never to merge: what averaging crowded
//! X-ray lines costs a frame.
mod common;
use common::{gpu, ryucad};
use ryucad::view::{self, StandardView};
use ryucad_app::core::pick::{Filter, MeshTrees, Picker};
use ryucad_app::core::{lod, nav::Projector, workspace::Workspace};
use ryucad_app::ui::scene::{self, CROWD, DrawList, Scene, theme};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

fn model(root: &std::path::Path, part: &str) -> Workspace {
    let mut ws = common::open_editing(root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    let p = part.to_owned();
    assert!(ws.wait_until(Duration::from_secs(5000), move |ws| ws.idle()
        && ws.part(&p).is_some_and(|r| !r.solids.is_empty()
            && r.solids.iter().all(|s| ws.model.meshes.contains_key(&(p.clone(), s.id.clone()))))));
    ws
}

fn run(name: &str, ws: &mut Workspace, zoom: f64) {
    let Some((adapter, device, queue)) = gpu() else { return };
    let info = adapter.get_info();
    let picker = Picker::new(&ws.model);
    let (lo, hi) = picker.bounds().unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let radius = (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f64>().sqrt() / 2.0;
    let start = view::frame(lo, hi, StandardView::Iso, view::DEFAULT_PROJECTION);
    let start = view::zoom(&start, zoom, Some(centre));
    let mut scene = Scene::new(&device, &adapter);
    scene.set_glass(&Arc::new(ryucad_app::core::glass::Glass { all: true, ..Default::default() }));
    for [w, h] in [[1400u32, 900u32], [2880, 1800]] {
        let mut t: [Vec<f64>; 3] = Default::default();
        let mut inked = [0.0f64; 3];
        // The levels the first camera wants are in before timing.
        for f in 0..68 {
            let camera = view::orbit(&start, centre, f as f64 * 0.09, 0.0);
            let pr = Projector::new(&camera, f64::from(w) / f64::from(h), centre, radius);
            ws.pump();
            let (drawn, wanted) = lod::choose(&ws.model, &picker, &pr, f64::from(h));
            let (drawn, wanted) = lod::within(&ws.model, &pr, drawn, wanted, 2 << 30);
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
            for k in 0..3usize {
                // Each mode goes first as often as the others.
                let mode = (k + f) % 3;
                CROWD.store(mode as u8, Relaxed);
                let begin = Instant::now();
                scene.render(&device, &queue, [w, h], &list);
                device.poll(eframe::wgpu::PollType::wait_indefinitely()).unwrap();
                let ms = begin.elapsed().as_secs_f64() * 1e3;
                if f >= 8 { t[mode].push(ms) }
                if f == 8 {
                    let (iw, ih, px) = scene.read_pixels(&device, &queue).unwrap();
                    inked[mode] = px.chunks(4).map(|p| f64::from(p[0])).sum::<f64>() / f64::from(iw * ih);
                    if let Some(d) = std::env::var_os("R61_PNG") {
                        image::RgbaImage::from_raw(iw, ih, px).unwrap()
                            .save(std::path::Path::new(&d).join(format!("win-{name}-{w}-{mode}.png"))).unwrap();
                    }
                }
            }
        }
        // Each frame's own difference, so a slow camera counts against all.
        let q = |v: &[f64], q: f64| { let mut v = v.to_vec(); v.sort_by(f64::total_cmp); v[((v.len() - 1) as f64 * q) as usize] };
        let d = |m: usize| (0..t[0].len()).map(|i| t[m][i] - t[0][i]).collect::<Vec<_>>();
        println!(
            "CROWD {name} {w}x{h} on {} ({:?}): today median {:.2} p95 {:.2} ms; simplest B {:.2} p95 {:.2}, added median {:+.2} p95 {:+.2}; quarter-size B {:.2} p95 {:.2}, added median {:+.2} p95 {:+.2}; mean red {:.1} {:.1} {:.1}",
            info.name, info.device_type, q(&t[0], 0.5), q(&t[0], 0.95),
            q(&t[1], 0.5), q(&t[1], 0.95), q(&d(1), 0.5), q(&d(1), 0.95),
            q(&t[2], 0.5), q(&t[2], 0.95), q(&d(2), 0.5), q(&d(2), 0.95), inked[0], inked[1], inked[2]
        );
    }
}

#[test]
fn crowd() {
    let p = common::corpus("radial-engine");
    let mut ws = model(&p.root, "engine");
    run("radial engine", &mut ws, 0.6);
    drop(ws);
    if std::env::var_os("R61_SHORT").is_some() { return; }
    use ryucad::bench::scale::{Spec, race_file, write};
    let spec = Spec::full();
    let p = common::Project::named("crowd-scale");
    let made = write(&p.root, &spec, &race_file(spec.imports()));
    println!("{} parts, {} occurrences", made.parts, made.occurrences);
    let t = Instant::now();
    let mut ws = model(&p.root, "root");
    println!("loaded in {:.0} s", t.elapsed().as_secs_f64());
    picks(&ws);
    run("10,000 parts", &mut ws, 1.0);
    run("10,000 parts, closer", &mut ws, 0.15);
}

/// How long finding the part under the pointer takes, X-ray off.
fn picks(ws: &Workspace) {
    let trees = MeshTrees::default();
    let p = Picker::new(&ws.model).with_trees(&trees);
    let ids: Vec<_> = ws.part("root").unwrap().solids.iter().map(|s| s.id.clone()).collect();
    let first: Vec<&str> = ids[0].split('/').collect();
    let (module, sub) = (format!("{}/", first[0]), format!("{}/{}/", first[0], first[1]));
    let around = |keep: &dyn Fn(&str) -> bool| {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for id in ids.iter().filter(|i| keep(i)) {
            if let Some((a, b)) = p.body_bounds(&("root".into(), id.clone())) {
                for k in 0..3 { lo[k] = lo[k].min(a[k]); hi[k] = hi[k].max(b[k]); }
            }
        }
        (lo, hi)
    };
    let views = [("whole", p.bounds().unwrap()), ("a module", around(&|i| i.starts_with(&module))),
        ("a sub-assembly", around(&|i| i.strip_prefix(&sub).is_some_and(|r| !r.starts_with('i'))))];
    for (what, (lo, hi)) in views {
        for (n, v) in [("iso", StandardView::Iso), ("front", StandardView::Front), ("top", StandardView::Top), ("right", StandardView::Right)] {
            let c = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
            let r = (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f64>().sqrt() / 2.0;
            let pr = Projector::new(&view::frame(lo, hi, v, view::DEFAULT_PROJECTION), 1.6, c, r);
            let size = [1280.0, 800.0];
            let at: Vec<[f64; 2]> = (0..ids.len()).filter_map(|i| {
                let (l, h) = p.body_bounds(&("root".into(), ids[i * 7919 % ids.len()].clone()))?;
                let m = [0, 1, 2].map(|k| (l[k] + h[k]) / 2.0);
                if (0..3).any(|k| m[k] < lo[k] || m[k] > hi[k]) { return None; }
                let n = pr.ndc(m)?;
                let q = [(n[0] + 1.0) / 2.0 * size[0], (1.0 - n[1]) / 2.0 * size[1]];
                ((0..2).all(|k| q[k] > 0.0 && q[k] < size[k])).then_some(q)
            }).take(60).collect();
            let mut hit = 0;
            let mut a: Vec<f64> = at.iter().map(|px| {
                (0..3).map(|_| {
                    let t = Instant::now();
                    let got = p.pick_with(&pr, size, *px, Filter::default()).is_some();
                    let ms = t.elapsed().as_secs_f64() * 1e3;
                    hit += usize::from(got);
                    ms
                }).fold(f64::INFINITY, f64::min)
            }).collect();
            a.sort_by(f64::total_cmp);
            if a.is_empty() { continue; }
            println!("PICK {what} {n}: {} points, {} on a part; best of three each: median {:.1} p95 {:.1} worst {:.1} ms", a.len(), hit / 3, a[a.len() / 2], a[a.len() * 95 / 100], a[a.len() - 1]);
        }
    }
}
