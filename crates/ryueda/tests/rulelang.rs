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
    assert!(at.contains(&("/select", "rules/bad.json")), "{at:?}");
    assert!(at.contains(&("/id", "rules/bad.json")), "{at:?}");
    assert!(
        l.faults
            .iter()
            .all(|f| f.error.code == ryueda::error::Code::RuleInvalid)
    );
}
