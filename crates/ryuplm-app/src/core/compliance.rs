//! The open item's compliance (design 1028), read from `compliance.show`
//! at the window's day: per regulation its statuses, what is behind them,
//! the unknown children each with Show, and evidence with its validity.

use super::lists::Finding;
use serde_json::Value;

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::to_owned)
}

/// A path below the item, as a person reads it: where it ends, and how
/// many items down. Only items count as levels: an AML entry or a
/// representation at the end is its item's, not a level of its own.
/// Where a path ends and how deep, its last step by number where
/// `numbers` (the answer's `numbers`, #1322) names it.
fn path(v: &Value, numbers: &Value) -> String {
    let p: Vec<&str> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let Some(&end) = p.last() else {
        return "this item".to_owned();
    };
    let last = numbers[end].as_str().unwrap_or(end);
    let levels = p.iter().filter(|s| item_step(s)).count();
    // The whole chain floods the tile: where it ends, and how deep.
    match levels {
        0 => last.to_owned(),
        1 if item_step(end) => last.to_owned(),
        1 => format!("{last}, 1 level down"),
        n => format!("{last}, {n} levels down"),
    }
}

/// Whether a path's step is an item: this catalogue's ID, or another
/// catalogue's `<catalogue>:<ID>`.
fn item_step(s: &str) -> bool {
    item_id(s) || s.rsplit_once(':').is_some_and(|(_, id)| item_id(id))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Unknown {
    /// `item/<id>` when the path ends at one of this catalogue's items:
    /// what Show selects.
    pub item: Option<String>,
    pub path: String,
    pub why: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Evidence {
    /// This catalogue's document ID: what Open opens.
    pub document: Option<String>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reg {
    pub key: String,
    pub title: String,
    pub in_scope: bool,
    pub own: Option<String>,
    pub supplied: Option<String>,
    pub rolled: Option<String>,
    pub effective: String,
    /// `(exemption, path)`.
    pub exemptions: Vec<(String, String)>,
    /// `(name, cas and fraction as one text, path)`.
    pub substances: Vec<(String, String)>,
    pub unknown: Vec<Unknown>,
    pub evidence: Vec<Evidence>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Standing {
    pub regs: Vec<Reg>,
    pub findings: Vec<Finding>,
}

/// Whether `s` is an item ID (13 base32 characters), not an AML entry,
/// another catalogue's item or a representation's child.
fn item_id(s: &str) -> bool {
    s.len() == 13 && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// `e`'s line, judged at `day` (the answer's `as_of`, `YYYY-MM-DD`, which
/// compares as text).
fn evidence(e: &Value, day: Option<&str>) -> Evidence {
    let doc = text(&e["document"]).unwrap_or_default();
    let name = text(&e["number"]).unwrap_or_else(|| doc.clone());
    let validity = match (text(&e["valid_from"]), text(&e["valid_until"]), &e["valid"]) {
        // #1324: when it ended or begins, not only that it isn't valid.
        (_, Some(u), Value::Bool(false)) if day.is_some_and(|d| d > u.as_str()) => {
            format!("expired {u}")
        }
        (Some(f), _, Value::Bool(false)) if day.is_some_and(|d| d < f.as_str()) => {
            format!("not valid until {f}")
        }
        (_, _, Value::Bool(false)) => "not valid on this day".to_owned(),
        (Some(f), Some(u), _) => format!("valid {f} to {u}"),
        (None, Some(u), _) => format!("valid until {u}"),
        (Some(f), None, _) => format!("valid from {f}"),
        (None, None, Value::Null) => "another catalogue's".to_owned(),
        (None, None, _) => "undated".to_owned(),
    };
    Evidence {
        document: (!doc.contains(':')).then_some(doc),
        text: format!("{name}, {validity}"),
    }
}

/// `compliance.show`'s answer.
pub fn read(v: &Value) -> Standing {
    let regs = v["regulations"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| Reg {
            key: text(&r["regulation"]).unwrap_or_default(),
            title: text(&r["title"]).unwrap_or_default(),
            in_scope: r["in_scope"] != false,
            own: text(&r["own"]["status"]),
            supplied: text(&r["supplied"]),
            rolled: text(&r["rolled"]),
            effective: text(&r["effective"]).unwrap_or_else(|| "unknown".into()),
            exemptions: r["exemptions"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|x| {
                    (
                        text(&x["exemption"]).unwrap_or_default(),
                        path(&x["path"], &v["numbers"]),
                    )
                })
                .collect(),
            substances: r["substances"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|x| {
                    let parts: Vec<String> = [&x["name"], &x["cas"], &x["fraction"]]
                        .into_iter()
                        .filter_map(text)
                        .collect();
                    (parts.join(", "), path(&x["path"], &v["numbers"]))
                })
                .collect(),
            unknown: r["unknown"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|x| {
                    let last = x["path"]
                        .as_array()
                        .and_then(|p| p.last())
                        .and_then(Value::as_str);
                    Unknown {
                        item: last.filter(|l| item_id(l)).map(|l| format!("item/{l}")),
                        path: path(&x["path"], &v["numbers"]),
                        why: text(&x["why"]).unwrap_or_default(),
                    }
                })
                .collect(),
            evidence: r["evidence"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|e| evidence(e, v["as_of"].as_str()))
                .collect(),
        })
        .collect();
    Standing {
        regs,
        findings: v["findings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Finding::read)
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_standing_reads_from_compliance_show() {
        let v = json!({"item": "0000000000001", "as_of": "2026-06-15", "regulations": [{
            "regulation": "rohs", "title": "EU RoHS", "in_scope": true,
            "own": {"status": "exempt", "exemptions": ["7(a)"]},
            "supplied": "compliant", "rolled": "unknown", "effective": "exempt",
            "exemptions": [{"exemption": "7(a)", "path": []}],
            "substances": [{"name": "Lead", "cas": "7439-92-1", "fraction": "0.0012", "path": ["0000000000002"]}],
            "unknown": [{"path": ["0000000000003"], "why": "undeclared"},
                        {"path": ["0000000000004", "aml:Acme/1"], "why": "undeclared"}],
            "counts": {"exemptions": 1, "substances": 1, "unknown": 2},
            "aml": [],
            "evidence": [{"document": "0000000000009", "number": "CERT-1", "valid_until": "2026-06-30", "valid": true},
                         {"document": "0123456789abcdef0123456789abcdef:0000000000009", "number": null, "valid": null}]}],
            "findings": [{"severity": "warning", "code": "compliance_evidence_expiring", "message": "m",
                          "details": {"item": "0000000000001", "regulation": "rohs"}}]});
        let s = read(&v);
        assert_eq!(s.regs.len(), 1);
        let r = &s.regs[0];
        assert_eq!(
            (r.key.as_str(), r.title.as_str(), r.effective.as_str()),
            ("rohs", "EU RoHS", "exempt")
        );
        assert_eq!(r.own.as_deref(), Some("exempt"));
        assert_eq!(
            (r.supplied.as_deref(), r.rolled.as_deref()),
            (Some("compliant"), Some("unknown"))
        );
        assert_eq!(r.exemptions, [("7(a)".to_owned(), "this item".to_owned())]);
        assert_eq!(r.substances[0].0, "Lead, 7439-92-1, 0.0012");
        assert_eq!(r.unknown[0].item.as_deref(), Some("item/0000000000003"));
        assert_eq!(r.unknown[1].item, None, "an AML entry, not an item");
        assert_eq!(
            r.unknown[1].path, "aml:Acme/1, 1 level down",
            "the child's AML"
        );
        let deep = json!([
            "0000000000002",
            "0123456789abcdef0123456789abcdef:0000000000003",
            "ryucad"
        ]);
        assert_eq!(path(&deep, &Value::Null), "ryucad, 2 levels down");
        assert_eq!(
            path(&json!(["ryucad"]), &Value::Null),
            "ryucad",
            "this item's own"
        );
        assert_eq!(
            path(&json!(["0000000000002", "0000000000003"]), &Value::Null),
            "0000000000003, 2 levels down"
        );
        assert_eq!(r.substances[0].1, "0000000000002");
        assert_eq!(r.exemptions[0].1, "this item");
        assert_eq!(r.evidence[0].document.as_deref(), Some("0000000000009"));
        assert_eq!(r.evidence[0].text, "CERT-1, valid until 2026-06-30");
        assert_eq!(r.evidence[1].document, None, "another catalogue's: no Open");
        assert_eq!(s.findings.len(), 1);
        assert!(read(&json!({"regulations": []})).regs.is_empty());
    }

    /// #1322: a path ends at a number where the answer names one; an ID
    /// only where there is none.
    #[test]
    fn a_path_ends_at_a_number() {
        let numbers = json!({"0000000000002": "SUB-1", "0000000000003": "SCR-1"});
        let p = json!(["0000000000002", "0000000000003"]);
        assert_eq!(path(&p, &numbers), "SCR-1, 2 levels down");
        assert_eq!(path(&json!(["0000000000002"]), &numbers), "SUB-1");
        assert_eq!(path(&json!(["0000000000004"]), &numbers), "0000000000004");
        let v = json!({"numbers": numbers, "regulations": [{"regulation": "rohs",
            "exemptions": [{"exemption": "7(a)", "path": p}]}]});
        assert_eq!(read(&v).regs[0].exemptions[0].1, "SCR-1, 2 levels down");
    }

    /// #1324: evidence that isn't valid on the day says when it ended (or
    /// begins), which is what a person needs to chase a new certificate.
    #[test]
    fn invalid_evidence_says_its_dates() {
        let at = |day: &str, e: Value| {
            let v = json!({"as_of": day, "regulations": [{"regulation": "rohs", "evidence": [e]}]});
            read(&v).regs[0].evidence[0].text.clone()
        };
        let cert = json!({"document": "0000000000009", "number": "CERT-1",
                          "valid_from": "2026-01-01", "valid_until": "2026-06-30", "valid": false});
        assert_eq!(at("2026-12-03", cert.clone()), "CERT-1, expired 2026-06-30");
        assert_eq!(at("2025-12-01", cert), "CERT-1, not valid until 2026-01-01");
        let undated_day = json!({"document": "0000000000009", "number": "CERT-2", "valid": false});
        assert_eq!(
            at("2026-12-03", undated_day),
            "CERT-2, not valid on this day"
        );
    }
}
