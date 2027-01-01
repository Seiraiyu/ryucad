//! Scratch: every body of the STEP files named on stdin, read.
use ryukei::check::no_area::{CALLS, NANOS};
use ryukei::name::OpKey;
use std::io::BufRead;
use std::sync::atomic::Ordering::Relaxed;

fn main() {
    let key = OpKey::from_bytes(b"area-census");
    let all = std::time::Instant::now();
    for path in std::io::stdin().lock().lines() {
        let path = path.unwrap();
        let t = std::time::Instant::now();
        let opts = ryustep::ReadOptions { key, heal: Default::default() };
        let read = ryustep::read(&std::fs::read(&path).unwrap(), &opts);
        match read {
            Err(e) => println!("BODY {path} unread {e:?}"),
            Ok(m) => {
                for b in &m.bodies {
                    let r = b.representation;
                    match &b.result {
                        Ok((b, _, _)) => println!("BODY {path} {r:?} ok {:?}", b.counts()),
                        Err(e) => println!("BODY {path} {r:?} refused {e:?}"),
                    }
                }
            }
        }
        eprintln!("TIME {:.2} {path}", t.elapsed().as_secs_f64());
    }
    println!(
        "COST {} faces judged in {:.3} s of {:.1} s",
        CALLS.load(Relaxed),
        NANOS.load(Relaxed) as f64 / 1e9,
        all.elapsed().as_secs_f64()
    );
}
