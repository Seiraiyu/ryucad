//! The regulations a catalogue tracks (design 1028), in `ryuplm.json`'s
//! `compliance`. No regulation is built in: keys and titles are the
//! catalogue's own.

use crate::error::Result;
use ryu_doc::files::{Obj, invalid};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// How early `check` warns of evidence expiring, unless the catalogue
/// says.
pub const WARN_DAYS: u32 = 30;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Regulation {
    pub title: String,
    /// The classes in scope; `None` is every item.
    pub classes: Option<Vec<String>>,
    /// `make` or `buy`: only that side in scope.
    pub make_buy: Option<String>,
    pub required: bool,
    pub evidence: bool,
    pub revising: bool,
}

impl Regulation {
    /// Whether `item` is in scope.
    pub fn applies(&self, item: &crate::item::Item) -> bool {
        self.classes
            .as_ref()
            .is_none_or(|c| item.class.as_ref().is_some_and(|k| c.contains(k)))
            && self
                .make_buy
                .as_ref()
                .is_none_or(|m| item.make_buy.as_ref() == Some(m))
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({"title": self.title});
        if let Some(c) = &self.classes {
            v["classes"] = json!(c);
        }
        if let Some(m) = &self.make_buy {
            v["make_buy"] = json!(m);
        }
        for (k, on) in [
            ("required", self.required),
            ("evidence", self.evidence),
            ("revising", self.revising),
        ] {
            if on {
                v[k] = json!(true);
            }
        }
        v
    }

    pub fn from_json(v: &Value, at: &str) -> Result<Regulation> {
        let mut o = Obj::new(v, at)?;
        let title = o
            .take("title")?
            .as_str()
            .filter(|t| crate::document::title_ok(t))
            .map(str::to_owned)
            .ok_or_else(|| invalid(&format!("{at}/title"), "a title, 1 to 200 characters"))?;
        let mut r = Regulation {
            title,
            ..Default::default()
        };
        if let Some(c) = o.take_opt("classes") {
            r.classes = Some(
                c.as_array()
                    .and_then(|a| {
                        a.iter()
                            .map(|x| x.as_str().map(str::to_owned))
                            .collect::<Option<Vec<_>>>()
                    })
                    .ok_or_else(|| invalid(&format!("{at}/classes"), "a list of class names"))?,
            );
        }
        if let Some(m) = o.take_opt("make_buy") {
            let m = m
                .as_str()
                .filter(|m| *m == "make" || *m == "buy")
                .map(str::to_owned);
            r.make_buy =
                Some(m.ok_or_else(|| {
                    invalid(&format!("{at}/make_buy"), "make_buy is make or buy")
                })?);
        }
        for (k, slot) in [
            ("required", &mut r.required),
            ("evidence", &mut r.evidence),
            ("revising", &mut r.revising),
        ] {
            if let Some(b) = o.take_opt(k) {
                *slot = b.as_bool().ok_or_else(|| {
                    invalid(&format!("{at}/{k}"), &format!("{k} is true or false"))
                })?;
            }
        }
        o.finish()?;
        Ok(r)
    }
}

/// `ryuplm.json`'s `compliance`.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Compliance {
    pub regulations: BTreeMap<String, Regulation>,
    pub warn_days: Option<u32>,
}

impl Compliance {
    pub fn is_empty(&self) -> bool {
        self.regulations.is_empty() && self.warn_days.is_none()
    }

    pub fn warn_days(&self) -> u32 {
        self.warn_days.unwrap_or(WARN_DAYS)
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({});
        if !self.regulations.is_empty() {
            v["regulations"] = Value::Object(
                self.regulations
                    .iter()
                    .map(|(k, r)| (k.clone(), r.to_json()))
                    .collect::<Map<_, _>>(),
            );
        }
        if let Some(w) = self.warn_days {
            v["warn_days"] = json!(w);
        }
        v
    }

    pub fn from_json(v: &Value) -> Result<Compliance> {
        let mut o = Obj::new(v, "/compliance")?;
        let mut c = Compliance::default();
        if let Some(r) = o.take_opt("regulations") {
            let m = r.as_object().ok_or_else(|| {
                invalid("/compliance/regulations", "an object keyed by regulation")
            })?;
            for (k, x) in m {
                let at = format!("/compliance/regulations/{k}");
                if !ryupdm::config::scheme_name(k) {
                    return Err(invalid(
                        &at,
                        "a regulation's key is 1 to 63 of a-z, 0-9, _ and -",
                    ));
                }
                c.regulations
                    .insert(k.clone(), Regulation::from_json(x, &at)?);
            }
        }
        if let Some(w) = o.take_opt("warn_days") {
            c.warn_days = Some(
                w.as_u64()
                    .filter(|w| (1..=365).contains(w))
                    .map(|w| w as u32)
                    .ok_or_else(|| invalid("/compliance/warn_days", "warn_days is 1 to 365"))?,
            );
        }
        o.finish()?;
        Ok(c)
    }
}
