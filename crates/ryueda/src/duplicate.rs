//! Duplicate components in a merge (#1362, ryueda 22.A, report 1392):
//! the same part each side added under its own ID (one library
//! component, one value, the same nets whatever its pin numbers). Both
//! merge as files, and neither side's file is wrong, so nothing else
//! lists them; a settle-only merger can't delete one. Each pair is a
//! `component_redundant` warning (never blocking) whose repairs drop one
//! side's component with what it brought.

use crate::validate::{Sides, item, json_of};
use ryu_session::fresh::Files;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// What makes two components the same part: their library component,
/// value, and nets as a sorted list (pin numbers aside).
fn signature(v: &Value) -> Option<String> {
    let of = v.get("of")?;
    let mut nets: Vec<String> = v["pins"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
        .map(|n| n.to_string())
        .collect();
    nets.sort();
    Some(format!("{of}\u{0}{}\u{0}{}", v["value"], nets.join(",")))
}

/// Each side's components in `merged` that it added: in that side, not
/// in the base, not in the other side. By block, `(id, JSON)`.
fn added(merged: &Files, mine: &Files, other: &Files, base: &Files) -> BTreeMap<String, Vec<(String, Value)>> {
    let mut out: BTreeMap<String, Vec<(String, Value)>> = BTreeMap::new();
    for (p, b) in mine {
        let Some(rest) = p.strip_prefix("blocks/") else { continue };
        let Some((block, file)) = rest.split_once("/components/") else { continue };
        let Some(id) = file.strip_suffix(".json").filter(|f| !f.contains('/')) else { continue };
        if base.contains_key(p) || other.contains_key(p) || merged.get(p) != Some(b) {
            continue;
        }
        if let Some(v) = json_of(b) {
            out.entry(block.to_owned()).or_default().push((id.to_owned(), v));
        }
    }
    out
}

/// The duplicate components of the merge in `merged`: one item per pair,
/// each component in one pair at most, in ID order.
pub(crate) fn find(merged: &Files, sides: &Sides) -> Vec<Value> {
    let ours = added(merged, &sides.ours, &sides.theirs, &sides.base);
    let theirs = added(merged, &sides.theirs, &sides.ours, &sides.base);
    let mut out = Vec::new();
    for (block, mine) in &ours {
        let Some(other) = theirs.get(block) else { continue };
        let mut taken: BTreeSet<&str> = BTreeSet::new();
        for (o, ov) in mine {
            let Some(sig) = signature(ov) else { continue };
            let Some((t, tv)) = other
                .iter()
                .find(|(t, tv)| !taken.contains(t.as_str()) && signature(tv).as_ref() == Some(&sig))
            else {
                continue;
            };
            taken.insert(t);
            let path = |id: &str| format!("blocks/{block}/components/{id}.json");
            let mut refs = vec![format!("{block}/{o}"), format!("{block}/{t}")];
            refs.sort();
            let mut h = blake3::Hasher::new();
            for r in &refs {
                h.update(r.as_bytes());
                h.update(b"\0");
            }
            let hash = h.finalize().to_hex()[..16].to_owned();
            let label = |id: &str, v: &Value| match v["refdes"].as_str() {
                Some(r) => format!("{r} ({id})"),
                None => id.to_owned(),
            };
            let mut files = vec![path(o), path(t)];
            files.sort();
            let mut x = item(
                format!("duplicate:{block}/{hash}"),
                "component_redundant",
                files,
                json!({"block": block, "refs": refs}),
                "both",
                format!(
                    "block {block}: both sides added the same part, ours {} and theirs {} ({}{}): duplicate work? drop one side's",
                    label(o, ov),
                    label(t, tv),
                    ov["of"]["id"].as_str().unwrap_or_default(),
                    ov["value"].as_str().map(|v| format!(", {v}")).unwrap_or_default()
                ),
            );
            x["sides"] = json!({"ours": [path(o)], "theirs": [path(t)]});
            x["components"] = json!({"ours": format!("{block}/{o}"), "theirs": format!("{block}/{t}")});
            out.push(x);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate::Sides;
    use ryu_session::fresh::Files;
    use serde_json::json;

    fn files(list: &[(&str, serde_json::Value)]) -> Files {
        list.iter()
            .map(|(p, v)| (p.to_string(), crate::canonical::to_string(v).into_bytes().into()))
            .collect()
    }

    fn part(of: &str, value: Option<&str>, pins: serde_json::Value) -> serde_json::Value {
        let mut v = json!({"kind": "ryueda.component", "format": 1, "of": {"id": of}, "pins": pins});
        if let Some(x) = value {
            v["value"] = json!(x);
        }
        v
    }

    #[test]
    fn the_same_part_both_sides_added_is_found() {
        let c = |pins| part("c_0_1uf", None, pins);
        let base = files(&[("blocks/b/components/c1.json", c(json!({"1": "vin"})))]);
        let mut ours = base.clone();
        let mut theirs = base.clone();
        // The same capacitor, pins the other way round; a test point twice
        // with different values (not the same part); one only ours added.
        ours.extend(files(&[
            ("blocks/b/components/xq.json", c(json!({"1": {"rail": "gnd"}, "2": {"rail": "v5v"}}))),
            ("blocks/b/components/tpa.json", part("tp", Some("SS"), json!({"1": "ss"}))),
            ("blocks/b/components/r9.json", part("r_1k", None, json!({"1": "fb"}))),
        ]));
        theirs.extend(files(&[
            ("blocks/b/components/c10.json", c(json!({"1": {"rail": "v5v"}, "2": {"rail": "gnd"}}))),
            ("blocks/b/components/tpb.json", part("tp", Some("EN"), json!({"1": "ss"}))),
        ]));
        let mut merged = ours.clone();
        merged.extend(theirs.clone());
        let sides = Sides { base, ours, theirs };
        let found = find(&merged, &sides);
        assert_eq!(found.len(), 1, "{found:?}");
        let x = &found[0];
        assert_eq!(x["kind"], "component_redundant");
        assert!(x["id"].as_str().unwrap().starts_with("duplicate:b/"), "{x}");
        assert_eq!(x["concerns"]["block"], "b");
        assert_eq!(x["concerns"]["refs"], json!(["b/c10", "b/xq"]));
        assert_eq!(x["sides"]["ours"], json!(["blocks/b/components/xq.json"]));
        assert_eq!(x["sides"]["theirs"], json!(["blocks/b/components/c10.json"]));
        // Each side alone: nothing.
        let one = Sides { base: sides.base.clone(), ours: sides.ours.clone(), theirs: sides.base.clone() };
        assert!(find(&sides.ours, &one).is_empty());
    }
}
