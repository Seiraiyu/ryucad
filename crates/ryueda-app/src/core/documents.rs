//! The Documents tile's model (ryueda 20.F, design 1357 phase 10): a
//! board's documents from `board.document.list`, the chosen one's sheet
//! from `board.document.show --items` (its items, each view's and
//! annotation's ranges into them, and where each stands), its lint
//! findings and scores, a 2D camera over the sheet, picking, drags, the
//! note, dimension and fields forms, and the export's choices. Nothing
//! here talks to the daemon: the window sends what these make and hands
//! back what comes.
//!
//! People don't draft: the tile adds no view or dimension. A drag moves
//! a view or an annotation (`move`), a form sets a note's text, a
//! dimension's text, tolerance and precision, or the document's fields
//! (`set`), a click adds a note (`add`), a finding's fix is its own
//! batch: each one `board.document.edit`.

use ryu_app::canvas::inside;
pub use ryu_app::canvas::{Camera, P};
use ryu_app::panel::table::Counted;
use ryu_app::sheet::{Item, bounds_of, point, range};
use ryu_doc::error::Error;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::ops::Range;

/// One of the board's documents, as `board.document.list` gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub name: String,
    /// `fabrication`, `assembly` or `custom`.
    pub kind: String,
    pub sheets: usize,
    /// Why its file doesn't read.
    pub error: Option<String>,
}

/// The documents of a `board.document.list` answer.
pub fn entries(v: &Value) -> Vec<Entry> {
    v["documents"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| Entry {
            id: s(&d["id"]),
            name: s(&d["name"]),
            kind: s(&d["type"]),
            sheets: d["sheets"].as_u64().unwrap_or(0) as usize,
            error: d["error"]["message"].as_str().map(str::to_owned),
        })
        .collect()
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").to_owned()
}

/// A view or annotation as drawn: its key, its items, and where it
/// stands (what a drag moves).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub key: String,
    /// An annotation's type (`linear`, `note`, `table`, `datum`…); a
    /// view's is `view`.
    pub kind: String,
    /// An annotation's view.
    pub view: Option<String>,
    pub items: Vec<Range<usize>>,
    /// Its place as its file holds it (sheet mm): a view's, a table's and
    /// a note's on the sheet, a dimension's from its view's centre.
    pub at: Option<P>,
    /// A linear or ordinate dimension's offset along `normal`.
    pub offset: Option<f64>,
    pub normal: Option<P>,
}

impl Frame {
    fn read(v: &Value, key: &str, kind: &str) -> Frame {
        let p = &v["placed"];
        Frame {
            key: s(&v[key]),
            kind: kind.to_owned(),
            view: v["view"].as_str().map(str::to_owned),
            items: v["items"]
                .as_array()
                .into_iter()
                .flatten()
                .map(range)
                .collect(),
            at: point(&p["at_mm"]),
            offset: p["offset_mm"].as_f64(),
            normal: point(&p["normal"]),
        }
    }

    /// Whether item `i` is one of its own.
    pub fn owns(&self, i: usize) -> bool {
        self.items.iter().any(|r| r.contains(&i))
    }

    /// Whether it is a dimension (its form edits text, tolerance and
    /// precision).
    pub fn is_dimension(&self) -> bool {
        ["linear", "ordinate", "radius", "diameter"].contains(&self.kind.as_str())
    }
}

/// The chosen sheet, as `board.document.show --items` built it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    pub board: String,
    pub document: String,
    pub sheet: String,
    /// The board's revision it was built at: what a write is guarded by.
    pub revision: Option<String>,
    pub paper: P,
    pub items: Vec<Item>,
    pub views: Vec<Frame>,
    pub annotations: Vec<Frame>,
    /// Every sheet's key, in order.
    pub sheets: Vec<String>,
    /// Fields its notes ask for that the document doesn't fill.
    pub missing: Vec<String>,
    /// The document as written.
    pub file: Value,
}

impl Sheet {
    /// Sheet `want` (the first when it is gone or `None`) of a `show
    /// --items` answer; `None` when the document has no sheet.
    pub fn from_answer(v: &Value, want: Option<&str>) -> Option<Sheet> {
        let all = v["sheets"].as_array()?;
        let j = want
            .and_then(|w| all.iter().find(|x| x["sheet"] == w))
            .or_else(|| all.first())?;
        let raw = j["items"].as_array().cloned().unwrap_or_default();
        Some(Sheet {
            board: s(&v["board"]).trim_start_matches("board/").to_owned(),
            document: s(&v["document"]),
            sheet: s(&j["sheet"]),
            revision: v["revision"].as_str().map(str::to_owned),
            paper: point(&j["paper_mm"]).unwrap_or([431.8, 279.4]),
            items: ryu_app::sheet::items(&raw),
            views: j["views"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|w| Frame::read(w, "view", "view"))
                .collect(),
            annotations: j["annotations"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|a| Frame::read(a, "annotation", a["type"].as_str().unwrap_or("")))
                .collect(),
            sheets: all.iter().map(|x| s(&x["sheet"])).collect(),
            missing: v["missing_fields"]
                .as_array()
                .into_iter()
                .flatten()
                .map(s)
                .collect(),
            file: v["file"].clone(),
        })
    }

    /// The view or annotation `key`.
    pub fn frame(&self, key: &str) -> Option<&Frame> {
        self.views
            .iter()
            .chain(&self.annotations)
            .find(|f| f.key == key)
    }

    /// The box round everything `key` drew.
    pub fn bounds(&self, key: &str) -> Option<[P; 2]> {
        let f = self.frame(key)?;
        f.items
            .iter()
            .filter_map(|r| bounds_of(&self.items, r.clone()))
            .reduce(|a, b| {
                [
                    [a[0][0].min(b[0][0]), a[0][1].min(b[0][1])],
                    [a[1][0].max(b[1][0]), a[1][1].max(b[1][1])],
                ]
            })
    }
}

/// What a click on the sheet chose: a view, table, note, dimension or
/// datum, by key.
pub type Pick = String;

/// What lies at sheet point `p` within `reach` mm: an annotation first
/// (the last drawn on top), then the view whose box holds it.
pub fn pick(sheet: &Sheet, p: P, reach: f64) -> Option<Pick> {
    for a in sheet.annotations.iter().rev() {
        if sheet.bounds(&a.key).is_some_and(|b| inside(p, b, reach)) {
            return Some(a.key.clone());
        }
    }
    sheet
        .views
        .iter()
        .rev()
        .find(|v| sheet.bounds(&v.key).is_some_and(|b| inside(p, b, 0.0)))
        .map(|v| v.key.clone())
}

/// A length on the sheet as an op writes it: millimetres to a
/// thousandth.
pub fn mm(x: f64) -> String {
    let r = (x * 1000.0).round() / 1000.0;
    format!("{}mm", if r == 0.0 { 0.0 } else { r })
}

/// The `board.document.edit` ops a drag of `key` by `d` sheet mm writes,
/// or why it writes none: a linear or ordinate dimension's offset along
/// its normal (and its text's place, when written); anything else's
/// place.
pub fn drag_ops(sheet: &Sheet, key: &str, d: P) -> Result<Value, &'static str> {
    if d[0] == 0.0 && d[1] == 0.0 {
        return Err("nothing moved");
    }
    let f = sheet.frame(key).ok_or("it is gone")?;
    if f.kind == "datum" {
        return Err("a datum stands on the board: set its origin");
    }
    let moved = |at: P| json!([mm(at[0] + d[0]), mm(at[1] + d[1])]);
    match (f.offset, f.normal, f.at) {
        (Some(o), Some(n), at) => {
            let mut op =
                json!({"op": "move", "id": key, "offset": mm(o + d[0] * n[0] + d[1] * n[1])});
            if let Some(at) = at {
                op["at"] = moved(at);
            }
            Ok(json!([op]))
        }
        (_, _, Some(at)) => Ok(json!([{"op": "move", "id": key, "at": moved(at)}])),
        _ => Err("it has no place yet: lay the document out first"),
    }
}

/// The op that adds a note reading `text` at sheet point `at` on `sheet`.
pub fn note_at(sheet: &str, at: P, text: &str) -> Value {
    json!([{
        "op": "add", "kind": "annotation",
        "value": {"type": "note", "sheet": sheet, "at": [mm(at[0]), mm(at[1])], "text": text},
    }])
}

/// A note's form: its text as written, or its template's, which the
/// first edit makes the note's own (#1903).
#[derive(Clone, Debug, PartialEq)]
pub struct NoteForm {
    pub key: String,
    pub text: String,
    pub was: String,
    /// The template whose text this is, until it is edited.
    pub template: Option<String>,
    /// False for a template this build doesn't know: `text` is then its
    /// name, and nothing is written over it.
    pub editable: bool,
}

impl NoteForm {
    pub fn from_file(file: &Value, key: &str) -> Option<NoteForm> {
        let a = &file["annotations"][key];
        if a["type"] != "note" {
            return None;
        }
        let template = match a["text"] {
            Value::Null => a["template"].as_str(),
            _ => None,
        };
        let known = template.map(ryueda::board::document::notes::template);
        let text = match (template, known) {
            (Some(_), Some(Some(t))) => t,
            (Some(t), _) => t,
            (None, _) => a["text"].as_str().unwrap_or_default(),
        };
        Some(NoteForm {
            key: key.to_owned(),
            was: text.to_owned(),
            text: text.to_owned(),
            template: template.map(str::to_owned),
            editable: known != Some(None),
        })
    }

    /// What the form says of where its text comes from.
    pub fn hint(&self) -> Option<String> {
        let t = self.template.as_ref()?;
        Some(if self.editable {
            format!("From the {t} template. Your first edit makes this text the note's own.")
        } else {
            format!("This ryueda doesn't know the {t} template: update it to edit this note.")
        })
    }

    pub fn dirty(&self) -> bool {
        self.text != self.was
    }

    /// The op that writes it, or why it can't.
    pub fn op(&self) -> Result<Value, String> {
        if !self.editable {
            return Err("this ryueda doesn't know the note's template".into());
        }
        if self.text.trim().is_empty() {
            return Err("a note says something: delete it otherwise".into());
        }
        Ok(json!([{"op": "set", "id": self.key, "fields": {"text": self.text, "template": null}}]))
    }
}

/// The tolerances a board document's dimension takes.
pub const TOLERANCES: [&str; 5] = ["none", "symmetric", "deviation", "basic", "reference"];

/// A dimension's form: its text (`<>` stands for the value), tolerance
/// and precision, as written.
#[derive(Clone, Debug, PartialEq)]
pub struct DimensionForm {
    pub key: String,
    pub text: String,
    /// One of [`TOLERANCES`].
    pub tolerance: &'static str,
    /// A symmetric tolerance, or a deviation's upper, in mm.
    pub upper: String,
    /// A deviation's lower, in mm.
    pub lower: String,
    /// Decimal places; empty for the document's.
    pub precision: String,
    was: (String, &'static str, String, String, String),
}

/// Sheet nanometres as the form's millimetres, all of them: an edit to the
/// dimension's text writes its tolerance too.
fn nm_text(v: &Value) -> String {
    let text = v.as_i64().map(crate::core::rules::mm);
    text.map(|t| t.trim_end_matches("mm").to_owned())
        .unwrap_or_default()
}

impl DimensionForm {
    pub fn from_file(file: &Value, key: &str) -> Option<DimensionForm> {
        let a = &file["annotations"][key];
        if !["linear", "ordinate", "radius", "diameter"].contains(&a["type"].as_str()?) {
            return None;
        }
        let t = &a["tolerance"];
        let (tolerance, upper, lower) = if let Some(x) = t.get("symmetric") {
            ("symmetric", nm_text(x), String::new())
        } else if let Some(d) = t.get("deviation") {
            ("deviation", nm_text(&d[0]), nm_text(&d[1]))
        } else if t == "basic" {
            ("basic", String::new(), String::new())
        } else if t == "reference" {
            ("reference", String::new(), String::new())
        } else {
            ("none", String::new(), String::new())
        };
        let text = a["text"].as_str().unwrap_or("").to_owned();
        let precision = a["precision"]
            .as_u64()
            .map(|p| p.to_string())
            .unwrap_or_default();
        Some(DimensionForm {
            key: key.to_owned(),
            was: (
                text.clone(),
                tolerance,
                upper.clone(),
                lower.clone(),
                precision.clone(),
            ),
            text,
            tolerance,
            upper,
            lower,
            precision,
        })
    }

    pub fn dirty(&self) -> bool {
        (
            self.text.clone(),
            self.tolerance,
            self.upper.clone(),
            self.lower.clone(),
            self.precision.clone(),
        ) != self.was
    }

    /// As the file has it.
    pub fn written(&self) -> DimensionForm {
        let mut f = self.clone();
        f.revert();
        f
    }

    pub fn revert(&mut self) {
        let w = self.was.clone();
        (
            self.text,
            self.tolerance,
            self.upper,
            self.lower,
            self.precision,
        ) = w;
    }

    /// The op that writes it, or why it can't.
    pub fn op(&self) -> Result<Value, String> {
        let text = self.text.trim();
        if !text.is_empty() && text.matches("<>").count() != 1 {
            return Err("a dimension's text holds <> once, for its value".into());
        }
        let len = |x: &str, what: &str| -> Result<String, String> {
            let x = x.trim();
            x.parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|_| format!("{x}mm"))
                .ok_or_else(|| format!("{what} is a length in mm, such as 0.1"))
        };
        let tolerance = match self.tolerance {
            "symmetric" => json!({"symmetric": len(&self.upper, "the tolerance")?}),
            "deviation" => {
                json!({"deviation": [len(&self.upper, "the upper deviation")?, len(&self.lower, "the lower deviation")?]})
            }
            "basic" => json!("basic"),
            "reference" => json!("reference"),
            _ => Value::Null,
        };
        let precision = match self.precision.trim() {
            "" => Value::Null,
            p => match p.parse::<u32>() {
                Ok(n) if n <= 6 => json!(n),
                _ => return Err("precision is 0 to 6 decimal places".into()),
            },
        };
        Ok(json!([{"op": "set", "id": self.key, "fields": {
            "text": if text.is_empty() { Value::Null } else { json!(text) },
            "tolerance": tolerance,
            "precision": precision,
        }}]))
    }
}

/// The document's fields (`{finish}`, `{class}`, the title block's
/// `number`…), as rows of name and value, the missing ones last.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FieldsForm {
    pub rows: Vec<(String, String)>,
    was: Vec<(String, String)>,
}

impl FieldsForm {
    /// The fields of `file`, and a blank row for each of `missing`.
    pub fn from_file(file: &Value, missing: &[String]) -> FieldsForm {
        let mut rows: Vec<(String, String)> = file["fields"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), s(v)))
            .collect();
        for m in missing {
            if !rows.iter().any(|(k, _)| k == m) {
                rows.push((m.clone(), String::new()));
            }
        }
        FieldsForm {
            was: rows.clone(),
            rows,
        }
    }

    pub fn dirty(&self) -> bool {
        self.rows != self.was
    }

    /// Whether row `k` isn't as the file has it.
    pub fn changed(&self, k: usize) -> bool {
        self.rows.get(k) != self.was.get(k)
    }

    /// The op that writes every field (the map is replaced whole), rows
    /// with no value left out; or the first name that can't be one.
    pub fn op(&self) -> Result<Value, String> {
        let mut fields = BTreeMap::new();
        for (k, v) in &self.rows {
            let k = k.trim();
            if v.trim().is_empty() && k.is_empty() {
                continue;
            }
            let ok = k
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
                && k.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            if !ok {
                return Err(format!("{k:?} isn't a field name: a-z, 0-9 and _"));
            }
            if !v.trim().is_empty() {
                fields.insert(k.to_owned(), v.trim().to_owned());
            }
        }
        Ok(json!([{"op": "set", "fields": {"fields": fields}}]))
    }
}

/// One lint finding: what it says, its sheet, the keys it is about and
/// its fixes (op batches).
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub code: String,
    pub severity: String,
    pub message: String,
    pub sheet: Option<String>,
    pub keys: Vec<String>,
    pub fixes: Vec<Value>,
    pub points: i64,
}

/// The findings and each sheet's score in a `board.document.lint`
/// answer for `document`.
pub fn findings(v: &Value, document: &str) -> (Vec<Finding>, BTreeMap<String, i64>) {
    let Some(d) = v["documents"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|d| d["document"] == document)
    else {
        return Default::default();
    };
    let found = d["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| {
            let de = &f["details"];
            let mut keys: Vec<String> = Vec::new();
            for k in ["annotation", "view"] {
                if let Some(x) = de[k].as_str() {
                    keys.push(x.to_owned());
                }
            }
            for k in ["annotations", "views"] {
                keys.extend(de[k].as_array().into_iter().flatten().map(s));
            }
            Finding {
                code: s(&f["code"]),
                severity: s(&f["severity"]),
                message: s(&f["message"]),
                sheet: de["sheet"].as_str().map(str::to_owned),
                keys,
                fixes: de["fixes"].as_array().cloned().unwrap_or_default(),
                points: de["points"].as_i64().unwrap_or(0),
            }
        })
        .collect();
    let scores = d["scores"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| v.as_i64().map(|x| (k.clone(), x)))
        .collect();
    (found, scores)
}

/// The formats a document exports to.
pub const FORMATS: [&str; 3] = ["pdf", "svg", "dxf"];

/// The file an export of `document` on `board` in `format` is named
/// unless the person says otherwise, as `board export` names its
/// documents: in the project's folder ([`export_file`]).
pub fn export_path(board: &str, document: &str, format: &str) -> String {
    format!("{board}-{document}.{format}")
}

/// The file the export row names: a relative name is in the project's
/// folder `root`.
pub fn export_file(root: &std::path::Path, named: &str) -> std::path::PathBuf {
    root.join(named.trim())
}

/// What the tile holds between frames.
#[derive(Debug, Default)]
pub struct Documents {
    /// The board whose documents are shown.
    pub board: Option<String>,
    /// `None` until `board.document.list` answers.
    pub list: Option<Vec<Entry>>,
    pub chosen: Option<String>,
    /// The sheet asked for, by key.
    pub want_sheet: Option<String>,
    pub sheet: Option<Sheet>,
    pub findings: Counted<Vec<Finding>>,
    /// The lint's score of each sheet, by its key.
    pub scores: BTreeMap<String, i64>,
    pub camera: Option<Camera>,
    pub selected: Option<Pick>,
    pub note: Option<NoteForm>,
    pub dimension: Option<DimensionForm>,
    pub fields: Option<FieldsForm>,
    /// A click adds a note there (Add note pressed).
    pub adding_note: bool,
    /// A note is being added: the annotations there were before it, so
    /// the sheet read after it selects the new one.
    pub added_from: Option<Vec<String>>,
    /// The export's format and file.
    pub export_format: usize,
    pub export_path: String,
    /// Why the last list, show or lint was refused.
    pub error: Option<Error>,
    /// A write is on its way: the forms wait.
    pub saving: bool,
}

impl Documents {
    /// The list read: the chosen document kept while it is still there,
    /// else the first.
    pub fn listed(&mut self, v: &Value) {
        let list = self.list.insert(entries(v));
        if self
            .chosen
            .as_ref()
            .is_none_or(|c| !list.iter().any(|e| &e.id == c))
        {
            self.chosen = list.first().map(|e| e.id.clone());
            self.sheet = None;
            self.camera = None;
            self.selected = None;
            // The last document's: its fixes mustn't reach this one.
            self.findings.clear();
            self.scores.clear();
            self.export_path.clear();
        }
    }

    /// A `show --items` answer read: the forms follow the file, and what
    /// was selected stays when it is still there. A form being typed in
    /// (changed and not yet applied) is kept: another write's answer
    /// mustn't wipe what a person is typing.
    pub fn shown(&mut self, v: &Value) {
        self.error = None;
        self.sheet = Sheet::from_answer(v, self.want_sheet.as_deref());
        let Some(sh) = &self.sheet else { return };
        if let Some(before) = &self.added_from {
            let added = sh.file["annotations"].as_object().and_then(|a| {
                a.iter()
                    .find(|(k, v)| {
                        v["type"] == "note" && !before.contains(k) && sh.frame(k).is_some()
                    })
                    .map(|(k, _)| k.clone())
            });
            if let Some(k) = added {
                self.added_from = None;
                self.selected = Some(k);
                self.note = None;
            }
        }
        if self
            .selected
            .as_ref()
            .is_some_and(|k| sh.frame(k).is_none())
        {
            self.selected = None;
        }
        let fields = FieldsForm::from_file(&sh.file, &sh.missing);
        let sel = self.selected.clone();
        let typing = |key: &str| sel.as_deref() == Some(key);
        let note = self.note.take().filter(|f| f.dirty() && typing(&f.key));
        let dimension = self
            .dimension
            .take()
            .filter(|f| f.dirty() && typing(&f.key));
        let kept_fields = self.fields.take().filter(FieldsForm::dirty);
        self.choose(sel);
        self.note = note.or(self.note.take());
        self.dimension = dimension.or(self.dimension.take());
        self.fields = Some(kept_fields.unwrap_or(fields));
    }

    /// The annotations of the shown sheet's file, by key.
    pub fn annotation_keys(&self) -> Vec<String> {
        self.sheet
            .as_ref()
            .and_then(|sh| sh.file["annotations"].as_object())
            .map(|a| a.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// Selects `pick`, opening its form.
    pub fn choose(&mut self, pick: Option<Pick>) {
        let file = self.sheet.as_ref().map(|s| &s.file);
        self.note = pick
            .as_deref()
            .zip(file)
            .and_then(|(k, f)| NoteForm::from_file(f, k));
        self.dimension = pick
            .as_deref()
            .zip(file)
            .and_then(|(k, f)| DimensionForm::from_file(f, k));
        self.selected = pick;
    }

    /// The finding's keys' box on the shown sheet, grown by 20 mm: what
    /// its Show frames. The whole paper when it names nothing drawn.
    pub fn finding_box(&self, f: &Finding) -> Option<[P; 2]> {
        let sh = self.sheet.as_ref()?;
        let b = f
            .keys
            .iter()
            .filter_map(|k| sh.bounds(k))
            .reduce(|a, b| {
                [
                    [a[0][0].min(b[0][0]), a[0][1].min(b[0][1])],
                    [a[1][0].max(b[1][0]), a[1][1].max(b[1][1])],
                ]
            })
            .unwrap_or([[0.0, 0.0], sh.paper]);
        Some([
            [b[0][0] - 20.0, b[0][1] - 20.0],
            [b[1][0] + 20.0, b[1][1] + 20.0],
        ])
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A `show --items` answer of a sheet with a view, a linear dimension
    /// on it, a table and a note: what the daemon sends.
    pub(crate) fn answer() -> Value {
        let line = |a: [f64; 2], b: [f64; 2]| {
            json!({"path": {"start": a, "segments": [{"line": b}], "closed": false},
                   "stroke": {"colour": "#000000", "width": 0.35, "dash": []}})
        };
        json!({
            "board": "board/buck", "document": "fab", "revision": "r1",
            "reference": "buck:document/fab",
            "file": {
                "kind": "ryueda.board-document", "format": 1, "name": "Fab", "type": "fabrication",
                "fields": {"finish": "ENIG"},
                "sheets": {"s1": {"size": "ansi_b"}},
                "views": {"v1": {"sheet": "s1", "at": [100_000_000, 120_000_000], "content": "fabrication"}},
                "annotations": {
                    "d1": {"type": "linear", "view": "v1", "a": "outline", "extent": "x", "offset": -12_000_000, "precision": 2},
                    "t1": {"type": "table", "sheet": "s1", "table": "drill", "at": [300_000_000, 200_000_000]},
                    "n1": {"type": "note", "sheet": "s1", "at": [300_000_000, 60_000_000], "template": "fab-notes"},
                },
            },
            "missing_fields": ["class"],
            "sheets": [{
                "sheet": "s1", "paper_mm": [431.8, 279.4],
                "items": [
                    line([0.0, 0.0], [431.8, 0.0]),
                    line([80.0, 100.0], [120.0, 100.0]),
                    line([80.0, 140.0], [120.0, 140.0]),
                    line([80.0, 88.0], [120.0, 88.0]),
                    line([300.0, 200.0], [340.0, 180.0]),
                    {"text": "NOTES", "at": [300.0, 60.0], "size": 3.5, "angle": 0.0, "anchor": "start", "colour": "#000000"},
                    {"text": "FAB", "at": [100.0, 92.0], "size": 3.5, "angle": 0.0, "anchor": "middle", "colour": "#000000"},
                ],
                "views": [{"view": "v1", "at_mm": [100.0, 120.0], "bounds_mm": [[80.0, 100.0], [120.0, 140.0]],
                           "items": [[1, 3], [6, 7]], "placed": {"at_mm": [100.0, 120.0], "offset_mm": null, "normal": null}}],
                "annotations": [
                    {"annotation": "d1", "type": "linear", "view": "v1", "items": [[3, 4]],
                     "placed": {"at_mm": null, "offset_mm": -12.0, "normal": [0.0, -1.0]}},
                    {"annotation": "n1", "type": "note", "view": null, "items": [[5, 6]],
                     "placed": {"at_mm": [300.0, 60.0], "offset_mm": null, "normal": null}},
                    {"annotation": "t1", "type": "table", "view": null, "items": [[4, 5]],
                     "placed": {"at_mm": [300.0, 200.0], "offset_mm": null, "normal": null}},
                ],
            }],
        })
    }

    #[test]
    fn a_list_reads_each_document_and_says_what_doesnt_read() {
        let v = json!({"board": "board/buck", "documents": [
            {"id": "fab", "name": "Fabrication", "type": "fabrication", "sheets": 1},
            {"id": "old", "error": {"code": "invalid_document", "message": "bad"}},
        ]});
        let mut d = Documents::default();
        d.listed(&v);
        let list = d.list.as_ref().expect("read");
        assert_eq!(list.len(), 2);
        assert_eq!((list[0].kind.as_str(), list[0].sheets), ("fabrication", 1));
        assert_eq!(list[1].error.as_deref(), Some("bad"));
        assert_eq!(d.chosen.as_deref(), Some("fab"));
        // Chosen and still listed: kept.
        d.chosen = Some("old".into());
        d.listed(&v);
        assert_eq!(d.chosen.as_deref(), Some("old"));
    }

    #[test]
    fn a_sheet_reads_its_items_frames_places_and_fields() {
        let sh = Sheet::from_answer(&answer(), None).unwrap();
        assert_eq!(
            (sh.board.as_str(), sh.document.as_str(), sh.sheet.as_str()),
            ("buck", "fab", "s1")
        );
        assert_eq!(sh.items.len(), 7);
        let v1 = sh.frame("v1").unwrap();
        assert_eq!(v1.items, vec![1..3, 6..7]);
        assert!(v1.owns(6) && !v1.owns(3));
        assert_eq!(v1.at, Some([100.0, 120.0]));
        let d1 = sh.frame("d1").unwrap();
        assert!(d1.is_dimension());
        assert_eq!((d1.offset, d1.normal), (Some(-12.0), Some([0.0, -1.0])));
        assert_eq!(sh.bounds("v1").map(|b| b[0][1]), Some(91.125));
        assert_eq!(sh.missing, ["class"]);
        assert!(Sheet::from_answer(&json!({"sheets": []}), None).is_none());
    }

    #[test]
    fn picking_takes_an_annotation_then_a_view() {
        let sh = Sheet::from_answer(&answer(), None).unwrap();
        // On the dimension's line, inside the view's box too.
        assert_eq!(pick(&sh, [100.0, 88.5], 1.0).as_deref(), Some("d1"));
        assert_eq!(pick(&sh, [100.0, 120.0], 1.0).as_deref(), Some("v1"));
        assert_eq!(pick(&sh, [320.0, 190.0], 1.0).as_deref(), Some("t1"));
        assert_eq!(pick(&sh, [10.0, 250.0], 1.0), None);
    }

    #[test]
    fn a_drag_moves_a_views_place_and_a_dimensions_offset_along_its_normal() {
        let sh = Sheet::from_answer(&answer(), None).unwrap();
        assert_eq!(
            drag_ops(&sh, "v1", [5.0, -2.5]).unwrap(),
            json!([{"op": "move", "id": "v1", "at": ["105mm", "117.5mm"]}])
        );
        // Down 3 mm along a normal pointing down: the offset grows by 3.
        assert_eq!(
            drag_ops(&sh, "d1", [7.0, -3.0]).unwrap(),
            json!([{"op": "move", "id": "d1", "offset": "-9mm"}])
        );
        assert_eq!(
            drag_ops(&sh, "t1", [-10.0, 0.0]).unwrap(),
            json!([{"op": "move", "id": "t1", "at": ["290mm", "200mm"]}])
        );
        assert!(drag_ops(&sh, "v1", [0.0, 0.0]).is_err());
        assert!(drag_ops(&sh, "v9", [1.0, 0.0]).is_err());
    }

    #[test]
    fn a_note_is_added_at_a_click_and_its_text_set() {
        assert_eq!(
            note_at("s1", [12.3456, 7.0], "DO NOT SCALE"),
            json!([{"op": "add", "kind": "annotation", "value": {
                "type": "note", "sheet": "s1", "at": ["12.346mm", "7mm"], "text": "DO NOT SCALE"}}])
        );
        let file = &answer()["file"];
        let mut f = NoteForm::from_file(file, "n1").unwrap();
        assert_eq!(f.text, ryueda::board::document::notes::FAB_NOTES);
        assert_eq!(f.template.as_deref(), Some("fab-notes"));
        assert_eq!(
            f.hint().unwrap(),
            "From the fab-notes template. Your first edit makes this text the note's own."
        );
        assert!(!f.dirty(), "looked at, nothing to write");
        f.text = "FINISH {finish}".into();
        assert_eq!(
            f.op().unwrap(),
            json!([{"op": "set", "id": "n1", "fields": {"text": "FINISH {finish}", "template": null}}])
        );
        f.text = " ".into();
        assert!(f.op().is_err());
        assert!(NoteForm::from_file(file, "d1").is_none());
        // A note with its own text says nothing of a template, and one
        // of a template this build lacks is shown, never written over.
        let other = json!({"annotations": {
            "n1": {"type": "note", "text": "OWN"},
            "n2": {"type": "note", "template": "newer-notes"},
        }});
        let own = NoteForm::from_file(&other, "n1").unwrap();
        assert_eq!((own.text.as_str(), own.hint()), ("OWN", None));
        let mut f = NoteForm::from_file(&other, "n2").unwrap();
        assert_eq!(f.text, "newer-notes");
        assert!(!f.editable && f.hint().unwrap().contains("doesn't know"));
        f.text = "X".into();
        assert!(f.op().is_err());
    }

    /// A tolerance is written with an edit to the text, so the form has all
    /// of it: 0.0127 mm was written as 0.013 (#2809).
    #[test]
    fn an_edit_to_a_dimensions_text_rounds_no_tolerance() {
        let file = json!({"annotations": {"d1": {"type": "linear",
            "tolerance": {"deviation": [12_700, -1]}}}});
        let mut f = DimensionForm::from_file(&file, "d1").unwrap();
        f.text = "<> TYP".into();
        let op = f.op().unwrap();
        let want = json!({"deviation": ["0.0127mm", "-0.000001mm"]});
        assert_eq!(op[0]["fields"]["tolerance"], want);
    }

    #[test]
    fn the_dimension_form_reads_the_file_and_sets_what_changed() {
        let file = &answer()["file"];
        let mut f = DimensionForm::from_file(file, "d1").unwrap();
        assert_eq!(
            (f.tolerance, f.precision.as_str(), f.text.as_str()),
            ("none", "2", "")
        );
        f.tolerance = "symmetric";
        f.upper = "0.1".into();
        f.text = "<> MAX".into();
        assert!(f.dirty());
        assert_eq!(
            f.op().unwrap(),
            json!([{"op": "set", "id": "d1", "fields": {"text": "<> MAX", "tolerance": {"symmetric": "0.1mm"}, "precision": 2}}])
        );
        f.text = "NO VALUE".into();
        assert!(f.op().is_err());
        f.text.clear();
        f.tolerance = "deviation";
        f.lower = "-0.05".into();
        assert_eq!(
            f.op().unwrap()[0]["fields"]["tolerance"],
            json!({"deviation": ["0.1mm", "-0.05mm"]})
        );
        f.precision = "9".into();
        assert!(f.op().is_err());
        f.revert();
        assert!(!f.dirty());
        assert!(DimensionForm::from_file(file, "t1").is_none());
        // A written tolerance reads back in mm.
        let mut file = file.clone();
        file["annotations"]["d1"]["tolerance"] = json!({"deviation": [100_000, -50_000]});
        let f = DimensionForm::from_file(&file, "d1").unwrap();
        assert_eq!((f.upper.as_str(), f.lower.as_str()), ("0.1", "-0.05"));
    }

    #[test]
    fn the_fields_form_writes_every_field_and_offers_the_missing() {
        let sh = Sheet::from_answer(&answer(), None).unwrap();
        let mut f = FieldsForm::from_file(&sh.file, &sh.missing);
        assert_eq!(
            f.rows,
            [
                ("finish".into(), "ENIG".into()),
                ("class".into(), String::new())
            ]
        );
        f.rows[1].1 = "3".into();
        assert!(f.dirty());
        assert_eq!(
            f.op().unwrap(),
            json!([{"op": "set", "fields": {"fields": {"class": "3", "finish": "ENIG"}}}])
        );
        f.rows.push(("Bad Name".into(), "x".into()));
        assert!(f.op().is_err());
    }

    #[test]
    fn findings_read_their_keys_fixes_and_scores_and_show_frames_them() {
        let v = json!({"board": "board/buck", "documents": [{"document": "fab", "scores": {"s1": 92},
            "findings": [{"code": "dwg_field_missing", "severity": "warning", "message": "class has no value",
                "details": {"sheet": "s1", "annotation": "n1", "field": "class", "points": 8,
                            "fixes": [[{"op": "set", "fields": {"fields": {"class": "2", "finish": "ENIG"}}}]]}}]}]});
        let (found, scores) = findings(&v, "fab");
        assert_eq!(scores["s1"], 92);
        assert_eq!(found[0].keys, ["n1"]);
        assert_eq!(found[0].fixes.len(), 1);
        assert_eq!(found[0].points, 8);
        assert!(findings(&v, "asm").0.is_empty());
        let mut d = Documents::default();
        d.shown(&answer());
        let b = d.finding_box(&found[0]).unwrap();
        assert!(b[0][0] < 300.0 && b[1][0] > 300.0);
    }

    #[test]
    fn a_show_keeps_what_was_selected_while_it_is_there_and_opens_its_form() {
        let mut d = Documents::default();
        d.shown(&answer());
        d.choose(Some("d1".into()));
        assert!(d.dimension.is_some() && d.note.is_none());
        d.shown(&answer());
        assert_eq!(d.selected.as_deref(), Some("d1"));
        assert!(d.dimension.is_some());
        // Being typed in: another show keeps it; applied (clean), it follows the file.
        d.dimension.as_mut().unwrap().text = "<> TYP".into();
        d.fields.as_mut().unwrap().rows[0].1 = "HASL".into();
        d.shown(&answer());
        assert_eq!(d.dimension.as_ref().unwrap().text, "<> TYP");
        assert_eq!(d.fields.as_ref().unwrap().rows[0].1, "HASL");
        d.dimension.as_mut().unwrap().revert();
        d.shown(&answer());
        assert_eq!(d.dimension.as_ref().unwrap().text, "");
        let mut gone = answer();
        gone["sheets"][0]["annotations"] = json!([]);
        d.shown(&gone);
        assert_eq!(d.selected, None);
        assert!(d.fields.is_some());
        assert_eq!(export_path("buck", "fab", "pdf"), "buck-fab.pdf");
        let root = std::path::Path::new("/p");
        assert_eq!(export_file(root, "buck-fab.pdf"), root.join("buck-fab.pdf"));
        assert_eq!(
            export_file(root, "/q/f.svg"),
            std::path::Path::new("/q/f.svg")
        );
    }
}
