//! The merge driver: canonical JSON merged field by field (ryu-git's
//! `value::Walk`), an item's lists entry by entry, records whole, and
//! anything unreadable merged as text with markers.

pub use ryu_git::value::Outcome;
use ryu_git::value::{self as value, Merged, Rules, Walk};
use serde_json::{Map, Value};

/// `previous_numbers` is one value (two sides renumbering is a conflict on
/// `number`); so are a document's `file` and `pin`: a name, size and hash
/// belong together (Decision 11); and each compliance declaration, an
/// item's own or an AML entry's (design 1028): a status, its exemptions
/// and its evidence belong together; and a cost (design 1028): an amount,
/// its currency and per belong together.
fn atom(at: &str) -> bool {
    if matches!(at, "/previous_numbers" | "/file" | "/pin" | "/cost") {
        return true;
    }
    let parts: Vec<&str> = at.split('/').collect();
    matches!(
        parts.as_slice(),
        ["", "compliance", _] | ["", "aml", _, "compliance", _]
    )
}

/// An item's `documents` as a set: an object keyed by reference, for the
/// walk to merge key by key.
fn set_keyed(v: &mut Value) {
    if let Some(Value::Array(a)) = v.get("documents").cloned() {
        let m: Map<String, Value> = a
            .into_iter()
            .filter_map(|x| x.as_str().map(|s| (s.to_owned(), Value::Bool(true))))
            .collect();
        v["documents"] = Value::Object(m);
    }
}

/// The set back as a sorted list, as items write it; gone when empty.
fn set_unkeyed(v: &mut Value) {
    let Some(o) = v.as_object_mut() else { return };
    if let Some(Value::Object(m)) = o.remove("documents") {
        let mut refs: Vec<crate::document::DocRef> = m
            .keys()
            .filter_map(|k| crate::document::DocRef::parse(k))
            .collect();
        refs.sort();
        if !refs.is_empty() {
            o.insert(
                "documents".into(),
                refs.iter().map(|r| Value::from(r.text())).collect(),
            );
        }
    }
}

/// An entry's key in `list`, as `keyed` makes it.
fn key_of(list: &str, e: &Value) -> String {
    match list {
        "aml" => format!(
            "{}/{}",
            ryu_git::value::escape(e["manufacturer"].as_str().unwrap_or("")),
            ryu_git::value::escape(e["mpn"].as_str().unwrap_or(""))
        ),
        "links" => e["product"].as_str().unwrap_or("").to_owned(),
        _ => e["line"].as_str().unwrap_or("").to_owned(),
    }
}

/// The keys of `list` in the side's own array order.
fn order(side: &Value, list: &str) -> Vec<String> {
    side.get(list)
        .and_then(Value::as_array)
        .map(|a| a.iter().map(|e| key_of(list, e)).collect())
        .unwrap_or_default()
}

/// The lists `keyed` made, back as arrays: ours' order, then entries only
/// theirs has in theirs' order (a keyed object's keys come back sorted).
fn unkeyed(v: &mut Value, ours: &Value, theirs: &Value) {
    let Some(o) = v.as_object_mut() else { return };
    for (list, key) in [
        ("aml", None),
        ("links", Some("product")),
        ("bom", Some("line")),
    ] {
        let Some(Value::Object(m)) = o.remove(list) else {
            continue;
        };
        let mut keys = order(ours, list);
        for k in order(theirs, list).into_iter().chain(m.keys().cloned()) {
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
        let mut out = Vec::new();
        for k in keys {
            let Some(mut e) = m.get(&k).cloned() else {
                continue;
            };
            if let Some(x) = e.as_object_mut() {
                match key {
                    Some(name) => {
                        x.insert(name.to_owned(), Value::from(k.clone()));
                    }
                    None => {
                        if let Some((mf, mpn)) = k.split_once('/') {
                            x.insert(
                                "manufacturer".into(),
                                Value::from(ryu_git::value::unescape(mf)),
                            );
                            x.insert("mpn".into(), Value::from(ryu_git::value::unescape(mpn)));
                        }
                    }
                }
            }
            out.push(e);
        }
        if !out.is_empty() {
            o.insert(list.to_owned(), Value::Array(out));
        }
    }
    // Revisions back as arrays (design 935): ours' order, then theirs'
    // new ones, each its label again.
    let labels = |side: &Value, name: &str| -> Vec<String> {
        side.get("source")
            .and_then(|s| s.get(name))
            .and_then(|p| p.get("revisions"))
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|e| e["label"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let Some(Value::Object(src)) = o.get_mut("source") else {
        return;
    };
    for (name, p) in src.iter_mut() {
        let Some(po) = p.as_object_mut() else {
            continue;
        };
        let Some(Value::Object(m)) = po.remove("revisions") else {
            continue;
        };
        let mut keys = labels(ours, name);
        for k in labels(theirs, name).into_iter().chain(m.keys().cloned()) {
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
        let mut out = Vec::new();
        for k in keys {
            let Some(mut e) = m.get(&k).cloned() else {
                continue;
            };
            if let Some(x) = e.as_object_mut() {
                x.insert("label".into(), Value::from(k.clone()));
            }
            out.push(e);
        }
        if !out.is_empty() {
            po.insert("revisions".into(), Value::Array(out));
        }
    }
}

pub fn merge(base: Option<&Value>, ours: &Value, theirs: &Value) -> Merged {
    let kind = ours["kind"].as_str().unwrap_or("").to_owned();
    let mut walk = Walk::new(Rules {
        atom,
        ..Rules::default()
    });
    let prep = |v: &Value| {
        let mut v = v.clone();
        if kind == crate::item::KIND {
            crate::textconv::keyed(&mut v);
            set_keyed(&mut v);
        } else if kind == crate::eco::KIND {
            crate::textconv::eco_keyed(&mut v);
        }
        v
    };
    let (b, o, t) = (base.map(prep), prep(ours), prep(theirs));
    let mut value = match &b {
        None => walk.whole(None, &o, &t),
        Some(b) if ryupdm::git::whole(&kind) => walk.whole(Some(b), &o, &t),
        Some(b) => walk
            .value("", Some(b), Some(&o), Some(&t))
            .unwrap_or(Value::Object(Map::new())),
    };
    if kind == crate::item::KIND {
        unkeyed(&mut value, ours, theirs);
        set_unkeyed(&mut value);
    } else if kind == crate::eco::KIND {
        crate::textconv::eco_unkeyed(&mut value);
    }
    Merged {
        value,
        conflicts: walk.conflicts,
    }
}

/// The newest format this build reads of each kind it merges by value.
fn newest(kind: &str) -> Option<u64> {
    Some(match kind {
        crate::item::KIND => crate::item::FORMAT,
        crate::document::KIND => crate::document::FORMAT,
        crate::eco::KIND => crate::eco::FORMAT,
        crate::catalogue::KIND => crate::catalogue::FORMAT,
        ryupdm::config::KIND => ryupdm::config::FORMAT,
        _ => return None,
    })
}

/// A file's JSON if ryuplm can merge it by value: UTF-8 JSON, an object
/// with a `kind` and a `format`, no conflict record, no format newer than
/// this build reads. It needn't be canonical: the merge compares values
/// and writes the result canonical.
fn readable(bytes: &[u8]) -> Option<Value> {
    let v = crate::canonical::parse(std::str::from_utf8(bytes).ok()?).ok()?;
    if v.get(value::CONFLICTS).is_some() {
        return None;
    }
    let kind = v.get("kind")?.as_str()?;
    let format = v.get("format")?.as_u64()?;
    if newest(kind).is_some_and(|n| format > n) {
        return None;
    }
    Some(v)
}

/// Merges three versions of a file as Git hands them to the driver; an
/// empty base means both sides added it. Files ryuplm reads merge by
/// value and come out canonical: by [`merge`] when all are of one kind,
/// as one value when a side changed the kind,  If any version can't be read they merge as lines, as `git
/// merge-file` does.
pub fn bytes(base: &[u8], ours: &[u8], theirs: &[u8]) -> (Vec<u8>, Outcome) {
    let b = if base.is_empty() {
        Some(None)
    } else {
        readable(base).map(Some)
    };
    if let (Some(b), Some(o), Some(t)) = (b, readable(ours), readable(theirs)) {
        let kinds = [Some(&o), Some(&t), b.as_ref()].map(|v| v.map(|v| v["kind"].clone()));
        let one_kind = kinds.iter().flatten().all(|k| *k == o["kind"]);
        let m = if !one_kind {
            let mut walk = Walk::default();
            let value = walk.whole(b.as_ref(), &o, &t);
            Merged {
                value,
                conflicts: walk.conflicts,
            }
        } else {
            merge(b.as_ref(), &o, &t)
        };
        let outcome = match m.conflicts.len() {
            0 => Outcome::Clean,
            n => Outcome::Conflicts(n),
        };
        return (
            crate::canonical::to_string(&m.to_json()).into_bytes(),
            outcome,
        );
    }
    let (out, n) = value::text(base, ours, theirs);
    (out, Outcome::Text(n))
}

/// The catalogue's files a merge left unresolved, in path order: a
/// conflict record (`conflicts`) the driver wrote, or Git's markers where
/// it merged lines.
pub fn unresolved(root: &std::path::Path) -> Vec<String> {
    crate::session::tracked(root)
        .into_iter()
        .filter(|(rel, _)| {
            let Ok(bytes) = std::fs::read(crate::session::path_of(root, rel)) else {
                return false;
            };
            match std::str::from_utf8(&bytes)
                .ok()
                .and_then(|t| crate::canonical::parse(t).ok())
            {
                Some(v) => v.get(value::CONFLICTS).is_some(),
                None => bytes
                    .split(|b| *b == b'\n')
                    .any(|l| l.starts_with(b"<<<<<<< ") || l == b"<<<<<<<"),
            }
        })
        .map(|(rel, _)| rel)
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn declarations_merge_per_regulation_and_whole() {
        let base = json!({"format": 2, "kind": "ryuplm.item", "number": "A-1",
            "compliance": {"rohs": {"status": "compliant"}, "reach": {"status": "compliant"}}});
        let mut ours = base.clone();
        ours["compliance"]["rohs"] = json!({"status": "exempt", "exemptions": ["7(a)"]});
        let mut theirs = base.clone();
        theirs["compliance"]["reach"] =
            json!({"status": "contains", "substances": [{"name": "Lead"}]});
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(m.value["compliance"]["rohs"]["status"], "exempt");
        assert_eq!(m.value["compliance"]["reach"]["status"], "contains");
        // Two sides changing one declaration: one conflict, at the declaration.
        let mut theirs = base.clone();
        theirs["compliance"]["rohs"] = json!({"status": "compliant", "as_of": "2026-01-01"});
        let m = merge(Some(&base), &ours, &theirs);
        let at: Vec<&str> = m.conflicts.keys().map(String::as_str).collect();
        assert_eq!(at, ["/compliance/rohs"]);
    }

    use super::*;
    use serde_json::json;

    #[test]
    fn a_cost_merges_whole() {
        let base = json!({"format": 2, "kind": "ryuplm.item", "number": "A-1",
            "cost": {"amount": "1", "currency": "USD"}});
        let mut ours = base.clone();
        ours["cost"]["amount"] = json!("2");
        let mut theirs = base.clone();
        theirs["cost"]["currency"] = json!("EUR");
        let m = merge(Some(&base), &ours, &theirs);
        let at: Vec<&str> = m.conflicts.keys().map(String::as_str).collect();
        assert_eq!(at, ["/cost"]);
        // One side alone re-prices: clean.
        let m = merge(Some(&base), &ours, &base);
        assert!(m.conflicts.is_empty());
        assert_eq!(m.value["cost"]["amount"], "2");
    }

    #[test]
    fn documents_merge_as_a_set_and_files_whole() {
        let item = |docs: &[&str]| serde_json::json!({"format": 1, "kind": "ryuplm.item", "number": "A-1", "documents": docs});
        let m = merge(
            Some(&item(&["d1000000000000"])),
            &item(&["d1000000000000", "d2000000000000"]),
            &item(&["d3000000000000"]),
        );
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(
            m.value["documents"],
            serde_json::json!(["d2000000000000", "d3000000000000"])
        );
        let doc = |name: &str, hash: char| {
            let mut v = crate::document::tests::full();
            v["file"]["name"] = serde_json::json!(name);
            v["file"]["blake3"] = serde_json::json!(hash.to_string().repeat(64));
            v
        };
        // Ours renamed the file; theirs changed its bytes: one conflict on
        // /file, never a record with one side's name and the other's hash.
        let m = merge(
            Some(&doc("a.pdf", 'a')),
            &doc("b.pdf", 'a'),
            &doc("a.pdf", 'b'),
        );
        assert_eq!(m.conflicts.len(), 1);
        // Title on one side, bytes on the other: both kept.
        let mut ours = doc("a.pdf", 'a');
        ours["title"] = serde_json::json!("New title");
        let m = merge(Some(&doc("a.pdf", 'a')), &ours, &doc("a.pdf", 'c'));
        assert!(m.conflicts.is_empty());
        assert_eq!(
            (
                m.value["title"].as_str(),
                m.value["file"]["blake3"].as_str().map(|h| &h[..1])
            ),
            (Some("New title"), Some("c"))
        );
    }

    fn text(v: serde_json::Value) -> Vec<u8> {
        crate::canonical::to_string(&v).into_bytes()
    }

    fn base() -> serde_json::Value {
        json!({"format": 1, "kind": "ryuplm.item", "number": "A-1", "name": "Screw",
            "aml": [{"manufacturer": "Acme", "mpn": "S-1", "status": "active"}],
            "bom": [{"line": "0000000000001", "item": "k3v9q2m8x4c1p", "quantity": "1"}]})
    }

    #[test]
    fn items_merge_field_by_field_and_lists_by_key() {
        let mut ours = base();
        ours["name"] = json!("Screw, M3");
        ours["aml"]
            .as_array_mut()
            .unwrap()
            .push(json!({"manufacturer": "Bolt", "mpn": "B-3", "status": "nrnd"}));
        let mut theirs = base();
        theirs["description"] = json!("pan head");
        theirs["bom"][0]["quantity"] = json!("2");
        theirs["bom"]
            .as_array_mut()
            .unwrap()
            .push(json!({"line": "0000000000002", "item": "0000000000009", "quantity": "4"}));
        let (out, outcome) = bytes(&text(base()), &text(ours), &text(theirs));
        assert_eq!(outcome, Outcome::Clean);
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["name"], "Screw, M3");
        assert_eq!(v["description"], "pan head");
        assert_eq!(v["aml"].as_array().unwrap().len(), 2);
        assert_eq!(v["bom"][0]["quantity"], "2");
        assert_eq!(v["bom"][1]["line"], "0000000000002");
        assert!(crate::canonical::is_canonical(
            std::str::from_utf8(&out).unwrap()
        ));
    }

    #[test]
    fn conflicted_files_are_unresolved() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        crate::server::init(root, None).unwrap();
        std::fs::create_dir_all(root.join("items/00")).unwrap();
        let mut v = base();
        v["conflicts"] = json!({"/number": {"ours": "A-2", "theirs": "A-3"}});
        std::fs::write(root.join("items/00/0000000000001.json"), text(v)).unwrap();
        std::fs::write(
            root.join("items/00/0000000000002.json"),
            "<<<<<<< ours\n{}\n=======\n{}\n>>>>>>> theirs\n",
        )
        .unwrap();
        std::fs::write(root.join("items/00/0000000000003.json"), text(base())).unwrap();
        assert_eq!(
            unresolved(root),
            ["items/00/0000000000001.json", "items/00/0000000000002.json"]
        );
    }

    #[test]
    fn one_field_two_ways_is_a_conflict() {
        let mut ours = base();
        ours["number"] = json!("A-2");
        let mut theirs = base();
        theirs["number"] = json!("A-3");
        let (out, outcome) = bytes(&text(base()), &text(ours), &text(theirs));
        assert_eq!(outcome, Outcome::Conflicts(1));
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["conflicts"]["/number"]["ours"], "A-2");
        assert_eq!(v["conflicts"]["/number"]["theirs"], "A-3");
    }

    #[test]
    fn revisions_merge_by_label() {
        let item = |revs: serde_json::Value| {
            json!({"format": 1, "kind": "ryuplm.item", "number": "A-1",
                "source": {"hist": {"key": "A-1", "digest": "ff", "values": {}, "revisions": revs}}})
        };
        let base = item(json!([{"label": "A", "values": {}}]));
        let ours = item(json!([{"label": "A", "state": "Released", "values": {}}]));
        let theirs = item(json!([{"label": "A", "values": {}}, {"label": "B", "values": {}}]));
        let (out, outcome) = bytes(&text(base), &text(ours), &text(theirs));
        assert_eq!(outcome, Outcome::Clean);
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(
            v["source"]["hist"]["revisions"],
            json!([{"label": "A", "state": "Released", "values": {}}, {"label": "B", "values": {}}])
        );
    }

    #[test]
    fn ecos_merge_entry_by_entry() {
        let base = crate::eco::tests::full();
        let mut ours = base.clone();
        ours["affected"][1]["disposition"]["stock"] = serde_json::json!("scrap");
        ours["closes"] = serde_json::json!(["#12", "#99", "acme/widgets#4"]);
        let mut theirs = base.clone();
        theirs["affected"][1]["notes"] = serde_json::json!("Theirs");
        theirs["documents"] = serde_json::json!(["a000000000001", "p4c1k3v9q2m8x"]);
        let m = merge(Some(&base), &ours, &theirs);
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        let e = crate::eco::Eco::from_json(&m.value).unwrap();
        let v = e.to_json();
        assert_eq!(v["affected"][1]["disposition"]["stock"], "scrap");
        assert_eq!(v["affected"][1]["notes"], "Theirs");
        assert_eq!(
            v["closes"],
            serde_json::json!(["#12", "#99", "acme/widgets#4"])
        );
        assert_eq!(
            v["documents"],
            serde_json::json!(["a000000000001", "p4c1k3v9q2m8x"])
        );
        // One field two ways is a conflict.
        let mut a = base.clone();
        a["priority"] = serde_json::json!("low");
        let mut b = base.clone();
        b["priority"] = serde_json::json!("critical");
        assert_eq!(merge(Some(&base), &a, &b).conflicts.len(), 1);
    }
}
