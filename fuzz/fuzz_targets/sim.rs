//! Testbenches from bytes (ryueda 12.C, design 1144): a testbench file
//! (`sims/t.json`) of a fixed small design, either the bytes themselves
//! or a template whose every choice the bytes make (sources, waves,
//! loads, analyses, probes, measures, caps; values good and bad, nets
//! that are and aren't there; nodes of its own and automatic stops,
//! 22.E), loaded with the design. Loading never
//! fails on what the file holds; the file reads or is a typed refusal;
//! its checks (`bench::judge`, `bench::judge_in`) give the same faults
//! twice, each with its declared details. A testbench they judge clean
//! is flattened, built and run under small caps, and gives the same
//! circuit text and answer (waveforms, measures, findings, files) twice,
//! and on rayon pools of one thread and eight, or the same typed refusal.
//! Any panic is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryu_spice::core::Limits;
use ryueda::id::Id;
use ryueda::project::Project;
use ryueda::sim::{bench, circuit, run};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Small enough that every input runs in milliseconds.
const LIMITS: Limits = Limits {
    time_points: 2_000,
    freq_points: 200,
    sweep_points: 200,
    elements: 200,
};

/// The bytes, read one at a time: zeros once they run out.
struct Bytes<'a>(&'a [u8], usize);

impl Bytes<'_> {
    fn next(&mut self) -> usize {
        let b = self.0.get(self.1).copied().unwrap_or(0);
        self.1 += 1;
        usize::from(b)
    }

    fn rest(&self) -> &[u8] {
        self.0.get(self.1..).unwrap_or_default()
    }
}

fn put(files: &mut BTreeMap<String, Vec<u8>>, path: &str, kind: &str, format: u64, mut v: Value) {
    v["kind"] = json!(kind);
    v["format"] = json!(format);
    files.insert(
        path.to_owned(),
        ryueda::canonical::to_string(&v).into_bytes(),
    );
}

/// The design `d`: VIN through R1 (1 kΩ, a built-in) to OUT, C1 (1 nF,
/// inferred) and D1 (a built-in diode) from OUT to GND, and U1, which has
/// no model (left out), on OUT; and `library/spice/buf.lib`, a model file
/// a testbench may include.
fn design() -> BTreeMap<String, Vec<u8>> {
    let mut f = BTreeMap::new();
    put(
        &mut f,
        "ryueda.json",
        "ryueda.project",
        1,
        json!({"project": "0123456789abcdef0123456789abcdef", "default_unit": "mm"}),
    );
    let pin = |y: u64| json!({"name": "~", "type": "passive", "at": [0, y], "side": "left", "length_nm": 2_540_000});
    put(
        &mut f,
        "library/symbols/two.json",
        "ryueda.symbol",
        1,
        json!({"name": "Two", "units": 1, "pins": {"1": pin(2_540_000), "2": pin(0)}}),
    );
    let two = json!({"id": "two"});
    let builtin = |b: &str| json!({"builtin": b, "pins": ["1", "2"]});
    for (id, prefix, value, sim) in [
        ("r_1k", "R", "1k", Some(builtin("r"))),
        ("c_1n", "C", "1nF", None),
        ("d", "D", "D", Some(builtin("d"))),
        ("u", "U", "U", None),
    ] {
        let mut v = json!({"symbol": two, "prefix": prefix, "value": value});
        if let Some(s) = sim {
            v["sim"] = s;
        }
        put(
            &mut f,
            &format!("library/components/{id}.json"),
            "ryueda.libcomp",
            3,
            v,
        );
    }
    f.insert(
        "library/spice/buf.lib".to_owned(),
        b"* a buffer\n.subckt BUF in out\ne1 out 0 in 0 1\n.ends\n".to_vec(),
    );
    put(
        &mut f,
        "rails/vin.json",
        "ryueda.rail",
        1,
        json!({"name": "VIN", "voltage": "5 V"}),
    );
    put(
        &mut f,
        "rails/gnd.json",
        "ryueda.rail",
        1,
        json!({"name": "GND"}),
    );
    put(
        &mut f,
        "blocks/top/block.json",
        "ryueda.block",
        1,
        json!({"name": "Top"}),
    );
    put(
        &mut f,
        "blocks/top/nets/out.json",
        "ryueda.net",
        1,
        json!({"name": "OUT"}),
    );
    let gnd = json!({"rail": "gnd"});
    for (id, of, refdes, one, two) in [
        ("r1", "r_1k", "R1", json!({"rail": "vin"}), json!("out")),
        ("c1", "c_1n", "C1", json!("out"), gnd.clone()),
        ("d1", "d", "D1", json!("out"), gnd.clone()),
        ("u1", "u", "U1", json!("out"), gnd.clone()),
    ] {
        put(
            &mut f,
            &format!("blocks/top/components/{id}.json"),
            "ryueda.component",
            1,
            json!({"of": {"id": of}, "refdes": refdes, "pins": {"1": one, "2": two}}),
        );
    }
    put(
        &mut f,
        "designs/d.json",
        "ryueda.design",
        1,
        json!({"name": "RC", "root": "top"}),
    );
    f
}

/// Values a template writes, by what they measure, and bad ones.
const VOLTS: [&str; 5] = ["0", "1 V", "5 V", "-1 V", "3.3 V"];
const AMPS: [&str; 3] = ["0", "1 mA", "-10 uA"];
const TIMES: [&str; 6] = ["0", "1 ns", "10 ns", "1 us", "5 us", "1 ms"];
const HERTZ: [&str; 4] = ["10 Hz", "1 kHz", "1 MHz", "100 MHz"];
const OHMS: [&str; 3] = ["1k", "0.1", "1 Meg"];
const FARADS: [&str; 3] = ["1nF", "1 pF", "10 uF"];
const HENRIES: [&str; 2] = ["1uH", "1 mH"];
const BAD_VALUES: [&str; 6] = ["", "x", "1e400", "-0", "1 kHz", "5 V"];
/// Net references: the design's, with and without its prefix; then a pin,
/// a source, and ones that aren't there.
const NETS: [&str; 4] = ["out", "rail:vin", "rail:gnd", "d:out"];
const BAD_NETS: [&str; 4] = ["nope", "top/out", "r1/1", "s0"];
const FRACTIONS: [f64; 8] = [0.1, 0.3, 0.5, 0.7, 0.9, 0.0, 1.5, -1.0];

/// A template's choices, from the bytes: the good ones, or (when the
/// template may be bad, now and then) a bad one. Every rare choice is
/// made on a byte's top residue, so bytes that ran out (zeros) choose
/// the plain one.
struct Choose<'a, 'b> {
    b: &'a mut Bytes<'b>,
    bad: bool,
    /// The testbench's own nodes (22.E): `n0`, `n1`.
    nodes: usize,
}

impl Choose<'_, '_> {
    fn next(&mut self) -> usize {
        self.b.next()
    }

    /// One time in `n`; never once the bytes run out.
    fn sometimes(&mut self, n: usize) -> bool {
        self.next() % n == n - 1
    }

    /// Whether to make a bad choice here: one time in eight, when bad.
    fn wrong(&mut self) -> bool {
        self.bad && self.sometimes(8)
    }

    fn one<'l>(&mut self, good: &[&'l str], bad: &[&'l str]) -> &'l str {
        if !bad.is_empty() && self.wrong() {
            bad[self.next() % bad.len()]
        } else {
            good[self.next() % good.len()]
        }
    }

    /// A value from `good`, or a bad one (sometimes a number, not text).
    fn value(&mut self, good: &[&str]) -> Value {
        if self.wrong() && self.sometimes(2) {
            json!(FRACTIONS[self.next() % FRACTIONS.len()])
        } else {
            json!(self.one(good, &BAD_VALUES))
        }
    }

    /// A design net, a node of the testbench's own now and then (22.E),
    /// or one that isn't there.
    fn net(&mut self) -> Value {
        if self.nodes > 0 && self.sometimes(3) {
            if self.wrong() {
                return json!("node:n9");
            }
            return json!(format!("node:n{}", self.next() % self.nodes));
        }
        json!(self.one(&NETS, &BAD_NETS))
    }

    /// One of `n` IDs `<prefix><k>`, or one that isn't there.
    fn id(&mut self, prefix: &str, n: usize) -> Value {
        if n == 0 || self.wrong() {
            json!(self.one(&["x9"], &["Bad id"]))
        } else {
            json!(format!("{prefix}{}", self.next() % n))
        }
    }

    fn fraction(&mut self) -> Value {
        let n = if self.bad { FRACTIONS.len() } else { 5 };
        json!(FRACTIONS[self.next() % n])
    }
}

/// A testbench whose every choice the bytes make: sources, loads and
/// analyses of the right units, probes of the design's nets, pins and the
/// sources, and measures of every kind on an analysis they read; one
/// time in four it may also be malformed (a bad value, net, ID, kind,
/// parameter or field).
fn template(bytes: &mut Bytes) -> Vec<u8> {
    let bad = bytes.next() % 4 == 3;
    let mut c = Choose {
        b: bytes,
        bad,
        nodes: 0,
    };
    let mut v = json!({
        "name": "T",
        "design": c.one(&["d"], &["nope"]),
        "ground": c.one(&["rail:gnd"], &["out", "nope"]),
    });
    if c.sometimes(8) {
        v["scope"] = json!(c.one(&["top"], &["x1", ""]));
    }
    // Zero to two nodes of its own (22.E).
    if c.sometimes(4) {
        c.nodes = 1 + c.next() % 2;
        let nodes: Vec<Value> = (0..c.nodes).map(|k| json!({"id": format!("n{k}")})).collect();
        v["nodes"] = json!(nodes);
    }
    let sources_n = 1 + c.next() % 2;
    let mut sources = Vec::new();
    for k in 0..sources_n {
        let current = c.sometimes(4);
        let amp: &[&str] = if current { &AMPS } else { &VOLTS };
        let at = if k == 0 && !c.wrong() {
            json!(["rail:vin", "rail:gnd"])
        } else {
            json!([c.net(), c.net()])
        };
        let mut s = json!({
            "id": format!("s{k}"),
            "kind": if c.wrong() { "r" } else if current { "i" } else { "v" },
            "at": at,
        });
        if c.sometimes(2) {
            s["dc"] = c.value(amp);
        }
        if c.sometimes(2) {
            s["ac"] = c.value(amp);
        }
        if c.sometimes(6) {
            s["ac_phase"] = json!(c.next() as f64 - 128.0);
        }
        // Each wave's values in order of their units: amplitude (a),
        // time (t), frequency (f), a bare number (n).
        let n = c.next() % 8;
        let shape = c.next() % 5;
        let mut vals = |units: &str| -> Vec<Value> {
            units
                .chars()
                .take(n)
                .map(|u| match u {
                    'a' => c.value(amp),
                    't' => c.value(&TIMES),
                    'f' => c.value(&HERTZ),
                    _ => c.value(&["0", "1e3", "90"]),
                })
                .collect()
        };
        match shape {
            0 => s["wave"] = json!({"pulse": vals("aattttt")}),
            1 => s["wave"] = json!({"sin": vals("aaftnn")}),
            2 => s["wave"] = json!({"exp": vals("aatttt")}),
            3 => {
                let flat = vals("tatatata");
                let pairs: Vec<Value> = flat
                    .chunks(2)
                    .filter(|p| p.len() == 2)
                    .map(|p| json!(p))
                    .collect();
                s["wave"] = json!({"pwl": pairs});
            }
            _ => {}
        }
        sources.push(s);
    }
    v["sources"] = json!(sources);
    let mut loads = Vec::new();
    for k in 0..c.next() % 3 {
        let (kind, values): (&str, &[&str]) = match c.next() % 3 {
            0 => ("r", &OHMS),
            1 => ("c", &FARADS),
            _ => ("l", &HENRIES),
        };
        loads.push(json!({
            "id": format!("l{k}"),
            "kind": if c.wrong() { "v" } else { kind },
            "at": [c.net(), c.net()],
            "value": c.value(values),
        }));
    }
    v["loads"] = json!(loads);
    if c.sometimes(6) {
        v["models"] = json!([{"file": c.one(&["buf.lib"], &["nope.lib", "lib/x/spice/buf.lib", "../buf.lib"])}]);
    }
    let analyses_n = 1 + c.next() % 3;
    let mut analyses = Vec::new();
    let mut kinds = Vec::new();
    for k in 0..analyses_n {
        let kind = c.one(&["tran", "ac", "op", "dc"], &["noise"]);
        kinds.push(kind);
        let mut a = json!({"id": format!("a{k}"), "kind": kind});
        match kind {
            "dc" => {
                a["source"] = c.id("s", sources_n);
                a["from"] = c.value(&VOLTS);
                a["to"] = c.value(&VOLTS);
                a["step"] = c.value(&["0.5 V", "1 V", "100 mV"]);
            }
            "ac" => {
                a["from"] = c.value(&HERTZ[..2]);
                a["to"] = c.value(&HERTZ[2..]);
                a["points_per_decade"] = json!(1 + c.next() % 20);
            }
            "tran" => {
                // An automatic stop with its max now and then (22.E);
                // a max without it, or none with it, when bad.
                if c.sometimes(4) {
                    a["stop"] = json!("auto");
                    if !c.wrong() {
                        a["max"] = c.value(&TIMES[3..]);
                    }
                } else {
                    a["stop"] = c.value(&TIMES[3..]);
                    if c.wrong() {
                        a["max"] = c.value(&TIMES[3..]);
                    }
                }
                for field in ["step", "start", "max_step"] {
                    if c.sometimes(3) {
                        a[field] = c.value(&TIMES);
                    }
                }
            }
            _ => {}
        }
        if c.wrong() {
            a["points_per_decade"] = json!(c.next());
        }
        analyses.push(a);
    }
    v["analyses"] = json!(analyses);
    let probes_n = 1 + c.next() % 3;
    let mut probes = Vec::new();
    for k in 0..probes_n {
        let mut p = json!({"id": format!("p{k}")});
        match c.next() % 4 {
            0 => p["pin"] = json!(c.one(&["r1/1", "d1/2", "c1/1"], &["u1/1", "c1/9", "x/1"])),
            1 => p["source"] = c.id("s", sources_n),
            _ => p["net"] = c.net(),
        }
        if c.wrong() {
            p["source"] = json!("s0");
        }
        probes.push(p);
    }
    v["probes"] = json!(probes);
    let mut measures = Vec::new();
    for k in 0..c.next() % 4 {
        // A `what`, the analyses it reads, its unit, its parameters.
        let (what, reads, unit, params): (&str, &[&str], &str, &[&str]) = match c.next() % 14 {
            0 => ("value_at", &["op", "dc", "tran"], "V", &["at"]),
            1 => ("min", &["op", "dc", "tran"], "V", &["from", "to"]),
            2 => ("max", &["op", "dc", "tran"], "mV", &["from", "to"]),
            3 => ("average", &["op", "dc", "tran"], "V", &["from", "to"]),
            4 => ("rms", &["op", "dc", "tran"], "V", &["from", "to"]),
            5 => ("rise_time", &["tran"], "ns", &["from", "to", "low", "high"]),
            6 => ("fall_time", &["tran"], "us", &["from", "to", "low", "high"]),
            7 => ("delay", &["tran"], "ns", &["reference", "level", "edge"]),
            8 => ("overshoot", &["tran"], "%", &["from", "to"]),
            9 => ("settling", &["tran"], "us", &["band"]),
            10 => ("gain_at", &["ac"], "dB", &["at", "reference"]),
            11 => ("phase_at", &["ac"], "deg", &["at", "reference"]),
            12 => ("bandwidth_3db", &["ac"], "Hz", &["reference"]),
            _ => ("crossing", &["dc", "ac", "tran"], "us", &["level", "edge"]),
        };
        let fits: Vec<usize> = (0..analyses_n)
            .filter(|i| reads.contains(&kinds[*i]))
            .collect();
        let analysis = match fits.len() {
            0 => c.id("a", analyses_n),
            n => json!(format!("a{}", fits[c.next() % n])),
        };
        let sweep: &[&str] = match fits.first().map(|i| kinds[*i]) {
            Some("ac") => &HERTZ,
            Some("dc") => &VOLTS,
            _ => &TIMES,
        };
        let mut m = json!({
            "id": format!("m{k}"),
            "of": c.id("p", probes_n),
            "what": c.one(&[what], &["nope"]),
            "analysis": analysis,
            "unit": c.one(&[unit], &["furlong", "A", "Hz"]),
        });
        if what == "crossing" && sweep == HERTZ {
            m["unit"] = json!("kHz");
        }
        if c.sometimes(2) {
            let mut limits = serde_json::Map::new();
            for bound in ["min", "max"] {
                if c.sometimes(2) {
                    let x = (c.next() as f64 - 64.0) * 10.0;
                    limits.insert(bound.to_owned(), json!(x));
                }
            }
            if !limits.is_empty() {
                m["limits"] = Value::Object(limits);
            }
        }
        for &field in params {
            let required = matches!(
                (what, field),
                ("delay", "reference")
                    | ("settling", "band")
                    | ("gain_at" | "phase_at", "at")
                    | ("crossing", "level")
            );
            if !required && !c.sometimes(2) {
                continue;
            }
            m[field] = match field {
                "at" | "from" | "to" => c.value(sweep),
                "level" => c.value(&VOLTS),
                "reference" => c.id("p", probes_n),
                "edge" => json!(c.one(&["rise", "fall", "either"], &["up"])),
                _ => c.fraction(),
            };
        }
        if c.wrong() {
            m["band"] = c.fraction();
        }
        measures.push(m);
    }
    v["measures"] = json!(measures);
    if c.sometimes(4) {
        let mut cap = || json!([1_000_000, 2, 10, 100, 0, 1][c.next() % 6]);
        v["limits"] = json!({"time_points": cap(), "freq_points": cap(), "elements": cap()});
    }
    v["kind"] = json!("ryueda.sim");
    v["format"] = json!(if c.wrong() {
        3
    } else if bench::needs_2(&v) {
        2
    } else {
        1
    });
    if c.wrong() {
        v["extra"] = json!(1);
    }
    ryueda::canonical::to_string(&v).into_bytes()
}

fn pools() -> &'static (rayon::ThreadPool, rayon::ThreadPool) {
    static POOLS: OnceLock<(rayon::ThreadPool, rayon::ThreadPool)> = OnceLock::new();
    POOLS.get_or_init(|| {
        let pool = |n| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(n)
                .build()
                .unwrap()
        };
        (pool(1), pool(8))
    })
}

/// The testbench's caps, each at most [`LIMITS`]'.
fn capped(b: &bench::Bench) -> Limits {
    let l = run::limits(b.limits.as_ref());
    Limits {
        time_points: l.time_points.min(LIMITS.time_points),
        freq_points: l.freq_points.min(LIMITS.freq_points),
        sweep_points: l.sweep_points.min(LIMITS.sweep_points),
        elements: l.elements.min(LIMITS.elements),
    }
}

/// Testbench `id` flattened, built and run: its circuit's text and its
/// answer's canonical text, or the refusal's code (its details checked).
fn simulate(p: &Project, id: &Id, b: &bench::Bench) -> Result<(String, String), String> {
    let refused = |e: ryueda::error::Error| {
        ryueda::error::details::check(&e);
        format!("{:?}", e.code)
    };
    let n = ryueda::netlist::flatten(p, &b.design).map_err(refused)?;
    let built = circuit::build(p, &n, id, b).map_err(refused)?;
    // Through the bench, so its automatic stops run (22.E).
    let ran = run::simulate_bench(
        Some(b),
        &built,
        id.as_str(),
        capped(b),
        &ryu_session::job::Job::default(),
    )
    .map_err(refused)?;
    if let Some(f) = &ran.failed {
        ryueda::error::details::check(&f.error);
    }
    for w in &ran.warnings {
        ryueda::error::details::check(&w.error);
    }
    let ask = run::Ask {
        brief: false,
        files: true,
        suggest: false,
    };
    let answer = run::answer(p, id, b, &built, &ran, ask);
    assert!(answer["passed"].is_boolean(), "{answer}");
    Ok((built.text(), ryueda::canonical::to_string(&answer)))
}

fuzz_target!(|data: &[u8]| {
    let mut b = Bytes(data, 0);
    let text = if b.next() % 2 == 0 {
        b.rest().to_vec()
    } else {
        template(&mut b)
    };
    let mut files = design();
    files.insert("sims/t.json".to_owned(), text);
    let p = Project::load_from(
        std::path::Path::new("/fuzz"),
        &files,
        &BTreeMap::new(),
        &ryueda::pin::NoPins,
    )
    .expect("a project whose manifest reads loads");
    let _ = p.faults();
    let id = Id::parse("t", "sim").unwrap();
    let Some(loaded) = p.sims.get(&id) else {
        return;
    };
    let bench = match &loaded.item {
        Ok(bench) => bench,
        Err(e) => {
            ryueda::error::details::check(e);
            return;
        }
    };
    let judged = |b: &bench::Bench| {
        let mut f = bench::judge(b);
        f.extend(bench::judge_in(&p, b));
        f
    };
    let faults = judged(bench);
    assert_eq!(faults, judged(bench), "the checks judge the same twice");
    for f in faults.iter().chain(&loaded.faults) {
        ryueda::error::details::check(&f.error);
    }
    if faults.iter().chain(&loaded.faults).any(|f| f.is_error()) {
        return;
    }
    let (one, eight) = pools();
    let first = one.install(|| simulate(&p, &id, bench));
    assert_eq!(first, one.install(|| simulate(&p, &id, bench)), "twice");
    assert_eq!(
        first,
        eight.install(|| simulate(&p, &id, bench)),
        "one thread and eight"
    );
});
