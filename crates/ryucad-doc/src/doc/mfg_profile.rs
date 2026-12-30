//! A manufacturing profile: what one shop, or shops in general, can make
//! (ryumfg 1, design 1820), as limits by process and check. The built-in
//! profiles are files of this kind too.
//!
//! ```json
//! {
//!   "base": "generic",
//!   "format": 1,
//!   "kind": "ryucad.mfg_profile",
//!   "limits": {
//!     "cnc": {
//!       "thread_depth": [
//!         {"bound": "max", "level": "advised", "read": "2026-12-29",
//!          "source": "https://…", "value": "3 * diameter", "what": "length"}
//!       ]
//!     }
//!   },
//!   "name": "jlccnc"
//! }
//! ```
//!
//! A `value` is an expression in what was measured, or a table by one of
//! those: `{"by": "thickness", "between": "next_up", "rows": [["1 mm",
//! "3.8 mm"], ["1.5 mm", null]], "above": "4 * thickness"}`, a `null` row
//! being a gap the source leaves. A check a profile names replaces its
//! base's limits for it. What an expression may hold is ryucad's to judge
//! (`mfg::formula`).

use super::files::{header, invalid};
use super::id::Id;
use super::manufacture::PROCESSES;
use crate::error::Result;
use crate::expr::Expr;
use crate::units::Dim;
use ryu_doc::files::Obj;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

pub const KIND: &str = "ryucad.mfg_profile";

/// The newest format this build reads.
pub const FORMAT: u64 = 1;

/// How a shop means a limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Level {
    /// It won't make a part past it: an error.
    Least,
    /// It advises against it: a warning.
    Advised,
}

/// Which side of the limit is sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Bound {
    Min,
    Max,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Least => "least",
            Level::Advised => "advised",
        }
    }
}

impl Bound {
    pub fn as_str(self) -> &'static str {
        match self {
            Bound::Min => "min",
            Bound::Max => "max",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum LimitValue {
    Formula(Expr),
    Table {
        by: String,
        /// Between two rows, the next larger one's value; else none.
        next_up: bool,
        /// By rising key, a literal length.
        rows: Vec<(Expr, Option<Expr>)>,
        /// Past the last row.
        above: Option<Expr>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct LimitEntry {
    pub level: Level,
    pub bound: Bound,
    /// Which of a check's measurements it limits, where there are several.
    pub what: Option<String>,
    pub value: LimitValue,
    /// A page's address, or words.
    pub source: String,
    /// The day it was read, `YYYY-MM-DD`.
    pub read: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProfileFile {
    pub name: Id,
    pub base: Option<Id>,
    /// By process, then check.
    pub limits: BTreeMap<String, BTreeMap<String, Vec<LimitEntry>>>,
}

/// Lowercase words joined by `_`: a check's name, or what it measures.
fn is_word(s: &str) -> bool {
    !s.is_empty() && s.len() <= 63 && s.chars().all(|c| c.is_ascii_lowercase() || c == '_')
}

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    let n = |r: std::ops::Range<usize>| s.get(r).and_then(|x| x.parse::<u32>().ok());
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        })
        && n(5..7).is_some_and(|m| (1..=12).contains(&m))
        && n(8..10).is_some_and(|d| (1..=31).contains(&d))
}

fn text(o: &mut Obj, at: &str, key: &str) -> Result<String> {
    o.take(key)?
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| invalid(&format!("{at}/{key}"), "expected non-empty text"))
}

fn one_of<T: Copy>(o: &mut Obj, at: &str, key: &str, of: &[(&str, T)]) -> Result<T> {
    let got = text(o, at, key)?;
    of.iter()
        .find(|(n, _)| *n == got)
        .map(|(_, t)| *t)
        .ok_or_else(|| {
            let names: Vec<&str> = of.iter().map(|(n, _)| *n).collect();
            invalid(
                &format!("{at}/{key}"),
                &format!("expected {}", names.join(" or ")),
            )
        })
}

fn expr(v: &Value, at: &str) -> Result<Expr> {
    let s = v
        .as_str()
        .ok_or_else(|| invalid(at, "expected a length or a formula, as text"))?;
    Expr::parse(s).map_err(|e| invalid(at, &e.message))
}

fn value(v: &Value, at: &str) -> Result<LimitValue> {
    if !v.is_object() {
        return Ok(LimitValue::Formula(expr(v, at)?));
    }
    let mut o = Obj::new(v, at)?;
    let by = text(&mut o, at, "by")?;
    let next_up = one_of(
        &mut o,
        at,
        "between",
        &[("next_up", true), ("cannot_say", false)],
    )?;
    let list = o.take("rows")?;
    let list = list
        .as_array()
        .filter(|l| !l.is_empty())
        .ok_or_else(|| invalid(&format!("{at}/rows"), "expected at least one row"))?;
    let mut rows = Vec::new();
    let mut last = 0.0;
    for (i, r) in list.iter().enumerate() {
        let here = format!("{at}/rows/{i}");
        let [k, x] = r.as_array().map(Vec::as_slice).unwrap_or_default() else {
            return Err(invalid(&here, "expected a size and its limit"));
        };
        let k = expr(k, &format!("{here}/0"))?;
        let size = k
            .is_literal()
            .then(|| k.eval(&crate::expr::no_parameters))
            .and_then(Result::ok)
            .filter(|v| v.dim == Dim::LENGTH && v.x > last)
            .ok_or_else(|| {
                invalid(
                    &format!("{here}/0"),
                    "sizes are lengths above zero, each larger than the one before",
                )
            })?;
        last = size.x;
        let x = match x {
            Value::Null => None,
            x => Some(expr(x, &format!("{here}/1"))?),
        };
        rows.push((k, x));
    }
    let above = o
        .take_opt("above")
        .map(|v| expr(&v, &format!("{at}/above")))
        .transpose()?;
    o.finish()?;
    Ok(LimitValue::Table {
        by,
        next_up,
        rows,
        above,
    })
}

impl LimitValue {
    pub fn to_json(&self) -> Value {
        match self {
            LimitValue::Formula(e) => json!(e.text()),
            LimitValue::Table {
                by,
                next_up,
                rows,
                above,
            } => {
                let rows: Vec<Value> = rows
                    .iter()
                    .map(|(k, x)| json!([k.text(), x.as_ref().map(Expr::text)]))
                    .collect();
                let between = if *next_up { "next_up" } else { "cannot_say" };
                let mut v = json!({"by": by, "between": between, "rows": rows});
                if let Some(a) = above {
                    v["above"] = json!(a.text());
                }
                v
            }
        }
    }
}

impl LimitEntry {
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "bound": self.bound.as_str(), "level": self.level.as_str(),
            "read": self.read, "source": self.source, "value": self.value.to_json(),
        });
        if let Some(w) = &self.what {
            v["what"] = json!(w);
        }
        v
    }

    fn from_json(v: &Value, at: &str) -> Result<LimitEntry> {
        let mut o = Obj::new(v, at)?;
        let level = [("least", Level::Least), ("advised", Level::Advised)];
        let bound = [("min", Bound::Min), ("max", Bound::Max)];
        let e = LimitEntry {
            level: one_of(&mut o, at, "level", &level)?,
            bound: one_of(&mut o, at, "bound", &bound)?,
            what: match o.has("what") {
                false => None,
                true => Some(text(&mut o, at, "what")?)
                    .filter(|w| is_word(w))
                    .ok_or_else(|| invalid(&format!("{at}/what"), "expected a word, as `length`"))
                    .map(Some)?,
            },
            value: value(&o.take("value")?, &format!("{at}/value"))?,
            source: text(&mut o, at, "source")?,
            read: text(&mut o, at, "read")?,
        };
        if !is_date(&e.read) {
            return Err(invalid(
                &format!("{at}/read"),
                "expected a date, as 2026-12-29",
            ));
        }
        o.finish()?;
        Ok(e)
    }
}

impl ProfileFile {
    pub fn to_json(&self) -> Value {
        let limits: Map<String, Value> = self
            .limits
            .iter()
            .map(|(p, checks)| {
                let checks: Map<String, Value> = checks
                    .iter()
                    .map(|(c, es)| (c.clone(), es.iter().map(LimitEntry::to_json).collect()))
                    .collect();
                (p.clone(), Value::Object(checks))
            })
            .collect();
        let mut v = json!({"format": FORMAT, "kind": KIND, "name": self.name, "limits": limits});
        if let Some(b) = &self.base {
            v["base"] = json!(b);
        }
        v
    }

    pub fn from_json(v: &Value) -> Result<ProfileFile> {
        let mut o = header(v, KIND, FORMAT)?;
        let id =
            |s: String, at: &str| Id::parse(&s, "profile").map_err(|e| invalid(at, &e.message));
        let name = id(text(&mut o, "", "name")?, "/name")?;
        let base = match o.has("base") {
            true => Some(id(text(&mut o, "", "base")?, "/base")?),
            false => None,
        };
        if base.as_ref() == Some(&name) {
            return Err(invalid("/base", "a profile can't start from itself"));
        }
        let object = |v: &Value, at: &str| {
            v.as_object()
                .cloned()
                .ok_or_else(|| invalid(at, "expected a JSON object"))
        };
        let mut limits = BTreeMap::new();
        for (p, checks) in object(&o.take("limits")?, "/limits")? {
            let at = format!("/limits/{p}");
            if !PROCESSES.contains(&p.as_str()) {
                let why = format!("process {p} is none of {}", PROCESSES.join(", "));
                return Err(invalid(&at, &why));
            }
            let mut of = BTreeMap::new();
            for (c, list) in object(&checks, &at)? {
                let at = format!("{at}/{c}");
                if !is_word(&c) {
                    return Err(invalid(&at, "expected a check's name"));
                }
                let list = list
                    .as_array()
                    .filter(|l| !l.is_empty())
                    .ok_or_else(|| invalid(&at, "expected at least one limit"))?;
                let list = list
                    .iter()
                    .enumerate()
                    .map(|(i, v)| LimitEntry::from_json(v, &format!("{at}/{i}")))
                    .collect::<Result<Vec<_>>>()?;
                of.insert(c, list);
            }
            limits.insert(p, of);
        }
        o.finish()?;
        Ok(ProfileFile { name, base, limits })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::canonical;

    fn good() -> Value {
        json!({
            "base": "generic", "format": 1, "kind": KIND, "name": "shop",
            "limits": {"sheet_metal": {
                "bend_radius": [{
                    "bound": "min", "level": "advised", "read": "2027-01-05",
                    "source": "phone call", "value": {
                        "above": "2 * thickness", "between": "next_up", "by": "thickness",
                        "rows": [["0.5 mm", "0.7 mm"], ["0.8 mm", null], ["1 mm", "0.8 mm"]]}}],
                "relief": [{
                    "bound": "min", "level": "least", "read": "2027-01-05",
                    "source": "https://example.com", "value": "radius + 0.5 * thickness",
                    "what": "depth"}]}}
        })
    }

    #[test]
    fn a_profile_reads_and_writes_the_same_bytes() {
        let v = good();
        let p = ProfileFile::from_json(&v).unwrap();
        assert_eq!(canonical::to_string(&p.to_json()), canonical::to_string(&v));
        assert_eq!(
            p.limits["sheet_metal"]["relief"][0].what.as_deref(),
            Some("depth")
        );
    }

    #[test]
    fn each_fault_is_named_where_it_is() {
        let bend = "/limits/sheet_metal/bend_radius/0";
        let relief = "/limits/sheet_metal/relief/0";
        for (at, x) in [
            ("/name".to_owned(), json!("No Good")),
            ("/base".to_owned(), json!("shop")),
            ("/base".to_owned(), json!(3)),
            ("/limits/sheet_metal/relief".to_owned(), json!([])),
            (format!("{relief}/level"), json!("error")),
            (format!("{relief}/bound"), json!("least")),
            (format!("{relief}/what"), json!("Depth 2")),
            (format!("{relief}/source"), json!("  ")),
            (format!("{relief}/read"), json!("29 Dec 2026")),
            (format!("{relief}/read"), json!("2026-13-01")),
            (format!("{relief}/value"), json!(3)),
            (format!("{relief}/value"), json!("radius +")),
            (format!("{relief}/more"), json!(1)),
            (format!("{bend}/value/between"), json!("linear")),
            (format!("{bend}/value/rows"), json!([])),
            (format!("{bend}/value/rows/1"), json!(["0.8 mm"])),
            (format!("{bend}/value/rows/1/0"), json!("0.5 mm")),
            (format!("{bend}/value/rows/1/0"), json!("thickness")),
            (format!("{bend}/value/rows/1/0"), json!("30 deg")),
        ] {
            let mut v = good();
            match v.pointer_mut(&at) {
                Some(slot) => *slot = x.clone(),
                None => {
                    let (parent, key) = at.rsplit_once('/').unwrap();
                    v.pointer_mut(parent).unwrap()[key] = x.clone();
                }
            }
            let e = ProfileFile::from_json(&v).unwrap_err();
            assert_eq!(e.details["pointer"], at, "{x}: {e:?}");
        }
        let mut v = good();
        v["limits"]["welding"] = json!({});
        assert_eq!(
            ProfileFile::from_json(&v).unwrap_err().details["pointer"],
            "/limits/welding"
        );
        let mut v = good();
        v["format"] = json!(2);
        assert_eq!(
            ProfileFile::from_json(&v).unwrap_err().code,
            crate::error::Code::FormatTooNew
        );
    }
}
