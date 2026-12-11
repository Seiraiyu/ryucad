//! Properties of the engine over seeded random networks (ryueda 12.B):
//! linear networks' operating points against a dense modified nodal
//! analysis built here from the same description, RC networks'
//! transients settling to their operating points, and the same bits on
//! one thread and eight. Each network is written as SPICE text and run
//! through `run_netlist`, so the reader and `flatten` are under test
//! too.

use ryu_spice::analysis::Waveforms;
use ryu_spice::core::Work;
use ryu_spice::sim::run_netlist;
use std::fmt::Write;

/// Knuth's MMIX linear congruential generator: the same sequence on
/// every platform, with no dependency.
struct Lcg(u64);

impl Lcg {
    fn new(seed: u64) -> Lcg {
        let mut g = Lcg(seed ^ 0x9e37_79b9_7f4a_7c15);
        g.next();
        g
    }

    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 11
    }

    /// Uniform in `[0, 1)`.
    fn unit(&mut self) -> f64 {
        self.next() as f64 / (1u64 << 53) as f64
    }

    /// Uniform in `[lo, hi)`.
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }

    /// Uniform in `0..n`.
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
}

/// An element of a random network; nodes are 0 (ground) to `n`, and a
/// controlling source is an element's index.
#[derive(Clone, Copy, Debug)]
enum El {
    R(usize, usize, f64),
    C(usize, usize, f64, f64),
    V(usize, usize, f64),
    I(usize, usize, f64),
    E(usize, usize, usize, usize, f64),
    G(usize, usize, usize, usize, f64),
    F(usize, usize, usize, f64),
    H(usize, usize, usize, f64),
}

/// A random network: `n` nodes besides ground and its elements.
#[derive(Debug)]
struct Network {
    n: usize,
    els: Vec<El>,
}

/// Which elements a network may hold besides resistors, voltage
/// sources and current sources.
#[derive(Clone, Copy)]
struct Kinds {
    controlled: bool,
    caps: bool,
}

impl Network {
    /// A connected, non-singular network: node `k` has a resistor to an
    /// earlier node or ground (so every node has a resistive path to
    /// ground), and may be driven from an earlier node by a voltage
    /// source, a VCVS or a CCVS. Each voltage-defined element brings a
    /// node no other one drives, so they form a forest and never a
    /// loop. Then up to `n` more resistors, current sources, VCCSs,
    /// CCCSs and capacitors between random nodes. Gains are small
    /// against the resistors' conductances (a loop gain below 1), so no
    /// seed is near singular.
    fn random(g: &mut Lcg, kinds: Kinds, max_nodes: usize) -> Network {
        let n = 2 + g.below(max_nodes - 1);
        let mut els = Vec::new();
        let mut sources: Vec<usize> = Vec::new();
        let node = |g: &mut Lcg| g.below(n + 1);
        for k in 1..=n {
            els.push(El::R(k, g.below(k), g.range(100.0, 10e3)));
            if g.chance(0.3) {
                let to = g.below(k);
                let pick = if kinds.controlled { g.below(3) } else { 0 };
                match pick {
                    1 => els.push(El::E(k, to, node(g), node(g), g.range(-0.5, 0.5))),
                    2 if !sources.is_empty() => {
                        let s = sources[g.below(sources.len())];
                        els.push(El::H(k, to, s, g.range(-500.0, 500.0)));
                    }
                    _ => {
                        sources.push(els.len());
                        els.push(El::V(k, to, g.range(-5.0, 5.0)));
                    }
                }
            }
        }
        for _ in 0..g.below(n + 1) {
            let a = node(g);
            let b = (a + 1 + g.below(n)) % (n + 1);
            let el = match g.below(5) {
                0 => El::I(a, b, g.range(-1e-3, 1e-3)),
                1 if kinds.controlled => El::G(a, b, node(g), node(g), g.range(-1e-4, 1e-4)),
                2 if kinds.controlled && !sources.is_empty() => {
                    El::F(a, b, sources[g.below(sources.len())], g.range(-0.5, 0.5))
                }
                3 if kinds.caps => El::C(a, b, g.range(1e-9, 1e-6), g.range(-1.0, 1.0)),
                _ => El::R(a, b, g.range(100.0, 10e3)),
            };
            els.push(el);
        }
        if kinds.caps {
            for k in 1..=n {
                if g.chance(0.5) {
                    els.push(El::C(k, 0, g.range(1e-9, 1e-6), g.range(-1.0, 1.0)));
                }
            }
        }
        Network { n, els }
    }

    /// The network as SPICE text, a title first and `tail` (the
    /// analyses) last. Element `i` is named by its letter and `i`.
    fn text(&self, tail: &str, caps: bool) -> String {
        let nd = |k: usize| {
            if k == 0 {
                "0".to_owned()
            } else {
                format!("n{k}")
            }
        };
        let mut t = String::from("random\n");
        for (i, el) in self.els.iter().enumerate() {
            let line = match *el {
                El::R(a, b, r) => format!("r{i} {} {} {r:e}", nd(a), nd(b)),
                El::C(a, b, c, ic) => {
                    if !caps {
                        continue;
                    }
                    format!("c{i} {} {} {c:e} ic={ic:e}", nd(a), nd(b))
                }
                El::V(p, n, v) => format!("v{i} {} {} dc {v:e} ac 1", nd(p), nd(n)),
                El::I(p, n, v) => format!("i{i} {} {} dc {v:e}", nd(p), nd(n)),
                El::E(p, n, cp, cn, k) => {
                    format!("e{i} {} {} {} {} {k:e}", nd(p), nd(n), nd(cp), nd(cn))
                }
                El::G(p, n, cp, cn, k) => {
                    format!("g{i} {} {} {} {} {k:e}", nd(p), nd(n), nd(cp), nd(cn))
                }
                El::F(p, n, s, k) => format!("f{i} {} {} v{s} {k:e}", nd(p), nd(n)),
                El::H(p, n, s, k) => format!("h{i} {} {} v{s} {k:e}", nd(p), nd(n)),
            };
            writeln!(t, "{line}").unwrap();
        }
        t.push_str(tail);
        t
    }

    /// Node voltages `1..=n` by a dense modified nodal analysis written
    /// from SPICE's sign conventions (a source's current flows into its
    /// `+` node from outside and through it to `−`; a current source's
    /// and a controlled one's from `+` through it to `−`), solved by
    /// Gaussian elimination with partial pivoting. Capacitors are open.
    fn dense_op(&self) -> Vec<f64> {
        let n = self.n;
        let mut branch = vec![usize::MAX; self.els.len()];
        let mut size = n;
        for (i, el) in self.els.iter().enumerate() {
            if matches!(el, El::V(..) | El::E(..) | El::H(..)) {
                branch[i] = size;
                size += 1;
            }
        }
        let mut a = vec![vec![0.0; size]; size];
        let mut b = vec![0.0; size];
        // Row or column of a node, `None` for ground.
        let at = |k: usize| k.checked_sub(1);
        let add = |a: &mut Vec<Vec<f64>>, r: Option<usize>, c: Option<usize>, v: f64| {
            if let (Some(r), Some(c)) = (r, c) {
                a[r][c] += v;
            }
        };
        for (i, el) in self.els.iter().enumerate() {
            let br = Some(branch[i]);
            match *el {
                El::R(p, q, r) => {
                    let g = 1.0 / r;
                    add(&mut a, at(p), at(p), g);
                    add(&mut a, at(q), at(q), g);
                    add(&mut a, at(p), at(q), -g);
                    add(&mut a, at(q), at(p), -g);
                }
                El::C(..) => {}
                El::V(p, q, v) => {
                    add(&mut a, at(p), br, 1.0);
                    add(&mut a, at(q), br, -1.0);
                    add(&mut a, br, at(p), 1.0);
                    add(&mut a, br, at(q), -1.0);
                    b[branch[i]] += v;
                }
                El::I(p, q, v) => {
                    if let Some(p) = at(p) {
                        b[p] -= v;
                    }
                    if let Some(q) = at(q) {
                        b[q] += v;
                    }
                }
                El::E(p, q, cp, cn, k) => {
                    add(&mut a, at(p), br, 1.0);
                    add(&mut a, at(q), br, -1.0);
                    add(&mut a, br, at(p), 1.0);
                    add(&mut a, br, at(q), -1.0);
                    add(&mut a, br, at(cp), -k);
                    add(&mut a, br, at(cn), k);
                }
                El::G(p, q, cp, cn, k) => {
                    add(&mut a, at(p), at(cp), k);
                    add(&mut a, at(p), at(cn), -k);
                    add(&mut a, at(q), at(cp), -k);
                    add(&mut a, at(q), at(cn), k);
                }
                El::F(p, q, s, k) => {
                    let sb = Some(branch[s]);
                    add(&mut a, at(p), sb, k);
                    add(&mut a, at(q), sb, -k);
                }
                El::H(p, q, s, k) => {
                    let sb = Some(branch[s]);
                    add(&mut a, at(p), br, 1.0);
                    add(&mut a, at(q), br, -1.0);
                    add(&mut a, br, at(p), 1.0);
                    add(&mut a, br, at(q), -1.0);
                    add(&mut a, br, sb, -k);
                }
            }
        }
        let x = gauss(a, b);
        x[..n].to_vec()
    }
}

/// `a·x = b` by Gaussian elimination with partial pivoting (the first
/// row of largest magnitude) and back substitution.
fn gauss(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Vec<f64> {
    let m = b.len();
    for col in 0..m {
        let mut piv = col;
        for r in col + 1..m {
            if a[r][col].abs() > a[piv][col].abs() {
                piv = r;
            }
        }
        assert!(a[piv][col] != 0.0, "singular at {col}");
        a.swap(col, piv);
        b.swap(col, piv);
        let (top, rest) = a.split_at_mut(col + 1);
        let pivot = &top[col];
        for (k, row) in rest.iter_mut().enumerate() {
            let f = row[col] / pivot[col];
            if f != 0.0 {
                for (x, p) in row[col..].iter_mut().zip(&pivot[col..]) {
                    *x -= f * p;
                }
                b[col + 1 + k] -= f * b[col];
            }
        }
    }
    let mut x = vec![0.0; m];
    for r in (0..m).rev() {
        let mut s = b[r];
        for c in r + 1..m {
            s -= a[r][c] * x[c];
        }
        x[r] = s / a[r][r];
    }
    x
}

fn run(text: &str) -> Vec<Waveforms> {
    run_netlist(text.as_bytes(), &|_, _| None, &Work::default())
        .unwrap_or_else(|e| panic!("{e}\n{text}"))
}

const LINEAR: Kinds = Kinds {
    controlled: true,
    caps: true,
};

/// 200 seeded networks of 2 to 30 nodes with R, V, I, E, G, F and H
/// (and capacitors, open at DC): every node voltage of the operating
/// point within `1e-9·(1 + max |v|)` of the dense solve. Both are
/// direct solves of the same well-conditioned system (gains keep every
/// loop's gain below 1), so they differ only by rounding, far below
/// that.
#[test]
fn random_linear_networks_match_a_dense_solve() {
    for seed in 0..200 {
        let mut g = Lcg::new(seed);
        let net = Network::random(&mut g, LINEAR, 30);
        let text = net.text(".op\n", true);
        let w = &run(&text)[0];
        let want = net.dense_op();
        let max = want.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        for (k, want) in want.iter().enumerate() {
            let got = w.real(&format!("v(n{})", k + 1)).unwrap()[0];
            assert!(
                (got - want).abs() <= 1e-9 * (1.0 + max),
                "seed {seed} v(n{}): {got} against {want}\n{text}",
                k + 1
            );
        }
    }
}

/// Every bit of a run: its scale and every vector's values, real and
/// complex parts apart.
fn bits(w: &[Waveforms]) -> Vec<u64> {
    let mut out = Vec::new();
    for w in w {
        out.extend(w.x.iter().map(|v| v.to_bits()));
        for (_, v) in &w.real {
            out.extend(v.iter().map(|v| v.to_bits()));
        }
        for (_, v) in &w.complex {
            out.extend(v.iter().flat_map(|c| [c.re.to_bits(), c.im.to_bits()]));
        }
    }
    out
}

/// Each of the 200 linear networks' operating point and AC sweep (31
/// frequencies, solved in parallel) gives the same bits on a pool of
/// one thread and of eight.
#[test]
fn random_networks_give_the_same_bits_on_one_thread_and_eight() {
    let pool = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
    };
    let (one, eight) = (pool(1), pool(8));
    for seed in 0..200 {
        let mut g = Lcg::new(seed);
        let net = Network::random(&mut g, LINEAR, 30);
        let text = net.text(".op\n.ac dec 5 1 1meg\n", true);
        let a = one.install(|| run(&text));
        let b = eight.install(|| run(&text));
        assert_eq!(a.len(), 2);
        assert_eq!(bits(&a), bits(&b), "seed {seed}");
    }
}

/// 50 seeded RC networks of 2 to 15 nodes (R, V, I and C, each
/// capacitor starting at a random voltage with `uic`) run for twenty
/// times a bound on their slowest time constant (every resistance
/// times every capacitance, summed) settle to the operating point of
/// the network with its capacitors removed: what is left of the start
/// is below `e^{−20}`, 2e-9 of it. With Gear's formulas, which damp
/// every mode, the last point is within `1e-6·(1 + max |v|)`. The
/// trapezoidal rule hardly damps a mode much faster than its step (its
/// factor per step tends to −1), so what the first steps leave of the
/// fastest modes rings on, alternating about the answer, as in SPICE3,
/// within what the truncation error's bound lets a charge keep
/// (`trtol·reltol`, 7e-3, of it): the last point is within `7e-3·(1 +
/// max |v|)` (the worst of the 50, seed 10, is 2.1e-3; seed 1
/// rings by 3.4e-4 V about −0.12 V with almost no decay).
#[test]
fn random_rc_networks_settle_to_their_operating_points() {
    let kinds = Kinds {
        controlled: false,
        caps: true,
    };
    for seed in 0..50 {
        let mut g = Lcg::new(1000 + seed);
        let net = Network::random(&mut g, kinds, 15);
        let (rs, cs) = net.els.iter().fold((0.0, 0.0), |(r, c), el| match *el {
            El::R(_, _, v) => (r + v, c),
            El::C(_, _, v, _) => (r, c + v),
            _ => (r, c),
        });
        if cs == 0.0 {
            continue;
        }
        let stop = 20.0 * rs * cs;
        let op = run(&net.text(".op\n", false));
        let op = &op[0];
        let max = op.real.iter().fold(0.0f64, |m, (_, v)| m.max(v[0].abs()));
        for (method, tol) in [("gear", 1e-6), ("trap", 7e-3)] {
            let tail = format!(
                ".options method={method}\n.tran {:e} {stop:e} uic\n",
                stop / 50.0
            );
            let tran = run(&net.text(&tail, true));
            for node in 1..=net.n {
                let name = format!("v(n{node})");
                let v = tran[0].real(&name).unwrap();
                let settled = *v.last().unwrap();
                let want = op.real(&name).unwrap()[0];
                assert!(
                    (settled - want).abs() <= tol * (1.0 + max),
                    "seed {seed} {method} {name}: {settled} against {want}"
                );
            }
        }
    }
}
