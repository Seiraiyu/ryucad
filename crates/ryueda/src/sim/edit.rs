//! Batch edits of a testbench (12.C): `add`, `remove` and `set` ops on
//! its sources, loads, probes, measures, analyses and model files, and
//! `set` on its own fields, applied in order, all or nothing, as a
//! symbol's ops are (`crate::edit`). An op names one member by the
//! collection's singular as its key and the member's ID as its value
//! (`{"op": "remove", "load": "cbus"}`; a model file by its `file`). A
//! member's own fields may share a collection's name (a measure's
//! `analysis`, a probe's or a DC sweep's `source`), so the member an op
//! names is the first of `measure`, `probe`, `analysis`, `load`,
//! `source`, `model` it has, and the rest are fields:
//!
//! - `add` writes the member from the op's other fields, as the file
//!   holds them (`{"op": "add", "probe": "sda", "net": "sda"}`);
//! - `set` changes the fields it gives, `null` removing an optional one
//!   (`{"op": "set", "measure": "rise", "limits": {"max": 1000}}`);
//! - `remove` takes nothing else;
//! - an op naming no member sets the testbench's own `name`, `ground`,
//!   `scope` or `limits` (`{"op": "set", "ground": "rail:gnd"}`).
//!
//! The testbench is read again after every op, so an op that leaves it
//! unreadable is refused at that op's pointer; what [`super::bench::judge`]
//! finds is the caller's to refuse once every op is in.

use super::bench::Bench;
use crate::edit::{only, op_error};
use crate::error::{Code, Error, Result};
use serde_json::{Map, Value};

/// Each collection: the key an op names a member by, the file's list,
/// and the member's own key; in the order an op's member is looked for,
/// those whose members have fields named like a collection first.
pub(super) const COLLECTIONS: [(&str, &str, &str); 7] = [
    ("measure", "measures", "id"),
    ("probe", "probes", "id"),
    ("analysis", "analyses", "id"),
    ("load", "loads", "id"),
    ("source", "sources", "id"),
    ("model", "models", "file"),
    ("node", "nodes", "id"),
];

/// The testbench's own fields a `set` without a member may change.
const OWN: [&str; 4] = ["name", "ground", "scope", "limits"];

/// The fields of the testbench's own that can't be removed.
const REQUIRED: [&str; 2] = ["name", "ground"];

/// `b` with `ops` applied in order, read again after each; its net
/// references without the design's prefix.
pub fn apply(b: &Bench, ops: &[Value]) -> Result<Bench> {
    let mut doc = serde_json::to_value(b).expect("a testbench serialises");
    for (i, op) in ops.iter().enumerate() {
        let o = op
            .as_object()
            .ok_or_else(|| op_error(i, "", "an op is a JSON object"))?;
        let verb = o
            .get("op")
            .and_then(Value::as_str)
            .ok_or_else(|| op_error(i, "op", "op is add, remove or set"))?;
        match COLLECTIONS.iter().find(|(k, _, _)| o.contains_key(*k)) {
            None => own(&mut doc, o, i, verb)?,
            Some(c) => member(&mut doc, o, i, verb, c)?,
        }
        serde_json::from_value::<Bench>(doc.clone()).map_err(|e| {
            op_error(
                i,
                "",
                format!("the testbench doesn't read after this op: {e}"),
            )
        })?;
    }
    let edited: Bench = serde_json::from_value(doc).expect("read after the last op");
    Ok(edited.localised())
}

/// A `set` of the testbench's own fields.
fn own(doc: &mut Value, o: &Map<String, Value>, i: usize, verb: &str) -> Result<()> {
    if verb != "set" {
        return Err(op_error(
            i,
            "op",
            format!(
                "{verb} names a member: one of {}",
                COLLECTIONS.map(|(k, _, _)| k).join(", ")
            ),
        ));
    }
    let mut fields = vec!["op"];
    fields.extend(OWN);
    only(o, i, &fields)?;
    if o.len() == 1 {
        return Err(op_error(
            i,
            "",
            format!("this set changes nothing: give {}", OWN.join(", ")),
        ));
    }
    let d = doc.as_object_mut().expect("a testbench is an object");
    for (k, v) in o.iter().filter(|(k, _)| *k != "op") {
        if v.is_null() {
            if REQUIRED.contains(&k.as_str()) {
                return Err(op_error(i, k, format!("a testbench needs its {k}")));
            }
            d.remove(k);
        } else {
            d.insert(k.clone(), v.clone());
        }
    }
    Ok(())
}

/// An op on a member of a collection.
fn member(
    doc: &mut Value,
    o: &Map<String, Value>,
    i: usize,
    verb: &str,
    (key, list, id_key): &(&str, &str, &str),
) -> Result<()> {
    let id = o
        .get(*key)
        .and_then(Value::as_str)
        .ok_or_else(|| op_error(i, key, format!("{key} names the {key}, as text")))?
        .to_owned();
    let d = doc.as_object_mut().expect("a testbench is an object");
    let items = d
        .entry(list.to_string())
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .expect("a testbench's lists are lists");
    let at = items
        .iter()
        .position(|x| x.get(*id_key).and_then(Value::as_str) == Some(id.as_str()));
    let missing = || {
        Error::new(Code::NotFound, format!("the testbench has no {key} {id}"))
            .with("reference", format!("{key}/{id}"))
            .with("pointer", format!("/ops/{i}/{key}"))
    };
    match verb {
        "add" => {
            if at.is_some() {
                return Err(Error::new(
                    Code::DuplicateId,
                    format!("the testbench has a {key} {id} already"),
                )
                .with("id", &id)
                .with("pointer", format!("/ops/{i}/{key}")));
            }
            let mut m = Map::new();
            m.insert(id_key.to_string(), Value::String(id));
            for (k, v) in o.iter().filter(|(k, _)| *k != "op" && *k != key) {
                if k == id_key {
                    return Err(op_error(i, k, format!("the {key} is named by {key}")));
                }
                m.insert(k.clone(), v.clone());
            }
            items.push(Value::Object(m));
        }
        "remove" => {
            only(o, i, &["op", key])?;
            items.remove(at.ok_or_else(missing)?);
        }
        "set" => {
            let at = at.ok_or_else(missing)?;
            if o.len() == 2 {
                return Err(op_error(i, "", "this set changes nothing"));
            }
            let m = items[at].as_object_mut().expect("members are objects");
            for (k, v) in o.iter().filter(|(k, _)| *k != "op" && *k != key) {
                if k == id_key {
                    return Err(op_error(
                        i,
                        k,
                        format!("a {key}'s {id_key} can't change: remove it and add another"),
                    ));
                }
                if v.is_null() {
                    m.remove(k);
                } else {
                    m.insert(k.clone(), v.clone());
                }
            }
        }
        other => {
            return Err(op_error(
                i,
                "op",
                format!("{other} isn't an op: add, remove or set"),
            ));
        }
    }
    if items.is_empty() {
        d.remove(*list);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::bench::{KIND, tests::i2c};
    use serde_json::json;

    fn bench() -> Bench {
        crate::doc::from_value(i2c(), "sims/x.json", KIND, 1).unwrap()
    }

    fn pointer(e: &Error) -> &str {
        e.details["pointer"].as_str().unwrap_or_default()
    }

    #[test]
    fn ops_add_set_and_remove_members_in_order() {
        let b = apply(
            &bench(),
            &[
                json!({"op": "add", "probe": "scl", "net": "board:scl"}),
                json!({"op": "set", "measure": "rise", "limits": {"max": 300}, "low": null, "high": null}),
                json!({"op": "remove", "load": "cbus"}),
                json!({"op": "add", "model": "ryu_i2c.lib"}),
                json!({"op": "set", "analysis": "tran", "stop": "40 us"}),
                json!({"op": "set", "name": "I2C bus", "scope": "s1"}),
                json!({"op": "add", "analysis": "dc", "kind": "dc", "source": "vdd",
                       "from": "0 V", "to": "3.3 V", "step": "0.1 V"}),
                json!({"op": "add", "measure": "top", "of": "isup", "what": "max",
                       "analysis": "dc", "unit": "mA"}),
            ],
        )
        .unwrap();
        assert_eq!(b.probes[2].id.as_str(), "scl");
        assert_eq!(b.probes[2].net.as_deref(), Some("scl"));
        assert_eq!(b.measures[0].limits.max, Some(300.0));
        assert_eq!((&b.measures[0].low, &b.measures[0].high), (&None, &None));
        assert!(b.loads.is_empty());
        assert_eq!(b.models[0].file, "ryu_i2c.lib");
        assert_eq!(b.analyses[0].stop.as_deref(), Some("40 us"));
        assert_eq!(
            (b.name.as_str(), b.scope.as_deref()),
            ("I2C bus", Some("s1"))
        );
        // A measure naming its analysis, and a sweep its source, are
        // members of measures and analyses.
        assert_eq!(
            b.analyses[1].source.as_ref().map(|s| s.as_str()),
            Some("vdd")
        );
        assert_eq!(b.measures[1].analysis.as_str(), "dc");
        // The file has no empty `loads`.
        assert!(serde_json::to_value(&b).unwrap().get("loads").is_none());
    }

    #[test]
    fn a_bad_op_is_refused_at_its_pointer_and_nothing_changes() {
        let b = bench();
        for (op, code, at) in [
            (
                json!({"op": "add", "probe": "sda", "net": "x"}),
                Code::DuplicateId,
                "/ops/1/probe",
            ),
            (
                json!({"op": "remove", "load": "nope"}),
                Code::NotFound,
                "/ops/1/load",
            ),
            (
                json!({"op": "set", "probe": "sda", "id": "x"}),
                Code::InvalidParam,
                "/ops/1/id",
            ),
            (
                json!({"op": "remove", "probe": "sda", "net": "x"}),
                Code::InvalidParam,
                "/ops/1/net",
            ),
            (
                json!({"op": "set", "probe": "sda", "load": "cbus"}),
                Code::InvalidParam,
                "/ops/1",
            ),
            (
                json!({"op": "add", "ground": "x"}),
                Code::InvalidParam,
                "/ops/1/op",
            ),
            (
                json!({"op": "set", "ground": null}),
                Code::InvalidParam,
                "/ops/1/ground",
            ),
            (
                json!({"op": "set", "design": "x"}),
                Code::InvalidParam,
                "/ops/1/design",
            ),
            (
                json!({"op": "set", "measure": "rise", "what": "nope"}),
                Code::InvalidParam,
                "/ops/1",
            ),
            (
                json!({"op": "move", "probe": "sda"}),
                Code::InvalidParam,
                "/ops/1/op",
            ),
            (json!("add"), Code::InvalidParam, "/ops/1"),
        ] {
            let ops = [json!({"op": "remove", "load": "cbus"}), op.clone()];
            let e = apply(&b, &ops).unwrap_err();
            assert_eq!((e.code, pointer(&e)), (code, at), "{op}");
        }
    }
}
