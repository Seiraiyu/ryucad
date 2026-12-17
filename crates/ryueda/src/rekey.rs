//! Rekeys (ryueda 15.B, design 1366 phase 6): a net's or a rail's ID
//! changed everywhere it is named, as one write. Merge's `clash::follow`
//! (#860) renames most references; [`more`] adds the layout's part keys
//! and bus entries, the style's overrides, boards' channels and waivers,
//! and the records the checks key by finding. The object's own file
//! moves.

use crate::clash::{Renamed, follow};
use crate::session::Session;
use crate::validate::json_of;
use crate::write::Writes;
use ryu_session::fresh::Files;
use serde_json::{Value, json};

/// The project's files as the request sees them: the disk, with what the
/// request (or a batch's earlier ops) has staged over it.
pub(crate) fn files(session: &Session) -> Files {
    let mut f: Files = (*session.files()).clone();
    for (p, b) in session.dry_writes() {
        match b {
            Some(b) => {
                f.insert(p.clone(), b.clone());
            }
            None => {
                f.remove(p);
            }
        }
    }
    f
}

/// The object's own file under its ID `id`.
fn own(what: &Renamed, id: &str) -> String {
    match what {
        Renamed::Net { block, .. } => format!("blocks/{block}/nets/{id}.json"),
        Renamed::Rail { .. } => format!("rails/{id}.json"),
        Renamed::Component { block, .. } => format!("blocks/{block}/components/{id}.json"),
    }
}

/// The writes that rename `what` in `files`: each file that names it,
/// canonical, and the object's own file moved (the old path deleted).
pub(crate) fn writes_over(files: &Files, what: &Renamed) -> Writes {
    let mut w = Writes::default();
    let (old, to) = match what {
        Renamed::Net { old, to, .. }
        | Renamed::Rail { old, to }
        | Renamed::Component { old, to, .. } => (old, to),
    };
    let (from, into) = (own(what, old), own(what, to));
    for (p, b) in files {
        let Some(mut v) = json_of(b) else { continue };
        let mut hit = follow(&mut v, p, what, files);
        hit |= more(&mut v, p, what, files);
        if *p == from {
            w.delete(p.clone());
            w.0.push((into.clone(), Some(crate::canonical::to_string(&v))));
        } else if hit {
            w.0.push((p.clone(), Some(crate::canonical::to_string(&v))));
        }
    }
    w
}

/// Renames `old` to `to` among the keys of the object `v[k]`.
fn rekey_map(v: &mut Value, k: &str, old: &str, to: &str) -> bool {
    let Some(m) = v.get_mut(k).and_then(Value::as_object_mut) else {
        return false;
    };
    match m.remove(old) {
        Some(x) => {
            m.insert(to.to_owned(), x);
            true
        }
        None => false,
    }
}

/// Each string equal to `old` in the array `v[k]`, made `to`.
fn swap_list(v: &mut Value, k: &str, old: &str, to: &str) -> bool {
    let mut hit = false;
    for s in v
        .get_mut(k)
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if s.as_str() == Some(old) {
            *s = json!(to);
            hit = true;
        }
    }
    hit
}

/// `v[k]`, when it is the string `old`, made `to`.
fn swap_field(v: &mut Value, k: &str, old: &str, to: &str) -> bool {
    if v.get(k).and_then(Value::as_str) == Some(old) {
        v[k] = json!(to);
        return true;
    }
    false
}

/// What [`follow`] leaves: a rail's part keys in every layout
/// (`rail:<id>`: placed, text, before, labels, routes, regions' and
/// instructions' parts); nets' and rails' bus entries and instructions'
/// `net`; the style's overrides and rules.
pub(crate) fn more(v: &mut Value, path: &str, what: &Renamed, files: &Files) -> bool {
    let seg: Vec<&str> = path.trim_end_matches(".json").split('/').collect();
    let (key_old, key_to, layout_block) = match what {
        Renamed::Rail { old, to } => (format!("rail:{old}"), format!("rail:{to}"), None),
        Renamed::Net { block, old, to } => (old.clone(), to.clone(), Some(block.as_str())),
        Renamed::Component { .. } => return false,
    };
    let rail = matches!(what, Renamed::Rail { .. });
    let mut hit = false;
    match seg.as_slice() {
        ["blocks", b, "layout"] if layout_block.is_none_or(|lb| lb == *b) => {
            if rail {
                for k in ["placed", "text", "labels", "routes"] {
                    hit |= rekey_map(v, k, &key_old, &key_to);
                }
                if let Some(m) = v.get_mut("before").and_then(Value::as_object_mut) {
                    for x in m.values_mut() {
                        if let Some(o) = x.as_object_mut()
                            && let Some(y) = o.remove(&key_old)
                        {
                            o.insert(key_to.clone(), y);
                            hit = true;
                        }
                    }
                }
                if let Some(m) = v.get_mut("regions").and_then(Value::as_object_mut) {
                    for r in m.values_mut() {
                        hit |= swap_list(r, "parts", &key_old, &key_to);
                    }
                }
            }
            if let Some(m) = v.get_mut("buses").and_then(Value::as_object_mut) {
                for bus in m.values_mut() {
                    for e in bus
                        .get_mut("entries")
                        .and_then(Value::as_array_mut)
                        .into_iter()
                        .flatten()
                    {
                        hit |= swap_field(e, "net", &key_old, &key_to);
                    }
                }
            }
            // Each instruction is `{"op": …, …}` (ryusch::layout::Instruction).
            for i in v
                .get_mut("instructions")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                hit |= swap_field(i, "net", &key_old, &key_to);
                if rail {
                    hit |= swap_list(i, "parts", &key_old, &key_to);
                    for k in ["of", "to"] {
                        hit |= swap_field(i, k, &key_old, &key_to);
                    }
                }
            }
        }
        ["style"] => {
            let (o, t) = match what {
                Renamed::Rail { old, to } => (format!("rail/{old}"), format!("rail/{to}")),
                Renamed::Net { block, old, to } => {
                    (format!("net/{block}/{old}"), format!("net/{block}/{to}"))
                }
                Renamed::Component { .. } => unreachable!("returned above"),
            };
            hit |= rekey_map(v, "overrides", &o, &t);
            if let Renamed::Rail { old, to } = what {
                for r in v
                    .get_mut("rules")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten()
                {
                    if let Some(s) = r.get_mut("select") {
                        hit |= swap_field(s, "rail", old, to);
                    }
                }
            }
        }
        _ => {}
    }
    let _ = files;
    hit
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn files(list: &[(&str, Value)]) -> Files {
        list.iter()
            .map(|(p, v)| {
                (
                    (*p).to_owned(),
                    crate::canonical::to_string(v).into_bytes().into(),
                )
            })
            .collect()
    }

    fn written(w: &Writes) -> BTreeMap<String, Value> {
        w.0.iter()
            .filter_map(|(p, t)| Some((p.clone(), serde_json::from_str(t.as_deref()?).unwrap())))
            .collect()
    }

    #[test]
    fn a_rails_layout_keys_and_style_overrides_follow_it() {
        let f = files(&[
            (
                "blocks/b/layout.json",
                json!({
                    "placed": {"rail:gnd": {"at": [0, 0]}, "r1": {"at": [1, 1]}},
                    "labels": {"rail:gnd": [{"at": [2, 2]}]},
                    "regions": {"x": {"parts": ["rail:gnd", "r1"]}},
                    "instructions": [{"op": "group", "parts": ["rail:gnd"]}]
                }),
            ),
            (
                "style.json",
                json!({"overrides": {"rail/gnd": {"colour": "#000"}, "net/b/sda": {}},
                       "rules": [{"select": {"rail": "gnd"}, "colour": "#111"}]}),
            ),
        ]);
        let what = Renamed::Rail {
            old: "gnd".into(),
            to: "vss".into(),
        };
        let got = written(&writes_over(&f, &what));
        let l = &got["blocks/b/layout.json"];
        assert!(
            l["placed"].get("rail:vss").is_some() && l["placed"].get("rail:gnd").is_none(),
            "{l}"
        );
        assert!(l["labels"].get("rail:vss").is_some(), "{l}");
        assert_eq!(l["regions"]["x"]["parts"], json!(["rail:vss", "r1"]));
        assert_eq!(l["instructions"][0]["parts"], json!(["rail:vss"]));
        let s = &got["style.json"];
        assert!(s["overrides"].get("rail/vss").is_some(), "{s}");
        assert_eq!(s["rules"][0]["select"]["rail"], "vss");
    }

    #[test]
    fn a_nets_pins_ports_buses_and_pair_follow_it_through_clash() {
        let f = files(&[
            (
                "blocks/b/components/r1.json",
                json!({"pins": {"1": "sda", "2": {"rail": "v3v3"}}}),
            ),
            (
                "blocks/b/block.json",
                json!({"buses": {"i2c": {"nets": ["sda", "scl"]}}}),
            ),
            (
                "blocks/b/nets/scl.json",
                json!({"name": "SCL", "pair": {"with": "sda"}}),
            ),
            ("blocks/b/nets/sda.json", json!({"name": "SDA"})),
            (
                "blocks/b/layout.json",
                json!({"buses": {"i2c": {"entries": [{"net": "sda"}]}}}),
            ),
            (
                "style.json",
                json!({"overrides": {"net/b/sda": {"colour": "#f00"}}}),
            ),
        ]);
        let w = writes_over(
            &f,
            &Renamed::Net {
                block: "b".into(),
                old: "sda".into(),
                to: "i2c_sda".into(),
            },
        );
        let paths: Vec<&str> = w.paths();
        assert!(paths.contains(&"blocks/b/nets/i2c_sda.json"), "{paths:?}");
        let del = w.0.iter().find(|(p, _)| p == "blocks/b/nets/sda.json").unwrap();
        assert!(del.1.is_none(), "the old file goes");
        for p in [
            "blocks/b/components/r1.json",
            "blocks/b/block.json",
            "blocks/b/nets/scl.json",
            "blocks/b/layout.json",
            "style.json",
        ] {
            let t =
                w.0.iter()
                    .find(|(q, _)| q == p)
                    .unwrap_or_else(|| panic!("{p}"))
                    .1
                    .clone()
                    .unwrap();
            assert!(t.contains("i2c_sda") && !t.contains("\"sda\""), "{p}: {t}");
        }
    }
}
