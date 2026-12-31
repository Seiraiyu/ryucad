use std::sync::{atomic::*, Arc, Mutex};
static N: AtomicU64 = AtomicU64::new(0);
fn nonce() -> u128 { u128::from(N.fetch_add(1, Ordering::Relaxed)) ^ std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()) }
fn main() {
    let q: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(200_000);
    let (mut hit, mut gran) = (0u32, 0u128);
    for _ in 0..1000 { gran |= std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() % 100; }
    for _ in 0..q {
        // As `Models::queue`: four threads spawned one after another.
        let got = Arc::new(Mutex::new(Vec::new()));
        let t: Vec<_> = (0..4).map(|_| { let g = got.clone(); std::thread::spawn(move || { let n = nonce(); g.lock().unwrap().push(n); }) }).collect();
        for t in t { t.join().unwrap(); }
        let mut v = got.lock().unwrap().clone(); v.sort(); let l = v.len(); v.dedup();
        if v.len() < l { hit += 1; }
    }
    println!("NONCE {hit} of {q} queues had two alike; clock finer than 100 ns: {}", gran != 0);
}
