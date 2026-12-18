//! Scratch (plan 29.D): each race body's view, its lengths by kind and
//! the mesh oracle's disagreements, one line a body.
use ryukei::geom::{Rigid, Vector3};
use ryukei::project::{Placed, ViewOptions, view};
use ryukei_testkit::projection::{Oracle, judge, lengths, look, placed_bodies, size};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let only: Vec<usize> = args[1..].iter().filter_map(|s| s.parse().ok()).collect();
    let v = look(Vector3::new(1.0, -1.0, 1.0));
    let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    let bodies = ryukei_testkit::race::bodies(200);
    pool.install(|| {
        for (i, b) in bodies.iter().enumerate() {
            if !only.is_empty() && !only.contains(&i) {
                continue;
            }
            let placed = [Placed { body: b, place: Rigid::IDENTITY }];
            let t = std::time::Instant::now();
            match view(&placed, &v, &ViewOptions::default()) {
                Ok(p) => {
                    let s = t.elapsed().as_secs_f64();
                    let l = lengths(&p);
                    let bs = placed_bodies(&placed);
                    let o = Oracle::new(&bs, &v, size(&bs) * 1e-3).unwrap();
                    let j = judge(&p, &bs, &o);
                    println!(
                        "race {i}: {s:.3} s pieces {} visible {:.9} hidden {:.9} uncertain {:.9} wrong {}",
                        p.pieces.len(),
                        l.visible.iter().sum::<f64>(),
                        l.hidden.iter().sum::<f64>(),
                        l.uncertain,
                        j.wrong.len()
                    );
                }
                Err(e) => println!("race {i}: refused {e:?}"),
            }
        }
    });
}
