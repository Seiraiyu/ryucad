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

    /// The value without how exactly it is known.
    pub fn short(&self) -> String {
        let v = self.value.as_deref().unwrap_or_default();
        v.rsplit_once(" (").map_or(v, |(v, _)| v).to_owned()
    }

    /// Its range in words, a limit in the value's own unit without it:
    /// `1.8 to 2.2`, `at least 0.15`, `at most 3`, `none`.
    pub fn range_text(&self) -> String {
        let value = self.short();
        let unit = value.split_once(' ').map(|(_, u)| u);
        let limit = |s: &String| match s.rsplit_once(' ') {
            Some((x, u)) if Some(u) == unit => x.trim().to_owned(),
            _ => s.clone(),
        };
        let (lo, hi) = (limit(&self.range.0), limit(&self.range.1));
        match (lo.is_empty(), hi.is_empty()) {
            (true, true) => "none".to_owned(),
            (false, true) => format!("at least {lo}"),
            (true, false) => format!("at most {hi}"),
            (false, false) => format!("{lo} to {hi}"),
        }
    }

    /// The faces, edges and points it measures.
    pub fn refs(&self) -> Vec<String> {
        picks(&self.spec)
    }
}

/// The references a measurement's `spec` picks.
pub fn picks(spec: &Value) -> Vec<String> {
    let all = spec["picks"].as_array().into_iter().flatten();
    all.filter_map(|p| p.as_str().or_else(|| p["ref"].as_str()).map(str::to_owned))
        .collect()
}

/// The Measures tile's state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Measures {
    pub loaded: bool,
    /// By name: an ID is random, so an order by it says nothing.
    pub rows: Vec<Row>,
    pub error: Option<Error>,
    /// The IDs failing now, so a toast is raised once when one starts.
    failing: BTreeSet<String>,
    /// Moves on whenever a row is another.
    pub rev: u64,
}

impl Measures {
    /// A whole listing; nothing is said of those failing already.
    pub fn reset(&mut self, v: &Value) -> Vec<String> {
        self.rev += 1;
        self.rows = v["measures"]
            .as_array()
            .into_iter()
            .flatten()
            .map(Row::of)
            .collect();
        self.sort();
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
        self.rev += 1;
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
                None => self.rows.push(row),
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
        self.sort();
        started
    }

    fn sort(&mut self) {
        (self.rows).sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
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

    #[test]
    fn a_range_drops_the_value_s_own_unit() {
        let of = |lo: &str, hi: &str| Row {
            id: "a".into(),
            name: "gap".into(),
            status: "pass".into(),
            value: Some("2 mm (exact)".into()),
            spec: json!({"picks": ["p/b/1", {"ref": "p/b/2"}, {"at": [0, 0, 0]}]}),
            part: "p".into(),
            range: (lo.into(), hi.into()),
        };
        assert_eq!(of("", "").short(), "2 mm");
        assert_eq!(of("", "").refs(), ["p/b/1", "p/b/2"]);
        for (lo, hi, said) in [
            ("1.8 mm", "2.2 mm", "1.8 to 2.2"),
            ("0.15 mm", "", "at least 0.15"),
            ("", "3", "at most 3"),
            ("1 in", "", "at least 1 in"),
            ("", "", "none"),
        ] {
            assert_eq!(of(lo, hi).range_text(), said);
        }
    }

    fn entry(id: &str, status: &str, value: &str) -> Value {
        json!({"id": id, "name": format!("M {id}"), "status": status, "part": "p",
               "spec": {"picks": ["p/b/1", "p/b/2"]}, "value": {"value": value, "m": 0.001, "exact": true}})
    }

    #[test]
    fn measurements_are_listed_by_name() {
        let named = |id: &str, name: &str| {
            let mut e = entry(id, "pass", "1 mm");
            e["name"] = json!(name);
            e
        };
        let mut m = Measures::default();
        let names = |m: &Measures| m.rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>();
        m.reset(&json!({"measures": [named("a", "wall"), named("b", "gap")]}));
        assert_eq!(names(&m), ["gap", "wall"]);
        // One added, and one whose name changed.
        m.changed(&json!({"measures": [named("0", "pitch"), named("b", "zone")], "removed": []}));
        assert_eq!(names(&m), ["pitch", "wall", "zone"]);
    }

    #[test]
    fn a_saved_measurement_that_starts_failing_is_said_once() {
        let mut m = Measures::default();
        let failing =
            m.reset(&json!({"measures": [entry("a", "pass", "1 mm"), entry("b", "fail", "9 mm")]}));
        // Failing when first read: listed, not toasted.
        assert!(failing.is_empty());
        assert_eq!(m.rows.len(), 2);
        assert_eq!(m.rows[1].status, "fail");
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
