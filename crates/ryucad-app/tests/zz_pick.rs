//! Scratch (#2537): how long finding the part under the pointer takes on
//! design 192's benchmark project. Nothing here ships. `ZZ_DIR` holds the
//! project and its cache, `ZZ_HITS` gets every answer.
mod common;
use common::ryucad;
use ryucad::bench::scale::{Spec, race_file, write};
use ryucad::view::{self, StandardView};
use ryucad_app::core::nav::{Projector, Sight};
use ryucad_app::core::pick::{Filter, MeshTrees, Picker, boxes_looked_at, triangle_tests};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
#[ignore = "scratch"]
fn pick_times() {
    let dir = PathBuf::from(std::env::var_os("ZZ_DIR").unwrap());
    ryucad();
    // SAFETY: before this test starts a daemon; it runs alone.
    unsafe { std::env::set_var("RYUCAD_CACHE_DIR", dir.join("cache")) };
    let root = dir.join("p");
    let parts: usize = std::env::var("ZZ_PARTS").unwrap().parse().unwrap();
    let spec = Spec::parts(parts);
    if !root.exists() {
        let t = Instant::now();
        let race = race_file(spec.imports());
        println!("race bodies: {:.0} s", t.elapsed().as_secs_f64());
        write(&root, &spec, &race);
    }
    let t = Instant::now();
    let mut ws = common::open_editing(&root, ryucad(), "Dana", Arc::new(|| {})).unwrap();
    let ready = ws.wait_until(Duration::from_secs(3000), |ws| {
        ws.idle()
            && ws.part("root").is_some_and(|r| {
                !r.occurrences.is_empty()
                    && r.solids
                        .iter()
                        .all(|s| (ws.model.meshes).contains_key(&("root".to_owned(), s.id.clone())))
            })
    });
    if !ready {
        println!(
            "NOT LOADED after {:.0} s: {} meshes, {} asked, errors {:?}",
            t.elapsed().as_secs_f64(),
            ws.model.meshes.len(),
            ws.model.asked.len(),
            ws.errors.iter().take(3).collect::<Vec<_>>()
        );
    }
    assert!(ready, "not loaded");
    let trees = MeshTrees::default();
    let picker = Picker::of(&ws.model, false).with_trees(&trees);
    let all = picker.seen(|_, _| Sight::Partly);
    println!(
        "loaded: {:.0} s, {} bodies",
        t.elapsed().as_secs_f64(),
        all.len()
    );
    let group = |n: usize| {
        let of = |s: &str| s.split('/').take(n).collect::<Vec<_>>().join("/");
        let want = of(&all[all.len() / 2].key.1);
        (0..all.len())
            .filter(|i| of(&all[*i].key.1) == want)
            .collect::<Vec<_>>()
    };
    let size = [1200.0, 900.0];
    let (mut out, mut hits) = (String::new(), 0);
    for (name, ids) in [
        ("whole", (0..all.len()).collect()),
        ("module", group(1)),
        ("sub", group(2)),
    ] {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for i in &ids {
            for k in 0..3 {
                lo[k] = lo[k].min(all[*i].lo[k]);
                hi[k] = hi[k].max(all[*i].hi[k]);
            }
        }
        for v in [
            StandardView::Iso,
            StandardView::Front,
            StandardView::Top,
            StandardView::Right,
        ] {
            if std::env::var("ZZ_ONLY").is_ok_and(|o| o != format!("{name} {v:?}")) {
                continue;
            }
            let mut perf = std::env::var("ZZ_PERF").ok().map(|p| {
                let me = std::process::id().to_string();
                let c = std::process::Command::new(p)
                    .args([
                        "record",
                        "-q",
                        "-g",
                        "--call-graph",
                        "fp",
                        "-F",
                        "999",
                        "-o",
                        "pick.data",
                        "-p",
                        &me,
                    ])
                    .spawn()
                    .unwrap();
                std::thread::sleep(Duration::from_secs(2));
                c
            });
            let camera = view::frame(lo, hi, v, view::DEFAULT_PROJECTION);
            let (blo, bhi) = picker.bounds().unwrap();
            let c = [0, 1, 2].map(|k| (blo[k] + bhi[k]) / 2.0);
            let r = (0..3)
                .map(|k| (bhi[k] - blo[k]).powi(2))
                .sum::<f64>()
                .sqrt()
                / 2.0;
            let pr = Projector::new(&camera, size[0] / size[1], c, r);
            let (mut times, before, boxes) = (Vec::new(), triangle_tests(), boxes_looked_at());
            // Anywhere in the view, the same places for both versions: on
            // bodies, between them and off them.
            let mut seed = 0x2537_u64 ^ (name.len() as u64) << 8
                ^ format!("{v:?}").bytes().map(u64::from).sum::<u64>();
            let mut r = || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed >> 11) as f64 / (1u64 << 53) as f64
            };
            for n in 0..500 {
                let any = [r() * size[0], r() * size[1]];
                // Every other one within a few pixels of a corner of the
                // box of a body in view.
                let near = (n % 2 == 1)
                    .then(|| {
                        (0..400).find_map(|_| {
                            let b = &all[ids[(r() * ids.len() as f64) as usize % ids.len()]];
                            let t = [r(), r(), r()].map(|x| if x < 0.5 { 0.0 } else { 1.0 });
                            let q = [0, 1, 2].map(|k| b.lo[k] + t[k] * (b.hi[k] - b.lo[k]));
                            let [x, y] = pr.ndc(q)?;
                            let at = [(x + 1.0) / 2.0 * size[0], (1.0 - y) / 2.0 * size[1]];
                            (x.abs() < 1.0 && y.abs() < 1.0)
                                .then(|| [at[0] + 24.0 * (r() - 0.5), at[1] + 24.0 * (r() - 0.5)])
                        })
                    })
                    .flatten();
                let px = near.unwrap_or(any);
                let t = Instant::now();
                let hit = picker.pick_with(&pr, size, px, Filter::default());
                times.push(t.elapsed().as_secs_f64() * 1e3);
                writeln!(out, "{name} {v:?} {n} {px:?} {hit:?}").unwrap();
                hits += usize::from(hit.is_some());
            }
            if let Some(c) = &mut perf {
                let _ = std::process::Command::new("kill")
                    .args(["-INT", &c.id().to_string()])
                    .status();
                let _ = c.wait();
            }
            println!(
                "BOXES {name} {v:?} {} a pick",
                (boxes_looked_at() - boxes) / 500
            );
            times.sort_by(f64::total_cmp);
            let at = |q: f64| times[((times.len() - 1) as f64 * q).round() as usize];
            println!(
                "PICK {name:6} {:5} {} bodies: median {:8.3} p95 {:8.3} worst {:8.3} ms, {} triangles a pick",
                format!("{v:?}"),
                ids.len(),
                at(0.5),
                at(0.95),
                at(1.0),
                (triangle_tests() - before) / 500
            );
        }
    }
    println!("{hits} picks hit something");
    std::fs::write(std::env::var_os("ZZ_HITS").unwrap(), out).unwrap();
    drop(picker);
    drop(ws);
    ryucad::client::stop(&root).unwrap();
    // Gone before the next run takes its socket's folder away.
    std::thread::sleep(Duration::from_secs(5));
}
