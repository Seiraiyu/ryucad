//! A part's properties, `parts/<part>/properties.json`: one flat object of
//! property name to value, checked against the project's settings. The
//! file is optional; with none, no property is set.
//!
//! ```json
//! {
//!   "format": 1,
//!   "kind": "ryupdm.properties",
//!   "material": "6061-T6",
//!   "name": "Motor bracket",
//!   "number": "100-0042"
//! }
//! ```
//!
//! A property the settings don't know, a value that doesn't fit its
//! declaration, a number off the pattern and two parts with one number are
//! faults of the part: it still rebuilds, but can't be released.

use crate::config::{Config, Decl, LATER, Type};
use crate::product::Product;
use ryu_doc::error::{Code, Error, Result};
use ryu_doc::expr::{Expr, no_parameters};
use ryu_doc::id::Id;
use ryu_doc::source::Source;
use ryu_doc::units::Unit;
use ryu_doc::units::snap_origin;
use serde_json::{Map, Value, json};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

pub const KIND: &str = "ryupdm.properties";
/// The newest format: 2 adds `amount`, 3 `role` (ryucad 52.E). A file
/// without either stays at 1.
pub const FORMAT: u64 = 3;

/// A part's properties as written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Properties {
    pub values: BTreeMap<String, Value>,
    /// The [`LATER`] core names the project declares itself: here they mean
    /// what it says, not what ryupdm does (#2261). Not written.
    pub own: BTreeSet<String>,
}

impl Properties {
    /// `values` as a project with settings `config` means them.
    pub fn of(values: BTreeMap<String, Value>, config: &Config) -> Properties {
        Properties {
            values,
            own: own(config),
        }
    }

    /// These as a project with settings `config` means them.
    pub fn under(&self, config: &Config) -> Cow<'_, Properties> {
        match own(config) {
            own if own == self.own => Cow::Borrowed(self),
            own => Cow::Owned(Properties {
                values: self.values.clone(),
                own,
            }),
        }
    }

    /// A core property's value: `None` where the project declares the name
    /// itself.
    pub fn core(&self, name: &str) -> Option<&Value> {
        self.values.get(name).filter(|_| !self.own.contains(name))
    }

    /// The file, at the lowest format holding it. A name of the project's
    /// own needs no newer one.
    pub fn to_json(&self) -> Value {
        let mut v: Map<String, Value> = self
            .values
            .iter()
            .map(|(k, x)| (k.clone(), x.clone()))
            .collect();
        let format = if self.core("role").is_some() {
            3
        } else if self.core("amount").is_some() {
            2
        } else {
            1
        };
        v.insert("format".to_owned(), json!(format));
        v.insert("kind".to_owned(), json!(KIND));
        Value::Object(v)
    }

    /// Reads the file's shape: its kind and format, then every other key
    /// as a property. Whether they fit the settings is [`check`]'s.
    pub fn from_json(v: &Value) -> Result<Properties> {
        Properties::from_json_in(v, crate::NAMED)
    }

    /// [`Properties::from_json`], as `product` reads them.
    pub fn from_json_in(v: &Value, product: &str) -> Result<Properties> {
        crate::header_in(v, KIND, FORMAT, product)?;
        let values = v
            .as_object()
            .expect("header checked it is an object")
            .iter()
            .filter(|(k, _)| *k != "format" && *k != "kind")
            .map(|(k, x)| (k.clone(), x.clone()))
            .collect();
        Ok(Properties {
            values,
            ..Properties::default()
        })
    }

    /// The part number, when it is set to a string.
    pub fn number(&self) -> Option<&str> {
        self.values.get("number").and_then(Value::as_str)
    }

    /// It is reference geometry (`role: reference`): no BOM line, no
    /// number needed, no required property.
    pub fn reference(&self) -> bool {
        self.core("role").and_then(Value::as_str) == Some("reference")
    }

    /// The unit of measure it is counted in: `each` unless set.
    pub fn uom(&self) -> &str {
        self.values
            .get("uom")
            .and_then(Value::as_str)
            .unwrap_or("each")
    }
}

/// The [`LATER`] core names `config` declares itself.
fn own(config: &Config) -> BTreeSet<String> {
    LATER
        .iter()
        .filter(|n| config.properties.contains_key(**n))
        .map(|n| (*n).to_owned())
        .collect()
}

/// Refuses taking away the project's own declaration of `name` while a part
/// still sets it, when ryupdm has a core property of that name: its values
/// would turn into ours (`role: reference` would leave the BOMs) (#2261).
/// `property_invalid`, `details.parts` naming every such part.
pub fn removable<P: Product>(src: &dyn Source, name: &str) -> Result<()> {
    if !LATER.contains(&name) {
        return Ok(());
    }
    let mut parts = Vec::new();
    for (id, _) in P::parts(src)? {
        // A file that doesn't read may set it.
        if read_raw::<P>(src, &id).map_or(true, |p| p.values.contains_key(name)) {
            parts.push(id);
        }
    }
    if parts.is_empty() {
        return Ok(());
    }
    let mut list: Vec<&str> = parts
        .iter()
        .take(DUPLICATE_LISTED)
        .map(Id::as_str)
        .collect();
    let more = format!("{} more", parts.len() - list.len());
    if parts.len() > list.len() {
        list.push(&more);
    }
    Err(Error::new(
        Code::PropertyInvalid,
        format!(
            "{name} is still set, or can't be read, on {}: without this project's declaration those values would take {}'s own meaning of {name}. First declare a property under another name, copy each part's value to it, and clear {name} on each part; then remove the declaration",
            list.join(", "),
            P::NAME,
        ),
    )
    .with("property", name)
    .with("parts", &parts)
    .with("pointer", format!("/properties/{name}")))
}

/// The units an `amount` may be written in for each unit of measure, with
/// their size in that unit of measure. A bare number is in the unit of
/// measure itself.
const AMOUNT_UNITS: [(&str, &[(&str, f64)]); 5] = [
    (
        "m",
        &[
            ("m", 1.0),
            ("cm", 0.01),
            ("mm", 0.001),
            ("um", 1e-6),
            ("in", 0.0254),
            ("ft", 0.3048),
        ],
    ),
    (
        "m2",
        &[
            ("m2", 1.0),
            ("cm2", 1e-4),
            ("mm2", 1e-6),
            ("in2", 0.00064516),
            ("ft2", 0.09290304),
        ],
    ),
    (
        "m3",
        &[
            ("m3", 1.0),
            ("l", 1e-3),
            ("ml", 1e-6),
            ("cm3", 1e-6),
            ("mm3", 1e-9),
            ("in3", 1.6387064e-5),
            ("ft3", 0.028316846592),
        ],
    ),
    (
        "l",
        &[
            ("l", 1.0),
            ("ml", 1e-3),
            ("m3", 1e3),
            ("cm3", 1e-3),
            ("mm3", 1e-6),
        ],
    ),
    ("kg", &[("kg", 1.0), ("g", 1e-3), ("lb", 0.45359237)]),
];

/// An `amount` as a number in `uom`: `"600 mm"` with `uom` `m` is 0.6.
/// A positive decimal number, then optionally a unit `uom` takes (a space
/// between them or not); else why not.
pub fn amount(text: &str, uom: &str) -> std::result::Result<f64, String> {
    let Some((_, units)) = AMOUNT_UNITS.iter().find(|(u, _)| *u == uom) else {
        return Err(format!(
            "a part counted {uom} has no amount: amount is for parts counted in m, m2, m3, l or kg"
        ));
    };
    let t = text.trim();
    let split = t
        .find(|c: char| {
            !(c.is_ascii_digit() || c == '.' || c == 'e' || c == 'E' || c == '+' || c == '-')
        })
        .unwrap_or(t.len());
    let (number, unit) = (t[..split].trim(), t[split..].trim());
    let names: Vec<&str> = units.iter().map(|(n, _)| *n).collect();
    let factor = if unit.is_empty() {
        1.0
    } else {
        units
            .iter()
            .find(|(n, _)| *n == unit)
            .map(|(_, f)| *f)
            .ok_or_else(|| format!("{unit:?} isn't a unit of {uom}: use {}", names.join(", ")))?
    };
    match number.parse::<f64>() {
        // At its shortest decimal within rounding: `600 mm` is 0.6 m.
        Ok(x) if x.is_finite() && x > 0.0 => Ok(snap_origin(x * factor)),
        _ => Err(format!(
            "expected a positive amount of {uom}, such as \"2.5 {}\"",
            names[0]
        )),
    }
}

/// Where `part`'s properties live, relative to the project of `P`.
pub fn path_for<P: Product>(part: &Id) -> String {
    P::properties_path(part)
}

/// Where a ryucad part's properties live: `parts/<part>/properties.json`.
#[cfg(feature = "cad")]
pub fn path(part: &Id) -> String {
    path_for::<crate::cad::Cad>(part)
}

/// [`read_for`] for ryucad.
#[cfg(feature = "cad")]
pub fn read(src: &dyn Source, part: &Id) -> Result<Properties> {
    read_for::<crate::cad::Cad>(src, part)
}

/// The part's properties in a project of `P`: none when it has no file.
pub fn read_for<P: Product>(src: &dyn Source, part: &Id) -> Result<Properties> {
    let mut p = read_raw::<P>(src, part)?;
    // The settings are read only for a file they could change the meaning
    // of; settings that don't read are their own fault.
    if LATER.iter().any(|n| p.values.contains_key(*n))
        && let Ok(c) = Config::read_in(src, P::NAME)
    {
        p.own = own(&c);
    }
    Ok(p)
}

/// [`read_for`], whatever names the project declares itself.
fn read_raw<P: Product>(src: &dyn Source, part: &Id) -> Result<Properties> {
    let at = P::properties_path_in(src, part);
    match crate::read_json_in(src, &at, P::NAME)? {
        None => Ok(Properties::default()),
        Some(v) => P::properties_from(&v)
            .unwrap_or_else(|| Properties::from_json_in(&v, P::NAME))
            .map_err(|e| e.with("path", &at)),
    }
}

/// Checks one value against its declaration, `unit` being the project's
/// default unit (for a quantity's bare number). `None` when it fits, else
/// why not.
pub fn fits(decl: &Decl, value: &Value, unit: Unit) -> Option<String> {
    let string = |multiline: bool| match value.as_str() {
        None => Some("expected a string".to_owned()),
        Some("") => Some("expected text, not an empty string".to_owned()),
        Some(s)
            if s.chars()
                .any(|c| c.is_control() && !(multiline && (c == '\n' || c == '\t'))) =>
        {
            Some(if multiline {
                "control characters other than new lines and tabs aren't allowed".to_owned()
            } else {
                "expected one line, with no control characters".to_owned()
            })
        }
        Some(_) => None,
    };
    match &decl.ty {
        Type::String => string(false),
        Type::Text => string(true),
        Type::Integer => value
            .as_i64()
            .is_none()
            .then(|| "expected a whole number".to_owned()),
        Type::Number => (!value.is_number()).then(|| "expected a number".to_owned()),
        Type::Boolean => (!value.is_boolean()).then(|| "expected true or false".to_owned()),
        Type::Enum(values) => match value.as_str() {
            Some(s) if values.iter().any(|v| v == s) => None,
            _ => Some(format!("expected one of {}", values.join(", "))),
        },
        Type::Quantity(dim) => {
            let Some(s) = value.as_str() else {
                return Some(format!(
                    "expected a {} as a string, such as \"2 mm\"",
                    dim.name()
                ));
            };
            // A bare number takes the project's unit, as in feature files;
            // anything else is an expression that reads no parameters.
            let q = ryu_doc::units::Quantity::parse(s, unit)
                .ok()
                .filter(|q| q.dim() == *dim)
                .map(|_| ());
            if q.is_some() {
                return None;
            }
            match Expr::parse(s).and_then(|e| e.eval(&no_parameters)) {
                Ok(v) if v.dim == *dim => None,
                Ok(v) => Some(format!("expected a {}, not a {}", dim.name(), v.dim.name())),
                Err(e) => Some(e.message),
            }
        }
    }
}

/// `value` as `decl`'s type stores it: a string that spells a whole
/// number, a number or a boolean becomes one, so a command line can give
/// every value as text. Anything else is left for [`fits`] to judge.
pub fn coerce(decl: &Decl, value: Value) -> Value {
    let Some(s) = value.as_str().map(str::trim) else {
        return value;
    };
    let typed = match decl.ty {
        Type::Integer => s.parse::<i64>().ok().map(Value::from),
        Type::Number => s
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number),
        Type::Boolean => match s {
            "true" => Some(Value::Bool(true)),
            "false" => Some(Value::Bool(false)),
            _ => None,
        },
        _ => None,
    };
    typed.unwrap_or(value)
}

/// The faults of one part's properties against `config`, by property name:
/// unknown properties, values that don't fit, a number off the pattern.
/// Numbers shared with other parts are [`duplicates`]'.
pub fn check(config: &Config, unit: Unit, part: &Id, props: &Properties) -> Vec<Error> {
    let mut faults = Vec::new();
    let props = &*props.under(config);
    for (name, value) in &props.values {
        let at = format!("/{name}");
        let Some(decl) = config.decl(name) else {
            faults.push(
                Error::new(
                    Code::PropertyUnknown,
                    format!(
                        "part {part}: {name} is neither a core property nor declared in ryupdm.json"
                    ),
                )
                .with("part", part)
                .with("property", name)
                .with("pointer", &at),
            );
            continue;
        };
        if let Some(why) = fits(&decl, value, unit) {
            faults.push(
                Error::new(Code::PropertyInvalid, format!("part {part}: {name}: {why}"))
                    .with("part", part)
                    .with("property", name)
                    .with("pointer", &at)
                    .with("value", value),
            );
            continue;
        }
        if name == "amount"
            && config.is_core(name)
            && let Some(text) = value.as_str()
            && let Err(why) = amount(text, props.uom())
        {
            faults.push(
                Error::new(Code::PropertyInvalid, format!("part {part}: amount: {why}"))
                    .with("part", part)
                    .with("property", name)
                    .with("pointer", &at)
                    .with("value", value),
            );
            continue;
        }
        // A reference's number, when it has one, is its own business.
        if name == "number"
            && !props.reference()
            && let (Some(p), Some(n)) = (&config.pattern, value.as_str())
            && !p.matches(n)
        {
            faults.push(
                Error::new(
                    Code::PartNumberInvalid,
                    format!(
                        "part {part}: number {n:?} doesn't match the project's pattern {:?}",
                        p.text()
                    ),
                )
                .with("part", part)
                .with("property", name)
                .with("pointer", &at)
                .with("value", n)
                .with("pattern", p.text()),
            );
        }
    }
    faults
}

/// The properties `props` lacks that a release needs: each required one
/// under `config`, then `amount` for a part counted in anything but
/// `each`; none for a reference, which no BOM lists.
pub fn missing(config: &Config, props: &Properties) -> Vec<String> {
    let props = &*props.under(config);
    if props.reference() {
        return Vec::new();
    }
    let mut out: Vec<String> = config
        .decls()
        .into_iter()
        .filter(|(name, decl)| decl.required && !props.values.contains_key(name))
        .map(|(name, _)| name)
        .collect();
    if config.is_core("amount") && props.uom() != "each" && !props.values.contains_key("amount") {
        out.push("amount".to_owned());
    }
    out
}

/// How many other holders a `part_number_duplicate` names (#989). A
/// number on thousands of parts (a placeholder such as `TBD` in an
/// imported item master) gave each of them a list of every other one,
/// quadratic in the group: gigabytes at 100,000 items.
pub const DUPLICATE_LISTED: usize = 10;

/// `part_number_duplicate` for every part sharing a number with another:
/// each names up to [`DUPLICATE_LISTED`] of the others in ID order, in its
/// message and `details.parts`, and, when there are more, how many in
/// all (`details.count`).
pub fn duplicates<'a>(numbers: impl IntoIterator<Item = (&'a Id, &'a str)>) -> BTreeMap<Id, Error> {
    let mut by_number: BTreeMap<&str, Vec<&Id>> = BTreeMap::new();
    for (part, n) in numbers {
        by_number.entry(n).or_default().push(part);
    }
    by_number.retain(|_, parts| parts.len() > 1);
    let mut holders: Vec<(&Id, &str, &[&Id])> = Vec::new();
    for (n, parts) in &mut by_number {
        parts.sort();
        holders.extend(parts.iter().map(|part| (*part, *n, parts.as_slice())));
    }
    // Written on threads once there are many: a master of 100,000 items
    // with a few placeholder numbers has tens of thousands (#1898).
    if holders.len() < PARALLEL_FROM {
        return holders.iter().map(duplicate).collect();
    }
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8);
    std::thread::scope(|s| {
        let written: Vec<_> = holders
            .chunks(holders.len().div_ceil(threads))
            .map(|some| s.spawn(move || some.iter().map(duplicate).collect::<Vec<_>>()))
            .collect();
        written
            .into_iter()
            .flat_map(|t| t.join().expect("writing a duplicate doesn't panic"))
            .collect()
    })
}

/// Duplicates at or above this many are written on threads.
const PARALLEL_FROM: usize = 256;

/// [`duplicates`]' finding for `part`, whose number `n` `parts` hold, in
/// ID order.
fn duplicate((part, n, parts): &(&Id, &str, &[&Id])) -> (Id, Error) {
    let count = parts.len() - 1;
    let others: Vec<&Id> = parts
        .iter()
        .copied()
        .filter(|p| p != part)
        .take(DUPLICATE_LISTED)
        .collect();
    let list = others
        .iter()
        .map(|p| p.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let capped = count > others.len();
    let message = if capped {
        format!("part {part}: number {n:?} is also held by {count} other parts, among them {list}")
    } else {
        format!("part {part}: number {n:?} is also part {list}'s")
    };
    let mut e = Error::new(Code::PartNumberDuplicate, message)
        .with("part", part)
        .with("property", "number")
        .with("pointer", "/number")
        .with("value", n)
        .with("parts", &others);
    if capped {
        e = e.with("count", count);
    }
    ((*part).clone(), e)
}

/// One part's properties as the project has them.
#[derive(Clone, Debug)]
pub struct PartProperties {
    /// The properties, or why the file can't be read.
    pub file: Result<Properties>,
    /// What is wrong with them, in name order, a duplicate number last.
    pub faults: Vec<Error>,
    /// What the product's files give where the file sets nothing
    /// ([`crate::product::Product::defaults`]); empty for ryucad.
    pub defaults: BTreeMap<String, Value>,
}

impl PartProperties {
    /// The properties a release and a BOM read: the file's, over the
    /// product's defaults. `None` when the file can't be read.
    pub fn effective(&self) -> Option<Properties> {
        let file = self.file.as_ref().ok()?;
        let mut values = self.defaults.clone();
        values.extend(file.values.iter().map(|(k, v)| (k.clone(), v.clone())));
        Some(Properties {
            values,
            own: file.own.clone(),
        })
    }

    /// Whether `name`'s value comes from the product's files, not the
    /// properties file (`from: product` in answers).
    pub fn from_product(&self, name: &str) -> bool {
        self.defaults.contains_key(name)
            && self
                .file
                .as_ref()
                .is_ok_and(|f| !f.values.contains_key(name))
    }
}

/// Every part's properties in a project, checked against its settings.
#[derive(Clone, Debug)]
pub struct Pdm {
    /// The settings, or why `ryupdm.json` can't be read. With broken
    /// settings, properties are read but not judged.
    pub config: Result<Config>,
    pub parts: BTreeMap<Id, PartProperties>,
}

impl Pdm {
    /// Reads `project`'s settings and its parts' properties from `src`, the
    /// files `project` was loaded from.
    #[cfg(feature = "cad")]
    pub fn read(src: &dyn Source, project: &ryucad_doc::doc::project::Project) -> Pdm {
        Pdm::of(
            src,
            project.parts.keys().cloned(),
            project.manifest.default_unit,
        )
    }

    /// [`Pdm::of_for`] for ryucad.
    #[cfg(feature = "cad")]
    pub fn of(src: &dyn Source, parts: impl IntoIterator<Item = Id>, unit: Unit) -> Pdm {
        Pdm::of_for::<crate::cad::Cad>(src, parts, unit)
    }

    /// Every part's properties among `parts` of the project of `P` that
    /// `src` holds, whose default unit is `unit`, checked against its
    /// settings: for files no project was loaded from (a merge's sides).
    pub fn of_for<P: Product>(
        src: &dyn Source,
        parts: impl IntoIterator<Item = Id>,
        unit: Unit,
    ) -> Pdm {
        let config = Config::read_in(src, P::NAME);
        let mut parts: BTreeMap<Id, PartProperties> = parts
            .into_iter()
            .map(|id| {
                let mut file = read_raw::<P>(src, &id);
                if let (Ok(c), Ok(p)) = (&config, &mut file) {
                    p.own = own(c);
                }
                let faults = match (&config, &file) {
                    (Ok(c), Ok(p)) => check(c, unit, &id, p),
                    _ => Vec::new(),
                };
                let defaults = P::defaults(src, &id).unwrap_or_default();
                (
                    id,
                    PartProperties {
                        file,
                        faults,
                        defaults,
                    },
                )
            })
            .collect();
        if config.is_ok() {
            let numbers: Vec<(Id, String)> = parts
                .iter()
                .filter_map(|(id, p)| {
                    let file = p.file.as_ref().ok()?;
                    // A reference's number names no item.
                    if file.reference() {
                        return None;
                    }
                    let n = file.number()?;
                    // A number that is itself faulty isn't compared.
                    (!p.faults.iter().any(|f| f.details["property"] == "number"))
                        .then(|| (id.clone(), n.to_owned()))
                })
                .collect();
            let dups = duplicates(numbers.iter().map(|(id, n)| (id, n.as_str())));
            for (id, e) in dups {
                parts.get_mut(&id).expect("a part").faults.push(e);
            }
        }
        Pdm { config, parts }
    }

    /// Every fault of every part, the files' own first, in part order.
    pub fn faults(&self) -> Vec<Error> {
        self.parts
            .values()
            .flat_map(|p| {
                p.file
                    .as_ref()
                    .err()
                    .cloned()
                    .into_iter()
                    .chain(p.faults.iter().cloned())
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Pattern;
    #[cfg(feature = "cad")]
    use ryu_doc::canonical;
    #[cfg(feature = "cad")]
    use ryucad_doc::doc::project::Project;

    fn id(s: &str) -> Id {
        Id::parse(s, "part").unwrap()
    }

    fn props(v: Value) -> Properties {
        let mut v = v;
        v["format"] = json!(1);
        v["kind"] = json!(KIND);
        Properties::from_json(&v).unwrap()
    }

    fn config() -> Config {
        Config::from_json(&json!({
            "format": 1, "kind": "ryupdm.config",
            "part_number": {"pattern": "\\d{3}-\\d{4}"},
            "properties": {
                "finish": {"type": "enum", "values": ["anodized", "bare"]},
                "count": {"type": "integer"},
                "ratio": {"type": "number"},
                "coated": {"type": "boolean"},
                "area": {"type": "quantity", "dim": "length^2"},
                "gap": {"type": "quantity", "dim": "length"},
                "draft": {"type": "quantity", "dim": "angle"}
            }
        }))
        .unwrap()
    }

    fn codes(p: Value) -> Vec<(Code, String)> {
        check(&config(), Unit::Mm, &id("p"), &props(p))
            .into_iter()
            .map(|e| (e.code, e.details["property"].as_str().unwrap().to_owned()))
            .collect()
    }

    #[test]
    fn round_trips_as_written() {
        let v = json!({"format": 1, "kind": "ryupdm.properties", "number": "100-0042",
                       "count": 3, "gap": "2 mm"});
        let p = Properties::from_json(&v).unwrap();
        assert_eq!(p.number(), Some("100-0042"));
        assert_eq!(p.to_json(), v);
        assert_eq!(
            Properties::from_json(&json!({"format": 1, "kind": "ryucad.part"}))
                .unwrap_err()
                .code,
            Code::InvalidDocument
        );
        assert_eq!(
            Properties::from_json(&json!({"format": 4, "kind": KIND}))
                .unwrap_err()
                .code,
            Code::FormatTooNew
        );
    }

    #[test]
    fn values_fit_their_types() {
        let fine = json!({
            "number": "100-0042", "name": "Bracket", "description": "Two\nlines\tand a tab",
            "material": "6061-T6", "uom": "kg", "make_buy": "buy", "finish": "bare",
            "count": -3, "ratio": 0.5, "coated": false, "area": "4 mm^2", "gap": "2",
            "draft": "1.5 deg"
        });
        assert_eq!(codes(fine), []);
        let bad = json!({
            "name": "", "description": 3, "material": "one\ntwo", "uom": "each ", "make_buy": "rent",
            "finish": "Bare", "count": 1.5, "ratio": "1", "coated": "yes", "area": "4 mm",
            "gap": "wall", "draft": 3, "colour": "red", "number": "1000-42"
        });
        let mut got = codes(bad);
        got.sort_by(|a, b| a.1.cmp(&b.1));
        let mut want: Vec<(Code, String)> = [
            "area",
            "coated",
            "count",
            "description",
            "draft",
            "finish",
            "gap",
            "make_buy",
            "material",
            "name",
            "ratio",
            "uom",
        ]
        .iter()
        .map(|n| (Code::PropertyInvalid, (*n).to_owned()))
        .chain([
            (Code::PropertyUnknown, "colour".to_owned()),
            (Code::PartNumberInvalid, "number".to_owned()),
        ])
        .collect();
        want.sort_by(|a, b| a.1.cmp(&b.1));
        assert_eq!(got, want);
    }

    #[test]
    fn text_becomes_the_declared_type() {
        let c = config();
        let decl = |n: &str| c.decl(n).unwrap();
        assert_eq!(coerce(&decl("count"), json!(" 12 ")), json!(12));
        assert_eq!(coerce(&decl("ratio"), json!("0.25")), json!(0.25));
        assert_eq!(coerce(&decl("coated"), json!("true")), json!(true));
        assert_eq!(coerce(&decl("count"), json!("twelve")), json!("twelve"));
        assert_eq!(coerce(&decl("ratio"), json!("inf")), json!("inf"));
        // Text stays text: a part number of digits is still a string.
        assert_eq!(coerce(&decl("number"), json!("100")), json!("100"));
        assert_eq!(coerce(&decl("count"), json!(3)), json!(3));
    }

    #[test]
    fn faults_say_where_and_why() {
        let e = &check(
            &config(),
            Unit::Mm,
            &id("p"),
            &props(json!({"area": "4 mm"})),
        )[0];
        assert_eq!(e.details["pointer"], "/area");
        assert_eq!(e.details["part"], "p");
        assert!(e.message.contains("length^2"), "{}", e.message);
        let mut c = config();
        c.pattern = Some(Pattern::new("[A-Z]+").unwrap());
        let e = &check(
            &c,
            Unit::Mm,
            &id("p"),
            &props(json!({"number": "100-0042"})),
        )[0];
        assert_eq!(
            (e.code, &e.details["pattern"]),
            (Code::PartNumberInvalid, &json!("[A-Z]+"))
        );
        // With no pattern, any non-empty line is a number.
        let c = Config::default();
        assert!(
            check(
                &c,
                Unit::Mm,
                &id("p"),
                &props(json!({"number": "anything"}))
            )
            .is_empty()
        );
    }

    /// #1898: written on threads, duplicates are the ones each number's
    /// holders give alone.
    #[test]
    fn many_duplicates_are_each_numbers_own() {
        let ids: Vec<(Id, String)> = (0..1000)
            .map(|k| (id(&format!("{k:013}")), format!("N-{}", k * 7 % 100)))
            .collect();
        let pairs = || ids.iter().map(|(i, n)| (i, n.as_str()));
        let all = duplicates(pairs());
        assert_eq!(all.len(), 1000);
        let mut alone = BTreeMap::new();
        for n in 0..100 {
            let n = format!("N-{n}");
            let some = duplicates(pairs().filter(|(_, m)| *m == n));
            assert_eq!(some.len(), 10);
            alone.extend(some);
        }
        assert_eq!(all, alone);
    }

    #[test]
    fn duplicate_numbers_are_reported_on_every_part() {
        let (a, b, c, d) = (id("a"), id("b"), id("c"), id("d"));
        let dups = duplicates([(&a, "1"), (&b, "2"), (&c, "1"), (&d, "1")]);
        assert_eq!(dups.keys().collect::<Vec<_>>(), [&a, &c, &d]);
        assert_eq!(dups[&a].details["parts"], json!(["c", "d"]));
        assert_eq!(dups[&c].code, Code::PartNumberDuplicate);
    }

    #[test]
    fn a_large_group_names_ten_others_and_a_count() {
        // #989: 3,000 parts on one number (a placeholder such as TBD in an
        // imported item master) once listed 2,999 others in each fault.
        let ids: Vec<Id> = (0..3000).map(|k| id(&format!("p{k:04}"))).collect();
        let dups = duplicates(ids.iter().map(|i| (i, "TBD")));
        assert_eq!(dups.len(), 3000);
        let first = &dups[&ids[0]];
        assert_eq!(first.code, Code::PartNumberDuplicate);
        let listed = first.details["parts"].as_array().unwrap();
        assert_eq!(listed.len(), DUPLICATE_LISTED);
        assert_eq!(listed[0], "p0001");
        assert_eq!(listed[9], "p0010");
        assert_eq!(first.details["count"], 2999);
        assert!(
            first.message.contains("2999 other parts"),
            "{}",
            first.message
        );
        // Linear: ten names a fault, never the group.
        let total: usize = dups
            .values()
            .map(|e| e.details["parts"].as_array().unwrap().len())
            .sum();
        assert_eq!(total, 3000 * DUPLICATE_LISTED);
    }

    #[test]
    fn a_group_of_eleven_is_listed_whole() {
        let ids: Vec<Id> = (0..11).map(|k| id(&format!("p{k:02}"))).collect();
        let dups = duplicates(ids.iter().map(|i| (i, "1")));
        let e = &dups[&ids[0]];
        assert_eq!(e.details["parts"].as_array().unwrap().len(), 10);
        assert!(e.details.get("count").is_none(), "{}", e.details);
        assert_eq!(
            e.message,
            "part p00: number \"1\" is also part p01, p02, p03, p04, p05, p06, p07, p08, p09, p10's"
        );
    }

    #[cfg(feature = "cad")]
    fn project(files: &[(&str, Value)]) -> (Project, BTreeMap<String, Vec<u8>>) {
        let mut src: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        src.insert(
            "ryucad.json".into(),
            canonical::to_string(
                &json!({"default_unit": "mm", "format": 1, "kind": "ryucad.project"}),
            )
            .into_bytes(),
        );
        for p in ["a", "b", "c"] {
            src.insert(
                format!("parts/{p}/part.json"),
                canonical::to_string(&json!({"features": [], "format": 1, "kind": "ryucad.part"}))
                    .into_bytes(),
            );
        }
        for (at, v) in files {
            src.insert((*at).to_owned(), canonical::to_string(v).into_bytes());
        }
        let p = Project::load_from(std::path::Path::new("/p"), &src).unwrap();
        (p, src)
    }

    #[test]
    fn a_reference_needs_no_number_and_writes_format_3() {
        let r = props(json!({"role": "reference"}));
        assert!(r.reference());
        assert_eq!(r.to_json()["format"], 3);
        assert!(!props(json!({"role": "product"})).reference());
        assert!(!props(json!({})).reference());
        assert_eq!(codes(json!({"role": "reference"})), []);
        assert_eq!(
            codes(json!({"role": "fixture"})),
            [(Code::PropertyInvalid, "role".to_owned())]
        );
        // Off the pattern: a product's fault, a reference's own business.
        assert_eq!(
            codes(json!({"number": "REF-1"})),
            [(Code::PartNumberInvalid, "number".to_owned())]
        );
        assert_eq!(codes(json!({"role": "reference", "number": "REF-1"})), []);
        // Nothing required, not even an amount.
        let config = Config::from_json(&json!({
            "format": 1, "kind": "ryupdm.config",
            "properties": {"finish": {"type": "string", "required": true}}
        }))
        .unwrap();
        assert_eq!(
            missing(&config, &props(json!({"uom": "m"}))),
            ["number", "finish", "amount"]
        );
        assert_eq!(
            missing(&config, &props(json!({"uom": "m", "role": "reference"}))),
            Vec::<String>::new()
        );
    }

    /// Settings declaring `name` as the project's own string.
    #[cfg(feature = "cad")]
    fn owning(name: &str) -> Value {
        json!({"format": 1, "kind": "ryupdm.config", "properties": {name: {"type": "string"}}})
    }

    /// #2261: a project that declared a name before we made it core keeps
    /// its own meaning of it. Every such name is tried.
    #[cfg(feature = "cad")]
    #[test]
    fn a_projects_own_property_wins_over_a_later_core_one() {
        for name in LATER {
            let mut a = json!({"format": 1, "kind": KIND, "number": "1", "uom": "m"});
            // A value neither of our properties of that name takes.
            a[name] = json!("left bracket");
            let (p, src) = project(&[
                ("ryupdm.json", owning(name)),
                ("parts/a/properties.json", a.clone()),
            ]);
            let pdm = Pdm::read(&src, &p);
            assert_eq!(pdm.faults(), [], "{name}");
            let c = pdm.config.clone().unwrap();
            assert!(!c.is_core(name) && c.is_core("number"));
            assert_eq!(c.decl(name).unwrap().ty, Type::String, "{name}");
            assert!(c.decl(name).unwrap().revising, "{name}: as declared");
            let listed = c.decls().iter().filter(|(n, _)| n == name).count();
            assert_eq!(listed, 1, "{name}");
            // Written as it was read, no newer format asked of old readers.
            let file = read(&src, &id("a")).unwrap();
            assert_eq!(file.to_json(), a, "{name}");
            assert_eq!(pdm.parts[&id("a")].file, Ok(file.clone()), "{name}");
            assert!(crate::lines::columns(&c, &[]).contains(&name.to_owned()));
            // Without the declaration it is ours again, and doesn't fit.
            assert!(!check(&Config::default(), Unit::Mm, &id("a"), &file).is_empty());
        }
    }

    /// The words of our `role` mean nothing of ours in such a project.
    #[cfg(feature = "cad")]
    #[test]
    fn a_projects_own_role_makes_no_reference() {
        let role = json!({"format": 1, "kind": KIND, "role": "reference"});
        let (p, src) = project(&[
            ("ryupdm.json", owning("role")),
            ("parts/a/properties.json", role.clone()),
        ]);
        let pdm = Pdm::read(&src, &p);
        let file = pdm.parts[&id("a")].effective().unwrap();
        assert!(!file.reference());
        assert_eq!(missing(pdm.config.as_ref().unwrap(), &file), ["number"]);
        // Undeclared, the same file is a reference.
        let (_, src) = project(&[("parts/a/properties.json", role)]);
        assert!(read(&src, &id("a")).unwrap().reference());
    }

    /// #2261: files written with our `role` (format 3), then a declaration
    /// by hand: they read, as the project's, and a write keeps the value.
    #[cfg(feature = "cad")]
    #[test]
    fn a_role_declared_over_ours_keeps_its_values() {
        let (p, src) = project(&[
            ("ryupdm.json", owning("role")),
            (
                "parts/a/properties.json",
                json!({"format": 3, "kind": KIND, "role": "reference", "number": "1"}),
            ),
        ]);
        assert_eq!(Pdm::read(&src, &p).faults(), []);
        let mut file = read(&src, &id("a")).unwrap();
        assert!(!file.reference());
        file.values.insert("name".into(), json!("A"));
        assert_eq!(
            file.to_json(),
            json!({"format": 1, "kind": KIND, "role": "reference", "number": "1", "name": "A"})
        );
    }

    #[cfg(feature = "cad")]
    #[test]
    fn a_declaration_in_use_isnt_removed_from_over_a_core_property() {
        use crate::cad::Cad;
        let set = json!({"format": 1, "kind": KIND, "role": "bracket", "finish": "bare"});
        let (_, src) = project(&[
            ("ryupdm.json", owning("role")),
            ("parts/a/properties.json", set.clone()),
            (
                "parts/b/properties.json",
                json!({"format": 1, "kind": KIND, "number": "2"}),
            ),
            ("parts/c/properties.json", set),
        ]);
        let e = removable::<Cad>(&src, "role").unwrap_err();
        assert_eq!(e.code, Code::PropertyInvalid);
        assert_eq!(e.details["parts"], json!(["a", "c"]));
        assert!(e.message.contains("on a, c:"), "{}", e.message);
        assert!(
            e.message.contains("copy each part's value"),
            "{}",
            e.message
        );
        removable::<Cad>(&src, "amount").unwrap();
        // No core property has the name: it goes as it always did.
        removable::<Cad>(&src, "finish").unwrap();
    }

    #[cfg(feature = "cad")]
    #[test]
    fn a_references_number_is_never_a_duplicate() {
        let (p, src) = project(&[
            (
                "parts/a/properties.json",
                json!({"format": 1, "kind": KIND, "number": "100-0001"}),
            ),
            (
                "parts/b/properties.json",
                json!({"format": 3, "kind": KIND, "number": "100-0001", "role": "reference"}),
            ),
        ]);
        assert_eq!(Pdm::read(&src, &p).faults(), []);
    }

    #[cfg(feature = "cad")]
    #[test]
    fn a_project_is_read_and_judged_whole() {
        let number = |n: &str| json!({"format": 1, "kind": KIND, "number": n});
        let (p, src) = project(&[
            ("parts/a/properties.json", number("100-0001")),
            ("parts/b/properties.json", number("100-0001")),
            (
                "parts/c/properties.json",
                json!({"format": 1, "kind": KIND, "colour": "red"}),
            ),
        ]);
        let pdm = Pdm::read(&src, &p);
        assert_eq!(pdm.config, Ok(Config::default()));
        let codes: Vec<(String, Code)> = pdm
            .faults()
            .iter()
            .map(|e| (e.details["part"].as_str().unwrap().to_owned(), e.code))
            .collect();
        assert_eq!(
            codes,
            [
                ("a".into(), Code::PartNumberDuplicate),
                ("b".into(), Code::PartNumberDuplicate),
                ("c".into(), Code::PropertyUnknown)
            ]
        );
        // A broken file is the part's fault; broken settings judge nothing.
        let (p, mut src) = project(&[("ryupdm.json", json!({"format": 1, "kind": "x"}))]);
        src.insert("parts/a/properties.json".into(), b"{".to_vec());
        let pdm = Pdm::read(&src, &p);
        assert_eq!(
            pdm.config.as_ref().unwrap_err().details["path"],
            "ryupdm.json"
        );
        assert_eq!(pdm.faults()[0].code, Code::InvalidJson);
        assert_eq!(pdm.faults().len(), 1);
        assert_eq!(pdm.parts[&id("b")].file, Ok(Properties::default()));
    }

    #[test]
    fn an_amount_is_how_much_of_its_unit_of_measure_one_occurrence_uses() {
        assert_eq!(amount("600 mm", "m"), Ok(0.6));
        assert_eq!(amount("0.6", "m"), Ok(0.6));
        assert_eq!(amount("2in", "m"), Ok(0.0508));
        assert_eq!(amount("250 ml", "l"), Ok(0.25));
        assert_eq!(amount("5 l", "m3"), Ok(0.005));
        assert_eq!(amount("12 g", "kg"), Ok(0.012));
        assert!(
            amount("12 g", "m")
                .unwrap_err()
                .contains("isn't a unit of m")
        );
        assert!(amount("-1 m", "m").unwrap_err().contains("positive"));
        assert!(amount("1", "each").unwrap_err().contains("counted each"));
        let config = Config::default();
        let p = |v: Value| Properties::from_json(&v).unwrap();
        let tube = p(json!({"format": 2, "kind": KIND, "uom": "m", "amount": "600 mm"}));
        assert!(check(&config, Unit::Mm, &id("t"), &tube).is_empty());
        assert_eq!(tube.to_json()["format"], 2);
        // On a part counted each, or in the wrong unit: invalid.
        let each = p(json!({"format": 2, "kind": KIND, "amount": "600 mm"}));
        let faults = check(&config, Unit::Mm, &id("t"), &each);
        assert_eq!(faults[0].code, Code::PropertyInvalid);
        assert_eq!(faults[0].details["property"], "amount");
        // Without one, the file stays at format 1; a part counted in m
        // needs one to release.
        let bare = p(json!({"format": 1, "kind": KIND, "uom": "m"}));
        assert_eq!(bare.to_json()["format"], 1);
        assert_eq!(missing(&config, &bare), ["number", "amount"]);
        assert_eq!(missing(&config, &tube), ["number"]);
    }

    #[test]
    fn a_products_defaults_fill_what_the_file_leaves_out() {
        use crate::testing::{Toy, id, project};
        let mut f = project(&[("a", r#"{"name": "Bolt"}"#), ("b", "{}")]);
        f.insert(
            "properties/a.json".into(),
            br#"{"description": "M3", "format": 1, "kind": "ryupdm.properties"}"#.to_vec(),
        );
        let pdm = Pdm::of_for::<Toy>(&f, [id("a"), id("b")], Unit::Mm);
        let a = &pdm.parts[&id("a")];
        assert_eq!(a.defaults.get("name"), Some(&json!("Bolt")));
        let e = a.effective().unwrap();
        assert_eq!(e.values["name"], json!("Bolt"));
        assert_eq!(e.values["description"], json!("M3"));
        assert!(a.from_product("name") && !a.from_product("description"));
        // Set in the file, the file's value wins.
        f.insert(
            "properties/a.json".into(),
            br#"{"format": 1, "kind": "ryupdm.properties", "name": "Screw"}"#.to_vec(),
        );
        let pdm = Pdm::of_for::<Toy>(&f, [id("a")], Unit::Mm);
        assert_eq!(
            pdm.parts[&id("a")].effective().unwrap().values["name"],
            json!("Screw")
        );
        assert!(!pdm.parts[&id("a")].from_product("name"));
        // A thing with no name has no defaults.
        let pdm = Pdm::of_for::<Toy>(&f, [id("b")], Unit::Mm);
        assert!(pdm.parts[&id("b")].defaults.is_empty());
        // A default is never judged: it can't be unknown or ill-fitting.
        assert!(pdm.parts[&id("b")].faults.is_empty());
    }
}
