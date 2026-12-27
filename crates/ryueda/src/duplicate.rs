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
fn added(
    merged: &Files,
    mine: &Files,
    other: &Files,
    base: &Files,
) -> BTreeMap<String, Vec<(String, Value)>> {
    let mut out: BTreeMap<String, Vec<(String, Value)>> = BTreeMap::new();
    for (p, b) in mine {
        let Some(rest) = p.strip_prefix("blocks/") else {
            continue;
        };
        let Some((block, file)) = rest.split_once("/components/") else {
            continue;
        };
        let Some(id) = file.strip_suffix(".json").filter(|f| !f.contains('/')) else {
            continue;
        };
        if base.contains_key(p) || other.contains_key(p) || merged.get(p) != Some(b) {
            continue;
        }
        if let Some(v) = json_of(b) {
            out.entry(block.to_owned())
                .or_default()
                .push((id.to_owned(), v));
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
        let Some(other) = theirs.get(block) else {
            continue;
        };
        let mut taken: BTreeSet<&str> = BTreeSet::new();
        for (o, ov) in mine {
            let Some(sig) = signature(ov) else { continue };
            let Some((t, tv)) = other.iter().find(|(t, tv)| {
                !taken.contains(t.as_str()) && signature(tv).as_ref() == Some(&sig)
            }) else {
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
                    ov["value"]
                        .as_str()
                        .map(|v| format!(", {v}"))
                        .unwrap_or_default()
                ),
            );
            let id = x["id"].as_str().unwrap_or_default().to_owned();
            x["message"] = json!(settled_by(x["message"].as_str().unwrap_or_default(), &id));
            x["sides"] = json!({"ours": [path(o)], "theirs": [path(t)]});
            x["components"] =
                json!({"ours": format!("{block}/{o}"), "theirs": format!("{block}/{t}")});
            out.push(x);
        }
    }
    out
}

/// Each side's library components in `merged` that it added (in that
/// side, not in the base, not in the other side, unchanged in the
/// merge), `(id, JSON)` in ID order.
fn library_added(
    merged: &Files,
    mine: &Files,
    other: &Files,
    base: &Files,
) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for (p, b) in mine {
        let Some(id) = p
            .strip_prefix("library/components/")
            .and_then(|f| f.strip_suffix(".json"))
            .filter(|f| !f.contains('/'))
        else {
            continue;
        };
        if base.contains_key(p) || other.contains_key(p) || merged.get(p) != Some(b) {
            continue;
        }
        if let Some(v) = json_of(b).filter(|v| v["kind"] == crate::libcomp::KIND) {
            out.push((id.to_owned(), v));
        }
    }
    out
}

/// The users of library component `old` in `files`: each file whose
/// local reference names it, in path order.
pub(crate) fn library_users(files: &Files, old: &str) -> Vec<String> {
    files
        .iter()
        .filter(|(_, b)| {
            json_of(b)
                .is_some_and(|mut v| crate::clash::rename_refs(&mut v, "components", old, "\u{0}"))
        })
        .map(|(p, _)| p.clone())
        .collect()
}

/// Two new library components of one part (ryueda 23.F, #1616): a
/// library component each side added under its own ID, with equal
/// [`crate::libcomp::identity`]. One `same_part` warning per pair, each
/// component in one pair at most, whose repairs `keep_ours` and
/// `keep_theirs` delete the other side's file and point its users at the
/// kept ID. The fuller side's repair comes first where
/// [`crate::libcomp::fuller`] answers.
pub(crate) fn library_find(merged: &Files, sides: &Sides) -> Vec<Value> {
    let ours = library_added(merged, &sides.ours, &sides.theirs, &sides.base);
    let theirs = library_added(merged, &sides.theirs, &sides.ours, &sides.base);
    let mut taken: BTreeSet<&str> = BTreeSet::new();
    let mut out = Vec::new();
    for (o, ov) in &ours {
        let me = crate::libcomp::identity(ov);
        let Some((t, tv)) = theirs
            .iter()
            .find(|(t, tv)| !taken.contains(t.as_str()) && crate::libcomp::identity(tv) == me)
        else {
            continue;
        };
        taken.insert(t);
        let path = |id: &str| format!("library/components/{id}.json");
        let mut files = vec![path(o), path(t)];
        files.sort();
        let mut x = item(
            format!("same_part:{o}/{t}"),
            "same_part",
            files,
            json!({"components": {"ours": o, "theirs": t}}),
            "both",
            format!(
                "both sides added the same part, ours {o} and theirs {t} ({}{}): keep one?",
                ov["symbol"]["id"].as_str().unwrap_or_default(),
                ov["value"]
                    .as_str()
                    .map(|v| format!(", {v}"))
                    .unwrap_or_default()
            ),
        );
        let id = x["id"].as_str().unwrap_or_default().to_owned();
        x["message"] = json!(format!(
            "{} (`ryueda merge resolve {id} --repair keep_ours` or `keep_theirs`; a warning, it never blocks the commit)",
            x["message"].as_str().unwrap_or_default()
        ));
        x["sides"] = json!({"ours": [path(o)], "theirs": [path(t)]});
        x["components"] = json!({"ours": o, "theirs": t});
        let keep = |name: &str, kept: &str, kv: &Value, dropped: &str, dv: &Value| -> Value {
            // What the dropped side has that the kept one doesn't.
            let lost: Vec<String> = crate::libcomp::NOT_IDENTITY
                .iter()
                .filter(|k| !matches!(**k, "format" | "kind"))
                .filter(|k| dv.get(**k).is_some() && dv.get(**k) != kv.get(**k))
                .map(|k| format!("/{k}"))
                .collect();
            let other = if name == "ours" { "theirs" } else { "ours" };
            let users = library_users(merged, dropped);
            let mut writes = vec![json!({"path": path(dropped), "change": "removed"})];
            writes.extend(
                users
                    .iter()
                    .map(|p| json!({"path": p, "change": "changed"})),
            );
            json!({
                "id": format!("keep_{name}"),
                "keep": kept,
                "drop": dropped,
                "summary": format!(
                    "keep {name}' {kept}: {other}' {dropped} goes and its {} user(s) name {kept}{}",
                    users.len(),
                    if lost.is_empty() {
                        String::new()
                    } else {
                        format!(", losing {other}' {}", lost.join(", "))
                    }
                ),
                "writes": writes,
            })
        };
        let ko = keep("ours", o, ov, t, tv);
        let kt = keep("theirs", t, tv, o, ov);
        x["repairs"] = match crate::libcomp::fuller(ov, tv) {
            Some(crate::libcomp::Fuller::Theirs) => json!([kt, ko]),
            _ => json!([ko, kt]),
        };
        out.push(x);
    }
    out
}

/// `drop_ours` and `drop_theirs` for duplicate `x`: that side's
/// component file, its placements that side added on every board, and
/// the tracks that side added that land on the placed part's pads, all
/// removed (the base has none of them). Fewer files first, `drop_theirs`
/// on a tie.
pub(crate) fn plan(
    x: &mut Value,
    merged: &Files,
    sides: &Sides,
    boards: &crate::board::clash::Checks,
) {
    let drop = |name: &str, mine: &Files, other: &Files| -> Value {
        let component = x["components"][name].as_str().unwrap_or_default();
        let (block, id) = component.split_once('/').unwrap_or_default();
        let added = |p: &String| {
            mine.contains_key(p)
                && !other.contains_key(p)
                && !sides.base.contains_key(p)
                && merged.contains_key(p)
        };
        let mut writes = vec![format!("blocks/{block}/components/{id}.json")];
        for p in merged.keys().filter(|p| added(p)) {
            let Some(crate::clash::Collided::Placement { board, occurrence }) =
                crate::clash::collided(p)
            else {
                continue;
            };
            let last = occurrence.rsplit('/').next().unwrap_or_default();
            if last != id || !crate::clash::occurrence_blocks(merged, &occurrence).contains(block) {
                continue;
            }
            writes.push(p.clone());
            let check = crate::id::Id::parse(&board, "board")
                .ok()
                .and_then(|b| boards.get(&b).cloned())
                .and_then(|c| c.ok());
            if let Some(c) = check {
                for t in crate::board::redundant::tracks_on(&c, &occurrence) {
                    let tp = format!("boards/{board}/tracks/{t}.json");
                    if added(&tp) {
                        writes.push(tp);
                    }
                }
            }
        }
        writes.sort();
        writes.dedup();
        json!({
            "id": format!("drop_{name}"),
            "summary": format!("drop {name}' {component} and what it brought ({} file(s)): the other side's stays", writes.len()),
            "writes": writes.iter().map(|p| json!({"path": p, "change": "removed"})).collect::<Vec<_>>(),
        })
    };
    let o = drop("ours", &sides.ours, &sides.theirs);
    let t = drop("theirs", &sides.theirs, &sides.ours);
    let n = |r: &Value| r["writes"].as_array().map_or(0, Vec::len);
    x["repairs"] = if n(&o) < n(&t) {
        json!([o, t])
    } else {
        json!([t, o])
    };
}

/// A duplicate-work warning's message with how to settle it: it is
/// listed under `warnings`, and `merge resolve` takes it by its ID
/// (ryueda 22.A, the second board round).
pub(crate) fn settled_by(message: &str, id: &str) -> String {
    format!(
        "{message} (`ryueda merge resolve {id} --repair drop_ours` or `drop_theirs`; a warning, it never blocks the commit)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate::Sides;
    use ryu_session::fresh::Files;
    use serde_json::json;

    fn files(list: &[(&str, serde_json::Value)]) -> Files {
        list.iter()
            .map(|(p, v)| {
                (
                    p.to_string(),
                    crate::canonical::to_string(v).into_bytes().into(),
                )
            })
            .collect()
    }

    fn part(of: &str, value: Option<&str>, pins: serde_json::Value) -> serde_json::Value {
        let mut v =
            json!({"kind": "ryueda.component", "format": 1, "of": {"id": of}, "pins": pins});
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
            (
                "blocks/b/components/xq.json",
                c(json!({"1": {"rail": "gnd"}, "2": {"rail": "v5v"}})),
            ),
            (
                "blocks/b/components/tpa.json",
                part("tp", Some("SS"), json!({"1": "ss"})),
            ),
            (
                "blocks/b/components/r9.json",
                part("r_1k", None, json!({"1": "fb"})),
            ),
        ]));
        theirs.extend(files(&[
            (
                "blocks/b/components/c10.json",
                c(json!({"1": {"rail": "v5v"}, "2": {"rail": "gnd"}})),
            ),
            (
                "blocks/b/components/tpb.json",
                part("tp", Some("EN"), json!({"1": "ss"})),
            ),
        ]));
        let mut merged = ours.clone();
        merged.extend(theirs.clone());
        let sides = Sides { base, ours, theirs };
        let found = find(&merged, &sides);
        assert_eq!(found.len(), 1, "{found:?}");
        let x = &found[0];
        assert_eq!(x["kind"], "component_redundant");
        assert!(x["id"].as_str().unwrap().starts_with("duplicate:b/"), "{x}");
        // It says how it is settled, though it is listed under warnings
        // (the second board round, ryueda 22.A).
        let how = format!(
            "ryueda merge resolve {} --repair drop_ours",
            x["id"].as_str().unwrap()
        );
        assert!(x["message"].as_str().unwrap().contains(&how), "{x}");
        assert_eq!(x["concerns"]["block"], "b");
        assert_eq!(x["concerns"]["refs"], json!(["b/c10", "b/xq"]));
        assert_eq!(x["sides"]["ours"], json!(["blocks/b/components/xq.json"]));
        assert_eq!(
            x["sides"]["theirs"],
            json!(["blocks/b/components/c10.json"])
        );
        // Each side alone: nothing.
        let one = Sides {
            base: sides.base.clone(),
            ours: sides.ours.clone(),
            theirs: sides.base.clone(),
        };
        assert!(find(&sides.ours, &one).is_empty());
    }

    #[test]
    fn dropping_a_side_takes_its_component_and_placements() {
        let c = part("c_0_1uf", None, json!({"1": "vin"}));
        let place = json!({"kind": "ryueda.placement", "format": 1, "at": [0, 0]});
        let design = json!({"kind": "ryueda.design", "format": 1, "name": "D", "root": "b"});
        let base = files(&[("designs/d.json", design)]);
        let mut ours = base.clone();
        let mut theirs = base.clone();
        ours.extend(files(&[
            ("blocks/b/components/xq.json", c.clone()),
            ("boards/m/placements/xq.json", place.clone()),
        ]));
        theirs.extend(files(&[
            ("blocks/b/components/c10.json", c.clone()),
            ("boards/m/placements/c10.json", place.clone()),
            ("boards/m/placements/other.json", place.clone()),
        ]));
        let mut merged = ours.clone();
        merged.extend(theirs.clone());
        let sides = Sides { base, ours, theirs };
        let mut found = find(&merged, &sides);
        plan(&mut found[0], &merged, &sides, &Default::default());
        let r = &found[0]["repairs"];
        // Equal sizes: theirs dropped first.
        assert_eq!(r[0]["id"], "drop_theirs", "{r}");
        assert_eq!(
            r[0]["writes"],
            json!([
                {"path": "blocks/b/components/c10.json", "change": "removed"},
                {"path": "boards/m/placements/c10.json", "change": "removed"},
            ])
        );
        assert_eq!(r[1]["id"], "drop_ours");
        assert_eq!(r[1]["writes"][1]["path"], "boards/m/placements/xq.json");
    }
}
