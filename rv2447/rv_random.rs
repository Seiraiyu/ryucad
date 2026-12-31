
    #[test]
    fn rv_random() {
        let mut x: u64 = 9;
        let mut r = |n: u64| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x % n };
        let (mut worst, mut most, mut cases) = (0.0f64, 0usize, 0);
        for _ in 0..3000 {
            let n = 1 + r(600) as usize;
            let slow = [0, 1, 2, 5, 9, 40, n as u64][r(7) as usize];
            let base = [0, 5, 50, 900, 1100, 4900, 6000][r(7) as usize];
            let mut cost: Vec<Duration> = (0..n).map(|_| ms(base + r(base + 1))).collect();
            for _ in 0..slow { let i = r(n as u64) as usize; cost[i] = ms([1_500, 6_000, 40_000, 300_000][r(4) as usize]); }
            let lines = ms([0, 100, 1000][r(3) as usize]);
            let (came, sent) = run(&cost, lines);
            let last = came.iter().max().unwrap().as_secs_f64();
            let sum: f64 = cost.iter().map(|c| c.as_secs_f64()).sum();
            let big = cost.iter().max().unwrap().as_secs_f64();
            let ideal = (sum / 4.0).max(big);
            let ratio = last / (ideal + 60.0);
            if ratio > worst { worst = ratio; println!("RV worst {ratio:.2} n {n} slow {slow} base {base} last {last:.0} ideal {ideal:.0} sent {sent}"); }
            most = most.max(sent); cases += 1;
        }
        println!("RV done {cases} worst {worst:.2} most sent {most}");
    }
}
