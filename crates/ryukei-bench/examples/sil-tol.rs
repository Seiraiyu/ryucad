//! Scratch (plan 29.D): each listed race body's silhouettes, their count,
//! knots and worst tolerance.
use ryukei::geom::{Curve, Vector3};
use ryukei::project::silhouettes;
use ryukei_testkit::projection::look;

fn main() {
    let only: Vec<usize> = std::env::args().skip(1).filter_map(|s| s.parse().ok()).collect();
    let v = look(Vector3::new(1.0, -1.0, 1.0));
    let bodies = ryukei_testkit::race::bodies(200);
    let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    pool.install(|| {
        for &i in &only {
            let t = std::time::Instant::now();
            match silhouettes(&bodies[i], &v) {
                Ok(s) => {
                    let worst = s.branches.iter().map(|c| c.tolerance).fold(0.0, f64::max);
                    let knots: usize = s
                        .branches
                        .iter()
                        .map(|c| match &c.curve {
                            Curve::Nurbs(n) => n.knots().knots().len(),
                            _ => 0,
                        })
                        .sum();
                    println!(
                        "race {i}: {:.3} s, {} silhouettes, {knots} knots, worst tolerance {worst:.3e}",
                        t.elapsed().as_secs_f64(),
                        s.branches.len()
                    );
                }
                Err(e) => println!("race {i}: refused {e:?}"),
            }
        }
    });
}
