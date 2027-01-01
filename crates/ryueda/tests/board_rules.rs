//! Board rules of one's own (ryueda 16.I): each requirement either side of
//! its limit, its measure held to the built-in rule's it shares, and how
//! its findings join a board's lint and its DRC.

use ryueda::board::{drc, lint, load::BoardFiles};
use ryueda::error::Code;
use ryueda::library::Loaded;
use ryueda::project::Project;
use ryueda::rulelang::rule::Rule;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let (e, to) = (
            e.as_ref().unwrap(),
            to.join(e.as_ref().unwrap().file_name()),
        );
        if e.file_type().unwrap().is_dir() {
            copy(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), to).unwrap();
        }
    }
}

fn loaded<T>(item: T) -> Loaded<T> {
    Loaded {
        item: Ok(item),
        faults: Vec::new(),
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    p: Project,
    b: BoardFiles,
}

fn buck() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    copy(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/cli-fixtures/buck-board"),
        temp.path(),
    );
    let p = Project::load(&temp.path().join("board")).unwrap();
    let b = p.boards.values().next().unwrap().clone();
    Fixture { _dir: temp, p, b }
}

/// A length as a rule writes it, to the nanometre.
fn mm(nm: i64) -> String {
    format!("{}.{:06}mm", nm / 1_000_000, nm % 1_000_000)
}

fn rule(id: &str, select: Value, require: Value) -> Rule {
    serde_json::from_value(json!({
        "id": id, "what": "A test's rule", "select": select, "require": require,
        "severity": "warning", "weight": 2,
    }))
    .unwrap_or_else(|e| panic!("{e}"))
}

impl Fixture {
    fn set(&mut self, rules: Vec<Rule>) {
        self.p.rules = (rules.into_iter())
            .map(|r| (ryueda::id::Id::parse(&r.id, "rule").unwrap(), loaded(r)))
            .collect();
        let faults = ryueda::rulelang::Layers::of(&self.p, None).faults;
        assert!(faults.is_empty(), "{faults:?}");
    }

    fn check(&self) -> drc::BoardCheck {
        drc::check(&self.p, &self.b).unwrap()
    }

    /// The findings of one rule alone.
    fn said(&mut self, select: Value, require: Value) -> Vec<drc::Finding> {
        self.set(vec![rule("one", select, require)]);
        (self.check().lint.iter())
            .filter(|f| f.code == Code::LintRule)
            .map(|f| (**f).clone())
            .collect()
    }

    fn place(&mut self, part: &str, set: impl FnOnce(&mut Value)) {
        let mut found = false;
        let mut set = Some(set);
        let keys: Vec<String> = self.b.placements.keys().cloned().collect();
        for k in keys {
            if k.rsplit('/').next() != Some(part) {
                continue;
            }
            let mut v = serde_json::to_value(self.b.placements[&k].item.as_ref().unwrap()).unwrap();
            set.take().unwrap()(&mut v);
            (self.b.placements).insert(k, loaded(serde_json::from_value(v).unwrap()));
            found = true;
        }
        assert!(found, "no part {part}");
    }
}

fn on(all: &[drc::Finding]) -> BTreeSet<String> {
    all.iter().flat_map(|f| f.refs.clone()).collect()
}

/// Where a requirement with a limit no board meets measures a thing, that
/// measure as the limit is met, and one step tighter isn't: for each thing
/// it finds.
#[test]
fn a_limit_holds_to_the_nanometre() {
    let mut f = buck();
    let (cap, ic) = (
        json!({"all": [{"kind": "part"}, {"part": "C*"}]}),
        json!({"part": "U1"}),
    );
    let net = json!({"kind": "net"});
    let silk = json!({"kind": "silk"});
    let length = |n: i64| json!(mm(n));
    let whole = |n: i64| json!(n);
    // The requirement of a limit, its extreme, and which way is tighter.
    type Of = Box<dyn Fn(Value) -> Value>;
    type Row = (&'static str, Value, Of, i64, i64);
    let rows: Vec<Row> = vec![
        (
            "edge max",
            cap.clone(),
            {
                let ic = ic.clone();
                Box::new(move |v| json!({"distance": {"of": ic, "max": v, "by": "edge"}}))
            },
            0,
            -1,
        ),
        (
            "edge min",
            cap.clone(),
            {
                let ic = ic.clone();
                Box::new(move |v| json!({"distance": {"of": ic, "min": v, "by": "edge"}}))
            },
            1_000_000_000,
            1,
        ),
        (
            "centre max",
            cap.clone(),
            {
                let ic = ic.clone();
                Box::new(move |v| json!({"distance": {"of": ic, "max": v, "by": "centre"}}))
            },
            0,
            -1,
        ),
        (
            "lined up",
            cap.clone(),
            {
                let ic = ic.clone();
                Box::new(move |v| json!({"lined_up": {"with": ic, "axis": "x", "within": v}}))
            },
            0,
            -1,
        ),
        (
            "any edge",
            cap.clone(),
            Box::new(|v| json!({"board_edge": {"max": v}})),
            0,
            -1,
        ),
        (
            "left edge",
            cap.clone(),
            Box::new(|v| json!({"board_edge": {"max": v, "edge": "left"}})),
            0,
            -1,
        ),
        (
            "off the edge",
            cap,
            Box::new(|v| json!({"board_edge": {"min": v}})),
            1_000_000_000,
            1,
        ),
        (
            "vias",
            net.clone(),
            Box::new(|v| json!({"vias": {"max": v}})),
            0,
            -1,
        ),
        (
            "length ratio",
            net.clone(),
            Box::new(|v| json!({"length_ratio": {"max": v}})),
            1000,
            -1,
        ),
        (
            "corners",
            net,
            Box::new(|v| json!({"corners": {"max": v}})),
            0,
            -1,
        ),
        (
            "short text",
            silk.clone(),
            Box::new(|v| json!({"text_height": {"min": v}})),
            1_000_000_000,
            1,
        ),
        (
            "tall text",
            silk,
            Box::new(|v| json!({"text_height": {"max": v}})),
            0,
            -1,
        ),
    ];
    for (name, select, of, extreme, tighter) in rows {
        let counts = matches!(name, "vias" | "length ratio" | "corners");
        let write = |n: i64| if counts { whole(n) } else { length(n) };
        let all = f.said(select.clone(), of(write(extreme)));
        assert!(!all.is_empty(), "{name} finds nothing");
        assert!(
            all.iter().all(|x| x.details["uncertain"].is_null()),
            "{name}: {all:?}"
        );
        // The ends and the middle: each is a whole check.
        let mut by: Vec<(i64, String)> = (all.iter())
            .map(|x| (x.details["measured"].as_i64().unwrap(), x.refs[0].clone()))
            .collect();
        by.sort();
        for (m, r) in [
            by[0].clone(),
            by[by.len() / 2].clone(),
            by[by.len() - 1].clone(),
        ] {
            if m == 0 && tighter < 0 {
                continue;
            }
            // A distance is rounded to the nanometre, a ratio up to a mille.
            let near = [0, -tighter]
                .iter()
                .any(|slack| !on(&f.said(select.clone(), of(write(m + slack)))).contains(&r));
            assert!(near, "{name}: {r} is {m}, and {m} doesn't hold it");
            let past = if name == "length ratio" { 2 } else { 1 };
            assert!(
                on(&f.said(select.clone(), of(write((m + past * tighter).max(0))))).contains(&r),
                "{name}: {r} is {m}, and one tighter still holds it"
            );
        }
    }
}

/// The issue's own examples: passives level or upright only, to the
/// millidegree, and a decoupling capacitor on its IC's side.
#[test]
fn passives_stand_as_asked_and_on_their_ics_side() {
    let mut f = buck();
    let passives = json!({"all": [{"kind": "part"}, {"any": [{"part": "R*"}, {"part": "C*"}]}]});
    let upright = json!({"rotation": [0, 90, 180, 270]});
    assert_eq!(f.said(passives.clone(), upright.clone()), []);
    let two = f.said(passives.clone(), json!({"rotation": [0, 90]}));
    let id = f.b.id.to_string();
    let turned = |all: &[&str]| {
        all.iter()
            .map(|r| format!("{id}:{r}"))
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(on(&two), turned(&["C3", "C8", "C9"]));
    assert_eq!(two[0].details["code"], "user_one");
    assert_eq!(two[0].details["rule"], "project:one");
    f.place("c4", |v| v["rotation_mdeg"] = json!(1));
    let one = f.said(passives, upright);
    assert_eq!(on(&one), turned(&["C4"]));
    assert_eq!(
        (&one[0].details["measured"], &one[0].details["limit"]),
        (&json!(1), &json!(0))
    );
    f.place("c4", |v| v["rotation_mdeg"] = json!(0));

    let caps = json!({"all": [{"kind": "part"}, {"part": "C*"}]});
    let same = json!({"on_side": {"same_as": {"part": "U1"}}});
    assert_eq!(f.said(caps.clone(), same.clone()), []);
    f.place("c7", |v| v["side"] = json!("bottom"));
    let one = f.said(caps, same);
    assert_eq!(on(&one), turned(&["C7"]));
    assert!(one[0].message.contains("U1"), "{}", one[0].message);
}

/// A user rule set at a built-in rule's default finds the nets it finds.
#[test]
fn a_users_limit_at_a_builtins_default_finds_its_nets() {
    let mut f = buck();
    // The buck's vias are all its rails', which the count leaves out: some
    // of a signal's, more than one a connection.
    let via = f.b.vias.values().next().unwrap().clone();
    for k in 0..12 {
        let mut v = serde_json::to_value(via.item.as_ref().unwrap()).unwrap();
        v["net"] = json!("comp");
        let id = ryueda::id::Id::parse(&format!("more{k}"), "via").unwrap();
        (f.b.vias).insert(id, loaded(serde_json::from_value(v).unwrap()));
    }
    for (code, param, require) in [
        ("pcb_detour", "ratio_max", "length_ratio"),
        ("pcb_bends", "bends_max", "corners"),
        ("pcb_vias_per_net", "per_connection_max", "vias"),
    ] {
        let r = lint::rule(code).unwrap();
        let p = r.params.iter().find(|p| p.name == param).unwrap();
        // The board's own defaults find little: tightened alike on both.
        for value in [p.default, p.default / 2, p.min.max(1)] {
            let mut take = json!({"max": value});
            if require == "vias" {
                take["per"] = json!("connection");
            }
            let one = rule("one", json!({"kind": "net"}), json!({(require): take}));
            f.set(vec![one]);
            f.b.lint = Some(loaded(
                serde_json::from_value(json!({"params": {(code): {(p.name): value}}})).unwrap(),
            ));
            let c = f.check();
            let nets = |user: bool| -> BTreeSet<String> {
                (c.lint.iter())
                    .filter(|x| match user {
                        true => x.code == Code::LintRule,
                        false => lint::name(x.code) == code,
                    })
                    .map(|x| x.details["net"].as_str().unwrap().to_owned())
                    .collect()
            };
            assert_eq!(nets(true), nets(false), "{code} at {value}");
            if value <= 1 {
                assert!(!nets(true).is_empty(), "{code} finds nothing at {value}");
            }
        }
    }
}

/// A requirement of what isn't there says so, once.
#[test]
fn a_query_that_selects_nothing_is_a_finding() {
    let mut f = buck();
    let none = json!({"part": "NOPE"});
    for require in [
        json!({"distance": {"of": none, "max": "1mm", "by": "edge"}}),
        json!({"on_side": {"same_as": none}}),
        json!({"lined_up": {"with": none, "axis": "y", "within": "1mm"}}),
    ] {
        let one = f.said(json!({"all": [{"kind": "part"}, {"part": "C*"}]}), require);
        assert_eq!(one.len(), 1, "{one:?}");
        assert!(one[0].refs.is_empty() && one[0].message.contains("nothing on the board"));
    }
    // Nothing selected to judge is nothing wrong.
    assert_eq!(
        f.said(
            json!({"all": [{"kind": "part"}, {"part": "NOPE"}]}),
            json!({"rotation": [0]})
        ),
        []
    );
}

/// Two rules' findings of one part are two, each priced by its own rule;
/// `off` drops one, `error` is an error, and a mandatory one is DRC's too.
#[test]
fn rules_are_priced_apart_and_a_mandatory_one_is_drcs() {
    let mut f = buck();
    let c4 = json!({"all": [{"kind": "part"}, {"part": "C4"}]});
    let two = |sev: &str, must: bool| {
        let mut a = rule("a", c4.clone(), json!({"rotation": [45]}));
        let mut b = rule("b", c4.clone(), json!({"rotation": [30]}));
        a.weight = 3;
        b.severity = serde_json::from_value(json!(sev)).unwrap();
        b.mandatory = must;
        vec![a, b]
    };
    f.set(Vec::new());
    let priced = |f: &Fixture| {
        let c = f.check();
        let l = lint::lint(&c, &lint::prefs(&f.p, &f.b), &lint::Regions::of(&c));
        let sums = lint::Sums::of(&c, &lint::prefs(&f.p, &f.b));
        assert_eq!(sums.score, l.score);
        (c, l)
    };
    let (_, bare) = priced(&f);
    for (sev, must, points, errors, drc) in [
        ("warning", false, 5, 0, 0),
        ("error", false, 5, 1, 0),
        ("off", false, 3, 0, 0),
        ("warning", true, 5, 0, 1),
    ] {
        f.set(two(sev, must));
        let (c, l) = priced(&f);
        assert_eq!(l.score.points, bare.score.points + points, "{sev} {must}");
        assert_eq!(l.counts().0, bare.counts().0 + errors, "{sev} {must}");
        let ids: BTreeSet<&str> = (l.findings.iter())
            .filter(|x| x.code == Code::LintRule)
            .map(|x| x.id.as_str())
            .collect();
        assert_eq!(ids.len(), if sev == "off" { 1 } else { 2 });
        let must: Vec<_> = (c.findings.iter())
            .filter(|x| x.code == Code::LintMandatory)
            .collect();
        assert_eq!(must.len(), drc, "{must:?}");
        for m in must {
            assert_eq!(m.severity, ryueda::fault::Severity::Error);
            assert_eq!(
                (&m.details["rule"], &m.details["code"]),
                (&json!("project:b"), &json!("user_b"))
            );
            assert!(m.message.contains("the project"), "{}", m.message);
        }
    }
}

/// A library's rule judges the parts that came from it, and no others.
#[test]
fn a_librarys_rule_judges_its_own_parts() {
    // C1 and C2's component, with what it is made of, from `passives`.
    let temp = tempfile::tempdir().unwrap();
    copy(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/cli-fixtures/buck-board"),
        temp.path(),
    );
    let (board, passives) = (temp.path().join("board"), temp.path().join("passives"));
    for (dir, file) in [
        ("components", "c_4_7uf.json"),
        ("symbols", "c.json"),
        ("footprints", "c_0805.json"),
    ] {
        let to = passives.join("library").join(dir);
        std::fs::create_dir_all(&to).unwrap();
        std::fs::copy(board.join("library").join(dir).join(file), to.join(file)).unwrap();
    }
    for c in ["c1", "c2"] {
        let file = board.join(format!("blocks/buck/components/{c}.json"));
        let text = std::fs::read_to_string(&file).unwrap();
        let from = "\"id\": \"c_4_7uf\"";
        assert!(text.contains(from));
        std::fs::write(
            &file,
            text.replace(from, "\"id\": \"c_4_7uf\",\n    \"library\": \"passives\""),
        )
        .unwrap();
    }
    let p = Project::load(&board).unwrap();
    let b = p.boards.values().next().unwrap().clone();
    let mut f = Fixture { _dir: temp, p, b };
    f.set(vec![rule(
        "mine",
        json!({"kind": "part"}),
        json!({"rotation": [45]}),
    )]);
    let all = on(&(f.check().lint.iter())
        .filter(|x| x.code == Code::LintRule)
        .map(|x| (**x).clone())
        .collect::<Vec<_>>());
    assert!(all.len() > 15, "{all:?}");
    let rules = std::mem::take(&mut f.p.rules);
    let Some(Ok(l)) = f.p.libraries.get("passives") else {
        panic!("passives loads");
    };
    let mut l = l.clone();
    l.rules = rules;
    std::sync::Arc::make_mut(&mut f.p.libraries).insert("passives".into(), Ok(l));
    let mine = on(&(f.check().lint.iter())
        .filter(|x| x.details["rule"] == "lib/passives:mine")
        .map(|x| (**x).clone())
        .collect::<Vec<_>>());
    let id = f.b.id.to_string();
    assert_eq!(
        mine,
        ["C1", "C2"]
            .map(|c| format!("{id}:{c}"))
            .into_iter()
            .collect()
    );
}

/// Net `comp`'s one track.
fn comps(f: &Fixture) -> (ryueda::id::Id, Value) {
    let (id, t) = (f.b.tracks.iter())
        .find(|(_, t)| t.item.as_ref().is_ok_and(|t| t.net == "comp"))
        .unwrap();
    let v = serde_json::to_value(t.item.as_ref().unwrap()).unwrap();
    (id.clone(), v)
}

/// A part's distance to a pour: every capacitor of the buck stands on or by
/// one, and the one moved off the board is the one finding.
#[test]
fn a_part_far_from_every_pour_is_found() {
    let mut f = buck();
    let id = f.b.id.to_string();
    let caps = json!({"all": [{"kind": "part"}, {"part": "C*"}]});
    let near = json!({"distance": {"of": {"kind": "pour"}, "max": "0.5mm", "by": "edge"}});
    assert_eq!(f.said(caps.clone(), near.clone()), []);
    f.place("c7", |v| {
        v["at"][0] = json!(v["at"][0].as_i64().unwrap() + 100_000_000);
    });
    let said = f.said(caps, near);
    assert_eq!(on(&said), BTreeSet::from([format!("{id}:C7")]), "{said:?}");
    assert_eq!(said.len(), 1);
}

/// One seeded fault for every requirement a board rule may make: the buck
/// meets the rule, then breaks it in one place, which is its one finding,
/// on one thread and on eight.
#[test]
fn one_seeded_fault_is_one_finding_of_each_requirement() {
    use ryueda::rulelang::require::BOARD_FORMS;
    let mut f = buck();
    let id = f.b.id.to_string();
    let caps = json!({"all": [{"kind": "part"}, {"part": "C*"}]});
    let nets = json!({"kind": "net"});
    let silk = json!({"kind": "silk"});
    let of = json!({"part": "U1"});
    // The most any finds, so that the limit is the board's own.
    let most = |f: &mut Fixture, select: &Value, require: Value| -> i64 {
        (f.said(select.clone(), require).iter())
            .map(|x| x.details["measured"].as_i64().unwrap())
            .max()
            .unwrap()
    };
    let far = most(
        &mut f,
        &caps,
        json!({"distance": {"of": of, "max": "0mm", "by": "edge"}}),
    );
    let off = most(
        &mut f,
        &caps,
        json!({"lined_up": {"with": of, "axis": "x", "within": "0mm"}}),
    );
    let rim = most(&mut f, &caps, json!({"board_edge": {"max": "0mm"}}));
    let vias = most(&mut f, &nets, json!({"vias": {"max": 0}}));
    let ratio = most(&mut f, &nets, json!({"length_ratio": {"max": 1000}}));
    let corners = most(&mut f, &nets, json!({"corners": {"max": 0}}));
    let tall = most(&mut f, &silk, json!({"text_height": {"max": "0mm"}}));

    type Fault = fn(&mut Fixture);
    // C7 a tenth of a metre off, which is far from all of them.
    let away: Fault = |f| {
        f.place("c7", |v| {
            for k in 0..2 {
                v["at"][k] = json!(v["at"][k].as_i64().unwrap() + 100_000_000);
            }
        });
    };
    // Net `comp`'s track there and back between its ends, many times.
    let winding: Fault = |f| {
        let (id, mut v) = comps(f);
        let p = v["points"].as_array().unwrap().clone();
        let (a, b) = (p[0].clone(), p[p.len() - 1].clone());
        let x = a[0].as_i64().unwrap();
        let mut points = vec![a];
        for k in 0..20 {
            let y = 100_000_000 + k * 1_000_000;
            let (l, r) = (json!([x, y]), json!([x + 5_000_000, y]));
            points.extend(if k % 2 == 0 { [l, r] } else { [r, l] });
        }
        points.push(b);
        v["points"] = json!(points);
        (f.b.tracks).insert(id, loaded(serde_json::from_value(v).unwrap()));
    };
    let rows: Vec<(Value, Value, Fault, &str)> = vec![
        (
            caps.clone(),
            json!({"distance": {"of": of, "max": mm(far + 1), "by": "edge"}}),
            away,
            "C7",
        ),
        (
            caps.clone(),
            json!({"rotation": [0, 90, 180, 270]}),
            |f| f.place("c7", |v| v["rotation_mdeg"] = json!(45_000)),
            "C7",
        ),
        (
            caps.clone(),
            json!({"on_side": {"same_as": of}}),
            |f| f.place("c7", |v| v["side"] = json!("bottom")),
            "C7",
        ),
        (
            caps.clone(),
            json!({"lined_up": {"with": of, "axis": "x", "within": mm(off)}}),
            away,
            "C7",
        ),
        (
            caps,
            json!({"board_edge": {"max": mm(rim + 1)}}),
            away,
            "C7",
        ),
        (
            json!({"all": [{"kind": "track"}, {"net": "comp"}]}),
            json!({"on_layers": ["top"]}),
            |f| {
                let (id, mut v) = comps(f);
                v["layer"] = json!("bottom");
                (f.b.tracks).insert(id, loaded(serde_json::from_value(v).unwrap()));
            },
            "track/",
        ),
        (
            nets.clone(),
            json!({"vias": {"max": vias}}),
            |f| {
                let v = f.b.vias.values().next().unwrap().clone();
                // More of one net than any has: one is found, once.
                for k in 0..200 {
                    let id = ryueda::id::Id::parse(&format!("more{k}"), "via").unwrap();
                    f.b.vias.insert(id, v.clone());
                }
            },
            "net:rail:gnd",
        ),
        (
            nets.clone(),
            json!({"length_ratio": {"max": ratio}}),
            winding,
            "net:comp",
        ),
        (
            nets,
            json!({"corners": {"max": corners}}),
            winding,
            "net:comp",
        ),
        (
            silk.clone(),
            json!({"reads": ["bottom", "right"]}),
            |f| {
                f.place("c7", |v| {
                    v["fields"]["reference"]["rotation_mdeg"] = json!(180_000);
                })
            },
            "C7",
        ),
        (
            silk,
            json!({"text_height": {"max": mm(tall)}}),
            |f| {
                f.place("c7", |v| {
                    v["fields"]["reference"]["size_nm"] = json!([3_000_000, 3_000_000]);
                })
            },
            "C7",
        ),
    ];
    let named: BTreeSet<&str> = (rows.iter())
        .map(|r| r.1.as_object().unwrap().keys().next().unwrap().as_str())
        .collect();
    assert_eq!(named, BOARD_FORMS.iter().map(|r| r.0).collect());
    let whole = f.b.clone();
    for (select, require, fault, wants) in rows {
        f.b = whole.clone();
        assert_eq!(f.said(select.clone(), require.clone()), [], "{require}");
        fault(&mut f);
        let mut last = None;
        for threads in [1, 8] {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            let got = pool.install(|| f.said(select.clone(), require.clone()));
            assert_eq!(got.len(), 1, "{require}: {got:?}");
            let r = &got[0].refs[0];
            assert!(r.contains(wants) && r.contains(&id), "{require}: {r}");
            if let Some(was) = last.replace(got.clone()) {
                assert_eq!(was, got, "{require}: eight threads say otherwise");
            }
        }
    }
}
