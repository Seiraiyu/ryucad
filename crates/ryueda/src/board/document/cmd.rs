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
        "assembly" => "asm",
        "custom" => "doc",
        k => {
            return Err(invalid(
                format!("{k:?} isn't fabrication, assembly or custom"),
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
            match ask.kind {
                "fabrication" => "Fabrication",
                "assembly" => "Assembly",
                _ => "Document",
            }
            .to_owned()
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
        "assembly" => super::defaults::assembly(
            &name,
            size,
            orientation,
            standard,
            inp.parts.iter().any(|p| p.bottom),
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

/// `board.document.lint` (20.E): one document's or every one's findings
/// and each sheet's score.
pub fn lint(session: &mut Session, board: &str, document: Option<&str>) -> Result<Value> {
    let b = crate::board::cmd::find(session.project(), board)?;
    let bid = b.id.clone();
    let ids: Vec<String> = match document {
        Some(d) => vec![find(b, d)?.0.to_string()],
        None => b.documents.keys().map(ToString::to_string).collect(),
    };
    let prefs = crate::lint::prefs(session.project());
    let mut docs = Vec::new();
    for d in ids {
        let (_, did, doc, inp, built) = built(session, bid.as_str(), &d)?;
        let l = super::lint::run(did.as_str(), &doc, &inp, &built, &prefs);
        docs.push(json!({
            "document": did,
            "findings": l.findings.iter().map(crate::fault::Fault::to_json).collect::<Vec<_>>(),
            "scores": l.scores,
        }));
    }
    Ok(json!({"board": format!("board/{bid}"), "documents": docs}))
}

/// A document and what it builds into.
pub fn built(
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

pub fn show(session: &mut Session, board: &str, document: &str, items: bool) -> Result<Value> {
    let (bid, did, doc, inp, built) = built(session, board, document)?;
    let mut v = summary(&doc, &inp, &built);
    if items {
        drawn(&doc, &built, &mut v);
    }
    Ok(answer(session, &bid, &did, v))
}

/// Each sheet's items and who drew them (ryueda 20.F's `show --items`):
/// the items as `ryu_draw::json` writes them; each view's ranges into
/// them and where it stands (`placed`); and each annotation the sheet
/// drew, its type, view, ranges and where it stands.
fn drawn(doc: &Document, built: &Built, v: &mut Value) {
    let ranges = |s: &super::build::SheetBuilt, k: super::Key| -> Value {
        json!(
            s.ranges_of(k)
                .iter()
                .map(|r| json!([r.start, r.end]))
                .collect::<Vec<_>>()
        )
    };
    let placed = |s: &super::build::SheetBuilt, k: super::Key| -> Value {
        let p = s
            .placed
            .iter()
            .find(|(q, _)| *q == k)
            .map(|(_, p)| *p)
            .unwrap_or_default();
        json!({"at_mm": p.at, "offset_mm": p.offset, "normal": p.normal})
    };
    let Some(sheets) = v["sheets"].as_array_mut() else {
        return;
    };
    for (s, out) in built.sheets.iter().zip(sheets.iter_mut()) {
        out["items"] = json!(s.items.iter().map(ryu_draw::json::item).collect::<Vec<_>>());
        if let Some(views) = out["views"].as_array_mut() {
            for (w, (k, _)) in views.iter_mut().zip(&s.views) {
                w["items"] = ranges(s, *k);
                w["placed"] = placed(s, *k);
            }
        }
        let annotations: Vec<Value> = doc
            .annotations
            .iter()
            .filter(|(k, _)| s.owners.iter().any(|(o, _)| o == *k))
            .map(|(k, a)| {
                json!({
                    "annotation": k.to_string(),
                    "type": a.kind,
                    "view": a.view.map(|x| x.to_string()),
                    "items": ranges(s, *k),
                    "placed": placed(s, *k),
                })
            })
            .collect();
        out["annotations"] = json!(annotations);
    }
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
            let what = match &v.content {
                super::Content::Fabrication => "fabrication".to_owned(),
                super::Content::Assembly => format!(
                    "assembly ({} parts)",
                    inp.parts
                        .iter()
                        .filter(|p| p.bottom == (v.side == super::Side::Bottom))
                        .count()
                ),
                super::Content::Layers(l) => format!("layers {}", l.join(", ")),
            };
            text += &format!(
                "  view {vk}: {what}, {}, scale {}.\n",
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

fn at_op(i: usize, field: &str) -> impl Fn(Error) -> Error + '_ {
    move |e: Error| {
        e.with("pointer", format!("/ops/{i}/{field}"))
            .with("param", "ops")
    }
}

/// A value's lengths as the file holds them: sheet places (`at`,
/// `offset`) in sheet nanometres from millimetres, a datum's `origin` in
/// the project's unit on the board.
fn lengths(v: &mut Value, i: usize, unit: crate::units::Unit) -> Result<()> {
    let Some(o) = v.as_object_mut() else {
        return Ok(());
    };
    if let Some(p) = o.get("at").cloned().filter(|p| !p.is_null()) {
        o.insert(
            "at".into(),
            json!(crate::coord::point(&p, crate::units::Unit::Mm).map_err(at_op(i, "at"))?),
        );
    }
    if let Some(x) = o.get("offset").cloned().filter(|x| !x.is_null()) {
        o.insert(
            "offset".into(),
            json!(crate::coord::nm(&x, crate::units::Unit::Mm).map_err(at_op(i, "offset"))?),
        );
    }
    if let Some(p) = o.get("origin").cloned().filter(|p| !p.is_null()) {
        o.insert(
            "origin".into(),
            json!(crate::coord::point(&p, unit).map_err(at_op(i, "origin"))?),
        );
    }
    // A dimension's tolerance (ryueda 20.F): board lengths, in the
    // project's unit where they name none.
    if let Some(t) = o.get_mut("tolerance").and_then(Value::as_object_mut) {
        let len = |x: &Value| crate::coord::nm(x, unit).map_err(at_op(i, "tolerance"));
        if let Some(x) = t.get("symmetric").cloned() {
            t.insert("symmetric".into(), json!(len(&x)?));
        }
        if let Some(Value::Array(pair)) = t.get("deviation").cloned() {
            let pair: Vec<i64> = pair.iter().map(len).collect::<Result<_>>()?;
            t.insert("deviation".into(), json!(pair));
        }
    }
    Ok(())
}

/// The group a key's letter is in.
fn group(k: &super::Key) -> &'static str {
    match k.kind {
        's' => "sheets",
        'v' => "views",
        _ => "annotations",
    }
}

fn bad_op(i: usize, field: &str, message: impl Into<String>) -> Error {
    invalid(message, "ops").with("pointer", format!("/ops/{i}/{field}"))
}

/// `set` of one `line` of the note `note`, counted from 1 as the sheet
/// prints them: its `text`, or `null` to take the line out (#1903). A
/// template's note takes the template's lines as its own text first, its
/// `{field}`s kept.
fn set_line(note: &mut Value, op: &Value, i: usize) -> Result<()> {
    if note["type"] != "note" {
        return Err(bad_op(i, "id", "only a note has lines"));
    }
    if op.get("fields").is_some() {
        return Err(bad_op(
            i,
            "fields",
            "set takes a line and its text, or fields: give two ops for both",
        ));
    }
    let text = match note["template"].as_str() {
        Some(t) => super::notes::template(t)
            .ok_or_else(|| {
                bad_op(
                    i,
                    "id",
                    format!("the note's template {t:?} isn't one this ryueda knows"),
                )
            })?
            .to_owned(),
        None => note["text"].as_str().unwrap_or_default().to_owned(),
    };
    let mut lines: Vec<&str> = text.split('\n').collect();
    let n = op["line"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| (1..=lines.len()).contains(n))
        .ok_or_else(|| {
            bad_op(
                i,
                "line",
                format!(
                    "line is a number from 1 to {}, the note's lines as the sheet prints them",
                    lines.len()
                ),
            )
        })?;
    match op.get("text") {
        Some(Value::String(t)) if t.contains(['\n', '\r']) => {
            return Err(bad_op(
                i,
                "text",
                "one line has no line break: set the note's text field for more",
            ));
        }
        Some(Value::String(t)) => lines[n - 1] = t,
        Some(Value::Null) if lines.len() == 1 => {
            return Err(bad_op(
                i,
                "text",
                "the note's only line: remove the note instead",
            ));
        }
        Some(Value::Null) => {
            lines.remove(n - 1);
        }
        _ => {
            return Err(bad_op(
                i,
                "text",
                "text is the line's new text, or null to take the line out",
            ));
        }
    }
    note["text"] = json!(lines.join("\n"));
    if let Some(o) = note.as_object_mut() {
        o.remove("template");
    }
    Ok(())
}

/// The notes whose lines `ops` set in `doc`, made their own by it: each
/// followed a template until then.
fn unfollowed(before: &Document, ops: &[Value]) -> Vec<Value> {
    let mut seen = std::collections::BTreeSet::new();
    ops.iter()
        .filter(|op| op["op"] == "set" && op.get("line").is_some())
        .filter_map(|op| super::Key::parse(op["id"].as_str()?, super::LETTERS))
        .filter(|k| seen.insert(*k))
        .filter_map(|k| {
            let t = before.annotations.get(&k)?.template.as_deref()?;
            Some(json!({
                "annotation": k.to_string(),
                "message": format!("note {k} now has its own text: it no longer follows the {t} template"),
            }))
        })
        .collect()
}

/// One op on the document's JSON (ryucad's shapes): `add` a sheet, view
/// or annotation; `remove` one; `set` fields of one or of the root
/// (`null` clears), or one line of a note ([`set_line`]); `move` a view or annotation (`at`, or `offset`).
fn apply(v: &mut Value, op: &Value, i: usize, unit: crate::units::Unit) -> Result<()> {
    let key = |field: &str| -> Result<super::Key> {
        let t = op[field]
            .as_str()
            .ok_or_else(|| bad_op(i, field, format!("{field} is a key such as v1")))?;
        super::Key::parse(t, super::LETTERS)
            .ok_or_else(|| bad_op(i, field, format!("{t:?} isn't a key such as v1")))
    };
    let member = |v: &mut Value, k: &super::Key| -> Result<()> {
        if v[group(k)].get(k.to_string()).is_none() {
            return Err(bad_op(i, "id", format!("the document has no {k}")));
        }
        Ok(())
    };
    match op["op"].as_str() {
        Some("add") => {
            let mut value = op["value"].clone();
            if !value.is_object() {
                return Err(bad_op(i, "value", "add takes a value object"));
            }
            lengths(&mut value, i, unit)?;
            let letter = match op["kind"].as_str() {
                Some("sheet") => 's',
                Some("view") => 'v',
                Some("annotation") => {
                    let t: super::AnnType =
                        serde_json::from_value(value["type"].clone()).map_err(|e| {
                            bad_op(i, "value/type", format!("an annotation's type: {e}"))
                        })?;
                    t.letter()
                }
                _ => return Err(bad_op(i, "kind", "kind is sheet, view or annotation")),
            };
            let g = match letter {
                's' => "sheets",
                'v' => "views",
                _ => "annotations",
            };
            if !v[g].is_object() {
                v[g] = json!({});
            }
            let taken: Vec<super::Key> = v[g]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, _)| super::Key::parse(k, super::LETTERS))
                .collect();
            let k = if op.get("id").is_some() {
                let k = key("id")?;
                if k.kind != letter {
                    return Err(bad_op(i, "id", format!("this one's key is {letter}<n>")));
                }
                if taken.contains(&k) {
                    return Err(Error::new(
                        Code::DuplicateId,
                        format!("the document already has {k}"),
                    )
                    .with("id", k.to_string())
                    .with("pointer", format!("/ops/{i}/id")));
                }
                k
            } else {
                super::Key::next(letter, taken)
            };
            v[g][k.to_string()] = value;
        }
        Some("remove") => {
            let k = key("id")?;
            member(v, &k)?;
            v[group(&k)]
                .as_object_mut()
                .expect("checked")
                .remove(&k.to_string());
        }
        Some("set") if op.get("line").is_some() => {
            let k = key("id")?;
            member(v, &k)?;
            set_line(&mut v[group(&k)][k.to_string()], op, i)?;
        }
        Some("set") => {
            let mut fields = op["fields"].clone();
            if !fields.is_object() {
                return Err(bad_op(i, "fields", "set takes a fields object"));
            }
            lengths(&mut fields, i, unit)?;
            let target = if op.get("id").is_some() {
                let k = key("id")?;
                member(v, &k)?;
                &mut v[group(&k)][k.to_string()]
            } else {
                for f in ["sheets", "views", "annotations", "kind", "format"] {
                    if fields.get(f).is_some() {
                        return Err(bad_op(
                            i,
                            &format!("fields/{f}"),
                            format!("{f} is changed by add, remove and set on its members"),
                        ));
                    }
                }
                v
            };
            for (f, x) in fields.as_object().expect("checked") {
                if x.is_null() {
                    target.as_object_mut().map(|o| o.remove(f));
                } else {
                    target[f] = x.clone();
                }
            }
        }
        Some("move") => {
            let k = key("id")?;
            if k.kind == 's' {
                return Err(bad_op(
                    i,
                    "id",
                    "sheets don't move: views and annotations do",
                ));
            }
            member(v, &k)?;
            let mut m = json!({});
            for f in ["at", "offset"] {
                if let Some(x) = op.get(f) {
                    m[f] = x.clone();
                }
            }
            if m.as_object().is_some_and(|o| o.is_empty()) {
                return Err(bad_op(i, "at", "move takes at or offset"));
            }
            lengths(&mut m, i, unit)?;
            for (f, x) in m.as_object().expect("object") {
                v[group(&k)][k.to_string()][f] = x.clone();
            }
        }
        _ => return Err(bad_op(i, "op", "op is add, remove, set or move")),
    }
    Ok(())
}

/// `ops` applied to `doc` in order, all or nothing, read back and judged:
/// what `edit` writes, before layout, without the session (ryueda 20.E's
/// fuzz target drives it).
pub fn edited(doc: &Document, ops: &[Value], unit: crate::units::Unit) -> Result<Document> {
    if ops.is_empty() {
        return Err(invalid("--ops is a JSON list of one or more ops", "ops"));
    }
    let mut v = serde_json::to_value(doc).expect("serialises");
    for (i, op) in ops.iter().enumerate() {
        apply(&mut v, op, i, unit)?;
    }
    let doc: Document = serde_json::from_value(v)
        .map_err(|e| invalid(format!("the edited document doesn't read: {e}"), "ops"))?;
    if let Some(f) = super::judge(&doc)
        .into_iter()
        .find(|f| f.severity == crate::fault::Severity::Error)
    {
        return Err(f.error.with("param", "ops"));
    }
    Ok(doc)
}

/// `board.document.edit`: `ops` applied in order to the document, read
/// back, judged, laid out and built, then written; any refusal refuses
/// the batch. A reference that doesn't resolve in what the batch adds or
/// changes refuses it too, with its finding's code.
pub fn edit(
    session: &mut Session,
    board: &str,
    document: &str,
    ops: &[Value],
    expected: Option<&str>,
) -> Result<Value> {
    let bid = begin(session, board, expected)?;
    let unit = session.project().manifest.default_unit;
    let (did, doc) = find(&session.project().boards[&bid], document)?;
    let before = doc.clone();
    let doc = edited(&before, ops, unit)?;
    let inp = inputs(session, &bid, &did)?;
    let doc = layout::place(&doc, &inp);
    let built = build(&doc, &inp);
    let old = build(&before, &inp);
    let new_finding = built
        .findings
        .iter()
        .find(|f| !old.findings.iter().any(|o| o.error == f.error));
    if let Some(f) = new_finding {
        return Err(f.error.clone());
    }
    put(
        session,
        &bid,
        &did,
        &doc,
        &format!("board {bid} document {did}"),
    )?;
    let mut v = answer(session, &bid, &did, summary(&doc, &inp, &built));
    let notices = unfollowed(&before, ops);
    if !notices.is_empty() {
        v["notices"] = json!(notices);
    }
    Ok(v)
}

/// `board.document.layout`: every place and chosen scale chosen again;
/// `dry_run` answers them without writing. A document `judge` faults with
/// an error is refused with that fault's error.
pub fn layout_cmd(
    session: &mut Session,
    board: &str,
    document: &str,
    dry_run: bool,
    expected: Option<&str>,
) -> Result<Value> {
    let bid = begin(session, board, expected)?;
    let (did, doc) = find(&session.project().boards[&bid], document)?;
    let doc = doc.clone();
    // A document that reads but doesn't judge (a merge can leave a
    // dimension on a view the other side removed) is refused, as `edit`
    // refuses one, never laid out.
    if let Some(f) = super::judge(&doc)
        .into_iter()
        .find(|f| f.severity == crate::fault::Severity::Error)
    {
        return Err(f.error);
    }
    let inp = inputs(session, &bid, &did)?;
    let doc = layout::place(&layout::strip(&doc), &inp);
    let built = build(&doc, &inp);
    if !dry_run {
        put(
            session,
            &bid,
            &did,
            &doc,
            &format!("board {bid} document {did} layout"),
        )?;
    }
    let mut a = answer(session, &bid, &did, summary(&doc, &inp, &built));
    a["dry_run"] = json!(dry_run);
    Ok(a)
}

pub fn delete(
    session: &mut Session,
    board: &str,
    ids: &[String],
    expected: Option<&str>,
) -> Result<Value> {
    let bid = begin(session, board, expected)?;
    if ids.is_empty() {
        return Err(invalid("name the documents to delete", "documents"));
    }
    let b = &session.project().boards[&bid];
    let mut w = Writes::default();
    for text in ids {
        let (did, _) = find(b, text)?;
        w.delete(route_path(&bid, DOCUMENTS, &did));
    }
    commit(session, &format!("board {bid} documents"), w)?;
    Ok(json!({"board": format!("board/{bid}"), "deleted": ids}))
}

pub fn rename(
    session: &mut Session,
    board: &str,
    document: &str,
    to: &str,
    expected: Option<&str>,
) -> Result<Value> {
    let bid = begin(session, board, expected)?;
    let b = &session.project().boards[&bid];
    let (did, doc) = find(b, document)?;
    let doc = doc.clone();
    let new = Id::parse(to, "document")?;
    if b.documents.contains_key(&new) {
        return Err(Error::new(
            Code::DuplicateId,
            format!("board {bid} already has a document {to}"),
        )
        .with("id", to));
    }
    let mut w = Writes::default();
    w.delete(route_path(&bid, DOCUMENTS, &did));
    w.put(route_path(&bid, DOCUMENTS, &new), &doc, DOCUMENT_KIND);
    commit(session, &format!("board {bid} document {did} to {new}"), w)?;
    Ok(answer(session, &bid, &new, json!({"was": did})))
}

fn sheet_of<'b>(built: &'b Built, sheet: Option<&str>) -> Result<&'b super::build::SheetBuilt> {
    match sheet {
        None => built
            .sheets
            .first()
            .ok_or_else(|| invalid("the document has no sheet", "sheet")),
        Some(t) => built
            .sheets
            .iter()
            .find(|s| s.key.to_string() == t)
            .ok_or_else(|| {
                invalid(format!("the document has no sheet {t}"), "sheet").with(
                    "sheets",
                    built
                        .sheets
                        .iter()
                        .map(|s| s.key.to_string())
                        .collect::<Vec<_>>(),
                )
            }),
    }
}

pub fn render(
    session: &mut Session,
    board: &str,
    document: &str,
    sheet: Option<&str>,
    format: Option<&str>,
    scale: Option<f32>,
) -> Result<ryu_session::rpc::Answer> {
    let (bid, did, _, _, built) = built(session, board, document)?;
    let s = sheet_of(&built, sheet)?;
    let mut head = json!({"board": format!("board/{bid}"), "document": did, "sheet": s.key.to_string(), "findings": built.findings.len()});
    // A picture is still drawn, but says what it lacks (#2746).
    let p = session.project();
    crate::board::cmd::say_unreadable(&mut head, p, &p.boards[&bid]);
    match format.unwrap_or("png") {
        "png" => Ok(ryu_session::rpc::Answer::bytes(
            head,
            "image/png",
            super::output::png(s, scale.unwrap_or(4.0))?,
        )),
        "svg" => Ok(ryu_session::rpc::Answer::bytes(
            head,
            "image/svg+xml",
            super::output::svg(s).into_bytes(),
        )),
        f => Err(invalid(format!("{f:?} isn't png or svg"), "format")),
    }
}

pub fn export(
    session: &mut Session,
    board: &str,
    document: &str,
    format: &str,
    sheet: Option<&str>,
) -> Result<ryu_session::rpc::Answer> {
    // From scratch, as what writes files is (#2170); a board that doesn't
    // check is drawn from its shapes, as `inputs` does.
    let bid = crate::board::cmd::find(session.project(), board)?
        .id
        .clone();
    crate::board::cmd::refuse_unreadable(session.project(), &session.project().boards[&bid])?;
    let _ = session.board_check_whole(&bid);
    let (bid, did, doc, _, built) = built(session, board, document)?;
    let head = json!({"board": format!("board/{bid}"), "document": did, "format": format, "sheets": built.sheets.len(), "findings": built.findings.len()});
    match format {
        "pdf" => Ok(ryu_session::rpc::Answer::bytes(
            head,
            "application/pdf",
            super::output::pdf(&built, &doc.name),
        )),
        "svg" => Ok(ryu_session::rpc::Answer::bytes(
            head,
            "image/svg+xml",
            super::output::svg(sheet_of(&built, sheet)?).into_bytes(),
        )),
        "dxf" => Ok(ryu_session::rpc::Answer::bytes(
            head,
            "image/vnd.dxf",
            super::output::dxf(sheet_of(&built, sheet)?, doc.unit())?,
        )),
        f => Err(invalid(format!("{f:?} isn't pdf, svg or dxf"), "format")),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_documents_write_keeps_the_boards_check() {
        let (_dir, mut s) = session_with_board();
        let b = crate::id::Id::parse("b", "board").unwrap();
        let before = s.board_check(&b).unwrap();
        create(
            &mut s,
            "b",
            &CreateAsk {
                kind: "fabrication",
                ..CreateAsk::default()
            },
            None,
        )
        .unwrap();
        let after = s.board_check(&b).unwrap();
        assert!(
            std::sync::Arc::ptr_eq(&before, &after),
            "a document's write checked the board again"
        );
    }

    /// A document's writes through the server (ryueda 20.E): their
    /// answers, `checks` and all, are the ones recorded in
    /// `tests/golden/document_writes.txt` before such writes stopped
    /// forking the board's state, and the board's check is never built
    /// again. `UPDATE_GOLDEN=1` writes the file again.
    #[test]
    fn a_documents_writes_answer_as_they_did_without_forking_the_board() {
        use crate::proto::Request;
        let (dir, s) = session_with_board();
        let root = dir.path().join("board");
        let b = crate::id::Id::parse("b", "board").unwrap();
        let mut slot = Some(s);
        let before = slot.as_mut().unwrap().board_check(&b).unwrap();
        assert!(
            !before.findings.is_empty(),
            "the board has findings to keep"
        );
        let mut ask = |req| {
            let a = crate::server::handle_safely(&mut slot, None, None, &root, req).unwrap();
            crate::canonical::to_string(&a.result)
        };
        let mut out = String::new();
        out += &ask(Request::BoardDocumentCreate {
            board: "b".into(),
            kind: "fabrication".into(),
            name: None,
            size: None,
            orientation: None,
            standard: None,
            id: None,
            expected_revision: None,
        });
        out += "\n";
        out += &ask(Request::BoardDocumentEdit {
            board: "b".into(),
            document: "fab".into(),
            ops: serde_json::json!([{"op": "set", "fields": {"fields": {"finish": "ENIG"}}}]),
            expected_revision: None,
        });
        out += "\n";
        out += &ask(Request::BoardDocumentDelete {
            board: "b".into(),
            documents: vec!["fab".into()],
            expected_revision: None,
        });
        out += "\n";
        let after = slot.as_mut().unwrap().board_check(&b).unwrap();
        let golden = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden/document_writes.txt");
        if std::env::var_os("UPDATE_GOLDEN").is_some() {
            std::fs::write(&golden, &out).unwrap();
        }
        assert_eq!(out, std::fs::read_to_string(&golden).unwrap());
        assert!(
            std::sync::Arc::ptr_eq(&before, &after),
            "a document's write built the board's check again"
        );
    }

    /// `check` says what it linted (20.E review): with the documents'
    /// findings a board with documents has a `documents` section; at a
    /// revision, where nothing is linted, the section is left out.
    #[test]
    fn checks_documents_section_is_there_only_when_they_were_linted() {
        let (_dir, mut s) = session_with_board();
        let ask = CreateAsk {
            kind: "fabrication",
            ..CreateAsk::default()
        };
        create(&mut s, "b", &ask, None).unwrap();
        let cats = s.catalogues().unwrap();
        let faults = crate::board::document::lint::faults(&mut s);
        // The fixture's board has errors: the report is the refusal's.
        let check = |d| match crate::erc::check_project(
            s.project(),
            &cats,
            &[],
            &[],
            &[],
            &[],
            d,
            None,
            &Default::default(),
        ) {
            Ok(v) => v,
            Err(e) => e.details["report"].clone(),
        };
        let linted = check(Some(&faults[..]));
        assert_eq!(
            linted["documents"]["warnings"],
            faults.iter().filter(|f| !f.is_error()).count()
        );
        assert!(check(None).get("documents").is_none(), "nothing was linted");
    }

    /// #1903: one line of a note is set, the others kept as the template
    /// has them.
    #[test]
    fn one_line_of_a_note_is_set() {
        let (_dir, mut s) = session_with_board();
        create(
            &mut s,
            "b",
            &CreateAsk {
                kind: "fabrication",
                ..CreateAsk::default()
            },
            None,
        )
        .unwrap();
        let note = |s: &mut Session| -> (Option<String>, Option<String>) {
            let (_, _, doc, _, _) = built(s, "b", "fab").unwrap();
            let k = super::super::Key::parse("n1", super::super::LETTERS).unwrap();
            let a = &doc.annotations[&k];
            (a.text.clone(), a.template.clone())
        };
        assert_eq!(note(&mut s).1.as_deref(), Some("fab-notes"));
        let set =
            |line: Value, text: Value| json!({"op": "set", "id": "n1", "line": line, "text": text});
        let v = edit(
            &mut s,
            "b",
            "fab",
            &[set(json!(4), json!("3. FINISH: ENIG."))],
            None,
        )
        .unwrap();
        assert_eq!(
            v["notices"],
            json!([{"annotation": "n1", "message":
                "note n1 now has its own text: it no longer follows the fab-notes template"}])
        );
        let mut want: Vec<&str> = super::super::notes::FAB_NOTES.split('\n').collect();
        want[3] = "3. FINISH: ENIG.";
        assert_eq!(note(&mut s), (Some(want.join("\n")), None));
        assert!(want[2].contains("{material}"), "the fields stay fields");
        // A line taken out; said once only.
        let v = edit(&mut s, "b", "fab", &[set(json!(6), json!(null))], None).unwrap();
        assert!(v.get("notices").is_none(), "{v}");
        want.remove(5);
        assert_eq!(note(&mut s).0, Some(want.join("\n")));
        // Refusals, each at its pointer.
        let (_, _, doc, _, _) = built(&mut s, "b", "fab").unwrap();
        let refused = |op: Value, at: &str| -> String {
            let e = edited(&doc, &[op], crate::units::Unit::Mm).unwrap_err();
            assert_eq!(e.code, Code::InvalidParam, "{}", e.message);
            assert_eq!(
                e.details["pointer"],
                format!("/ops/0/{at}"),
                "{}",
                e.message
            );
            e.message
        };
        refused(set(json!(0), json!("X")), "line");
        refused(set(json!(-1), json!("X")), "line");
        refused(set(json!("2"), json!("X")), "line");
        let m = refused(set(json!(7), json!("X")), "line");
        assert!(m.contains("from 1 to 6"), "{m}");
        refused(set(json!(1), json!("A\nB")), "text");
        refused(set(json!(1), json!(3)), "text");
        refused(json!({"op": "set", "id": "n1", "line": 1}), "text");
        refused(
            json!({"op": "set", "id": "n1", "line": 1, "text": "X", "fields": {"at": null}}),
            "fields",
        );
        refused(
            json!({"op": "set", "id": "v1", "line": 1, "text": "X"}),
            "id",
        );
        refused(
            json!({"op": "set", "id": "t1", "line": 1, "text": "X"}),
            "id",
        );
        refused(json!({"op": "set", "line": 1, "text": "X"}), "id");
        // The last line left isn't taken out: the note is.
        let one = edited(
            &doc,
            &[json!({"op": "set", "id": "n1", "fields": {"text": "ONE"}})],
            crate::units::Unit::Mm,
        )
        .unwrap();
        let e = edited(&one, &[set(json!(1), json!(null))], crate::units::Unit::Mm).unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/0/text");
    }

    #[test]
    fn edited_is_edits_pure_part() {
        let (_dir, mut s) = session_with_board();
        create(
            &mut s,
            "b",
            &CreateAsk {
                kind: "fabrication",
                ..CreateAsk::default()
            },
            None,
        )
        .unwrap();
        let (_, _, doc, _, _) = built(&mut s, "b", "fab").unwrap();
        let mm = crate::units::Unit::Mm;
        let ops = [serde_json::json!({"op": "set", "fields": {"fields": {"finish": "ENIG"}}})];
        let d = edited(&doc, &ops, mm).unwrap();
        assert_eq!(d.fields["finish"], "ENIG");
        assert_eq!(
            doc.fields.get("finish"),
            None,
            "the document asked about is kept"
        );
        let bad = [serde_json::json!({"op": "remove", "id": "d99"})];
        assert_eq!(edited(&doc, &bad, mm).unwrap_err().code, Code::InvalidParam);
        assert_eq!(edited(&doc, &[], mm).unwrap_err().code, Code::InvalidParam);
    }

    #[test]
    fn a_dimensions_text_and_tolerance_are_set_in_millimetres_and_kept_in_nanometres() {
        let (_dir, mut s) = session_with_board();
        create(
            &mut s,
            "b",
            &CreateAsk {
                kind: "fabrication",
                ..CreateAsk::default()
            },
            None,
        )
        .unwrap();
        let (_, _, doc, _, _) = built(&mut s, "b", "fab").unwrap();
        let (k, _) = doc
            .annotations
            .iter()
            .find(|(_, a)| a.kind == super::super::AnnType::Linear)
            .expect("a fabrication document has a linear dimension");
        let id = k.to_string();
        let mm = crate::units::Unit::Mm;
        let set = |fields: serde_json::Value| {
            [serde_json::json!({"op": "set", "id": id, "fields": fields})]
        };
        let d = edited(
            &doc,
            &set(serde_json::json!({"text": "<> TYP", "tolerance": {"deviation": ["0.1mm", "-0.05mm"]}})),
            mm,
        )
        .unwrap();
        let a = &d.annotations[k];
        assert_eq!(a.text.as_deref(), Some("<> TYP"));
        assert_eq!(
            a.tolerance,
            Some(super::super::DimTolerance::Deviation([100_000, -50_000]))
        );
        let d = edited(
            &d,
            &set(serde_json::json!({"tolerance": {"symmetric": "0.02mm"}})),
            mm,
        )
        .unwrap();
        assert_eq!(
            d.annotations[k].tolerance,
            Some(super::super::DimTolerance::Symmetric(20_000))
        );
        let d = edited(
            &d,
            &set(serde_json::json!({"tolerance": null, "text": null})),
            mm,
        )
        .unwrap();
        assert_eq!(
            (d.annotations[k].tolerance, d.annotations[k].text.as_deref()),
            (None, None)
        );
        let bad = set(serde_json::json!({"text": "no value"}));
        assert_eq!(
            edited(&doc, &bad, mm).unwrap_err().code,
            Code::InvalidDocument
        );
    }

    /// A session on a project holding board `b` (a via in a pour), and
    /// the folder it lives in.
    pub(crate) fn session_with_board() -> (tempfile::TempDir, Session) {
        crate::board::shapes::tests::session_with_via_in_pour()
    }

    #[test]
    fn lint_answers_each_documents_findings_and_scores() {
        let (_dir, mut s) = session_with_board();
        for kind in ["fabrication", "assembly"] {
            let ask = CreateAsk {
                kind,
                ..CreateAsk::default()
            };
            create(&mut s, "b", &ask, None).unwrap();
        }
        let all = lint(&mut s, "b", None).unwrap();
        let docs = all["documents"].as_array().unwrap();
        assert_eq!(docs.len(), 2);
        for d in docs {
            assert!(d["scores"]["s1"].as_i64().unwrap() <= 100);
            for f in d["findings"].as_array().unwrap() {
                assert!(f["code"].as_str().unwrap().starts_with("dwg_"), "{f}");
                assert_eq!(f["details"]["lint"], true);
            }
        }
        // The default fabrication document misses only its fields.
        let fab = lint(&mut s, "b", Some("fab")).unwrap();
        let codes: std::collections::BTreeSet<&str> = fab["documents"][0]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["code"].as_str().unwrap())
            .collect();
        assert_eq!(codes.into_iter().collect::<Vec<_>>(), ["dwg_field_missing"]);
        assert_eq!(
            lint(&mut s, "b", Some("nope")).unwrap_err().code,
            Code::BoardDocumentNotFound
        );
    }

    #[test]
    fn create_writes_an_assembly_document() {
        let (_dir, mut s) = session_with_board();
        let ask = CreateAsk {
            kind: "assembly",
            ..CreateAsk::default()
        };
        let made = create(&mut s, "b", &ask, None).unwrap();
        assert_eq!(made["document"], "asm");
        let b = &s.project().boards[&crate::id::Id::parse("b", "board").unwrap()];
        let (_, d) = super::super::find(b, "asm").unwrap();
        assert_eq!(d.kind, super::super::DocType::Assembly);
        assert!(d.views.values().all(|v| v.at.is_some()));
        let text = describe(&mut s, "b", "asm").unwrap()["text"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(text.contains("view v1: assembly"), "{text}");
        assert_eq!(create(&mut s, "b", &ask, None).unwrap()["document"], "asm2");
        let e = create(
            &mut s,
            "b",
            &CreateAsk {
                kind: "pcba",
                ..CreateAsk::default()
            },
            None,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
    }

    /// `show --items` (ryueda 20.F): every item of the sheet once, each
    /// view's and annotation's ranges inside the list and apart, a view
    /// standing where its file says, a table where it was laid out, and a
    /// linear dimension's offset along its normal; without `items`, none.
    #[test]
    fn show_with_items_gives_each_view_and_annotation_its_items_and_place() {
        let (_dir, mut s) = session_with_board();
        create(
            &mut s,
            "b",
            &CreateAsk {
                kind: "fabrication",
                ..CreateAsk::default()
            },
            None,
        )
        .unwrap();
        let plain = show(&mut s, "b", "fab", false).unwrap();
        assert!(plain["sheets"][0].get("items").is_none());
        let v = show(&mut s, "b", "fab", true).unwrap();
        let sheet = &v["sheets"][0];
        let n = sheet["items"].as_array().unwrap().len();
        assert!(n > 0);
        let mut owned = vec![false; n];
        let mut take = |ranges: &Value, who: &str| {
            let ranges = ranges.as_array().unwrap();
            assert!(!ranges.is_empty(), "{who} drew nothing");
            for r in ranges {
                let (a, b) = (
                    r[0].as_u64().unwrap() as usize,
                    r[1].as_u64().unwrap() as usize,
                );
                assert!(a <= b && b <= n, "{who}: {a}..{b} of {n}");
                for o in &mut owned[a..b] {
                    assert!(!*o, "{who} shares an item");
                    *o = true;
                }
            }
        };
        let file = &v["file"];
        for w in sheet["views"].as_array().unwrap() {
            let k = w["view"].as_str().unwrap();
            take(&w["items"], k);
            let at = &file["views"][k]["at"];
            assert_eq!(
                w["placed"]["at_mm"],
                serde_json::json!([at[0].as_f64().unwrap() / 1e6, at[1].as_f64().unwrap() / 1e6]),
                "{k}"
            );
        }
        let anns = sheet["annotations"].as_array().unwrap();
        for a in anns {
            take(&a["items"], a["annotation"].as_str().unwrap());
        }
        let of_type = |t: &str| anns.iter().find(|a| a["type"] == t).unwrap();
        assert!(of_type("table")["placed"]["at_mm"].is_array());
        let d = of_type("linear");
        assert_eq!(d["view"], "v1");
        assert!(d["placed"]["offset_mm"].is_number());
        let nrm = &d["placed"]["normal"];
        let len = ryu_math::hypot(nrm[0].as_f64().unwrap(), nrm[1].as_f64().unwrap());
        assert!((len - 1.0).abs() < 1e-9, "{nrm}");
        // The frame and title block are the sheet's own: owned by none.
        assert!(owned.iter().any(|o| !o));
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
        let shown = show(&mut s, "b", "fab", false).unwrap();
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
        let e = show(&mut s, "b", "nope", false).unwrap_err();
        assert_eq!(e.code, Code::BoardDocumentNotFound);
        assert_eq!(e.details["documents"], serde_json::json!(["fab", "fab2"]));
    }
    /// The fabrication document's file with a second view, `v2`, and the
    /// two sides of a merge on it: ours removes `v2`, theirs adds `d3`, a
    /// copy of `d1`, on `v2`. They merge clean, to a document `judge`
    /// refuses (a dimension on a view it doesn't have).
    pub(crate) fn merged_with_a_dangling_view(file: &Value) -> Value {
        let mut base = file.clone();
        base["views"]["v2"] = base["views"]["v1"].clone();
        let mut ours = base.clone();
        ours["views"].as_object_mut().unwrap().remove("v2");
        let mut theirs = base.clone();
        let mut d3 = base["annotations"]["d1"].clone();
        d3["view"] = json!("v2");
        theirs["annotations"]["d3"] = d3;
        let m = crate::merge::merge(Some(&base), &ours, &theirs);
        assert!(m.is_clean(), "{:?}", m.conflicts);
        m.value
    }

    #[test]
    fn layout_refuses_a_document_with_a_dimension_on_a_missing_view() {
        let (dir, mut s) = session_with_board();
        create(
            &mut s,
            "b",
            &CreateAsk {
                kind: "fabrication",
                ..CreateAsk::default()
            },
            None,
        )
        .unwrap();
        let path = dir.path().join("board/boards/b/documents/fab.json");
        let file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let merged = merged_with_a_dangling_view(&file);
        assert_eq!(merged["annotations"]["d3"]["view"], "v2");
        assert!(merged["views"].get("v2").is_none());
        std::fs::write(&path, serde_json::to_string(&merged).unwrap()).unwrap();
        let mut s = Session::open(&dir.path().join("board")).unwrap();
        // It loads, its fault recorded, and layout refuses it rather than
        // indexing the missing view; nothing is written.
        let before = std::fs::read(&path).unwrap();
        for dry in [true, false] {
            let e = layout_cmd(&mut s, "b", "fab", dry, None).unwrap_err();
            assert_eq!(e.code, Code::InvalidDocument, "{e:?}");
            assert_eq!(e.details["pointer"], "/annotations/d3/view", "{e:?}");
        }
        assert_eq!(std::fs::read(&path).unwrap(), before);
        // Placing it directly doesn't panic either: the dimension on the
        // missing view is left where it is.
        let mut body = merged;
        let o = body.as_object_mut().unwrap();
        o.remove("kind");
        o.remove("format");
        let doc: Document = serde_json::from_value(body).unwrap();
        let bid = crate::id::Id::parse("b", "board").unwrap();
        let did = crate::id::Id::parse("fab", "document").unwrap();
        let inp = inputs(&mut s, &bid, &did).unwrap();
        let placed = layout::place(&layout::strip(&doc), &inp);
        assert!(placed.views.values().all(|v| v.at.is_some()));
    }

    #[test]
    fn edits_are_all_or_nothing_and_layout_and_renames_hold() {
        let (_dir, mut s) = session_with_board();
        create(
            &mut s,
            "b",
            &CreateAsk {
                kind: "fabrication",
                ..CreateAsk::default()
            },
            None,
        )
        .unwrap();
        let ops = serde_json::json!([
            {"op": "set", "fields": {"fields": {"finish": "ENIG", "class": "2"}}},
            {"op": "add", "kind": "annotation", "value": {"type": "diameter", "view": "v1", "of": "hole/nope"}},
        ]);
        // The second op's reference doesn't resolve: the batch is refused
        // and nothing is written.
        let before = s.project().boards[&crate::id::Id::parse("b", "board").unwrap()]
            .revision
            .clone();
        let e = edit(&mut s, "b", "fab", ops.as_array().unwrap(), None).unwrap_err();
        assert_eq!(e.code, Code::DrawingReferenceUnresolved);
        assert_eq!(
            s.project().boards[&crate::id::Id::parse("b", "board").unwrap()].revision,
            before
        );
        let ops = serde_json::json!([
            {"op": "set", "fields": {"fields": {"finish": "ENIG"}}},
            {"op": "move", "id": "v1", "at": ["150mm", "140mm"]},
            {"op": "add", "kind": "annotation", "id": "n9", "value": {"type": "note", "sheet": "s1", "text": "SEE {finish}"}},
        ]);
        let made = edit(&mut s, "b", "fab", ops.as_array().unwrap(), None).unwrap();
        assert_eq!(
            made["file"]["views"]["v1"]["at"],
            serde_json::json!([150_000_000, 140_000_000])
        );
        assert!(
            made["file"]["annotations"]["n9"]["at"].is_array(),
            "layout placed the new note"
        );
        let bad = serde_json::json!([{"op": "remove", "id": "d99"}]);
        let e = edit(&mut s, "b", "fab", bad.as_array().unwrap(), None).unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].as_str()),
            (Code::InvalidParam, Some("/ops/0/id"))
        );
        // A dry layout writes nothing; a real one moves v1 back to its slot.
        let dry = layout_cmd(&mut s, "b", "fab", true, None).unwrap();
        assert_ne!(
            dry["file"]["views"]["v1"]["at"],
            serde_json::json!([150_000_000, 140_000_000])
        );
        rename(&mut s, "b", "fab", "fab-main", None).unwrap();
        assert!(show(&mut s, "b", "fab", false).is_err());
        delete(&mut s, "b", &["fab-main".into()], None).unwrap();
        assert!(
            list(&mut s, "b").unwrap()["documents"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}
