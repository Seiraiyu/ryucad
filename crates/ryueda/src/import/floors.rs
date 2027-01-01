//! A board's preset no stricter than its own rules (ryueda 16.J): no
//! imported rule refuses the board. [`fit`] lowers each floor to what the
//! rules hold, and gives a setting the board says nothing of the floor it
//! had, so a scoped rule's lower value loosens nothing else. What is
//! still a fault then (a setting ryueda's rules can't hold) is taken out
//! and named, never left to refuse the import ([`settle`]).

use super::model::{Board, Note};
use crate::board::preset::Preset;
use crate::board::rules::{RuleSet, RulesFile, judge};
use crate::error::Code;
use crate::id::Id;
use std::collections::BTreeSet;

/// KiCad's own least clearance of copper from a hole, for a board that
/// says none.
const HOLE_CLEARANCE_NM: i64 = 250_000;

fn clearances(s: &RuleSet) -> Vec<i64> {
    let mut v: Vec<i64> = s.clearance_nm.into_iter().collect();
    v.extend(s.clearance_by.values());
    v.extend(s.pour.and_then(|p| p.clearance_nm));
    v.extend(s.pour.and_then(|p| p.thermal_gap_nm));
    v.extend(s.pair.and_then(|p| p.gap_nm));
    v.extend(
        s.layers
            .values()
            .filter_map(|l| l.pair.and_then(|p| p.gap_nm)),
    );
    v
}

fn widths(s: &RuleSet) -> Vec<i64> {
    let mut v: Vec<i64> = s.track_width_nm.into_iter().collect();
    v.extend(s.pour.and_then(|p| p.min_width_nm));
    v.extend(s.pour.and_then(|p| p.thermal_spoke_nm));
    v.extend(s.pair.and_then(|p| p.width_nm));
    v.extend(s.layers.values().filter_map(|l| l.track_width_nm));
    v
}

/// The board's preset lowered to its rules.
pub fn fit(b: &mut Board) {
    let sets: Vec<RuleSet> = std::iter::once(&b.rules)
        .chain(b.class_rules.values())
        .chain(b.scoped.values().map(|x| &x.rule.set))
        .cloned()
        .collect();
    let least = |of: &dyn Fn(&RuleSet) -> Vec<i64>| -> i64 {
        sets.iter()
            .flat_map(of)
            .filter(|v| *v >= 0)
            .min()
            .unwrap_or(i64::MAX)
    };
    // The floor `v` meets, and the board's own setting where it has none.
    let lower = |floor: &mut i64, own: &mut Option<i64>, v: i64| {
        if v < *floor {
            own.get_or_insert(*floor);
            *floor = v;
        }
    };
    let (p, own): (&mut Preset, &mut RuleSet) = (&mut b.preset, &mut b.rules);
    lower(
        &mut p.clearance_nm,
        &mut own.clearance_nm,
        least(&clearances),
    );
    lower(
        &mut p.track_width_min_nm,
        &mut own.track_width_nm,
        least(&widths),
    );
    lower(
        &mut p.edge_clearance_nm,
        &mut own.edge_clearance_nm,
        least(&|s| s.edge_clearance_nm.into_iter().collect()),
    );
    let bridge = p.mask_bridge_nm;
    lower(
        &mut p.mask_bridge_nm,
        &mut own.mask_sliver_min_nm,
        least(&|s| s.mask_sliver_min_nm.into_iter().collect()),
    );
    // A sliver rule speaks of the web between two openings, never of a
    // via beside a pad of its own net: that spacing keeps the bridge it
    // had (#2429).
    if p.mask_bridge_nm < bridge {
        own.same_net
            .entry("smd_pad/via".to_owned())
            .or_insert(p.mask_expansion_nm.max(0) + bridge);
    }
    // One floor for each kind of hole, and one setting for them all.
    let hole = least(&|s| s.hole_clearance_nm.into_iter().collect());
    let mut kinds = [
        &mut p.via_hole_clearance_nm,
        &mut p.pth_hole_clearance_nm,
        &mut p.npth_hole_clearance_nm,
    ];
    let most = kinds.iter().map(|k| **k).max().unwrap_or(0);
    if kinds.iter().any(|k| **k > hole) {
        own.hole_clearance_nm
            .get_or_insert(most.min(HOLE_CLEARANCE_NM));
        for k in &mut kinds {
            **k = (**k).min(hole);
        }
        for k in [
            &mut p.inner_via_hole_clearance_nm,
            &mut p.inner_pth_hole_clearance_nm,
        ] {
            *k = k.map(|v| v.min(hole));
        }
    }
    for v in sets.iter().filter_map(|s| s.via) {
        p.drill_min_nm = p.drill_min_nm.min(v.drill_nm);
        p.drill_max_nm = p.drill_max_nm.max(v.drill_nm);
        p.via_diameter_min_nm = p.via_diameter_min_nm.min(v.diameter_nm);
        p.via_annular_ring_min_nm = p
            .via_annular_ring_min_nm
            .min((v.diameter_nm - v.drill_nm) / 2)
            .max(0);
    }
}

/// Takes out of `rules` what the board can't hold, a setting at a time,
/// each said (`not_held`).
pub fn settle(
    rules: &mut RulesFile,
    preset: &Preset,
    classes: &BTreeSet<Id>,
    copper: usize,
    source: &str,
    notes: &mut Vec<Note>,
) {
    // Each pass takes out one setting at least.
    while let Some(f) = judge(rules, preset, classes, copper).into_iter().next() {
        let at = f.error.details["pointer"].as_str().unwrap_or("").to_owned();
        let Some(taken) = without(rules, &at) else {
            // Nothing to take out: the write judges it.
            return;
        };
        let rule = taken.split('/').nth(2).unwrap_or("").to_owned();
        notes.push(
            Note::warning(
                Code::ImportRuleDropped,
                source,
                if taken.starts_with("/defaults") {
                    "the board's rules"
                } else {
                    &rule
                },
                &format!(
                    "{}: ryueda's rules can't hold it, so it is left out and not enforced",
                    f.error.message
                ),
            )
            .with("name", &rule)
            .with("constraint", &taken)
            .with("reason", "not_held"),
        );
    }
}

/// `rules` without what the pointer `at` names, or the least part around
/// it whose loss leaves a rules file: the pointer taken out.
fn without(rules: &mut RulesFile, at: &str) -> Option<String> {
    let whole = serde_json::to_value(&*rules).ok()?;
    let mut at = at.to_owned();
    // A rule whose scope or priority is at fault goes whole.
    let parts: Vec<&str> = at.split('/').collect();
    if parts.get(1) == Some(&"scoped") && parts.get(3).is_some_and(|p| *p != "set") {
        at = parts[..3].join("/");
    }
    loop {
        let (up, key) = at.rsplit_once('/')?;
        let up = up.to_owned();
        let key = key.replace("~1", "/").replace("~0", "~");
        let mut v = whole.clone();
        let gone = match v.pointer_mut(&up) {
            Some(serde_json::Value::Object(o)) => o.remove(&key).is_some(),
            _ => false,
        };
        if gone && let Ok(r) = serde_json::from_value::<RulesFile>(v) {
            *rules = r;
            return Some(at);
        }
        // Never the whole of a section.
        if up.matches('/').count() < 2 {
            return None;
        }
        at = up;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::preset::JLC_2L;
    use serde_json::json;

    fn set(v: serde_json::Value) -> RuleSet {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn a_stated_via_to_pad_spacing_outlives_a_lowered_bridge() {
        // #2429: what the source says of a via beside a pad wins.
        let mut b = Board::empty("b");
        b.preset = JLC_2L.clone();
        b.rules.mask_sliver_min_nm = Some(0);
        b.rules.same_net.insert("smd_pad/via".into(), 60_000);
        fit(&mut b);
        assert_eq!(b.preset.mask_bridge_nm, 0);
        assert_eq!(b.rules.same_net["smd_pad/via"], 60_000);
    }

    #[test]
    fn a_scoped_rules_floor_loosens_nothing_else() {
        let mut b = Board::empty("b");
        let was = b.preset.clone();
        b.class_rules.insert(
            "a".into(),
            set(json!({"clearance_nm": 0, "hole_clearance_nm": 50_000,
                "edge_clearance_nm": 10_000, "track_width_nm": 60_000,
                "via": {"drill_nm": 100_000, "diameter_nm": 150_000}})),
        );
        fit(&mut b);
        let p = &b.preset;
        assert_eq!(
            (p.clearance_nm, p.edge_clearance_nm, p.track_width_min_nm),
            (0, 10_000, 60_000)
        );
        assert_eq!(
            (
                p.via_hole_clearance_nm,
                p.pth_hole_clearance_nm,
                p.npth_hole_clearance_nm
            ),
            (50_000, 50_000, 50_000)
        );
        assert_eq!(
            (
                p.drill_min_nm,
                p.via_diameter_min_nm,
                p.via_annular_ring_min_nm
            ),
            (100_000, 150_000, 25_000)
        );
        // Every other net is held to what it was.
        assert_eq!(b.rules.clearance_nm, Some(was.clearance_nm));
        assert_eq!(b.rules.edge_clearance_nm, Some(was.edge_clearance_nm));
        assert_eq!(b.rules.track_width_nm, Some(was.track_width_min_nm));
        assert_eq!(b.rules.hole_clearance_nm, Some(250_000));
        // A board within its floors is left alone.
        let mut b = Board::empty("b");
        b.rules = set(json!({"clearance_nm": 300_000}));
        let (rules, preset) = (b.rules.clone(), b.preset.clone());
        fit(&mut b);
        assert!(b.rules == rules && b.preset == preset);
    }

    #[test]
    fn a_setting_the_rules_cant_hold_goes_by_name() {
        let mut r: RulesFile = serde_json::from_value(json!({
            "defaults": {"silk_to_mask_nm": -5, "clearance_nm": 1, "track_width_nm": 200_000},
            "scoped": {
                "x": {"priority": 5, "scope": {"kind": "via"},
                      "set": {"connect": {"gap_nm": -1, "spoke_nm": 5}}},
                "y": {"priority": 5, "scope": {"kind": "via"}, "set": {"creepage_nm": 4}},
                "z": {"priority": 7, "scope": {"class": "none"}, "set": {"creepage_nm": 4}}
            }
        }))
        .unwrap();
        let mut notes = Vec::new();
        settle(&mut r, &JLC_2L, &BTreeSet::new(), 2, "main", &mut notes);
        assert!(judge(&r, &JLC_2L, &BTreeSet::new(), 2).is_empty());
        assert_eq!(r.defaults, set(json!({"track_width_nm": 200_000})));
        assert_eq!(r.scoped.len(), 1, "one priority twice, one class unknown");
        assert_eq!(
            r.scoped.values().next().unwrap().set,
            set(json!({"connect": {"spoke_nm": 5}}))
        );
        let mut said: Vec<&str> = notes
            .iter()
            .map(|n| n.0.error.details["constraint"].as_str().unwrap())
            .collect();
        said.sort_unstable();
        assert_eq!(
            said,
            [
                "/defaults/clearance_nm",
                "/defaults/silk_to_mask_nm",
                "/scoped/x/set/connect/gap_nm",
                "/scoped/y",
                "/scoped/z"
            ]
        );
        assert!(
            notes
                .iter()
                .all(|n| n.0.error.details["reason"] == "not_held")
        );
    }
}
