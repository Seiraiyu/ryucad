//! A made part's making: `parts/<part>/manufacture.json` (ryucad 50.C,
//! design 1500), what a shop is told when the part is ordered. Nothing a
//! rebuild makes reads it. The part's revision and its content hash take
//! it only when it exists, so a part without one hashes as it always has.
//!
//! ```json
//! {
//!   "colour": "black",
//!   "finish": "anodized",
//!   "format": 1,
//!   "kind": "ryucad.manufacture",
//!   "material": "Aluminum 6061-T6",
//!   "note": "break sharp edges",
//!   "process": "cnc"
//! }
//! ```
//!
//! Every field is optional, non-empty text. `material` is the shop's
//! words; when absent, the part's PDM `material` is used. Order data
//! (quantity, service) is never here: it is the command's.

use super::files::{header, invalid};
use crate::error::{Code, Error, Result};
use serde_json::{Map, Value, json};

pub const KIND: &str = "ryucad.manufacture";

/// The newest format this build reads.
pub const FORMAT: u64 = 1;

/// The file, inside its part's folder.
pub const MANUFACTURE: &str = "manufacture.json";

/// The processes a part may be made by.
pub const PROCESSES: [&str; 3] = ["cnc", "sheet_metal", "print"];

/// The fields, in the order a summary lists them.
pub const FIELDS: [&str; 5] = ["process", "material", "finish", "colour", "note"];

/// What `manufacture.json` says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManufactureFile {
    pub process: Option<String>,
    pub material: Option<String>,
    pub finish: Option<String>,
    pub colour: Option<String>,
    pub note: Option<String>,
}

impl ManufactureFile {
    /// No field set: such a file is never written.
    pub fn is_empty(&self) -> bool {
        *self == ManufactureFile::default()
    }

    fn slot(&mut self, field: &str) -> Option<&mut Option<String>> {
        Some(match field {
            "process" => &mut self.process,
            "material" => &mut self.material,
            "finish" => &mut self.finish,
            "colour" => &mut self.colour,
            "note" => &mut self.note,
            _ => return None,
        })
    }

    /// A field's value.
    pub fn get(&self, field: &str) -> Option<&str> {
        match field {
            "process" => self.process.as_deref(),
            "material" => self.material.as_deref(),
            "finish" => self.finish.as_deref(),
            "colour" => self.colour.as_deref(),
            "note" => self.note.as_deref(),
            _ => None,
        }
    }

    /// Sets `field` (`None` clears it); `invalid_param` for a field it
    /// doesn't have or a process not in [`PROCESSES`].
    pub fn set(&mut self, field: &str, value: Option<String>) -> Result<()> {
        let value = value.filter(|v| !v.is_empty());
        if field == "process"
            && let Some(p) = &value
            && !PROCESSES.contains(&p.as_str())
        {
            return Err(Error::new(
                Code::InvalidParam,
                format!("process {p} is none of {}", PROCESSES.join(", ")),
            )
            .with("param", "process")
            .with("processes", PROCESSES));
        }
        let Some(slot) = self.slot(field) else {
            return Err(Error::new(
                Code::InvalidParam,
                format!(
                    "manufacture.json has no field {field}: it has {}",
                    FIELDS.join(", ")
                ),
            )
            .with("param", field));
        };
        *slot = value;
        Ok(())
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("format".into(), json!(FORMAT));
        m.insert("kind".into(), json!(KIND));
        for f in FIELDS {
            if let Some(v) = self.get(f) {
                m.insert(f.into(), json!(v));
            }
        }
        Value::Object(m)
    }

    pub fn from_json(v: &Value) -> Result<ManufactureFile> {
        let mut o = header(v, KIND, FORMAT)?;
        let mut out = ManufactureFile::default();
        for f in FIELDS {
            let Some(x) = o.take_opt(f) else { continue };
            let at = format!("/{f}");
            let text = x
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| invalid(&at, "expected non-empty text"))?;
            out.set(f, Some(text.to_owned()))
                .map_err(|e| invalid(&at, &e.message))?;
        }
        o.finish()?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::canonical;

    #[test]
    fn a_manufacture_file_reads_and_writes_its_fields() {
        let v = json!({"colour": "black", "finish": "anodized", "format": 1,
                       "kind": KIND, "material": "Aluminum 6061-T6",
                       "note": "break sharp edges", "process": "cnc"});
        let f = ManufactureFile::from_json(&v).unwrap();
        assert_eq!(f.process.as_deref(), Some("cnc"));
        assert_eq!(f.material.as_deref(), Some("Aluminum 6061-T6"));
        assert_eq!(f.to_json(), v);
        assert_eq!(
            canonical::to_string(&ManufactureFile::default().to_json()),
            canonical::to_string(&json!({"format": 1, "kind": KIND}))
        );
        assert!(ManufactureFile::default().is_empty());
    }

    #[test]
    fn a_manufacture_file_refuses_what_it_does_not_hold() {
        for (v, at) in [
            (
                json!({"format": 1, "kind": KIND, "process": "laser"}),
                "/process",
            ),
            (
                json!({"format": 1, "kind": KIND, "material": ""}),
                "/material",
            ),
            (json!({"format": 1, "kind": KIND, "note": 3}), "/note"),
        ] {
            let e = ManufactureFile::from_json(&v).unwrap_err();
            assert_eq!(e.details["pointer"], at, "{v}");
        }
        assert!(
            ManufactureFile::from_json(&json!({"format": 1, "kind": KIND, "quantity": 2})).is_err()
        );
        assert!(ManufactureFile::from_json(&json!({"format": 2, "kind": KIND})).is_err());
    }

    #[test]
    fn set_clears_with_none_and_checks_the_process() {
        let mut f = ManufactureFile::default();
        f.set("process", Some("print".into())).unwrap();
        f.set("colour", Some("white".into())).unwrap();
        f.set("colour", None).unwrap();
        assert_eq!(
            f.to_json(),
            json!({"format": 1, "kind": KIND, "process": "print"})
        );
        assert_eq!(
            f.set("process", Some("laser".into())).unwrap_err().code,
            crate::error::Code::InvalidParam
        );
        // "" clears, the process too.
        let mut g = f.clone();
        g.set("process", Some(String::new())).unwrap();
        assert!(g.is_empty());
        assert_eq!(
            f.set("quantity", Some("2".into())).unwrap_err().code,
            crate::error::Code::InvalidParam
        );
    }
}
