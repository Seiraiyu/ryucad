    #[test]
    fn rv_grid() {
        for n in [100usize, 250, 500] { for base in [20u64, 200, 500, 1000, 3000] { for threads in [4, 8, 16] {
            let mut row = String::new();
            for pct in [1, 5, 10, 20] {
                let slow = |i: usize| (i * 37 + i / 7) % 100 < pct;
                let cost: Vec<Duration> = (0..n).map(|i| ms(if slow(i) { 60_000 } else { base })).collect();
                let (a, _) = run_on(threads, true, &cost, ms(100)); let (b, _) = run_on(threads, false, &cost, ms(100));
                let s = |v: &Vec<Duration>| v.iter().max().unwrap().as_secs_f64();
                let mut q: Vec<f64> = (0..n).filter(|&i| !slow(i)).map(|i| a[i].as_secs_f64()).collect(); q.sort_by(f64::total_cmp);
                let mut w: Vec<f64> = (0..n).filter(|&i| !slow(i)).map(|i| b[i].as_secs_f64()).collect(); w.sort_by(f64::total_cmp);
                row += &format!("| {pct}%: q {:.0}/{:.0} mid {:.0}/{:.0} all {:.0}/{:.0} ", q[q.len()-1], w[w.len()-1], q[q.len()/2], w[w.len()/2], s(&a), s(&b));
            }
            println!("RVG n {n} base {base} thr {threads} {row}");
        } } }
    }
}
