//! `ryuplm git textconv`: a ryuplm file as one sorted line per value, so
//! `git diff` shows what changed as values. A header names the kind and
//! format; an item's lists are keyed by entry (`aml` by maker and part
//! number, `links` by product, `bom` by line ID), so a line names its
//! entry rather than its place. Anything that isn't a ryuplm JSON file
//! comes back as it is.

use serde_json::{Map, Value};

/// The file as text for `git diff`.
pub fn textconv(bytes: &[u8]) -> Vec<u8> {
    let Some(mut v) = std::str::from_utf8(bytes)
        .ok()
        .and_then(|t| crate::canonical::parse(t).ok())
    else {
        return bytes.to_vec();
    };
    let Some(kind) = v.get("kind").and_then(Value::as_str).map(str::to_owned) else {
        return bytes.to_vec();
    };
    if kind == crate::item::KIND {
        keyed(&mut v);
        revision_lines(&mut v);
        // A cost is one line (design 1028).
        if let Some(c) = v
            .get("cost")
            .and_then(|c| crate::cost::Cost::from_json(c, "/cost").ok())
        {
            v["cost"] = Value::String(c.line());
        }
    } else if kind == crate::eco::KIND {
        eco_keyed(&mut v);
    }
    let Some(o) = v.as_object() else {
        return bytes.to_vec();
    };
    let format = v.get("format").map(one).unwrap_or_default();
    let mut lines = Vec::new();
    let mut last = Vec::new();
    let mut body: Map<String, Value> = o
        .iter()
        .filter(|(k, _)| *k != "kind" && *k != "format")
        .map(|(k, x)| (k.clone(), x.clone()))
        .collect();
    // ryupdm's settings and records read as ryupdm writes them.
    let flat = |at: &str, v: &Value, out: &mut Vec<String>| flatten(at, v, out);
    ryupdm::git::textconv(&kind, &mut body, &mut lines, &mut last, &flat);
    flatten("", &Value::Object(body), &mut lines);
    lines.sort();
    let mut out = format!("{kind} format {format}\n");
    for l in lines.into_iter().chain(last) {
        out.push_str(&l);
        out.push('\n');
    }
    out.into_bytes()
}

/// An ECO's lists as objects keyed as the merge keys them: `affected` by
/// part ID (an entry's own `item` or `document` removed, its kind kept as
/// `kind`), each item entry's `rows` by row key; `documents` and `closes`
/// as sets.
pub fn eco_keyed(v: &mut Value) {
    let Some(o) = v.as_object_mut() else { return };
    if let Some(Value::Array(list)) = o.remove("affected") {
        let mut m = Map::new();
        for mut e in list {
            let Some(x) = e.as_object_mut() else { continue };
            let (k, kind) = match (x.remove("item"), x.remove("document")) {
                (Some(Value::String(i)), _) => (i, "item"),
                (_, Some(Value::String(d))) => (d, "document"),
                _ => (format!("#{}", m.len()), "item"),
            };
            x.insert("kind".into(), Value::from(kind));
            if let Some(Value::Array(rows)) = x.remove("rows") {
                let mut rm = Map::new();
                for mut r in rows {
                    let key = r
                        .as_object_mut()
                        .and_then(|y| y.remove("row"))
                        .and_then(|y| y.as_str().map(str::to_owned))
                        .unwrap_or_else(|| format!("#{}", rm.len()));
                    rm.insert(key, r);
                }
                x.insert("rows".into(), Value::Object(rm));
            }
            m.insert(k, e);
        }
        o.insert("affected".into(), Value::Object(m));
    }
    for set in ["documents", "closes"] {
        if let Some(Value::Array(a)) = o.remove(set) {
            let m: Map<String, Value> = a
                .into_iter()
                .filter_map(|x| x.as_str().map(|s| (s.to_owned(), Value::Bool(true))))
                .collect();
            o.insert(set.into(), Value::Object(m));
        }
    }
}

/// [`eco_keyed`] undone: lists again, entries in key order (as the file
/// sorts them), empty lists gone.
pub fn eco_unkeyed(v: &mut Value) {
    let Some(o) = v.as_object_mut() else { return };
    if let Some(Value::Object(m)) = o.remove("affected") {
        let mut out = Vec::new();
        for (k, mut e) in m {
            if let Some(x) = e.as_object_mut() {
                let kind = x
                    .remove("kind")
                    .and_then(|k| k.as_str().map(str::to_owned))
                    .unwrap_or_else(|| "item".into());
                x.insert(kind, Value::from(k));
                if let Some(Value::Object(rm)) = x.remove("rows") {
                    let rows: Vec<Value> = rm
                        .into_iter()
                        .map(|(rk, mut r)| {
                            if let Some(y) = r.as_object_mut() {
                                y.insert("row".into(), Value::from(rk));
                            }
                            r
                        })
                        .collect();
                    if !rows.is_empty() {
                        x.insert("rows".into(), Value::Array(rows));
                    }
                }
            }
            out.push(e);
        }
        if !out.is_empty() {
            o.insert("affected".into(), Value::Array(out));
        }
    }
    for set in ["documents", "closes"] {
        if let Some(Value::Object(m)) = o.remove(set) {
            let list: Vec<Value> = m.keys().map(|k| Value::from(k.clone())).collect();
            if !list.is_empty() {
                o.insert(set.into(), Value::Array(list));
            }
        }
    }
}

/// The item's lists as objects keyed as the merge keys them: `aml` by
/// `<manufacturer>/<mpn>`, `links` by product, `bom` by line ID (the key
/// removed from each entry), so a diff line names its entry.
pub fn keyed(v: &mut serde_json::Value) {
    let Some(o) = v.as_object_mut() else { return };
    for (list, key) in [
        ("aml", None),
        ("links", Some("product")),
        ("bom", Some("line")),
    ] {
        let Some(serde_json::Value::Array(items)) = o.remove(list) else {
            continue;
        };
        let mut m = serde_json::Map::new();
        for mut e in items {
            let k = match key {
                Some(k) => e
                    .as_object_mut()
                    .and_then(|x| x.remove(k))
                    .and_then(|x| x.as_str().map(str::to_owned)),
                None => {
                    let x = e.as_object_mut();
                    x.and_then(|x| {
                        let m = x.remove("manufacturer")?.as_str()?.to_owned();
                        let p = x.remove("mpn")?.as_str()?.to_owned();
                        // Each part escaped as a JSON pointer token (`/` is `~1`),
                        // so the one `/` between them splits back exactly.
                        Some(format!(
                            "{}/{}",
                            ryu_git::value::escape(&m),
                            ryu_git::value::escape(&p)
                        ))
                    })
                }
            };
            m.insert(k.unwrap_or_else(|| format!("#{}", m.len())), e);
        }
        o.insert(list.to_owned(), serde_json::Value::Object(m));
    }
    // A history's revisions by label (design 935), in every import's
    // provenance.
    if let Some(serde_json::Value::Object(src)) = o.get_mut("source") {
        for p in src.values_mut() {
            let Some(po) = p.as_object_mut() else {
                continue;
            };
            let Some(serde_json::Value::Array(revs)) = po.remove("revisions") else {
                continue;
            };
            let mut m = serde_json::Map::new();
            for mut e in revs {
                let k = e
                    .as_object_mut()
                    .and_then(|x| x.remove("label"))
                    .and_then(|x| x.as_str().map(str::to_owned));
                m.insert(k.unwrap_or_else(|| format!("#{}", m.len())), e);
            }
            po.insert("revisions".to_owned(), serde_json::Value::Object(m));
        }
    }
}

/// Each keyed revision as one line, its fields as compact JSON: a legacy
/// revision is one line of a diff (design 935).
fn revision_lines(v: &mut Value) {
    let Some(Value::Object(src)) = v.get_mut("source") else {
        return;
    };
    for p in src.values_mut() {
        if let Some(Value::Object(revs)) = p.get_mut("revisions") {
            for r in revs.values_mut() {
                *r = Value::String(serde_json::to_string(&*r).unwrap_or_default());
            }
        }
    }
}

/// A value on one line: strings bare, arrays of scalars joined by `, `,
/// anything else as compact JSON.
fn one(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) if a.iter().all(|x| !x.is_object() && !x.is_array()) => {
            a.iter().map(one).collect::<Vec<_>>().join(", ")
        }
        other => other.to_string(),
    }
}

/// Every scalar under `v` as `path = value`, objects by key (`a.b`);
/// arrays are one value.
fn flatten(at: &str, v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(o) if !o.is_empty() => {
            for (k, x) in o {
                let path = if at.is_empty() {
                    k.clone()
                } else {
                    format!("{at}.{k}")
                };
                flatten(&path, x, out);
            }
        }
        _ if at.is_empty() => {}
        other => out.push(format!("{at} = {}", one(other))),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_cost_is_one_line() {
        let v = json!({"format": 2, "kind": "ryuplm.item", "number": "A-1",
            "cost": crate::cost::tests::quoted()});
        let out =
            String::from_utf8(super::textconv(crate::canonical::to_string(&v).as_bytes())).unwrap();
        assert!(
            out.contains("cost = 12.50 USD per 100 (2026-11-01, Quote Q-2291)\n"),
            "{out}"
        );
        assert!(!out.contains("cost.amount"), "{out}");
    }

    #[test]
    fn a_declaration_has_a_line_per_field() {
        let v = serde_json::json!({"format": 2, "kind": "ryuplm.item", "number": "A-1",
            "compliance": {"rohs": crate::compliance::tests::exempt()}});
        let out =
            String::from_utf8(super::textconv(crate::canonical::to_string(&v).as_bytes())).unwrap();
        assert!(out.starts_with("ryuplm.item format 2\n"), "{out}");
        assert!(out.contains("compliance.rohs.status = exempt\n"), "{out}");
        assert!(out.contains("compliance.rohs.exemptions = 7(a)\n"), "{out}");
    }

    #[test]
    fn a_document_has_a_line_per_field() {
        let out = String::from_utf8(super::textconv(
            crate::canonical::to_string(&crate::document::tests::full()).as_bytes(),
        ))
        .unwrap();
        assert!(out.starts_with("ryuplm.document format 1\n"), "{out}");
        assert!(out.contains("file.size = 482113\n"), "{out}");
        assert!(out.contains("file.name = Spec A.pdf\n"), "{out}");
        assert!(out.contains("pin.revision = 0B7x\n"), "{out}");
    }

    #[test]
    fn an_item_has_a_line_per_field() {
        let v = json!({"format": 1, "kind": "ryuplm.item", "number": "A-1",
            "aml": [{"manufacturer": "Acme", "mpn": "S-1", "status": "active"}],
            "bom": [{"line": "0000000000001", "item": "k3v9q2m8x4c1p", "quantity": "4"}]});
        let out =
            String::from_utf8(super::textconv(crate::canonical::to_string(&v).as_bytes())).unwrap();
        assert_eq!(
            out,
            "ryuplm.item format 1\n\
             aml.Acme/S-1.status = active\n\
             bom.0000000000001.item = k3v9q2m8x4c1p\n\
             bom.0000000000001.quantity = 4\n\
             number = A-1\n"
        );
        assert_eq!(super::textconv(b"not json"), b"not json");
    }

    #[test]
    fn a_legacy_revision_is_one_line() {
        let v = json!({"format": 1, "kind": "ryuplm.item", "number": "A-1",
            "source": {"hist": {"key": "A-1", "digest": "ff", "values": {"number": "A-1"}, "carried": "B",
                "revisions": [{"label": "A", "date": "2019-03-07", "values": {"number": "A-1"}},
                              {"label": "B", "values": {}}]}}});
        let out =
            String::from_utf8(super::textconv(crate::canonical::to_string(&v).as_bytes())).unwrap();
        assert_eq!(
            out,
            "ryuplm.item format 1\n\
             number = A-1\n\
             source.hist.carried = B\n\
             source.hist.digest = ff\n\
             source.hist.key = A-1\n\
             source.hist.revisions.A = {\"date\":\"2019-03-07\",\"values\":{\"number\":\"A-1\"}}\n\
             source.hist.revisions.B = {\"values\":{}}\n\
             source.hist.values.number = A-1\n"
        );
    }

    #[test]
    fn an_eco_has_a_line_per_value() {
        let out = String::from_utf8(super::textconv(
            crate::canonical::to_string(&crate::eco::tests::full()).as_bytes(),
        ))
        .unwrap();
        assert!(out.starts_with("ryuplm.eco format 1\n"), "{out}");
        assert!(
            out.contains("affected.k3v9q2m8x4c1p.disposition.stock = use_as_is\n"),
            "{out}"
        );
        assert!(
            out.contains(
                "affected.k3v9q2m8x4c1p.rows.own:8x2m4c1pk3v9q.disposition.stock = scrap\n"
            ),
            "{out}"
        );
        assert!(
            out.contains("affected.0000000000009.kind = document\n"),
            "{out}"
        );
        assert!(out.contains("priority = high\n"), "{out}");
    }
}
