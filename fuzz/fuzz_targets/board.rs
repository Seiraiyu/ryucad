#![no_main]

use libfuzzer_sys::fuzz_target;
use ryueda::project::Project;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::OnceLock;

struct Bytes<'a>(&'a [u8], usize);

impl Bytes<'_> {
    fn next(&mut self) -> usize {
        let b = self.0.get(self.1).copied().unwrap_or(0);
        self.1 += 1;
        usize::from(b)
    }

    /// A coordinate: mostly within 40 mm on a 0.1 mm grid, sometimes far.
    fn coord(&mut self) -> i64 {
        match self.next() % 16 {
            0 => 1 << 41,
            1 => -(self.next() as i64) * 1_000_000_000,
            _ => (self.next() as i64 % 400) * 100_000,
        }
    }

    /// A length: mostly 0.1-2.5 mm, sometimes zero or negative.
    fn length(&mut self) -> i64 {
        match self.next() % 12 {
            0 => 0,
            1 => -100_000,
            _ => (1 + self.next() as i64 % 25) * 100_000,
        }
    }
}

fn put(files: &mut BTreeMap<String, Vec<u8>>, path: &str, kind: &str, mut v: Value) {
    v["format"] = json!(ryueda::conn::format_of(kind, &v));
    v["kind"] = json!(kind);
    files.insert(path.to_owned(), ryueda::canonical::to_string(&v).into_bytes());
}

/// The design: four 0402 resistors in a chain from rail VIN to GND.
fn design() -> BTreeMap<String, Vec<u8>> {
    let mut f = BTreeMap::new();
    put(&mut f, "ryueda.json", "ryueda.project", json!({"project": "0123456789abcdef0123456789abcdef", "default_unit": "mm"}));
    put(&mut f, "library/symbols/r.json", "ryueda.symbol", json!({"name": "R", "units": 1, "pins": {
        "1": {"name": "~", "type": "passive", "at": [0, 3_810_000], "side": "down", "length_nm": 1_270_000},
        "2": {"name": "~", "type": "passive", "at": [0, -3_810_000], "side": "up", "length_nm": 1_270_000}}}));
    let pad = |n: &str, x: i64| json!({"number": n, "kind": "smd", "shape": {"type": "rect"}, "at": [x, 0],
        "size": [560_000, 620_000], "layers": ["copper.top", "mask.top", "paste.top"]});
    put(&mut f, "library/footprints/r_0402.json", "ryueda.footprint", json!({"name": "R_0402", "mount": "smd",
        "pads": {"p1": pad("1", -480_000), "p2": pad("2", 480_000)},
        "graphics": {"g1": {"layer": "courtyard.top", "type": "rect", "start": [-1_000_000, 500_000], "end": [1_000_000, -500_000], "width_nm": 50_000}}}));
    put(&mut f, "library/components/r.json", "ryueda.libcomp", json!({"symbol": {"id": "r"}, "prefix": "R", "value": "1k",
        "footprints": [{"footprint": {"id": "r_0402"}}]}));
    put(&mut f, "rails/vin.json", "ryueda.rail", json!({"name": "VIN"}));
    put(&mut f, "rails/gnd.json", "ryueda.rail", json!({"name": "GND"}));
    put(&mut f, "blocks/top/block.json", "ryueda.block", json!({"name": "Top"}));
    for i in 0..4 {
        let one = if i == 0 { json!({"rail": "vin"}) } else { json!(format!("n{i}")) };
        let two = if i == 3 { json!({"rail": "gnd"}) } else { json!(format!("n{}", i + 1)) };
        put(&mut f, &format!("blocks/top/components/r{i}.json"), "ryueda.component",
            json!({"of": {"id": "r"}, "refdes": format!("R{}", i + 1), "pins": {"1": one, "2": two}}));
        if i > 0 {
            // N1 is a power net (ryueda 7.B): its class's rules apply.
            let mut net = json!({"name": format!("N{i}")});
            if i == 1 {
                net["class"] = json!("power");
            }
            put(&mut f, &format!("blocks/top/nets/n{i}.json"), "ryueda.net", net);
        }
    }
    put(&mut f, "designs/d.json", "ryueda.design", json!({"name": "D", "root": "top"}));
    put(&mut f, "classes/power.json", "ryueda.class", json!({"name": "Power"}));
    f
}

fn load(files: &BTreeMap<String, Vec<u8>>) -> Project {
    Project::load_from(std::path::Path::new("/fuzz"), files, &BTreeMap::new(), &ryueda::pin::NoPins)
        .expect("a project whose manifest reads loads")
}

fn pools() -> &'static (rayon::ThreadPool, rayon::ThreadPool) {
    static POOLS: OnceLock<(rayon::ThreadPool, rayon::ThreadPool)> = OnceLock::new();
    POOLS.get_or_init(|| {
        let pool = |n| rayon::ThreadPoolBuilder::new().num_threads(n).build().unwrap();
        (pool(1), pool(8))
    })
}

fn nets() -> &'static Vec<String> {
    static NETS: OnceLock<Vec<String>> = OnceLock::new();
    NETS.get_or_init(|| {
        let p = load(&design());
        let d = ryueda::id::Id::parse("d", "design").unwrap();
        let mut v: Vec<String> = ryueda::board::occ::occurrences(&p, &d).unwrap().1
            .iter().flat_map(|o| o.nets.values().cloned()).collect();
        v.sort();
        v.dedup();
        v.push("gone".into());
        v
    })
}

/// ryueda 16.G: a channel file with a drive and limits drawn from the
/// bytes (on a reader of its own, so the board's draws read as they
/// did): `Channel::check` judges it, never panics, and a channel that
/// reads writes and reads back the same.
fn channel(data: &[u8]) {
    use ryueda::si::channel::{Channel, FORMAT, KIND};
    let mut b = Bytes(data, data.len() / 2);
    const OHMS: [&str; 5] = ["25 ohm", "0 ohm", "-5 ohm", "4k7", "fast"];
    const TIMES: [&str; 5] = ["500 ps", "0 s", "1 ns", "-1 ps", "x"];
    const VOLTS: [&str; 5] = ["3.3 V", "0 V", "-1 V", "1.8", "5 A"];
    let mut c = json!({"from": {"pads": ["R1/1"]}, "to": {"pads": ["R4/2"]}});
    if b.next() % 4 == 0 {
        c["pair"] = json!("N1");
    } else {
        c["net"] = json!("N1");
    }
    if b.next() % 4 != 0 {
        let mut d = json!({"impedance": OHMS[b.next() % 5], "rise": TIMES[b.next() % 5], "swing": VOLTS[b.next() % 5]});
        if b.next() % 2 == 0 {
            d["low"] = json!(VOLTS[b.next() % 5]);
        }
        c["drive"] = d;
    }
    if b.next() % 4 == 0 {
        c["from"]["termination"] = json!(OHMS[b.next() % 5]);
    }
    let mut l = json!({});
    for key in ["overshoot_max_ppm", "undershoot_max_ppm", "top_min_ppm", "base_max_ppm"] {
        if b.next() % 2 == 0 {
            l[key] = json!((b.next() as i64 - 8) * 1_000_000);
        }
    }
    if b.next() % 2 == 0 {
        l["flight_max"] = json!(TIMES[b.next() % 5]);
    }
    if b.next() % 2 == 0 {
        l["slope_min_v_per_ns"] = json!(["1.5", "0", "-1", "1e3", "x"][b.next() % 5]);
    }
    c["limits"] = l;
    let Ok(ch) = serde_json::from_value::<Channel>(c) else {
        return;
    };
    let faults = ch.check();
    assert!(faults.iter().all(|f| f.error.details.get("pointer").is_some()), "{faults:?}");
    if faults.is_empty() {
        assert!(ch.drive.is_some() || ch.limits.driven().is_empty());
        assert!(ch.drive.as_ref().is_none_or(|d| d.read().is_some()));
    }
    let text = ryueda::doc::to_string(&ch, KIND, FORMAT);
    let back: Channel = ryueda::doc::read(text.as_bytes(), "c.json", KIND, FORMAT).expect("a channel written reads");
    assert_eq!(back, ch);
}

fuzz_target!(|data: &[u8]| {
    channel(data);
    let mut b = Bytes(data, 0);
    let mut files = design();
    let (w, h) = (b.length().abs().max(1) * 20, b.length().abs().max(1) * 20);
    let outline = if b.next() % 8 == 0 {
        json!({"start": [0, 0], "edges": [{"type": "line", "to": [w, h]}, {"type": "line", "to": [w, 0]},
            {"type": "line", "to": [0, h]}, {"type": "line", "to": [0, 0]}]})
    } else {
        json!({"start": [0, 0], "edges": [{"type": "line", "to": [w, 0]}, {"type": "line", "to": [w, h]},
            {"type": "line", "to": [0, h]}, {"type": "line", "to": [0, 0]}]})
    };
    let mut board = json!({"name": "F", "design": "d", "preset": "jlc-2l", "outline": outline});
    // 2, 4 or 6 copper layers (ryueda 7.A), now and then a 32-layer one.
    let layers = [2usize, 4, 6, 32][b.next() % 4];
    if layers > 2 {
        let st = ryueda::board::stackup::even(&ryueda::board::preset::JLC_2L, layers.min(6)).unwrap();
        board["stackup"] = if layers == 32 {
            let cu = json!({"kind": "copper", "thickness_nm": 10_000});
            let mut l = vec![cu.clone()];
            for _ in 1..32 {
                l.push(json!({"kind": "dielectric", "thickness_nm": 40_000}));
                l.push(cu.clone());
            }
            json!({"layers": l})
        } else {
            serde_json::to_value(st).unwrap()
        };
    }
    put(&mut files, "boards/f/board.json", "ryueda.board", board);
    // Now and then the resistors cut the board (ryueda 9.A): a closed
    // edge rect or circle, or a line that doesn't close, anywhere.
    if b.next() % 4 == 0 {
        let g = match b.next() % 3 {
            0 => json!({"layer": "edge", "type": "rect", "start": [b.coord(), b.coord()], "end": [b.coord(), b.coord()], "width_nm": 50_000}),
            1 => json!({"layer": "edge", "type": "circle", "center": [b.coord(), b.coord()], "radius_nm": b.length(), "width_nm": 50_000}),
            _ => json!({"layer": "edge", "type": "line", "start": [b.coord(), b.coord()], "end": [b.coord(), b.coord()], "width_nm": 50_000}),
        };
        let path = "library/footprints/r_0402.json";
        let mut f: Value = serde_json::from_slice(&files[path]).unwrap();
        f["graphics"]["e1"] = g;
        put(&mut files, path, "ryueda.footprint", f);
    }
    // Any name `CopperLayer::parse` takes, the board's or not.
    const LAYERS: [&str; 8] = ["top", "bottom", "in1", "in2", "in3", "in4", "in7", "in30"];
    for i in 0..5 {
        if b.next() % 4 != 0 {
            // Now and then at the ends of the range (7.F's review, round 3).
            let rot = match b.next() % 8 {
                0 => i64::MIN,
                1 => i64::MAX,
                2..=4 => (b.next() as i64 % 4) * 90_000,
                _ => b.next() as i64 * 1_409,
            };
            let mut pl = json!({"at": [b.coord(), b.coord()], "rotation_mdeg": rot});
            if b.next() % 3 == 0 {
                pl["side"] = json!("bottom");
            }
            // Placement intent (ryueda 7.C): constraints, a group, field places.
            let mut cs = Vec::new();
            for _ in 0..b.next() % 3 {
                cs.push(match b.next() % 4 {
                    0 => json!({"near": format!("f:R{}/{}", b.next() % 6, 1 + b.next() % 2), "within_nm": b.length()}),
                    1 => json!({"near": format!("R{}", b.next() % 6), "within_nm": b.length()}),
                    2 => {
                        let e = ["left", "right", "top", "bottom", "any"][b.next() % 5];
                        json!({"edge": e, "within_nm": b.length()})
                    },
                    _ => {
                        let side = ["top", "bottom"][b.next() % 2];
                        json!({"side": side})
                    },
                });
            }
            if !cs.is_empty() {
                pl["constraints"] = json!(cs);
            }
            if b.next() % 4 == 0 {
                let g = ["g", "", "a/b", "power"][b.next() % 4];
                pl["group"] = json!(g);
            }
            if b.next() % 4 == 0 {
                pl["fields"] = json!({"reference": {"at": [b.coord(), b.coord()], "rotation_mdeg": b.next() as i64 * 1_000,
                    "hidden": b.next() % 2 == 0, "size_nm": [b.length(), b.length()]}});
            }
            put(&mut files, &format!("boards/f/placements/r{i}.json"), "ryueda.placement", pl);
        }
    }
    let nets = nets();
    for i in 0..b.next() % 8 {
        let n = b.next() % (b.next() % 6 + 2);
        let points: Vec<Value> = (0..n).map(|_| json!([b.coord(), b.coord()])).collect();
        put(&mut files, &format!("boards/f/tracks/t{i}.json"), "ryueda.track", json!({
            "net": nets[b.next() % nets.len()], "layer": LAYERS[b.next() % LAYERS.len()],
            "width_nm": b.length(), "points": points}));
    }
    for i in 0..b.next() % 4 {
        let mut via = json!({
            "net": nets[b.next() % nets.len()], "at": [b.coord(), b.coord()], "drill_nm": b.length(), "diameter_nm": b.length()});
        // A span: through, or from and to any layer, either way round.
        for end in ["from", "to"] {
            let k = b.next() % (LAYERS.len() + 2);
            if k < LAYERS.len() {
                via[end] = json!(LAYERS[k]);
            }
        }
        put(&mut files, &format!("boards/f/vias/v{i}.json"), "ryueda.via", via);
    }
    for i in 0..b.next() % 3 {
        put(&mut files, &format!("boards/f/holes/h{i}.json"), "ryueda.hole", json!({"at": [b.coord(), b.coord()], "drill_nm": b.length()}));
    }
    // The board's rules (ryueda 7.B): none, or defaults drawn around the
    // preset's floor (under it too), a class that exists and one that
    // doesn't, and up to two waivers with drawn IDs and limits.
    if b.next() % 3 != 0 {
        let around = |b: &mut Bytes| 100_000 + (b.next() as i64 - 128) * 1_000;
        let mut rules = json!({"defaults": {}});
        for key in ["clearance_nm", "track_width_nm", "edge_clearance_nm", "hole_clearance_nm"] {
            if b.next() % 2 == 0 {
                rules["defaults"][key] = json!(around(&mut b));
            }
        }
        if b.next() % 2 == 0 {
            rules["classes"]["power"] = json!({"track_width_nm": around(&mut b), "clearance_nm": around(&mut b)});
        }
        if b.next() % 4 == 0 {
            rules["classes"]["ghost"] = json!({"clearance_nm": around(&mut b)});
        }
        const CODES: [&str; 4] = ["drc_clearance", "drc_track_width", "net_short", "net_open"];
        for _ in 0..b.next() % 3 {
            let id = format!("{:016x}", (b.next() as u64) << 8 | b.next() as u64);
            let mut w = json!({"code": CODES[b.next() % CODES.len()], "refs": ["f:R1/1"], "reason": "fuzz", "by": "fuzz"});
            if b.next() % 2 == 0 {
                w["limit"] = json!(around(&mut b));
            }
            rules["waivers"][id] = w;
        }
        // Scoped rules, the spacing keys and severities (ryueda 16.A):
        // drawn after 7.B's, so older inputs read as they did.
        const KINDS: [&str; 7] = ["track", "via", "smd_pad", "th_pad", "pad", "pour", "graphic"];
        const SPACING: [&str; 6] = ["graphic", "pour", "smd_pad", "th_pad", "track", "via"];
        const SAME: [&str; 7] = ["smd_pad/smd_pad", "smd_pad/track", "smd_pad/via", "th_pad/via", "track/via", "via/via", "pour/via"];
        let query = |b: &mut Bytes| -> Value {
            let leaf = |b: &mut Bytes| match b.next() % 6 {
                0 => { let n = ["N1", "N2", "GND", "*"][b.next() % 4]; json!({"net": n}) },
                1 => { let c = ["power", "ghost"][b.next() % 2]; json!({"class": c}) },
                2 => { let k = KINDS[b.next() % KINDS.len()]; json!({"kind": k}) },
                3 => { let l = ["top", "in7"][b.next() % 2]; json!({"layer": [l]}) },
                4 => { let p = ["R1", "R*", "U?"][b.next() % 3]; json!({"part": p}) },
                _ => json!({"everything": true}),
            };
            match b.next() % 5 {
                0 => json!({"not": leaf(b)}),
                1 => json!({"all": [leaf(b), leaf(b)]}),
                2 => json!({"any": [leaf(b), leaf(b)]}),
                _ => leaf(b),
            }
        };
        for i in 0..b.next() % 4 {
            let mut set = json!({});
            if b.next() % 2 == 0 {
                set["clearance_nm"] = json!(around(&mut b));
            }
            if b.next() % 2 == 0 {
                let (x, y) = (SPACING[b.next() % 6], SPACING[b.next() % 6]);
                set["clearance_by"][format!("{x}/{y}")] = json!(around(&mut b));
            }
            if b.next() % 2 == 0 {
                set["same_net"][SAME[b.next() % SAME.len()]] = json!(around(&mut b));
            }
            if b.next() % 3 == 0 {
                set["via_in_pad"] = json!(VIP[b.next() % 3]);
            }
            // ryueda 16.B: openings and silk.
            if b.next() % 3 == 0 {
                set["mask"] = json!({"expansion_nm": around(&mut b) - 50_000, "none": b.next() % 5 == 0});
            }
            if b.next() % 3 == 0 {
                set["paste"] = json!({"margin_nm": around(&mut b) - 50_000, "ratio_ppm": (b.next() as i64 - 128) * 4_000, "none": b.next() % 5 == 0});
            }
            if b.next() % 3 == 0 {
                set["via_mask"] = json!(["tented", "untented", "plugged", "filled", "open"][b.next() % 5]);
            }
            if b.next() % 3 == 0 {
                set["mask_sliver_min_nm"] = json!(around(&mut b));
            }
            if b.next() % 3 == 0 {
                let k = ["silk_to_mask_nm", "silk_to_via_nm", "silk_to_silk_nm", "silk_to_edge_nm"][b.next() % 4];
                set[k] = json!(around(&mut b) - 100_000);
            }
            if b.next() % 4 == 0 {
                set["silk_text"] = json!({"height_min_nm": around(&mut b), "stroke_min_nm": around(&mut b)});
            }
            if b.next() % 4 == 0 {
                set["designator_orientation"] = json!(["two", "four", "any", "eight"][b.next() % 4]);
            }
            let (priority, scope) = (b.next() as i64 - 8, query(&mut b));
            let mut r = json!({"priority": priority, "scope": scope, "set": set});
            if b.next() % 4 == 0 {
                r["scope2"] = query(&mut b);
            }
            rules["scoped"][format!("s{i}")] = r;
        }
        if b.next() % 3 == 0 {
            if b.next() % 2 == 0 {
                rules["defaults"]["clearance_by"]["smd_pad/via"] = json!(around(&mut b));
            }
            if b.next() % 2 == 0 {
                rules["defaults"]["same_net"]["smd_pad/via"] = json!(around(&mut b));
            }
            if b.next() % 2 == 0 {
                rules["defaults"]["via_in_pad"] = json!(VIP[b.next() % 3]);
            }
        }
        const VIP: [&str; 3] = ["forbidden", "filled", "allowed"];
        const SEVERE: [&str; 7] = [
            "silk_overlap",
            "silk_ref_overlap",
            "silk_over_pad",
            "designator_unreadable",
            "net_short",
            "drc_keepout",
            "drc_same_net_spacing",
        ];
        for _ in 0..b.next() % 3 {
            let code = SEVERE[b.next() % SEVERE.len()];
            rules["severity"][code] = json!(["error", "warning", "off", "loud"][b.next() % 4]);
        }
        // ryueda 16.C: connections, planes and return paths, at the
        // board's level, a class's and a scoped rule's on planes; drawn
        // last, so older inputs read as they did.
        let connect = |b: &mut Bytes| -> Value {
            let mut c = json!({});
            if b.next() % 2 == 0 {
                c["style"] = json!(["thermal", "solid", "none"][b.next() % 3]);
            }
            if b.next() % 2 == 0 {
                c["spokes"] = json!(1 + b.next() % 5);
            }
            if b.next() % 2 == 0 {
                c["spoke_nm"] = json!((b.next() as i64) * 4_000);
            }
            if b.next() % 2 == 0 {
                c["gap_nm"] = json!((b.next() as i64) * 4_000);
            }
            if b.next() % 2 == 0 {
                c["angle"] = json!([0, 45, 30][b.next() % 3]);
            }
            c
        };
        let planes = |b: &mut Bytes, set: &mut Value| {
            if b.next() % 2 == 0 {
                set["connect"] = connect(b);
            }
            if b.next() % 3 == 0 {
                set["plane_clearance_nm"] = json!((b.next() as i64) * 8_000);
            }
            if b.next() % 3 == 0 {
                set["plane_neck_min_nm"] = json!((b.next() as i64) * 8_000);
            }
            if b.next() % 3 == 0 {
                set["return_path"] = json!(["error", "warning", "off", "loud"][b.next() % 4]);
            }
        };
        if b.next() % 2 == 0 {
            let mut set = rules["defaults"].take();
            planes(&mut b, &mut set);
            if b.next() % 3 == 0 {
                set["return_stitch_max_nm"] = json!((b.next() as i64) * 16_000);
            }
            rules["defaults"] = set;
        }
        if b.next() % 3 == 0 {
            let mut set = rules["classes"]["power"].take();
            if set.is_null() {
                set = json!({});
            }
            planes(&mut b, &mut set);
            rules["classes"]["power"] = set;
        }
        if b.next() % 3 == 0 {
            let mut set = json!({});
            planes(&mut b, &mut set);
            let scope = if b.next() % 2 == 0 {
                json!({"kind": "plane"})
            } else {
                json!({"all": [{"kind": "pad"}, {"net": "GND"}]})
            };
            rules["scoped"]["planes"] = json!({"priority": b.next() as i64, "scope": scope, "set": set});
        }
        // ryueda 16.D's copper and SMT pad keys, drawn after 16.C's so
        // older inputs read as they did: on the defaults, and on a scoped
        // rule by smd pads.
        let copper = |b: &mut Bytes, set: &mut Value| {
            for key in ["acute_angle_min_mdeg", "copper_sliver_min_nm", "smd_to_corner_nm", "smd_to_plane_max_nm"] {
                if b.next() % 3 == 0 {
                    set[key] = json!((b.next() as i64 - 32) * 4_000);
                }
            }
            if b.next() % 3 == 0 {
                // A layer the board lacks (in7), and a pair of one layer.
                const PAIR_LAYERS: [&str; 5] = ["top", "in1", "in2", "bottom", "in7"];
                let pairs: Vec<[&str; 2]> = (0..b.next() % 4)
                    .map(|_| [PAIR_LAYERS[b.next() % 5], PAIR_LAYERS[b.next() % 5]])
                    .collect();
                set["layer_pairs"] = json!(pairs);
            }
            if b.next() % 3 == 0 {
                for kind in ["track", "via", "pad", "pour", "hole", "silk"] {
                    if b.next() % 2 == 0 {
                        set["edge_clearance_by"][kind] = json!((b.next() as i64 - 32) * 8_000);
                    }
                }
            }
            if b.next() % 3 == 0 {
                set["smd_neck"] = json!({"width_max_ppm": (b.next() as i64) * 8_000});
            }
            if b.next() % 3 == 0 {
                let sides = ["any", "ends", "sides", "diagonal"][b.next() % 4];
                let corners = ["allow", "forbid"][b.next() % 2];
                let angle = ["any", "axis"][b.next() % 2];
                set["smd_entry"] = json!({"sides": sides, "corners": corners, "angle": angle});
            }
            if b.next() % 3 == 0 {
                set["neck"] = json!({"width_min_nm": (b.next() as i64) * 2_000, "length_max_nm": (b.next() as i64) * 8_000});
            }
        };
        if b.next() % 2 == 0 {
            let mut set = rules["defaults"].take();
            if set.is_null() {
                set = json!({});
            }
            copper(&mut b, &mut set);
            rules["defaults"] = set;
        }
        if b.next() % 3 == 0 {
            let mut set = json!({});
            copper(&mut b, &mut set);
            rules["scoped"]["copper"] = json!({"priority": b.next() as i64, "scope": {"kind": "smd_pad"}, "set": set});
        }
        // ryueda 16.E's placement keys, drawn after 16.D's: part classes,
        // spacing (0 to 2 mm, negative now and then), orientations (the
        // quarter turns, an odd angle or "any"), polarised_same, sides and
        // under_parts, on the defaults and on a rule scoped by part.
        if b.next() % 3 == 0 {
            const QUERIES: [&str; 4] = ["R*", "R1", "U?", "*"];
            for c in ["small", "big"] {
                if b.next() % 2 == 0 {
                    let q = if b.next() % 3 == 0 {
                        json!({"footprint": (["r_0402", "nope"][b.next() % 2])})
                    } else {
                        json!({"part": QUERIES[b.next() % 4]})
                    };
                    rules["part_classes"][c] = q;
                }
            }
        }
        let placement = |b: &mut Bytes, set: &mut Value| {
            if b.next() % 3 == 0 {
                let mm = |b: &mut Bytes| (b.next() as i64 % 21) * 100_000 - if b.next() % 9 == 0 { 300_000 } else { 0 };
                let mut sp = json!({"side_nm": mm(b), "end_nm": mm(b), "side_end_nm": mm(b)});
                if b.next() % 3 == 0 {
                    sp["vertical_nm"] = json!(mm(b));
                }
                set["component_spacing"] = sp;
            }
            if b.next() % 3 == 0 {
                set["orientations"] = if b.next() % 4 == 0 {
                    json!("any")
                } else {
                    const TURNS: [i64; 6] = [0, 90_000, 180_000, 270_000, 45_000, 400_000];
                    json!((0..b.next() % 4).map(|_| TURNS[b.next() % 6]).collect::<Vec<_>>())
                };
            }
            if b.next() % 4 == 0 {
                set["polarised_same"] = json!(b.next() % 2 == 0);
            }
            if b.next() % 3 == 0 {
                set["sides"] = json!((0..b.next() % 3).map(|_| ["top", "bottom"][b.next() % 2]).collect::<Vec<_>>());
            }
            if b.next() % 3 == 0 {
                set["under_parts"] = json!(["allow", "warn", "forbid"][b.next() % 3]);
            }
        };
        if b.next() % 2 == 0 {
            let mut set = rules["defaults"].take();
            if set.is_null() {
                set = json!({});
            }
            placement(&mut b, &mut set);
            rules["defaults"] = set;
        }
        if b.next() % 3 == 0 {
            let mut set = json!({});
            placement(&mut b, &mut set);
            let scope = match b.next() % 3 {
                0 => json!({"part": (["R1", "R*", "U?"][b.next() % 3])}),
                1 => json!({"part_class": (["small", "ghost"][b.next() % 2])}),
                _ => json!({"kind": "placement"}),
            };
            rules["scoped"]["placing"] = json!({"priority": b.next() as i64, "scope": scope, "set": set});
        }
        // ryueda 16.F's routing and electrical keys, drawn after 16.E's so
        // older inputs read as they did: on the defaults, on the power
        // class and on a scoped rule by net, and match groups; a layer the
        // board lacks (in7), negative lengths and a schedule naming a pad
        // that isn't there now and then.
        let routing = |b: &mut Bytes, set: &mut Value| {
            const ROUTE_LAYERS: [&str; 5] = ["top", "bottom", "in1", "in2", "in7"];
            let len = |b: &mut Bytes| (b.next() as i64 - 16) * 20_000;
            if b.next() % 3 == 0 {
                set["layers_allowed"] = json!((0..b.next() % 3).map(|_| ROUTE_LAYERS[b.next() % 5]).collect::<Vec<_>>());
            }
            if b.next() % 3 == 0 {
                let styles: Vec<Value> = (0..b.next() % 3)
                    .map(|i| {
                        let mut v = json!({"id": format!("v{i}"), "drill_nm": len(b), "diameter_nm": len(b)});
                        if b.next() % 3 == 0 {
                            v["from"] = json!(ROUTE_LAYERS[b.next() % 5]);
                            v["to"] = json!(ROUTE_LAYERS[b.next() % 5]);
                        }
                        v
                    })
                    .collect();
                set["via_styles"] = json!(styles);
            }
            if b.next() % 3 == 0 {
                set["vias_max"] = json!(b.next() % 4);
            }
            if b.next() % 3 == 0 {
                let mut c = json!({"style": (["any", "45", "90", "arc"][b.next() % 4])});
                if b.next() % 2 == 0 {
                    c["setback_min_nm"] = json!(len(b));
                }
                if b.next() % 2 == 0 {
                    c["radius_min_nm"] = json!(len(b));
                }
                set["corners"] = c;
            }
            if b.next() % 3 == 0 {
                const KINDS: [&str; 5] = ["shortest", "daisy_chain", "daisy_mid_driven", "star", "fly_by"];
                let mut t = json!({"kind": KINDS[b.next() % 5]});
                if b.next() % 2 == 0 {
                    let pads: Vec<String> = (0..b.next() % 4).map(|_| format!("R{}/{}", b.next() % 6, 1 + b.next() % 2)).collect();
                    t["schedule"] = json!(pads);
                }
                set["topology"] = t;
            }
            for key in ["stub_max_nm", "exposed_max_nm", "via_stub_max_nm", "creepage_nm"] {
                if b.next() % 3 == 0 {
                    set[key] = json!(len(b));
                }
            }
            if b.next() % 3 == 0 {
                let entries: Vec<Value> = (0..b.next() % 3)
                    .map(|_| json!({"gap_nm": len(b), "length_max_nm": len(b), "layer_adjacent": b.next() % 2 == 0}))
                    .collect();
                set["parallel"] = json!(entries);
            }
            if b.next() % 4 == 0 {
                set["routing_priority"] = json!(b.next() as i64 - 8);
            }
            if b.next() % 4 == 0 {
                set["length"] = json!({"delay_min_ps": b.next() as i64 - 8, "delay_max_ps": b.next() as i64, "delay_match_ps": b.next() as i64});
            }
            if b.next() % 4 == 0 {
                set["pair"] = json!({"neck": {"gap_nm": len(b), "length_max_nm": len(b)}, "phase_max_ps": b.next() as i64 - 8});
            }
        };
        if b.next() % 2 == 0 {
            let mut set = rules["defaults"].take();
            if set.is_null() {
                set = json!({});
            }
            routing(&mut b, &mut set);
            rules["defaults"] = set;
        }
        if b.next() % 3 == 0 {
            let mut set = rules["classes"]["power"].take();
            if set.is_null() {
                set = json!({});
            }
            routing(&mut b, &mut set);
            rules["classes"]["power"] = set;
        }
        if b.next() % 3 == 0 {
            let mut set = json!({});
            routing(&mut b, &mut set);
            let net = |b: &mut Bytes| json!({"net": (["N1", "N2", "GND", "*"][b.next() % 4])});
            let mut r = json!({"priority": b.next() as i64, "scope": net(&mut b), "set": set});
            if b.next() % 3 == 0 {
                r["scope2"] = net(&mut b);
            }
            rules["scoped"]["routing"] = r;
        }
        if b.next() % 4 == 0 {
            let nets: Vec<&str> = (0..b.next() % 4).map(|_| ["N1", "N2", "N*", "nope"][b.next() % 4]).collect();
            let mut g = json!({"nets": nets});
            if b.next() % 2 == 0 {
                g["tolerance_nm"] = json!(b.next() as i64 * 10_000);
            }
            if b.next() % 2 == 0 {
                g["tolerance_ps"] = json!(b.next() as i64);
            }
            rules["match_groups"]["g"] = g;
        }
        // ryueda 16.G's test point keys, drawn after 16.F's: a style, a
        // requirement, a most and what else is a test point, on the
        // defaults, the power class and a rule scoped by net; negative
        // and zero lengths, no sides and a class the board lacks now and
        // then (faults, never a panic).
        let testpoints = |b: &mut Bytes, set: &mut Value| {
            let len = |b: &mut Bytes| (b.next() as i64 - 16) * 50_000;
            if b.next() % 3 == 0 {
                let mut t = json!({});
                for key in ["size_min_nm", "spacing_min_nm", "to_part_min_nm", "to_edge_min_nm", "grid_nm"] {
                    if b.next() % 2 == 0 {
                        t[key] = json!(len(b));
                    }
                }
                if b.next() % 3 == 0 {
                    t["sides"] = json!((0..b.next() % 3).map(|_| ["top", "bottom"][b.next() % 2]).collect::<Vec<_>>());
                }
                if b.next() % 3 == 0 {
                    t["under_part"] = json!(["allow", "forbid"][b.next() % 2]);
                }
                set["testpoint"] = t;
            }
            if b.next() % 3 == 0 {
                set["testpoint_required"] = json!(["none", "one", "each_end"][b.next() % 3]);
            }
            if b.next() % 3 == 0 {
                set["testpoint_max"] = json!(b.next() % 4);
            }
            if b.next() % 3 == 0 {
                set["testpoint_pads"] = match b.next() % 4 {
                    0 => json!({"kind": "via"}),
                    1 => json!({"all": [{"kind": "via"}, {"net": (["N1", "N*", "GND"][b.next() % 3])}]}),
                    2 => json!({"part": (["R1", "R*"][b.next() % 2])}),
                    _ => json!({"class": "ghost"}),
                };
            }
        };
        if b.next() % 2 == 0 {
            let mut set = rules["defaults"].take();
            if set.is_null() {
                set = json!({});
            }
            testpoints(&mut b, &mut set);
            rules["defaults"] = set;
        }
        if b.next() % 3 == 0 {
            let mut set = rules["classes"]["power"].take();
            if set.is_null() {
                set = json!({});
            }
            testpoints(&mut b, &mut set);
            rules["classes"]["power"] = set;
        }
        if b.next() % 3 == 0 {
            let mut set = json!({});
            testpoints(&mut b, &mut set);
            let net = json!({"net": (["N1", "N2", "GND", "*"][b.next() % 4])});
            rules["scoped"]["testing"] = json!({"priority": b.next() as i64, "scope": net, "set": set});
        }
        put(&mut files, "boards/f/rules.json", "ryueda.board-rules", rules);
    }
    // ryueda 16.F: back-drills on the drawn vias, from any layer (one
    // the board lacks now and then), with or without their own drill,
    // drawn after the rules so older inputs read as they did.
    let vias: Vec<String> = files.keys().filter(|k| k.starts_with("boards/f/vias/")).cloned().collect();
    for k in vias {
        if b.next() % 3 != 0 {
            continue;
        }
        let Some(mut v) = read(&files, &k) else { continue };
        let mut bd = json!({"from": (["top", "bottom", "in1", "in2", "in7"][b.next() % 5])});
        if b.next() % 2 == 0 {
            bd["drill_nm"] = json!(b.length());
        }
        v["backdrill"] = bd;
        if let Some(o) = v.as_object_mut() {
            o.remove("format");
            o.remove("kind");
        }
        put(&mut files, &k, "ryueda.via", v);
    }
    // Keepouts and drawings (ryueda 7.C).
    const KEEPS: [&str; 7] = ["copper", "tracks", "vias", "pads", "pours", "placements", "holes"];
    for i in 0..b.next() % 3 {
        let (x, y, w, h) = (b.coord(), b.coord(), b.length(), b.length());
        let contour = if b.next() % 5 == 0 {
            json!({"start": [x, y], "edges": [{"type": "line", "to": [x + w, y]}, {"type": "line", "to": [x + w, y + h]}]})
        } else {
            json!({"start": [x, y], "edges": [{"type": "line", "to": [x + w, y]}, {"type": "line", "to": [x + w, y + h]},
                {"type": "line", "to": [x, y + h]}, {"type": "line", "to": [x, y]}]})
        };
        let layers: Vec<&str> = (0..1 + b.next() % 2)
            .map(|_| if b.next() % 4 == 0 { "all" } else { LAYERS[b.next() % LAYERS.len()] })
            .collect();
        let keeps: Vec<&str> = (0..b.next() % 3).map(|_| KEEPS[b.next() % KEEPS.len()]).collect();
        put(&mut files, &format!("boards/f/keepouts/k{i}.json"), "ryueda.keepout",
            json!({"contour": contour, "layers": layers, "keeps": keeps}));
    }
    const DRAW_LAYERS: [&str; 8] = ["silk.top", "silk.bottom", "fab.top", "mask.bottom", "comments", "user.3", "copper.top", "edge"];
    for i in 0..b.next() % 3 {
        let layer = DRAW_LAYERS[b.next() % DRAW_LAYERS.len()];
        let d = match b.next() % 4 {
            0 => json!({"layer": layer, "type": "line", "start": [b.coord(), b.coord()], "end": [b.coord(), b.coord()], "width_nm": b.length()}),
            1 => json!({"layer": layer, "type": "circle", "center": [b.coord(), b.coord()], "radius_nm": b.length(), "width_nm": b.length()}),
            2 => json!({"layer": layer, "type": "rect", "start": [b.coord(), b.coord()], "end": [b.coord(), b.coord()], "width_nm": b.length(), "fill": b.next() % 2 == 0}),
            _ => {
                let text: String = (0..b.next() % 6).map(|_| char::from_u32(32 + (b.next() as u32 * 7) % 400).unwrap_or('?')).collect();
                json!({"layer": layer, "type": "text", "text": text, "at": [b.coord(), b.coord()], "rotation_mdeg": b.next() as i64 * 1_409,
                    "size_nm": [b.length(), b.length()], "thickness_nm": b.length()})
            }
        };
        put(&mut files, &format!("boards/f/drawings/d{i}.json"), "ryueda.board-drawing", d);
    }
    // Pours (ryueda 7.D): a net of the design or not, any layer, the
    // whole board, a rectangle or a contour that doesn't close, and drawn
    // settings.
    for i in 0..b.next() % 3 {
        let net = if b.next() % 5 == 0 { "nope".to_owned() } else { nets[b.next() % nets.len()].clone() };
        let mut pour = json!({"net": net, "layer": LAYERS[b.next() % LAYERS.len()]});
        let (x, y, w, h) = (b.coord(), b.coord(), b.length(), b.length());
        match b.next() % 4 {
            0 | 1 => pour["whole"] = json!(true),
            2 => {
                pour["contour"] = json!({"start": [x, y], "edges": [{"type": "line", "to": [x + w, y]}, {"type": "line", "to": [x + w, y + h]},
                    {"type": "line", "to": [x, y + h]}, {"type": "line", "to": [x, y]}]})
            }
            _ => pour["contour"] = json!({"start": [x, y], "edges": [{"type": "line", "to": [x + w, y]}, {"type": "line", "to": [x + w, y + h]}]}),
        }
        if b.next() % 2 == 0 {
            pour["priority"] = json!(b.next() as i64 % 4 - 1);
        }
        if b.next() % 2 == 0 {
            pour["clearance_nm"] = json!(b.length());
        }
        if b.next() % 2 == 0 {
            pour["min_width_nm"] = json!(b.length());
        }
        if b.next() % 3 == 0 {
            pour["connect"] = json!("solid");
        }
        if b.next() % 3 == 0 {
            pour["thermal"] = json!({"gap_nm": b.length(), "spoke_nm": b.length()});
        }
        if b.next() % 3 == 0 {
            pour["islands"] = json!("keep");
        }
        // ryueda 16.C: spokes, their angle and `connect none`, out of
        // range too (judged, never a panic).
        if b.next() % 3 == 0 {
            pour["spokes"] = json!(1 + b.next() % 5);
        }
        if b.next() % 3 == 0 {
            pour["spoke_angle"] = json!([0, 45, 90][b.next() % 3]);
        }
        if b.next() % 4 == 0 {
            pour["connect"] = json!("none");
        }
        put(&mut files, &format!("boards/f/pours/p{i}.json"), "ryueda.pour", pour);
    }
    // Rooms (ryueda 16.E): 0 to 3, random rectangles (or a contour that
    // doesn't close), a part query from a fixed list, sides, strict or not.
    for i in 0..b.next() % 4 {
        let (x, y, w, h) = (b.coord(), b.coord(), b.length(), b.length());
        let contour = if b.next() % 6 == 0 {
            json!({"start": [x, y], "edges": [{"type": "line", "to": [x + w, y]}]})
        } else {
            json!({"start": [x, y], "edges": [{"type": "line", "to": [x + w, y]}, {"type": "line", "to": [x + w, y + h]},
                {"type": "line", "to": [x, y + h]}, {"type": "line", "to": [x, y]}]})
        };
        let parts = match b.next() % 5 {
            0 => json!({"part": "R1"}),
            1 => json!({"part": "R*"}),
            2 => json!({"footprint": "r_0402"}),
            3 => json!({"net": "N1"}),
            _ => json!({"category": "jumper"}),
        };
        let mut room = json!({"contour": contour, "parts": parts});
        if b.next() % 3 == 0 {
            room["sides"] = json!((0..1 + b.next() % 2).map(|_| ["top", "bottom"][b.next() % 2]).collect::<Vec<_>>());
        }
        if b.next() % 2 == 0 {
            room["strict"] = json!(true);
        }
        put(&mut files, &format!("boards/f/rooms/room{i}.json"), "ryueda.room", room);
    }
    // Jumpers (ryueda 16.E): now and then the resistors are solder (or
    // wire) jumpers, open or bridged by default, with copper bridging
    // their pads or not, and each component may carry its own state.
    if b.next() % 4 == 0 {
        let path = "library/components/r.json";
        let mut c: Value = serde_json::from_slice(&files[path]).unwrap();
        c["category"] = json!("jumper");
        let kind = ["solder", "wire", "header"][b.next() % 3];
        let default = ["open", "bridged"][b.next() % 2];
        let mut j = json!({"kind": kind, "default": default});
        match b.next() % 3 {
            0 => j["groups"] = json!([["1", "2"]]),
            1 => j["groups"] = json!([["1"], ["2"]]),
            _ => {}
        }
        c["jumper"] = j;
        // A jumper needs format 7 (libcomp::format_of), which `put`'s
        // generic rule doesn't know.
        c["format"] = json!(7);
        c["kind"] = json!("ryueda.libcomp");
        files.insert(path.to_owned(), ryueda::canonical::to_string(&c).into_bytes());
        if b.next() % 2 == 0 {
            let path = "library/footprints/r_0402.json";
            let mut f: Value = serde_json::from_slice(&files[path]).unwrap();
            f["graphics"]["bridge"] = json!({"layer": "copper.top", "type": "line",
                "start": [-480_000, 0], "end": [480_000, 0], "width_nm": 200_000});
            put(&mut files, path, "ryueda.footprint", f);
        }
        for i in 0..4 {
            if b.next() % 3 == 0 {
                let path = format!("blocks/top/components/r{i}.json");
                let mut c: Value = serde_json::from_slice(&files[&path]).unwrap();
                c["jumper_state"] = json!(["open", "bridged"][b.next() % 2]);
                put(&mut files, &path, "ryueda.component", c);
            }
        }
    }
    // ryueda 16.G: the footprint flagged a test point, or its pad 1 by
    // its property, now and then, so the drawn rules find test points.
    match b.next() % 4 {
        0 | 1 => {}
        k => {
            let path = "library/footprints/r_0402.json";
            let mut f: Value = serde_json::from_slice(&files[path]).unwrap();
            if k == 2 {
                f["flags"] = json!(["testpoint"]);
            } else {
                f["pads"]["p1"]["property"] = json!("testpoint");
            }
            if let Some(o) = f.as_object_mut() {
                o.remove("format");
                o.remove("kind");
            }
            put(&mut files, path, "ryueda.footprint", f);
        }
    }
    // ryueda 16.H: board lint's preferences, drawn last so older inputs
    // read as they did.
    if b.next() % 3 != 0 {
        let v = lint_prefs(&mut b);
        put(&mut files, "boards/f/lint.json", ryueda::board::lint::KIND, v);
    }
    // ryueda 16.I: preferences by scope, the project's own and what it
    // makes mandatory, and a board rule, drawn after 16.H's so older
    // inputs read as they did.
    if b.next() % 2 == 0 {
        let path = "boards/f/lint.json";
        let mut v = read(&files, path).unwrap_or_else(|| json!({}));
        if let Some(o) = v.as_object_mut() {
            o.remove("format");
            o.remove("kind");
        }
        scoped_prefs(&mut b, &mut v);
        put(&mut files, path, ryueda::board::lint::KIND, v);
    }
    if b.next() % 3 == 0 {
        let mut v = lint_prefs(&mut b);
        scoped_prefs(&mut b, &mut v);
        if b.next() % 2 == 0 {
            let r = &ryueda::board::lint::RULES[b.next() % ryueda::board::lint::RULES.len()];
            v["mandatory"] = json!([r.code()]);
        }
        let v = json!({"kind": "ryueda.lint", "format": 2, "board": v});
        files.insert("lint.json".into(), ryueda::canonical::to_string(&v).into_bytes());
    }
    for i in 0..b.next() % 3 {
        let bytes: Vec<u8> = (0..12).map(|_| b.next() as u8).collect();
        let mut v = ryueda::rulelang::fuzz::board_rule(&bytes);
        v["id"] = json!(format!("u{i}"));
        v["kind"] = json!("ryueda.rule");
        v["format"] = json!(2);
        files.insert(format!("rules/u{i}.json"), ryueda::canonical::to_string(&v).into_bytes());
    }
    // ryueda 16.K: a neck, a clearance between layers, and track and pair
    // widths by layer, on the
    // defaults, the power class and a rule scoped by net; and equal via
    // counts, of the class and of a match group. Drawn last so older
    // inputs read as they did.
    if b.next() % 2 == 0 {
        let path = "boards/f/rules.json";
        let mut rules = read(&files, path).unwrap_or_else(|| json!({"defaults": {}}));
        let widths = |b: &mut Bytes, set: &mut Value| {
            let width = |b: &mut Bytes| (b.next() as i64 - 4) * 5_000;
            if set.is_null() {
                *set = json!({});
            }
            if b.next() % 2 == 0 {
                set["track_width_nm"] = json!(width(b));
            }
            if b.next() % 2 == 0 {
                set["neck"] = json!({"width_min_nm": width(b), "length_max_nm": (b.next() as i64 - 4) * 40_000});
            }
            if b.next() % 2 == 0 {
                set["pair"]["width_nm"] = json!(width(b));
            }
            if b.next() % 3 == 0 {
                set["layer_clearance_nm"] = json!((b.next() as i64 - 4) * 10_000);
            }
            for _ in 0..b.next() % 3 {
                let on = ["top", "bottom", "in1", "in2", "in7"][b.next() % 5];
                let mut layer = json!({"track_width_nm": width(b)});
                if b.next() % 2 == 0 {
                    layer["pair"] = json!({"gap_nm": width(b), "width_nm": width(b)});
                }
                set["layers"][on] = layer;
            }
        };
        widths(&mut b, &mut rules["defaults"]);
        if b.next() % 2 == 0 {
            widths(&mut b, &mut rules["classes"]["power"]);
        }
        if b.next() % 2 == 0 {
            let mut set = json!({});
            widths(&mut b, &mut set);
            // A scoped rule has no layers of its own.
            if b.next() % 4 != 0 {
                set.as_object_mut().unwrap().remove("layers");
            }
            let net = ["N1", "N2", "GND", "*"][b.next() % 4];
            rules["scoped"]["widths"] = json!({"priority": b.next() as i64, "scope": {"net": net}, "set": set});
        }
        if b.next() % 3 == 0 {
            rules["classes"]["power"]["length"]["vias_match"] = json!(b.next() % 4 != 0);
        }
        if b.next() % 3 == 0 {
            let nets: Vec<&str> = (0..b.next() % 4).map(|_| ["N1", "N2", "N*", "GND"][b.next() % 4]).collect();
            rules["match_groups"]["v"] = json!({"nets": nets, "vias_match": b.next() % 4 != 0});
        }
        if let Some(o) = rules.as_object_mut() {
            o.remove("format");
            o.remove("kind");
        }
        put(&mut files, path, "ryueda.board-rules", rules);
    }
    let p = load(&files);
    let _ = p.faults();
    let (one, eight) = pools();
    for board in p.boards.values() {
        let run = |pool: &rayon::ThreadPool| {
            pool.install(|| match ryueda::board::drc::check(&p, board) {
                Ok(c) => {
                    // The package's fabrication files: a result or a
                    // typed refusal, never ryueda's own bug.
                    let fab = match ryueda::board::export::fabrication(board.id.as_str(), board.id.as_str(), &c.shapes, "fuzz") {
                        Ok(files) => files.into_iter().map(|f| f.name + &f.text).collect::<String>(),
                        Err(e) => {
                            ryueda::error::details::check(&e);
                            assert_ne!(e.code, ryueda::error::Code::Internal, "{e:?}");
                            format!("{:?}", e.code)
                        }
                    };
                    let rows = board.board.item.as_ref().ok().and_then(|b| {
                        ryueda::board::occ::occurrences(&p, &b.design)
                            .ok()
                            .map(|(_, occs)| format!("{:?}", ryueda::board::assembly::rows(&occs, board)))
                    });
                    // The legaliser for the first part with a near or edge
                    // constraint: a place or a typed refusal.
                    let legal = board.board.item.as_ref().ok().and_then(|bf| {
                        let (_, occs) = ryueda::board::occ::occurrences(&p, &bf.design).ok()?;
                        let (o, pl) = occs.iter().find_map(|o| {
                            let pl = board.placements.get(&o.reference)?.item.as_ref().ok()?;
                            pl.constraints
                                .iter()
                                .any(|c| !matches!(c, ryueda::board::file::Constraint::Side { .. }))
                                .then_some((o, pl))
                        })?;
                        let ask = ryueda::board::place::Ask {
                            occ: o,
                            rotation_mdeg: pl.rotation_mdeg,
                            side: pl.side,
                            constraints: &pl.constraints,
                            now: Some(pl.at),
                            fields: &pl.fields,
                            strict: true,
                        };
                        Some(match ryueda::board::place::legalise(board.id.as_str(), &c.shapes, &c.rules, &c.preset, &ask) {
                            Ok(v) => v.to_string(),
                            Err(e) => {
                                assert_ne!(e.code, ryueda::error::Code::Internal, "{e:?}");
                                format!("{:?}", e.code)
                            }
                        })
                    });
                    // The board's scene: every owner and its hash, the
                    // same on one thread and eight (14.A).
                    let scene = ryueda::board::scene::owners(&c.shapes, &mut Default::default())
                        .into_iter()
                        .map(|o| format!("{} {}\n", o.reference, o.hash))
                        .collect::<String>();
                    // ryueda 17.A: near from the board's middle, the
                    // overlaps, describe, and the unroute walk from every
                    // part: answers or typed refusals, only tracks and vias
                    // walked, the same on one thread and eight.
                    let mid = ryu_board::geom::Point::new(20_000_000, 20_000_000);
                    let near = match ryueda::board::near::within(
                        &c.conn,
                        &c.shapes,
                        Some(&c.rules),
                        &ryueda::board::near::From::Point(mid),
                        2_000_000,
                        &Default::default(),
                    ) {
                        Ok(v) => v.iter().map(|n| format!("{} {}\n", n.reference, n.distance_nm)).collect::<String>(),
                        Err(e) => {
                            assert_ne!(e.code, ryueda::error::Code::Internal, "{e:?}");
                            format!("{:?}", e.code)
                        }
                    };
                    let over = [
                        ryueda::board::near::Overlap::SilkMask,
                        ryueda::board::near::Overlap::TrackCourtyard,
                        ryueda::board::near::Overlap::ViaPad,
                    ]
                    .into_iter()
                    .map(|k| serde_json::to_string(&ryueda::board::near::overlaps(&c.conn, &c.shapes, &c.rules, k, None)).unwrap())
                    .collect::<String>();
                    let described = serde_json::to_string(&ryueda::board::describe::parts(&c.conn, &c.shapes, &[])).unwrap();
                    let g = ryueda::board::unroute::Graph::of(&c.conn);
                    let occs: Vec<String> = c.shapes.courtyards.iter().map(|ct| ct.occurrence.clone()).collect();
                    let walked = g.from_parts(&occs, &Default::default());
                    assert!(walked.iter().all(ryueda::board::unroute::Thing::routed), "{walked:?}");
                    let queries = format!("{near}{over}{described}{walked:?}");
                    // Its lint under the drawn preferences (ryueda 16.H):
                    // a score of 100 at most, and every finding named once.
                    let prefs = ryueda::board::lint::prefs(&p, board);
                    let regions = ryueda::board::lint::Regions::of(&c);
                    let l = ryueda::board::lint::lint(&c, &prefs, &regions);
                    assert!(l.score.value <= 100, "{:?}", l.score);
                    let ids: std::collections::BTreeSet<&str> = l.findings.iter().map(|f| f.id.as_str()).collect();
                    assert_eq!(ids.len(), l.findings.len(), "a lint finding twice: {:?}", l.findings);
                    let linted = format!("{:?}{:?}{:?}", l.findings, l.per_region, l.notes);
                    Ok((serde_json::to_string(&c.findings).unwrap(), fab, rows, legal, scene, queries, linted))
                }
                Err(e) => Err(e.code),
            })
        };
        assert_eq!(run(one), run(eight), "one thread and eight");
    }
    // Edit sequences (ryueda 7.E): up to four edits drawn from the bytes
    // left, one `Live` carried through them, saying after each what a
    // check built from the files says.
    let Some(f) = p.boards.values().find(|x| x.id.as_str() == "f") else {
        return;
    };
    let Ok(mut live) = ryueda::board::live::Live::build(&p, f) else {
        return;
    };
    // The board before each edit, for its diff and compare (ryueda 14.B).
    let mut before = files.clone();
    let mut then_owners = ryueda::board::scene::owners(&live.check().shapes, &mut Default::default());
    for step in 0..b.next() % 5 {
        edit(&mut files, &mut b, nets);
        let p = load(&files);
        let Some(f) = p.boards.values().find(|x| x.id.as_str() == "f") else {
            return;
        };
        let fresh = ryueda::board::drc::check(&p, f);
        if let Ok(c) = &fresh {
            let now_owners = ryueda::board::scene::owners(&c.shapes, &mut Default::default());
            diffed(&before, &files, &then_owners, &now_owners, step);
            clashed(&p, &c.findings, &before, &files, step);
            then_owners = now_owners;
            before = files.clone();
        }
        match (live.update(&p, f), fresh) {
            (Ok(_), Ok(c)) => assert_eq!(
                ryueda::board::live::said(live.check()),
                ryueda::board::live::said(&c),
                "step {step}"
            ),
            (Err(a), Err(c)) => {
                assert_eq!(a.code, c.code, "step {step}");
                return;
            }
            (a, c) => panic!("step {step}: live {:?}, a check {:?}", a.map(|_| ()), c.map(|_| ())),
        }
    }
});

/// Board lint preferences (ryueda 16.H): weights, severities, any rule's
/// parameters within their ranges and the normaliser. They read, check
/// clean, and write and read back the same.
fn lint_prefs(b: &mut Bytes) -> Value {
    use ryueda::board::lint::{FORMAT, KIND, Prefs, RULES};
    let mut v = json!({});
    for _ in 0..b.next() % 6 {
        let r = &RULES[b.next() % RULES.len()];
        match b.next() % 3 {
            0 => v["weights"][r.code()] = json!(b.next() % 101),
            1 => v["severity"][r.code()] = json!(["error", "warning", "off"][b.next() % 3]),
            _ => {
                let Some(q) = r.params.get(b.next() % r.params.len().max(1)) else {
                    continue;
                };
                // The ends of its range, and between them.
                let n = match b.next() % 6 {
                    0 => q.min,
                    1 => q.max,
                    k => q.min + ((q.max - q.min) >> (k * 2)) + (b.next() as i64).min((q.max - q.min) / 2),
                };
                v["params"][r.code()][q.name] = json!(n);
            }
        }
    }
    if b.next() % 3 == 0 {
        v["normalise_per"] = json!(1 + b.next() % 40);
    }
    let prefs: Prefs = serde_json::from_value(v.clone()).expect("drawn preferences read");
    assert!(prefs.check("lint.json").is_empty(), "{:?}", prefs.check("lint.json"));
    let text = ryueda::doc::to_string(&prefs, KIND, FORMAT);
    assert_eq!(ryueda::board::lint::read(text.as_bytes(), "lint.json").expect("preferences written read"), prefs);
    v
}

/// Up to four preferences by scope (ryueda 16.I) added to `v`: each a
/// threshold, a weight or a severity of a rule, in a scope its subject
/// may answer; one that can't stand is left out, and what is left reads
/// back as it was written.
fn scoped_prefs(b: &mut Bytes, v: &mut Value) {
    use ryueda::board::lint::{FORMAT, KIND, Prefs, RULES};
    const SCOPES: usize = 12;
    let scope = |k: usize| match k % SCOPES {
        0 => json!({"net": "N*"}),
        1 => json!({"class": "power"}),
        2 => json!({"layer": ["top"]}),
        3 => json!({"side": "top"}),
        4 => json!({"part": "R*"}),
        5 => json!({"footprint": "r_0402"}),
        6 => json!({"region": "room0"}),
        7 => json!({"touching": "room1"}),
        8 => json!({"in_pour": true}),
        9 => json!({"via_style": "std"}),
        10 => json!({"kind": "via"}),
        _ => json!({"region": "nope"}),
    };
    for i in 0..b.next() % 5 {
        let r = &RULES[b.next() % RULES.len()];
        let mut q = scope(b.next());
        match b.next() % 4 {
            0 => q = json!({"not": q}),
            1 => q = json!({"all": [q, scope(b.next())]}),
            _ => {}
        }
        let mut one = json!({"priority": 1 + i, "rule": r.code(), "scope": q});
        match (b.next() % 3, r.params.get(b.next() % r.params.len().max(1))) {
            (0, _) => one["weight"] = json!(b.next() % 101),
            (1, _) | (_, None) => one["severity"] = json!(["error", "warning", "off"][b.next() % 3]),
            (_, Some(p)) => {
                let n = p.min + ((p.max - p.min) >> (b.next() % 12));
                one["params"][p.name] = json!(n);
            }
        }
        let mut with = v.clone();
        with["scoped"][format!("s{i}")] = one;
        let prefs: Prefs = serde_json::from_value(with.clone()).expect("drawn preferences read");
        if prefs.check("lint.json").is_empty() {
            let text = ryueda::doc::to_string(&prefs, KIND, FORMAT);
            assert_eq!(ryueda::board::lint::read(text.as_bytes(), "lint.json").expect("preferences written read"), prefs);
            *v = with;
        }
    }
}

/// The board's diff and compare between two edits' files (ryueda 14.B):
/// `objects` names exactly the object files whose JSON differs, every
/// entry, `board_files` and the counts build, every mark is a working
/// owner and every ghost one the board had, and textconv reads every
/// board file; nothing panics.
fn diffed(
    before: &BTreeMap<String, Vec<u8>>,
    after: &BTreeMap<String, Vec<u8>>,
    then: &[ryueda::board::scene::Owner],
    now: &[ryueda::board::scene::Owner],
    step: usize,
) {
    use std::collections::BTreeSet;
    let shared = |m: &BTreeMap<String, Vec<u8>>| -> BTreeMap<String, std::sync::Arc<[u8]>> {
        m.iter().map(|(k, v)| (k.clone(), v.clone().into())).collect()
    };
    let (fa, fb) = (shared(before), shared(after));
    let objs = ryueda::board::diff::objects(&fa, &fb, "f", false);
    let changed: BTreeSet<&String> = before
        .keys()
        .chain(after.keys())
        .filter(|k| k.starts_with("boards/f/"))
        .filter(|k| !k.ends_with("/board.json") && !k.ends_with("/rules.json"))
        .filter(|k| {
            let (x, y) = (before.get(*k), after.get(*k));
            let (jx, jy) = (read(before, k), read(after, k));
            x.is_some() != y.is_some() || (x != y && (jx != jy || jx.is_none() || jy.is_none()))
        })
        .collect();
    let named: BTreeSet<&String> = objs.iter().map(|o| &o.path).collect();
    assert_eq!(named, changed, "step {step}");
    let labels = ryueda::board::diff::Labels::default();
    for o in &objs {
        let _ = ryueda::board::diff::entry("f", o, &labels);
    }
    let _ = ryueda::board::diff::counts(&objs);
    let (board, _) = ryueda::board::diff::board_files(&fa, &fb, "f", true);
    for old_fills in [false, true] {
        let c = ryueda::board::diff::compare("f", &objs, &labels, now, then, board.as_ref(), old_fills);
        let refs = |x: &[ryueda::board::scene::Owner]| -> BTreeSet<String> {
            x.iter().map(|o| o.reference.clone()).collect()
        };
        let (now_refs, then_refs) = (refs(now), refs(then));
        assert!(c.marks.keys().all(|r| now_refs.contains(r)), "step {step}: {:?}", c.marks);
        assert!(c.ghosts.iter().all(|r| then_refs.contains(r)), "step {step}: {:?}", c.ghosts);
        for o in then.iter().filter(|o| c.ghosts.contains(&o.reference)) {
            let _ = ryueda::board::diff::ghost_dashes(o);
        }
    }
    for (k, v) in after.iter().filter(|(k, _)| k.starts_with("boards/")) {
        let _ = ryueda::textconv::textconv_named(v, Some(k));
    }
}

/// A file's JSON, if it is there and reads.
fn read(files: &BTreeMap<String, Vec<u8>>, path: &str) -> Option<Value> {
    serde_json::from_slice(files.get(path)?).ok()
}

/// One edit to the board's files: a track added, moved or removed; a
/// placement moved or turned; a via added or removed; a pour's
/// `min_width_nm` changed; or the design alone edited, a component on N1
/// added unplaced or removed; or what a shove writes (ryueda 8.B): a
/// track's middle pushed across, its ends kept, or a via moved with the
/// tracks ending on it following.
fn edit(files: &mut BTreeMap<String, Vec<u8>>, b: &mut Bytes, nets: &[String]) {
    const LAYERS: [&str; 3] = ["top", "bottom", "in1"];
    match b.next() % 8 {
        // ryueda 16.D: a via removed, leaving its tracks' ends open
        // (antennae, and their regional keep).
        7 => {
            files.remove(&format!("boards/f/vias/v{}.json", b.next() % 5));
        }
        5 => {
            let path = format!("boards/f/tracks/t{}.json", b.next() % 9);
            if let Some(mut t) = read(files, &path)
                && let Some(ps) = t["points"].as_array_mut()
                && ps.len() >= 2
            {
                let across = (b.next() as i64 % 5 + 1) * 100_000;
                let (a, z) = (ps[0].clone(), ps[ps.len() - 1].clone());
                let mid = |q: &Value, r: &Value| {
                    json!([
                        q[0].as_i64().unwrap_or(0) / 2 + r[0].as_i64().unwrap_or(0) / 2,
                        (q[1].as_i64().unwrap_or(0) / 2 + r[1].as_i64().unwrap_or(0) / 2)
                            .saturating_add(across)
                    ])
                };
                let m = mid(&a, &z);
                *ps = vec![a, m, z];
                put(files, &path, "ryueda.track", t);
            }
        }
        6 => {
            let path = format!("boards/f/vias/v{}.json", b.next() % 5);
            if let Some(mut v) = read(files, &path) {
                let old = v["at"].clone();
                let new = json!([
                    old[0].as_i64().unwrap_or(0).saturating_add(b.coord() / 8),
                    old[1].as_i64().unwrap_or(0)
                ]);
                v["at"] = new.clone();
                put(files, &path, "ryueda.via", v);
                for k in 0..9 {
                    let tp = format!("boards/f/tracks/t{k}.json");
                    if let Some(mut t) = read(files, &tp) {
                        let mut moved = false;
                        if let Some(ps) = t["points"].as_array_mut() {
                            for q in ps.iter_mut() {
                                if *q == old {
                                    *q = new.clone();
                                    moved = true;
                                }
                            }
                        }
                        if moved {
                            put(files, &tp, "ryueda.track", t);
                        }
                    }
                }
            }
        }
        0 => {
            let path = format!("boards/f/tracks/t{}.json", b.next() % 9);
            match (read(files, &path), b.next() % 3) {
                (Some(_), 0) => {
                    files.remove(&path);
                }
                (Some(mut t), _) => {
                    let (dx, dy) = (b.coord() / 4, b.coord() / 4);
                    if let Some(ps) = t["points"].as_array_mut() {
                        for q in ps {
                            let x = q[0].as_i64().unwrap_or(0).saturating_add(dx);
                            let y = q[1].as_i64().unwrap_or(0).saturating_add(dy);
                            *q = json!([x, y]);
                        }
                    }
                    put(files, &path, "ryueda.track", t);
                }
                (None, _) => {
                    let n = 2 + b.next() % 3;
                    let points: Vec<Value> = (0..n).map(|_| json!([b.coord(), b.coord()])).collect();
                    put(files, &path, "ryueda.track", json!({
                        "net": nets[b.next() % nets.len()], "layer": LAYERS[b.next() % LAYERS.len()],
                        "width_nm": b.length(), "points": points}));
                }
            }
        }
        1 => {
            let path = format!("boards/f/placements/r{}.json", b.next() % 5);
            if let Some(mut pl) = read(files, &path) {
                if b.next() % 2 == 0 {
                    pl["at"] = json!([b.coord(), b.coord()]);
                } else {
                    let r = pl["rotation_mdeg"].as_i64().unwrap_or(0);
                    pl["rotation_mdeg"] = json!((r + 90_000) % 360_000);
                }
                put(files, &path, "ryueda.placement", pl);
            }
        }
        2 => {
            let path = format!("boards/f/vias/v{}.json", b.next() % 5);
            if files.remove(&path).is_none() {
                put(files, &path, "ryueda.via", json!({
                    "net": nets[b.next() % nets.len()], "at": [b.coord(), b.coord()],
                    "drill_nm": b.length(), "diameter_nm": b.length()}));
            }
        }
        3 => {
            let path = format!("boards/f/pours/p{}.json", b.next() % 3);
            if let Some(mut pour) = read(files, &path) {
                pour["min_width_nm"] = json!(b.length());
                put(files, &path, "ryueda.pour", pour);
            }
        }
        _ => {
            let path = "blocks/top/components/x0.json";
            if files.remove(path).is_none() {
                put(files, path, "ryueda.component",
                    json!({"of": {"id": "r"}, "refdes": "R9", "pins": {"1": "n1", "2": "n1"}}));
            }
        }
    }
}

/// A merge's view of two edits' boards (ryueda 14.C): every finding's
/// objects are the board's files, and with `before` as base and theirs
/// and `after` as ours, ours reached exactly the objects whose bytes
/// differ and theirs nothing; nothing panics.
fn clashed(
    p: &ryueda::project::Project,
    findings: &[ryueda::board::drc::Finding],
    before: &BTreeMap<String, Vec<u8>>,
    after: &BTreeMap<String, Vec<u8>>,
    step: usize,
) {
    use ryueda::board::clash;
    let shared = |m: &BTreeMap<String, Vec<u8>>| -> BTreeMap<String, std::sync::Arc<[u8]>> {
        m.iter().map(|(k, v)| (k.clone(), v.clone().into())).collect()
    };
    let (fa, fb) = (shared(before), shared(after));
    let board = ryueda::id::Id::parse("f", "board").unwrap();
    let names = clash::occurrence_names(&[p], &board);
    let mut nets = clash::net_objects(&board, &[&fa, &fb]);
    for (net, parts) in clash::net_parts(&[p], &board) {
        nets.entry(net).or_default().extend(parts);
    }
    let sides = ryueda::validate::Sides {
        base: fa.clone(),
        ours: fb.clone(),
        theirs: fa.clone(),
    };
    for f in findings {
        let _ = clash::references(f);
        let objs = clash::objects(&board, f, &names, &nets);
        assert!(
            objs.iter().all(|o| o.starts_with("boards/f/")),
            "step {step}: {objs:?}"
        );
        let b = clash::blame(&objs, f.code, &sides);
        let differ: Vec<String> = objs
            .iter()
            .filter(|o| fa.get(*o) != fb.get(*o))
            .cloned()
            .collect();
        assert_eq!(b.ours, differ, "step {step}");
        assert!(b.theirs.is_empty(), "step {step}");
        assert!(matches!(b.cause(), "ours" | "both"), "step {step}");
    }
}
