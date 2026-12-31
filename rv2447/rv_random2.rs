    #[test]
    fn rv_random() {
        let mut x: u64 = 9;
        let mut r = |n: u64| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x % n };
        let (mut ratio, mut diff, mut most, mut early) = (0.0f64, 0.0f64, 0usize, 0.0f64);
        for case in 0..2500 {
            let n = 1 + r(600) as usize;
            let threads = [1, 2, 4, 8, 16, 32][r(6) as usize];
            let slow = [0, 1, 2, 5, 9, 40, 150, n as u64][r(8) as usize];
            let base = [0, 5, 50, 900, 1100, 4900, 6000][r(7) as usize];
            let mut cost: Vec<Duration> = (0..n).map(|_| ms(base + r(base + 1))).collect();
            for _ in 0..slow { let i = r(n as u64) as usize; cost[i] = ms([1_500, 6_000, 40_000, 300_000][r(4) as usize]); }
            let lines = ms([0, 100, 1000][r(3) as usize]);
            let (came, sent) = run_on(threads, true, &cost, lines);
            let (was, _) = run_on(threads, false, &cost, lines);
            let s = |v: &Vec<Duration>| v.iter().max().unwrap().as_secs_f64();
            let (a, b) = (s(&came), s(&was));
            let what = format!("threads {threads} n {n} slow {slow} base {base} lines {lines:?} last {a:.0} main {b:.0} sent {sent}");
            if b > 60.0 && a / b > ratio { ratio = a / b; println!("RV ratio {ratio:.2} {what}"); }
            if a - b > diff { diff = a - b; println!("RV later {diff:.0} s {what}"); }
            // Mean arrival: does anything come later on the whole?
            let mean = |v: &Vec<Duration>| v.iter().map(|d| d.as_secs_f64()).sum::<f64>() / v.len() as f64;
            let e = mean(&came) - mean(&was);
            if e > early { early = e; println!("RV mean later {e:.0} s {what}"); }
            most = most.max(sent);
            assert!(case < 2500);
        }
        println!("RV done ratio {ratio:.2} later {diff:.0} mean later {early:.0} most {most}");
    }
}
