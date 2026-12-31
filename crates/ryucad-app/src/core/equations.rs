//! The Equations tile's table: every parameter of the project and of
//! each part, and every expression of each part's features (sketch
//! dimensions among them), from `equations.list`. Each row edits in
//! place and is written where it lives, one request per row, against the
//! revision the table was read at: a parameter through `param.set`, a
//! feature's field through `feature.edit` by its pointer, a dimension
//! through `sketch.edit`. A write that conflicts reads the table again
//! and says what changed under what was typed, as the forms do.

use crate::core::edit::{Again, Changed, Field, Opened, settle};
use ryucad::error::Error;
use ryucad::proto::Request;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// Where a row lives, and so how it is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// A parameter: the project's (`part` none) or a part's.
    Parameter { part: Option<String>, name: String },
    /// A feature's expression field, by JSON pointer.
    Field {
        part: String,
        feature: String,
        pointer: String,
    },
    /// A sketch's dimension: its constraint.
    Dimension {
        part: String,
        sketch: String,
        constraint: String,
    },
}

impl Place {
    /// The part it belongs to, none for a project parameter.
    pub fn part(&self) -> Option<&str> {
        match self {
            Place::Parameter { part, .. } => part.as_deref(),
            Place::Field { part, .. } | Place::Dimension { part, .. } => Some(part),
        }
    }

    /// The feature it belongs to, if any.
    pub fn feature(&self) -> Option<&str> {
        match self {
            Place::Parameter { .. } => None,
            Place::Field { feature, .. } => Some(feature),
            Place::Dimension { sketch, .. } => Some(sketch),
        }
    }

    /// What the table says it is in: the project, a part or a feature.
    pub fn within(&self) -> String {
        match (self.part(), self.feature()) {
            (None, _) => "project".to_owned(),
            (Some(p), None) => p.to_owned(),
            (Some(p), Some(f)) => format!("{p}/{f}"),
        }
    }

    /// Where it is, for people: `project`, `p`, `p/b /params/x`,
    /// `p/s d1`.
    pub fn label(&self) -> String {
        match self {
            Place::Parameter { part: None, .. } => "project".into(),
            Place::Parameter { part: Some(p), .. } => p.clone(),
            Place::Field {
                part,
                feature,
                pointer,
            } => format!("{part}/{feature} {pointer}"),
            Place::Dimension {
                part,
                sketch,
                constraint,
            } => format!("{part}/{sketch} {constraint}"),
        }
    }

    /// Where it is, with a parameter's name: what a list of changes says,
    /// and a row's own button.
    pub fn whole(&self) -> String {
        match self {
            Place::Parameter { name, .. } => format!("{} {name}", self.label()),
            _ => self.label(),
        }
    }

    /// Its name: a parameter's, else where it is in its feature.
    pub fn name(&self) -> &str {
        match self {
            Place::Parameter { name, .. } => name,
            Place::Field { pointer, .. } => pointer,
            Place::Dimension { constraint, .. } => constraint,
        }
    }
}

/// One row: where it lives, its expression as written (editable), its
/// value for people, what it reads, and why it has no value.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub place: Place,
    pub field: Field,
    pub value: String,
    pub reads: Vec<String>,
    pub error: Option<String>,
}

/// Which rows the table shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    /// The project's parameters.
    Project,
    /// A part's rows.
    Part(String),
    /// A feature's rows.
    Feature(String, String),
}

impl Filter {
    pub fn keeps(&self, place: &Place) -> bool {
        match self {
            Filter::All => true,
            Filter::Project => place.part().is_none(),
            Filter::Part(p) => place.part() == Some(p),
            Filter::Feature(p, f) => place.part() == Some(p) && place.feature() == Some(f),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Filter::All => "Everything".into(),
            Filter::Project => "Project parameters".into(),
            Filter::Part(p) => format!("Part {p}"),
            Filter::Feature(p, f) => format!("Feature {p}/{f}"),
        }
    }
}

/// What a write of the table writes: a row, or a new parameter of the
/// project (`None`) or a part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Written {
    Row(Place),
    New(Option<String>),
}

impl Written {
    /// The part whose revision guards it; `None` for the project's.
    pub fn part(&self) -> Option<&str> {
        match self {
            Written::Row(place) => place.part(),
            Written::New(part) => part.as_deref(),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Written::Row(place) => place.whole(),
            Written::New(part) => part.clone().unwrap_or_else(|| "project".to_owned()),
        }
    }
}

/// The table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Equations {
    /// Which opening of the form this is.
    pub opened: Opened,
    pub rows: Vec<Row>,
    /// The project's revision and each part's, as read.
    pub project_revision: String,
    pub revisions: BTreeMap<String, String>,
    pub filter: Filter,
    /// A parameter being added: in the project (`None`) or a part, its
    /// name and expression.
    pub new_part: Option<String>,
    pub new_name: String,
    pub new_value: String,
    /// What changed under a write that conflicted.
    pub changed: Vec<Changed>,
    /// Why the last write failed, other than a conflict.
    pub error: Option<Error>,
    /// The row being written (an index), or the new parameter (`None`
    /// inside `Some`).
    pub saving: Option<Option<usize>>,
    /// In what a write sent: the revision it was saved at.
    pub saved_at: Option<String>,
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

impl Equations {
    /// The table for an `equations.list` answer, values shown in `unit`.
    pub fn from_list(v: &Value, unit: &str) -> Equations {
        let rows = v["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| {
                let part = r["part"].as_str().map(str::to_owned);
                let place = match r["what"].as_str()? {
                    "parameter" => Place::Parameter {
                        part,
                        name: text(&r["name"]),
                    },
                    "field" => Place::Field {
                        part: part?,
                        feature: text(&r["feature"]),
                        pointer: text(&r["pointer"]),
                    },
                    "dimension" => Place::Dimension {
                        part: part?,
                        sketch: text(&r["feature"]),
                        constraint: text(&r["constraint"]),
                    },
                    _ => return None,
                };
                Some(Row {
                    field: Field::new(place.name(), text(&r["text"])),
                    place,
                    value: crate::core::params::value(&r["value"], unit),
                    reads: r["reads"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(text)
                        .collect(),
                    error: r.get("error").map(|e| text(&e["message"])),
                })
            })
            .collect();
        Equations {
            rows,
            project_revision: text(&v["revisions"]["project"]),
            revisions: v["revisions"]["parts"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, r)| (k.clone(), text(r)))
                .collect(),
            ..Equations::default()
        }
    }

    /// The rows the filter keeps, by index.
    pub fn shown(&self) -> Vec<usize> {
        (0..self.rows.len())
            .filter(|i| self.filter.keeps(&self.rows[*i].place))
            .collect()
    }

    /// The filters to choose from: everything, the project's parameters,
    /// each part, each feature, in the table's order.
    pub fn filters(&self) -> Vec<Filter> {
        let mut out = vec![Filter::All, Filter::Project];
        for r in &self.rows {
            let more = [
                r.place.part().map(|p| Filter::Part(p.to_owned())),
                r.place
                    .part()
                    .zip(r.place.feature())
                    .map(|(p, f)| Filter::Feature(p.to_owned(), f.to_owned())),
            ];
            for f in more.into_iter().flatten() {
                if !out.contains(&f) {
                    out.push(f);
                }
            }
        }
        out
    }

    /// Whether anything was typed and not written.
    pub fn dirty(&self) -> bool {
        self.rows.iter().any(|r| r.field.dirty())
            || !self.new_name.trim().is_empty()
            || !self.new_value.trim().is_empty()
    }

    /// The revision a write to `part` (or the project) is guarded by.
    pub fn revision(&self, part: Option<&str>) -> Option<String> {
        Some(match part {
            None => self.project_revision.clone(),
            Some(p) => self.revisions.get(p)?.clone(),
        })
    }

    /// The request that writes row `i` as typed, guarded by the revision
    /// it was read at; `None` when it isn't changed.
    pub fn request(&self, i: usize) -> Option<Request> {
        let row = self.rows.get(i)?;
        if !row.field.dirty() {
            return None;
        }
        let typed = row.field.text.trim().to_owned();
        let expected_revision = self.revision(row.place.part());
        Some(match &row.place {
            Place::Parameter { part, name } => Request::ParamSet {
                part: part.clone(),
                scope: part.is_none().then_some(ryucad::param::Scope::Project),
                parameters: Map::from_iter([(name.clone(), json!(typed))]),
                expected_revision,
            },
            Place::Field {
                part,
                feature,
                pointer,
            } => Request::FeatureEdit {
                part: part.clone(),
                id: feature.clone(),
                params: Map::new(),
                placement: None,
                fields: Default::default(),
                expressions: Map::from_iter([(pointer.clone(), json!(typed))]),
                expected_revision,
                dry_run: false,
                allow_no_effect: false,
            },
            Place::Dimension {
                part,
                sketch,
                constraint,
            } => Request::SketchEdit {
                part: part.clone(),
                sketch: sketch.clone(),
                ops: vec![json!({"op": "set", "id": constraint, "value": typed})],
                expected_revision,
            },
        })
    }

    /// The `param.set` that adds the new parameter, in the project or
    /// its part; `None` until it has a name and a value.
    pub fn add_request(&self) -> Option<Request> {
        let (name, value) = (self.new_name.trim(), self.new_value.trim());
        if name.is_empty() || value.is_empty() {
            return None;
        }
        Some(Request::ParamSet {
            part: self.new_part.clone(),
            scope: self
                .new_part
                .is_none()
                .then_some(ryucad::param::Scope::Project),
            parameters: Map::from_iter([(name.to_owned(), json!(value))]),
            expected_revision: self.revision(self.new_part.as_deref()),
        })
    }

    /// What is being written: a row, or the new parameter.
    pub fn writing(&self) -> Option<Written> {
        Some(match self.saving? {
            Some(i) => Written::Row(self.rows.get(i)?.place.clone()),
            None => Written::New(self.new_part.clone()),
        })
    }

    /// Whether `what` is typed and still to be written, with nobody's
    /// change to it in the way.
    pub fn waits(&self, what: &Written) -> bool {
        match what {
            Written::Row(place) => {
                let mut rows = self.rows.iter();
                rows.any(|r| r.place == *place && r.field.dirty())
            }
            Written::New(_) => self.add_request().is_some(),
        }
    }

    /// The request that writes what `saving` says.
    pub fn sending(&self) -> Option<Request> {
        match self.saving? {
            Some(i) => self.request(i),
            None => self.add_request(),
        }
    }

    /// The table once what `sent` was writing is saved, at `revision`, and
    /// the table read again (`v`): what was typed since stays typed.
    pub fn saved(&self, sent: &Equations, revision: &str, v: &Value, unit: &str) -> Equations {
        let same = self.opened.is(sent.opened);
        let mut now = self.clone();
        now.saving = None;
        let Some(what) = sent.writing() else {
            return now.reloaded(v, unit);
        };
        let read = Equations::from_list(v, unit);
        // Unless someone changed it since, the file's text is what was sent.
        let ours = read.revision(what.part()).as_deref() == Some(revision);
        match &what {
            Written::Row(place) => {
                let of = |e: &Equations| e.rows.iter().find(|r| r.place == *place).cloned();
                let (s, r) = (of(sent), of(&read));
                if let (Some(mine), Some(s)) = (now.rows.iter_mut().find(|r| r.place == *place), s)
                {
                    let r = r.filter(|_| ours).map(|r| r.field.read);
                    settle(&mut mine.field, &s.field, r.as_deref(), same);
                }
            }
            Written::New(part) => {
                if now.new_part == *part
                    && now.new_name.trim() == sent.new_name.trim()
                    && now.new_value.trim() == sent.new_value.trim()
                {
                    now.new_name.clear();
                    now.new_value.clear();
                }
            }
        }
        let name = sent.written_name(&what);
        now.changed.retain(|c| c.name != name);
        now.reloaded(v, unit)
    }

    /// For what was being written and a conflict refused, with the table
    /// read again (`v`): the same to send once more, where nobody changed
    /// it; else what clashes.
    pub fn again(&self, v: &Value, unit: &str) -> Again<Equations> {
        let Some(what) = self.writing() else {
            return Again::Done;
        };
        let mut sent = self.clone();
        sent.changed.clear();
        let mut laid = sent.reloaded(v, unit);
        let name = self.written_name(&what);
        let mut changed = std::mem::take(&mut laid.changed);
        changed.retain(|c| c.name == name);
        let was = self.revision(what.part()).unwrap_or_default();
        let now = laid.revision(what.part()).unwrap_or_default();
        let waits = laid.waits(&what);
        Again::of(laid, &was, (&now, waits), changed)
    }

    /// What `what` is called where changes are listed.
    fn written_name(&self, what: &Written) -> String {
        match what {
            Written::Row(place) => place.whole(),
            Written::New(part) => Place::Parameter {
                part: part.clone(),
                name: self.new_name.trim().to_owned(),
            }
            .whole(),
        }
    }

    /// The table read again (`v`), keeping the filter, what is being
    /// added and what was typed into rows whose expression nobody changed;
    /// a typed row someone changed underneath (and not to what was typed)
    /// is listed, and so is a parameter by the name being added.
    pub fn reloaded(&self, v: &Value, unit: &str) -> Equations {
        let mut fresh = Equations::from_list(v, unit);
        fresh.opened = self.opened;
        fresh.filter = self.filter.clone();
        fresh.new_part.clone_from(&self.new_part);
        fresh.new_name.clone_from(&self.new_name);
        fresh.new_value.clone_from(&self.new_value);
        // A write still on its way is still on its way, wherever its row
        // is now.
        fresh.saving = match self.writing() {
            Some(Written::New(_)) => Some(None),
            Some(Written::Row(p)) => fresh.rows.iter().position(|r| r.place == p).map(Some),
            None => None,
        };
        for mine in self.rows.iter().filter(|r| r.field.dirty()) {
            let yours = mine.field.text.trim();
            let now = fresh.rows.iter_mut().find(|r| r.place == mine.place);
            let gone = now.is_none();
            let theirs = match now {
                Some(r) if r.field.read == mine.field.read => {
                    // Not written yet: what was typed stays.
                    r.field.text.clone_from(&mine.field.text);
                    continue;
                }
                Some(r) if r.field.read == yours => continue,
                Some(r) => r.field.read.clone(),
                None => "(deleted)".to_owned(),
            };
            fresh.changed.push(Changed {
                name: mine.place.whole(),
                theirs,
                yours: yours.to_owned(),
                gone,
            });
        }
        // Someone added one by the name being typed: adding it would write
        // over theirs. The one being written is ours.
        let new = Place::Parameter {
            part: self.new_part.clone(),
            name: self.new_name.trim().to_owned(),
        };
        let of = |e: &Equations| e.rows.iter().find(|r| r.place == new).cloned();
        if let (None, Some(r)) = (of(self), of(&fresh))
            && r.field.read != self.new_value.trim()
        {
            fresh.changed.push(Changed {
                name: new.whole(),
                theirs: r.field.read,
                yours: self.new_value.trim().to_owned(),
                gone: false,
            });
            fresh.new_name.clear();
            fresh.new_value.clear();
        }
        // What an earlier reading listed stays until it is answered.
        for c in &self.changed {
            if !fresh.changed.iter().any(|n| n.name == c.name) {
                fresh.changed.push(c.clone());
            }
        }
        if fresh.dirty() {
            fresh.error.clone_from(&self.error);
        }
        fresh
    }

    /// What was typed goes back over the rows it was listed against, to
    /// write over them on purpose. What has no row any more stays listed.
    pub fn keep_mine(&mut self) {
        let rows = &mut self.rows;
        self.changed.retain(|c| {
            let Some(r) = rows.iter_mut().find(|r| r.place.whole() == c.name) else {
                return true;
            };
            r.field.text.clone_from(&c.yours);
            false
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(wall: &str, rev: &str) -> Value {
        json!({
            "rows": [
                {"scope": "project", "what": "parameter", "name": "wall", "text": wall,
                 "value": {"kind": "length", "m": 0.004}, "reads": []},
                {"scope": "part", "part": "p", "what": "parameter", "name": "r",
                 "text": "wall / 2", "value": {"kind": "length", "m": 0.002},
                 "reads": ["wall"]},
                {"scope": "part", "part": "p", "what": "field", "feature": "b",
                 "type": "box", "pointer": "/params/x", "text": "wall * 3",
                 "value": {"kind": "length", "m": 0.012}, "reads": ["wall"]},
                {"scope": "part", "part": "p", "what": "dimension", "feature": "s",
                 "type": "sketch", "constraint": "d1", "pointer": "/constraints/d1/value",
                 "text": "gap", "reads": ["gap"],
                 "error": {"code": "unknown_parameter", "message": "no parameter gap"}},
            ],
            "revisions": {"project": rev, "parts": {"p": "rp"}},
        })
    }

    #[test]
    fn rows_read_and_filter() {
        let e = Equations::from_list(&listed("4 mm", "r1"), "mm");
        let rows: Vec<(String, &str, &str)> = e
            .rows
            .iter()
            .map(|r| (r.place.label(), r.field.read.as_str(), r.value.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("project".to_owned(), "4 mm", "4 mm"),
                ("p".to_owned(), "wall / 2", "2 mm"),
                ("p/b /params/x".to_owned(), "wall * 3", "12 mm"),
                ("p/s d1".to_owned(), "gap", ""),
            ]
        );
        assert_eq!(e.rows[3].error.as_deref(), Some("no parameter gap"));
        assert_eq!(
            e.filters(),
            [
                Filter::All,
                Filter::Project,
                Filter::Part("p".into()),
                Filter::Feature("p".into(), "b".into()),
                Filter::Feature("p".into(), "s".into()),
            ]
        );
        let mut f = e.clone();
        f.filter = Filter::Project;
        assert_eq!(f.shown(), [0]);
        f.filter = Filter::Part("p".into());
        assert_eq!(f.shown(), [1, 2, 3]);
        f.filter = Filter::Feature("p".into(), "s".into());
        assert_eq!(f.shown(), [3]);
    }

    #[test]
    fn each_row_is_written_where_it_lives() {
        let mut e = Equations::from_list(&listed("4 mm", "r1"), "mm");
        assert!(e.request(0).is_none());
        for (i, typed) in [(0, "5 mm"), (1, "wall"), (2, "wall * 2"), (3, "3 mm")] {
            e.rows[i].field.text = format!(" {typed} ");
        }
        assert!(e.dirty());
        let Some(Request::ParamSet {
            part: None,
            scope: Some(ryucad::param::Scope::Project),
            parameters,
            expected_revision,
        }) = e.request(0)
        else {
            panic!("{:?}", e.request(0))
        };
        assert_eq!(Value::Object(parameters), json!({"wall": "5 mm"}));
        assert_eq!(expected_revision.as_deref(), Some("r1"));
        let Some(Request::ParamSet {
            part: Some(p),
            expected_revision,
            ..
        }) = e.request(1)
        else {
            panic!()
        };
        assert_eq!(
            (p.as_str(), expected_revision.as_deref()),
            ("p", Some("rp"))
        );
        let Some(Request::FeatureEdit {
            id, expressions, ..
        }) = e.request(2)
        else {
            panic!()
        };
        assert_eq!(id, "b");
        assert_eq!(Value::Object(expressions), json!({"/params/x": "wall * 2"}));
        let Some(Request::SketchEdit { sketch, ops, .. }) = e.request(3) else {
            panic!()
        };
        assert_eq!(sketch, "s");
        assert_eq!(ops, [json!({"op": "set", "id": "d1", "value": "3 mm"})]);
        // A new parameter, in the project or a part.
        assert!(e.add_request().is_none());
        e.new_name = "gap".into();
        e.new_value = "1 mm".into();
        let Some(Request::ParamSet { scope, .. }) = e.add_request() else {
            panic!()
        };
        assert_eq!(scope, Some(ryucad::param::Scope::Project));
        e.new_part = Some("p".into());
        let Some(Request::ParamSet { part, scope, .. }) = e.add_request() else {
            panic!()
        };
        assert_eq!((part.as_deref(), scope), (Some("p"), None));
    }

    #[test]
    fn a_conflict_says_what_changed_under_what_was_typed() {
        let mut e = Equations::from_list(&listed("4 mm", "r1"), "mm");
        e.filter = Filter::Project;
        e.rows[0].field.text = "5 mm".into();
        e.rows[2].field.text = "wall * 2".into();
        let again = e.reloaded(&listed("6 mm", "r2"), "mm");
        assert_eq!(
            again.changed,
            [Changed {
                name: "project wall".into(),
                theirs: "6 mm".into(),
                yours: "5 mm".into(),
                gone: false,
            }]
        );
        assert_eq!(again.rows[0].field.text, "6 mm");
        // What didn't change underneath keeps what was typed.
        assert_eq!(again.rows[2].field.text, "wall * 2");
        assert_eq!(again.filter, Filter::Project);
        assert_eq!(again.project_revision, "r2");
    }

    /// A read asked for before something was typed, or before a write
    /// went, and answered after: the answer is laid over the table as it
    /// is, so neither the typing nor the write in flight is lost.
    #[test]
    fn a_late_reload_keeps_what_was_typed_and_the_write_in_flight() {
        let mut e = Equations::from_list(&listed("4 mm", "r1"), "mm");
        e.rows[0].field.text = "6 mm".into();
        e.saving = Some(Some(0));
        let again = e.reloaded(&listed("4 mm", "r1"), "mm");
        assert_eq!(again.rows[0].field.text, "6 mm");
        assert_eq!(again.saving, Some(Some(0)));
        assert!(again.request(0).is_some());
    }
}
