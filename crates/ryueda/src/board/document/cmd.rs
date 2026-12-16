//! `ryueda board document …` (design 1357): create, list, show,
//! describe, edit, layout, render, export, delete, rename. Each write is
//! one change, guarded by the board's revision, logged and undoable
//! through the daemon. Documents change no copper, so writes check the
//! revision without running DRC.

use super::build::{Built, Inputs, build, inputs};
use super::{DOCUMENT_KIND, DOCUMENTS, DocOrientation, DocStandard, Document, find, layout};
use crate::board::file::route_path;
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::session::Session;
use crate::write::{Writes, commit};
use serde_json::{Value, json};

fn invalid(message: impl Into<String>, param: &str) -> Error {
    Error::new(Code::InvalidParam, message.into()).with("param", param)
}

/// The board a write names, its revision checked.
fn begin(session: &Session, board: &str, expected: Option<&str>) -> Result<Id> {
    let b = crate::board::cmd::find(session.project(), board)?;
    crate::server::check_revision(&format!("board {}", b.id), &b.revision, expected)?;
    Ok(b.id.clone())
}

fn put(session: &mut Session, board: &Id, did: &Id, doc: &Document, what: &str) -> Result<()> {
    let mut w = Writes::default();
    w.put(route_path(board, DOCUMENTS, did), doc, DOCUMENT_KIND);
    commit(session, what, w)
}

/// A cell as text: symbols by name (`⌀`, a drill mark's number).
fn cell(c: &ryu_draw::table::Cell) -> String {
    use ryu_draw::symbol::{Run, Symbol};
    match c {
        ryu_draw::table::Cell::Text(t) => t.clone(),
        ryu_draw::table::Cell::Runs(r) => r
            .iter()
            .map(|r| match r {
                Run::Text(t) => t.clone(),
                Run::Symbol(Symbol::Diameter) => "⌀".into(),
                Run::Symbol(Symbol::Drill(n)) => format!("mark {}", n + 1),
                Run::Symbol(_) => String::new(),
            })
            .collect(),
    }
}

/// What a document shows: its file (`file`), each table's rows as text, each
/// sheet's views and places in millimetres, fields its notes lack, and
/// what didn't build.
fn summary(doc: &Document, inp: &Inputs, built: &Built) -> Value {
    let mm = |p: [i64; 2]| json!([p[0] as f64 / 1e6, p[1] as f64 / 1e6]);
    let tables: serde_json::Map<String, Value> = doc
        .annotations
        .iter()
        .filter_map(|(k, a)| a.table.map(|t| (k, t)))
        .map(|(k, t)| {
            let tb = super::tables::table_of(t, doc, inp);
            (k.to_string(), json!({
                "kind": t,
                "header": tb.header.iter().map(cell).collect::<Vec<_>>(),
                "rows": tb.rows.iter().map(|r| r.iter().map(cell).collect::<Vec<_>>()).collect::<Vec<_>>(),
            }))
        })
        .collect();
    let sheets: Vec<Value> = built
        .sheets
        .iter()
        .map(|s| {
            json!({
                "sheet": s.key.to_string(),
                "paper_mm": s.paper,
                "views": s.views.iter().map(|(k, b)| json!({
                    "view": k.to_string(),
                    "scale": doc.views[k].scale.map(|x| x.to_string()),
                    "at_mm": doc.views[k].at.map(mm),
                    "bounds_mm": b,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "file": crate::doc::to_value(doc, DOCUMENT_KIND, super::FORMAT),
        "sheets": sheets,
        "tables": tables,
        "missing_fields": built.missing_fields,
        "findings": built.findings.iter().map(|f| json!({"severity": f.severity, "error": f.error})).collect::<Vec<_>>(),
    })
}

fn answer(session: &Session, board: &Id, did: &Id, extra: Value) -> Value {
    let mut v = extra;
    v["board"] = json!(format!("board/{board}"));
    v["document"] = json!(did);
    v["reference"] = json!(format!("{board}:document/{did}"));
    v["revision"] = json!(
        session
            .project()
            .boards
            .get(board)
            .map(|b| b.revision.clone())
    );
    v
}

/// What `create` takes from the CLI or a request.
#[derive(Clone, Debug, Default)]
pub struct CreateAsk<'a> {
    pub kind: &'a str,
    pub name: Option<&'a str>,
    pub size: Option<&'a str>,
    pub orientation: Option<&'a str>,
    pub standard: Option<&'a str>,
    pub id: Option<&'a str>,
}

pub fn create(
    session: &mut Session,
    board: &str,
    ask: &CreateAsk,
    expected: Option<&str>,
) -> Result<Value> {
    let bid = begin(session, board, expected)?;
    let size = ask
        .size
        .map(|s| {
            ryu_draw::paper::Size::parse(s).ok_or_else(|| {
                invalid(
                    format!("{s:?} isn't a sheet size such as ansi_b or iso_a3"),
                    "size",
                )
            })
        })
        .transpose()?;
    let orientation = match ask.orientation {
        None | Some("landscape") => DocOrientation::Landscape,
        Some("portrait") => DocOrientation::Portrait,
        Some(o) => {
            return Err(invalid(
                format!("{o:?} isn't landscape or portrait"),
                "orientation",
            ));
        }
    };
    let standard = match ask.standard {
        None => None,
        Some("asme") => Some(DocStandard::Asme),
        Some("iso") => Some(DocStandard::Iso),
        Some(s) => return Err(invalid(format!("{s:?} isn't asme or iso"), "standard")),
    };
    let b = &session.project().boards[&bid];
    let taken = |s: &str| b.documents.keys().any(|k| k.as_str() == s);
    let base = match ask.kind {
        "fabrication" => "fab",
        "custom" => "doc",
        k => {
            return Err(invalid(
                format!("{k:?} isn't fabrication or custom (assembly arrives with ryueda 20.E)"),
                "type",
            ));
        }
    };
    let did = match ask.id {
        Some(i) if taken(i) => {
            return Err(Error::new(
                Code::DuplicateId,
                format!("board {bid} already has a document {i}"),
            )
            .with("id", i));
        }
        Some(i) => Id::parse(i, "document")?,
        None => {
            let mut n = 1;
            let mut name = base.to_owned();
            while taken(&name) {
                n += 1;
                name = format!("{base}{n}");
            }
            Id::parse(&name, "document")?
        }
    };
    let inp = inputs(session, &bid, &did)?;
    let name = ask.name.map_or_else(
        || {
            if ask.kind == "fabrication" {
                "Fabrication".to_owned()
            } else {
                "Document".to_owned()
            }
        },
        str::to_owned,
    );
    let doc = match ask.kind {
        "fabrication" => super::defaults::fabrication(
            &name,
            size,
            orientation,
            standard,
            !inp.impedance.is_empty(),
        ),
        _ => super::defaults::custom(&name, size, orientation, standard),
    };
    let doc = layout::place(&doc, &inp);
    let built = build(&doc, &inp);
    put(
        session,
        &bid,
        &did,
        &doc,
        &format!("board {bid} document {did}"),
    )?;
    Ok(answer(session, &bid, &did, summary(&doc, &inp, &built)))
}

pub fn list(session: &mut Session, board: &str) -> Result<Value> {
    let b = crate::board::cmd::find(session.project(), board)?;
    let docs: Vec<Value> = b
        .documents
        .iter()
        .map(|(k, l)| match &l.item {
            Ok(d) => json!({"id": k, "name": d.name, "type": d.kind, "sheets": d.sheets.len()}),
            Err(e) => json!({"id": k, "error": e}),
        })
        .collect();
    Ok(json!({"board": format!("board/{}", b.id), "documents": docs}))
}

/// A document and what it builds into.
pub(crate) fn built(
    session: &mut Session,
    board: &str,
    document: &str,
) -> Result<(Id, Id, Document, Inputs, Built)> {
    let b = crate::board::cmd::find(session.project(), board)?;
    let bid = b.id.clone();
    let (did, doc) = find(b, document)?;
    let doc = doc.clone();
    let inp = inputs(session, &bid, &did)?;
    let built = build(&doc, &inp);
    Ok((bid, did, doc, inp, built))
}

pub fn show(session: &mut Session, board: &str, document: &str) -> Result<Value> {
    let (bid, did, doc, inp, built) = built(session, board, document)?;
    Ok(answer(session, &bid, &did, summary(&doc, &inp, &built)))
}

/// Each sheet in words: its paper, its views, then its annotations with
/// what they say.
pub fn describe(session: &mut Session, board: &str, document: &str) -> Result<Value> {
    let (bid, did, doc, inp, built) = built(session, board, document)?;
    let mut text = format!(
        "Document {did} on board {bid}: {} ({:?}).\n",
        doc.name, doc.kind
    )
    .to_lowercase();
    for (sk, s) in &doc.sheets {
        text += &format!(
            "sheet {sk}: {} {}.\n",
            s.size,
            if s.orientation == DocOrientation::Portrait {
                "portrait"
            } else {
                "landscape"
            }
        );
        for (vk, v) in doc.views.iter().filter(|(_, v)| v.sheet == *sk) {
            text += &format!(
                "  view {vk}: fabrication, {}, scale {}.\n",
                if v.side == super::Side::Bottom {
                    "bottom (seen from below)"
                } else {
                    "top"
                },
                v.scale.map_or("unset".into(), |x| x.to_string()),
            );
        }
        for (ak, a) in doc
            .annotations
            .iter()
            .filter(|(_, a)| doc.sheet_of(a) == Some(*sk))
        {
            let what = match a.kind {
                super::AnnType::Table => format!(
                    "{:?} table, {} rows",
                    a.table.unwrap_or(super::TableKind::Drill),
                    super::tables::table_of(a.table.unwrap_or(super::TableKind::Drill), &doc, &inp)
                        .rows
                        .len()
                ),
                super::AnnType::Note => a.template.clone().unwrap_or_else(|| "note".into()),
                super::AnnType::Datum => "datum".into(),
                k => format!(
                    "{k:?} of {}",
                    a.of.clone().or(a.a.clone()).unwrap_or_default()
                ),
            };
            text += &format!("  {ak}: {}.\n", what.to_lowercase());
        }
    }
    for f in &built.findings {
        text += &format!("problem: {}\n", f.error.message);
    }
    Ok(answer(session, &bid, &did, json!({"text": text})))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A session on a project holding board `b` (a via in a pour), and
    /// the folder it lives in.
    pub(crate) fn session_with_board() -> (tempfile::TempDir, Session) {
        crate::board::shapes::tests::session_with_via_in_pour()
    }

    #[test]
    fn create_writes_a_laid_out_document_that_show_and_describe_read() {
        let (_dir, mut s) = session_with_board();
        let made = create(
            &mut s,
            "b",
            &CreateAsk {
                kind: "fabrication",
                ..CreateAsk::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(made["document"], "fab");
        assert_eq!(made["reference"], "b:document/fab");
        let b = &s.project().boards[&crate::id::Id::parse("b", "board").unwrap()];
        let (_, d) = super::super::find(b, "fab").unwrap();
        assert!(
            d.views
                .values()
                .all(|v| v.at.is_some() && v.scale.is_some())
        );
        // A second one takes the next ID; an ID asked twice is refused.
        assert_eq!(
            create(
                &mut s,
                "b",
                &CreateAsk {
                    kind: "fabrication",
                    ..CreateAsk::default()
                },
                None
            )
            .unwrap()["document"],
            "fab2"
        );
        let e = create(
            &mut s,
            "b",
            &CreateAsk {
                kind: "custom",
                id: Some("fab"),
                ..CreateAsk::default()
            },
            None,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::DuplicateId);
        let shown = show(&mut s, "b", "fab").unwrap();
        assert_eq!(shown["tables"]["t1"]["kind"], "drill");
        assert!(
            shown["missing_fields"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f == "finish")
        );
        let listed = list(&mut s, "b").unwrap();
        assert_eq!(listed["documents"].as_array().unwrap().len(), 2);
        let text = describe(&mut s, "b", "fab").unwrap()["text"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(text.contains("view v1: fabrication, top"), "{text}");
        let e = show(&mut s, "b", "nope").unwrap_err();
        assert_eq!(e.code, Code::BoardDocumentNotFound);
        assert_eq!(e.details["documents"], serde_json::json!(["fab", "fab2"]));
    }
}
