//! ryueda's connectivity from bytes: a project of blocks with ports,
//! nets, components and instances (cycles, dangling references and
//! unreadable files included), rails and a design, over a small library,
//! loaded, flattened and checked. Loading never fails on what files hold;
//! a design either flattens or is refused with a typed error; ERC's
//! findings and the netlist are the same on one thread and eight. Each
//! of the first two blocks' first sheet is a scene or a typed refusal,
//! its owners whole, the same on one thread and eight (plan 3.B). Any
//! panic is a bug.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ryueda::id::Id;
use ryueda::project::Project;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::OnceLock;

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

const TYPES: [&str; 12] = [
    "input", "output", "bidirectional", "tri_state", "passive", "free", "unspecified",
    "power_in", "power_out", "open_collector", "open_emitter", "no_connect",
];
const DIRECTIONS: [&str; 5] = ["in", "out", "bidirectional", "power", "passive"];
const VOLTAGES: [Option<&str>; 4] = [None, Some("3.3 V"), Some("3300 mV"), Some("5 V")];

fn put(files: &mut BTreeMap<String, Vec<u8>>, path: &str, kind: &str, v: Value) {
    put_at(files, path, kind, v, 1);
}

/// [`put`] at a newer format than 1, for a file holding what only it reads.
fn put_at(files: &mut BTreeMap<String, Vec<u8>>, path: &str, kind: &str, mut v: Value, format: u64) {
    v["kind"] = json!(kind);
    v["format"] = json!(format);
    files.insert(path.to_owned(), ryueda::canonical::to_string(&v).into_bytes());
}

/// As `put`, at the format `conn::format_of` gives (ryueda 16.E's
/// `jumper_state` needs format 3).
fn put_new(files: &mut BTreeMap<String, Vec<u8>>, path: &str, kind: &str, mut v: Value) {
    v["format"] = json!(ryueda::conn::format_of(kind, &v));
    v["kind"] = json!(kind);
    files.insert(path.to_owned(), ryueda::canonical::to_string(&v).into_bytes());
}

/// What a pin or an instance's port connects to in a block of `nets`
/// nets and `ports` ports, by a byte: nothing, a net, a rail, a port,
/// `nc`, or something that isn't there.
fn node(b: &mut Bytes, nets: usize, ports: usize) -> Option<Value> {
    let x = b.next();
    match b.next() % 6 {
        0 => None,
        1 if nets > 0 => Some(json!(format!("n{}", x % nets))),
        2 => Some(json!({"rail": format!("r{}", x % 3)})),
        3 if ports > 0 => Some(json!({"port": format!("p{}", x % ports)})),
        4 => Some(json!("nc")),
        _ => Some(json!("gone")),
    }
}

/// [`fuzz_target`]'s reference check.
fn refs(p: &Project, d: &Id, b: &mut Bytes) {
    use ryueda::refs::Want;
    let mut printed: Vec<String> = Vec::new();
    if let Ok(nl) = ryueda::netlist::flatten(p, d) {
        for o in nl.occurrences.iter().take(8) {
            printed.push(o.reference.clone());
            printed.push(format!("{}/{}", o.block, o.component));
            if let Some(r) = &o.refdes {
                printed.push(r.clone());
            }
            if let Some(pin) = o.pins.first() {
                printed.push(format!("{}/{}", o.reference, pin.number));
            }
        }
        printed.extend(nl.nets.iter().take(8).map(|n| n.id.clone()));
    }
    printed.extend(["rail:r0", "rail/r1", "r2", "x/rail:r0", "lib/self/libcomp/c0", "d:", ":", "/", ""].map(String::from));
    const PREFIXES: [&str; 5] = ["", "d:", "b0/", "rail:", "board:"];
    const WANTS: [Want; 6] = [Want::Component, Want::Pin, Want::Net, Want::Rail, Want::Node, Want::Any];
    for _ in 0..8 {
        if printed.is_empty() {
            break;
        }
        let base = &printed[b.next() % printed.len()];
        let mut text = format!("{}{base}", PREFIXES[b.next() % PREFIXES.len()]);
        if b.next() % 2 == 1 {
            text = text.to_uppercase();
        }
        let want = WANTS[b.next() % WANTS.len()];
        ryueda::refs::begin();
        match ryueda::refs::any(p, &text, want) {
            Ok(c) => {
                let again = ryueda::refs::any(p, &c, want).expect("a reading reads again");
                assert_eq!(again, c, "{text} read as {c}, then as {again}");
            }
            Err(e) => ryueda::error::details::check(&e),
        }
        let _ = ryueda::refs::reads(p, &text);
    }
}

fn project(b: &mut Bytes) -> BTreeMap<String, Vec<u8>> {
    let mut f = BTreeMap::new();
    put(
        &mut f,
        "ryueda.json",
        "ryueda.project",
        json!({"project": "0123456789abcdef0123456789abcdef", "default_unit": "mm"}),
    );
    let pins: serde_json::Map<String, Value> = (1..=8)
        .map(|i| {
            let t = TYPES[b.next() % TYPES.len()];
            (
                i.to_string(),
                json!({"name": format!("P{i}"), "type": t, "at": [0, i * 2_540_000], "side": "left", "length_nm": 2_540_000}),
            )
        })
        .collect();
    put(&mut f, "library/symbols/s.json", "ryueda.symbol", json!({"name": "S", "units": 1, "pins": pins}));
    let pads: serde_json::Map<String, Value> = (1..=8 - b.next() % 3)
        .map(|i| {
            (
                format!("p{i}"),
                json!({"number": i.to_string(), "kind": "smd", "shape": {"type": "rect"}, "at": [i * 1_000_000, 0],
                       "size": [500_000, 500_000], "layers": ["copper.top"]}),
            )
        })
        .collect();
    put(&mut f, "library/footprints/f.json", "ryueda.footprint", json!({"name": "F", "mount": "smd", "pads": pads}));
    let footprints = if b.next() % 4 == 0 { json!([]) } else { json!([{"footprint": {"id": "f"}}]) };
    let mut lc = json!({"symbol": {"id": "s"}, "prefix": "U", "footprints": footprints});
    if b.next() % 3 == 0 {
        // Pin data (ryueda 18.E), sometimes naming a pin the symbol hasn't
        // (9) or a domain pin that isn't a supply (pin_data_faults' cases).
        let pin = format!("{}", 1 + b.next() % 9);
        let domain = format!("{}", 1 + b.next() % 9);
        let v = ["1.8V", "3.3V", "5.5V", "x", ""][b.next() % 5];
        let role = ["reset", "enable", "boot", "analog", "bypass", "reference", "nope"][b.next() % 7];
        lc["pin_data"] = json!({pin: {"domain": domain, "tolerant": v, "vih": v, "role": role}});
    }
    if b.next() % 5 == 0 {
        lc["footprint_only"] = json!(true);
    }
    if b.next() % 4 == 0 {
        let decoupling = ["1x100nF", "2x100nF+1x4.7uF", "lots", "0x1uF"][b.next() % 4];
        lc["parameters"] = json!({"decoupling": decoupling, "voltage_rating": "6.3 V", "max_input_voltage": "3.6 V"});
    }
    // ryueda 16.E: now and then a jumper, of any kind and default, its
    // groups none (every pin one group), drawn, or naming a pin it lacks.
    let jumper = b.next() % 3 == 0;
    if jumper {
        lc["category"] = json!("jumper");
        let mut j = json!({"kind": (["solder", "wire", "header"][b.next() % 3]), "default": (["open", "bridged"][b.next() % 2])});
        match b.next() % 4 {
            0 => {}
            1 => j["groups"] = json!([["1", "2"], ["3", "4"]]),
            2 => j["groups"] = json!([["1", "2", "3"]]),
            _ => j["groups"] = json!([["1", "99"], ["1"]]),
        }
        lc["jumper"] = j;
    }
    // A jumper needs format 7, pin data and footprint-only 5
    // (libcomp::format_of).
    put_at(&mut f, "library/components/c.json", "ryueda.libcomp", lc, if jumper { 7 } else { 5 });
    for r in 0..2 {
        let mut v = json!({"name": format!("R{r}")});
        if let Some(volts) = VOLTAGES[b.next() % VOLTAGES.len()] {
            v["voltage"] = json!(volts);
        }
        put(&mut f, &format!("rails/r{r}.json"), "ryueda.rail", v);
    }
    let blocks = 1 + b.next() % 4;
    let shape: Vec<(usize, usize, usize, usize)> = (0..blocks)
        .map(|_| (b.next() % 4, b.next() % 5, b.next() % 5, b.next() % 3))
        .collect();
    for (k, &(ports, nets, comps, insts)) in shape.iter().enumerate() {
        let dir = format!("blocks/b{k}");
        let ports_v: serde_json::Map<String, Value> = (0..ports)
            .map(|p| {
                let mut v = json!({"name": format!("P{p}"), "direction": DIRECTIONS[b.next() % DIRECTIONS.len()]});
                if let Some(volts) = VOLTAGES[b.next() % VOLTAGES.len()] {
                    v["voltage"] = json!(volts);
                }
                (format!("p{p}"), v)
            })
            .collect();
        put(&mut f, &format!("{dir}/block.json"), "ryueda.block", json!({"name": format!("B{k}"), "ports": ports_v}));
        for n in 0..nets {
            let mut v = json!({"name": format!("N{}", b.next() % 6)});
            if b.next() % 4 == 0 {
                v["pair"] = json!({"with": format!("n{}", b.next() % nets), "polarity": if b.next() % 2 == 0 { "p" } else { "n" }});
            }
            if let Some(volts) = VOLTAGES[b.next() % VOLTAGES.len()] {
                v["voltage"] = json!(volts);
            }
            put(&mut f, &format!("{dir}/nets/n{n}.json"), "ryueda.net", v);
        }
        for c in 0..comps {
            let mut pins = serde_json::Map::new();
            for pin in 1..=8 + b.next() % 2 {
                if let Some(n) = node(b, nets, ports) {
                    pins.insert(pin.to_string(), n);
                }
            }
            let mut v = json!({"of": {"id": "c"}, "pins": pins});
            if b.next() % 5 != 0 {
                v["refdes"] = json!(format!("U{}", b.next() % 4));
            }
            if b.next() % 4 == 0 {
                // Its own jumper state (ryueda 16.E), a jumper's or not.
                v["jumper_state"] = json!(["open", "bridged"][b.next() % 2]);
            }
            put_new(&mut f, &format!("{dir}/components/u{c}.json"), "ryueda.component", v);
        }
        for i in 0..insts {
            let child = b.next() % blocks;
            let mut map = serde_json::Map::new();
            for p in 0..shape[child].0 {
                if let Some(n) = node(b, nets, ports) {
                    map.insert(format!("p{p}"), n);
                }
            }
            let mut v = json!({"of": format!("b{child}"), "ports": map});
            match b.next() % 3 {
                0 => v["refdes"] = json!({"rule": "suffix", "value": format!("_{i}")}),
                1 => v["refdes"] = json!({"rule": "offset", "value": 100 * (i + 1)}),
                _ => {}
            }
            put(&mut f, &format!("{dir}/instances/i{i}.json"), "ryueda.instance", v);
        }
    }
    put(&mut f, "designs/d.json", "ryueda.design", json!({"name": "D", "root": "b0"}));
    // Now and then a file holds what remains instead.
    if b.next() % 8 == 0 && !b.rest().is_empty() {
        let at = b.next() % f.len();
        let path = f.keys().nth(at).cloned().expect("in range");
        if path != "ryueda.json" {
            f.insert(path, b.rest().to_vec());
        }
    }
    f
}

fn pools() -> &'static (rayon::ThreadPool, rayon::ThreadPool) {
    static POOLS: OnceLock<(rayon::ThreadPool, rayon::ThreadPool)> = OnceLock::new();
    POOLS.get_or_init(|| {
        let pool = |n| rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap();
        (pool(1), pool(8))
    })
}

fuzz_target!(|data: &[u8]| {
    let mut b = Bytes(data, 0);
    let files = project(&mut b);
    let p = Project::load_from(
        std::path::Path::new("/fuzz"),
        &files,
        &BTreeMap::new(),
        &ryueda::pin::NoPins,
    )
        .expect("a project whose manifest reads loads");
    let _ = p.faults();
    let d = Id::parse("d", "design").unwrap();
    let (one, eight) = pools();
    let run = |pool: &rayon::ThreadPool| {
        pool.install(|| {
            ryueda::netlist::flatten(&p, &d).map(|n| {
                let found = ryueda::erc::check_netlist(&p, &n);
                (n.to_json(), found)
            })
        })
    };
    match (run(one), run(eight)) {
        (Ok(a), Ok(b)) => assert_eq!(a, b, "one thread and eight differ"),
        (Err(a), Err(b)) => {
            ryueda::error::details::check(&a);
            ryueda::error::details::check(&b);
            assert_eq!(a.code, b.code)
        }
        (a, b) => panic!("one thread and eight disagree: {:?} vs {:?}", a.is_ok(), b.is_ok()),
    }
    let _ = ryueda::erc::erc(&p, None);
    // References in every printed form (ryueda 15.D): what the netlist
    // prints, its components by block reference, rails, with prefixes
    // and case drawn from the bytes, read by `refs::any` as each kind; a
    // reading or a typed refusal, never a panic, and a reading reads as
    // itself again.
    refs(&p, &d, &mut b);
    // Each block's first sheet as a window draws it (plan 3.B): a scene
    // or a typed refusal, every item's owner one of its owners, the same
    // on one thread and eight.
    for block in p.conn.blocks.keys().take(2) {
        let ask = ryueda::scene::Ask {
            block: Some(block.to_string()),
            ..ryueda::scene::Ask::default()
        };
        let draw = |pool: &rayon::ThreadPool| pool.install(|| ryueda::scene::scene(&p, &ask));
        match (draw(one), draw(eight)) {
            (Ok(a), Ok(b)) => {
                assert_eq!(a, b, "one thread and eight draw differently");
                let v: Value = serde_json::from_str(&a).expect("a scene is JSON");
                let owners = v["owners"].as_array().expect("owners").len() as u64;
                for it in v["items"].as_array().expect("items") {
                    assert!(it["owner"].as_u64().is_none_or(|i| i < owners), "{it}");
                }
            }
            (Err(a), Err(b)) => {
                ryueda::error::details::check(&a);
                ryueda::error::details::check(&b);
                assert_eq!(a.code, b.code)
            }
            (a, b) => panic!("one thread and eight disagree: {:?} vs {:?}", a.is_ok(), b.is_ok()),
        }
    }
    // A compare of the first block against a second project (plan 13.A):
    // the same files with the first component's file dropped, so
    // something differs. A scene or a typed refusal, its ghosts on owners
    // it names, the same on one thread and eight.
    if let Some(block) = p.conn.blocks.keys().next() {
        let mut other = files.clone();
        if let Some(k) = other.keys().find(|k| k.contains("/components/")).cloned() {
            other.remove(&k);
        }
        if let Ok(then) = Project::load_from(
            std::path::Path::new("/fuzz"),
            &other,
            &BTreeMap::new(),
            &ryueda::pin::NoPins,
        ) {
            let laid = ryueda::compare::lay_then(&then, block, None);
            let ask = ryueda::scene::Ask {
                block: Some(block.to_string()),
                ..ryueda::scene::Ask::default()
            };
            let against = ryueda::scene::Against {
                rev: "fuzz",
                commit: "0000000000000000000000000000000000000000",
                then: &then,
                laid: &laid,
            };
            let draw = |pool: &rayon::ThreadPool| {
                pool.install(|| ryueda::scene::scene_with(&p, &ask, Some(&against), None))
            };
            match (draw(one), draw(eight)) {
                (Ok(a), Ok(b)) => {
                    assert_eq!(a, b, "one thread and eight compare differently");
                    let v: Value = serde_json::from_str(&a).expect("a compare scene is JSON");
                    assert!(v["against"].is_object() && v["ghosts"].is_array(), "{v}");
                    for g in v["ghosts"].as_array().unwrap() {
                        assert!(g["ref"].is_string(), "{g}");
                    }
                }
                (Err(a), Err(b)) => {
                    ryueda::error::details::check(&a);
                    ryueda::error::details::check(&b);
                    assert_eq!(a.code, b.code)
                }
                (a, b) => panic!("one thread and eight disagree: {:?} vs {:?}", a.is_ok(), b.is_ok()),
            }
        }
    }
});
