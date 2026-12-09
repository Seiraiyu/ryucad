//! Saved measurements as the window shows them (design 1087, ryucad
//! 35.E): `measure.list`'s rows, kept up to date by `measure.changed`,
//! and which of them just started failing their range.

use ryucad::error::Error;
use serde_json::Value;
use std::collections::BTreeSet;

/// The Measures tile's Set range as `measure.edit` merges it: both
/// fields, an empty one `null` (that limit removed).
pub fn range_patch(lo: &str, hi: &str) -> Value {
    let limit = |s: &str| match s.trim() {
        "" => Value::Null,
        t => Value::from(t),
    };
    serde_json::json!({"min": limit(lo), "max": limit(hi)})
}

/// One saved measurement's row.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub name: String,
    /// `pass`, `fail`, `failed`, `measured` or `outdated`.
    pub status: String,
    /// The checked value as people read it, or why there is none.
    pub value: Option<String>,
    pub spec: Value,
    pub part: String,
    /// The range as written, for the tile's fields.
    pub range: (String, String),
}

impl Row {
    pub fn of(v: &Value) -> Row {
        let text = |x: &Value| match x {
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            x => x.to_string(),
        };
        let value = if v["value"].is_object() {
            Some(crate::core::measure::shown(&v["value"]))
        } else {
            v["error"]["message"].as_str().map(str::to_owned)
        };
        Row {
            id: text(&v["id"]),
            name: text(&v["name"]),
            status: text(&v["status"]),
            value,
            spec: v["spec"].clone(),
            part: text(&v["part"]),
            range: (text(&v["range"]["min"]), text(&v["range"]["max"])),
        }
    }

    /// The badge's word, and whether it warns.
    pub fn badge(&self) -> (&str, bool) {
        (
            self.status.as_str(),
            matches!(self.status.as_str(), "fail" | "failed" | "outdated"),
        )
    }
}

/// The Measures tile's state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Measures {
    pub loaded: bool,
    /// By ID, as the daemon lists them.
    pub rows: Vec<Row>,
    pub error: Option<Error>,
    /// The IDs failing now, so a toast is raised once when one starts.
    failing: BTreeSet<String>,
}

impl Measures {
    /// A whole listing; nothing is said of those failing already.
    pub fn reset(&mut self, v: &Value) -> Vec<String> {
        self.rows = v["measures"]
            .as_array()
            .into_iter()
            .flatten()
            .map(Row::of)
            .collect();
        self.failing = self
            .rows
            .iter()
            .filter(|r| r.status == "fail")
            .map(|r| r.id.clone())
            .collect();
        self.loaded = true;
        self.error = None;
        Vec::new()
    }

    /// `measure.changed`: rows replaced or removed; the names of those that
    /// just started failing their range.
    pub fn changed(&mut self, v: &Value) -> Vec<String> {
        let mut started = Vec::new();
        for e in v["measures"].as_array().into_iter().flatten() {
            let row = Row::of(e);
            if row.status == "fail" {
                if self.failing.insert(row.id.clone()) {
                    started.push(row.name.clone());
                }
            } else {
                self.failing.remove(&row.id);
            }
            match self.rows.iter_mut().find(|r| r.id == row.id) {
                Some(r) => *r = row,
                None => {
                    self.rows.push(row);
                    self.rows.sort_by(|a, b| a.id.cmp(&b.id));
                }
            }
        }
        for id in v["removed"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            self.rows.retain(|r| r.id != id);
            self.failing.remove(id);
        }
        started
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_tiles_range_sends_both_limits_an_empty_one_as_null() {
        assert_eq!(range_patch(" 2 ", ""), json!({"min": "2", "max": null}));
        assert_eq!(range_patch("", ""), json!({"min": null, "max": null}));
    }

    fn entry(id: &str, status: &str, value: &str) -> Value {
        json!({"id": id, "name": format!("M {id}"), "status": status, "part": "p",
               "spec": {"picks": ["p/b/1", "p/b/2"]}, "value": {"value": value, "m": 0.001, "exact": true}})
    }

    #[test]
    fn a_saved_measurement_that_starts_failing_is_said_once() {
        let mut m = Measures::default();
        let failing =
            m.reset(&json!({"measures": [entry("a", "pass", "1 mm"), entry("b", "fail", "9 mm")]}));
        // Failing when first read: listed, not toasted.
        assert!(failing.is_empty());
        assert_eq!(m.rows.len(), 2);
        assert_eq!(m.rows[1].badge(), ("fail", true));
        assert_eq!(m.rows[0].value.as_deref(), Some("1 mm (exact)"));
        // a starts failing: said once; b still failing: not again.
        let failing = m.changed(&json!({"measures": [entry("a", "fail", "5 mm"), entry("b", "fail", "9 mm")], "removed": []}));
        assert_eq!(failing, ["M a"]);
        let failing = m.changed(&json!({"measures": [entry("a", "fail", "6 mm")], "removed": []}));
        assert!(failing.is_empty());
        // Removed: gone.
        m.changed(&json!({"measures": [], "removed": ["b"]}));
        assert_eq!(
            m.rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["a"]
        );
        // Outdated: its error is what it says.
        m.changed(&json!({"measures": [{"id": "a", "name": "M a", "status": "outdated", "spec": {"picks": []},
                                         "answer": null, "error": {"code": "not_found", "message": "gone"}}], "removed": []}));
        assert_eq!(m.rows[0].value.as_deref(), Some("gone"));
    }
}
