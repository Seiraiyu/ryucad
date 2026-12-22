//! `import check` (design 734): what a mapping would read from a source,
//! row by row, every refusal at its row and column, before anything is
//! written.

use crate::error::{Code, Error, Result};
use crate::session::Session;
use serde_json::{Value, json};
use std::path::Path;

pub const SCHEMA: u64 = 1;

pub fn check(
    session: &mut Session,
    name: &str,
    file: &Path,
    limit: Option<usize>,
) -> Result<Value> {
    let p = super::prepare(session, name, file)?;
    let used = p.mapping.columns();
    let unread: Vec<&String> = p
        .table
        .columns
        .iter()
        .filter(|c| !used.contains(c.as_str()))
        .collect();
    let shown: Vec<Value> = p
        .rows
        .iter()
        .take(limit.unwrap_or(100))
        .map(|r| {
            let mut v = json!({"row": r.record.at, "key": r.record.key, "values": r.values});
            if !r.extra.is_empty() {
                v["extra"] = json!(r.extra);
            }
            for (k, x) in [
                ("parent", &r.record.parent),
                ("quantity", &r.record.quantity),
                ("find", &r.record.find),
                ("refdes", &r.record.refdes),
            ] {
                if let Some(x) = x {
                    v[k] = json!(x);
                }
            }
            v
        })
        .collect();
    // The rows placed as `import run` plans them (#1163): a BOM row whose
    // parent is no row, a line placed twice, a row reaching another
    // history's item. Refused here at their rows, as run refuses them.
    let mut refusals = json!(p.refusals);
    if p.refusals.is_empty()
        && let Err(e) = super::run::plan(
            &session.snapshot(),
            session.catalogue(),
            &p.config,
            &p.mapping,
            &p.rows,
            None,
            0,
        )
    {
        match e.details.get("refusals") {
            Some(r) if e.code == Code::InvalidDocument => refusals = r.clone(),
            _ => return Err(e),
        }
    }
    let n = refusals.as_array().map_or(0, Vec::len);
    let mut report = json!({
        "schema": SCHEMA,
        "import": name,
        "file": file,
        "columns": p.table.columns,
        "unread_columns": unread,
        "rows": p.rows.len(),
        "shown": shown,
        "refusals": refusals,
    });
    // As `import run` reports them (#1445).
    let incomplete: Vec<Value> = p
        .rows
        .iter()
        .flat_map(|r| r.incomplete.iter().cloned())
        .collect();
    if !incomplete.is_empty() {
        report["aml_incomplete"] = json!({"count": incomplete.len(),
            "first": incomplete.iter().take(limit.unwrap_or(100)).cloned().collect::<Vec<_>>()});
    }
    if n > 0 {
        return Err(Error::new(
            Code::CheckFailed,
            format!("{n} row(s) don't read or place through {name}"),
        )
        .with("report", report));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use crate::proto::Request;
    use crate::server::tests::{ask, catalogue};
    use serde_json::json;

    #[test]
    fn check_reads_every_row_and_refuses_at_row_and_column() {
        let (_d, root) = catalogue();
        std::fs::create_dir_all(root.join("imports")).unwrap();
        std::fs::write(
            root.join("imports/m.json"),
            crate::canonical::to_string(&json!({"format": 1, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "ID",
                "fields": {"number": {"from": "PN"}, "make_buy": {"from": "Src"}}})),
        )
        .unwrap();
        let src = root.join("items.csv");
        std::fs::write(&src, "ID,PN,Src,Note\n1,A-1,buy,hello\n2,A-2,maybe,\n").unwrap();
        let e = ask(
            &root,
            Request::ImportCheck {
                name: "m".into(),
                file: src.display().to_string(),
                limit: None,
            },
        )
        .unwrap_err();
        assert_eq!(e.code, crate::error::Code::CheckFailed);
        let r = &e.details["report"];
        assert_eq!(r["rows"], 1);
        assert_eq!(
            r["shown"][0]["values"],
            json!({"make_buy": "buy", "number": "A-1"})
        );
        assert_eq!(r["shown"][0]["extra"], json!({"Note": "hello"}));
        assert_eq!(r["unread_columns"], json!(["Note"]));
        assert_eq!(
            r["refusals"],
            json!([{"row": 3, "column": "Src", "message": "make_buy \"maybe\" is neither make nor buy; map it with values"}])
        );
        std::fs::write(&src, "ID,PN,Src,Note\n1,A-1,buy,hello\n").unwrap();
        ask(
            &root,
            Request::ImportCheck {
                name: "m".into(),
                file: src.display().to_string(),
                limit: None,
            },
        )
        .unwrap();
        let e = ask(
            &root,
            Request::ImportCheck {
                name: "nope".into(),
                file: src.display().to_string(),
                limit: None,
            },
        )
        .unwrap_err();
        assert_eq!(e.code, crate::error::Code::NotFound);
    }

    /// #1163: check refuses the BOM rows run wouldn't place, at their rows
    /// and the parent column, so check and run never disagree.
    #[test]
    fn check_refuses_the_rows_run_would_not_place() {
        let (_d, root) = catalogue();
        std::fs::create_dir_all(root.join("imports")).unwrap();
        let mapping = |key: &str| {
            crate::canonical::to_string(&json!({"format": 1, "kind": "ryuplm.import",
                "reader": {"type": "csv"}, "key": key,
                "fields": {"number": {"from": "Part Number", "trim": true}},
                "bom": {"parent": "Parent", "quantity": "Qty"}, "numbers": "keep"}))
        };
        std::fs::write(root.join("imports/lo.json"), mapping("Part Number")).unwrap();
        let src = root.join("parts.csv");
        std::fs::write(&src, crate::import::guess::tests::LAMP_CSV).unwrap();
        let file = src.display().to_string();
        let check = || {
            ask(
                &root,
                Request::ImportCheck {
                    name: "lo".into(),
                    file: file.clone(),
                    limit: None,
                },
            )
        };
        let run = |dry_run: bool| {
            ask(
                &root,
                Request::ImportRun {
                    name: "lo".into(),
                    file: file.clone(),
                    dry_run,
                    prefer: None,
                    limit: None,
                    numbers: Default::default(),
                    expected_revision: None,
                },
            )
        };
        let e = check().unwrap_err();
        assert_eq!(e.code, crate::error::Code::CheckFailed, "{e:?}");
        let r = &e.details["report"];
        assert_eq!(r["rows"], 12);
        assert_eq!(r["refusals"].as_array().unwrap().len(), 8, "{r}");
        assert_eq!(
            r["refusals"][0],
            json!({"row": 4, "column": "Parent", "message": "parent \"1\" is no row of this import"})
        );
        let ran = run(true).unwrap_err();
        assert_eq!(
            ran.details["refusals"], r["refusals"],
            "check and run agree"
        );
        // Keyed on the column the parents name, both pass.
        std::fs::write(root.join("imports/lo.json"), mapping("Item No")).unwrap();
        assert_eq!(check().unwrap()["refusals"], json!([]));
        let v = run(false).unwrap();
        assert_eq!(
            (
                v["created"]["count"].clone(),
                v["lines"]["added"]["count"].clone()
            ),
            (json!(12), json!(8)),
            "{v}"
        );
    }
}
