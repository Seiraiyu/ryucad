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
//! `method` says how, where a process has more than one way: `milled` or
//! `turned` for `cnc`, `powder` or `filament` for `print`. It needs its
//! process beside it, and a file with one is format 2 (ryumfg 1, design
//! 1820); a file without stays format 1, byte for byte.
//!
//! Every field is optional, non-empty text. `material` is the shop's
//! words; when absent, the part's PDM `material` is used. Order data
//! (quantity, service) is never here: it is the command's.

use super::files::{header, invalid};
use crate::error::{Code, Error, Result};
use serde_json::{Map, Value, json};

pub const KIND: &str = "ryucad.manufacture";

/// The newest format this build reads.
pub const FORMAT: u64 = 2;

/// The file, inside its part's folder.
pub const MANUFACTURE: &str = "manufacture.json";

/// The processes a part may be made by.
pub const PROCESSES: [&str; 3] = ["cnc", "sheet_metal", "print"];

/// The ways each process may be done, for those with more than one.
pub const METHODS: [(&str, [&str; 2]); 2] = [
    ("cnc", ["milled", "turned"]),
    ("print", ["powder", "filament"]),
];

/// The methods `process` takes: none for one with a single way.
pub fn methods(process: &str) -> &'static [&'static str] {
    METHODS
        .iter()
        .find(|(p, _)| *p == process)
        .map_or(&[], |(_, m)| m)
}

/// The lowest format that holds file `v`: 2 with a `method`, else 1.
pub fn format_of(v: &Value) -> u64 {
    if v.get("method").is_some() { 2 } else { 1 }
}

/// The fields, in the order a summary lists them.
pub const FIELDS: [&str; 6] = ["process", "method", "material", "finish", "colour", "note"];

/// What `manufacture.json` says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManufactureFile {
    pub process: Option<String>,
    pub method: Option<String>,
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
            "method" => &mut self.method,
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
            "method" => self.method.as_deref(),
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
            .with("known", PROCESSES));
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

    /// Whether `method` is one its process takes: `invalid_param`
    /// otherwise. Apart from [`set`](Self::set), since one request may
    /// give both.
    pub fn check_method(&self) -> Result<()> {
        let Some(m) = &self.method else {
            return Ok(());
        };
        let known = self.process.as_deref().map_or(&[][..], methods);
        if known.contains(&m.as_str()) {
            return Ok(());
        }
        let why = match &self.process {
            None => format!("method {m} needs a process"),
            Some(p) if known.is_empty() => format!("{p} has no methods, so {m} doesn't fit it"),
            Some(p) => format!(
                "method {m} doesn't fit {p}, which is {}",
                known.join(" or ")
            ),
        };
        Err(Error::new(
            Code::InvalidParam,
            format!("{why}. Clear the method (\"\"), or give the two together"),
        )
        .with("param", "method")
        .with("known", known))
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        let format = if self.method.is_some() { 2 } else { 1 };
        m.insert("format".into(), json!(format));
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
        out.check_method()
            .map_err(|e| invalid("/method", &e.message))?;
        if out.method.is_some() && v["format"] == json!(1) {
            return Err(invalid("/method", "a method needs format 2"));
        }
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
        assert!(ManufactureFile::from_json(&json!({"format": 3, "kind": KIND})).is_err());
    }

    #[test]
    fn a_method_fits_its_process_and_is_format_2() {
        let file = |format: u64, process: Option<&str>, method: &str| {
            let mut v = json!({"format": format, "kind": KIND, "method": method});
            if let Some(p) = process {
                v["process"] = json!(p);
            }
            v
        };
        for (p, of) in METHODS {
            for m in of {
                let v = file(2, Some(p), m);
                assert_eq!(ManufactureFile::from_json(&v).unwrap().to_json(), v);
            }
        }
        for v in [
            file(1, Some("cnc"), "milled"),
            file(2, Some("cnc"), "powder"),
            file(2, Some("sheet_metal"), "milled"),
            file(2, None, "milled"),
        ] {
            let e = ManufactureFile::from_json(&v).unwrap_err();
            assert_eq!(e.details["pointer"], "/method", "{v}");
        }
        // Without one the file is format 1, whatever it was read as.
        let v = json!({"format": 2, "kind": KIND, "process": "cnc"});
        let f = ManufactureFile::from_json(&v).unwrap();
        assert_eq!(f.to_json()["format"], 1);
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
