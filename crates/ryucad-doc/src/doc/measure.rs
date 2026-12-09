//! A saved measurement (design 1087, ryucad 35.E): `measures/<id>.json`,
//! `measure`'s spec kept with a name and, optionally, a range its answer
//! must fall in. Like an annotation, it is outside the model: no part's
//! revision, release content hash or rebuild reads it.

use super::annotation::{By, check_id};
use super::files::{header, invalid};
use super::id::Id;
use crate::error::{Code, Error, Result};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

pub const KIND: &str = "ryucad.measure";
pub const FORMAT: u64 = 1;
/// The folder at the project's root that holds saved measurements.
pub const MEASURES: &str = "measures";

/// What a saved measurement's answer must fall in: each limit a quantity
/// as written (`"2 mm"`, `"width / 2"`), read when it is checked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Range {
    pub min: Option<Value>,
    pub max: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub id: Id,
    pub name: String,
    pub by: By,
    pub at: String,
    /// The part (or assembly) it was taken in.
    pub part: String,
    /// `measure`'s request, canonical, as its answer's `spec` gives it.
    pub spec: Value,
    pub range: Option<Range>,
    /// The answer's field the range checks, a JSON pointer without its
    /// leading slash; `distance` when absent.
    pub quantity: Option<String>,
}

pub fn rel(id: &Id) -> String {
    format!("{MEASURES}/{id}.json")
}

pub fn path(root: &Path, id: &Id) -> PathBuf {
    root.join(rel(id))
}

/// `measures/<id>.json`, one level down.
pub fn is_measure_path(rel: &str) -> bool {
    let mut parts = rel.split('/');
    matches!(
        (parts.next(), parts.next(), parts.next()),
        (Some(MEASURES), Some(file), None)
            if file.strip_suffix(".json").is_some_and(|s| check_id(s).is_ok())
    )
}

impl Saved {
    pub fn quantity(&self) -> &str {
        self.quantity.as_deref().unwrap_or("distance")
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({"kind": KIND, "format": FORMAT, "id": self.id.as_str(),
                           "name": self.name, "by": self.by.to_json(), "at": self.at,
                           "part": self.part, "spec": self.spec});
        if let Some(r) = &self.range {
            let mut m = Map::new();
            if let Some(x) = &r.min {
                m.insert("min".into(), x.clone());
            }
            if let Some(x) = &r.max {
                m.insert("max".into(), x.clone());
            }
            v["range"] = Value::Object(m);
        }
        if let Some(q) = &self.quantity {
            v["quantity"] = json!(q);
        }
        v
    }

    pub fn from_json(v: &Value) -> Result<Saved> {
        let mut o = header(v, KIND, FORMAT)?;
        let id = o
            .take("id")?
            .as_str()
            .and_then(|s| check_id(s).ok())
            .ok_or_else(|| invalid("/id", "a measurement ID: 10 base32 characters"))?;
        let name = o
            .take("name")?
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| invalid("/name", "a name"))?;
        let by = By::from_json(&o.take("by")?, "/by")?;
        let at = o
            .take("at")?
            .as_str()
            .filter(|t| super::annotation::is_time(t))
            .map(str::to_owned)
            .ok_or_else(|| invalid("/at", "a time such as 2026-12-02T10:00:00Z"))?;
        let part = o
            .take("part")?
            .as_str()
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| invalid("/part", "the part it was taken in"))?;
        let spec = o.take("spec")?;
        if !spec["picks"].is_array() {
            return Err(invalid("/spec", "measure's spec: an object with picks"));
        }
        let range = match o.take_opt("range") {
            None => None,
            Some(Value::Object(m)) => {
                if m.keys().any(|k| k != "min" && k != "max") || m.is_empty() {
                    return Err(invalid("/range", "{min?, max?}: at least one limit"));
                }
                Some(Range {
                    min: m.get("min").cloned(),
                    max: m.get("max").cloned(),
                })
            }
            Some(_) => return Err(invalid("/range", "{min?, max?}")),
        };
        let quantity = match o.take_opt("quantity") {
            None => None,
            Some(Value::String(q)) if !q.is_empty() && !q.starts_with('/') => Some(q),
            Some(_) => {
                return Err(invalid(
                    "/quantity",
                    "an answer's field, such as distance or components/dx",
                ));
            }
        };
        o.finish()?;
        Ok(Saved {
            id,
            name,
            by,
            at,
            part,
            spec,
            range,
            quantity,
        })
    }
}

/// `measure_not_found` for `id`.
pub fn not_found(id: &str) -> Error {
    Error::new(Code::MeasureNotFound, format!("no saved measurement {id}")).with("measure", id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Value {
        json!({"kind": KIND, "format": 1, "id": "abcdefgh23", "name": "Wall",
               "by": {"participant": "agent", "kind": "agent"}, "at": "2026-12-02T10:00:00Z",
               "part": "p", "spec": {"picks": ["p/b/1", "p/b/2"], "mode": "min"},
               "range": {"min": "2 mm", "max": "3 mm"}, "quantity": "distance"})
    }

    #[test]
    fn a_saved_measurement_reads_and_writes_the_same_bytes() {
        let m = Saved::from_json(&sample()).unwrap();
        assert_eq!(m.id.as_str(), "abcdefgh23");
        assert_eq!(m.quantity(), "distance");
        assert_eq!(m.to_json(), sample());
        // Range and quantity are optional, and absent stays absent.
        let mut v = sample();
        v.as_object_mut().unwrap().remove("range");
        v.as_object_mut().unwrap().remove("quantity");
        let m = Saved::from_json(&v).unwrap();
        assert_eq!((m.range.clone(), m.quantity()), (None, "distance"));
        assert_eq!(m.to_json(), v);
        assert_eq!(rel(&m.id), "measures/abcdefgh23.json");
        assert!(is_measure_path("measures/abcdefgh23.json"));
        assert!(!is_measure_path("measures/x/abcdefgh23.json"));
    }

    #[test]
    fn faults_name_their_pointer() {
        for (key, bad, pointer) in [
            ("id", json!("NOT-AN-ID"), "/id"),
            ("spec", json!("p/b/1"), "/spec"),
            ("range", json!({"min": 1, "low": 2}), "/range"),
            ("quantity", json!(""), "/quantity"),
            ("name", json!(3), "/name"),
        ] {
            let mut v = sample();
            v[key] = bad;
            let e = Saved::from_json(&v).unwrap_err();
            assert_eq!(e.code, Code::InvalidDocument, "{key}");
            assert_eq!(e.details["pointer"], pointer, "{key}: {e:?}");
        }
        let mut v = sample();
        v["format"] = json!(2);
        assert_eq!(Saved::from_json(&v).unwrap_err().code, Code::FormatTooNew);
        let mut v = sample();
        v["extra"] = json!(1);
        assert_eq!(
            Saved::from_json(&v).unwrap_err().code,
            Code::InvalidDocument
        );
    }
}
