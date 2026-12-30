//! ryueda 18.D's rule language through the library: the layers, the
//! subjects of a block and each requirement judged on the committed
//! fixtures (`support/rules.rs`).

#[path = "support/rules.rs"]
mod fixture;

use ryueda::rulelang::{Layers, rule::Severity};
use serde_json::json;

#[test]
fn every_layer_gives_full_ids_in_order() {
    let dir = fixture::with_layers();
    let p = ryueda::project::Project::load(&dir).unwrap();
    let personal = json!({"bus_straight": {"what": "w", "select": {"kind": "bus"},
        "require": {"drawn_as": "bus"}}});
    let l = Layers::of(&p, Some(&personal));
    let ids: Vec<&str> = l.rules.iter().map(|r| r.full.as_str()).collect();
    assert_eq!(
        ids,
        [
            "org:active_low_n",
            "lib/parts:vdd_decoupling",
            "project:led_left",
            "me:bus_straight"
        ]
    );
    assert_eq!(l.rules[1].implied_libcomp.as_deref(), Some("parts/*"));
    assert_eq!(
        l.rules[1].path,
        "../parts/library/rules/vdd_decoupling.json"
    );
    assert_eq!(l.rules[3].severity, Severity::Preference);
    assert!(l.faults.is_empty(), "{:?}", l.faults);
}

#[test]
fn a_rule_that_doesnt_judge_is_left_out_with_its_pointer() {
    let dir = fixture::with_layers();
    fixture::write(
        &dir,
        "rules/bad.json",
        &fixture::rule(
            "other",
            json!({"what": "w", "select": {"kind": "track"},
            "require": {"name": "*"}}),
        ),
    );
    let p = ryueda::project::Project::load(&dir).unwrap();
    let l = Layers::of(&p, None);
    assert!(l.get("project:bad").is_none());
    let at: Vec<(&str, &str)> = l
        .faults
        .iter()
        .map(|f| {
            (
                f.error.details["pointer"].as_str().unwrap(),
                f.error.details["path"].as_str().unwrap(),
            )
        })
        .collect();
    assert!(at.contains(&("/require/name", "rules/bad.json")), "{at:?}");
    assert!(at.contains(&("/id", "rules/bad.json")), "{at:?}");
    assert!(
        l.faults
            .iter()
            .all(|f| f.error.code == ryueda::error::Code::RuleInvalid)
    );
}

#[test]
fn a_user_rules_weight_and_severity_come_from_lint_json_unless_locked() {
    use ryueda::error::Code;
    let dir = fixture::with_layers();
    std::fs::write(
        dir.join("lint.json"),
        r#"{"kind":"ryueda.lint","format":1,
        "weights":{"project:led_left":7,"project:gone":2},
        "severity":{"org:active_low_n":"off","lib/parts:vdd_decoupling":"off"}}"#,
    )
    .unwrap();
    fixture::lock_org(&dir, &["lint.rules.org:active_low_n"]);
    let parts = dir
        .parent()
        .unwrap()
        .join("parts/library/rules/vdd_decoupling.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&parts).unwrap()).unwrap();
    v["mandatory"] = json!(true);
    fixture::write(&dir, "../parts/library/rules/vdd_decoupling.json", &v);
    let p = ryueda::project::Project::load(&dir).unwrap();
    assert!(p.lint.faults.is_empty(), "{:?}", p.lint.faults);
    let l = Layers::of(&p, None);
    let by = |id: &str| l.get(id).unwrap();
    assert_eq!(by("project:led_left").weight, 7);
    // Locked: the rule's own.
    assert_eq!(by("org:active_low_n").severity, Severity::Warning);
    assert!(by("org:active_low_n").locked);
    // Mandatory: likewise.
    assert_eq!(by("lib/parts:vdd_decoupling").severity, Severity::Warning);
    let locked: Vec<&str> = l
        .faults
        .iter()
        .filter(|f| f.error.code == Code::StyleLocked)
        .map(|f| f.error.details["lock"].as_str().unwrap())
        .collect();
    assert_eq!(
        locked,
        [
            "lint.rules.org:active_low_n",
            "lint.rules.lib/parts:vdd_decoupling"
        ]
    );
    let gone = l
        .faults
        .iter()
        .find(|f| f.error.code == Code::InvalidDocument)
        .unwrap();
    assert_eq!(gone.error.details["pointer"], "/weights/project:gone");
}

#[test]
fn a_blocks_subjects_carry_their_facts() {
    use ryueda::query::Kind;
    use ryueda::rulelang::Subjects;
    let (p, b, laid, nl) = fixture::rp2040_laid("mitayi");
    let s = Subjects::of(&p, &b, &laid, &nl);
    let comp = |name: &str| {
        s.items
            .iter()
            .find(|x| x.kind == Some(Kind::Component) && x.name == name)
            .unwrap()
    };
    let u3 = comp("U3");
    assert_eq!(u3.libcomp.as_deref(), Some("self/rp2040_rp2040"));
    assert_eq!(u3.occurrences.len(), 1);
    match u3.attrs.0.get("pins") {
        Some(ryueda::rulelang::cmp::Attr::Count(n)) => assert!(*n >= 56, "{n}"),
        a => panic!("{a:?}"),
    }
    let c = s
        .items
        .iter()
        .find(|x| x.kind == Some(Kind::Component) && x.idiom.iter().any(|i| i == "decoupling"))
        .unwrap();
    assert!(c.sheet.is_some(), "{c:?}");
    let iovdd: Vec<_> = s
        .items
        .iter()
        .filter(|x| x.kind == Some(Kind::Pin) && x.pin_name.as_deref() == Some("IOVDD"))
        .collect();
    assert!(iovdd.len() >= 5, "{}", iovdd.len());
    assert!(
        iovdd
            .iter()
            .all(|x| x.key.starts_with("u3/") && x.occ_pins.len() == 1)
    );
    assert!(s.items.iter().any(|x| x.kind == Some(Kind::Sheet)));
    let ss = s
        .items
        .iter()
        .find(|x| x.kind == Some(Kind::Net) && x.name == "QSPI_SS")
        .unwrap();
    assert_eq!(ss.flat_nets.len(), 1);
    // Every key is one item's.
    let keys: std::collections::BTreeSet<&str> = s.items.iter().map(|x| x.key.as_str()).collect();
    assert_eq!(keys.len(), s.items.len());
}

fn rule(v: serde_json::Value) -> ryueda::rulelang::rule::Rule {
    serde_json::from_value(v).unwrap()
}

#[test]
fn a_decoupling_rule_finds_the_pin_without_a_cap() {
    use ryueda::rulelang::{Effective, judge_one};
    let (p, b, laid, nl) = fixture::rp2040_laid("mitayi");
    let r = rule(json!({"id": "vdd_cap", "what": "Each IOVDD has 100 nF",
        "select": {"all": [{"kind": "pin"}, {"pin_name": "IOVDD"}]},
        "require": {"part_on_net": {"category": "capacitor", "to": "ground", "min": "100nF"}}}));
    let got = judge_one(&p, &b, &laid, &nl, &Effective::project(r));
    assert!(
        got.is_empty(),
        "the RP2040's IOVDD pins are decoupled: {got:?}"
    );
    // RUN's one capacitor is C19 (1 uF): without it, RUN has none.
    let run = rule(json!({"id": "run_cap", "what": "RUN has 1 uF to ground",
        "select": {"all": [{"kind": "pin"}, {"pin_name": "RUN"}, {"libcomp": "self/rp2040*"}]},
        "require": {"part_on_net": {"category": "capacitor", "to": "ground", "min": "1uF"}}}));
    let got = judge_one(&p, &b, &laid, &nl, &Effective::project(run.clone()));
    assert!(got.is_empty(), "{got:?}");
    let (p2, b2, laid2, nl2) = fixture::rp2040_laid_without("mitayi", "C19");
    let got = judge_one(&p2, &b2, &laid2, &nl2, &Effective::project(run));
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(
        got[0].message.contains("(RUN)") && got[0].refs[0].starts_with("u3/"),
        "{got:?}"
    );
    assert_eq!(got[0].code, "user_run_cap");
    assert_eq!(got[0].details["rule"], "project:run_cap");
}

#[test]
fn naming_rules_find_names() {
    use ryueda::rulelang::{Effective, judge_one};
    let (p, b, laid, nl) = fixture::rp2040_laid("mitayi");
    let r = |req| {
        Effective::project(rule(json!({"id": "n", "what": "w",
            "select": {"kind": "net"}, "require": req})))
    };
    let all = judge_one(&p, &b, &laid, &nl, &r(json!({"name": "/^[A-Z0-9_]+$/"})));
    assert!(all.iter().all(|f| !f.refs.is_empty()));
    let none = judge_one(&p, &b, &laid, &nl, &r(json!({"name": "*"})));
    assert!(none.is_empty(), "{none:?}");
    let low = judge_one(&p, &b, &laid, &nl, &r(json!({"naming": "active_low"})));
    // RUN is active low on the RP2040, written without ~{}.
    assert!(
        low.iter()
            .any(|f| f.message.contains("RUN") && f.message.contains("~{RUN}")),
        "{low:?}"
    );
    assert!(low.iter().all(|f| f.details["why"].is_string()));
}

#[test]
fn an_active_low_name_is_held_to_the_standards_form() {
    use ryueda::rulelang::judge::active_low_fault;
    use ryueda::standards::ActiveLow;
    assert_eq!(active_low_fault("~{RESET}", ActiveLow::Overline), None);
    assert_eq!(active_low_fault("RESET_N", ActiveLow::SuffixN), None);
    assert_eq!(
        active_low_fault("RESET_N", ActiveLow::Overline).as_deref(),
        Some("write it ~{RESET}")
    );
    assert!(active_low_fault("QSPI_SS", ActiveLow::Overline).is_some());
    assert_eq!(active_low_fault("SDA", ActiveLow::Overline), None);
}

#[test]
fn a_decoupling_left_of_its_ic_rule_judges_the_layout() {
    use ryueda::rulelang::{Effective, judge_one};
    let (p, b, laid, nl) = fixture::rp2040_laid("mitayi");
    let r = |req| {
        Effective::project(rule(json!({"id": "dec", "what": "w",
            "select": {"all": [{"kind": "component"}, {"idiom": "decoupling"}]}, "require": req})))
    };
    let decoupling = laid.outcome.idioms.len();
    assert!(decoupling > 0);
    for side in ["left", "right", "above", "below"] {
        let got = judge_one(
            &p,
            &b,
            &laid,
            &nl,
            &r(json!({"position": {"of": {"name": "U3"}, "side": side}})),
        );
        for f in &got {
            assert_eq!(f.details["instruction"]["op"], "beside", "{f:?}");
            assert!(f.details["why"].is_string(), "{f:?}");
            // The finding's instruction is one the layout really breaks.
            let ins: ryusch::layout::Instruction =
                serde_json::from_value(f.details["instruction"].clone()).unwrap();
            assert!(ryusch::instr::judge(&laid.built.input, &laid.outcome.layout, &ins).is_err());
            assert_eq!(f.fixes, vec![vec![ins]]);
        }
    }
    // A part is turned as the layout turned it, and on its own sheet.
    let orient = judge_one(&p, &b, &laid, &nl, &r(json!({"orient": {"rotation": 0}})));
    let turned = judge_one(&p, &b, &laid, &nl, &r(json!({"orient": {"rotation": 270}})));
    assert!(orient.len() + turned.len() > 0);
    let sheet = judge_one(&p, &b, &laid, &nl, &r(json!({"on_sheet": "*"})));
    assert!(sheet.is_empty(), "{sheet:?}");
    let nowhere = judge_one(&p, &b, &laid, &nl, &r(json!({"on_sheet": "nowhere"})));
    assert!(!nowhere.is_empty() && nowhere.iter().all(|f| f.fixes.is_empty()));
}

#[test]
fn text_rules_read_the_drawn_text() {
    use ryueda::rulelang::judge::{is_rkm, is_si};
    use ryueda::rulelang::{Effective, judge_one};
    for v in ["4k7", "100n", "4u7", "0R", "10uF", "1k"] {
        assert!(is_rkm(v), "{v}");
    }
    for v in ["4.7uF", "0.1uF", "4.7k", "100 nF", "k7"] {
        assert!(!is_rkm(v), "{v}");
    }
    assert!(is_si("4.7uF", Some("capacitor")) && !is_si("4u7", Some("capacitor")));
    let (p, b, laid, nl) = fixture::rp2040_laid("mitayi");
    let r = |sel, req| {
        Effective::project(rule(
            json!({"id": "t", "what": "w", "select": sel, "require": req}),
        ))
    };
    let caps = json!({"all": [{"kind": "component"}, {"category": "capacitor"}]});
    let rkm = judge_one(
        &p,
        &b,
        &laid,
        &nl,
        &r(caps.clone(), json!({"value_format": "rkm"})),
    );
    assert!(!rkm.is_empty());
    assert!(
        rkm.iter()
            .all(|f| f.details["value"].as_str().is_some_and(|v| v.contains('.'))),
        "{rkm:?}"
    );
    let big = judge_one(
        &p,
        &b,
        &laid,
        &nl,
        &r(
            json!({"kind": "component"}),
            json!({"text_size": {"min": "5mm"}}),
        ),
    );
    assert!(!big.is_empty());
    assert!(big.iter().all(|f| f.details["size"].is_string()));
    let small = judge_one(
        &p,
        &b,
        &laid,
        &nl,
        &r(
            json!({"kind": "component"}),
            json!({"text_size": {"max": "5mm"}}),
        ),
    );
    assert!(small.is_empty(), "{small:?}");
    let across = judge_one(
        &p,
        &b,
        &laid,
        &nl,
        &r(json!({"kind": "label"}), json!({"label_reads": "across"})),
    );
    assert!(across.is_empty(), "ryusch draws labels across: {across:?}");
}

#[test]
fn findings_carry_their_rule_and_cost_their_sheet() {
    use ryueda::rulelang::{Effective, judge_block, scored};
    let (p, b, laid, nl) = fixture::rp2040_laid("mitayi");
    let mut l = Layers::default();
    l.rules.push(Effective::with_weight(
        rule(
            json!({"id": "every_net", "what": "Nets are named NET", "why": "test",
            "fix": "rename", "select": {"kind": "net"}, "require": {"name": "NET"}}),
        ),
        3,
    ));
    // Since ryueda 18.E judge_block also judges the built-in correctness
    // rules, so the baseline is the block judged with no user rule: the
    // lint's and the built-ins' penalties, and the built-ins' findings.
    // Since ryueda 26.A it returns findings only, and the scores are the
    // lint's with their points added (`scored`).
    let lint = ryusch::lint::lint_with(&laid.built.input, &laid.outcome, &Default::default()).1;
    let builtin = judge_block(&p, &b, &laid, &nl, &Layers::default());
    let base = scored(lint.clone(), &builtin);
    assert!(
        builtin
            .iter()
            .all(|f| ryueda::correct::rule(&f.code).is_some()),
        "{builtin:?}"
    );
    for (a, b) in base.iter().zip(&lint) {
        let points: i64 = builtin
            .iter()
            .filter(|f| f.sheet == a.sheet)
            .map(|f| f.points)
            .sum();
        assert_eq!(a.penalty, b.penalty + points, "{}", a.sheet);
    }
    let found = judge_block(&p, &b, &laid, &nl, &l);
    let scores = scored(lint.clone(), &found);
    let user: Vec<_> = found
        .iter()
        .filter(|f| f.code.starts_with("user_"))
        .collect();
    assert_eq!(found.len(), user.len() + builtin.len());
    let f = user[0];
    assert_eq!(f.code, "user_every_net");
    assert_eq!(f.details["rule"], "project:every_net");
    assert_eq!(f.details["layer"], "project");
    assert_eq!(
        (f.what.as_str(), f.why.as_str(), f.fix.as_str()),
        ("Nets are named NET", "test", "rename")
    );
    assert_eq!(f.points, 3);
    assert!(found.iter().all(|f| !f.sheet.is_empty()));
    let on = |sheet: &str| user.iter().filter(|f| f.sheet == sheet).count() as i64;
    for (a, b) in scores.iter().zip(&base) {
        assert_eq!(a.penalty, b.penalty + 3 * on(&a.sheet), "{}", a.sheet);
    }
    // A personal rule's findings cost nothing; an off rule judges nothing.
    let mut me = l.clone();
    me.rules[0].severity = ryueda::rulelang::rule::Severity::Preference;
    let found = judge_block(&p, &b, &laid, &nl, &me);
    let scores = scored(lint.clone(), &found);
    assert!(found.len() > builtin.len());
    assert_eq!(scores[0].penalty, base[0].penalty);
    me.rules[0].severity = ryueda::rulelang::rule::Severity::Off;
    assert_eq!(judge_block(&p, &b, &laid, &nl, &me), builtin);
}

/// A checklist as review rules finds what the checklist did: the same
/// codes, IDs, references and messages.
#[test]
fn a_checklist_is_review_rules_with_the_same_findings() {
    use ryueda::dreview::{checklist, model::Model};
    use ryueda::rulelang::review::{as_rules, judge_review};
    let dir = fixture::project("rp2040");
    fixture::write(
        &dir,
        "review/checklists/power.json",
        &json!({"kind": "ryueda.checklist", "format": 1, "name": "Power", "checks": [
            {"id": "iovdd", "message": "IOVDD wants 100 nF", "select": {"pin_name": "IOVDD"},
             "require": {"part_on_net": {"category": "capacitor", "to": "ground", "min": "100nF"}}},
            {"id": "huge", "message": "VDD wants 1 F", "select": {"pin_type": "power_in"},
             "require": {"part_on_net": {"category": "capacitor", "to": "ground", "min": "1F"}}},
            {"id": "run", "message": "RUN pulled to 3V3", "select": {"pin_name": "RUN"},
             "require": {"pulled_to": {"rail": "3V3"}}},
            {"id": "caps", "message": "Caps under 10 uF", "select": {"category": "capacitor", "refdes": "C1*"},
             "require": {"value": {"param": "value", "max": "4.7uF"}}},
            {"id": "qspi", "message": "QSPI nets pulled", "select": {"net_class": "qspi"},
             "require": {"pulled_to": {"rail": "3V3"}}}]}),
    );
    let p = ryueda::project::Project::load(&dir).unwrap();
    let d = p.conn.designs.keys().next().unwrap().clone();
    let nl = ryueda::netlist::flatten(&p, &d).unwrap();
    let m = Model::new(&p, &nl);
    let (id, l) = p.checklists.iter().next().unwrap();
    let c = l.item.as_ref().unwrap();
    let (before, cov0) = checklist::run(&d, &m, id, c);
    let rules = as_rules(c);
    assert!(
        rules
            .iter()
            .all(|r| r.when == ryueda::rulelang::rule::When::Review)
    );
    assert!(
        rules
            .iter()
            .all(|r| ryueda::rulelang::rule::judge(r).is_empty()),
        "{rules:?}"
    );
    let (after, cov1) = judge_review(&d, &m, id.as_str(), &rules);
    assert!(!before.is_empty());
    assert_eq!(before, after, "the same codes, IDs, refs and messages");
    assert_eq!(cov0, cov1);
}

/// A library's review rule is a checklist named by its layer, judging
/// only that library's components.
#[test]
fn a_librarys_review_rule_lists_and_finds_in_review() {
    let dir = fixture::with_layers();
    fixture::write(
        &dir,
        "../parts/library/rules/big_caps.json",
        &fixture::rule(
            "big_caps",
            json!({"what": "Caps are 1 F", "when": "review",
            "select": {"all": [{"kind": "component"}, {"category": "capacitor"}]},
            "require": {"value": {"param": "value", "min": "1F"}}}),
        ),
    );
    fixture::write(
        &dir,
        "rules/big_caps.json",
        &fixture::rule(
            "big_caps",
            json!({"what": "Caps are 1 F", "when": "review",
            "select": {"all": [{"kind": "component"}, {"category": "capacitor"}]},
            "require": {"value": {"param": "value", "min": "1F"}}}),
        ),
    );
    let p = ryueda::project::Project::load(&dir).unwrap();
    let d = p.conn.designs.keys().next().unwrap().clone();
    let nl = ryueda::netlist::flatten(&p, &d).unwrap();
    let (found, _) = ryueda::dreview::checklists(&p, &d, &nl, None);
    let of = |layer: &str| {
        found
            .iter()
            .filter(|f| f.details["checklist"] == layer)
            .count()
    };
    // The breakout's capacitors are the project's own: the library's
    // rule judges none of them.
    assert!(of("project") > 0, "{found:?}");
    assert_eq!(of("lib/parts"), 0);
    let listed = ryueda::dreview::checklist_list(&p);
    let rules: Vec<&str> = listed["rules"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["rule"].as_str().unwrap())
        .collect();
    assert_eq!(rules, ["lib/parts:big_caps", "project:big_caps"]);
}

#[test]
fn rule_bytes_judge_or_refuse_the_same_twice() {
    let mut judged = 0;
    for seed in 0u8..64 {
        let bytes: Vec<u8> = (0..200)
            .map(|i| seed.wrapping_mul(31).wrapping_add(i as u8))
            .collect();
        let a = ryueda::rulelang::fuzz::rule_bytes(&bytes);
        let b = ryueda::rulelang::fuzz::rule_bytes(&bytes);
        assert_eq!(a, b);
        assert_ne!(a, "no fixture");
        judged += usize::from(a.starts_with('{'));
    }
    assert!(judged > 0, "some drawn rules judge");
    // And a board's (ryueda 16.I): those that stand find something of the
    // buck, some of them.
    let (mut stood, mut found) = (0, 0);
    for seed in 0u32..200 {
        let mut x = seed.wrapping_mul(0x9E37_79B9) | 1;
        let mut bytes = vec![0xffu8];
        bytes.extend((0..12).map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 8) as u8
        }));
        let a = ryueda::rulelang::fuzz::rule_bytes(&bytes);
        assert_eq!(a, ryueda::rulelang::fuzz::rule_bytes(&bytes));
        assert_ne!(a, "no fixture");
        stood += usize::from(a.starts_with('['));
        found += usize::from(a.starts_with("[{") || a.starts_with("[\n"));
    }
    assert!(stood > 20 && found > 5, "{stood} stood, {found} found");
    let json = br#"{"id": "x", "what": "w", "select": {"kind": "net"}, "require": {"name": "*"}}"#;
    assert!(ryueda::rulelang::fuzz::rule_bytes(json).starts_with('{'));
}
